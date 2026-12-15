//! A file's bytes between the session's host and an app (DESIGN.md
//! "Bytes"): the one way they go, whatever the file is and however it
//! is shown. The host keeps what it reads in its store (`apex_blob`),
//! an app what it is sent in its own, and a version goes as the chunks
//! the other side lacks, or as a patch against one it has.
//!
//! On the session's I/O plane it is `apex-blob:` (`Ask`):
//!
//! - `GET apex-blob:file:PATH` -- what the file is now, its id and
//!   manifest (`wire::Said`); with `Watch`, again at each change, and,
//!   with `Have: ID`, not the first time when it is still that.
//! - `POST apex-blob:get` -- the chunks the body names, as records.
//! - `POST apex-blob:missing` -- which of those the body names the host
//!   has not.
//! - `POST apex-blob:put` -- the chunks the body is, kept.
//! - `GET apex-blob:patch?from=A&to=B` -- version B as a patch from A.
//! - `PUT apex-blob:patch?from=A&to=B` -- version B, from A and the
//!   patch the body is: made, and kept, when it comes to B.
//! - `PUT apex-blob:file:PATH` with `Blob: ID` -- the file written as
//!   that version.
//!
//! The host's answers are `answer`'s, on a thread of their own. An
//! app's side is `Host` -- over the plane (`PlaneHost`) or, a session in
//! the app's own process, straight to a store (`HereHost`), by the same
//! answers -- and `read`, `fetch`, `push` and `write` over it.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Duration;

use apex_blob::wire::{self, Records, Said};
use apex_blob::{patch, Hash, Manifest, Store};

use crate::plane::IoPlane;
use crate::proto::IoFrame;

pub const SCHEME: &str = "apex-blob:";

/// The largest file read into a store at all.
pub const MOST_FILE: u64 = 4 << 30;

/// How long a side waits for the other to say anything.
const PATIENCE: Duration = Duration::from_secs(60);

/// What an `apex-blob:` request asks.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    File { path: PathBuf, watch: bool, have: Option<Hash> },
    Write { path: PathBuf, id: Hash },
    Get,
    Missing,
    Put,
    Patch { from: Hash, to: Hash },
    PutPatch { from: Hash, to: Hash },
}

impl Ask {
    /// The request `METHOD apex-blob:REST` with its headers, or why it
    /// is none.
    pub fn of(method: &str, rest: &str, headers: &[(String, String)]) -> Result<Ask, String> {
        let header = |k: &str| headers.iter().find(|(h, _)| h.eq_ignore_ascii_case(k)).map(|(_, v)| v.as_str());
        let hash = |s: Option<&str>, what: &str| s.and_then(Hash::parse).ok_or_else(|| format!("apex-blob:{rest}: {what}: no blob id"));
        let query = |k: &str| rest.split_once('?').and_then(|(_, q)| q.split('&').find_map(|kv| kv.strip_prefix(k).and_then(|v| v.strip_prefix('='))));
        if let Some(path) = rest.strip_prefix("file:") {
            let path = crate::proto::file_url_path(path).ok_or_else(|| format!("apex-blob:{rest}: not a path from the root"))?;
            return match method {
                "GET" => Ok(Ask::File { path, watch: header("watch").is_some_and(|v| !v.is_empty() && v != "0"), have: header("have").and_then(Hash::parse) }),
                "PUT" => Ok(Ask::Write { path, id: hash(header("blob"), "Blob")? }),
                _ => Err(format!("{method} apex-blob:file: GET or PUT")),
            };
        }
        let what = rest.split('?').next().unwrap_or("");
        match (method, what) {
            ("POST", "get") => Ok(Ask::Get),
            ("POST", "missing") => Ok(Ask::Missing),
            ("POST", "put") => Ok(Ask::Put),
            ("GET", "patch") => Ok(Ask::Patch { from: hash(query("from"), "from")?, to: hash(query("to"), "to")? }),
            ("PUT", "patch") => Ok(Ask::PutPatch { from: hash(query("from"), "from")?, to: hash(query("to"), "to")? }),
            _ => Err(format!("{method} apex-blob:{rest}: not something the host does")),
        }
    }

    /// Whether the host answers once the request's body is whole (else
    /// at once).
    pub fn has_body(&self) -> bool {
        matches!(self, Ask::Get | Ask::Missing | Ask::Put | Ask::PutPatch { .. })
    }
}

/// What file `path` is now, read into `store`.
pub fn version(store: &Store, path: &Path) -> Said {
    let read = || -> Result<(Hash, Manifest), String> {
        let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
        if meta.is_dir() {
            return Err(format!("{}: a directory", path.display()));
        }
        if meta.len() > MOST_FILE {
            return Err(format!("{}: larger than {} GB", path.display(), MOST_FILE >> 30));
        }
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        store.add(&bytes).map_err(|e| format!("{}: {e}", path.display()))
    };
    match read() {
        Ok((id, manifest)) => Said::Version { id, manifest },
        Err(e) => Said::Gone(e),
    }
}

