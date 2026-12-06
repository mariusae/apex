//! Files as `Put` leaves them and finds them: written whole or not at
//! all, and never over what the buffer was not made from without
//! saying so first.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};

use apex_core::Text;

/// What the server has learnt of the files it read that their buffers
/// do not say. Shared with the Edit programs, which read and write on
/// threads of their own.
#[derive(Default)]
pub struct Known {
    /// Files read or written: one of these that is not there any more
    /// has gone, where a name never seen is only new.
    pub seen: BTreeSet<PathBuf>,
    /// Files whose bytes were not UTF-8 when read: the text shown for
    /// one is not the file's, and written back would damage it.
    pub lossy: BTreeSet<PathBuf>,
    /// What to say of them in the errors windows, by directory, for the
    /// server to hand on (`Server::take_notes`).
    pub notes: Vec<(String, String)>,
}

impl Known {
    /// `path` was read, as UTF-8 or not: said once, when it is found not
    /// to be.
    pub fn read(&mut self, path: &Path, utf8: bool) {
        self.seen.insert(path.to_path_buf());
        if utf8 {
            self.lossy.remove(path);
        } else if self.lossy.insert(path.to_path_buf()) {
            self.note(path);
        }
    }

    /// Say that `path` is not UTF-8, in its directory's errors window.
    pub fn note(&mut self, path: &Path) {
        let dir = path.parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
        self.notes.push((dir, format!("{}: not UTF-8: shown with \u{fffd} for what could not be read; Put is refused so the file is not damaged\n", path.display())));
    }

    /// `path` was written, from text: what it holds is what is shown.
    pub fn wrote(&mut self, path: &Path) {
        self.seen.insert(path.to_path_buf());
        self.lossy.remove(path);
    }
}

/// How much of a file is read to tell what it is (`is_media`).
pub const HEAD: usize = 8192;

/// Whether a file is not text but something drawn as itself
/// (`Buffer::bytes`), by its first bytes (`head`, up to `HEAD` of
/// them): a PDF, a PNG, a JPEG, a GIF, a WebP, a HEIC or AVIF, an SVG
/// (text, but a picture: it opens as one), or anything with a NUL in it.
/// A file that is mostly text in another encoding is still text, shown
/// with U+FFFD as before (`decode`).
pub fn is_media(path: &Path, head: &[u8]) -> bool {
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    ext == "svg"
        || head.starts_with(b"%PDF-")
        || head.starts_with(b"\x89PNG\r\n\x1a\n")
        || head.starts_with(&[0xff, 0xd8, 0xff])
        || head.starts_with(b"GIF87a")
        || head.starts_with(b"GIF89a")
        || (head.len() >= 12 && &head[0..4] == b"RIFF" && &head[8..12] == b"WEBP")
        || (head.len() >= 12 && &head[4..8] == b"ftyp" && [&b"heic"[..], b"heix", b"mif1", b"avif", b"msf1"].contains(&&head[8..12]))
        || head.contains(&0)
}

/// The first bytes of a file, up to `HEAD`.
pub fn head(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut buf = Vec::with_capacity(HEAD);
    std::fs::File::open(path)?.take(HEAD as u64).read_to_end(&mut buf)?;
    Ok(buf)
}

/// A file's bytes as text, and whether the text is the file: bytes that
/// are not UTF-8 are shown as U+FFFD, and are not had back from it.
pub fn decode(bytes: Vec<u8>) -> (String, bool) {
    match String::from_utf8(bytes) {
        Ok(s) => (s, true),
        Err(e) => (String::from_utf8_lossy(e.as_bytes()).to_string(), false),
    }
}

/// What is at a path, the moment before a write to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum At {
    Absent,
    /// A file, by its text's hash (as buffers keep it).
    Holds { hash: String, utf8: bool },
    /// Not to be read (a directory, another's file): the write will say.
    Unknown,
}

