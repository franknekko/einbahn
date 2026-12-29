//! Manages the list of torrents and the saved state.
use crate::lang::{german, t};
use crate::dht::Dht;
use crate::meta::{Meta, Source, hex};
use crate::net::http_get;
use crate::torrent::{Phase, Torrent};
use crate::vpn::{self, Tunnel};
use anyhow::{Context, Result, bail};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::net::SocketAddrV4;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

pub type VpnRx = watch::Receiver<Option<Arc<Tunnel>>>;

#[derive(Serialize, Deserialize, Default)]
struct Saved {
    folder: Option<PathBuf>,
    torrents: Vec<SavedTorrent>,
}
#[derive(Serialize, Deserialize)]
struct SavedTorrent {
    hash: String,
    magnet: Option<String>,
    dir: PathBuf,
    paused: bool,
    done: bool,
    #[serde(default)]
    skip: Vec<usize>,
}

pub struct Engine {
    rt: Handle,
    data: PathBuf,
    folder: Mutex<PathBuf>,
    torrents: Mutex<Vec<Arc<Torrent>>>,
    vpn: VpnRx,
    dht: Arc<Dht>,
    exit: Arc<Mutex<Option<Exit>>>,
}

/// How others see us: the address and, if known, the two-letter country code.
#[derive(Clone, Debug, PartialEq)]
pub struct Exit {
    pub ip: String,
    pub country: Option<String>,
}

impl Exit {
    fn parse(text: &str) -> Option<Exit> {
        let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('='));
        let ip: std::net::IpAddr = get("ip")?.trim().parse().ok()?;
        // XX means unknown, T1 is Tor
        let country = get("loc").filter(|c| c.len() == 2 && c.bytes().all(|b| b.is_ascii_uppercase()) && *c != "XX");
        Some(Exit { ip: ip.to_string(), country: country.map(Into::into) })
    }
}

pub struct Row {
    pub torrent: Arc<Torrent>,
    pub name: String,
    pub phase: Phase,
    pub have: u64,
    pub total: u64,
    pub speed: u64,
    pub peers: usize,
}

static META_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Stores the metadata found through a magnet link, so it isn't searched again after a restart.
pub(crate) fn save_metadata(t: &Torrent) {
    if let (Some(dir), Some(d)) = (META_DIR.get(), t.source.lock().to_torrent()) {
        let _ = write_atomic(&dir.join(hex(&t.info_hash) + ".torrent"), &d);
    }
}

fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, data)?;
    Ok(fs::rename(tmp, path)?)
}

impl Engine {
    /// Must be called inside a Tokio runtime.
    pub fn start(data: PathBuf, default_folder: PathBuf, dht_nodes: Vec<SocketAddrV4>) -> Result<Arc<Engine>> {
        let meta_dir = data.join("torrents");
        fs::create_dir_all(&meta_dir).context(t("Datenordner kann nicht angelegt werden", "Can't create the data folder"))?;
        let _ = META_DIR.set(meta_dir);
        let saved: Saved = fs::read(data.join("state.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let e = Arc::new(Engine {
            rt: Handle::current(),
            folder: Mutex::new(saved.folder.unwrap_or(default_folder)),
            torrents: Default::default(),
            vpn: vpn::watch(),
            dht: Arc::new(Dht::new(dht_nodes)),
            exit: Default::default(),
            data,
        });
        for s in saved.torrents {
            let file = fs::read(e.meta_file(&s.hash)).ok().and_then(|b| Source::from_torrent(&b).ok());
            let Some(src) = file.or_else(|| Source::from_magnet(s.magnet.as_deref()?).ok()) else { continue };
            let t = Arc::new(Torrent::new(src, s.dir, s.skip.into_iter().collect()));
            e.torrents.lock().push(t.clone());
            if s.done {
                t.set_phase(Phase::Done);
            } else if !s.paused {
                e.resume(&t);
            }
        }
        e.watch_exit();
        Ok(e)
    }

    /// Asks through the tunnel which address others see. Done regularly, because a VPN app can switch
    /// servers without a visible change of the tunnel.
    fn watch_exit(&self) {
        let (mut vpn, slot) = (self.vpn.clone(), self.exit.clone());
        self.rt.spawn(async move {
            loop {
                let tun = vpn.borrow_and_update().clone();
                *slot.lock() = None;
                let ask = async {
                    let Some(tun) = tun else { return std::future::pending().await };
                    loop {
                        let mut now = None;
                        for host in ["1.1.1.1", "www.cloudflare.com"] {
                            if let Ok(b) = http_get(&tun, &format!("https://{host}/cdn-cgi/trace")).await {
                                now = Exit::parse(&String::from_utf8_lossy(&b));
                            }
                            if now.is_some() {
                                break;
                            }
                        }
                        let wait = if now.is_some() { 60 } else { 10 };
                        *slot.lock() = now;
                        tokio::time::sleep(Duration::from_secs(wait)).await;
                    }
                };
                tokio::select! {
                    r = vpn.changed() => if r.is_err() { return },
                    () = ask => {}
                }
            }
        });
    }

