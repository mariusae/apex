//! Chunks and manifests on disk, by their names: `ROOT/ab/abcd…`. A
//! store is a cache -- what it holds can be had again, from the file or
//! from the other side -- kept under a size, those used longest ago let
//! go first (a file's modified time is when it was last used). What is
//! read is checked against its name: a damaged chunk is let go and is
//! not there.
//!
//! Not all of it can be had again: a version made here and not yet
//! put is nowhere else. Whoever names such versions pins them (`pin`,
//! a file `ROOT/WHO.pins` of their ids), and a pinned version is not
//! let go by anyone trimming the directory, whatever the size.
//!
//! Many threads may use one store; many stores one directory (a file is
//! written whole under another name and moved into place).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use crate::{Hash, Manifest};

/// How long a pin holds without being said again (`Store::pin`).
pub const PIN_FOR: std::time::Duration = std::time::Duration::from_secs(90 * 86400);

pub struct Store {
    root: PathBuf,
    /// The most it holds, in bytes.
    cap: u64,
    /// What it holds, as far as this one knows (others may write to the
    /// same directory: it is counted again when it is trimmed).
    held: std::sync::Arc<Mutex<u64>>,
}

/// Where this user's store is kept on this machine: the platform's
/// caches, under `apex/blobs`.
pub fn default_root() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    if cfg!(target_os = "macos") {
        return home.join("Library/Caches/apex/blobs");
    }
    match std::env::var_os("XDG_CACHE_HOME").filter(|v| !v.is_empty()) {
        Some(c) => PathBuf::from(c).join("apex/blobs"),
        None => home.join(".cache/apex/blobs"),
    }
}

impl Store {
    /// The store at `root`, made if it is not there, holding at most
    /// `cap` bytes.
    /// What it holds already is counted on a thread of its own: a
    /// store of many chunks is not walked before it is used.
    pub fn open(root: impl Into<PathBuf>, cap: u64) -> io::Result<Store> {
        let root = root.into();
        fs::create_dir_all(&root)?;
        let s = Store { root: root.clone(), cap, held: Default::default() };
        let held = s.held.clone();
        std::thread::spawn(move || {
            let n: u64 = files(&root).iter().map(|(_, n, _)| n).sum();
            *held.lock().unwrap() += n;
        });
        Ok(s)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn path(&self, h: &Hash) -> PathBuf {
        let hex = h.hex();
        self.root.join(&hex[..2]).join(hex)
    }

    pub fn has(&self, h: &Hash) -> bool {
        self.path(h).exists()
    }

    /// What is named `h`, if it is here and is what its name says (used
    /// now, as far as letting go goes).
    pub fn get(&self, h: &Hash) -> Option<Vec<u8>> {
        let p = self.path(h);
        let bytes = fs::read(&p).ok()?;
        if Hash::of(&bytes) != *h {
            let _ = fs::remove_file(&p);
            return None;
        }
        let _ = fs::File::options().append(true).open(&p).and_then(|f| f.set_modified(SystemTime::now()));
        Some(bytes)
    }

    /// `bytes` kept, by their hash.
    pub fn put(&self, bytes: &[u8]) -> io::Result<Hash> {
        let h = Hash::of(bytes);
        self.put_as(&h, bytes)?;
        Ok(h)
    }

    /// `bytes` kept as `h`, which must be their hash.
    pub fn put_as(&self, h: &Hash, bytes: &[u8]) -> io::Result<()> {
        if Hash::of(bytes) != *h {
            return Err(io::Error::new(io::ErrorKind::InvalidData, format!("{h:?}: not what was sent")));
        }
        let p = self.path(h);
        if p.exists() {
            return Ok(());
        }
        fs::create_dir_all(p.parent().expect("in a directory"))?;
        let tmp = p.with_extension(format!("{}.{:?}", std::process::id(), std::thread::current().id()).replace(['(', ')'], ""));
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, &p)?;
        let over = {
            let mut held = self.held.lock().unwrap();
            *held += bytes.len() as u64;
            *held > self.cap
        };
        if over {
            self.trim();
        }
        Ok(())
    }

    /// `bytes` kept as a version: its chunks, and its manifest. Its id
    /// and manifest.
    pub fn add(&self, bytes: &[u8]) -> io::Result<(Hash, Manifest)> {
        let (m, parts) = Manifest::of(bytes);
        for (h, b) in parts {
            self.put_as(&h, b)?;
        }
        let id = self.put(&m.encode())?;
        Ok((id, m))
    }