/// The status a refusal of `ask` goes with.
fn refused(s: impl Into<String>) -> (u16, String) {
    (400, s.into())
}

/// The host's answer to `ask` from `store`, its body `body` (whole):
/// `head` told the status and headers first, then `data` each piece of
/// the answer's body as it is ready. (`File`'s first version, and only
/// that: what a watch says later is `version`'s, at each change.)
pub fn answer(store: &Store, ask: &Ask, body: &[u8], head: &mut dyn FnMut(u16, Vec<(String, String)>), data: &mut dyn FnMut(Vec<u8>)) {
    let hashes = || wire::unhashes(body).ok_or_else(|| refused("not a list of blob ids"));
    let r: Result<(), (u16, String)> = (|| {
        match ask {
            Ask::File { path, have, .. } => {
                let said = version(store, path);
                head(200, Vec::new());
                if !matches!((&said, have), (Said::Version { id, .. }, Some(h)) if id == h) {
                    data(said.encode());
                }
            }
            Ask::Write { path, id } => {
                let bytes = store.read(id).ok_or_else(|| (409, format!("{id:?}: not all of it is here")))?;
                std::fs::write(path, &bytes).map_err(|e| (500, format!("{}: {e}", path.display())))?;
                head(200, Vec::new());
            }
            Ask::Get => {
                let hs = hashes()?;
                head(200, Vec::new());
                for h in hs {
                    // (one not here is left out: the asker finds it missing)
                    if let Some(b) = store.get(&h) {
                        data(wire::chunk(&h, &b));
                    }
                }
            }
            Ask::Missing => {
                let hs = hashes()?;
                let gone: Vec<Hash> = hs.into_iter().filter(|h| !store.has(h)).collect();
                head(200, Vec::new());
                data(wire::hashes(&gone));
            }
            Ask::Put => {
                let mut r = Records::default();
                let records = r.push(body).map_err(refused)?;
                if r.partial() {
                    return Err(refused("a chunk cut short"));
                }
                for rec in records {
                    let (h, b) = wire::unchunk(&rec).ok_or_else(|| refused("a chunk that is not what it says"))?;
                    store.put_as(&h, b).map_err(|e| (500, e.to_string()))?;
                }
                head(200, Vec::new());
            }
            Ask::Patch { from, to } => {
                let (Some(old), Some(new)) = (store.read(from), store.read(to)) else { return Err((404, "not both versions here".into())) };
                let p = patch::make(&old, &new).ok_or_else(|| (413, "too large to patch".to_string()))?;
                head(200, Vec::new());
                data(p);
            }
            Ask::PutPatch { from, to } => {
                let old = store.read(from).ok_or_else(|| (404, format!("{from:?}: not here")))?;
                let len = store.manifest(to).map_or(patch::MOST, |m| m.len() as usize);
                let new = patch::apply(&old, body, len.min(patch::MOST)).map_err(refused)?;
                let (id, _) = store.add(&new).map_err(|e| (500, e.to_string()))?;
                if id != *to {
                    return Err(refused(format!("the patch made {id:?}, not {to:?}")));
                }
                head(200, Vec::new());
            }
        }
        Ok(())
    })();
    if let Err((status, why)) = r {
        head(status, Vec::new());
        data(why.into_bytes());
    }
}

/// A file watched: what it is, as each change comes, until dropped.
pub struct Watch {
    pub rx: Receiver<Said>,
    stop: Box<dyn FnMut() + Send>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        (self.stop)();
    }
}

/// The session's host as an app reaches it for files' bytes.
pub trait Host: Send + Sync {
    /// What file `path` is now.
    fn version(&self, path: &str) -> Said;
    /// File `path` watched: what it is now (unless it is still `have`),
    /// then at each change.
    fn watch(&self, path: &str, have: Option<Hash>) -> Watch;
    /// The chunks named, each to `got` as it comes. Those the host has
    /// not are left out.
    fn get(&self, hs: &[Hash], got: &mut dyn FnMut(Hash, Vec<u8>)) -> Result<(), String>;
    /// Those of `hs` the host has not.
    fn missing(&self, hs: &[Hash]) -> Result<Vec<Hash>, String>;
    fn put(&self, chunks: &[(Hash, &[u8])]) -> Result<(), String>;
    /// Version `to` as a patch from `from`; None when the host cannot.
    fn patch(&self, from: Hash, to: Hash) -> Option<Vec<u8>>;
    fn put_patch(&self, from: Hash, to: Hash, patch: &[u8]) -> Result<(), String>;
    /// File `path` written as version `id`, which the host has whole.
    fn write(&self, path: &str, id: Hash) -> Result<(), String>;
}

