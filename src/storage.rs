use crate::lang::t;
use crate::tf;
use crate::meta::{Meta, sha1};
use anyhow::{Context, Result, bail};
use parking_lot::Mutex;
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct Storage {
    dir: PathBuf,
    meta: Arc<Meta>,
    skip: HashSet<usize>,
    lock: Mutex<()>,
}

impl Storage {
    /// Creates missing files, except those in `skip`. The bool says if something was there before (then a check is worthwhile).
    pub fn open(dir: &Path, meta: Arc<Meta>, skip: HashSet<usize>) -> Result<(Storage, bool)> {
        let real = || meta.files.iter().enumerate().filter(|(i, f)| !f.pad && !skip.contains(i)).map(|(_, f)| f);
        // Check everything first, then create: other files with the same name are never changed.
        let mut existed = false;
        for f in real() {
            let p = dir.join(&f.path);
            if let Ok(m) = fs::metadata(&p) {
                if !m.is_file() || m.len() != f.len {
                    bail!(tf!("„{}“ gibt es im Zielordner schon mit anderer Größe", "“{}” already exists in the target folder with a different size", f.path.display()));
                }
                existed = true;
            }
        }
        for f in real() {
            let p = dir.join(&f.path);
            fs::create_dir_all(p.parent().unwrap()).context(t("Zielordner kann nicht angelegt werden", "Can't create the target folder"))?;
            if !p.exists() {
                OpenOptions::new().write(true).create_new(true).open(&p)?.set_len(f.len)?;
            }
        }
        Ok((Storage { dir: dir.into(), meta, skip, lock: Mutex::new(()) }, existed))
    }

    fn each(&self, piece: u32, mut op: impl FnMut(Option<&Path>, u64, std::ops::Range<usize>) -> Result<()>) -> Result<()> {
        let start = piece as u64 * self.meta.piece_len as u64;
        let end = start + self.meta.piece_size(piece) as u64;
        for (i, f) in self.meta.files.iter().enumerate() {
            let (a, b) = (start.max(f.offset), end.min(f.offset + f.len));
            if a < b && !f.pad {
                let path = (!self.skip.contains(&i)).then(|| self.dir.join(&f.path));
                op(path.as_deref(), a - f.offset, (a - start) as usize..(b - start) as usize)?;
            }
        }
        Ok(())
    }

    pub fn write(&self, piece: u32, data: &[u8]) -> Result<()> {
        let _g = self.lock.lock();
        self.each(piece, |path, off, r| {
            let Some(path) = path else { return Ok(()) };
            let mut f = OpenOptions::new().write(true).open(path).with_context(|| tf!("{} fehlt", "{} is missing", path.display()))?;
            f.seek(SeekFrom::Start(off))?;
            Ok(f.write_all(&data[r])?)
        })
    }

    /// Checks a saved piece against its checksum. If it reaches into a deselected file,
    /// that part is not on disk, so the piece counts as missing and is downloaded again.
    pub fn verify(&self, piece: u32) -> bool {
        let mut buf = vec![0; self.meta.piece_size(piece) as usize];
        self.each(piece, |path, off, r| {
            let mut f = fs::File::open(path.context(t("abgewählt", "not selected"))?)?;
            f.seek(SeekFrom::Start(off))?;
            Ok(f.read_exact(&mut buf[r])?)
        })
        .is_ok()
            && sha1(&buf) == self.meta.pieces[piece as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta::FileEntry;
    fn tmp(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("einbahn-{n}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }
    fn none() -> HashSet<usize> {
        HashSet::new()
    }
    fn meta() -> Arc<Meta> {
        let f = |p: &str, offset, len, pad| FileEntry { path: p.into(), offset, len, pad };
        Arc::new(Meta {
            name: "x".into(), piece_len: 8, total: 20, private: false, raw_info: vec![],
            pieces: vec![sha1(b"aaaaa\0\0\0"), sha1(b"bbbbbbbb"), sha1(b"bbbb")],
            files: vec![f("x/a", 0, 5, false), f("x/pad", 5, 3, true), f("x/b", 8, 12, false)],
        })
    }
    #[test]
    fn writes_across_files_and_verifies() {
        let d = tmp("rw");
        let (s, existed) = Storage::open(&d, meta(), none()).unwrap();
        assert!(!existed && !s.verify(0));
        s.write(0, b"aaaaa\0\0\0").unwrap();
        s.write(1, b"bbbbbbbb").unwrap();
        s.write(2, b"bbbb").unwrap();
        assert!((0..3).all(|i| s.verify(i)));
        assert_eq!(fs::read(d.join("x/a")).unwrap(), b"aaaaa");
        assert!(!d.join("x/pad").exists());
        assert!(Storage::open(&d, meta(), none()).unwrap().1);
        fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn deselected_files_are_never_created() {
        let d = tmp("skip");
        let m = meta();
        assert_eq!(m.wanted(&HashSet::from([0])), [false, true, true]);
        assert_eq!(m.wanted(&HashSet::from([2])), [true, false, false]);
        assert_eq!(m.wanted(&none()), [true; 3]);
        let (s, _) = Storage::open(&d, m, HashSet::from([2])).unwrap();
        s.write(0, b"aaaaa\0\0\0").unwrap();
        s.write(1, b"bbbbbbbb").unwrap();
        assert!(s.verify(0) && !s.verify(1));
        assert!(d.join("x/a").exists() && !d.join("x/b").exists());
        fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn never_touches_a_foreign_file() {
        let d = tmp("foreign");
        fs::create_dir_all(d.join("x")).unwrap();
        fs::write(d.join("x/b"), b"important").unwrap();
        assert!(Storage::open(&d, meta(), none()).is_err());
        assert_eq!(fs::read(d.join("x/b")).unwrap(), b"important");
        assert!(!d.join("x/a").exists());
        fs::remove_dir_all(d).unwrap();
    }
}
