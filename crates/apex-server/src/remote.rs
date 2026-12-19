//! The client side of the attach protocol. A [`Link`] is the connection:
//! the owner drives its `Node` over a mirror `Log` exactly as in-process,
//! calls [`Link::flush`] to ship what it sequenced, and feeds messages from
//! [`Link::rx`] to [`Link::handle`] to keep up with the server. [`Remote`]
//! bundles a link with its log and node for headless clients.

use std::collections::HashMap;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

use apex_core::log::MirrorHook;
use apex_core::*;

use crate::proto::{Answer, IoFrame, NavAnswer, read_frame, write_frame, ClientMsg, Request, ServerMsg, Script, SessionInfo, WindowEvent};
use crate::{proposal, Proposal};

/// The outbound side of a link, shared: its owner, the mirror's hook,
/// the reader and the plane's threads all send on it, a frame whole
/// and in the order sent.
///
/// A tool's, or a command's, is written where it is sent (`Direct`):
/// what it has said is with the system when `send` returns, so it may
/// end the moment after. The app's is queued for a thread of its own to
/// write (`Queued`): the app sends from the thread it draws on, and a
/// write there waits for as long as whatever carries the link takes it
/// -- an ssh that has stalled, its pipe full, was the whole app standing
/// still. Queued, `send` never waits; `settle` does, a little, where
/// what was said must be gone before the link is (`Link::close`).
#[derive(Clone)]
pub struct Outbound(Arc<Out>);

enum Out {
    Direct(Mutex<BufWriter<Box<dyn Write + Send>>>),
    Queued(Arc<Queue>),
}

/// Frames waiting to be written, and the thread that writes them.
struct Queue {
    state: Mutex<Waiting>,
    /// Told when there is more to write, or no one left to send.
    more: std::sync::Condvar,
    /// Told when all that was sent has been written, or cannot be.
    idle: std::sync::Condvar,
}

#[derive(Default)]
struct Waiting {
    frames: Vec<Vec<u8>>,
    /// Since when the thread has been writing what it last took.
    writing: Option<std::time::Instant>,
    /// The write that failed: nothing more is taken.
    broken: Option<io::ErrorKind>,
    /// Every `Outbound` is gone: what waits is written, and that is all.
    closed: bool,
}

/// Every queue there is, for `settle_writes`.
static QUEUES: Mutex<Vec<std::sync::Weak<Queue>>> = Mutex::new(Vec::new());

/// One frame as its bytes: `proto::write_frame`'s.
fn frame(m: &ClientMsg) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    write_frame(&mut bytes, m)?;
    Ok(bytes)
}

impl Queue {
    fn start(writer: Box<dyn Write + Send>) -> Arc<Queue> {
        let q = Arc::new(Queue { state: Mutex::new(Waiting::default()), more: std::sync::Condvar::new(), idle: std::sync::Condvar::new() });
        {
            let mut all = QUEUES.lock().unwrap();
            all.retain(|w| w.strong_count() > 0);
            all.push(Arc::downgrade(&q));
        }
        let mine = q.clone();
        thread::spawn(move || {
            let mut w = BufWriter::new(writer);
            loop {
                // all that waits, taken at once: one flush for it
                let batch = {
                    let mut s = mine.state.lock().unwrap();
                    while s.frames.is_empty() && !s.closed {
                        s = mine.more.wait(s).unwrap();
                    }
                    if s.frames.is_empty() {
                        break;
                    }
                    s.writing = Some(std::time::Instant::now());
                    std::mem::take(&mut s.frames)
                };
                let wrote = batch.iter().try_for_each(|f| w.write_all(f)).and_then(|()| w.flush());
                let mut s = mine.state.lock().unwrap();
                s.writing = None;
                if let Err(e) = wrote {
                    s.broken = Some(e.kind());
                    s.frames.clear();
                    mine.idle.notify_all();
                    break;
                }
                if s.frames.is_empty() {
                    mine.idle.notify_all();
                }
            }
            // (the writer goes with the thread: the other side sees the
            // end of what was said)
        });
        q
    }

    fn push(&self, frames: impl IntoIterator<Item = Vec<u8>>) -> io::Result<()> {
        let mut s = self.state.lock().unwrap();
        if let Some(kind) = s.broken {
            return Err(kind.into());
        }
        s.frames.extend(frames);
        self.more.notify_one();
        Ok(())
    }

    /// Wait for what was sent to be written: true when it has been.
    /// The wait ends when the thread has been at one write for
    /// `patience` -- from before this was asked, if it was: a link that
    /// has stood still that long already is not waited for at all.
    fn settle(&self, patience: std::time::Duration) -> bool {
        let mut s = self.state.lock().unwrap();
        let until = s.writing.unwrap_or_else(std::time::Instant::now) + patience;
        loop {
            if s.broken.is_some() {
                return false;
            }
            if s.frames.is_empty() && s.writing.is_none() {
                return true;
            }
            let left = until.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return false;
            }
            s = self.idle.wait_timeout(s, left).unwrap().0;
        }
    }
}

impl Drop for Out {
    fn drop(&mut self) {
        if let Out::Queued(q) = self {
            q.state.lock().unwrap().closed = true;
            q.more.notify_one();
        }
    }
}

impl Outbound {
    /// Written where it is sent.
    fn direct(writer: Box<dyn Write + Send>) -> Outbound {
        Outbound(Arc::new(Out::Direct(Mutex::new(BufWriter::new(writer)))))
    }

    /// Written by a thread of its own.
    fn queued(writer: Box<dyn Write + Send>) -> Outbound {
        Outbound(Arc::new(Out::Queued(Queue::start(writer))))
    }

    pub fn send(&self, m: &ClientMsg) -> io::Result<()> {
        self.send_all(std::slice::from_ref(m))
    }

    /// Several, together: nothing of another sender's among them, and
    /// one flush for them all.
    pub fn send_all(&self, ms: &[ClientMsg]) -> io::Result<()> {
        match &*self.0 {
            Out::Direct(w) => {
                let mut w = w.lock().unwrap();
                for m in ms {
                    write_frame(&mut *w, m)?;
                }
                w.flush()
            }
            Out::Queued(q) => q.push(ms.iter().map(frame).collect::<io::Result<Vec<_>>>()?),
        }
    }

    /// Wait until what was sent has been written (`Queue::settle`):
    /// true when it has. What is written where it is sent always has.
    pub fn settle(&self, patience: std::time::Duration) -> bool {
        match &*self.0 {
            Out::Direct(_) => true,
            Out::Queued(q) => q.settle(patience),
        }
    }
}

/// Wait, `patience` in all, until every link whose writes are queued
/// has written what was sent on it: for a program about to end, whose
/// threads end with it wherever they are.
pub fn settle_writes(patience: std::time::Duration) {
    let until = std::time::Instant::now() + patience;
    let all: Vec<Arc<Queue>> = QUEUES.lock().unwrap().iter().filter_map(|w| w.upgrade()).collect();
    for q in all {
        q.settle(until.saturating_duration_since(std::time::Instant::now()));
    }
}

/// How long a link being closed waits for what was sent on it to be
/// written (`Outbound::settle`).
const CLOSING: std::time::Duration = std::time::Duration::from_millis(500);

struct Hook(Outbound);

impl MirrorHook for Hook {
    fn create_shard(&mut self, shard: Shard, _creator: AttachmentId) {
        let _ = self.0.send(&ClientMsg::CreateShard { shard });
    }
    fn delete_shard(&mut self, shard: Shard) {
        let _ = self.0.send(&ClientMsg::DeleteShard { shard });
    }
}

