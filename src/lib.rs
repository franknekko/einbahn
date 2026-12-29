//! Einbahn: downloads torrents, uploads nothing and talks only through the VPN tunnel.
//!
//! * `vpn` is the only module that opens sockets, and it binds each of them to the VPN tunnel.
//! * Everything else gets an `Arc<Tunnel>` and can only open connections *through* the tunnel.
//! * `wire::Out` has no message that carries torrent content.
pub mod bencode;
pub mod dht;
pub mod engine;
pub mod lang;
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
    /// Kill switch at source level: nobody outside vpn.rs may use the normal network.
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
                        assert!(!src.contains(b), "{} uses {b}", p.display());
                    }
                }
            }
        }
        walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &banned);
    }
}