/// The longest version another is asked for as a patch from before
/// anything is known of it (`fetch_id`): longer, and the host reading
/// both takes longer than asking which chunks are new.
const PATCH_FIRST: usize = 128 << 20;

/// Version `id` whole, by its id alone: as a patch from `base`, where
/// that is whole here -- a file followed as it changes, each version in
/// one round trip and as little as is new in it -- else its manifest as
/// `store` has it or the host sends it, then `fetch`.
pub fn fetch_id(host: &dyn Host, store: &Store, id: Hash, mut base: Option<Hash>, progress: &mut dyn FnMut(u64, u64)) -> Result<Vec<u8>, String> {
    let m = match store.manifest(&id) {
        Some(m) => m,
        None => {
            if let Some((b, old)) = base.filter(|b| *b != id).and_then(|b| Some((b, store.read(&b)?))).filter(|(_, old)| old.len() <= PATCH_FIRST) {
                // (what it makes is held to its name: a patch that made
                // anything else is as none)
                let new = host.patch(b, id).and_then(|p| patch::apply(&old, &p, patch::MOST).ok());
                if let Some(new) = new {
                    if store.add(&new).map_err(|e| e.to_string())?.0 == id {
                        return Ok(new);
                    }
                }
                // (and not asked for again)
                base = None;
            }
            let mut got = None;
            host.get(&[id], &mut |h, b| {
                if h == id {
                    got = Some(b);
                }
            })?;
            let b = got.ok_or_else(|| format!("{id:?}: the host has no such version"))?;
            Manifest::decode(&b).ok_or_else(|| format!("{id:?}: not a version"))?
        }
    };
    fetch(host, store, id, &m, base, progress)
}

/// Version `id` (its manifest `m`) whole, from `store`, the host sent
/// what it lacks: a patch from `base`, a version it holds whole, when
/// much is missing, else the chunks. `progress` told how much of what
/// was missing has come, of how much.
pub fn fetch(host: &dyn Host, store: &Store, id: Hash, m: &Manifest, base: Option<Hash>, progress: &mut dyn FnMut(u64, u64)) -> Result<Vec<u8>, String> {
    if !store.has(&id) {
        store.put_as(&id, &m.encode()).map_err(|e| e.to_string())?;
    }
    let missing = store.missing(&id);
    let lacking: u64 = m.chunks.iter().filter(|(h, _)| missing.contains(h)).map(|(_, n)| u64::from(*n)).sum();
    // a patch, when a quarter or more of it is missing and there is a
    // version to patch from
    if lacking > 0 && lacking >= m.len() / 4 {
        if let Some(old) = base.filter(|b| *b != id).and_then(|b| store.read(&b)) {
            if let Some(p) = host.patch(base.expect("some"), id) {
                progress(lacking, lacking);
                let new = patch::apply(&old, &p, m.len() as usize).map_err(|e| e.to_string())?;
                let (made, _) = store.add(&new).map_err(|e| e.to_string())?;
                if made == id {
                    return Ok(new);
                }
            }
        }
    }
    let mut got = 0u64;
    progress(0, lacking);
    if !missing.is_empty() {
        let mut err = None;
        host.get(&missing, &mut |h, b| {
            got += b.len() as u64;
            if let Err(e) = store.put_as(&h, &b) {
                err = Some(e.to_string());
            }
            progress(got.min(lacking), lacking);
        })?;
        if let Some(e) = err {
            return Err(e);
        }
    }
    store.read(&id).ok_or_else(|| "the host did not send all of it".to_string())
}

/// File `path`, whole, as it is now: its version and bytes.
pub fn read(host: &dyn Host, store: &Store, path: &str, base: Option<Hash>, progress: &mut dyn FnMut(u64, u64)) -> Result<(Hash, Vec<u8>), String> {
    match host.version(path) {
        Said::Gone(why) => Err(why),
        Said::Version { id, manifest } => Ok((id, fetch(host, store, id, &manifest, base, progress)?)),
    }
}