pub struct Link {
    pub attachment: AttachmentId,
    pub kind: AttachmentKind,
    out: Outbound,
    /// Messages from the server, delivered by the reader thread.
    pub rx: Receiver<ServerMsg>,
    /// How far each led shard has been shipped.
    sent: HashMap<Shard, Seq>,
    /// Latest `Ack` per shard.
    pub acked: HashMap<Shard, Seq>,
    /// How far each shard went when this link attached: the daemon's own
    /// snapshot, and so what it has without any `Ack` saying so.
    base: HashMap<Shard, Seq>,
    /// Windows made by proposals since the last `take_made`.
    made: Vec<WindowId>,
    /// Text a program put into a buffer through a proposal since the last
    /// `take_outputs`: `(buffer, at, end)`, for acme's scrolling rule.
    outputs: Vec<(BufferId, usize, usize)>,
    /// Answers to this tool's proposals, by its ids.
    pub applied: HashMap<u64, Result<Option<WindowId>, String>>,
    /// The last session listing received.
    pub sessions: Option<Vec<SessionInfo>>,
    /// The session environment, after an `Env`.
    pub env: Option<Vec<(String, String)>>,
    /// A dry-run plumb's report, after a `Plumb{dry}`.
    pub trace: Option<Vec<String>>,
    /// Every trace that has come and not been taken, in the order asked
    /// (a UI asks many, for what a click would do: `Acme::hint_asked`).
    pub traces: Vec<Vec<String>>,
    /// How the last plumb asked here ended (`Plumbed`).
    pub plumbed: Option<(bool, String)>,
    /// Plumbs handed to this tool by rules naming it, to answer with
    /// `Answer` (`Remote::plumb_ack`).
    pub plumbs: Vec<ToolPlumb>,
    /// Other questions for us (where a link in a page of ours goes), to
    /// answer with `Remote::answer` -- asked only while
    /// `answers_navigation`; else answered `Default` here at once.
    pub asks: Vec<(u64, Request)>,
    pub answers_navigation: bool,
    /// Answers to questions we asked (`ask`): none when nobody answered.
    pub answered: Vec<(u64, Option<Answer>)>,
    /// What happened in windows of ours (`WindowEvent`), kept while
    /// `wants_window_events`.
    pub window_events: Vec<(FaceRef, WindowEvent)>,
    pub wants_window_events: bool,
    /// Messages owners posted to their pages' scripts, for us to deliver
    /// (we lead).
    pub page_posts: Vec<(FaceRef, String)>,
    /// The id of the rule last added.
    pub rule_added: Option<RuleId>,
    /// What rules asked this client to do (`ClientDo`): (id, verb, args),
    /// for the owner to carry out and answer with `Applied{id}`. Only a
    /// UI is asked; anything else refuses at once.
    pub client_asks: Vec<(u64, String, String)>,
    /// Frames that arrived on the I/O plane, by stream, in order (those
    /// no thread waits for through `io_plane`).
    pub io: Vec<(u32, IoFrame)>,
    /// Stream ids (odd; the server opens none), shared with threads.
    ids: crate::plane::IoIds,
    /// Streams whose frames go to a thread rather than `io`.
    sinks: crate::plane::IoSinks,
    /// Terminal text read with `TermRead`.
    pub term_lines: Vec<(TermId, String)>,
    /// What `TermEdit`s printed, by window.
    pub term_edited: Vec<(WindowId, Result<String, String>)>,
    /// Where `TermFind`s found their text.
    pub term_found: Vec<(TermId, Option<((u16, u64), (u16, u64))>)>,
    /// Texts programs put on the clipboard (OSC 52), for the UI's.
    pub clips: Vec<String>,
    /// Clipboard reads asked of us, a UI, by programs in the session
    /// (`clip.rs`): (id, what), to answer on `PUT apex-clip-answer:ID`.
    pub clip_asks: Vec<(u64, String)>,
    /// What programs put on the clipboard that is not text (an image):
    /// (what, its bytes), for the UI's.
    pub clip_puts: Vec<(String, Vec<u8>)>,
    /// The daemon's protocol and build id, as it said them first.
    pub build: Option<(u32, String)>,
    /// What completes a path, as `Candidates` asked (^F).
    pub candidates: Vec<crate::proto::Candidates>,
    /// ⌘O's matches as they came (`ServerMsg::Found`), for the UI to take.
    pub found: Vec<ServerMsg>,
    /// When the last `Pong` arrived (the owner's heartbeat).
    pub last_pong: Option<std::time::Instant>,
    /// The session was ended under us (`Ended`): the link closes next.
    pub ended: Option<String>,
    /// The last error the daemon sent this connection.
    pub error: Option<String>,
    /// Where the last edit by another attachment ended, per buffer: in a
    /// win's window, the output point, where the prompt is.
    pub foreign_end: HashMap<BufferId, usize>,
    /// The last entry flushed on each shard and when, until its `Ack`.
    pending_ack: HashMap<Shard, (Seq, std::time::Instant)>,
    /// How long the last `Ack` took to come back, in milliseconds.
    pub ack_ms: Option<u64>,
    next_id: u64,
    /// Closes the transport on drop, so the reader thread ends and the
    /// server sees the attachment go.
    closer: Option<Box<dyn FnOnce() + Send>>,
    /// What the bridge under the link says on its stderr (`bridge`): none
    /// for a socket, or a bridge whose stderr is the caller's own.
    said: Option<Said>,
    /// A UI's: it was not given the lead when it attached -- another UI
    /// led, and it did not mean to take it (`Attach::lead`). It stepped
    /// aside, where one that led and was fenced later had the lead taken.
    pub joined_watching: bool,
    /// Its host, as where texts' chunks are had from (`blobs::Chunks`).
    chunks: Option<(u64, Arc<crate::blobs::Chunks>)>,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.close();
    }
}

impl Link {
    /// End the transport now: the reader thread ends, and a bridge behind
    /// it is ended with its process group.
    pub fn close(&mut self) {
        if let Some((id, c)) = self.chunks.take() {
            c.detach(id);
        }
        if let Some(c) = self.closer.take() {
            // what was said goes first, where it can (a thread writes
            // the app's: `Outbound`)
            self.out.settle(CLOSING);
            c();
        }
    }

    /// The last of what the bridge under the link said for itself (ssh's
    /// "Connection to box closed by remote host."): why a link that ended
    /// did, as far as anything says. None when it said nothing.
    pub fn last_words(&self) -> Option<String> {
        self.said.as_ref()?.last()
    }
}

/// How an attach is made, whatever carries it (`Link::attach_over`,
/// `Link::attach_via`).
pub struct Attach<'a> {
    /// The session: its id, a unique prefix of it, or its label.
    pub session: &'a str,
    /// When the daemon has no such session: one of this label is made
    /// and attached to instead. None: the session must be there.
    pub create: Option<&'a str>,
    /// What the attachment is called (who leads, in another's banner).
    pub name: &'a str,
    pub kind: AttachmentKind,
    pub wake: Option<Wake>,
    /// A UI's: whether it means to lead -- to take the lead from a UI
    /// that has it -- and the client's own name for itself, by which the
    /// daemon knows an attachment it left behind (`ClientMsg::Hello`).
    /// One that does not mean to still leads where no other UI does.
    pub lead: bool,
    pub client: &'a str,
}

/// The hello of a client that says nothing of leading (a command, a
/// test, a tool attached as a UI): it means to, as every UI once did,
/// and has no name.
const LEADS: (bool, &str) = (true, "");

/// How long a daemon has to say its first word (`Build`) on a new
/// connection, and then to send the session (`Welcome`, which carries
/// the whole snapshot and can be long in coming over a slow link).
pub const FIRST_WORD: std::time::Duration = std::time::Duration::from_secs(20);
pub const WELCOME: std::time::Duration = std::time::Duration::from_secs(60);

/// What a bridge wrote on its stderr: the last few kilobytes of it, read
/// by a thread as it comes. ssh says there why it could not connect, or
/// why it stopped, and nothing else does.
#[derive(Clone, Default)]
pub struct Said(Arc<(Mutex<(String, bool)>, std::sync::Condvar)>);

impl Said {
    /// As much as is kept: a refusal is a line or two, and a banner
    /// before it (a changed host key's) not much more.
    const KEPT: usize = 4096;

    fn read_from(&self, mut from: impl Read + Send + 'static) {
        let said = self.clone();
        thread::spawn(move || {
            let mut buf = [0u8; 1024];
            loop {
                match from.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => said.push(&String::from_utf8_lossy(&buf[..n])),
                }
            }
            let (m, done) = &*said.0;
            m.lock().unwrap().1 = true;
            done.notify_all();
        });
    }

    fn push(&self, text: &str) {
        let mut g = self.0 .0.lock().unwrap();
        g.0.push_str(text);
        if g.0.len() > Self::KEPT {
            let mut cut = g.0.len() - Self::KEPT;
            while !g.0.is_char_boundary(cut) {
                cut += 1;
            }
            g.0.drain(..cut);
        }
    }

    /// Wait, up to `limit`, for the bridge to have said all it will (its
    /// stderr closed): it is ended first, and its last line may still be
    /// on its way.
    pub fn settle(&self, limit: std::time::Duration) {
        let (m, done) = &*self.0;
        let _ = done.wait_timeout_while(m.lock().unwrap(), limit, |g| !g.1);
    }

    /// The last of it, in a line (`last_words`).
    pub fn last(&self) -> Option<String> {
        last_words(&self.0 .0.lock().unwrap().0)
    }
}

/// The last two lines of what a bridge said that say anything, as one:
/// ssh's reason is its last line ("Permission denied (publickey).", "Host
/// key verification failed."), and the one before often says of what. A
/// line of rule (the `@@@@` round a warning) says nothing.
pub fn last_words(said: &str) -> Option<String> {
    let lines: Vec<&str> = said.lines().map(str::trim).filter(|l| l.chars().any(|c| c.is_alphanumeric())).collect();
    if lines.is_empty() {
        return None;
    }
    let words: String = lines[lines.len().saturating_sub(2)..].join("; ");
    Some(if words.chars().count() > 300 { format!("{}…", words.chars().take(300).collect::<String>()) } else { words })
}

/// An attach's failure with what the bridge said for itself after it:
/// "closed before welcome: ssh: connect to host box port 22: Connection
/// refused". The kind is kept (a daemon of another protocol is still
/// `Unsupported`).
fn with_words(e: io::Error, said: Option<String>) -> io::Error {
    match said {
        Some(words) if !e.to_string().contains(&words) => io::Error::new(e.kind(), format!("{e}: {words}")),
        _ => e,
    }
}

/// Called by the reader thread after queuing a message, so an event loop
/// that cannot block on `rx` knows to poll.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

impl Link {
    /// Connect to the daemon at `path` and attach to `session`. Blocks for
    /// the welcome; returns the link and the mirror log and node to drive.
    pub fn connect(path: &Path, session: &str, name: &str, kind: AttachmentKind, wake: Option<Wake>) -> io::Result<(Link, Log, Node)> {
        let stream = UnixStream::connect(path)?;
        Self::over(stream, session, name, kind, wake)
    }

    pub fn over(stream: UnixStream, session: &str, name: &str, kind: AttachmentKind, wake: Option<Wake>) -> io::Result<(Link, Log, Node)> {
        let w = stream.try_clone()?;
        let closer = stream.try_clone()?;
        Self::over_streams(
            Box::new(stream),
            Box::new(w),
            Some(Box::new(move || {
                let _ = closer.shutdown(std::net::Shutdown::Both);
            })),
            session,
            name,
            kind,
            wake,
        )
    }

    /// Attach over any pair of byte streams, as `how` says. `closer` ends
    /// the transport: it is the link's from here, and is called when the
    /// attach fails too -- a bridge that never produced a link is not
    /// left running.
    pub fn attach_over(reader: Box<dyn Read + Send>, writer: Box<dyn Write + Send>, closer: Option<Box<dyn FnOnce() + Send>>, how: Attach) -> io::Result<(Link, Log, Node)> {
        let script = if how.kind == AttachmentKind::Ui { local_attach() } else { None };
        Self::over_streams_inner(reader, writer, closer, how.session, how.name, how.kind, how.wake, how.create.map(str::to_string), script, (how.lead, how.client))
    }

    /// Attach to the daemon on the socket at `path`, as `how` says.
    pub fn attach_socket(path: &Path, how: Attach) -> io::Result<(Link, Log, Node)> {
        let stream = UnixStream::connect(path)?;
        let w = stream.try_clone()?;
        let closer = stream.try_clone()?;
        Self::attach_over(
            Box::new(stream),
            Box::new(w),
            Some(Box::new(move || {
                let _ = closer.shutdown(std::net::Shutdown::Both);
            })),
            how,
        )
    }