pub fn at(path: &Path) -> At {
    match std::fs::read(path) {
        Ok(bytes) => {
            let (text, utf8) = decode(bytes);
            At::Holds { hash: Text::new(&text).content_hash(), utf8 }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => At::Absent,
        Err(_) => At::Unknown,
    }
}

/// What is at `path` as a buffer of its bytes has it: their version's
/// id (`Buffer::bytes`).
pub fn bytes_at(path: &Path) -> At {
    match std::fs::read(path) {
        Ok(bytes) => At::Holds { hash: apex_blob::Manifest::of(&bytes).0.id().hex(), utf8: true },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => At::Absent,
        Err(_) => At::Unknown,
    }
}

/// What a buffer's text was made from, for a write of it to a file.
#[derive(Clone, Debug, Default)]
pub struct Basis {
    /// The hash of the file as the buffer last had it (`disk_hash`).
    pub hash: Option<String>,
    /// The file is known to have changed since.
    pub stale: bool,
    /// The server has read or written a file of this name.
    pub seen: bool,
    /// The buffer's text is not its file's (`Known::lossy`).
    pub lossy: bool,
    /// The write is to another name than the buffer's.
    pub renamed: bool,
    /// What was at the name when a write there was last refused, if one
    /// was (none in it: the file gone).
    pub warned: Option<Option<String>>,
}

/// Why a write was not made.
#[derive(Debug)]
pub struct Refusal {
    pub text: String,
    /// What was there (`Basis::warned`), when the same write again over
    /// the same thing is to be let through: acme's putfile refuses once.
    pub warned: Option<Option<String>>,
}

/// May text hashing to `text` be written to `name`, given what is there
/// now? The disk is asked, not a flag: a change the watcher has not yet
/// told of is a change. Refused once for each thing found there, so a
/// second Put overwrites what the first warned of and nothing else.
pub fn may_write(name: &str, at: &At, basis: &Basis, text: &str) -> Result<(), Refusal> {
    match at {
        At::Unknown => Ok(()),
        At::Absent => {
            // a name with no file is a new file, unless its file was here
            if basis.renamed || basis.hash.is_none() || !(basis.stale || basis.seen) || basis.warned == Some(None) {
                return Ok(());
            }
            Err(Refusal { text: format!("{name}: no longer on disk; Put again to write it back"), warned: Some(None) })
        }
        At::Holds { hash, utf8 } => {
            let ours = !basis.renamed && !basis.stale && basis.hash.as_deref() == Some(hash.as_str());
            // however often it is asked: the text is not the file's, and
            // under another name it loses nothing
            if !basis.renamed && !utf8 && (basis.lossy || ours) {
                return Err(Refusal { text: format!("{name}: not UTF-8: Put would damage it, and is refused; Put it under another name to keep this text"), warned: None });
            }
            if ours || (*utf8 && hash == text) || basis.warned.as_ref().is_some_and(|w| w.as_deref() == Some(hash.as_str())) {
                return Ok(());
            }
            let text = if basis.renamed { format!("{name}: already exists; Put again to overwrite it") } else { format!("{name}: changed on disk since it was read; Put again to overwrite, or Get to reload") };
            Err(Refusal { text, warned: Some(Some(hash.clone())) })
        }
    }
}

/// Write `data` as the file at `path`, whole or not at all: to a file
/// beside it, made sure of on disk, then renamed over it, so a crash or
/// a full disk half way leaves the old file and not a piece of the new.
/// The new file has the old one's mode; a link is written through (the
/// file it names is replaced, and the link stays a link). Where a new
/// file cannot stand for the old one -- no making files in its directory,
/// other names for it (hard links), another's file, a device -- it is
/// written in place, as it always was.
pub fn write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let link = std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
    let target = match std::fs::canonicalize(path) {
        Ok(t) => t,
        // a link to nothing: the write makes what it names
        Err(_) if link => return in_place(path, data, false),
        Err(_) => path.to_path_buf(),
    };
    let meta = std::fs::metadata(&target).ok();
    if meta.as_ref().is_some_and(|m| !m.is_file()) {
        return in_place(path, data, false);
    }
    if replace(&target, meta.as_ref(), data)? {
        return Ok(());
    }
    in_place(path, data, true)
}