/// `bytes` as a version both sides have: kept here, and sent as a
/// patch from `base` (a version both have) or as the chunks the host
/// lacks. Its id.
pub fn push(host: &dyn Host, store: &Store, base: Option<Hash>, bytes: &[u8]) -> Result<Hash, String> {
    let (id, m) = store.add(bytes).map_err(|e| e.to_string())?;
    if let Some(old) = base.filter(|b| *b != id).and_then(|b| store.read(&b)) {
        if let Some(p) = patch::make(&old, bytes) {
            // (the manifest first, that the host knows how long it is)
            let enc = m.encode();
            if host.put(&[(id, &enc)]).is_ok() && host.put_patch(base.expect("some"), id, &p).is_ok() {
                return Ok(id);
            }
        }
    }
    let mut names: Vec<Hash> = m.chunks.iter().map(|(h, _)| *h).collect();
    names.push(id);
    names.sort();
    names.dedup();
    let lacking = host.missing(&names)?;
    let enc = m.encode();
    let mut out: Vec<(Hash, Vec<u8>)> = Vec::new();
    for h in lacking {
        let b = if h == id { enc.clone() } else { store.get(&h).ok_or("a chunk let go of while it was sent")? };
        out.push((h, b));
    }
    // a few megabytes at a time
    let mut batch: Vec<(Hash, &[u8])> = Vec::new();
    let mut size = 0;
    for (h, b) in &out {
        batch.push((*h, b));
        size += b.len();
        if size > 8 << 20 {
            host.put(&batch)?;
            batch.clear();
            size = 0;
        }
    }
    if !batch.is_empty() {
        host.put(&batch)?;
    }
    Ok(id)
}

/// File `path` written as `bytes` (`push`, then written on the host).
pub fn write(host: &dyn Host, store: &Store, path: &str, base: Option<Hash>, bytes: &[u8]) -> Result<Hash, String> {
    let id = push(host, store, base, bytes)?;
    host.write(path, id)?;
    Ok(id)
}

/// The session's host over its I/O plane.
pub struct PlaneHost(pub IoPlane);

impl PlaneHost {
    fn url(path: &str) -> String {
        format!("{SCHEME}file:{}", &crate::remote::file_url(path)["file://".len()..])
    }

    /// A request's answer whole: its status and body.
    fn call(&self, method: &str, url: &str, headers: &[(&str, &str)], body: Option<&[u8]>) -> Result<(u16, Vec<u8>), String> {
        let (status, _, b) = self.0.fetch(method, url, headers, Some(body.unwrap_or(&[])), PATIENCE)?;
        Ok((status, b))
    }

    fn ok(r: (u16, Vec<u8>)) -> Result<Vec<u8>, String> {
        match r {
            (200..=299, b) => Ok(b),
            (s, b) => Err(if b.is_empty() { format!("the host answered {s}") } else { String::from_utf8_lossy(&b).trim().to_string() }),
        }
    }
}

/// Records off a stream as they come, each to `each`, until it ends; the
/// status first. Waits no longer than `PATIENCE` for anything.
fn records(rx: &Receiver<IoFrame>, status: &mut u16, each: &mut dyn FnMut(Vec<u8>) -> bool) -> Result<(), String> {
    let mut r = Records::default();
    loop {
        match rx.recv_timeout(PATIENCE) {
            Ok(IoFrame::Response { status: s, .. }) => *status = s,
            Ok(IoFrame::Body(b)) => {
                if !(200..300).contains(status) {
                    return Err(String::from_utf8_lossy(&b).trim().to_string());
                }
                for rec in r.push(&b)? {
                    if !each(rec) {
                        return Ok(());
                    }
                }
            }
            Ok(IoFrame::End) => return if (200..300).contains(status) || *status == 0 { Ok(()) } else { Err(format!("the host answered {status}")) },
            Ok(IoFrame::Reset { reason }) => return Err(reason),
            Ok(IoFrame::Request { .. }) => {}
            Err(_) => return Err("the host said nothing".into()),
        }
    }
}

impl Host for PlaneHost {
    fn version(&self, path: &str) -> Said {
        let (stream, rx) = self.0.open("GET", &Self::url(path), &[]);
        let mut said = None;
        let mut status = 0;
        let r = records(&rx, &mut status, &mut |rec| {
            said = Said::decode(&rec);
            false
        });
        self.0.close(stream);
        match (r, said) {
            (_, Some(s)) => s,
            (Err(e), None) => Said::Gone(e),
            (Ok(()), None) => Said::Gone("the host said nothing of it".into()),
        }
    }