    /// Attach through a bridge command's stdin and stdout (`bridge`),
    /// its stderr kept: an attach that fails says what the bridge said
    /// (ssh's own reason), and a link that ends later has it in
    /// `last_words`.
    pub fn attach_via(cmd: &str, how: Attach) -> io::Result<(Link, Log, Node)> {
        let (stdin, stdout, closer, said) = bridge(cmd)?;
        match Self::attach_over(Box::new(stdout), Box::new(stdin), Some(closer), how) {
            Ok((mut link, log, node)) => {
                link.said = Some(said);
                Ok((link, log, node))
            }
            Err(e) => {
                // the bridge was ended with the attach: its last line
                // may be a moment behind
                said.settle(std::time::Duration::from_millis(500));
                Err(with_words(e, said.last()))
            }
        }
    }

    /// `over_streams`, making the session first if the daemon has none
    /// of that name (a UI opening a session it was told to).
    /// `over`, making the session when the daemon has none named
    /// `session` (its id, or its label): then one labelled `label` is
    /// made and attached to instead.
    pub fn over_streams_creating(
        reader: Box<dyn Read + Send>,
        writer: Box<dyn Write + Send>,
        closer: Option<Box<dyn FnOnce() + Send>>,
        session: &str,
        label: &str,
        name: &str,
        kind: AttachmentKind,
        wake: Option<Wake>,
    ) -> io::Result<(Link, Log, Node)> {
        let attach = if kind == AttachmentKind::Ui { local_attach() } else { None };
        Self::over_streams_inner(reader, writer, closer, session, name, kind, wake, Some(label.to_string()), attach, LEADS)
    }

    /// Attach over any byte stream pair: a child's stdout and stdin, say,
    /// with `ssh host apex attach --stdio session` as the child.
    pub fn over_streams(
        reader: Box<dyn Read + Send>,
        writer: Box<dyn Write + Send>,
        closer: Option<Box<dyn FnOnce() + Send>>,
        session: &str,
        name: &str,
        kind: AttachmentKind,
        wake: Option<Wake>,
    ) -> io::Result<(Link, Log, Node)> {
        let attach = if kind == AttachmentKind::Ui { local_attach() } else { None };
        Self::over_streams_inner(reader, writer, closer, session, name, kind, wake, None, attach, LEADS)
    }