    fn meta_file(&self, hash: &str) -> PathBuf {
        self.data.join("torrents").join(format!("{hash}.torrent"))
    }

    pub fn tunnel(&self) -> Option<Arc<Tunnel>> {
        self.vpn.borrow().clone().filter(|t| !t.gone.is_cancelled())
    }
    pub fn exit(&self) -> Option<Exit> {
        self.exit.lock().clone()
    }
    pub fn folder(&self) -> PathBuf {
        self.folder.lock().clone()
    }
    pub fn set_folder(&self, p: PathBuf) {
        *self.folder.lock() = p;
        self.save();
    }

    pub fn add_file(self: &Arc<Self>, path: &Path) -> Result<()> {
        self.add(read_torrent(path)?, HashSet::new())
    }
    pub fn add_magnet(self: &Arc<Self>, link: &str) -> Result<()> {
        self.add(Source::from_magnet(link)?, HashSet::new())
    }
    /// `skip`: positions of the files that should not be downloaded.
    pub fn add(self: &Arc<Self>, src: Source, skip: HashSet<usize>) -> Result<()> {
        let mut list = self.torrents.lock();
        if list.iter().any(|t| t.info_hash == src.info_hash) {
            bail!(t("Dieser Torrent ist schon in der Liste", "This torrent is already in the list"));
        }
        let t = Arc::new(Torrent::new(src, self.folder(), skip));
        save_metadata(&t);
        list.push(t.clone());
        drop(list);
        self.resume(&t);
        self.save();
        Ok(())
    }

    pub fn resume(self: &Arc<Self>, t: &Arc<Torrent>) {
        let mut stop = t.stop.lock();
        stop.cancel();
        *stop = CancellationToken::new();
        t.set_phase(Phase::WaitingForVpn);
        let run = t.clone().run(self.vpn.clone(), self.dht.clone(), stop.clone());
        let me = Arc::downgrade(self);
        self.rt.spawn(async move {
            run.await;
            if let Some(e) = me.upgrade() {
                e.save(); // finished: remember for the next start
            }
        });
    }
    pub fn pause(&self, t: &Torrent) {
        t.stop.lock().cancel();
        t.speed.store(0, Relaxed);
        t.set_phase(Phase::Paused);
        self.save();
    }
    /// Removes only the entry. Downloaded files stay where they are.
    pub fn remove(&self, t: &Arc<Torrent>) {
        t.stop.lock().cancel();
        self.torrents.lock().retain(|x| !Arc::ptr_eq(x, t));
        let _ = fs::remove_file(self.meta_file(&hex(&t.info_hash)));
        self.save();
    }

    pub fn has(&self, src: &Source) -> bool {
        self.torrents.lock().iter().any(|t| t.info_hash == src.info_hash)
    }

    /// Removes the entry and moves its files to the Trash. Other files in the same folder stay.
    pub fn trash(&self, t: &Arc<Torrent>) -> Result<()> {
        t.stop.lock().cancel();
        let targets = t.source.lock().meta.as_ref().map_or(vec![], |m| own_paths(&t.dir, m, &t.skip));
        if !targets.is_empty() {
            #[allow(unused_mut)]
            let mut bin = trash::TrashContext::default();
            #[cfg(target_os = "macos")]
            trash::macos::TrashContextExtMacos::set_delete_method(&mut bin, trash::macos::DeleteMethod::NsFileManager);
            if let Err(e) = bin.delete_all(&targets) {
                if *t.phase.lock() != Phase::Done {
                    t.set_phase(Phase::Paused);
                }
                return Err(e).context(crate::lang::t("Konnte die Dateien nicht in den Papierkorb legen", "Couldn't move the files to the Trash"));
            }
        }
        self.remove(t);
        Ok(())
    }

    pub fn rows(&self) -> Vec<Row> {
        let list = self.torrents.lock().clone();
        list.into_iter()
            .map(|t| {
                let phase = t.phase.lock().clone();
                let (mut have, total) = t.progress();
                if phase == Phase::Done {
                    have = total;
                }
                let name = t.source.lock().name.clone();
                Row { name, phase, have, total, speed: t.speed.load(Relaxed), peers: t.connected(), torrent: t }
            })
            .collect()
    }

