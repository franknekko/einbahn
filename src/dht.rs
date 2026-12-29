//! Sucht Teilnehmer im verteilten Verzeichnis (BEP 5). Nur fragend: wir antworten nie und tragen uns nicht ein.
use crate::bencode::{self, Value};
use crate::meta::Hash;
use crate::net::resolve;
use crate::tracker::compact;
use crate::vpn::Tunnel;
use anyhow::Result;
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::net::SocketAddrV4;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::{Instant, timeout};

const BOOTSTRAP: [(&str, u16); 4] =
    [("router.bittorrent.com", 6881), ("dht.transmissionbt.com", 6881), ("dht.libtorrent.org", 25401), ("router.utorrent.com", 6881)];

pub struct Dht {
    id: Hash,
    known: Mutex<Vec<SocketAddrV4>>,
    /// Zusätzliche Einstiegspunkte (für Tests).
    pub extra: Vec<SocketAddrV4>,
}

fn distance(a: &Hash, b: &Hash) -> Hash {
    std::array::from_fn(|i| a[i] ^ b[i])
}

impl Dht {
    pub fn new(extra: Vec<SocketAddrV4>) -> Dht {
        Dht { id: rand::random(), known: Default::default(), extra }
    }

    pub async fn lookup(&self, tun: &Arc<Tunnel>, target: &Hash, mut found: impl FnMut(Vec<SocketAddrV4>)) -> Result<()> {
        // Unbekannte Knoten-IDs gelten als "nah", damit Einstiegspunkte zuerst befragt werden.
        let mut todo: Vec<(Hash, SocketAddrV4)> = self.known.lock().iter().chain(&self.extra).map(|a| ([0; 20], *a)).collect();
        if todo.len() < 8 {
            let names = BOOTSTRAP.map(|(h, p)| async move { resolve(tun, h).await.ok().map(|ip| SocketAddrV4::new(ip, p)) });
            let [a, b, c, d] = names;
            let r = tokio::join!(a, b, c, d);
            todo.extend([r.0, r.1, r.2, r.3].into_iter().flatten().map(|a| ([0; 20], a)));
        }
        let sock = tun.udp()?;
        let mut seen: HashSet<SocketAddrV4> = todo.iter().map(|t| t.1).collect();
        let mut flight: HashMap<[u8; 2], (SocketAddrV4, Instant)> = HashMap::new();
        let mut good: Vec<(Hash, SocketAddrV4)> = vec![];
        let mut tx = rand::random::<u16>();
        let mut queries = 0;
        let end = Instant::now() + Duration::from_secs(40);
        loop {
            flight.retain(|_, (_, t)| t.elapsed() < Duration::from_secs(3));
            todo.sort_unstable_by(|a, b| b.0.cmp(&a.0)); // nächster Knoten am Ende
            good.sort_unstable();
            while flight.len() < 12 && queries < 300 {
                let Some((dist, addr)) = todo.pop() else { break };
                if good.len() >= 16 && dist > good[15].0 {
                    todo.clear(); // näher kommen wir nicht mehr heran
                    break;
                }
                tx = tx.wrapping_add(1);
                queries += 1;
                flight.insert(tx.to_be_bytes(), (addr, Instant::now()));
                let a = bencode::dict([("id", bencode::bytes(self.id)), ("info_hash", bencode::bytes(target))]);
                let q = bencode::dict([
                    ("a", a),
                    ("q", bencode::bytes("get_peers")),
                    ("ro", Value::Int(1)), // nur lesend (BEP 43)
                    ("t", bencode::bytes(tx.to_be_bytes())),
                    ("y", bencode::bytes("q")),
                ]);
                sock.send_to(&q.encode(), addr).await;
            }
            if flight.is_empty() || Instant::now() > end {
                break;
            }
            let Ok(r) = timeout(Duration::from_millis(500), sock.recv_from()).await else { continue };
            let (d, from) = r?;
            let Ok((v, _)) = bencode::decode_prefix(&d) else { continue };
            let Some(t) = v.get("t").and_then(Value::bytes).and_then(|t| <[u8; 2]>::try_from(t).ok()) else { continue };
            if flight.get(&t).is_none_or(|(a, _)| *a != from) {
                continue;
            }
            flight.remove(&t);
            let Some(r) = v.get("r") else { continue };
            if let Some(id) = r.get("id").and_then(Value::bytes).and_then(|b| Hash::try_from(b).ok()) {
                good.push((distance(&id, target), from));
            }
            let peers: Vec<_> = r.get("values").and_then(Value::list).unwrap_or_default().iter().filter_map(Value::bytes).flat_map(compact).collect();
            if !peers.is_empty() {
                found(peers);
            }
            for n in r.get("nodes").and_then(Value::bytes).unwrap_or_default().chunks_exact(26) {
                let id: Hash = n[..20].try_into().unwrap();
                for a in compact(&n[20..]) {
                    if seen.len() < 5000 && seen.insert(a) {
                        todo.push((distance(&id, target), a));
                    }
                }
            }
        }
        if !good.is_empty() {
            *self.known.lock() = good.into_iter().take(32).map(|g| g.1).collect();
        }
        Ok(())
    }
}
