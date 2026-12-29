//! Eine Verbindung zu einem anderen Teilnehmer. Wir fragen nur an und nehmen entgegen.
use crate::bencode::{self, Value};
use crate::meta::{Meta, sha1};
use crate::torrent::{Block, Loaded, Torrent};
use crate::tracker::compact;
use crate::vpn::Tunnel;
use crate::wire::{self, BLOCK, EXT_META, EXT_PEX, In, Out};
use anyhow::{Context, Result, bail, ensure};
use std::collections::HashSet;
use std::net::SocketAddrV4;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc::{self, Sender};
use tokio::task::JoinSet;
use tokio::time::timeout;

const META_BLOCK: usize = 16 * 1024;

struct Peer {
    t: Arc<Torrent>,
    addr: SocketAddrV4,
    has: HashSet<u32>,
    /// Erst wenn die Stückzahl bekannt ist, zählen wir mit, wie verbreitet ein Stück ist.
    counted: bool,
    asked: HashSet<Block>,
    got: u64,
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.t.release(self.asked.drain());
        if self.counted {
            self.t.avail(self.has.iter().copied(), false);
        }
        self.t.peer_left(self.addr, self.got > 0);
    }
}

pub async fn run(t: Arc<Torrent>, tun: Arc<Tunnel>, addr: SocketAddrV4, peer_id: [u8; 20], meta: Sender<Vec<u8>>, err: Sender<anyhow::Error>) {
    let mut p = Peer { t, addr, has: HashSet::new(), counted: false, asked: HashSet::new(), got: 0 };
    let _ = p.talk(&tun, &peer_id, meta, err).await;
}