    pub fn save(&self) {
        let torrents = self
            .torrents
            .lock()
            .iter()
            .map(|t| {
                let s = t.source.lock();
                let phase = t.phase.lock().clone();
                let magnet = s.meta.is_none().then(|| {
                    let q = url::form_urlencoded::Serializer::new(String::new()).append_pair("dn", &s.name).extend_pairs(s.trackers.iter().map(|t| ("tr", t))).finish();
                    format!("magnet:?xt=urn:btih:{}&{q}", hex(&t.info_hash))
                });
                SavedTorrent { hash: hex(&t.info_hash), magnet, dir: t.dir.clone(), paused: phase == Phase::Paused, done: phase == Phase::Done, skip: t.skip.iter().copied().collect() }
            })
            .collect();
        let saved = Saved { folder: Some(self.folder()), torrents };
        let _ = write_atomic(&self.data.join("state.json"), &serde_json::to_vec_pretty(&saved).unwrap());
    }
}

/// The whole folder if it holds only our files, otherwise exactly our files.
fn own_paths(dir: &Path, m: &Meta, skip: &HashSet<usize>) -> Vec<PathBuf> {
    let ours: HashSet<PathBuf> = m.files.iter().enumerate().filter(|(i, f)| !f.pad && !skip.contains(i)).map(|(_, f)| dir.join(&f.path)).filter(|p| p.is_file()).collect();
    fn only(p: &Path, ours: &HashSet<PathBuf>) -> bool {
        let Ok(list) = fs::read_dir(p) else { return false };
        list.into_iter().all(|e| {
            e.is_ok_and(|e| match e.file_type() {
                Ok(t) if t.is_dir() => only(&e.path(), ours),
                _ => ours.contains(&e.path()) || e.file_name() == ".DS_Store",
            })
        })
    }
    let root = dir.join(&m.name);
    if !ours.is_empty() && root.is_dir() && !root.is_symlink() && only(&root, &ours) {
        return vec![root];
    }
    ours.into_iter().collect()
}

pub fn read_torrent(path: &Path) -> Result<Source> {
    if fs::metadata(path).context(t("Datei nicht lesbar", "Can't read the file"))?.len() > 64 << 20 {
        bail!(t("Das ist keine Torrent-Datei", "This is not a torrent file"));
    }
    Source::from_torrent(&fs::read(path).context(t("Datei nicht lesbar", "Can't read the file"))?)
}

pub fn human(b: u64) -> String {
    let (mut v, mut u) = (b as f64, 0);
    while v >= 1000.0 && u < 4 {
        v /= 1000.0;
        u += 1;
    }
    let s = if u == 0 { format!("{b}") } else { format!("{v:.1}") };
    format!("{} {}", if german() { s.replace('.', ",") } else { s }, ["B", "KB", "MB", "GB", "TB"][u])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trash_spares_foreign_files() {
        let raw = b"d5:filesld6:lengthi3e4:pathl1:aeed6:lengthi3e4:pathl1:beee4:name1:x12:piece lengthi16384e6:pieces20:aaaaaaaaaaaaaaaaaaaae";
        let m = Meta::from_info(raw).unwrap();
        let d = std::env::temp_dir().join(format!("einbahn-trash-{}", std::process::id()));
        fs::create_dir_all(d.join("x")).unwrap();
        assert!(own_paths(&d, &m, &HashSet::new()).is_empty());
        fs::write(d.join("x/a"), "aaa").unwrap();
        fs::write(d.join("x/b"), "bbb").unwrap();
        assert_eq!(own_paths(&d, &m, &HashSet::new()), [d.join("x")]);
        assert_eq!(own_paths(&d, &m, &HashSet::from([1])), [d.join("x/a")]);
        fs::write(d.join("x/other"), "?").unwrap();
        assert_eq!(own_paths(&d, &m, &HashSet::new()).len(), 2);
        fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn reads_ip_and_country() {
        let e = |t| Exit::parse(t).map(|e| (e.ip, e.country));
        assert_eq!(e("fl=1\nh=1.1.1.1\nip=203.0.113.7\nts=1\nloc=NL\ntls=TLSv1.3\n"), Some(("203.0.113.7".into(), Some("NL".into()))));
        assert_eq!(e("ip=203.0.113.7\nloc=T1"), Some(("203.0.113.7".into(), None)));
        assert_eq!(e("ip=<html>"), None);
        assert_eq!(e(""), None);
    }
}
