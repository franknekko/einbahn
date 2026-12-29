//! Erkennt den aktiven VPN-Tunnel des Systems und bindet jede Verbindung fest an ihn.
//!
//! Dies ist das einzige Modul, das echte Sockets öffnet. Jeder Socket wird an das Tunnel-Interface
//! (macOS: IP_BOUND_IF) *und* an dessen IP-Adresse gebunden, bevor er benutzt wird. Verschwindet der
//! Tunnel, kann ein solcher Socket nichts mehr senden; er weicht nie auf WLAN oder Kabel aus.
//! Zusätzlich beendet `watch` dann alle laufenden Verbindungen.
use anyhow::{Context, Result, ensure};
use nix::ifaddrs::getifaddrs;
use nix::net::if_::{InterfaceFlags, if_nametoindex};
use parking_lot::Mutex;
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::HashMap;
use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

pub use tokio::net::TcpStream;

#[derive(Debug, Clone, PartialEq)]
pub struct Interface {
    pub name: String,
    pub index: u32,
    pub ip: Ipv4Addr,
}

/// Ein aktiver Tunnel. Wer ins Netz will, braucht dieses Objekt; es gibt keine Alternative ohne VPN.
pub struct Tunnel {
    pub iface: Interface,
    /// Wird ausgelöst, sobald der Tunnel weg ist oder gewechselt hat.
    pub gone: CancellationToken,
    pub(crate) dns_cache: Mutex<HashMap<String, (Ipv4Addr, Instant)>>,
}

/// Interface-Namen von VPN-Tunneln. `ppp` fehlt absichtlich: das kann auch ein normaler DSL-Anschluss sein.
fn is_tunnel_name(name: &str) -> bool {
    let prefixes: &[&str] = if cfg!(target_os = "macos") { &["utun", "ipsec"] } else { &["tun", "wg"] };
    prefixes.iter().any(|p| name.strip_prefix(p).is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit())))
}

/// Welche lokale Adresse würde das System für dieses Ziel benutzen? Es wird dabei kein Paket gesendet.
fn source_for(dest: Ipv4Addr) -> Option<Ipv4Addr> {
    let s = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    s.connect((dest, 53)).ok()?;
    match s.local_addr().ok()? {
        SocketAddr::V4(a) if !a.ip().is_unspecified() => Some(*a.ip()),
        _ => None,
    }
}

/// Der VPN-Tunnel, durch den gerade der gesamte Internetverkehr läuft, falls es einen gibt.
pub fn detect() -> Option<Interface> {
    // Beide Hälften des Adressraums prüfen, viele VPNs setzen 0.0.0.0/1 und 128.0.0.0/1 getrennt.
    let ip = source_for(Ipv4Addr::new(1, 1, 1, 1))?;
    if source_for(Ipv4Addr::new(193, 0, 14, 129))? != ip {
        return None;
    }
    let mut hits = getifaddrs().ok()?.filter(|i| i.address.and_then(|a| a.as_sockaddr_in().map(|s| s.ip())) == Some(ip));
    let i = hits.next()?;
    if hits.next().is_some() {
        return None; // dieselbe Adresse auf zwei Interfaces: nicht eindeutig, also lieber nicht starten
    }
    let ok = i.flags.contains(InterfaceFlags::IFF_UP | InterfaceFlags::IFF_POINTOPOINT) && is_tunnel_name(&i.interface_name);
    let index = if_nametoindex(i.interface_name.as_str()).ok()?;
    ok.then_some(Interface { name: i.interface_name, index, ip })
}

