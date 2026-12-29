use crate::bencode::{self, Value};
use crate::meta::Hash;
use crate::net::{http_get, resolve};
use crate::vpn::Tunnel;
use anyhow::{Context, Result, bail, ensure};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::timeout;
use url::Url;

#[derive(Clone, Copy, PartialEq)]
pub enum Event {
    None = 0,
    Started = 2,
    Stopped = 3,
}

#[derive(Clone, Copy)]
pub struct Announce {
    pub info_hash: Hash,
    pub peer_id: Hash,
    pub downloaded: u64,
    pub left: u64,
    pub event: Event,
    pub key: u32,
}

/// Tracker verlangen eine Portangabe. Wir nehmen keine Verbindungen an, der Port ist nie offen.
const PORT: u16 = 6881;

pub fn compact(b: &[u8]) -> Vec<SocketAddrV4> {
    b.chunks_exact(6)
        .map(|c| SocketAddrV4::new(Ipv4Addr::new(c[0], c[1], c[2], c[3]), u16::from_be_bytes([c[4], c[5]])))
        .filter(|a| a.port() != 0 && !a.ip().is_unspecified() && !a.ip().is_loopback() && !a.ip().is_multicast() && !a.ip().is_broadcast())
        .collect()
}

/// Meldet uns an und liefert (Sekunden bis zur nächsten Meldung, Teilnehmer).
pub async fn announce(tun: &Arc<Tunnel>, url: &str, a: &Announce) -> Result<(u64, Vec<SocketAddrV4>)> {
    let u = Url::parse(url)?;
    match u.scheme() {
        "udp" => udp(tun, &u, a).await,
        "http" | "https" => http(tun, u, a).await,
        s => bail!("{s} wird nicht unterstützt"),
    }
}

async fn http(tun: &Arc<Tunnel>, mut u: Url, a: &Announce) -> Result<(u64, Vec<SocketAddrV4>)> {
    let esc = |h: &Hash| h.iter().map(|b| format!("%{b:02X}")).collect::<String>();
    let event = match a.event {
        Event::None => "",
        Event::Started => "&event=started",
        Event::Stopped => "&event=stopped",
    };
    let q = format!(
        "info_hash={}&peer_id={}&port={PORT}&uploaded=0&downloaded={}&left={}&compact=1&numwant=200&key={:08x}{event}",
        esc(&a.info_hash), esc(&a.peer_id), a.downloaded, a.left, a.key
    );
    let q = match u.query() {
        Some(old) if !old.is_empty() => format!("{old}&{q}"),
        _ => q,
    };
    u.set_query(Some(&q));
    let body = http_get(tun, u.as_str()).await?;
    let (v, _) = bencode::decode_prefix(&body)?;
    if let Some(f) = v.get("failure reason").and_then(Value::text) {
        bail!("Tracker: {f}");
    }
    let peers = match v.get("peers") {
        Some(Value::Bytes(b)) => compact(b),
        Some(Value::List(l)) => l
            .iter()
            .filter_map(|p| Some(SocketAddrV4::new(p.get("ip")?.text()?.parse().ok()?, p.get("port")?.int()?.try_into().ok()?)))
            .collect(),
        _ => vec![],
    };
    Ok((v.get("interval").and_then(Value::int).unwrap_or(1800).max(0) as u64, peers))
}

async fn udp(tun: &Arc<Tunnel>, u: &Url, a: &Announce) -> Result<(u64, Vec<SocketAddrV4>)> {
    let ip = resolve(tun, u.host_str().context("Tracker ohne Host")?).await?;
    let to = SocketAddrV4::new(ip, u.port().context("Tracker ohne Port")?);
    let sock = tun.udp()?;
    let call = async |head: &[u8], action: u32, tail: &[u8]| -> Result<Vec<u8>> {
        for wait in [5, 10, 15] {
            let tx: [u8; 4] = rand::random();
            sock.send_to(&[head, &action.to_be_bytes(), &tx, tail].concat(), to).await;
            let r = timeout(Duration::from_secs(wait), async {
                loop {
                    let (d, from) = sock.recv_from().await?;
                    if from == to && d.len() >= 8 && d[4..8] == tx {
                        return anyhow::Ok(d);
                    }
                }
            });
            if let Ok(r) = r.await {
                let d = r?;
                ensure!(d[..4] == action.to_be_bytes(), "Tracker: {}", String::from_utf8_lossy(&d[8..]));
                return Ok(d[8..].to_vec());
            }
        }
        bail!("Tracker antwortet nicht")
    };
    let conn = call(&0x41727101980u64.to_be_bytes(), 0, &[]).await?;
    ensure!(conn.len() >= 8, "Tracker-Antwort zu kurz");
    let mut t = Vec::new();
    t.extend(a.info_hash);
    t.extend(a.peer_id);
    t.extend(a.downloaded.to_be_bytes());
    t.extend(a.left.to_be_bytes());
    t.extend(0u64.to_be_bytes()); // hochgeladen
    t.extend((a.event as u32).to_be_bytes());
    t.extend([0; 4]); // IP: vom Tracker aus dem Absender bestimmt, also die VPN-Adresse
    t.extend(a.key.to_be_bytes());
    t.extend(200u32.to_be_bytes());
    t.extend(PORT.to_be_bytes());
    let r = call(&conn[..8], 1, &t).await?;
    ensure!(r.len() >= 12, "Tracker-Antwort zu kurz");
    Ok((u32::from_be_bytes(r[..4].try_into().unwrap()) as u64, compact(&r[12..])))
}