    fn watch(&self, path: &str, have: Option<Hash>) -> Watch {
        let have = have.map(|h| h.hex());
        let mut headers = vec![("Watch", "1")];
        if let Some(h) = &have {
            headers.push(("Have", h.as_str()));
        }
        let (stream, rx) = self.0.open("GET", &Self::url(path), &headers);
        let (tx, out) = channel();
        let had = have.as_deref().and_then(Hash::parse);
        std::thread::spawn(move || {
            let mut r = Records::default();
            let mut status = 0;
            // (the host says the file whenever it may have moved; only
            // what is not what was last said is a change)
            let mut last: Option<Result<Hash, String>> = had.map(Ok);
            // (a watch may be quiet for as long as the file is)
            while let Ok(f) = rx.recv() {
                match f {
                    IoFrame::Response { status: s, .. } => status = s,
                    IoFrame::Body(b) if (200..300).contains(&status) => match r.push(&b) {
                        Ok(recs) => {
                            for rec in recs {
                                if let Some(s) = Said::decode(&rec) {
                                    let now = match &s {
                                        Said::Version { id, .. } => Ok(*id),
                                        Said::Gone(why) => Err(why.clone()),
                                    };
                                    if last.as_ref() == Some(&now) {
                                        continue;
                                    }
                                    last = Some(now);
                                    if tx.send(s).is_err() {
                                        return;
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            let _ = tx.send(Said::Gone(e));
                            return;
                        }
                    },
                    IoFrame::Body(b) => {
                        let _ = tx.send(Said::Gone(String::from_utf8_lossy(&b).trim().to_string()));
                        return;
                    }
                    IoFrame::End => return,
                    IoFrame::Reset { reason } => {
                        let _ = tx.send(Said::Gone(reason));
                        return;
                    }
                    IoFrame::Request { .. } => {}
                }
            }
        });
        let plane = self.0.clone();
        Watch { rx: out, stop: Box::new(move || plane.reset(stream, "done")) }
    }

    fn get(&self, hs: &[Hash], got: &mut dyn FnMut(Hash, Vec<u8>)) -> Result<(), String> {
        let (stream, rx) = self.0.open("POST", &format!("{SCHEME}get"), &[]);
        self.0.send_body(stream, &wire::hashes(hs));
        self.0.end(stream);
        let mut status = 0;
        let mut bad = false;
        let r = records(&rx, &mut status, &mut |rec| match wire::unchunk(&rec) {
            Some((h, b)) => {
                got(h, b.to_vec());
                true
            }
            None => {
                bad = true;
                false
            }
        });
        self.0.close(stream);
        r?;
        if bad {
            return Err("a chunk that was not what it said".into());
        }
        Ok(())
    }

    fn missing(&self, hs: &[Hash]) -> Result<Vec<Hash>, String> {
        let b = Self::ok(self.call("POST", &format!("{SCHEME}missing"), &[], Some(&wire::hashes(hs)))?)?;
        wire::unhashes(&b).ok_or_else(|| "not a list of blob ids".into())
    }

    fn put(&self, chunks: &[(Hash, &[u8])]) -> Result<(), String> {
        let body: Vec<u8> = chunks.iter().flat_map(|(h, b)| wire::chunk(h, b)).collect();
        let (stream, rx) = self.0.open("POST", &format!("{SCHEME}put"), &[("Paced", "1")]);
        if let Err(e) = self.0.send_paced(stream, &mut &body[..], body.len() as u64, &|| false, &mut |_| {}) {
            self.0.reset(stream, &e);
            return Err(e);
        }
        self.0.end(stream);
        let mut status = 0;
        let r = records(&rx, &mut status, &mut |_| true);
        self.0.close(stream);
        r
    }

    fn patch(&self, from: Hash, to: Hash) -> Option<Vec<u8>> {
        Self::ok(self.call("GET", &format!("{SCHEME}patch?from={from}&to={to}"), &[], None).ok()?).ok()
    }

    fn put_patch(&self, from: Hash, to: Hash, patch: &[u8]) -> Result<(), String> {
        Self::ok(self.call("PUT", &format!("{SCHEME}patch?from={from}&to={to}"), &[], Some(patch))?).map(|_| ())
    }

    fn write(&self, path: &str, id: Hash) -> Result<(), String> {
        let id = id.hex();
        Self::ok(self.call("PUT", &Self::url(path), &[("Blob", &id)], None)?).map(|_| ())
    }
}

/// A session in the app's own process: the host's store is reached
/// straight, by the host's own answers.
pub struct HereHost(pub Arc<Store>);

impl HereHost {
    fn ask(&self, ask: Ask, body: &[u8]) -> Result<Vec<u8>, String> {
        let mut status = 0;
        let mut out = Vec::new();
        answer(&self.0, &ask, body, &mut |s, _| status = s, &mut |b| out.extend(b));
        if (200..300).contains(&status) {
            Ok(out)
        } else {
            Err(String::from_utf8_lossy(&out).trim().to_string())
        }
    }
}

impl Host for HereHost {
    fn version(&self, path: &str) -> Said {
        version(&self.0, Path::new(path))
    }

    fn watch(&self, path: &str, have: Option<Hash>) -> Watch {
        // looked at every so often: the file's version when it moves
        let (tx, rx) = channel();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (store, path, stopped) = (self.0.clone(), PathBuf::from(path), stop.clone());
        std::thread::spawn(move || {
            let mut last: Option<Result<Hash, String>> = have.map(Ok);
            let mut seen = None;
            let mut first = true;
            let wanted = || !stopped.load(std::sync::atomic::Ordering::Relaxed);
            while wanted() {
                let now = crate::settle::stamp(&path);
                if first || now != seen {
                    // (what it is now, at once; a change, once whole)
                    let said = if first {
                        seen = now;
                        version(&store, &path)
                    } else {
                        let Some(s) = crate::settle::settle(&store, &path, None, &wanted) else { return };
                        seen = s.stamp;
                        s.said
                    };
                    first = false;
                    let id = match &said {
                        Said::Version { id, .. } => Ok(*id),
                        Said::Gone(why) => Err(why.clone()),
                    };
                    if last.as_ref() != Some(&id) {
                        last = Some(id);
                        if tx.send(said).is_err() {
                            return;
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        });
        Watch { rx, stop: Box::new(move || stop.store(true, std::sync::atomic::Ordering::Relaxed)) }
    }

    fn get(&self, hs: &[Hash], got: &mut dyn FnMut(Hash, Vec<u8>)) -> Result<(), String> {
        for h in hs {
            if let Some(b) = self.0.get(h) {
                got(*h, b);
            }
        }
        Ok(())
    }

    fn missing(&self, hs: &[Hash]) -> Result<Vec<Hash>, String> {
        Ok(hs.iter().copied().filter(|h| !self.0.has(h)).collect())
    }

    fn put(&self, chunks: &[(Hash, &[u8])]) -> Result<(), String> {
        chunks.iter().try_for_each(|(h, b)| self.0.put_as(h, b).map_err(|e| e.to_string()))
    }

    fn patch(&self, from: Hash, to: Hash) -> Option<Vec<u8>> {
        self.ask(Ask::Patch { from, to }, &[]).ok()
    }

    fn put_patch(&self, from: Hash, to: Hash, patch: &[u8]) -> Result<(), String> {
        self.ask(Ask::PutPatch { from, to }, patch).map(|_| ())
    }

    fn write(&self, path: &str, id: Hash) -> Result<(), String> {
        self.ask(Ask::Write { path: PathBuf::from(path), id }, &[]).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("apex-blobs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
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
    fn requests_are_read_as_what_they_ask() {
        let h = Hash::of(b"x");
        let hd = |k: &str, v: &str| vec![(k.to_string(), v.to_string())];
        assert_eq!(Ask::of("GET", "file:/a%20b.pdf", &hd("Watch", "1")), Ok(Ask::File { path: "/a b.pdf".into(), watch: true, have: None }));
        assert_eq!(Ask::of("GET", "file:/a.pdf", &hd("Have", &h.hex())), Ok(Ask::File { path: "/a.pdf".into(), watch: false, have: Some(h) }));
        assert_eq!(Ask::of("PUT", "file:/a.pdf", &hd("Blob", &h.hex())), Ok(Ask::Write { path: "/a.pdf".into(), id: h }));
        assert!(Ask::of("PUT", "file:/a.pdf", &[]).is_err());
        assert!(Ask::of("GET", "file:a.pdf", &[]).is_err(), "a path from the root");
        assert_eq!(Ask::of("GET", &format!("patch?from={h}&to={h}"), &[]), Ok(Ask::Patch { from: h, to: h }));
        assert_eq!(Ask::of("POST", "get", &[]), Ok(Ask::Get));
        assert!(Ask::of("DELETE", "get", &[]).is_err());
    }

    /// A host that counts what it is asked, and the bytes it sends.
    struct Counted(HereHost, std::sync::Mutex<(Vec<&'static str>, usize)>);

    impl Counted {
        fn note(&self, what: &'static str, n: usize) {
            let mut c = self.1.lock().unwrap();
            c.0.push(what);
            c.1 += n;
        }
    }

    impl Host for Counted {
        fn version(&self, path: &str) -> Said {
            self.note("version", 0);
            self.0.version(path)
        }
        fn watch(&self, path: &str, have: Option<Hash>) -> Watch {
            self.0.watch(path, have)
        }
        fn get(&self, hs: &[Hash], got: &mut dyn FnMut(Hash, Vec<u8>)) -> Result<(), String> {
            let mut n = 0;
            let r = self.0.get(hs, &mut |h, b| {
                n += b.len();
                got(h, b)
            });
            self.note("get", n);
            r
        }
        fn missing(&self, hs: &[Hash]) -> Result<Vec<Hash>, String> {
            self.0.missing(hs)
        }
        fn put(&self, chunks: &[(Hash, &[u8])]) -> Result<(), String> {
            self.0.put(chunks)
        }
        fn patch(&self, from: Hash, to: Hash) -> Option<Vec<u8>> {
            let p = self.0.patch(from, to);
            self.note("patch", p.as_ref().map_or(0, Vec::len));
            p
        }
        fn put_patch(&self, from: Hash, to: Hash, patch: &[u8]) -> Result<(), String> {
            self.0.put_patch(from, to, patch)
        }
        fn write(&self, path: &str, id: Hash) -> Result<(), String> {
            self.0.write(path, id)
        }
    }

    #[test]
    fn a_version_after_one_held_comes_in_one_asking_as_what_is_new() {
        let (dir, app, here) = pair("follow");
        let one = noise(4 << 20, 11);
        let mut two = one.clone();
        two.splice(2_000_000..2_000_100, noise(900, 12));
        let (a, b) = (here.0.add(&one).unwrap().0, here.0.add(&two).unwrap().0);
        let host = Counted(here, Default::default());
        let asked = || std::mem::take(&mut *host.1.lock().unwrap());
        // nothing held: its manifest, and its chunks
        assert_eq!(fetch_id(&host, &app, a, None, &mut |_, _| {}).unwrap(), one);
        assert_eq!(asked().0, ["get", "get"]);
        // the next: only what is new of it
        assert_eq!(fetch_id(&host, &app, b, Some(a), &mut |_, _| {}).unwrap(), two);
        let (what, sent) = asked();
        assert!(what == ["patch"] && sent < 5_000, "{what:?}: {sent} bytes");
        // and back (Undo): here already, and nothing asked
        assert_eq!(fetch_id(&host, &app, a, Some(b), &mut |_, _| {}).unwrap(), one);
        assert!(asked().0.is_empty());
        // one the host cannot patch from: as with nothing held
        let mine = app.add(b"only here").unwrap().0;
        let three = host.0 .0.add(&noise(100_000, 13)).unwrap().0;
        assert_eq!(fetch_id(&host, &app, three, Some(mine), &mut |_, _| {}).unwrap(), noise(100_000, 13));
        assert_eq!(asked().0, ["patch", "get", "get"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An app's store and a host's, the host reached by its answers.
    fn pair(name: &str) -> (PathBuf, Store, HereHost) {
        let dir = scratch(name);
        let app = Store::open(dir.join("app"), 1 << 30).unwrap();
        let host = HereHost(Arc::new(Store::open(dir.join("host"), 1 << 30).unwrap()));
        (dir, app, host)
    }

    #[test]
    fn a_file_is_read_then_only_what_changed_comes() {
        let (dir, app, host) = pair("read");
        let path = dir.join("paper.pdf");
        let v1 = noise(2 << 20, 11);
        std::fs::write(&path, &v1).unwrap();
        let mut said = Vec::new();
        let (id1, got) = read(&host, &app, path.to_str().unwrap(), None, &mut |a, b| said.push((a, b))).unwrap();
        assert_eq!(got, v1);
        assert_eq!(said.last(), Some(&(v1.len() as u64, v1.len() as u64)), "all of it came");
        // a little changed: a chunk or two of it comes, not the rest
        let mut v2 = v1.clone();
        v2.splice(500_000..500_000, b"a highlight".iter().copied());
        std::fs::write(&path, &v2).unwrap();
        let mut came = 0;
        let (_, got) = read(&host, &app, path.to_str().unwrap(), Some(id1), &mut |_, of| came = of).unwrap();
        assert_eq!(got, v2);
        assert!(came < 600_000, "{came} bytes came");
        // a file not there says so
        assert!(read(&host, &app, dir.join("none").to_str().unwrap(), None, &mut |_, _| {}).unwrap_err().contains("none"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_version_made_here_goes_as_a_patch_and_is_written() {
        let (dir, app, host) = pair("write");
        let path = dir.join("paper.pdf");
        let v1 = noise(1 << 20, 12);
        std::fs::write(&path, &v1).unwrap();
        let (id1, _) = read(&host, &app, path.to_str().unwrap(), None, &mut |_, _| {}).unwrap();
        // rewritten as a PDF's save is: something put in near the start
        let mut v2 = v1.clone();
        v2.splice(100..100, b"/Annots [12 0 R]".iter().copied());
        let id2 = write(&host, &app, path.to_str().unwrap(), Some(id1), &v2).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), v2);
        assert_eq!(host.0.read(&id2).unwrap(), v2);
        // from nothing: its chunks
        let other = dir.join("other.bin");
        write(&host, &app, other.to_str().unwrap(), None, b"apex").unwrap();
        assert_eq!(std::fs::read(&other).unwrap(), b"apex");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_watched_file_says_each_version_it_comes_to() {
        let (dir, _app, host) = pair("watch");
        let path = dir.join("fig.png");
        std::fs::write(&path, b"one").unwrap();
        let w = host.watch(path.to_str().unwrap(), None);
        let first = w.rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let Said::Version { id: one, .. } = first else { panic!("{first:?}") };
        // (a second on, that the change is seen as one)
        std::thread::sleep(Duration::from_millis(1100));
        std::fs::write(&path, b"two").unwrap();
        let Said::Version { id: two, .. } = w.rx.recv_timeout(Duration::from_secs(5)).unwrap() else { panic!() };
        assert_ne!(one, two);
        // and from what is had, nothing until it changes
        let w2 = host.watch(path.to_str().unwrap(), Some(two));
        assert!(w2.rx.recv_timeout(Duration::from_millis(800)).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Where this process has the chunks of a text it was sent as its
/// chunks (`apex_core::text::Source`, DESIGN.md "A large text over its
/// chunks"): its store, else each host it is attached to, over that
/// link's plane. A chunk wanted for drawing is fetched on a thread, and
/// every link's wake said when it is here, to draw again.
pub struct Chunks {
    /// Opened when first needed: a daemon's own, given; else the app's.
    store: std::sync::OnceLock<Option<Arc<Store>>>,
    hosts: std::sync::Mutex<Vec<(u64, Arc<dyn Host>, Option<crate::remote::Wake>)>>,
    wanted: std::sync::Mutex<std::collections::HashSet<Hash>>,
    next: std::sync::atomic::AtomicU64,
}

static CHUNKS: std::sync::OnceLock<Arc<Chunks>> = std::sync::OnceLock::new();

/// This process's: the source of its texts' chunks.
pub fn chunks() -> Arc<Chunks> {
    CHUNKS
        .get_or_init(|| {
            let c = Arc::new(Chunks { store: Default::default(), hosts: Default::default(), wanted: Default::default(), next: Default::default() });
            apex_core::text::set_source(c.clone());
            c
        })
        .clone()
}

impl Chunks {
    /// The store chunks are kept in: the one given first (`use_store`),
    /// else, when one is first needed, the app's (`remote::file_store`).
    pub fn store(&self) -> Option<Arc<Store>> {
        self.store.get_or_init(|| crate::remote::file_store().ok().map(Arc::new)).clone()
    }

    /// `store` the one chunks are kept in, unless one is already (daemons
    /// in one process, as tests run them, share the first's): which.
    pub fn use_store(&self, store: Arc<Store>) -> Arc<Store> {
        self.store.get_or_init(|| Some(store.clone())).clone().unwrap_or(store)
    }

    /// A host to fetch from, and whom to wake when a chunk drawn comes;
    /// what `detach` takes.
    pub fn attach(&self, host: Arc<dyn Host>, wake: Option<crate::remote::Wake>) -> u64 {
        let id = self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.hosts.lock().unwrap().push((id, host, wake));
        id
    }

    pub fn detach(&self, id: u64) {
        self.hosts.lock().unwrap().retain(|(i, _, _)| *i != id);
    }

    /// From the hosts, kept in the store.
    fn fetch(&self, h: &Hash) -> Option<Vec<u8>> {
        let hosts: Vec<Arc<dyn Host>> = self.hosts.lock().unwrap().iter().map(|(_, h, _)| h.clone()).collect();
        for host in hosts {
            let mut got = None;
            let _ = host.get(&[*h], &mut |hh, b| {
                if hh == *h && Hash::of(&b) == *h {
                    got = Some(b);
                }
            });
            if let Some(b) = got {
                if let Some(s) = self.store() {
                    let _ = s.put_as(h, &b);
                }
                return Some(b);
            }
        }
        None
    }
}

impl apex_core::text::Source for Chunks {
    fn get(&self, h: &Hash) -> Option<Vec<u8>> {
        self.store().and_then(|s| s.get(h)).or_else(|| self.fetch(h))
    }

    fn now(&self, h: &Hash) -> Option<Vec<u8>> {
        if let Some(b) = self.store().and_then(|s| s.get(h)) {
            return Some(b);
        }
        if self.wanted.lock().unwrap().insert(*h) {
            let (me, h) = (CHUNKS.get().cloned(), *h);
            std::thread::spawn(move || {
                let Some(me) = me else { return };
                let got = me.fetch(&h).is_some();
                me.wanted.lock().unwrap().remove(&h);
                if got {
                    let wakes: Vec<_> = me.hosts.lock().unwrap().iter().filter_map(|(_, _, w)| w.clone()).collect();
                    for w in wakes {
                        w();
                    }
                }
            });
        }
        None
    }

    fn keep(&self, h: &Hash, bytes: &[u8]) {
        if let Some(s) = self.store().filter(|s| !s.has(h)) {
            let _ = s.put_as(h, bytes);
        }
    }
}
