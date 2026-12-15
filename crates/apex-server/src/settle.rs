//! A file that changed, read once it is whole (DESIGN.md "Bytes"). A
//! program that writes a PDF over the one there empties it and writes it
//! for as long as it takes -- LaTeX, seconds, with pauses -- and the
//! watcher tells of every part of that: read at each, it is a file that
//! does not draw, or one of fewer pages, over and over, and each a
//! version kept and sent. So one thread looks at a file that changed
//! until it is done with, and it is read then, once, there: never on
//! the daemon's own, which every session waits for.
//!
//! A PDF and a PNG say where they end, so one put in place whole is read
//! at once, and one half written is known for it however long the pause.
//! Anything else is whole when it has stopped changing.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use apex_blob::wire::Said;
use apex_blob::{Hash, Store};

/// How often a file being written is looked at, and how long one that
/// does not say where it ends is to be still to be whole.
const QUIET: Duration = Duration::from_millis(80);
/// How long a file that is gone is waited for: one taken away to be
/// written anew is back by then.
const GONE: Duration = Duration::from_secs(1);
/// How long a file that has not come to its end is waited for, from
/// when it last changed.
const UNFINISHED: Duration = Duration::from_secs(10);
/// How long one that never is still goes unread.
const RESTLESS: Duration = Duration::from_secs(2);
/// How near a file's end the mark of it is (a PDF's may have a little
/// after it; readers look this far).
const TAIL: u64 = 1024;

/// A file as it was when looked at: when changed, how long, and which
/// (one put in its place is another). None: there is none.
pub type Stamp = Option<(Option<SystemTime>, u64, u64)>;

pub fn stamp(path: &Path) -> Stamp {
    let m = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    let which = std::os::unix::fs::MetadataExt::ino(&m);
    #[cfg(not(unix))]
    let which = 0;
    Some((m.modified().ok(), m.len(), which))
}

/// What a file that changed came to be.
#[derive(Clone, Debug)]
pub struct Settled {
    pub path: PathBuf,
    /// As it was when it was read.
    pub stamp: Stamp,
    /// Its version, in the store.
    pub said: Said,
    /// It is all there, as far as it says.
    pub whole: bool,
    /// Read though it was still changing (`RESTLESS`).
    pub restless: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum End {
    /// It says it ends where it does.
    Here,
    /// It is of a kind that says, and does not; or is empty.
    NotYet,
    /// It is of no such kind.
    Unsaid,
}

/// Whether bytes that begin with `head` and end with `tail` are all
/// there are.
fn end(head: &[u8], tail: &[u8]) -> End {
    let has = |mark: &[u8]| if tail.windows(mark.len()).any(|w| w == mark) { End::Here } else { End::NotYet };
    if head.is_empty() {
        End::NotYet
    } else if head.starts_with(b"%PDF-") {
        has(b"%%EOF")
    } else if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        has(b"IEND")
    } else {
        End::Unsaid
    }
}

fn end_of(path: &Path) -> std::io::Result<End> {
    let mut f = std::fs::File::open(path)?;
    let (mut head, mut tail) = (Vec::new(), Vec::new());
    f.by_ref().take(8).read_to_end(&mut head)?;
    let len = f.seek(SeekFrom::End(0))?;
    f.seek(SeekFrom::Start(len.saturating_sub(TAIL)))?;
    f.take(TAIL).read_to_end(&mut tail)?;
    Ok(end(&head, &tail))
}

/// Whether version `id` says where it ends, or is of no kind that does.
fn ended(store: &Store, id: &Hash) -> bool {
    let Some(m) = store.manifest(id) else { return true };
    let head = store.read_range(id, 0, 8).unwrap_or_default();
    let tail = store.read_range(id, m.len().saturating_sub(TAIL), m.len()).unwrap_or_default();
    end(&head, &tail) != End::NotYet
}

