use crate::lang::t;
use crate::bencode::{self, Value};
use anyhow::{Context, Result, bail, ensure};
use sha1::{Digest, Sha1};
use std::collections::HashSet;
use std::path::PathBuf;

pub type Hash = [u8; 20];

pub fn hex(h: &[u8]) -> String {
    h.iter().map(|b| format!("{b:02x}")).collect()
}
pub fn sha1(d: &[u8]) -> Hash {
    Sha1::digest(d).into()
}

#[derive(Debug, Clone)]
pub struct FileEntry {
    pub path: PathBuf,
    pub offset: u64,
    pub len: u64,
    /// Padding between files (BEP 47), not written to disk.
    pub pad: bool,
}

#[derive(Debug, Clone)]
pub struct Meta {
    pub name: String,
    pub piece_len: u32,
    pub pieces: Vec<Hash>,
    pub files: Vec<FileEntry>,
    pub total: u64,
    pub private: bool,
    pub raw_info: Vec<u8>,
}

impl Meta {
    pub fn piece_size(&self, i: u32) -> u32 {
        let start = i as u64 * self.piece_len as u64;
        (self.total - start).min(self.piece_len as u64) as u32
    }

    /// Which pieces are needed if the files in `skip` (positions in `files`) are not wanted.
    pub fn wanted(&self, skip: &HashSet<usize>) -> Vec<bool> {
        let mut w = vec![false; self.pieces.len()];
        for (_, f) in self.files.iter().enumerate().filter(|(i, f)| !f.pad && f.len > 0 && !skip.contains(i)) {
            let first = f.offset / self.piece_len as u64;
            let last = (f.offset + f.len - 1) / self.piece_len as u64;
            w[first as usize..=last as usize].fill(true);
        }
        w
    }

    pub fn from_info(raw: &[u8]) -> Result<Meta> {
        let (v, _) = bencode::decode_prefix(raw)?;
        let name = safe_name(&v.get("name").and_then(Value::text).context(t("Torrent ohne Namen", "torrent has no name"))?);
        let piece_len = v.get("piece length").and_then(Value::int).context(t("Torrent ohne Stückgröße", "torrent has no piece size"))?;
        ensure!((1..=256 << 20).contains(&piece_len), t("ungültige Stückgröße", "invalid piece size"));
        let Some(p) = v.get("pieces").and_then(Value::bytes) else {
            bail!(t("reine BitTorrent-v2-Torrents werden nicht unterstützt", "pure BitTorrent v2 torrents are not supported"));
        };
        ensure!(p.len() % 20 == 0, t("beschädigte Prüfsummenliste", "damaged checksum list"));
        let pieces: Vec<Hash> = p.chunks_exact(20).map(|c| c.try_into().unwrap()).collect();

        let mut files = vec![];
        let mut total = 0u64;
        if let Some(len) = v.get("length").and_then(Value::int) {
            total = u64::try_from(len)?;
            files.push(FileEntry { path: PathBuf::from(&name), offset: 0, len: total, pad: false });
        } else {
            for f in v.get("files").and_then(Value::list).context(t("Torrent ohne Dateien", "torrent has no files"))? {
                let len = u64::try_from(f.get("length").and_then(Value::int).context(t("Datei ohne Länge", "file has no length"))?)?;
                let mut path = PathBuf::from(&name);
                let parts = f.get("path").and_then(Value::list).context(t("Datei ohne Pfad", "file has no path"))?;
                ensure!(!parts.is_empty(), t("Datei ohne Pfad", "file has no path"));
                for c in parts {
                    path.push(safe_name(&c.text().context(t("ungültiger Pfad", "invalid path"))?));
                }
                let pad = f.get("attr").and_then(Value::bytes).is_some_and(|a| a.contains(&b'p'));
                files.push(FileEntry { path, offset: total, len, pad });
                total = total.checked_add(len).context(t("Torrent zu groß", "torrent is too large"))?;
            }
        }
        ensure!(total > 0, t("leerer Torrent", "empty torrent"));
        ensure!(total.div_ceil(piece_len as u64) == pieces.len() as u64, t("Größe und Prüfsummen passen nicht zusammen", "size and checksums don't match"));
        let private = v.get("private").and_then(Value::int) == Some(1);
        Ok(Meta { name, piece_len: piece_len as u32, pieces, files, total, private, raw_info: raw.to_vec() })
    }
}

/// A path component from an untrusted torrent must never leave the target folder.
fn safe_name(s: &str) -> String {
    let s: String = s.chars().map(|c| if matches!(c, '/' | '\\' | ':') || c.is_control() { '_' } else { c }).collect();
    let s = s.trim();
    if s.is_empty() || s.chars().all(|c| c == '.') { "_".into() } else { s.into() }
}