    #[allow(clippy::too_many_arguments)]
    fn over_streams_inner(
        reader: Box<dyn Read + Send>,
        writer: Box<dyn Write + Send>,
        closer: Option<Box<dyn FnOnce() + Send>>,
        session: &str,
        name: &str,
        kind: AttachmentKind,
        wake: Option<Wake>,
        create: Option<String>,
        attach: Option<Script>,
        (lead, client): (bool, &str),
    ) -> io::Result<(Link, Log, Node)> {
        // ended with the attach when the attach fails, however it does
        let mut closer = Closer(closer);
        // the app sends from the thread it draws on, which nothing may
        // hold up; a tool, or a command, may end as soon as it has spoken
        let out = if kind == AttachmentKind::Ui { Outbound::queued(writer) } else { Outbound::direct(writer) };
        let (tx, rx) = channel::<ServerMsg>();
        let sinks = crate::plane::IoSinks::new();
        let ids = crate::plane::IoIds::new();
        // a text sent as its chunks has them from the host, over this
        // link's plane, while it lasts (`blobs::Chunks`)
        let chunks = {
            let c = crate::blobs::chunks();
            let host = crate::blobs::PlaneHost(crate::plane::IoPlane::new(out.clone(), ids.clone(), sinks.clone()));
            Some((c.attach(Arc::new(host), wake.clone()), c))
        };
        spawn_reader(reader, tx, wake, sinks.clone(), out.clone());
        // a session named by its label alone is made if it is not there;
        // one named by its id is attached to as it is, and only when the
        // daemon has none (it was ended, or the daemon is new) is one of
        // the label made instead
        let mut create = create;
        if let Some(label) = create.as_deref() {
            if label == session {
                out.send(&ClientMsg::NewSession { name: label.to_string(), dir: None })?;
                create = None;
            }
        }
        out.send(&ClientMsg::Hello { session: session.to_string(), name: name.to_string(), kind, attach: attach.clone(), lead, client: client.to_string() })?;
        // a daemon that never answers must not hold a client forever, nor
        // for long: its first word is waited for a little (whatever
        // carries the link has its own patience before that: ssh's
        // ConnectTimeout), and once it has spoken, the session for longer
        let mut deadline = std::time::Instant::now() + FIRST_WORD;
        let mut build: Option<(u32, String)> = None;
        let (attachment, snapshot) = loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            let m = match rx.recv_timeout(left) {
                Ok(m) => m,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => return Err(io::Error::new(io::ErrorKind::TimedOut, no_welcome(build.is_some()))),
                Err(_) => return Err(io::Error::new(io::ErrorKind::ConnectionAborted, "closed before welcome")),
            };
            match m {
                ServerMsg::Build { protocol, id } => {
                    check_build(protocol, &id)?;
                    build = Some((protocol, id));
                    deadline = std::time::Instant::now() + WELCOME;
                }
                ServerMsg::Welcome { attachment, snapshot } => break (attachment, snapshot),
                ServerMsg::Error { text } if text.starts_with("no session") && create.is_some() => {
                    let label = create.take().unwrap();
                    out.send(&ClientMsg::NewSession { name: label.clone(), dir: None })?;
                    out.send(&ClientMsg::Hello { session: label, name: name.to_string(), kind, attach: attach.clone(), lead, client: client.to_string() })?;
                }
                ServerMsg::Error { text } => return Err(io::Error::other(text)),
                _ => {}
            }
        };
        let state = State::from_snapshot(&snapshot).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let log = Log::mirror(&state, Box::new(Hook(out.clone())));
        let mut node = Node::new(attachment);
        node.state = state;
        node.catch_up(&log).map_err(io::Error::other)?;
        let mut sent = HashMap::new();
        for shard in log.shards() {
            sent.insert(shard, log.last_seq(shard));
        }
        let base = sent.clone();
        let joined_watching = kind == AttachmentKind::Ui && log.lease(Shard::Layout).is_some_and(|l| l.holder != attachment || l.released.is_some());
        Ok((Link { attachment, kind, out, rx, sent, acked: HashMap::new(), base, made: Vec::new(), outputs: Vec::new(), applied: HashMap::new(), sessions: None, env: None, trace: None, traces: Vec::new(), plumbed: None, plumbs: Vec::new(), asks: Vec::new(), answers_navigation: false, answered: Vec::new(), window_events: Vec::new(), wants_window_events: false, page_posts: Vec::new(), rule_added: None, client_asks: Vec::new(), io: Vec::new(), ids, sinks, chunks, term_lines: Vec::new(), term_edited: Vec::new(), term_found: Vec::new(), candidates: Vec::new(), found: Vec::new(), clips: Vec::new(), clip_asks: Vec::new(), clip_puts: Vec::new(), build, last_pong: None, ended: None, error: None, foreign_end: HashMap::new(), pending_ack: HashMap::new(), ack_ms: None, next_id: 1, closer: closer.0.take(), said: None, joined_watching }, log, node))
    }

    pub fn send(&self, m: &ClientMsg) {
        let _ = self.out.send(m);
    }

    /// Ask a window's owner (where a link in its page goes): the id the
    /// answer comes back under, in `answered`.
    pub fn ask(&mut self, request: Request) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&ClientMsg::Ask { id, request });
        id
    }

    /// Tell the owner of a window's body what happened in it.
    pub fn window_event(&self, window: FaceRef, event: WindowEvent) {
        self.send(&ClientMsg::WindowEvent { window, event });
    }

    /// The outbound side, for a thread of the owner's that sends too.
    pub fn outbound(&self) -> Outbound {
        self.out.clone()
    }

    /// Open a stream on the I/O plane with a request; its id, for the
    /// frames that come back in `io`.
    pub fn io_open(&mut self, method: &str, url: &str, headers: &[(&str, &str)]) -> u32 {
        let stream = self.ids.next();
        let headers = headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        self.send(&ClientMsg::Io { stream, frame: IoFrame::Request { method: method.to_string(), url: url.to_string(), headers } });
        stream
    }

    /// The plane for threads: streams they open get their frames from the
    /// reader directly (WEB.md §2.3: the web view's proxy, `apexfile://`).
    pub fn io_plane(&self) -> crate::plane::IoPlane {
        crate::plane::IoPlane::new(self.out.clone(), self.ids.clone(), self.sinks.clone())
    }

    /// Send a proposal to the leader; the answer arrives in `applied`
    /// under the returned id.
    pub fn propose(&mut self, p: Proposal) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&ClientMsg::Propose { id, proposal: p });
        id
    }

    /// Ship every entry the node sequenced since the last flush.
    pub fn flush(&mut self, log: &Log) {
        let mut batch = Vec::new();
        for shard in log.shards().collect::<Vec<_>>() {
            let from = self.sent.get(&shard).copied().unwrap_or(0);
            let new = log.since(shard, from);
            if !new.is_empty() {
                let entries = new.to_vec();
                let last = entries.last().unwrap().seq;
                self.sent.insert(shard, last);
                // timed until acked, unless an earlier one still waits
                self.pending_ack.entry(shard).or_insert((last, std::time::Instant::now()));
                batch.push(ClientMsg::Append { shard, entries });
            }
        }
        if batch.is_empty() {
            return;
        }
        let _ = self.out.send_all(&batch);
    }

    /// Apply one message from the server. Returns `false` when the
    /// connection is finished.
    pub fn handle(&mut self, node: &mut Node, log: &mut Log, m: ServerMsg) -> bool {
        match m {
            ServerMsg::Build { .. } => {} // checked before the welcome
            ServerMsg::IoAck { .. } => {} // the reader's, for the pacer
            ServerMsg::Entries { shard, entries } => {
                if let Shard::Buffer(b) = shard {
                    for e in &entries {
                        if e.attachment != self.attachment {
                            if let Op::Buffer(BufferOp::Edit { q0, text, .. }) = &e.op {
                                self.foreign_end.insert(b, q0 + text.chars().count());
                            }
                        }
                    }
                }
                for e in entries {
                    if let Err(err) = log.append_entry(shard, e) {
                        eprintln!("remote: {shard}: {err}");
                        break;
                    }
                }
                if let Err(e) = node.catch_up(log) {
                    eprintln!("remote: catch up: {e}");
                }
                // whatever the server just handed us is its own; keep the
                // shipping mark past it so we never echo a follower's entries
                let last = log.last_seq(shard);
                let leads = self.leads(log, shard);
                self.compact_mirror(node, log, shard);
                let mark = self.sent.entry(shard).or_insert(0);
                if *mark < last && !leads {
                    *mark = last;
                }
            }
            ServerMsg::Propose { id, proposal } => {
                // a program's output into a text window (win's Insert),
                // applied here as the lead: where it ended is the prompt
                match &proposal {
                    Proposal::Insert { buffer, at, text, .. } => {
                        let end = at + text.chars().count();
                        self.foreign_end.insert(*buffer, end);
                        self.outputs.push((*buffer, *at, end));
                    }
                    Proposal::ReplaceRange { buffer, q0, text, .. } if !text.is_empty() => {
                        let end = q0 + text.chars().count();
                        self.foreign_end.insert(*buffer, end);
                        self.outputs.push((*buffer, *q0, end));
                    }
                    _ => {}
                }
                let result = match proposal {
                    // a rule asks this client for something only it can
                    // do: the owner answers when it has done it
                    Proposal::ClientDo { verb, args } if self.kind == AttachmentKind::Ui => {
                        self.client_asks.push((id, verb, args));
                        return true;
                    }
                    Proposal::ClientDo { verb, .. } => Err(format!("this client cannot {verb}")),
                    p => {
                        // a log held because its link looked down (its
                        // owner's doing) takes what the daemon sends it
                        // to apply: that it came says the link is there
                        let held = log.held();
                        log.hold(false);
                        let r = proposal::apply(node, log, p).map_err(|e| e.to_string());
                        log.hold(held);
                        r
                    }
                };
                match &result {
                    Ok(Some(w)) => self.made.push(*w),
                    Ok(None) => {}
                    Err(e) => eprintln!("remote: proposal: {e}"),
                }
                self.flush(log);
                if id != 0 {
                    self.send(&ClientMsg::Applied { id, result });
                }
            }
            ServerMsg::Applied { id, result } => {
                self.applied.insert(id, result);
            }
            ServerMsg::Sessions { sessions } => {
                self.sessions = Some(sessions);
            }
            // (the one found or made for it: a list of one)
            ServerMsg::Session { session } => {
                self.sessions = Some(vec![session]);
            }
            ServerMsg::Env { vars } => {
                self.env = Some(vars);
            }
            ServerMsg::PlumbTrace { lines } => {
                self.traces.push(lines.clone());
                self.trace = Some(lines);
            }
            ServerMsg::Plumbed { ok, why } => self.plumbed = Some((ok, why)),
            ServerMsg::Ask { id, request: Request::Plumb { rule, ctx, verb, text, dir, groups, at, sel, swept, word } } => self.plumbs.push(ToolPlumb { id, rule, ctx, verb, text, dir, groups, at, sel, swept, word }),
            // a link in a page of ours: ours to say where it goes when we
            // said we answer; else what the client would do, at once
            ServerMsg::Ask { id, request: request @ Request::Navigate { .. } } => {
                if self.answers_navigation {
                    self.asks.push((id, request));
                } else {
                    self.send(&ClientMsg::Answer { id, answer: Answer::Navigate(NavAnswer::Default) });
                }
            }
            ServerMsg::Answered { id, answer } => self.answered.push((id, answer)),
            ServerMsg::PostToPage { window, json } => self.page_posts.push((window, json)),
            ServerMsg::WindowEvent { window, event } => {
                if self.wants_window_events {
                    self.window_events.push((window, event));
                }
            }
            ServerMsg::RuleAdded { id } => self.rule_added = Some(id),
            ServerMsg::Io { stream, frame } => self.io.push((stream, frame)),
            ServerMsg::TermLines { term, text } => self.term_lines.push((term, text)),
            ServerMsg::TermEdited { window, out } => self.term_edited.push((window, out)),
            ServerMsg::TermFound { term, at } => self.term_found.push((term, at)),
            ServerMsg::Clipboard { text } => self.clips.push(text),
            ServerMsg::ClipboardAsk { id, want } => self.clip_asks.push((id, want)),
            ServerMsg::ClipboardPut { want, bytes } => self.clip_puts.push((want, bytes)),
            ServerMsg::Candidates(c) => self.candidates.push(c),
            m @ ServerMsg::Found { .. } => self.found.push(m),
            ServerMsg::Ack { shard, seq } => {
                self.acked.insert(shard, seq);
                self.compact_mirror(node, log, shard);
                if let Some((want, at)) = self.pending_ack.get(&shard).copied() {
                    if seq >= want {
                        self.ack_ms = Some(at.elapsed().as_millis() as u64);
                        self.pending_ack.remove(&shard);
                    }
                }
            }
            ServerMsg::Welcome { .. } => {}
            ServerMsg::Error { text } => {
                eprintln!("remote: server: {text}");
                self.error = Some(text);
            }
            ServerMsg::Pong { .. } => {
                self.last_pong = Some(std::time::Instant::now());
            }
            ServerMsg::Ended { label, .. } => self.ended = Some(label),
        }
        true
    }

    /// Forget the mirror's entries that are behind us: applied here, and
    /// (for a shard we lead) shipped and acked by the server. A mirror
    /// holds what is outstanding, not the session's whole history.
    fn compact_mirror(&mut self, node: &Node, log: &mut Log, shard: Shard) {
        let mut low = node.state.applied(shard);
        if self.leads(log, shard) {
            low = low.min(self.sent.get(&shard).copied().unwrap_or(0)).min(self.confirmed(shard));
        }
        log.compact(shard, low);
    }

    /// How far the daemon is known to have `shard`: its last `Ack`, or
    /// where the shard stood in the snapshot this link attached with --
    /// that much was the daemon's before anything was sent.
    pub fn confirmed(&self, shard: Shard) -> Seq {
        self.acked.get(&shard).copied().unwrap_or(0).max(self.base.get(&shard).copied().unwrap_or(0))
    }

    /// The shards this link leads that hold entries the daemon has not
    /// said it has, and how many: what a link that drops now would take
    /// with it. Empty on a link just attached, and whenever everything
    /// flushed has been acked.
    pub fn unconfirmed(&self, log: &Log) -> Vec<(Shard, u64)> {
        log.shards().filter(|s| self.leads(log, *s)).filter_map(|s| Some((s, log.last_seq(s).checked_sub(self.confirmed(s)).filter(|n| *n > 0)?))).collect()
    }

    fn leads(&self, log: &Log, shard: Shard) -> bool {
        log.lease(shard).is_some_and(|l| l.holder == self.attachment && l.released.is_none())
    }

    /// The text this link sequenced in buffers and the daemon has not
    /// said it has (`unconfirmed`), buffer by buffer: what a link that
    /// is let go now takes with it, for `recovered` to put back once the
    /// session is attached again.
    pub fn unsent(&self, log: &Log, node: &Node) -> Vec<Unsent> {
        let mut out = Vec::new();
        for (shard, _) in self.unconfirmed(log) {
            let Shard::Buffer(b) = shard else { continue };
            let runs = runs(log.since(shard, self.confirmed(shard)));
            if runs.is_empty() {
                continue;
            }
            // as the user knows it: a file's path, or whose tag it is
            let name = node.state.buffer(b).ok().map(|x| x.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| {
                match node.state.windows.iter().find(|(_, x)| x.tag == b) {
                    Some((w, _)) => format!("the tag of {}", Some(node.window_path(*w)).filter(|p| !p.is_empty()).unwrap_or_else(|| format!("window {}", w.0))),
                    None => format!("buffer {}", b.0),
                }
            });
            out.push(Unsent { buffer: b, name, runs });
        }
        out
    }

    /// Windows opened or looked in by proposals since the last call.
    pub fn take_made(&mut self) -> Vec<WindowId> {
        std::mem::take(&mut self.made)
    }

    /// What programs wrote into buffers since the last call.
    pub fn take_outputs(&mut self) -> Vec<(BufferId, usize, usize)> {
        std::mem::take(&mut self.outputs)
    }

    /// Drain everything queued from the server without blocking.
    pub fn poll(&mut self, node: &mut Node, log: &mut Log) -> bool {
        loop {
            match self.rx.try_recv() {
                Ok(m) => {
                    if !self.handle(node, log, m) {
                        return false;
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return true,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => return false,
            }
        }
    }
}

/// Ask a daemon for its sessions without attaching.
pub fn list_sessions(path: &Path) -> io::Result<Vec<SessionInfo>> {
    let mut s = UnixStream::connect(path)?;
    write_frame(&mut s, &ClientMsg::ListSessions)?;
    let mut r = BufReader::new(s);
    loop {
        match read_frame::<_, ServerMsg>(&mut r)? {
            Some(ServerMsg::Sessions { sessions }) => return Ok(sessions),
            Some(ServerMsg::Error { text }) => return Err(io::Error::other(text)),
            Some(ServerMsg::Build { protocol, id }) => check_build(protocol, &id)?,
            Some(_) => {}
            None => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "no answer")),
        }
    }
}

/// What the daemon at `path` says it is, without attaching: its protocol
/// and its build id, the first thing it says on any connection. One that
/// is not there, or says nothing in a couple of seconds, is an error.
pub fn daemon_build(path: &Path) -> io::Result<(u32, String)> {
    let s = UnixStream::connect(path)?;
    s.set_read_timeout(Some(std::time::Duration::from_secs(2)))?;
    let mut r = BufReader::new(s);
    loop {
        match read_frame::<_, ServerMsg>(&mut r)? {
            Some(ServerMsg::Build { protocol, id }) => return Ok((protocol, id)),
            Some(_) => {}
            None => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "no answer")),
        }
    }
}

/// A transport's closer, called when it is dropped: an attach that
/// fails on any of its ways out ends what it was made over.
struct Closer(Option<Box<dyn FnOnce() + Send>>);

impl Drop for Closer {
    fn drop(&mut self) {
        if let Some(c) = self.0.take() {
            c();
        }
    }
}

/// What a client says of a daemon that did not send the session in
/// time: whether it had said anything at all is the difference between
/// a link that goes nowhere and a daemon that is slow.
fn no_welcome(spoke: bool) -> String {
    if spoke {
        format!("the daemon answered but did not send the session within {} s", WELCOME.as_secs())
    } else {
        format!("no answer from the daemon within {} s", FIRST_WORD.as_secs())
    }
}

