//! The threads that draw pages. Whoever shows a document (a `Client`)
//! says what it wants drawn, most wanted first, and says it again
//! whenever that changes -- a scroll, a zoom: what was asked before and
//! not yet begun is forgotten, so the threads are only ever on what is
//! wanted now. Each bitmap is handed back as it is done, on the thread
//! that made it.
//!
//! A thread keeps what it has learnt of the document it last drew from
//! (`Raster`), and takes work on that document before any other's.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::raster::{Bitmap, Part, Raster};
use crate::Document;

/// What to draw: a page (from 0) at a scale, whole or in part.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key {
    pub page: usize,
    /// Pixels to the point.
    pub scale: f32,
    pub part: Option<Part>,
    /// Without the images not drawn before (`Raster::draw`).
    pub quick: bool,
}

/// One thing wanted. (A name for the list's element, should it come to
/// say more than its key.)
pub type Want = Key;

/// A bitmap, done.
pub struct Done {
    pub key: Key,
    pub bitmap: Bitmap,
    /// How long the drawing took.
    pub took: Duration,
    /// How long from its being asked for to its being done.
    pub waited: Duration,
}

type Deliver = Arc<dyn Fn(Done) + Send + Sync>;

struct Asked {
    doc: Arc<Document>,
    deliver: Deliver,
    /// Wanted and not begun, most wanted first, each with when it was
    /// first asked for.
    wants: Vec<(Key, Instant)>,
    /// Being drawn now.
    doing: Vec<Key>,
}

#[derive(Default)]
struct State {
    clients: HashMap<u64, Asked>,
    next: u64,
    /// Whose turn it is among the clients, so none is starved.
    turn: u64,
    stop: bool,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

/// The threads. Dropped, they stop once what they are on is done.
pub struct Pool {
    shared: Arc<Shared>,
}

/// One shower of one document. Dropped, what it wanted is forgotten.
pub struct Client {
    shared: Arc<Shared>,
    id: u64,
}

struct Job {
    client: u64,
    doc: Arc<Document>,
    deliver: Deliver,
    key: Key,
    asked: Instant,
}

impl Pool {
    /// `threads` of them (0: as many as suits this machine -- four
    /// where it has ten cores, each sharing its drawing over a few more:
    /// `raster::threads`. Measured: four by three draws the slowest
    /// pages soonest, and as many pages a second as eight alone).
    pub fn new(threads: usize) -> Pool {
        let n = if threads > 0 { threads } else { (std::thread::available_parallelism().map_or(4, |n| n.get()) / 2).saturating_sub(1).clamp(2, 4) };
        let shared = Arc::new(Shared { state: Mutex::new(State::default()), wake: Condvar::new() });
        for i in 0..n {
            let shared = shared.clone();
            let _ = std::thread::Builder::new().name(format!("pdf-{i}")).spawn(move || work(&shared));
        }
        Pool { shared }
    }

