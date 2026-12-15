//! Files' bytes as this app has them from the session's host (DESIGN.md
//! "Bytes", `apex_server::blobs`): the one way any part of it reads a
//! file of the host's or sends one -- a PDF, an image, a page's
//! resource, a document's picture, a diff's side, a Quick Look copy, a
//! PDF changed here.
//!
//! Its store is the app's cache of what it has been sent
//! (`~/Library/Caches/apex/blobs`), one for every session and kept
//! between them: a file read again, here or in another session on the
//! same host, comes as what changed, or not at all. The host is the
//! session's over its I/O plane, or, a session in this process, the
//! disk here by the host's own answers.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use apex_blob::{Hash, Store};
use apex_server::blobs::{self, Host, HereHost, PlaneHost};
use apex_server::plane::IoPlane;

/// The most the app's store keeps.
const CAP: u64 = 8 << 30;

/// The app's store.
pub fn store() -> Arc<Store> {
    static STORE: OnceLock<Arc<Store>> = OnceLock::new();
    STORE
        .get_or_init(|| {
            // (a test's its own, not the user's cache)
            let root = if cfg!(test) { std::env::temp_dir().join(format!("apex-app-blobs-{}", std::process::id())) } else { apex_blob::store::default_root() };
            let s = Store::open(&root, CAP).or_else(|_| Store::open(std::env::temp_dir().join("apex-blobs"), CAP)).expect("a store of files' bytes");
            Arc::new(s)
        })
        .clone()
}

/// The session's host: over `plane`, or with none here.
pub fn host(plane: Option<IoPlane>) -> Box<dyn Host> {
    match plane {
        Some(p) => Box::new(PlaneHost(p)),
        None => Box::new(HereHost(store())),
    }
}

/// The version of each file last read whole: what a read again patches
/// from.
fn last() -> &'static Mutex<HashMap<String, Hash>> {
    static LAST: OnceLock<Mutex<HashMap<String, Hash>>> = OnceLock::new();
    LAST.get_or_init(Default::default)
}

/// What was last read of `path`, if anything.
pub fn last_of(path: &str) -> Option<Hash> {
    last().lock().unwrap().get(path).copied()
}

/// `path` read whole as version `id`: what a read again patches from.
pub fn read_as(path: &str, id: Hash) {
    last().lock().unwrap().insert(path.to_string(), id);
}

/// File `path` on the host, whole, if it is no longer than `most`: its
/// version and bytes. On whatever thread this is (never the UI's).
pub fn read(plane: Option<IoPlane>, path: &str, most: u64, progress: &mut dyn FnMut(u64, u64)) -> Result<(Hash, Vec<u8>), String> {
    let host = host(plane);
    let store = store();
    match host.version(path) {
        apex_blob::wire::Said::Gone(why) => Err(why),
        apex_blob::wire::Said::Version { manifest, .. } if manifest.len() > most => Err(format!("{path}: too large ({} bytes)", manifest.len())),
        apex_blob::wire::Said::Version { id, manifest } => {
            let bytes = blobs::fetch(&*host, &store, id, &manifest, last_of(path), progress)?;
            read_as(path, id);
            Ok((id, bytes))
        }
    }
}

/// File `path` as version `id` of it, which `host` just said it is.
pub fn fetch(host: &dyn Host, path: &str, id: Hash, manifest: &apex_blob::Manifest) -> Result<Vec<u8>, String> {
    let bytes = blobs::fetch(host, &store(), id, manifest, last_of(path), &mut |_, _| {})?;
    read_as(path, id);
    Ok(bytes)
}

/// `bytes` sent to the host, made from version `base` (a patch from
/// it, else the chunks it lacks): their version, which the host now
/// holds whole.
pub fn push(plane: Option<IoPlane>, base: Option<Hash>, bytes: &[u8]) -> Result<Hash, String> {
    let host = host(plane);
    blobs::push(&*host, &store(), base, bytes)
}

/// Whether an error from `read` is that the file is not there.
pub fn not_there(why: &str) -> bool {
    why.contains("No such file") || why.contains("not found")
}