/// Text a link sequenced in one buffer that its daemon never said it
/// had (`Link::unsent`): the buffer, its name as the user knows it, and
/// the runs of text put in, each with the sequence number of its last
/// entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsent {
    pub buffer: BufferId,
    pub name: String,
    pub runs: Vec<(Seq, String)>,
}

/// The runs of text a buffer's entries put in: what was typed in one
/// place is one run, as it stood at the end -- a character typed and
/// rubbed out again is not in it -- and text put in somewhere else
/// starts another. What was only deleted is no run: the daemon's copy
/// still has it.
fn runs(entries: &[Entry]) -> Vec<(Seq, String)> {
    // each run: where it starts, its text, its last entry
    let mut out: Vec<(usize, Vec<char>, Seq)> = Vec::new();
    for e in entries {
        let Op::Buffer(BufferOp::Edit { q0, nd, text, .. }) = &e.op else { continue };
        let within = out.last().is_some_and(|(at, run, _)| *q0 >= *at && q0 + nd <= at + run.len());
        if within {
            let (at, run, seq) = out.last_mut().unwrap();
            let from = q0 - *at;
            run.splice(from..from + nd, text.chars());
            *seq = e.seq;
        } else if !text.is_empty() {
            out.push((*q0, text.chars().collect(), e.seq));
        }
    }
    out.into_iter().filter(|(_, run, _)| !run.is_empty()).map(|(_, run, seq)| (seq, run.into_iter().collect())).collect()
}

/// How much of one buffer's text is put in `+Recovered` at a time: a
/// program's output in flight can be long, and what is recovered is for
/// a person to read.
const RECOVERED_MAX: usize = 64 * 1024;

/// What of `unsent` the session, as attached again (`node`), does not
/// hold, as text for its `+Recovered` window: a line saying what it is
/// (`by`: the client it was typed in), then a section a buffer -- its
/// name, and the text. None when all of it arrived after all: a run is
/// taken to have arrived when the daemon's buffer went at least as far
/// as its last entry and holds its text (the ack was what was lost).
pub fn recovered(unsent: &[Unsent], node: &Node, by: &str) -> Option<String> {
    let mut sections = String::new();
    for u in unsent {
        let there = node.state.buffer(u.buffer).ok();
        let applied = node.state.applied(Shard::Buffer(u.buffer));
        let lost: Vec<&str> = u
            .runs
            .iter()
            .filter(|(seq, text)| !there.is_some_and(|b| applied >= *seq && b.text.to_string().contains(text.as_str())))
            .map(|(_, text)| text.as_str())
            .collect();
        if lost.is_empty() {
            continue;
        }
        sections.push_str(&format!("\n{}\n", u.name));
        let mut room = RECOVERED_MAX;
        for text in lost {
            if room == 0 {
                sections.push_str("(and more, not kept)\n");
                break;
            }
            let kept: String = text.chars().take(room).collect();
            room -= kept.chars().count().min(room);
            sections.push_str(&kept);
            if !kept.ends_with('\n') {
                sections.push('\n');
            }
        }
    }
    if sections.is_empty() {
        return None;
    }
    Some(format!("Typed in {by} and not received by the session before the link dropped; it is not in the windows named:\n{sections}\n"))
}

/// The bridge command (`ssh host apex attach --stdio`, a provider's
/// equivalent) as a child with piped stdin and stdout, in a process group
/// of its own, and the closer that ends that whole group: the shell, the
/// provider, whatever it ran. A bridge left behind keeps its far end
/// open, and some providers only tear down cleanly when it goes. Its
/// stderr is the caller's own (a command's, on the terminal).
pub fn bridge_child(cmd: &str) -> io::Result<(std::process::ChildStdin, std::process::ChildStdout, Box<dyn FnOnce() + Send>)> {
    let (stdin, stdout, closer, _) = bridge_with(cmd, false)?;
    Ok((stdin, stdout, closer))
}

/// `bridge_child`, its stderr kept (`Said`) rather than passed on: for a
/// client with no terminal to show it on, which says it where the link's
/// failure is said.
pub fn bridge(cmd: &str) -> io::Result<(std::process::ChildStdin, std::process::ChildStdout, Box<dyn FnOnce() + Send>, Said)> {
    bridge_with(cmd, true)
}

fn bridge_with(cmd: &str, keep: bool) -> io::Result<(std::process::ChildStdin, std::process::ChildStdout, Box<dyn FnOnce() + Send>, Said)> {
    use std::os::unix::process::CommandExt;
    let mut child = std::process::Command::new("sh")
        .arg("-c")
        .arg(cmd)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(if keep { std::process::Stdio::piped() } else { std::process::Stdio::inherit() })
        .process_group(0)
        .spawn()?;
    let stdin = child.stdin.take().expect("piped");
    let stdout = child.stdout.take().expect("piped");
    let said = Said::default();
    if let Some(err) = child.stderr.take() {
        said.read_from(err);
    }
    let pid = child.id() as libc::pid_t;
    let closer = Box::new(move || {
        // SAFETY: a signal to the group we made for this child.
        unsafe {
            libc::killpg(pid, libc::SIGTERM);
        }
        let _ = child.kill();
        let _ = child.wait();
    });
    Ok((stdin, stdout, closer, said))
}

/// A plumb a rule handed to this tool; answer with `Remote::plumb_ack`.
#[derive(Clone, Debug)]
pub struct ToolPlumb {
    pub id: u64,
    /// The rule of ours that matched.
    pub rule: RuleId,
    pub ctx: ExecCtx,
    pub verb: String,
    pub text: String,
    pub dir: String,
    pub groups: Vec<String>,
    /// Where the pointer or dot was, and what was expanded or swept.
    pub at: Option<Span>,
    pub sel: Option<Span>,
    /// What B3 took was swept or selected, not expanded from a click.
    pub swept: bool,
    /// A verb B2 took from the window's text: where it was.
    pub word: Option<Span>,
}

/// A daemon speaking another protocol version is not ours to talk to:
/// the error (kind `Unsupported`) says what to do about it. Another
/// build with the same protocol is fine.
pub fn check_build(protocol: u32, id: &str) -> io::Result<()> {
    if protocol == crate::proto::PROTOCOL {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        format!(
            "the daemon speaks apex protocol {protocol} (build {id}), this is protocol {} (build {}); stop it (`apex stop` on its machine: its sessions are kept, the programs in their terminals end) and attach again",
            crate::proto::PROTOCOL,
            crate::BUILD_ID
        ),
    ))
}

/// Stop the daemon at `path`: it writes its sessions down and exits.
pub fn stop(path: &Path) -> io::Result<()> {
    let mut s = UnixStream::connect(path)?;
    write_frame(&mut s, &ClientMsg::Stop)?;
    // it goes on its way out; give it a moment to take the message
    let _ = s.shutdown(std::net::Shutdown::Write);
    let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(2)));
    let mut r = BufReader::new(s);
    while let Ok(Some(_)) = read_frame::<_, ServerMsg>(&mut r) {}
    Ok(())
}

/// Stop the daemon at `path`, whatever its version: one of this protocol
/// is asked (`stop`); one of another, which may not read our Stop as a
/// Stop, is ended by a signal -- the process at the far end of its
/// socket, once it is seen to be an apex server on that very socket.
/// Returns once it has gone.
pub fn stop_any(path: &Path) -> io::Result<()> {
    match list_sessions(path) {
        Ok(_) => return stop(path),
        Err(e) if e.kind() == io::ErrorKind::Unsupported => {}
        Err(e) => return Err(e),
    }
    let s = UnixStream::connect(path)?;
    let pid = peer_pid(&s)?;
    drop(s);
    let out = std::process::Command::new("ps").args(["-o", "command=", "-p", &pid.to_string()]).output()?;
    let cmd = String::from_utf8_lossy(&out.stdout).to_string();
    if !(cmd.contains("apex") && cmd.contains(" server") && cmd.contains(&path.to_string_lossy().to_string())) {
        return Err(io::Error::other(format!("the process on {} is not an apex server: {}", path.display(), cmd.trim())));
    }
    let alive = |p: i32| unsafe { libc::kill(p, 0) == 0 };
    // SAFETY: signalling a process we have just identified.
    unsafe {
        libc::kill(pid, libc::SIGTERM);
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while alive(pid) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    if alive(pid) {
        // SAFETY: as above.
        unsafe {
            libc::kill(pid, libc::SIGKILL);
        }
    }
    Ok(())
}

/// The pid of the process at the far end of a Unix socket.
#[cfg(target_os = "macos")]
fn peer_pid(s: &UnixStream) -> io::Result<i32> {
    use std::os::unix::io::AsRawFd;
    let mut pid: libc::pid_t = 0;
    let mut len = std::mem::size_of::<libc::pid_t>() as libc::socklen_t;
    // SAFETY: a getsockopt into a pid_t of the size given.
    let r = unsafe { libc::getsockopt(s.as_raw_fd(), libc::SOL_LOCAL, libc::LOCAL_PEERPID, &mut pid as *mut _ as *mut libc::c_void, &mut len) };
    if r != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(pid)
}

#[cfg(not(target_os = "macos"))]
fn peer_pid(s: &UnixStream) -> io::Result<i32> {
    use std::os::unix::io::AsRawFd;
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: a getsockopt into a ucred of the size given.
    let r = unsafe { libc::getsockopt(s.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, &mut cred as *mut _ as *mut libc::c_void, &mut len) };
    if r != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(cred.pid)
}

/// What this machine's network looks like now, as one number: its
/// interfaces that are up (the loopback aside) and their addresses. It
/// is another number when the Mac joins another network, loses the one
/// it had, or a VPN comes or goes -- when a link that looked fine may
/// have died without saying so, and a host that could not be reached
/// may be reachable. (Nothing more is meant by it: two machines' are not
/// compared.)
pub fn network() -> u64 {
    use std::hash::{Hash, Hasher};
    let mut found: Vec<(String, Vec<u8>)> = Vec::new();
    // SAFETY: getifaddrs' list is walked as it documents and freed once;
    // each address is read only as far as its family says it goes.
    unsafe {
        let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut list) != 0 {
            return 0;
        }
        let mut at = list;
        while !at.is_null() {
            let ifa = &*at;
            at = ifa.ifa_next;
            let up = ifa.ifa_flags & (libc::IFF_UP as libc::c_uint) != 0 && ifa.ifa_flags & (libc::IFF_RUNNING as libc::c_uint) != 0;
            if !up || ifa.ifa_flags & (libc::IFF_LOOPBACK as libc::c_uint) != 0 || ifa.ifa_addr.is_null() {
                continue;
            }
            let name = std::ffi::CStr::from_ptr(ifa.ifa_name).to_string_lossy().to_string();
            let addr = match (*ifa.ifa_addr).sa_family as libc::c_int {
                libc::AF_INET => (*(ifa.ifa_addr as *const libc::sockaddr_in)).sin_addr.s_addr.to_ne_bytes().to_vec(),
                libc::AF_INET6 => (*(ifa.ifa_addr as *const libc::sockaddr_in6)).sin6_addr.s6_addr.to_vec(),
                _ => continue,
            };
            // an address that reaches nowhere is no network: the
            // interfaces that only ever have one (AirDrop's, say) come
            // and go all day
            if link_local(&addr) {
                continue;
            }
            found.push((name, addr));
        }
        libc::freeifaddrs(list);
    }
    found.sort();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    found.hash(&mut h);
    h.finish()
}