    /// Version `id`'s manifest, if it is here.
    pub fn manifest(&self, id: &Hash) -> Option<Manifest> {
        Manifest::decode(&self.get(id)?)
    }

    /// What of version `id` is not here: its manifest, or the chunks it
    /// names that are not.
    pub fn missing(&self, id: &Hash) -> Vec<Hash> {
        match self.manifest(id) {
            None => vec![*id],
            Some(m) => {
                let mut out: Vec<Hash> = m.chunks.iter().map(|(h, _)| *h).filter(|h| !self.has(h)).collect();
                out.dedup();
                out
            }
        }
    }

    /// Version `id`, whole, if all of it is here.
    pub fn read(&self, id: &Hash) -> Option<Vec<u8>> {
        let m = self.manifest(id)?;
        let mut out = Vec::with_capacity(m.len() as usize);
        for (h, n) in &m.chunks {
            let b = self.get(h)?;
            if b.len() != *n as usize {
                return None;
            }
            out.extend_from_slice(&b);
        }
        Some(out)
    }

    /// Bytes `from..to` of version `id` (to its end at most), if the
    /// chunks they are in are here.
    pub fn read_range(&self, id: &Hash, from: u64, to: u64) -> Option<Vec<u8>> {
        let m = self.manifest(id)?;
        let to = to.min(m.len());
        let mut out = Vec::new();
        for (at, h, _) in m.covering(from, to) {
            let b = self.get(&h)?;
            let s = from.saturating_sub(at) as usize;
            let e = ((to - at) as usize).min(b.len());
            out.extend_from_slice(&b[s..e]);
        }
        Some(out)
    }

    fn files(&self) -> Vec<(PathBuf, u64, SystemTime)> {
        files(&self.root)
    }

    /// `who` (a name of its own, the same each time it runs) holds
    /// versions `ids` and no others: none of their chunks is let go
    /// while it does. None: it holds nothing. To be said again at
    /// least every `PIN_FOR`: one not said for that long is taken to be
    /// of a holder that is no more, and is dropped.
    pub fn pin(&self, who: &str, ids: &[Hash]) -> io::Result<()> {
        let p = self.root.join(format!("{who}.pins"));
        if ids.is_empty() {
            return match fs::remove_file(&p) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        let text: String = ids.iter().map(|h| h.hex() + "\n").collect();
        // (written anew though it says the same: it is said now)
        let tmp = self.root.join(format!("{who}.pins.{}", std::process::id()));
        fs::write(&tmp, text)?;
        fs::rename(&tmp, &p)
    }

    /// The names of everything pinned, by anyone: the versions'
    /// manifests and their chunks.
    fn pinned(&self) -> std::collections::HashSet<String> {
        let mut out = std::collections::HashSet::new();
        for f in fs::read_dir(&self.root).into_iter().flatten().flatten() {
            if f.path().extension().is_none_or(|e| e != "pins") {
                continue;
            }
            if f.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|d| d > PIN_FOR)) {
                let _ = fs::remove_file(f.path());
                continue;
            }
            for id in fs::read_to_string(f.path()).unwrap_or_default().lines().filter_map(Hash::parse) {
                if !out.insert(id.hex()) {
                    continue;
                }
                // (read where it lies, and not as used: a pin does not
                // make a version newer than it is)
                let m = fs::read(self.path(&id)).ok().and_then(|b| Manifest::decode(&b));
                out.extend(m.iter().flat_map(|m| m.chunks.iter().map(|(h, _)| h.hex())));
            }
        }
        out
    }

    /// Under its cap again, by three quarters of it: those used longest
    /// ago let go first, and nothing pinned (`pin`).
    pub fn trim(&self) {
        let mut files = self.files();
        let mut held: u64 = files.iter().map(|(_, n, _)| n).sum();
        let goal = self.cap / 4 * 3;
        files.sort_by_key(|(_, _, t)| *t);
        let pinned = self.pinned();
        for (p, n, _) in files {
            if held <= goal {
                break;
            }
            if p.file_name().and_then(|n| n.to_str()).is_some_and(|n| pinned.contains(n)) {
                continue;
            }
            if fs::remove_file(&p).is_ok() {
                held -= n;
            }
        }
        *self.held.lock().unwrap() = held;
    }
}