/// The file at `path`, which changed, read into `store` once it is
/// whole. `held`: the version a buffer has of it. None when `wanted`
/// no longer says it is.
pub fn settle(store: &Store, path: &Path, held: Option<Hash>, wanted: &dyn Fn() -> bool) -> Option<Settled> {
    let begun = Instant::now();
    let mut was = stamp(path);
    let mut since = Instant::now();
    // (the first look finds what is done already: no wait for it)
    let mut still = false;
    loop {
        if !wanted() {
            return None;
        }
        let end = match was {
            None => None,
            Some(_) => end_of(path).ok(),
        };
        let (ready, whole) = match (was, end) {
            (None, _) => (since.elapsed() >= GONE, true),
            // (a buffer's is of a kind that is never empty; a text may be)
            (Some((_, 0, _)), _) if held.is_none() => (since.elapsed() >= GONE, true),
            (_, Some(End::Here)) => (true, true),
            // (one whose last version had no end to it either is as
            // whole as it gets)
            (_, Some(End::NotYet)) => (since.elapsed() >= UNFINISHED, false),
            // (one that cannot be opened: said to be so, once still)
            (_, Some(End::Unsaid) | None) => (still, true),
        };
        let restless = !still && whole && was.is_some() && begun.elapsed() >= RESTLESS;
        if ready || restless {
            let said = crate::blobs::version(store, path);
            if restless || stamp(path) == was {
                let whole = whole || held.is_some_and(|h| !ended(store, &h));
                return Some(Settled { path: path.to_path_buf(), stamp: was, said, whole, restless });
            }
        }
        std::thread::sleep(QUIET);
        let now = stamp(path);
        still = now == was;
        if !still {
            (was, since) = (now, Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> (PathBuf, Store) {
        let p = std::env::temp_dir().join(format!("apex-settle-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        let s = Store::open(p.join("store"), 1 << 30).unwrap();
        (p, s)
    }

    fn len(s: &Settled) -> Option<u64> {
        match &s.said {
            Said::Version { manifest, .. } => Some(manifest.len()),
            Said::Gone(_) => None,
        }
    }

    #[test]
    fn one_that_says_it_ends_is_read_at_once_and_one_half_written_when_it_does() {
        let (dir, store) = scratch("pdf");
        let path = dir.join("a.pdf");
        let mut pdf = b"%PDF-1.7\n".to_vec();
        pdf.resize(50_000, b'x');
        pdf.extend(b"\nstartxref\n9\n%%EOF\n");
        std::fs::write(&path, &pdf).unwrap();
        let t = Instant::now();
        let s = settle(&store, &path, None, &|| true).unwrap();
        assert!(s.whole && len(&s) == Some(pdf.len() as u64) && t.elapsed() < QUIET, "{:?}", t.elapsed());
        // written over, with a pause longer than one that is still is given
        let (p, all) = (path.clone(), pdf.clone());
        std::fs::write(&path, &pdf[..20_000]).unwrap();
        let w = std::thread::spawn(move || {
            std::thread::sleep(QUIET * 5);
            std::fs::write(&p, &all).unwrap();
        });
        let s = settle(&store, &path, None, &|| true).unwrap();
        w.join().unwrap();
        assert!(s.whole && !s.restless && len(&s) == Some(pdf.len() as u64), "{s:?}");
        // taken away, and back
        std::fs::remove_file(&path).unwrap();
        let (p, all) = (path.clone(), pdf.clone());
        let w = std::thread::spawn(move || {
            std::thread::sleep(QUIET * 3);
            std::fs::write(&p, &all).unwrap();
        });
        assert!(settle(&store, &path, None, &|| true).unwrap().stamp.is_some());
        w.join().unwrap();
        // and gone
        std::fs::remove_file(&path).unwrap();
        let s = settle(&store, &path, None, &|| true).unwrap();
        assert!(s.stamp.is_none() && matches!(s.said, Said::Gone(_)));
        // no one wants it
        assert!(settle(&store, &path, None, &|| false).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_that_does_not_say_is_read_when_it_is_still_or_never_is() {
        let (dir, store) = scratch("bin");
        let path = dir.join("a.bin");
        std::fs::write(&path, b"a\0b").unwrap();
        let s = settle(&store, &path, None, &|| true).unwrap();
        assert!(s.whole && !s.restless && len(&s) == Some(3));
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (p, st) = (path.clone(), stop.clone());
        let w = std::thread::spawn(move || {
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new().append(true).open(p).unwrap();
            while !st.load(std::sync::atomic::Ordering::Relaxed) {
                f.write_all(b"more").unwrap();
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        std::thread::sleep(Duration::from_millis(20));
        let t = Instant::now();
        let s = settle(&store, &path, None, &|| true).unwrap();
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        w.join().unwrap();
        assert!(s.restless && t.elapsed() >= RESTLESS && t.elapsed() < RESTLESS * 3, "{:?}", t.elapsed());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