/// Whether an address (four bytes, or sixteen) is link-local: 169.254/16,
/// fe80::/10.
fn link_local(addr: &[u8]) -> bool {
    match addr {
        [169, 254, _, _] => true,
        [a, b, ..] if addr.len() == 16 => *a == 0xfe && b & 0xc0 == 0x80,
        _ => false,
    }
}

/// This machine's `~/.apex/NAME` and its name, as a script for a host.
pub fn local_script(name: &str) -> Option<Script> {
    let home = std::env::var("HOME").ok().filter(|h| !h.is_empty())?;
    let text = std::fs::read_to_string(Path::new(&home).join(".apex").join(name)).ok()?;
    Some(Script { client: crate::term::sysname(), text })
}

/// `~/.apex/attach`: run on the host every time this machine attaches.
pub fn local_attach() -> Option<Script> {
    local_script("attach")
}

/// Create a session on a daemon; fine if it already exists.
pub fn new_session(path: &Path, name: &str, dir: Option<&str>) -> io::Result<String> {
    let mut s = UnixStream::connect(path)?;
    write_frame(&mut s, &ClientMsg::NewSession { name: name.to_string(), dir: dir.map(str::to_string) })?;
    let mut r = BufReader::new(s);
    loop {
        match read_frame::<_, ServerMsg>(&mut r)? {
            Some(ServerMsg::Sessions { sessions }) => return sessions.into_iter().find(|s| s.label == name).map(|s| s.id).ok_or_else(|| io::Error::other(format!("no session {name} after making it"))),
            Some(ServerMsg::Error { text }) => return Err(io::Error::other(text)),
            Some(ServerMsg::Build { protocol, id }) => check_build(protocol, &id)?,
            Some(_) => {}
            None => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "no answer")),
        }
    }
}

/// `ClientMsg::SessionFor` on the daemon at `path`: the session that
/// says `key` of itself, found or made (labelled `name`, in `dir`,
/// saying `set` as well), by its id; with no `key`, `new_session` with
/// what a new one says.
pub fn session_for(path: &Path, name: &str, dir: Option<&str>, set: &[(String, String)], key: Option<&(String, String)>) -> io::Result<String> {
    let mut s = UnixStream::connect(path)?;
    write_frame(&mut s, &ClientMsg::SessionFor { name: name.to_string(), dir: dir.map(str::to_string), set: set.to_vec(), key: key.cloned() })?;
    let mut r = BufReader::new(s);
    loop {
        match read_frame::<_, ServerMsg>(&mut r)? {
            Some(ServerMsg::Session { session }) => return Ok(session.id),
            Some(ServerMsg::Error { text }) => return Err(io::Error::other(text)),
            Some(ServerMsg::Build { protocol, id }) => check_build(protocol, &id)?,
            Some(_) => {}
            None => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "no answer")),
        }
    }
}

/// The sessions on the daemon at `path` that say every one of `said`
/// of themselves (`ClientMsg::SessionsSaying`).
pub fn sessions_saying(path: &Path, said: &[(String, String)]) -> io::Result<Vec<SessionInfo>> {
    let mut s = UnixStream::connect(path)?;
    write_frame(&mut s, &ClientMsg::SessionsSaying { said: said.to_vec() })?;
    let mut r = BufReader::new(s);
    loop {
        match read_frame::<_, ServerMsg>(&mut r)? {
            Some(ServerMsg::Sessions { sessions }) => return Ok(sessions),
            Some(ServerMsg::Error { text }) => return Err(io::Error::other(text)),
            Some(ServerMsg::Build { protocol, id }) => check_build(protocol, &id)?,
            Some(_) => {}
            None => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "no answer")),
        }
    }
}

/// Rename a session on a daemon, without attaching.
pub fn rename_session(path: &Path, from: &str, to: &str) -> io::Result<()> {
    let mut s = UnixStream::connect(path)?;
    write_frame(&mut s, &ClientMsg::RenameSession { from: from.to_string(), to: to.to_string() })?;
    let mut r = BufReader::new(s);
    loop {
        match read_frame::<_, ServerMsg>(&mut r)? {
            Some(ServerMsg::Sessions { .. }) => return Ok(()),
            Some(ServerMsg::Error { text }) => return Err(io::Error::other(text)),
            Some(ServerMsg::Build { protocol, id }) => check_build(protocol, &id)?,
            Some(_) => {}
            None => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "no answer")),
        }
    }
}

/// End the session `name` on the daemon at `path`: refused while a
/// window there is dirty unless `force`.
pub fn end_session(path: &Path, name: &str, force: bool) -> io::Result<()> {
    let mut s = UnixStream::connect(path)?;
    write_frame(&mut s, &ClientMsg::EndSession { name: name.to_string(), force })?;
    let mut r = BufReader::new(s);
    loop {
        match read_frame::<_, ServerMsg>(&mut r)? {
            Some(ServerMsg::Sessions { .. }) => return Ok(()),
            Some(ServerMsg::Error { text }) => return Err(io::Error::other(text)),
            Some(ServerMsg::Build { protocol, id }) => check_build(protocol, &id)?,
            Some(_) => {}
            None => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "no answer")),
        }
    }
}

/// A link with its own log and node: a headless client.
pub struct Remote {
    pub log: Log,
    pub node: Node,
    pub link: Link,
}

impl Remote {
    pub fn connect(path: &Path, session: &str, name: &str) -> io::Result<Remote> {
        Self::connect_as(path, session, name, AttachmentKind::Ui)
    }

    pub fn connect_as(path: &Path, session: &str, name: &str, kind: AttachmentKind) -> io::Result<Remote> {
        let (link, log, node) = Link::connect(path, session, name, kind, None)?;
        Ok(Remote { log, node, link })
    }

    /// Attach as a UI that does not mean to lead, as an app does for a
    /// session it brings back in the background, calling itself `client`
    /// (`Attach::lead`): it leads where no other UI does, and else
    /// watches.
    pub fn connect_yielding(path: &Path, session: &str, name: &str, client: &str) -> io::Result<Remote> {
        let (link, log, node) = Link::attach_socket(path, Attach { session, create: None, name, kind: AttachmentKind::Ui, wake: None, lead: false, client })?;
        Ok(Remote { log, node, link })
    }

    /// Attach through a command's stdin/stdout (`ssh host apex attach
    /// --stdio`, or the same bridge run locally).
    pub fn via(cmd: &str, session: &str, name: &str, kind: AttachmentKind) -> io::Result<Remote> {
        let (stdin, stdout, closer) = bridge_child(cmd)?;
        let (link, log, node) = Link::over_streams(Box::new(stdout), Box::new(stdin), Some(closer), session, name, kind, None)?;
        Ok(Remote { log, node, link })
    }