/// Every file kept under `root`, with its length and when it was last
/// used.
fn files(root: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
    let mut out = Vec::new();
    for d in fs::read_dir(root).into_iter().flatten().flatten() {
        for f in fs::read_dir(d.path()).into_iter().flatten().flatten() {
            if let Ok(m) = f.metadata() {
                out.push((f.path(), m.len(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH)));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("apex-blob-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        p
    }

    fn noise(n: usize, seed: u64) -> Vec<u8> {
        let mut x = seed;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect()
    }

    #[test]
    fn a_version_is_kept_and_read_back_whole_or_in_part() {
        let root = scratch("keep");
        let s = Store::open(&root, 1 << 30).unwrap();
        let bytes = noise(1 << 20, 7);
        let (id, m) = s.add(&bytes).unwrap();
        assert_eq!(s.manifest(&id), Some(m));
        assert!(s.missing(&id).is_empty());
        assert_eq!(s.read(&id).unwrap(), bytes);
        assert_eq!(s.read_range(&id, 70_000, 200_000).unwrap(), &bytes[70_000..200_000]);
        assert_eq!(s.read_range(&id, 1_000_000, u64::MAX).unwrap(), &bytes[1_000_000..]);
        // what another store has not got, it says it has not
        let other = Store::open(scratch("other"), 1 << 30).unwrap();
        assert_eq!(other.missing(&id), vec![id]);
        other.put_as(&id, &s.get(&id).unwrap()).unwrap();
        assert_eq!(other.missing(&id).len(), s.manifest(&id).unwrap().chunks.len());
        // and takes nothing for what it is not
        assert!(other.put_as(&id, b"something else").is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_damaged_chunk_is_not_there() {
        let root = scratch("damage");
        let s = Store::open(&root, 1 << 30).unwrap();
        let h = s.put(b"apex").unwrap();
        fs::write(s.path(&h), b"apeX").unwrap();
        assert_eq!(s.get(&h), None);
        assert!(!s.has(&h));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn past_its_cap_it_lets_go_of_what_was_used_longest_ago() {
        let root = scratch("cap");
        let s = Store::open(&root, 110_000).unwrap();
        let old = s.put(&noise(40_000, 8)).unwrap();
        let used = s.put(&noise(40_000, 9)).unwrap();
        let p = s.path(&old);
        let long_ago = SystemTime::now() - std::time::Duration::from_secs(3600);
        fs::File::options().append(true).open(&p).unwrap().set_modified(long_ago).unwrap();
        fs::File::options().append(true).open(s.path(&used)).unwrap().set_modified(long_ago + std::time::Duration::from_secs(60)).unwrap();
        // used now: newest
        s.get(&used).unwrap();
        let new = s.put(&noise(40_000, 10)).unwrap();
        assert!(!s.has(&old), "the oldest goes");
        assert!(s.has(&used) && s.has(&new));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_pinned_version_is_not_let_go_however_long_ago_it_was_used() {
        let root = scratch("pin");
        let s = Store::open(&root, 110_000).unwrap();
        let (kept, m) = s.add(&noise(40_000, 11)).unwrap();
        let (loose, _) = s.add(&noise(40_000, 12)).unwrap();
        let long_ago = SystemTime::now() - std::time::Duration::from_secs(3600);
        for (p, _, _) in s.files() {
            fs::File::options().append(true).open(&p).unwrap().set_modified(long_ago).unwrap();
        }
        s.pin("me", &[kept]).unwrap();
        // another store on the directory trims it: the pin is the directory's
        let other = Store::open(&root, 110_000).unwrap();
        other.put(&noise(40_000, 13)).unwrap();
        other.trim();
        assert!(s.read(&kept).is_some(), "all of the pinned version is here");
        assert!(m.chunks.iter().all(|(h, _)| s.has(h)));
        assert!(s.read(&loose).is_none(), "and the one nobody holds went first");
        // let go of: as any other
        s.pin("me", &[]).unwrap();
        for (p, _, _) in s.files() {
            fs::File::options().append(true).open(&p).unwrap().set_modified(long_ago).unwrap();
        }
        other.put(&noise(60_000, 14)).unwrap();
        other.put(&noise(60_000, 15)).unwrap();
        other.trim();
        assert!(s.read(&kept).is_none());
        let _ = fs::remove_dir_all(&root);
    }
}