impl Peer {
    async fn talk(&mut self, tun: &Tunnel, peer_id: &[u8; 20], meta_tx: Sender<Vec<u8>>, err: Sender<anyhow::Error>) -> Result<()> {
        let mut s = timeout(Duration::from_secs(10), tun.connect(self.addr)).await??;
        let hello = wire::handshake(&self.t.info_hash, peer_id);
        s.write_all(&hello).await?;
        self.t.control_sent.fetch_add(hello.len() as u64, Relaxed);
        let mut h = [0u8; 68];
        timeout(Duration::from_secs(10), s.read_exact(&mut h)).await??;
        self.t.network_works();
        ensure!(h[..20] == hello[..20] && h[28..48] == self.t.info_hash, "falscher Torrent");
        ensure!(h[48..] != *peer_id, "Verbindung zu uns selbst");

        let (r, mut w) = s.into_split();
        let (tx, mut rx) = mpsc::channel(64);
        let mut reader = JoinSet::new(); // endet mit dieser Verbindung
        reader.spawn(async move {
            let mut r = BufReader::with_capacity(64 * 1024, r);
            while let Ok(m) = wire::read_msg(&mut r).await {
                if tx.send(m).await.is_err() {
                    break;
                }
            }
        });

        let mut send: Vec<Out> = vec![];
        if h[25] & 0x10 != 0 {
            send.push(Out::ExtHandshake);
        }
        let (mut choked, mut interested) = (true, false);
        let mut meta_in: Option<(u8, Vec<u8>, HashSet<u32>)> = None;
        let mut depth = 16usize;
        let (mut last_msg, mut last_sent, mut last_block, mut last_useful) = (Instant::now(), Instant::now(), Instant::now(), Instant::now());
        let mut window = (Instant::now(), 0u64);
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        let mut loaded: Option<Arc<Loaded>> = None;

        loop {
            if loaded.is_none() {
                loaded = self.t.loaded.lock().clone();
                if loaded.is_some() {
                    self.counted = true;
                    self.t.avail(self.has.iter().copied(), true);
                }
            }
            if let Some(l) = &loaded {
                if !choked && self.asked.len() <= depth * 3 / 4 {
                    let new = self.t.pick(&l.meta, |p| self.has.contains(&p), &self.asked, depth - self.asked.len());
                    if self.asked.is_empty() {
                        last_block = Instant::now();
                    }
                    for b in new {
                        self.asked.insert(b);
                        send.push(Out::Request { piece: b.piece, begin: b.begin, len: b.len });
                    }
                }
            }
            if !send.is_empty() {
                let buf: Vec<u8> = send.drain(..).flat_map(Out::encode).collect();
                timeout(Duration::from_secs(30), w.write_all(&buf)).await??;
                self.t.control_sent.fetch_add(buf.len() as u64, Relaxed);
                last_sent = Instant::now();
            }
            let msg = tokio::select! {
                m = rx.recv() => m.context("Verbindung beendet")?,
                _ = tick.tick() => {
                    ensure!(last_msg.elapsed() < Duration::from_secs(150), "Gegenseite schweigt");
                    ensure!(self.asked.is_empty() || last_block.elapsed() < Duration::from_secs(30), "Gegenseite liefert nicht");
                    ensure!(!self.t.banned(self.addr), "gesperrt");
                    if last_useful.elapsed() > Duration::from_secs(180) && self.t.full() {
                        bail!("Platz machen für andere");
                    }
                    if last_sent.elapsed() > Duration::from_secs(100) {
                        send.push(Out::KeepAlive);
                    }
                    if loaded.is_some() && !interested && self.t.wants_any(|p| self.has.contains(&p)) {
                        interested = true;
                        send.push(Out::Interested);
                    }
                    // So viele Anfragen offen halten, dass rund drei Sekunden Daten unterwegs sind.
                    let rate = window.1 as f64 / window.0.elapsed().as_secs_f64().max(0.5);
                    if window.0.elapsed() > Duration::from_secs(2) {
                        window = (Instant::now(), 0);
                    }
                    depth = depth.max(((rate * 3.0 / BLOCK as f64) as usize).clamp(16, 250));
                    continue;
                }
            };
            last_msg = Instant::now();
            match msg {
                In::Choke => {
                    choked = true;
                    self.t.release(self.asked.drain());
                }
                In::Unchoke => choked = false,
                In::Have(p) => {
                    if p < 1 << 24 && self.has.insert(p) && self.counted {
                        self.t.avail(std::iter::once(p), true);
                    }
                }
                In::Bitfield(b) => {
                    let new: Vec<u32> = (0..b.len() as u32 * 8).filter(|i| b[*i as usize / 8] & (0x80 >> (i % 8)) != 0).filter(|i| self.has.insert(*i)).collect();
                    if self.counted {
                        self.t.avail(new.into_iter(), true);
                    }
                }
                In::Piece { piece, begin, data } => {
                    let b = Block { piece, begin, len: data.len() as u32 };
                    // Nur annehmen, was wir genau so angefragt haben.
                    if self.asked.remove(&b)
                        && let Some(l) = &loaded
                    {
                        self.got += data.len() as u64;
                        window.1 += data.len() as u64;
                        (last_block, last_useful) = (Instant::now(), Instant::now());
                        self.t.on_block(l, b, &data, self.addr, &err);
                    }
                }
                In::Extended { id: 0, payload } => {
                    let (v, _) = bencode::decode_prefix(&payload)?;
                    let ext = v.get("m").and_then(|m| m.get("ut_metadata")).and_then(Value::int);
                    let size = v.get("metadata_size").and_then(Value::int);
                    if let (None, None, Some(ext @ 1..=255), Some(size @ 1..=33_554_432)) = (&loaded, &meta_in, ext, size) {
                        let n = (size as usize).div_ceil(META_BLOCK) as u32;
                        send.extend((0..n).map(|piece| Out::MetaRequest { ext_id: ext as u8, piece }));
                        meta_in = Some((ext as u8, vec![0; size as usize], (0..n).collect()));
                    }
                }
                In::Extended { id: EXT_META, payload } => {
                    if let Some((_, buf, missing)) = &mut meta_in {
                        let (v, used) = bencode::decode_prefix(&payload)?;
                        let piece = v.get("piece").and_then(Value::int).unwrap_or(-1);
                        if v.get("msg_type").and_then(Value::int) == Some(1) && missing.remove(&(piece as u32)) {
                            let start = piece as usize * META_BLOCK;
                            let end = buf.len().min(start + META_BLOCK);
                            let d = &payload[used..];
                            ensure!(d.len() == end - start, "falsche Metadaten");
                            buf[start..end].copy_from_slice(d);
                            if missing.is_empty() {
                                let (_, buf, _) = meta_in.take().unwrap();
                                ensure!(sha1(&buf) == self.t.info_hash && Meta::from_info(&buf).is_ok(), "falsche Metadaten");
                                let _ = meta_tx.try_send(buf);
                            }
                        }
                    }
                }
                In::Extended { id: EXT_PEX, payload } => {
                    let (v, _) = bencode::decode_prefix(&payload)?;
                    self.t.add_pex(compact(v.get("added").and_then(Value::bytes).unwrap_or_default()));
                }
                In::KeepAlive | In::Ignored | In::Extended { .. } => {}
            }
        }
    }
}