    /// Propose and block for the answer.
    pub fn propose(&mut self, p: Proposal, timeout: std::time::Duration) -> Result<Option<WindowId>, String> {
        let id = self.link.propose(p);
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if let Some(r) = self.link.applied.remove(&id) {
                return r;
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return Err("timed out waiting for the leader".into());
            }
            match self.step(left) {
                Ok(_) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return Err("connection closed".into()),
            }
        }
    }

    pub fn attachment(&self) -> AttachmentId {
        self.link.attachment
    }

    /// Block until `ready` says the link has what we wait for.
    fn wait_for<T>(&mut self, timeout: std::time::Duration, mut ready: impl FnMut(&mut Link) -> Option<T>) -> Result<T, String> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if let Some(v) = ready(&mut self.link) {
                return Ok(v);
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return Err("timed out waiting for the server".into());
            }
            match self.step(left) {
                Ok(_) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return Err("connection closed".into()),
            }
        }
    }

    /// Install a plumbing rule and block for its id.
    pub fn rule_add(&mut self, rule: PlumbRule, priority: i32, mine: bool, timeout: std::time::Duration) -> Result<RuleId, String> {
        self.link.rule_added = None;
        self.send(&ClientMsg::RuleAdd { rule, priority, mine });
        self.wait_for(timeout, |l| l.rule_added.take())
    }

    /// Run an Edit program that only reads over the text of window
    /// `window`, a terminal's, on the host, where its scrollback is
    /// (`ClientMsg::TermEdit`): what it printed, or why it was refused.
    pub fn term_edit(&mut self, window: WindowId, program: &str, timeout: std::time::Duration) -> Result<String, String> {
        self.link.term_edited.retain(|(w, _)| *w != window);
        self.send(&ClientMsg::TermEdit { window, program: program.to_string(), dot: None, addr: false });
        self.wait_for(timeout, |l| l.term_edited.iter().position(|(w, _)| *w == window).map(|i| l.term_edited.remove(i).1))?
    }

    /// What a plumb would do, rule by rule.
    pub fn plumb_dry(&mut self, ctx: ExecCtx, text: &str, dir: Option<String>, edit_only: bool, timeout: std::time::Duration) -> Result<Vec<String>, String> {
        self.link.trace = None;
        self.send(&ClientMsg::Plumb { ctx, text: text.to_string(), dir, edit_only, dry: true, at: None, sel: None, alt: None, reverse: false, verb: None });
        self.wait_for(timeout, |l| l.trace.take())
    }

    /// The bytes of a file on the host, as every file's bytes come
    /// (`blobs`, DESIGN.md "Bytes"): its version, and the chunks this
    /// machine's store has not of it.
    pub fn read_file(&mut self, path: &str) -> Result<Vec<u8>, String> {
        crate::blobs::read(&self.file_host(), &file_store()?, path, None, &mut |_, _| {}).map(|(_, b)| b)
    }

    /// File `path` on the host written as `bytes`: the chunks of them it
    /// has not sent, then the version.
    pub fn write_file(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
        crate::blobs::write(&self.file_host(), &file_store()?, path, None, bytes).map(|_| ())
    }

    /// The host's files, over this connection's plane (`blobs`).
    pub fn file_host(&self) -> crate::blobs::PlaneHost {
        crate::blobs::PlaneHost(self.io_plane())
    }

    /// Open a stream on the I/O plane with a request; its id, for the
    /// frames that come back in `link.io`.
    pub fn io_open(&mut self, method: &str, url: &str, headers: &[(&str, &str)]) -> u32 {
        self.link.io_open(method, url, headers)
    }

    /// The plane for threads (see `Link::io_plane`).
    pub fn io_plane(&self) -> crate::plane::IoPlane {
        self.link.io_plane()
    }

    /// Send body bytes, then the end, on a stream we opened (a PUT).
    pub fn io_send(&self, stream: u32, body: &[u8]) {
        for chunk in body.chunks(256 * 1024) {
            self.send(&ClientMsg::Io { stream, frame: IoFrame::Body(chunk.to_vec()) });
        }
    }

    pub fn io_end(&self, stream: u32) {
        self.send(&ClientMsg::Io { stream, frame: IoFrame::End });
    }

    /// The frames that arrived on `stream`, taken out of `link.io`.
    pub fn io_take(&mut self, stream: u32) -> Vec<IoFrame> {
        let mut out = Vec::new();
        self.link.io.retain(|(s, f)| {
            if *s == stream {
                out.push(f.clone());
                false
            } else {
                true
            }
        });
        out
    }

    /// Wait for a stream's response head: the status.
    pub fn io_response(&mut self, stream: u32, timeout: std::time::Duration) -> Result<u16, String> {
        self.wait_for(timeout, |l| {
            let i = l.io.iter().position(|(s, f)| *s == stream && matches!(f, IoFrame::Response { .. }))?;
            match l.io.remove(i).1 {
                IoFrame::Response { status, .. } => Some(status),
                _ => None,
            }
        })
    }

    /// Wait for a whole answer on `stream`: the status and the body up to
    /// its end.
    pub fn io_collect(&mut self, stream: u32, timeout: std::time::Duration) -> Result<(u16, Vec<u8>), String> {
        let status = self.io_response(stream, timeout)?;
        let mut body = Vec::new();
        self.wait_for(timeout, |l| {
            let mut done = false;
            l.io.retain(|(s, f)| {
                if *s != stream || done {
                    return true;
                }
                match f {
                    IoFrame::Body(b) => body.extend_from_slice(b),
                    IoFrame::End => done = true,
                    IoFrame::Reset { .. } => done = true,
                    _ => {}
                }
                false
            });
            done.then_some(())
        })?;
        Ok((status, body))
    }

    /// The next body that came on `stream`, if one is in.
    pub fn io_next_body(&mut self, stream: u32) -> Option<Vec<u8>> {
        let i = self.link.io.iter().position(|(s, f)| *s == stream && matches!(f, IoFrame::Body(_)))?;
        match self.link.io.remove(i).1 {
            IoFrame::Body(b) => Some(b),
            _ => None,
        }
    }

    /// Say what this program is called: its entry in the top row, `ps`
    /// and `Kill` takes `name` (the command of our process group), or a
    /// new one is made for us if none was started by the server.
    pub fn announce(&self, name: &str) {
        // SAFETY: plain libc queries
        let group = unsafe { libc::getpgrp() } as u32;
        let cmd = std::env::args().collect::<Vec<_>>().join(" ");
        self.send(&ClientMsg::Named { name: name.to_string(), group, pid: std::process::id(), cmd });
    }

    /// End running commands by name or pid. Their going shows in the
    /// replicated record (`Meta::procs`) as it happens.
    pub fn kill(&mut self, targets: Vec<String>) {
        self.send(&ClientMsg::Kill { targets });
    }

    /// The body of a stream whose response head was already taken.
    fn io_collect_body(&mut self, stream: u32, timeout: std::time::Duration) -> Result<(u16, Vec<u8>), String> {
        let mut body = Vec::new();
        self.wait_for(timeout, |l| {
            let mut done = false;
            l.io.retain(|(s, f)| {
                if *s != stream || done {
                    return true;
                }
                match f {
                    IoFrame::Body(b) => body.extend_from_slice(b),
                    IoFrame::End | IoFrame::Reset { .. } => done = true,
                    _ => {}
                }
                false
            });
            done.then_some(())
        })?;
        Ok((0, body))
    }

    /// End a watch stream.
    pub fn unwatch(&self, stream: u32) {
        self.io_end(stream);
    }

    /// The outbound side, for a thread that sends too.
    pub fn outbound(&self) -> Outbound {
        self.link.outbound()
    }

    /// The body of a stream whose response head was already taken.
    pub fn io_collect_body_pub(&mut self, stream: u32, timeout: std::time::Duration) -> Result<(u16, Vec<u8>), String> {
        self.io_collect_body(stream, timeout)
    }

    /// Did the server end (or reset) `stream`? The frame is consumed.
    pub fn io_take_ended(&mut self, stream: u32) -> bool {
        let before = self.link.io.len();
        self.link.io.retain(|(s, f)| !(*s == stream && matches!(f, IoFrame::End | IoFrame::Reset { .. })));
        self.link.io.len() != before
    }

    /// Attach with an explicit attach script (tests; a UI sends its
    /// `~/.apex/attach` on its own).
    pub fn connect_with(path: &Path, session: &str, name: &str, kind: AttachmentKind, attach: Option<Script>) -> io::Result<Remote> {
        let s = UnixStream::connect(path)?;
        let w = s.try_clone()?;
        let closer = s.try_clone()?;
        let (link, log, node) = Link::over_streams_inner(
            Box::new(s),
            Box::new(w),
            Some(Box::new(move || {
                let _ = closer.shutdown(std::net::Shutdown::Both);
            })),
            session,
            name,
            kind,
            None,
            None,
            attach,
            LEADS,
        )?;
        Ok(Remote { log, node, link })
    }

    /// Answer a plumb a rule handed to this tool.
    pub fn plumb_ack(&self, id: u64, ok: bool) {
        self.send(&ClientMsg::Answer { id, answer: Answer::Plumb { ok } });
    }

    /// Answer a question we were asked (`Link::asks`).
    pub fn answer(&self, id: u64, answer: Answer) {
        self.send(&ClientMsg::Answer { id, answer });
    }

    /// Set session variables (none: just ask) and block for the
    /// environment that results.
    pub fn env(&mut self, set: Vec<(String, String)>, timeout: std::time::Duration) -> Result<Vec<(String, String)>, String> {
        self.env_msg(ClientMsg::Env { set }, timeout)
    }

    /// `EnvImport`: this environment's changes become the session's.
    pub fn env_import(&mut self, vars: Vec<(String, String)>, timeout: std::time::Duration) -> Result<Vec<(String, String)>, String> {
        self.env_msg(ClientMsg::EnvImport { vars }, timeout)
    }

    fn env_msg(&mut self, m: ClientMsg, timeout: std::time::Duration) -> Result<Vec<(String, String)>, String> {
        self.link.env = None;
        self.send(&m);
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if let Some(v) = self.link.env.take() {
                return Ok(v);
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return Err("timed out waiting for the server".into());
            }
            match self.step(left) {
                Ok(_) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return Err("connection closed".into()),
            }
        }
    }

    pub fn send(&self, m: &ClientMsg) {
        self.link.send(m)
    }

    pub fn flush(&mut self) {
        self.link.flush(&self.log)
    }

    pub fn handle(&mut self, m: ServerMsg) -> bool {
        self.link.handle(&mut self.node, &mut self.log, m)
    }

    /// Block for the next message (up to `timeout`) and handle it.
    pub fn step(&mut self, timeout: std::time::Duration) -> Result<bool, std::sync::mpsc::RecvTimeoutError> {
        let m = self.link.rx.recv_timeout(timeout)?;
        Ok(self.handle(m))
    }

    pub fn acked(&self, shard: Shard) -> Seq {
        self.link.acked.get(&shard).copied().unwrap_or(0)
    }
}