/// Beobachtet das System dauerhaft und meldet jeweils den aktuellen Tunnel.
pub fn watch() -> watch::Receiver<Option<Arc<Tunnel>>> {
    let (tx, rx) = watch::channel(None::<Arc<Tunnel>>);
    tokio::spawn(async move {
        while !tx.is_closed() {
            let now = detect();
            let old = tx.borrow().clone();
            if old.as_ref().map(|t| &t.iface) != now.as_ref() {
                if let Some(t) = old {
                    t.gone.cancel();
                }
                tx.send_replace(now.map(|iface| Arc::new(Tunnel { iface, gone: CancellationToken::new(), dns_cache: Default::default() })));
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        if let Some(t) = &*tx.borrow() {
            t.gone.cancel();
        }
    });
    rx
}

impl Tunnel {
    fn socket(&self, ty: Type, proto: Protocol) -> io::Result<Socket> {
        if self.gone.is_cancelled() {
            return Err(io::Error::new(io::ErrorKind::NotConnected, "VPN getrennt"));
        }
        let s = Socket::new(Domain::IPV4, ty, Some(proto))?;
        let idx = NonZeroU32::new(self.iface.index).ok_or(io::ErrorKind::InvalidInput)?;
        #[cfg(target_os = "macos")]
        s.bind_device_by_index_v4(Some(idx))?;
        #[cfg(target_os = "linux")]
        {
            let _ = idx;
            s.bind_device(Some(self.iface.name.as_bytes()))?;
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        compile_error!("Für dieses System fehlt die feste Bindung an den VPN-Tunnel");
        s.bind(&SocketAddr::from((self.iface.ip, 0)).into())?;
        s.set_nonblocking(true)?;
        Ok(s)
    }

    pub async fn connect(&self, to: SocketAddrV4) -> io::Result<TcpStream> {
        let s = self.socket(Type::STREAM, Protocol::TCP)?;
        s.set_tcp_nodelay(true)?;
        tokio::net::TcpSocket::from_std_stream(s.into()).connect(to.into()).await
    }

    pub fn udp(&self) -> io::Result<UdpSocket> {
        let s = self.socket(Type::DGRAM, Protocol::UDP)?;
        Ok(UdpSocket(tokio::net::UdpSocket::from_std(s.into())?))
    }
}

pub struct UdpSocket(tokio::net::UdpSocket);

impl UdpSocket {
    /// Verlorene Pakete sind bei UDP normal, die Aufrufer wiederholen selbst.
    pub async fn send_to(&self, data: &[u8], to: SocketAddrV4) {
        let _ = self.0.send_to(data, to).await;
    }
    pub async fn recv_from(&self) -> io::Result<(Vec<u8>, SocketAddrV4)> {
        let mut buf = vec![0; 8192];
        loop {
            match self.0.recv_from(&mut buf).await {
                Ok((n, SocketAddr::V4(from))) => {
                    buf.truncate(n);
                    return Ok((buf, from));
                }
                Ok(_) => {}
                // "Port nicht erreichbar" betrifft nur ein einzelnes Ziel.
                Err(e) if e.kind() == io::ErrorKind::ConnectionRefused || e.kind() == io::ErrorKind::ConnectionReset => {}
                Err(e) => return Err(e),
            }
        }
    }
}

/// Belegt für `einbahn-cli status`, dass die Bindung wirklich greift.
pub fn self_test(i: &Interface) -> Result<()> {
    let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    #[cfg(target_os = "macos")]
    {
        s.bind_device_by_index_v4(NonZeroU32::new(i.index))?;
        let got = s.device_index_v4()?.context("keine Bindung")?.get();
        ensure!(got == i.index, "Bindung an {} fehlgeschlagen", i.name);
    }
    #[cfg(target_os = "linux")]
    {
        s.bind_device(Some(i.name.as_bytes()))?;
        ensure!(s.device()?.context("keine Bindung")? == i.name.as_bytes(), "Bindung an {} fehlgeschlagen", i.name);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_vpn_names_count() {
        let (good, bad) = if cfg!(target_os = "macos") { (["utun4", "ipsec0"], ["en0", "utun", "ppp0"]) } else { (["tun0", "wg0"], ["eth0", "tunl", "ppp0"]) };
        assert!(good.iter().all(|n| is_tunnel_name(n)));
        assert!(!bad.iter().any(|n| is_tunnel_name(n)));
    }
}
