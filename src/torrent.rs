use crate::dht::Dht;
use crate::engine::VpnRx;
use crate::meta::{Hash, Meta, Source, sha1};
use crate::storage::Storage;
use crate::tracker::{self, Announce, Event};
use crate::vpn::Tunnel;
use crate::wire::BLOCK;
use crate::{engine, peer};
use anyhow::{Result, anyhow};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::net::SocketAddrV4;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

const MAX_PEERS: usize = 80;
/// Ein VPN ist oft schon sichtbar, bevor es wirklich Daten weiterleitet. So lange nach dem Verbinden
/// werden Fehlversuche schnell wiederholt, bis die erste Antwort kommt.
const WARMUP: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, PartialEq)]
pub enum Phase {
    Paused,
    WaitingForVpn,
    Checking,
    Metadata,
    Downloading,
    Done,
    Error(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Block {
    pub piece: u32,
    pub begin: u32,
    pub len: u32,
}

/// Ein Stück, das gerade geladen wird.
struct Active {
    /// Wie oft jeder Block gerade angefragt ist; `None`, wenn er da ist.
    blocks: Vec<Option<u8>>,
    data: Vec<u8>,
    from: HashSet<SocketAddrV4>,
}

#[derive(Default)]
struct Known {
    connected: bool,
    banned: bool,
    fails: u32,
    strikes: u32,
    retry: Option<Instant>,
}

#[derive(Default)]
struct State {
    have: Vec<bool>,
    /// Nur diese Stücke werden geladen.
    want: Vec<bool>,
    want_bytes: u64,
    /// Summe der gewählten Dateien.
    chosen_bytes: u64,
    avail: Vec<u16>,
    active: HashMap<u32, Active>,
    verifying: HashSet<u32>,
    peers: HashMap<SocketAddrV4, Known>,
    have_bytes: u64,
}

pub struct Loaded {
    pub meta: Arc<Meta>,
    storage: Storage,
}

pub struct Torrent {
    pub info_hash: Hash,
    pub dir: PathBuf,
    /// Abgewählte Dateien, als Position in `Meta::files`.
    pub skip: HashSet<usize>,
    pub source: Mutex<Source>,
    pub phase: Mutex<Phase>,
    pub loaded: Mutex<Option<Arc<Loaded>>>,
    st: Mutex<State>,
    /// Empfangene Inhalte und gesendete Steuerdaten (Anfragen usw.) in Byte.
    pub downloaded: AtomicU64,
    pub control_sent: AtomicU64,
    pub speed: AtomicU64,
    /// Seit wann der Tunnel genutzt wird; `None`, sobald etwas geantwortet hat.
    warmup: Mutex<Option<Instant>>,
    changed: Notify,
    pub(crate) stop: Mutex<CancellationToken>,
}

impl Torrent {
    pub fn new(source: Source, dir: PathBuf, skip: HashSet<usize>) -> Torrent {
        let meta = source.meta.clone();
        let t = Torrent {
            skip,
            info_hash: source.info_hash,
            dir,
            source: Mutex::new(source),
            phase: Mutex::new(Phase::Paused),
            loaded: Default::default(),
            st: Default::default(),
            downloaded: Default::default(),
            control_sent: Default::default(),
            speed: Default::default(),
            warmup: Default::default(),
            changed: Notify::new(),
            stop: Default::default(),
        };
        if let Some(m) = meta {
            t.plan(&m);
        }
        t
    }

    fn plan(&self, meta: &Meta) {
        let mut s = self.st.lock();
        s.want = meta.wanted(&self.skip);
        s.want_bytes = (0..).zip(&s.want).filter(|(_, w)| **w).map(|(i, _)| meta.piece_size(i) as u64).sum();
        s.chosen_bytes = meta.files.iter().enumerate().filter(|(i, f)| !f.pad && !self.skip.contains(i)).map(|(_, f)| f.len).sum();
    }

    pub fn set_phase(&self, p: Phase) {
        *self.phase.lock() = p;
    }
    fn warming_up(&self) -> bool {
        self.warmup.lock().is_some_and(|t| t.elapsed() < WARMUP)
    }
    /// Der Tunnel leitet nachweislich weiter: Fehlversuche von davor zählen nicht.
    pub fn network_works(&self) {
        if self.warmup.lock().take().is_some() {
            self.retry_now();
        }
    }
    fn retry_now(&self) {
        for p in self.st.lock().peers.values_mut() {
            (p.retry, p.fails) = (None, 0);
        }
        self.changed.notify_one();
    }

    pub fn connected(&self) -> usize {
        self.st.lock().peers.values().filter(|p| p.connected).count()
    }
    /// (vorhanden, gesamt) in Byte der gewählten Dateien, inklusive angefangener Stücke.
    pub fn progress(&self) -> (u64, u64) {
        let s = self.st.lock();
        let part: u64 = s.active.values().map(|a| a.blocks.iter().filter(|b| b.is_none()).count() as u64 * BLOCK as u64).sum();
        // Stücke am Rand enthalten auch Teile abgewählter Dateien, deshalb anteilig umrechnen.
        let got = (s.have_bytes + part).min(s.want_bytes) as u128 * s.chosen_bytes as u128 / s.want_bytes.max(1) as u128;
        (got as u64, s.chosen_bytes)
    }
    fn complete(&self) -> bool {
        let s = self.st.lock();
        !s.have.is_empty() && s.have.iter().zip(&s.want).all(|(h, w)| *h || !w)
    }

    /// Läuft bis fertig, Fehler oder Abbruch. Überlebt VPN-Ausfälle, indem es auf den nächsten Tunnel wartet.
    pub(crate) async fn run(self: Arc<Self>, mut vpn: VpnRx, dht: Arc<Dht>, cancel: CancellationToken) {
        let known = self.source.lock().meta.clone();
        if let Some(m) = known
            && self.loaded.lock().is_none()
            && let Err(e) = self.clone().load(m, &cancel).await
        {
            return self.fail(e, &cancel);
        }
        while !cancel.is_cancelled() && !self.complete() {
            self.set_phase(Phase::WaitingForVpn);
            self.speed.store(0, Relaxed);
            let tun = tokio::select! {
                _ = cancel.cancelled() => return,
                t = vpn.wait_for(|t| t.as_ref().is_some_and(|t| !t.gone.is_cancelled())) => match t {
                    Ok(t) => t.clone().unwrap(),
                    Err(_) => return,
                },
            };
            let mut a = Announce { info_hash: self.info_hash, peer_id: peer_id(), downloaded: 0, left: 0, event: Event::Stopped, key: rand::random() };
            // Fällt das VPN aus, wird `session` samt allen Verbindungen sofort verworfen.
            let result = tokio::select! {
                _ = tun.gone.cancelled() => continue,
                _ = cancel.cancelled() => Ok(()),
                r = self.session(&tun, &dht, a, &cancel) => r,
            };
            (a.downloaded, a.left) = self.counts();
            let (t, urls) = (tun.clone(), self.source.lock().trackers.clone());
            tokio::spawn(async move {
                let bye = urls.into_iter().map(|u| {
                    let t = t.clone();
                    async move {
                        let _ = tracker::announce(&t, &u, &a).await;
                    }
                });
                let mut set: JoinSet<()> = bye.collect();
                tokio::select! {
                    _ = async { while set.join_next().await.is_some() {} } => {}
                    _ = t.gone.cancelled() => {}
                    _ = tokio::time::sleep(Duration::from_secs(8)) => {}
                }
            });
            if let Err(e) = result {
                return self.fail(e, &cancel);
            }
        }
        self.speed.store(0, Relaxed);
        if !cancel.is_cancelled() {
            self.set_phase(Phase::Done);
        }
    }

    fn fail(&self, e: anyhow::Error, cancel: &CancellationToken) {
        self.speed.store(0, Relaxed);
        // Beim nächsten Versuch werden die Dateien neu geöffnet und geprüft.
        *self.loaded.lock() = None;
        self.st.lock().active.clear();
        if !cancel.is_cancelled() {
            self.set_phase(Phase::Error(format!("{e:#}")));
        }
    }

    fn counts(&self) -> (u64, u64) {
        let (have, total) = self.progress();
        // Ohne Metadaten ist die Größe unbekannt, dann eine beliebige Zahl größer null melden.
        (self.downloaded.load(Relaxed), if total == 0 { BLOCK as u64 } else { total - have })
    }

    /// Öffnet die Dateien und prüft, was schon da ist.
    async fn load(self: Arc<Self>, meta: Meta, cancel: &CancellationToken) -> Result<()> {
        self.set_phase(Phase::Checking);
        let cancel = cancel.clone();
        tokio::task::spawn_blocking(move || {
            let meta = Arc::new(meta);
            let n = meta.pieces.len() as u32;
            let (storage, existed) = Storage::open(&self.dir, meta.clone(), self.skip.clone())?;
            self.plan(&meta);
            let want = self.st.lock().want.clone();
            {
                let mut s = self.st.lock();
                s.have = vec![false; n as usize];
                s.avail = vec![0; n as usize];
                s.have_bytes = 0;
            }
            if existed {
                for i in (0..n).filter(|i| want[*i as usize]) {
                    if cancel.is_cancelled() {
                        return Err(anyhow!("abgebrochen"));
                    }
                    if storage.verify(i) {
                        let mut s = self.st.lock();
                        s.have[i as usize] = true;
                        s.have_bytes += meta.piece_size(i) as u64;
                    }
                }
            }
            *self.loaded.lock() = Some(Arc::new(Loaded { meta, storage }));
            Ok(())
        })
        .await?
    }

    async fn session(self: &Arc<Self>, tun: &Arc<Tunnel>, dht: &Arc<Dht>, id: Announce, cancel: &CancellationToken) -> Result<()> {
        // Kurz warten, damit sich abgebrochene Verbindungen des alten Tunnels noch austragen.
        tokio::time::sleep(Duration::from_millis(200)).await;
        *self.warmup.lock() = Some(Instant::now());
        {
            // Neue IP, neues Glück: Fehlversuche von vorher zählen nicht.
            let mut s = self.st.lock();
            s.peers.retain(|_, p| !p.banned);
            s.peers.values_mut().for_each(|p| *p = Known::default());
        }
        let (meta_tx, mut meta_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(1);
        let (err_tx, mut err_rx) = tokio::sync::mpsc::channel::<anyhow::Error>(1);
        let mut bg = JoinSet::new();
        let mut peers = JoinSet::new();
        for url in self.source.lock().trackers.clone() {
            bg.spawn(self.clone().track(tun.clone(), url, id));
        }
        bg.spawn(self.clone().find_in_dht(tun.clone(), dht.clone()));

        let mut last = (Instant::now(), self.downloaded.load(Relaxed));
        // Kommt länger nichts an (Serverwechsel im VPN, Ruhezustand), alle bekannten Teilnehmer neu versuchen.
        let mut stalled = (Instant::now(), last.1);
        let mut patience = Duration::from_secs(30);
        loop {
            self.set_phase(if self.loaded.lock().is_some() { Phase::Downloading } else { Phase::Metadata });
            if self.complete() {
                return Ok(());
            }
            for addr in self.dial_list() {
                peers.spawn(peer::run(self.clone(), tun.clone(), addr, id.peer_id, meta_tx.clone(), err_tx.clone()));
            }
            while peers.try_join_next().is_some() {}
            let got = self.downloaded.load(Relaxed);
            if got != stalled.1 {
                stalled = (Instant::now(), got);
                patience = Duration::from_secs(30);
            } else if stalled.0.elapsed() > patience {
                stalled.0 = Instant::now();
                patience = (patience * 2).min(Duration::from_secs(600));
                self.retry_now();
            }
            if last.0.elapsed() >= Duration::from_secs(1) {
                let now = self.downloaded.load(Relaxed);
                let v = ((now - last.1) as f64 / last.0.elapsed().as_secs_f64()) as u64;
                let old = self.speed.load(Relaxed);
                self.speed.store((old * 2 + v) / 3, Relaxed);
                last = (Instant::now(), now);
            }
            tokio::select! {
                Some(raw) = meta_rx.recv(), if self.loaded.lock().is_none() => {
                    let meta = Meta::from_info(&raw)?;
                    {
                        let mut s = self.source.lock();
                        s.name = meta.name.clone();
                        s.meta = Some(meta.clone());
                    }
                    self.clone().load(meta, cancel).await?;
                    engine::save_metadata(self);
                }
                Some(e) = err_rx.recv() => return Err(e),
                _ = self.changed.notified() => {}
                _ = tokio::time::sleep(Duration::from_millis(500)) => {}
            }
        }
    }

    async fn track(self: Arc<Self>, tun: Arc<Tunnel>, url: String, mut a: Announce) {
        a.event = Event::Started;
        let mut backoff = 30;
        loop {
            (a.downloaded, a.left) = self.counts();
            let wait = match tracker::announce(&tun, &url, &a).await {
                Ok((interval, peers)) => {
                    self.network_works();
                    self.add_peers(peers);
                    a.event = Event::None;
                    backoff = 30;
                    interval.clamp(120, 3600)
                }
                Err(_) if self.warming_up() => 5,
                Err(_) => {
                    backoff = (backoff * 2).min(1800);
                    backoff
                }
            };
            tokio::time::sleep(Duration::from_secs(wait)).await;
        }
    }

    fn private(&self) -> bool {
        self.loaded.lock().as_ref().is_some_and(|l| l.meta.private)
    }

    async fn find_in_dht(self: Arc<Self>, tun: Arc<Tunnel>, dht: Arc<Dht>) {
        while !self.private() {
            let _ = dht.lookup(&tun, &self.info_hash, |p| {
                self.network_works();
                self.add_peers(p)
            }).await;
            let wait = if self.warming_up() { 5 } else if self.connected() < 10 { 30 } else { 300 };
            tokio::time::sleep(Duration::from_secs(wait)).await;
        }
    }

    pub fn add_peers(&self, list: Vec<SocketAddrV4>) {
        let mut s = self.st.lock();
        for a in list {
            if s.peers.len() < 5000 {
                s.peers.entry(a).or_default();
            }
        }
        drop(s);
        self.changed.notify_one();
    }

    pub fn add_pex(&self, list: Vec<SocketAddrV4>) {
        if !self.private() {
            self.add_peers(list);
        }
    }

    fn dial_list(&self) -> Vec<SocketAddrV4> {
        let mut s = self.st.lock();
        let free = MAX_PEERS.saturating_sub(s.peers.values().filter(|p| p.connected).count());
        let now = Instant::now();
        let ready = |p: &Known| !p.connected && !p.banned && p.retry.is_none_or(|r| r <= now);
        let mut c: Vec<_> = s.peers.iter().filter(|(_, p)| ready(p)).map(|(a, p)| (p.fails, *a)).collect();
        c.sort_unstable();
        c.truncate(free);
        for (_, a) in &c {
            s.peers.get_mut(a).unwrap().connected = true;
        }
        c.into_iter().map(|x| x.1).collect()
    }

    pub fn full(&self) -> bool {
        self.connected() >= MAX_PEERS
    }

    pub fn peer_left(&self, addr: SocketAddrV4, useful: bool) {
        let quick = self.warming_up();
        let mut s = self.st.lock();
        if let Some(p) = s.peers.get_mut(&addr) {
            p.connected = false;
            p.fails = if useful { 0 } else { p.fails + 1 };
            p.retry = Some(Instant::now() + Duration::from_secs(if quick { 5 } else if useful { 15 } else { 60 << p.fails.min(6) }));
        }
        drop(s);
        self.changed.notify_one();
    }

    pub fn avail(&self, pieces: impl Iterator<Item = u32>, add: bool) {
        let mut s = self.st.lock();
        for p in pieces {
            if let Some(a) = s.avail.get_mut(p as usize) {
                *a = if add { a.saturating_add(1) } else { a.saturating_sub(1) };
            }
        }
    }

    pub fn wants_any(&self, has: impl Fn(u32) -> bool) -> bool {
        let s = self.st.lock();
        s.have.iter().zip(&s.want).enumerate().any(|(i, (h, w))| !h && *w && has(i as u32))
    }

    /// Wählt bis zu `n` Blöcke: erst Angefangenes beenden, dann das seltenste Stück, am Schluss doppelt anfragen.
    pub fn pick(&self, meta: &Meta, has: impl Fn(u32) -> bool, mine: &HashSet<Block>, n: usize) -> Vec<Block> {
        let mut s = self.st.lock();
        let s = &mut *s;
        let mut out = vec![];
        let block = |piece: u32, i: usize| {
            let begin = i as u32 * BLOCK;
            Block { piece, begin, len: BLOCK.min(meta.piece_size(piece) - begin) }
        };
        for (&p, a) in s.active.iter_mut().filter(|(p, _)| has(**p)) {
            for (i, b) in a.blocks.iter_mut().enumerate() {
                if out.len() < n && *b == Some(0) {
                    *b = Some(1);
                    out.push(block(p, i));
                }
            }
        }
        let max_active = (256 << 20) / meta.piece_len as usize + 8;
        while out.len() < n && s.active.len() < max_active {
            let count = s.have.len();
            let shift = rand::random_range(0..count);
            let best = (0..count)
                .map(|i| ((i + shift) % count) as u32)
                .filter(|p| s.want[*p as usize] && !s.have[*p as usize] && !s.active.contains_key(p) && !s.verifying.contains(p) && has(*p))
                .min_by_key(|p| s.avail[*p as usize]);
            let Some(p) = best else { break };
            let size = meta.piece_size(p);
            let mut a = Active { blocks: vec![Some(0); size.div_ceil(BLOCK) as usize], data: vec![0; size as usize], from: HashSet::new() };
            for (i, b) in a.blocks.iter_mut().enumerate() {
                if out.len() < n {
                    *b = Some(1);
                    out.push(block(p, i));
                }
            }
            s.active.insert(p, a);
        }
        if out.is_empty() && mine.is_empty() {
            for (&p, a) in s.active.iter_mut().filter(|(p, _)| has(**p)) {
                for (i, b) in a.blocks.iter_mut().enumerate() {
                    if let Some(r) = b
                        && *r < 3
                        && out.len() < n.min(16)
                    {
                        *r += 1;
                        out.push(block(p, i));
                    }
                }
            }
        }
        out
    }

    pub fn release(&self, blocks: impl IntoIterator<Item = Block>) {
        let mut s = self.st.lock();
        for b in blocks {
            if let Some(Some(r)) = s.active.get_mut(&b.piece).and_then(|a| a.blocks.get_mut((b.begin / BLOCK) as usize)) {
                *r = r.saturating_sub(1);
            }
        }
    }

    /// Nimmt einen angefragten Block an. Ist das Stück komplett, wird es geprüft und gespeichert.
    pub fn on_block(self: &Arc<Self>, l: &Arc<Loaded>, b: Block, data: &[u8], from: SocketAddrV4, err: &tokio::sync::mpsc::Sender<anyhow::Error>) {
        self.downloaded.fetch_add(data.len() as u64, Relaxed);
        let mut s = self.st.lock();
        let Some(a) = s.active.get_mut(&b.piece) else { return };
        let slot = &mut a.blocks[(b.begin / BLOCK) as usize];
        if slot.take().is_none() {
            return; // hatte schon jemand anderes geliefert
        }
        a.data[b.begin as usize..][..data.len()].copy_from_slice(data);
        a.from.insert(from);
        if a.blocks.iter().any(Option::is_some) {
            return;
        }
        let a = s.active.remove(&b.piece).unwrap();
        s.verifying.insert(b.piece);
        drop(s);
        let (me, l, err) = (self.clone(), l.clone(), err.clone());
        tokio::task::spawn_blocking(move || {
            let ok = sha1(&a.data) == l.meta.pieces[b.piece as usize];
            let written = if ok { l.storage.write(b.piece, &a.data) } else { Ok(()) };
            let mut s = me.st.lock();
            s.verifying.remove(&b.piece);
            if !ok {
                for f in &a.from {
                    if let Some(p) = s.peers.get_mut(f) {
                        p.strikes += 1;
                        p.banned |= a.from.len() == 1 || p.strikes >= 3;
                    }
                }
            } else if written.is_ok() {
                s.have[b.piece as usize] = true;
                s.have_bytes += a.data.len() as u64;
            }
            drop(s);
            if let Err(e) = written {
                let _ = err.try_send(e.context("Speichern fehlgeschlagen"));
            }
            me.changed.notify_one();
        });
    }

    pub fn banned(&self, a: SocketAddrV4) -> bool {
        self.st.lock().peers.get(&a).is_some_and(|p| p.banned)
    }
}

/// Zufällige Kennung, bei jedem Tunnel neu, damit sich Sitzungen nicht verknüpfen lassen.
fn peer_id() -> Hash {
    let mut id: Hash = rand::random();
    id[..8].copy_from_slice(b"-EB0100-");
    id
}

#[cfg(test)]
mod tests {
    use super::*;
    fn torrent() -> (Torrent, Meta) {
        let raw = b"d6:lengthi40000e4:name1:a12:piece lengthi32768e6:pieces40:aaaaaaaaaaaaaaaaaaaabbbbbbbbbbbbbbbbbbbbe";
        let meta = Meta::from_info(raw).unwrap();
        let t = Torrent::new(Source { info_hash: [0; 20], name: "a".into(), trackers: vec![], meta: Some(meta.clone()) }, "/nirgends".into(), HashSet::new());
        *t.st.lock() = State { have: vec![false; 2], want: vec![true; 2], avail: vec![5, 1], ..Default::default() };
        (t, meta)
    }
    #[test]
    fn picks_rarest_first_then_everything_once_then_duplicates() {
        let (t, m) = torrent();
        let first = t.pick(&m, |_| true, &HashSet::new(), 1);
        assert_eq!(first, [Block { piece: 1, begin: 0, len: 40000 - 32768 }]);
        let rest = t.pick(&m, |_| true, &HashSet::new(), 10);
        assert_eq!(rest.len(), 2);
        assert!(rest.iter().all(|b| b.piece == 0));
        assert_eq!(t.pick(&m, |_| true, &HashSet::new(), 10).len(), 3); // Endspiel
        assert!(t.pick(&m, |_| true, &rest.iter().copied().collect(), 10).is_empty());
    }
    #[test]
    fn deselected_pieces_are_never_picked() {
        let (t, m) = torrent();
        t.st.lock().want = vec![true, false];
        assert!(t.pick(&m, |_| true, &HashSet::new(), 10).iter().all(|b| b.piece == 0));
        assert!(!t.wants_any(|p| p == 1) && !t.complete());
        t.st.lock().have[0] = true;
        assert!(t.complete());
    }
    #[test]
    fn released_blocks_are_picked_again() {
        let (t, m) = torrent();
        let all = t.pick(&m, |_| true, &HashSet::new(), 10);
        t.release(all.clone());
        assert_eq!(t.pick(&m, |p| p == 0, &HashSet::new(), 10).len(), 2);
        assert_eq!(all.len(), 3);
    }
}