fn spawn_reader(stream: Box<dyn Read + Send>, tx: Sender<ServerMsg>, wake: Option<Wake>, sinks: crate::plane::IoSinks, out: Outbound) {
    thread::spawn(move || {
        let mut r = BufReader::new(stream);
        // the bytes of the plane's bodies taken, in all
        let mut taken = 0u64;
        loop {
            match read_frame::<_, ServerMsg>(&mut r) {
                Ok(Some(m)) => {
                    // what the daemon has taken of the paced streams: the
                    // pacer's to know
                    if let ServerMsg::IoAck { received } = m {
                        sinks.1.acked(received);
                        continue;
                    }
                    // a body off the plane: the daemon told how much has
                    // come, whoever it is for -- it sends what more it
                    // has only as fast as that (`ClientMsg::IoAck`)
                    if let ServerMsg::Io { frame: IoFrame::Body(b), .. } = &m {
                        taken += b.len() as u64;
                        let _ = out.send(&ClientMsg::IoAck { received: taken });
                    }
                    // a stream a thread waits on: straight to it
                    if let ServerMsg::Io { stream, frame } = &m {
                        if sinks.deliver(*stream, frame) {
                            continue;
                        }
                    }
                    if tx.send(m).is_err() {
                        break;
                    }
                    if let Some(w) = &wake {
                        w();
                    }
                }
                _ => break,
            }
        }
        // the link gone: whatever waits to send on it stops
        sinks.1.close();
        if let Some(w) = &wake {
            w();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A daemon of another version on a socket of its own: it says its
    /// build to each connection and then keeps it open.
    pub(crate) fn stale_daemon(dir: &std::path::Path) -> std::path::PathBuf {
        let path = dir.join("stale.sock");
        let _ = std::fs::remove_file(&path);
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        std::thread::spawn(move || {
            let mut held = Vec::new();
            for mut s in listener.incoming().flatten() {
                let _ = crate::proto::write_frame(&mut s, &ServerMsg::Build { protocol: crate::proto::PROTOCOL - 1, id: "old".into() });
                held.push(s);
            }
        });
        path
    }

    /// A writer that takes nothing until it is let: a pipe that is full,
    /// an ssh that has stalled.
    struct Held(std::sync::mpsc::Receiver<()>, Arc<Mutex<Vec<u8>>>);

    impl Write for Held {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let _ = self.0.recv();
            self.1.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// The app's link over something that has stalled: sending does not
    /// wait for it, a link closed is not held by it for long (and not at
    /// all once it has stood that long), and when it moves again what
    /// was sent goes, whole and in the order sent.
    #[test]
    fn what_the_app_sends_is_queued_and_does_not_wait_for_the_link() {
        let said = |n: u64| ClientMsg::IoAck { received: n };
        let (go, held) = std::sync::mpsc::channel();
        let wrote = Arc::new(Mutex::new(Vec::new()));
        let out = Outbound::queued(Box::new(Held(held, wrote.clone())));
        let began = std::time::Instant::now();
        for n in 0..100 {
            out.send(&said(n)).unwrap();
        }
        out.send_all(&[said(100), said(101)]).unwrap();
        assert!(began.elapsed() < std::time::Duration::from_millis(200), "sending waited: {:?}", began.elapsed());
        assert!(wrote.lock().unwrap().is_empty());
        // stalled: waited for a little, and no more
        let asked = std::time::Instant::now();
        assert!(!out.settle(std::time::Duration::from_millis(60)));
        assert!(asked.elapsed() < std::time::Duration::from_millis(500), "{:?}", asked.elapsed());
        // and once it has stood that long, not at all
        let asked = std::time::Instant::now();
        assert!(!out.settle(std::time::Duration::from_millis(60)));
        assert!(asked.elapsed() < std::time::Duration::from_millis(30), "{:?}", asked.elapsed());
        // it moves again
        drop(go);
        assert!(out.settle(std::time::Duration::from_secs(5)));
        let wrote = wrote.lock().unwrap().clone();
        let mut r = &wrote[..];
        for n in 0..102 {
            assert!(matches!(read_frame::<_, ClientMsg>(&mut r).unwrap(), Some(ClientMsg::IoAck { received }) if received == n));
        }
        assert!(r.is_empty());
    }

    /// A writer whose end is gone: what is sent after is refused, and
    /// nothing waits for it.
    #[test]
    fn a_queue_whose_link_broke_says_so() {
        struct Gone;
        impl Write for Gone {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let out = Outbound::queued(Box::new(Gone));
        out.send(&ClientMsg::IoAck { received: 1 }).unwrap();
        assert!(!out.settle(std::time::Duration::from_secs(5)));
        assert_eq!(out.send(&ClientMsg::IoAck { received: 2 }).unwrap_err().kind(), io::ErrorKind::BrokenPipe);
    }

    /// A tool's, or a command's: with the system when `send` returns.
    #[test]
    fn what_a_tool_sends_is_written_where_it_is_sent() {
        let (go, held) = std::sync::mpsc::channel();
        drop(go);
        let wrote = Arc::new(Mutex::new(Vec::new()));
        let out = Outbound::direct(Box::new(Held(held, wrote.clone())));
        out.send(&ClientMsg::IoAck { received: 7 }).unwrap();
        let wrote = wrote.lock().unwrap().clone();
        assert!(matches!(read_frame::<_, ClientMsg>(&mut &wrote[..]).unwrap(), Some(ClientMsg::IoAck { received: 7 })));
    }

    #[test]
    fn a_daemon_of_another_version_is_not_signalled_unless_it_is_one() {
        let dir = std::env::temp_dir().join(format!("apex-stale-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = stale_daemon(&dir);
        let e = list_sessions(&path).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::Unsupported);
        // the process at the far end is this test, no apex server: left be
        let e = stop_any(&path).unwrap_err();
        assert!(e.to_string().contains("not an apex server"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_a_bridge_said_is_its_last_lines_that_say_anything() {
        assert_eq!(last_words(""), None);
        assert_eq!(last_words("\n  \n"), None);
        assert_eq!(last_words("me@box: Permission denied (publickey).\n").as_deref(), Some("me@box: Permission denied (publickey)."));
        // a changed host key: the banner is long, and its end is the reason
        let changed = "@@@@@@@@@@@@@@@@@@@@@@@@@@@\n@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\n@@@@@@@@@@@@@@@@@@@@@@@@@@@\nIT IS POSSIBLE THAT SOMEONE IS DOING SOMETHING NASTY!\nOffending ED25519 key in /Users/me/.ssh/known_hosts:12\nHost key verification failed.\n";
        assert_eq!(last_words(changed).as_deref(), Some("Offending ED25519 key in /Users/me/.ssh/known_hosts:12; Host key verification failed."));
        assert!(last_words(&"x".repeat(1000)).unwrap().chars().count() <= 301);
    }

    #[test]
    fn an_attach_that_fails_says_what_the_bridge_said_and_ends_it() {
        // a bridge that refuses as ssh does: a line on stderr, no frames
        let cmd = "echo 'ssh: connect to host box port 22: Connection refused' >&2; exit 255";
        let e = match Link::attach_via(cmd, Attach { session: "default", create: None, name: "t", kind: AttachmentKind::Tool, wake: None, lead: false, client: "" }) {
            Err(e) => e,
            Ok(_) => panic!("attached to nothing"),
        };
        assert_eq!(e.kind(), io::ErrorKind::ConnectionAborted);
        assert_eq!(e.to_string(), "closed before welcome: ssh: connect to host box port 22: Connection refused");
        // and one that hangs, saying nothing, is ended with the attach
        // that gave up on it (the closer is called on every way out):
        // its stdout closes, where it would have stayed open for the
        // half minute it sleeps
        let (stdin, mut stdout, closer, _) = bridge("sleep 30").unwrap();
        let began = std::time::Instant::now();
        drop(Closer(Some(closer)));
        let mut rest = Vec::new();
        let _ = stdout.read_to_end(&mut rest);
        drop(stdin);
        assert!(began.elapsed() < std::time::Duration::from_secs(10), "the bridge was not ended");
    }

    fn typed(seq: Seq, q0: usize, nd: usize, text: &str) -> Entry {
        Entry { seq, attachment: AttachmentId(1), epoch: 1, op: Op::Buffer(BufferOp::Edit { version: 0, q0, nd, text: text.into(), group: GroupId(0) }) }
    }

    #[test]
    fn what_was_typed_in_one_place_is_one_run_as_it_stood_at_the_end() {
        // "helo", a backspace, "lo": one run, and the slip is not in it
        let e = [typed(5, 10, 0, "h"), typed(6, 11, 0, "e"), typed(7, 12, 0, "l"), typed(8, 13, 0, "o"), typed(9, 13, 1, ""), typed(10, 13, 0, "lo")];
        assert_eq!(runs(&e), [(10, "hello".to_string())]);
        // text put in somewhere else is another run; a deletion alone
        // is none (the daemon's copy still has what was deleted)
        let e = [typed(1, 0, 0, "one"), typed(2, 40, 0, "two"), typed(3, 90, 4, "")];
        assert_eq!(runs(&e), [(1, "one".to_string()), (2, "two".to_string())]);
        // typed and rubbed out entirely: nothing
        assert_eq!(runs(&[typed(1, 0, 0, "x"), typed(2, 0, 1, "")]), []);
        // a selection, say, is no text
        let sel = Entry { seq: 1, attachment: AttachmentId(1), epoch: 1, op: Op::Buffer(BufferOp::Select { view: ViewId::Body(WindowId(1)), q0: 0, q1: 3 }) };
        assert_eq!(runs(&[sel]), []);
    }

    #[test]
    fn the_network_is_the_same_number_until_it_changes() {
        // (that it changes with the network cannot be tried here)
        assert_eq!(network(), network());
        // an address that reaches nowhere is not counted
        assert!(link_local(&[169, 254, 10, 2]) && !link_local(&[192, 168, 1, 2]));
        let mut v6 = [0u8; 16];
        v6[0] = 0xfe;
        v6[1] = 0x80;
        assert!(link_local(&v6));
        v6[0] = 0x20;
        v6[1] = 0x01;
        assert!(!link_local(&v6));
    }

    #[test]
    fn a_daemon_that_is_slow_and_one_that_is_silent_are_told_apart() {
        assert!(no_welcome(false).starts_with("no answer from the daemon within 20 s"));
        assert!(no_welcome(true).contains("answered but did not send the session"));
    }

    #[test]
    fn a_daemon_says_what_it_is_to_one_that_only_asks() {
        let dir = std::env::temp_dir().join(format!("apex-says-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // one of another version too: asking is not attaching
        let path = stale_daemon(&dir);
        assert_eq!(daemon_build(&path).unwrap(), (crate::proto::PROTOCOL - 1, "old".to_string()));
        assert!(daemon_build(&dir.join("nobody.sock")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn another_protocol_is_refused_with_advice() {
        // the same protocol from any build is fine; another protocol is not
        assert!(check_build(crate::proto::PROTOCOL, crate::BUILD_ID).is_ok());
        assert!(check_build(crate::proto::PROTOCOL, "000000000000").is_ok());
        let e = check_build(crate::proto::PROTOCOL + 1, "000000000000").unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::Unsupported);
        assert!(e.to_string().contains("apex stop"), "{e}");
        assert!(e.to_string().contains(&format!("protocol {}", crate::proto::PROTOCOL)), "{e}");
    }
}

/// `file://` for a path on the host, percent-encoding what a URL cannot
/// carry bare.
/// This machine's store of files' bytes as they were sent it (the
/// app's too: `apex_blob::store::default_root`).
pub fn file_store() -> Result<apex_blob::Store, String> {
    apex_blob::Store::open(apex_blob::store::default_root(), 8 << 30).map_err(|e| format!("the store of files' bytes: {e}"))
}

pub fn file_url(path: &str) -> String {
    let mut out = String::from("file://");
    for b in path.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' | b'+' | b'@' | b':' | b',' | b'=' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// A GET's answer as a result: the body, or its message as the error.
pub fn io_result(status: u16, body: Vec<u8>) -> Result<Vec<u8>, String> {
    if status == 200 {
        Ok(body)
    } else {
        Err(String::from_utf8_lossy(&body).to_string())
    }
}
