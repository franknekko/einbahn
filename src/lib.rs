//! Einbahn: lädt Torrents herunter, lädt nichts hoch und spricht nur durch den VPN-Tunnel.
//!
//! * `vpn` ist das einzige Modul, das Sockets öffnet, und bindet jeden davon fest an den VPN-Tunnel.
//! * Alles andere bekommt einen `Arc<Tunnel>` und kann nur Verbindungen *durch* den Tunnel öffnen.
//! * `wire::Out` kennt keine Nachricht, die Torrent-Inhalte enthält.
pub mod bencode;
pub mod dht;
pub mod engine;
pub mod meta;
pub mod net;
pub mod peer;
pub mod storage;
pub mod torrent;
pub mod tracker;
pub mod vpn;
pub mod wire;

#[cfg(test)]
mod guard {
    /// Kill-Switch auf Quelltext-Ebene: außerhalb von vpn.rs darf niemand das normale Netz benutzen.
    #[test]
    fn only_vpn_touches_the_real_network() {
        let banned = ["tokio::net", "std::net::Udp", "std::net::Tcp", "lookup_host", "to_socket_addrs", "ToSocketAddrs"];
        fn walk(dir: &std::path::Path, banned: &[&str]) {
            for e in std::fs::read_dir(dir).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    walk(&p, banned);
                } else if !["vpn.rs", "lib.rs"].contains(&p.file_name().unwrap().to_str().unwrap()) {
                    let src = std::fs::read_to_string(&p).unwrap();
                    for b in banned {
                        assert!(!src.contains(b), "{} benutzt {b}", p.display());
                    }
                }
            }
        }
        walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &banned);
    }
}