    /// A client for `doc`: each bitmap it asks for goes to `deliver`,
    /// called on the thread that drew it.
    pub fn client(&self, doc: Arc<Document>, deliver: impl Fn(Done) + Send + Sync + 'static) -> Client {
        let mut s = self.shared.state.lock().unwrap();
        s.next += 1;
        let id = s.next;
        s.clients.insert(id, Asked { doc, deliver: Arc::new(deliver), wants: Vec::new(), doing: Vec::new() });
        Client { shared: self.shared.clone(), id }
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.shared.state.lock().unwrap().stop = true;
        self.shared.wake.notify_all();
    }
}

impl Client {
    /// What is wanted now, most wanted first: all of it, in place of
    /// what was wanted before. What is being drawn already is not begun
    /// again; what was asked for before keeps the time it was asked.
    pub fn want(&self, keys: &[Key]) {
        let mut s = self.shared.state.lock().unwrap();
        let Some(a) = s.clients.get_mut(&self.id) else { return };
        if a.wants.len() == keys.len() && a.wants.iter().zip(keys).all(|(w, k)| w.0 == *k) {
            return;
        }
        let now = Instant::now();
        let old = std::mem::take(&mut a.wants);
        a.wants = keys.iter().filter(|k| !a.doing.contains(k)).map(|k| (*k, old.iter().find(|o| o.0 == *k).map_or(now, |o| o.1))).collect();
        let n = a.wants.len();
        drop(s);
        if n == 1 {
            self.shared.wake.notify_one();
        } else if n > 1 {
            self.shared.wake.notify_all();
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.shared.state.lock().unwrap().clients.remove(&self.id);
        // (a thread keeping this document's caches lets them go)
        self.shared.wake.notify_all();
    }
}

/// The next job: one on `mine` (the document this thread knows) if
/// there is one, else the next client's in turn.
fn take(s: &mut State, mine: Option<&Arc<Document>>) -> Option<Job> {
    let mut ids: Vec<u64> = s.clients.iter().filter(|(_, a)| !a.wants.is_empty()).map(|(id, _)| *id).collect();
    if ids.is_empty() {
        return None;
    }
    ids.sort_unstable();
    let own = mine.and_then(|d| ids.iter().copied().find(|id| Arc::ptr_eq(&s.clients[id].doc, d)));
    let id = own.unwrap_or_else(|| ids.iter().copied().find(|id| *id > s.turn).unwrap_or(ids[0]));
    s.turn = id;
    let a = s.clients.get_mut(&id)?;
    let (key, asked) = a.wants.remove(0);
    a.doing.push(key);
    Some(Job { client: id, doc: a.doc.clone(), deliver: a.deliver.clone(), key, asked })
}

fn work(shared: &Shared) {
    let mut job: Option<Job> = None;
    loop {
        // a job on a document: every job on it that follows is done
        // with what this one leaves behind
        let first = match job.take() {
            Some(j) => j,
            None => {
                let mut s = shared.state.lock().unwrap();
                loop {
                    if s.stop {
                        return;
                    }
                    if let Some(j) = take(&mut s, None) {
                        break j;
                    }
                    s = shared.wake.wait(s).unwrap();
                }
            }
        };
        let doc = first.doc.clone();
        let mut raster = Raster::new(&doc);
        let mut next = Some(first);
        while let Some(j) = next.take() {
            let t = Instant::now();
            let bitmap = raster.draw(j.key.page, j.key.scale, j.key.part, j.key.quick);
            let done = Done { key: j.key, bitmap, took: t.elapsed(), waited: j.asked.elapsed() };
            let mut s = shared.state.lock().unwrap();
            // (a client gone, or wanting other things now, is still
            // given what was begun for it: it may keep it or not)
            if let Some(a) = s.clients.get_mut(&j.client) {
                a.doing.retain(|k| *k != j.key);
                drop(s);
                (j.deliver)(done);
                s = shared.state.lock().unwrap();
            }
            loop {
                if s.stop {
                    return;
                }
                match take(&mut s, Some(&doc)) {
                    Some(j) if Arc::ptr_eq(&j.doc, &doc) => {
                        next = Some(j);
                        break;
                    }
                    // another document's: this one's caches go
                    Some(j) => {
                        job = Some(j);
                        break;
                    }
                    None => {}
                }
                // nothing to do. A document no one shows any more is let go
                if !s.clients.values().any(|a| Arc::ptr_eq(&a.doc, &doc)) {
                    break;
                }
                s = shared.wake.wait(s).unwrap();
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::mpsc;

    /// A PDF of `n` blank pages.
    pub(crate) fn blank(n: usize) -> Vec<u8> {
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut at = Vec::new();
        let kids: String = (0..n).map(|i| format!("{} 0 R ", i + 3)).collect();
        let mut objs = vec!["<< /Type /Catalog /Pages 2 0 R >>".to_string(), format!("<< /Type /Pages /Kids [{kids}] /Count {n} >>")];
        objs.extend((0..n).map(|_| "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 300] >>".to_string()));
        for (i, o) in objs.iter().enumerate() {
            at.push(out.len());
            out.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).bytes());
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).bytes());
        for a in at {
            out.extend(format!("{a:010} 00000 n \n").bytes());
        }
        out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).bytes());
        out
    }

    #[test]
    fn what_is_wanted_is_drawn_and_handed_back_at_the_size_asked() {
        let doc = Document::open(Arc::new(blank(5))).unwrap();
        assert_eq!((doc.pages(), doc.size(0)), (5, (200., 300.)));
        let pool = Pool::new(3);
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let client = pool.client(doc, move |d| tx.lock().unwrap().send(d).unwrap());
        let keys: Vec<Key> = (0..5).map(|page| Key { page, scale: 2., part: None, quick: false }).chain([Key { page: 1, scale: 4., part: Some([100, 200, 64, 32]), quick: true }]).collect();
        client.want(&keys);
        let mut got = Vec::new();
        for _ in 0..keys.len() {
            let d = rx.recv_timeout(Duration::from_secs(20)).expect("drawn");
            let want = d.key.part.map_or((400, 600), |p| (p[2], p[3]));
            assert_eq!((d.bitmap.width, d.bitmap.height), want);
            assert_eq!(d.bitmap.data.len(), (want.0 * want.1 * 4) as usize);
            // a blank page is white
            assert!(d.bitmap.data.iter().all(|b| *b == 255));
            got.push(d.key);
        }
        for k in &keys {
            assert!(got.contains(k), "{k:?}");
        }
        // nothing more comes: each was drawn once
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
    }

    #[test]
    fn two_documents_shown_at_once_are_both_drawn() {
        let pool = Pool::new(2);
        let (tx, rx) = mpsc::channel();
        let clients: Vec<Client> = (0..2)
            .map(|i| {
                let tx = Mutex::new(tx.clone());
                pool.client(Document::open(Arc::new(blank(3))).unwrap(), move |d| tx.lock().unwrap().send((i, d.key.page)).unwrap())
            })
            .collect();
        for c in &clients {
            c.want(&[0, 1, 2].map(|page| Key { page, scale: 1., part: None, quick: false }));
        }
        let mut got: Vec<(i32, usize)> = (0..6).map(|_| rx.recv_timeout(Duration::from_secs(20)).expect("drawn")).collect();
        got.sort();
        assert_eq!(got, [(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2)]);
    }

    #[test]
    fn bytes_that_are_no_pdf_are_refused() {
        assert!(matches!(Document::open(Arc::new(b"hello".to_vec())), Err(crate::Error::Unreadable(_))));
    }
}