fn in_place(path: &Path, data: &[u8], sync: bool) -> std::io::Result<()> {
    let mut f = std::fs::File::create(path)?;
    f.write_all(data)?;
    // (a device or a pipe has nothing to make sure of)
    if sync {
        f.sync_all()?;
    }
    Ok(())
}

/// `write`'s rename; false if it is not to be done this way, with
/// nothing changed.
fn replace(target: &Path, meta: Option<&std::fs::Metadata>, data: &[u8]) -> std::io::Result<bool> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    // SAFETY: asks who we are.
    let me = unsafe { libc::geteuid() };
    if meta.is_some_and(|m| m.nlink() > 1 || m.uid() != me) {
        return Ok(false);
    }
    let (Some(dir), Some(file)) = (target.parent(), target.file_name()) else { return Ok(false) };
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = dir.join(format!(".{}.apex-{}-{n}", file.to_string_lossy(), std::process::id()));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    // the old file's mode comes below: until then, no more open than it
    if meta.is_some() {
        opts.mode(0o600);
    }
    let Ok(mut f) = opts.open(&tmp) else { return Ok(false) };
    let like = (|| -> std::io::Result<()> {
        let Some(m) = meta else { return Ok(()) };
        if f.metadata()?.gid() != m.gid() {
            std::os::unix::fs::fchown(&f, None, Some(m.gid()))?;
        }
        f.set_permissions(std::fs::Permissions::from_mode(m.mode() & 0o7777))
    })();
    if like.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return Ok(false);
    }
    let done = f.write_all(data).and_then(|_| f.sync_all()).and_then(|_| std::fs::rename(&tmp, target));
    if let Err(e) = done {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    // the name, too, made sure of
    let _ = std::fs::File::open(dir).and_then(|d| d.sync_all());
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("apex-files-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_write_replaces_the_file_and_keeps_its_mode() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let dir = scratch("mode");
        let path = dir.join("run.sh");
        std::fs::write(&path, "old\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o750)).unwrap();
        let was = std::fs::metadata(&path).unwrap().ino();
        write(&path, b"new\n").unwrap();
        let m = std::fs::metadata(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new\n");
        assert_eq!(m.mode() & 0o7777, 0o750);
        // a new file renamed over the old, not the old one cut short
        assert_ne!(m.ino(), was);
        // and nothing left beside it
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        // a file that was not there is made
        write(&dir.join("fresh"), b"x\n").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("fresh")).unwrap(), "x\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_write_through_a_link_leaves_the_link_a_link() {
        let dir = scratch("link");
        std::fs::create_dir_all(dir.join("real")).unwrap();
        let real = dir.join("real/f.txt");
        std::fs::write(&real, "old\n").unwrap();
        let link = dir.join("l.txt");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        write(&link, b"new\n").unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "new\n");
        // one to nothing makes what it names
        let dangling = dir.join("d.txt");
        std::os::unix::fs::symlink(dir.join("real/made.txt"), &dangling).unwrap();
        write(&dangling, b"made\n").unwrap();
        assert!(std::fs::symlink_metadata(&dangling).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(dir.join("real/made.txt")).unwrap(), "made\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_write_where_no_file_can_be_made_is_in_place() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let dir = scratch("readonly");
        let path = dir.join("f.txt");
        std::fs::write(&path, "old\n").unwrap();
        let was = std::fs::metadata(&path).unwrap().ino();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let r = write(&path, b"new\n");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        r.unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new\n");
        assert_eq!(std::fs::metadata(&path).unwrap().ino(), was);
        // and a file with another name keeps it
        let other = dir.join("other");
        std::fs::hard_link(&path, &other).unwrap();
        write(&path, b"both\n").unwrap();
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "both\n");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