/// What it takes to start a download. For magnet links `meta` is missing at first.
#[derive(Debug, Clone)]
pub struct Source {
    pub info_hash: Hash,
    pub name: String,
    pub trackers: Vec<String>,
    pub meta: Option<Meta>,
}

impl Source {
    pub fn from_torrent(data: &[u8]) -> Result<Source> {
        let (v, info) = bencode::decode_with_info(data).context(t("Das ist keine gültige Torrent-Datei", "This is not a valid torrent file"))?;
        let info = info.context(t("Das ist keine gültige Torrent-Datei", "This is not a valid torrent file"))?;
        let meta = Meta::from_info(info)?;
        let mut trackers: Vec<String> = v.get("announce").and_then(Value::text).into_iter().collect();
        for tier in v.get("announce-list").and_then(Value::list).unwrap_or_default() {
            trackers.extend(tier.list().unwrap_or_default().iter().filter_map(Value::text));
        }
        Ok(Source { info_hash: sha1(info), name: meta.name.clone(), trackers: dedup(trackers), meta: Some(meta) })
    }

    pub fn from_magnet(link: &str) -> Result<Source> {
        let u = url::Url::parse(link.trim()).context(t("Das ist kein gültiger Magnet-Link", "This is not a valid magnet link"))?;
        ensure!(u.scheme() == "magnet", t("Das ist kein Magnet-Link", "This is not a magnet link"));
        let (mut hash, mut name, mut trackers) = (None, None, vec![]);
        for (k, v) in u.query_pairs() {
            match &*k {
                "xt" => {
                    if let Some(h) = v.strip_prefix("urn:btih:") {
                        hash = Some(parse_hash(h)?);
                    }
                }
                "dn" => name = Some(safe_name(&v)),
                k if k == "tr" || k.starts_with("tr.") => trackers.push(v.into_owned()),
                _ => {}
            }
        }
        let info_hash = hash.context(t("Der Magnet-Link enthält keinen unterstützten Hash (btih)", "The magnet link has no supported hash (btih)"))?;
        Ok(Source { info_hash, name: name.unwrap_or_else(|| hex(&info_hash)), trackers: dedup(trackers), meta: None })
    }

    /// Storage format: a normal .torrent file, once the metadata is known.
    pub fn to_torrent(&self) -> Option<Vec<u8>> {
        let meta = self.meta.as_ref()?;
        let tiers = self.trackers.iter().map(|t| Value::List(vec![bencode::bytes(t)])).collect();
        let mut out = b"d13:announce-list".to_vec();
        out.extend(Value::List(tiers).encode());
        out.extend(b"4:info");
        out.extend(&meta.raw_info);
        out.push(b'e');
        Some(out)
    }
}

fn dedup(v: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    v.into_iter().filter(|t| seen.insert(t.clone())).take(50).collect()
}

fn parse_hash(s: &str) -> Result<Hash> {
    let out: Vec<u8> = match s.len() {
        40 if s.is_ascii() => (0..20).map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16)).collect::<Result<_, _>>()?,
        32 => {
            let (mut acc, mut bits, mut out) = (0u32, 0, vec![]);
            for c in s.to_ascii_uppercase().bytes() {
                let d = match c {
                    b'A'..=b'Z' => c - b'A',
                    b'2'..=b'7' => c - b'2' + 26,
                    _ => bail!(t("ungültiger Hash im Magnet-Link", "invalid hash in the magnet link")),
                };
                acc = (acc << 5 | d as u32) & 0xffff;
                bits += 5;
                if bits >= 8 {
                    bits -= 8;
                    out.push((acc >> bits) as u8);
                }
            }
            out
        }
        _ => bail!(t("ungültiger Hash im Magnet-Link", "invalid hash in the magnet link")),
    };
    out.try_into().map_err(|_| anyhow::anyhow!(t("ungültiger Hash im Magnet-Link", "invalid hash in the magnet link")))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn magnet_hex_and_base32_agree() {
        let a = Source::from_magnet("magnet:?xt=urn:btih:000102030405060708090a0b0c0d0e0f10111213&dn=a%20b&tr=udp%3A%2F%2Fx%3A1").unwrap();
        let b = Source::from_magnet("magnet:?xt=urn:btih:AAAQEAYEAUDAOCAJBIFQYDIOB4IBCEQT").unwrap();
        assert_eq!(a.info_hash, b.info_hash);
        assert_eq!((a.name.as_str(), a.trackers[0].as_str()), ("a b", "udp://x:1"));
        assert!(Source::from_magnet("https://example.com").is_err());
    }
    #[test]
    fn paths_cannot_escape() {
        let raw = b"d5:filesld6:lengthi3e4:pathl2:..10:/etc/passweee4:name2:..12:piece lengthi16384e6:pieces20:aaaaaaaaaaaaaaaaaaaae";
        let m = Meta::from_info(raw).unwrap();
        assert_eq!(m.files[0].path, PathBuf::from("_/_/_etc_passw"));
    }
}
