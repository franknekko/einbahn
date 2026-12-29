//! DNS und HTTP(S) im Tunnel.
use crate::vpn::Tunnel;
use anyhow::{Context, Result, bail, ensure};
use base64::Engine as _;
use http_body_util::{BodyExt, Empty, Limited};
use hyper::{Request, header};
use hyper_util::rt::TokioIo;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::time::timeout;
use tokio_rustls::{TlsConnector, rustls};
use url::Url;

/// Eigene DNS-Abfragen durch den Tunnel. Der DNS-Dienst des Systems wird nie benutzt, er könnte am VPN vorbei fragen.
const DNS: [Ipv4Addr; 2] = [Ipv4Addr::new(9, 9, 9, 9), Ipv4Addr::new(1, 1, 1, 1)];

pub async fn resolve(tun: &Arc<Tunnel>, host: &str) -> Result<Ipv4Addr> {
    if let Ok(ip) = host.parse() {
        return Ok(ip);
    }
    if let Some((ip, t)) = tun.dns_cache.lock().get(host)
        && t.elapsed() < Duration::from_secs(600)
    {
        return Ok(*ip);
    }
    let remember = |ip| {
        tun.dns_cache.lock().insert(host.into(), (ip, Instant::now()));
        ip
    };
    for server in DNS {
            let id: u16 = rand::random();
            let q = dns_query(id, host)?;
            let to = SocketAddrV4::new(server, 53);
            let sock = tun.udp()?;
            sock.send_to(&q, to).await;
            let answer = timeout(Duration::from_secs(4), async {
                loop {
                    let (d, from) = sock.recv_from().await?;
                    if from == to && d.starts_with(&id.to_be_bytes()) {
                        return anyhow::Ok(dns_answer(&d));
                    }
                }
            });
            if let Ok(Ok(Some(ip))) = answer.await {
                return Ok(remember(ip));
            }
        }
    // Manche VPNs sperren fremdes DNS, dann verschlüsselt über HTTPS (ebenfalls durch den Tunnel).
    let q = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(dns_query(0, host)?);
    let d = Box::pin(http_get(tun, &format!("https://1.1.1.1/dns-query?dns={q}"))).await;
    let ip = d.ok().and_then(|d| dns_answer(&d)).with_context(|| format!("{host} nicht gefunden"))?;
    Ok(remember(ip))
}

fn dns_query(id: u16, host: &str) -> Result<Vec<u8>> {
    let mut q = id.to_be_bytes().to_vec();
    q.extend([1, 0, 0, 1, 0, 0, 0, 0, 0, 0]); // rekursiv, eine Frage
    for label in host.trim_end_matches('.').split('.') {
        ensure!((1..=63).contains(&label.len()), "ungültiger Hostname");
        q.push(label.len() as u8);
        q.extend(label.bytes());
    }
    q.extend([0, 0, 1, 0, 1]); // A, IN
    Ok(q)
}

fn dns_answer(d: &[u8]) -> Option<Ipv4Addr> {
    let u16_at = |i: usize| Some(u16::from_be_bytes([*d.get(i)?, *d.get(i + 1)?]));
    let skip_name = |mut i: usize| loop {
        match *d.get(i)? {
            0 => return Some(i + 1),
            l if l >= 0xc0 => return Some(i + 2),
            l => i += l as usize + 1,
        }
    };
    let mut i = 12;
    for _ in 0..u16_at(4)? {
        i = skip_name(i)? + 4;
    }
    for _ in 0..u16_at(6)? {
        i = skip_name(i)?;
        let (typ, len) = (u16_at(i)?, u16_at(i + 8)? as usize);
        if typ == 1 && len == 4 {
            let r = d.get(i + 10..i + 14)?;
            return Some(Ipv4Addr::new(r[0], r[1], r[2], r[3]));
        }
        i += 10 + len;
    }
    None
}

#[allow(deprecated)] // nur ein Hinweis auf Post-Quanten-Verfahren
static TLS: LazyLock<TlsConnector> = LazyLock::new(|| {
    let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    TlsConnector::from(Arc::new(cfg))
});

pub async fn http_get(tun: &Arc<Tunnel>, url: &str) -> Result<Vec<u8>> {
    timeout(Duration::from_secs(30), async {
        let mut url = Url::parse(url)?;
        for _ in 0..4 {
            let host = url.host_str().context("URL ohne Host")?.to_owned();
            let port = url.port_or_known_default().context("URL ohne Port")?;
            let ip = resolve(tun, &host).await?;
            let tcp = tun.connect(SocketAddrV4::new(ip, port)).await?;
            let (body, redirect) = match url.scheme() {
                "http" => get(tcp, &url, &host).await?,
                "https" => {
                    let name = rustls::pki_types::ServerName::try_from(host.clone())?;
                    get(TLS.connect(name, tcp).await?, &url, &host).await?
                }
                s => bail!("{s} wird nicht unterstützt"),
            };
            match redirect {
                Some(r) => url = url.join(&r)?,
                None => return Ok(body),
            }
        }
        bail!("zu viele Weiterleitungen")
    })
    .await
    .context("Zeitüberschreitung")?
}

async fn get(io: impl AsyncRead + AsyncWrite + Unpin + Send + 'static, url: &Url, host: &str) -> Result<(Vec<u8>, Option<String>)> {
    let (mut tx, conn) = hyper::client::conn::http1::handshake(TokioIo::new(io)).await?;
    let task = tokio::spawn(conn);
    let host = url.port().map_or(host.to_owned(), |p| format!("{host}:{p}"));
    let req = Request::get(&url[url::Position::BeforePath..url::Position::AfterQuery])
        .header(header::HOST, host)
        .header(header::CONNECTION, "close")
        .header(header::ACCEPT, "*/*")
        .body(Empty::<bytes::Bytes>::new())?;
    let res = tx.send_request(req).await?;
    let status = res.status();
    let result = if status.is_redirection() {
        let to = res.headers().get(header::LOCATION).context("Weiterleitung ohne Ziel")?.to_str()?;
        Ok((vec![], Some(to.to_owned())))
    } else if status.is_success() {
        let body = Limited::new(res.into_body(), 4 << 20).collect().await.map_err(|e| anyhow::anyhow!("{e}"))?;
        Ok((body.to_bytes().to_vec(), None))
    } else {
        Err(anyhow::anyhow!("HTTP {status}"))
    };
    task.abort();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dns_roundtrip_with_cname_and_compression() {
        let mut d = dns_query(7, "a.example").unwrap();
        d[7] = 2; // zwei Antworten: CNAME, dann A
        d.extend([0xc0, 12, 0, 5, 0, 1, 0, 0, 0, 9, 0, 2, 0xc0, 12]);
        d.extend([0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 9, 0, 4, 1, 2, 3, 4]);
        assert_eq!(dns_answer(&d), Some(Ipv4Addr::new(1, 2, 3, 4)));
        for n in 0..d.len() {
            dns_answer(&d[..n]); // abgeschnittene Antworten dürfen nicht abstürzen
        }
    }
}
