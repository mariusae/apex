//! The daemon: sessions, each with its authoritative `Log`, a [`Server`],
//! and a follower replica of the whole session; and the attach and control
//! protocols to clients over a Unix socket.
//!
//! One thread owns all state. Connection readers and terminal events feed
//! it through a channel; each connection has a writer thread draining its
//! own outbound queue, so a slow client never stalls the core.
//!
//! A session with no UI attached is led by the daemon itself (the replica
//! runs as the `SERVER` attachment), so tools can work on a headless
//! session and a UI that attaches later takes it over.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{self, BufReader, BufWriter};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread;

use apex_core::*;

use crate::proto::{SessionInfo, Answer, IoFrame, read_frame, write_frame, ClientMsg, Request, ServerMsg, Script};
use crate::{PlumbReq, PlumbStep, proposal, proposal::FaceBody, Proposal, Server, ServerEvent};

/// Start a daemon on `socket` from the `apex` binary at `exe`, detached
/// from whoever asked: its own session, so that the end of an ssh
/// session or a bridge's process group does not take it along, and no
/// terminal. Returns once it answers on the socket.
pub fn spawn_server(exe: &Path, socket: &Path, session: &str) -> io::Result<()> {
    use std::os::unix::process::CommandExt;
    // a fork, with other threads about: see `notify_ready`
    crate::pty::notify_ready();
    if let Some(d) = socket.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
    let mut cmd = std::process::Command::new(exe);
    cmd.args([&format!("-socket={}", socket.to_string_lossy()), &format!("-session={session}"), "server"])
        .current_dir(&home)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        // what the daemon says goes beside its socket, where it can be read
        .stderr(daemon_log(socket).map(std::process::Stdio::from).unwrap_or_else(std::process::Stdio::null));
    // SAFETY: setsid and the signals' defaults in the child before exec;
    // they only touch the child. The daemon starts from what the app was
    // given no more than a program does (an ignored SIGTERM, say).
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            crate::default_signals()
        });
    }
    // what the log held before this daemon: what comes after is its own
    let log = log_path(socket);
    let before = log.as_ref().and_then(|p| std::fs::metadata(p).ok()).map_or(0, |m| m.len());
    cmd.spawn()?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        if std::os::unix::net::UnixStream::connect(socket).is_ok() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let said = log.as_ref().and_then(|p| std::fs::read(p).ok()).map(|b| String::from_utf8_lossy(&b[(before as usize).min(b.len())..]).to_string()).unwrap_or_default();
    Err(io::Error::other(did_not_start(log.as_deref(), &said)))
}

/// Whether a UI saying hello is given the lead. One that means to lead
/// (`lead`) is: the user took it. One that does not -- a tab coming back
/// at launch, a session attached in the background, a link made again by
/// itself -- leads only when that takes the lead from nobody: no UI
/// leads (`leading` none), or the one that does is this client's own
/// (`leading` its name), the attachment it left on a link that dropped,
/// which the daemon may not have seen go. A client with no name is
/// nobody's twin. Else it watches, and the UI that leads is left leading:
/// an app launched on a second machine does not fence the first in
/// every session it brings back.
fn takes_lead(lead: bool, leading: Option<&str>, client: &str) -> bool {
    lead || match leading {
        None => true,
        Some(theirs) => !client.is_empty() && theirs == client,
    }
}

/// The daemon's log: `apexd.log` beside its socket, where what it says
/// (its stderr) is appended.
pub fn log_path(socket: &Path) -> Option<std::path::PathBuf> {
    Some(socket.parent()?.join("apexd.log"))
}

/// What is said of a daemon that was started and did not answer: the
/// last thing it wrote, when it wrote anything, and where its log is --
/// the one place that says why.
fn did_not_start(log: Option<&Path>, said: &str) -> String {
    let mut why = "the daemon did not start".to_string();
    if let Some(last) = said.lines().map(str::trim).rfind(|l| !l.is_empty()) {
        let last: String = last.chars().take(200).collect();
        why.push_str(&format!(": {last}"));
    }
    if let Some(log) = log {
        why.push_str(&format!(" (its log is {})", log.display()));
    }
    why
}

/// Where `apexd` listens by default: `$TMPDIR/apex-$USER/main.sock`,
/// with the uid standing in where the environment names no user (a
/// container's `exec` often sets neither USER nor LOGNAME).
pub fn default_socket() -> std::path::PathBuf {
    if let Some(p) = std::env::var_os("APEX_SOCKET") {
        return std::path::PathBuf::from(p);
    }
    let base = std::env::var("TMPDIR").unwrap_or_else(|_| "/tmp".into());
    let who = std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .ok()
        .filter(|u| !u.is_empty())
        // SAFETY: getuid cannot fail
        .unwrap_or_else(|| unsafe { libc::getuid() }.to_string());
    std::path::PathBuf::from(base).join(format!("apex-{who}")).join("main.sock")
}

/// The session's commands (and its shells) find our own command and
/// `rc`: `~/.apex/bin`, where a remote install puts them, and the
/// directory we run from (the app bundle's) go on the PATH. On a host
/// that is not a Mac, `~/.apex/clip` leads it: xclip, xsel, wl-paste and
/// wl-copy as apex, the Mac's clipboard (`clip.rs`).
pub fn put_apex_on_path() {
    let mut dirs = Vec::new();
    let off = std::env::var("APEX_CLIPBOARD").is_ok_and(|v| matches!(v.as_str(), "0" | "off" | "no"));
    if !cfg!(target_os = "macos") && !off {
        if let (Ok(home), Some(exe)) = (std::env::var("HOME"), crate::self_exe().filter(|e| e.file_name().and_then(|n| n.to_str()) == Some("apex"))) {
            if let Ok(d) = clip_links(std::path::Path::new(&home), &exe) {
                dirs.push(d);
            }
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        dirs.push(std::path::Path::new(&home).join(".apex/bin"));
    }
    if let Some(d) = crate::self_exe().and_then(|e| e.parent().map(|p| p.to_path_buf())) {
        dirs.push(d);
    }
    let mut path = std::env::var("PATH").unwrap_or_default();
    for d in dirs.into_iter().rev() {
        if d.is_dir() && !std::env::split_paths(&path).any(|p| p == d) {
            path = format!("{}:{path}", d.display());
        }
    }
    std::env::set_var("PATH", path);
}

/// `HOME/.apex/clip`, its links to `exe` as each clipboard tool apex
/// stands in for (made anew where they point elsewhere: a newer apex).
pub fn clip_links(home: &std::path::Path, exe: &std::path::Path) -> std::io::Result<PathBuf> {
    let dir = home.join(".apex").join("clip");
    std::fs::create_dir_all(&dir)?;
    for name in crate::clip::TOOLS {
        let link = dir.join(name);
        if std::fs::read_link(&link).ok().as_deref() != Some(exe) {
            let _ = std::fs::remove_file(&link);
            #[cfg(unix)]
            std::os::unix::fs::symlink(exe, &link)?;
        }
    }
    Ok(dir)
}

enum Event {
    Accept(UnixStream),
    Msg(u64, ClientMsg),
    Gone(u64),
    /// From a session's server, by the session's id (names can change).
    Server(u64, ServerEvent),
    /// A tool asked to plumb has not answered in time.
    PlumbTimeout(u64),
    /// An `Ask` a client sent a window's owner went unanswered.
    AskTimeout(u64),
    /// A UI asked for its clipboard has not answered in time.
    ClipTimeout(u64),
    /// A tool started for what waits on it has not attached in time.
    StartTimeout(u64, String),
    /// From a stream's thread on the I/O plane (a tunnel, a fetch).
    Io(u64, u32, IoUp),
    /// Time to write down the sessions that changed (`persist`).
    Save,
}

/// What a stream's thread reports to the daemon.
enum IoUp {
    /// A tunnel's connection is up: the daemon's handle for writing.
    Connected(std::net::TcpStream),
    /// A fetch's response head.
    Head { status: u16, headers: Vec<(String, String)> },
    Data(Vec<u8>),
    /// A piece its thread waited for room for and counted as sent
    /// (`Pacer::pieces`): the daemon does not count it again.
    Paced(Vec<u8>),
    End,
    Fail(String),
}

struct Conn {
    /// The id of the session attached to.
    session: Option<u64>,
    attachment: Option<AttachmentId>,
    kind: AttachmentKind,
    /// The client's own name for itself, as its hello gave it (`Hello`):
    /// two connections with one name are one app.
    client: String,
    out: Sender<ServerMsg>,
    /// How far each shard has been forwarded to this connection.
    sent: HashMap<Shard, Seq>,
    /// The I/O plane's open streams, by id: what each one is.
    streams: HashMap<u32, IoStream>,
    /// Programs adopted at this connection's word (`Named`), forgotten
    /// when it goes.
    adopted: Vec<u32>,
    /// Streams opened with a `Paced` header, and the bytes of their
    /// bodies taken in all: acknowledged (`IoAck`) as they are, for the
    /// client's pacer.
    paced: std::collections::HashSet<u32>,
    paced_in: u64,
    /// The pace of what goes the other way: every body the daemon sends
    /// on the plane is counted, the client says what it has taken
    /// (`ClientMsg::IoAck`), and an answer's thread waits here for room.
    /// Closed when the connection goes, which ends those waits.
    pacer: std::sync::Arc<crate::pace::Pacer>,
}

/// An open stream on the I/O plane.
enum IoStream {
    /// `apex-blob:` (`blobs`): what it asks, its body so far, and whether
    /// it is being answered (on a thread of its own).
    Blob { ask: crate::blobs::Ask, body: Vec<u8>, started: bool },
    /// `GET apex-blob:file:PATH` watched: each version of it as it comes.
    BlobWatch { path: PathBuf },
    /// `CONNECT host:port`: a byte tunnel; the socket once connected,
    /// what the client sent before that, whether the 200 went out.
    Tunnel { sock: Option<std::net::TcpStream>, pending: Vec<u8>, headed: bool },
    /// `http(s)://`: the request, its body gathered until `End`, then
    /// fetched on a thread; `headed` once the response head went out.
    Fetch { method: String, url: String, headers: Vec<(String, String)>, body: Vec<u8>, started: bool, headed: bool },
    /// `tool://NAME/...`: served by that tool; this stream's frames go to
    /// the other half, on the tool's connection (or the asker's).
    Relay { conn: u64, stream: u32 },
    /// `PUT apex-drop:NAME`: a file dropped on another machine, coming in
    /// (`drops.rs`); gone unfinished, nothing of it stays.
    Drop(crate::drops::Part),
    /// `PUT apex-clip:WANT`: what a program puts on the clipboard, for
    /// the app's (`clip.rs`), gathered until its end.
    ClipPut { want: String, body: Vec<u8> },
    /// `PUT apex-clip-answer:ID`: a UI's answer to a clipboard read, for
    /// the program that asked, gathered until its end.
    ClipAnswer { ask: u64, status: u16, body: Vec<u8> },
}

/// What waits for a tool being started (`PlumbRule::start`).
enum Held {
    /// A plumb a rule of its claimed, its answer to be awaited `wait`.
    Plumb { plumb: u64, asker: u64, request: Request, wait: std::time::Duration },
    /// A request for a page it serves, on connection `conn`'s stream.
    Stream { conn: u64, stream: u32, method: String, url: String, headers: Vec<(String, String)> },
}

/// How long a tool started for a request has to attach.
const START_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// The first stream number of streams the daemon opens on a tool's
/// connection (a request for a page it serves): above any the tool
/// opens itself.
const RELAYED: u32 = 0x8000_0000;

struct Session {
    /// Stable across renames; what connections and events refer to.
    id: u64,
    /// The label, for people (the identity is the map's key).
    label: String,
    log: Log,
    server: Server,
    /// Follower replica of every shard, and the leader when no UI is
    /// attached.
    view: Node,
    /// The UI connection currently leading (single-player mode).
    leader: Option<u64>,
    /// The UI connection that last sent a terminal a key, and when: the
    /// one whose clipboard a program here may read, just after it
    /// (`clip.rs`).
    last_key: Option<(u64, std::time::Instant)>,
}

/// Something in flight at the leader, by our id for it.
enum Pending {
    /// A tool's proposal: (tool connection, tool's id).
    Tool { conn: u64, id: u64 },
    /// A plumb walk's `Ask`: (session id, plumb id, who asked).
    Plumb { session: u64, plumb: u64, asker: u64 },
}

/// How long a tool has to answer a B3: a search, which should not keep
/// the user waiting, and whose refusal costs nothing.
const B3_ANSWER: std::time::Duration = std::time::Duration::from_secs(1);
/// How long it has to answer a verb. Longer, because the tool may be
/// doing the work the word names before it answers -- a formatter
/// reshaping a buffer before it lets Put write it -- and because a word
/// apex knows falls through to apex's own meaning rather than to
/// nothing.
const VERB_ANSWER: std::time::Duration = std::time::Duration::from_secs(10);
/// How long a client waits for a window's owner to say where a link in
/// its page goes, before doing what it would with no owner.
const ASK_ANSWER: std::time::Duration = std::time::Duration::from_secs(2);

/// The most the host's store of files' bytes keeps.
const BLOBS_CAP: u64 = 8 << 30;

pub struct Daemon {
    socket: PathBuf,
    /// The host's init file for new sessions (`~/.apex/init`).
    host_profile: Option<PathBuf>,
    sessions: BTreeMap<String, Session>,
    next_session: u64,
    conns: HashMap<u64, Conn>,
    pending: HashMap<u64, Pending>,
    next_pending: u64,
    /// Plumbs handed to tools: our id → (session id, plumb id, asker).
    tool_plumbs: HashMap<u64, (u64, u64, u64)>,
    next_tool_plumb: u64,
    /// Questions a client put to a window's owner, by the id the owner
    /// was given: the client's connection, and its own id for it.
    asks: HashMap<u64, (u64, u64)>,
    /// The next stream number opened on a tool's connection (`RELAYED`).
    next_relay: u32,
    /// Clipboard reads a UI was asked for, by the id it was given: the
    /// asker's connection and stream (`clip.rs`).
    clip_asks: HashMap<u64, (u64, u32)>,
    next_clip_ask: u64,
    /// What waits for a tool being started (`PlumbRule::start`), by the
    /// session and the tool's name, in the order it came.
    held: HashMap<(u64, String), Vec<Held>>,
    /// ⌘O's listings under way, by connection and request.
    finds: HashMap<(u64, u64), crate::find::Job>,
    /// Where the sessions are kept on disk (`persist`): none, and they
    /// are not (a test's daemon).
    dumps: Option<PathBuf>,
    /// What each session had applied when it was last written down,
    /// terminals' output aside: it is written again once that moves.
    saved: HashMap<String, (BTreeMap<Shard, Seq>, u64)>,
    /// What went wrong with no one there to be told (a session that
    /// would not restore): said in the errors window of the session a
    /// UI next attaches to, the log being nowhere the user looks.
    notices: Vec<String>,
    /// The sessions whose last writing down failed: each is told once,
    /// when it first fails, not again every time it is tried.
    unsaved: BTreeSet<String>,
    rx: Receiver<Event>,
    tx: Sender<Event>,
    /// The host's store of files' bytes (`blobs`, DESIGN.md "Bytes"):
    /// what it has read, as the apps were sent it. This user's cache on
    /// this machine; a test's daemon one of its own. None: it could not
    /// be made, and `apex-blob:` says so.
    blobs: Option<std::sync::Arc<apex_blob::Store>>,
    /// The versions held in it for the sessions' buffers (`pin`), and
    /// when that was last said.
    pinned: Option<(Vec<apex_blob::Hash>, std::time::Instant)>,
}

/// How often the daemon looks for sessions to write down: the most
/// work lost when it dies.
const SAVE_EVERY: std::time::Duration = std::time::Duration::from_secs(5);

/// The write end of the pipe a SIGTERM or SIGINT is said on: the daemon
/// writes its sessions down and stops, rather than dying with them.
static STOP_PIPE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

extern "C" fn on_stop_signal(_: libc::c_int) {
    let fd = STOP_PIPE.load(std::sync::atomic::Ordering::Relaxed);
    if fd >= 0 {
        // SAFETY: write(2) is async-signal-safe; one byte from the stack.
        unsafe {
            libc::write(fd, [1u8].as_ptr().cast(), 1);
        }
    }
}

impl Daemon {
    /// Listen on `path` and run until the process ends, with one session `session` to begin with. Returns only on a
    /// listener error.
    /// Its sessions are kept on disk and come back when it starts again
    /// (`persist`).
    pub fn run(path: &Path, session: &str) -> io::Result<()> {
        let host_profile = std::env::var("HOME").ok().filter(|h| !h.is_empty()).map(|h| PathBuf::from(h).join(".apex/profile"));
        Self::run_keeping(path, session, host_profile, crate::persist::dir_for(path))
    }

    /// `run`, with the host's init file given (tests keep it out of
    /// `$HOME`), and nothing kept on disk.
    pub fn run_with(path: &Path, session: &str, host_profile: Option<PathBuf>) -> io::Result<()> {
        Self::run_keeping(path, session, host_profile, None)
    }

    /// `run_with`, its sessions kept in `dumps` when it is given.
    pub fn run_keeping(path: &Path, session: &str, host_profile: Option<PathBuf>, dumps: Option<PathBuf>) -> io::Result<()> {
        put_apex_on_path();
        // whoever started us may go (an ssh session, a terminal): we stay
        // SAFETY: setting a signal disposition.
        unsafe {
            libc::signal(libc::SIGHUP, libc::SIG_IGN);
        }
        let mut claim = Claim::take(path)?;
        let listener = claim.bind()?;
        let (tx, rx) = channel();
        {
            let tx = tx.clone();
            thread::spawn(move || {
                for s in listener.incoming().flatten() {
                    if tx.send(Event::Accept(s)).is_err() {
                        break;
                    }
                }
            });
        }
        let mut d = Daemon { socket: path.to_path_buf(), host_profile, sessions: BTreeMap::new(), next_session: 1, conns: HashMap::new(), pending: HashMap::new(), next_pending: 1, tool_plumbs: HashMap::new(), next_tool_plumb: 1, asks: HashMap::new(), next_relay: RELAYED, clip_asks: HashMap::new(), next_clip_ask: 1, held: HashMap::new(), finds: HashMap::new(), dumps, saved: HashMap::new(), notices: Vec::new(), unsaved: BTreeSet::new(), rx, tx, blobs: None, pinned: None };
        let root = if d.dumps.is_some() { apex_blob::store::default_root() } else { std::env::temp_dir().join(format!("apex-blobs-{}-{}", std::process::id(), d.socket.display().to_string().len())) };
        // the store is where this process's texts' chunks are, too: it
        // holds every text whole, and keeps the chunks of a large one,
        // which it sends as them (`apex_core::text`; daemons in one
        // process, as tests run them, share the first's)
        apex_core::text::set_holder(true);
        let store = apex_blob::Store::open(root, BLOBS_CAP).map(std::sync::Arc::new).map_err(|e| eprintln!("apexd: the store of files' bytes: {e}")).ok();
        d.blobs = store.map(|s| crate::blobs::chunks().use_store(s));
        if d.dumps.is_some() {
            d.restore_sessions();
            d.keep_saving();
        }
        // (one of that label may be back already)
        d.new_session(session);
        let mut next_id = 1u64;
        while let Ok(ev) = d.rx.recv() {
            match ev {
                Event::Accept(s) => {
                    let id = next_id;
                    next_id += 1;
                    d.accept(id, s);
                }
                // `apex stop` (or a SIGTERM): done, the sessions written
                // down first
                Event::Msg(_, ClientMsg::Stop) => {
                    d.save(true);
                    d.conns.clear(); // every connection ends with us
                    break;
                }
                Event::Save => d.save(false),
                Event::Msg(id, m) => d.handle(id, m),
                Event::Gone(id) => d.gone(id),
                Event::Io(id, stream, up) => d.io_up(id, stream, up),
                Event::Server(sid, ev) => {
                    if let Some(name) = d.name_of(sid) {
                        let s = d.sessions.get_mut(&name).unwrap();
                        let props = s.server.pump(&mut s.log, &s.view, ev);
                        let changed = s.server.take_changed();
                        let clips = s.server.take_clips();
                        d.after(&name, props);
                        for (p, said) in changed {
                            d.file_changed(sid, &p, &said);
                        }
                        // OSC 52: every UI on the session gets the text
                        let uis: Vec<u64> = d.conns.iter().filter(|(_, c)| c.session == Some(sid) && c.kind == AttachmentKind::Ui).map(|(id, _)| *id).collect();
                        for text in clips {
                            for &id in &uis {
                                d.send(id, ServerMsg::Clipboard { text: text.clone() });
                            }
                        }
                    }
                }
                Event::PlumbTimeout(tid) => d.tool_failed(tid, "no answer in time".into()),
                Event::AskTimeout(aid) => d.ask_over(aid, None),
                Event::ClipTimeout(cid) => {
                    if let Some((conn, stream)) = d.clip_asks.remove(&cid) {
                        d.io_finish(conn, stream, 504, b"the app did not answer".to_vec());
                    }
                }
                Event::StartTimeout(sid, tool) => d.start_failed(sid, &tool),
            }
        }
        claim.release();
        Ok(())
    }

    /// The key (the identity) of the session `s` names: its id, a unique
    /// prefix of it (four characters or more), or its label.
    fn resolve(&self, s: &str) -> Option<String> {
        if self.sessions.contains_key(s) {
            return Some(s.to_string());
        }
        if let Some((k, _)) = self.sessions.iter().find(|(_, x)| x.label == s) {
            return Some(k.clone());
        }
        if s.len() >= 4 {
            let hits: Vec<&String> = self.sessions.keys().filter(|k| k.starts_with(s)).collect();
            if hits.len() == 1 {
                return Some(hits[0].clone());
            }
        }
        // by what it says of itself (no id or label has an `=`): the one
        // session that says it, and none where two do
        if let Some((k, v)) = s.split_once('=').filter(|(k, v)| apex_core::meta::valid_key(k) && !v.is_empty()) {
            if let [one] = self.saying(&[(k.to_string(), v.to_string())]).as_slice() {
                return Some(one.clone());
            }
        }
        None
    }

    fn infos(&self) -> Vec<SessionInfo> {
        self.infos_saying(&[])
    }

    /// The sessions that say every one of `said`, as `infos` lists them.
    fn infos_saying(&self, said: &[(String, String)]) -> Vec<SessionInfo> {
        let mut v: Vec<SessionInfo> = self.saying(said).into_iter().map(|id| SessionInfo { label: self.sessions[&id].label.clone(), id }).collect();
        v.sort_by(|a, b| a.label.cmp(&b.label));
        v
    }

    /// What session `key` says of itself under `k`: its own setting
    /// (`apex set`), not one an attachment has for as long as it is
    /// attached. A setting set to nothing says nothing (it is how one
    /// is taken back).
    fn says(&self, key: &str, k: &str) -> Option<&str> {
        self.sessions.get(key)?.view.state.meta.settings.get(&SERVER)?.get(k).map(String::as_str).filter(|v| !v.is_empty())
    }

    /// The sessions that say every one of `said` of themselves, by id;
    /// `KEY=` with nothing after it, those that say nothing under it.
    fn saying(&self, said: &[(String, String)]) -> Vec<String> {
        self.sessions.keys().filter(|id| said.iter().all(|(k, v)| self.says(id, k) == Some(v.as_str()).filter(|v| !v.is_empty()))).cloned().collect()
    }

    /// Session `key` says `k` is `v` from now on: its own setting, as
    /// `apex set` there records it. What follows from it (a tag still
    /// as its words made it) is `after`'s to do.
    fn say(&mut self, key: &str, k: &str, v: &str) -> Vec<Proposal> {
        let Some(s) = self.sessions.get_mut(key) else { return Vec::new() };
        let props = Server::tags_follow(&s.view, k, v);
        let e = s.log.set(SERVER, k, v);
        let _ = s.view.state.apply(Shard::Meta, &e);
        props
    }

    /// `ClientMsg::SessionFor`: the session that says `key`, found or
    /// made, by its id.
    fn session_for(&mut self, label: &str, dir: Option<&str>, set: &[(String, String)], key: Option<&(String, String)>) -> Result<String, String> {
        crate::providers::valid_label(label)?;
        if let Some((k, _)) = set.iter().chain(key).find(|(k, _)| !apex_core::meta::valid_key(k)) {
            return Err(format!("{k:?}: not a key (a word of letters, digits, . - and _)"));
        }
        if let Some((k, _)) = key.filter(|(_, v)| v.is_empty()) {
            return Err(format!("{k}=: nothing to find a session by"));
        }
        if let Some((k, v)) = key {
            match self.saying(std::slice::from_ref(&(k.clone(), v.clone()))).as_slice() {
                [one] => return Ok(one.clone()),
                [] => {}
                many => return Err(format!("{} sessions say {k}={v}", many.len())),
            }
            // one of that label from before anything was said of it (or
            // made by hand): it is the one, and says so from now on
            if let Some(id) = self.resolve(label) {
                if let Some(other) = self.says(&id, k) {
                    return Err(format!("session {label} says {k}={other}"));
                }
                let props = self.say(&id, k, v);
                self.after(&id, props);
                return Ok(id);
            }
        }
        let said: Vec<(String, String)> = set.iter().chain(key).cloned().collect();
        self.new_session_in(label, dir, &said)?;
        self.resolve(label).ok_or_else(|| format!("no session {label} after making it"))
    }

    /// Make a session labelled `label`; false when one of that label
    /// (or id) is there already.
    fn new_session(&mut self, label: &str) -> bool {
        self.new_session_in(label, None, &[]).unwrap_or(false)
    }

    /// `new_session`, the session starting in `dir` when it is given:
    /// there before its place is recorded and its profile runs. Not a
    /// directory, and nothing is made. A session made says each of
    /// `said` of itself (`say`) before its profile runs, which may ask.
    fn new_session_in(&mut self, label: &str, dir: Option<&str>, said: &[(String, String)]) -> Result<bool, String> {
        if self.resolve(label).is_some() {
            return Ok(false);
        }
        let mut log = Log::new();
        let key = log.id().expect("a fresh log has its identity");
        log.set_label(label);
        let (mut server, srx) = Server::new(&log);
        if let Some(b) = &self.blobs {
            server.blobs = b.clone();
        }
        if let Some(dir) = dir {
            server.cd(dir)?;
        }
        server.env = self.session_env(&key, label);
        let sid = self.pump(srx);
        server.install_default_rules(&mut log);
        let mut view = Node::new(SERVER);
        view.catch_up(&log).expect("fresh log");
        // the daemon lays the session out (two columns, the top tag) so a
        // tool can work before any UI attaches
        view.init_session(&mut log).expect("fresh session");
        // where it is: the host, and the directory it starts in
        log.meta(server.place());
        view.catch_up(&log).expect("fresh log");
        self.sessions.insert(key.clone(), Session { id: sid, label: label.to_string(), log, server, view, leader: None, last_key: None });
        eprintln!("apexd: session {label} ({key}) made");
        let mut props = Vec::new();
        for (k, v) in said {
            props.extend(self.say(&key, k, v));
        }
        // its init runs now, as a command of the session
        let s = self.sessions.get_mut(&key).unwrap();
        s.server.run_profile(&s.view, self.host_profile.as_deref());
        self.after(&key, props);
        Ok(true)
    }

    /// What every shell and command in session `key` has in its
    /// environment: the session by its identity and its label, the
    /// daemon, and the editor and browser that open in the session.
    fn session_env(&self, key: &str, label: &str) -> Vec<(String, String)> {
        let mut env = vec![("apexsession".into(), key.to_string()), ("apexsessionlabel".into(), label.to_string()), ("APEX_SOCKET".into(), self.socket.display().to_string())];
        // $EDITOR opens in the session and returns when the window goes
        if let Some(editor) = editor_command() {
            env.push(("EDITOR".into(), editor));
        }
        // xdg-open, and $BROWSER, plumb what they are given: a URL or a
        // file opened as B3 would open it, in the session (the link is
        // beside the binary, whose directory leads the session's PATH)
        if let Some(open) = link_beside("xdg-open") {
            env.push(("BROWSER".into(), open));
        }
        env
    }

    /// A new session's number, its server's events carried to the
    /// daemon's loop under it.
    fn pump(&mut self, mut srx: futures::channel::mpsc::UnboundedReceiver<ServerEvent>) -> u64 {
        let sid = self.next_session;
        self.next_session += 1;
        let tx = self.tx.clone();
        thread::spawn(move || {
            use futures::StreamExt;
            futures::executor::block_on(async move {
                while let Some(ev) = srx.next().await {
                    if tx.send(Event::Server(sid, ev)).is_err() {
                        break;
                    }
                }
            });
        });
        sid
    }

    /// Every session written down when the daemon last ran made again,
    /// oldest first. A dump that will not load is set aside.
    fn restore_sessions(&mut self) {
        let Some(dir) = self.dumps.clone() else { return };
        for (path, d) in crate::persist::read_all(&dir) {
            // by its label if it could be read that far, else its file's
            let name = d.as_ref().map(|d| d.label.clone()).ok().filter(|l| !l.is_empty()).or_else(|| path.file_stem().map(|n| n.to_string_lossy().to_string())).unwrap_or_default();
            match d.and_then(|d| self.restore_session(&d)) {
                Ok(()) => {}
                Err(e) => {
                    eprintln!("apexd: {}: not restored: {e}", path.display());
                    let bad = crate::persist::set_aside(&path);
                    self.notices.push(format!("the session {name} could not be restored and was set aside as {}: {e}\n", bad.display()));
                }
            }
        }
    }

    /// Session `d` made again: its identity and label, its directory,
    /// settings and windows; then its profile, as for a new session.
    fn restore_session(&mut self, d: &apex_core::dump::Dump) -> Result<(), String> {
        if self.sessions.contains_key(&d.id) || self.resolve(&d.label).is_some() {
            return Err(format!("a session {} is running", d.label));
        }
        crate::providers::valid_label(&d.label)?;
        let key = d.id.clone();
        let mut log = Log::with_id(&key);
        log.set_label(&d.label);
        let (mut server, srx) = Server::new(&log);
        if let Some(b) = &self.blobs {
            server.blobs = b.clone();
        }
        // (a directory gone since: the daemon's)
        if !d.cwd.is_empty() {
            let _ = server.cd(&d.cwd);
        }
        server.env = self.session_env(&key, &d.label);
        let sid = self.pump(srx);
        server.install_default_rules(&mut log);
        for (k, v) in &d.settings {
            log.set(SERVER, k, v);
        }
        let mut view = Node::new(SERVER);
        view.catch_up(&log).map_err(|e| e.to_string())?;
        // its init first, as for a session made anew: what it starts
        // finds the session it is for, and a tool's windows, made again
        // below or before it attaches, wait for it by name either way
        server.run_profile(&view, self.host_profile.as_deref());
        let shell = d.settings.get("Newterm.shell").cloned();
        let scrollback = d.settings.get("Newterm.scrollback").and_then(|s| s.trim().parse().ok()).unwrap_or(crate::DEFAULT_SCROLLBACK);
        view.load_dump(&mut log, d, &mut crate::persist::Loader { server: &mut server, shell, scrollback }).map_err(|e| e.to_string())?;
        log.meta(server.place());
        view.catch_up(&log).map_err(|e| e.to_string())?;
        // the tools its windows wait for, started as each said it is
        // (`WindowOp::Start`), each command once: the session is made
        // again, and nobody ended them in it
        let mut starts: Vec<(String, String)> = Vec::new();
        for w in view.state.windows.keys() {
            if let (Some(name), Some(cmd)) = (view.window_waiting(*w), view.window_start(*w)) {
                if !starts.iter().any(|(_, c)| c == cmd) {
                    starts.push((name.to_string(), cmd.to_string()));
                }
            }
        }
        for (name, cmd) in starts {
            server.start_tool(&view, &name, &cmd);
        }
        self.sessions.insert(key.clone(), Session { id: sid, label: d.label.clone(), log, server, view, leader: None, last_key: None });
        eprintln!("apexd: session {} ({key}) restored", d.label);
        self.after(&key, Vec::new());
        Ok(())
    }

    /// Write the sessions down every `SAVE_EVERY`, and on a SIGTERM or
    /// SIGINT, all of them and stop.
    fn keep_saving(&self) {
        let tx = self.tx.clone();
        thread::spawn(move || loop {
            thread::sleep(SAVE_EVERY);
            if tx.send(Event::Save).is_err() {
                break;
            }
        });
        let mut fds = [0 as libc::c_int; 2];
        // SAFETY: pipe(2) fills the two descriptors; the handler only
        // writes to the one it is given.
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return;
        }
        STOP_PIPE.store(fds[1], std::sync::atomic::Ordering::Relaxed);
        unsafe {
            libc::signal(libc::SIGTERM, on_stop_signal as *const () as libc::sighandler_t);
            libc::signal(libc::SIGINT, on_stop_signal as *const () as libc::sighandler_t);
        }
        let tx = self.tx.clone();
        let rfd = fds[0];
        thread::spawn(move || loop {
            let mut b = [0u8; 1];
            // SAFETY: a read into a byte of ours.
            match unsafe { libc::read(rfd, b.as_mut_ptr().cast(), 1) } {
                1 => {
                    let _ = tx.send(Event::Msg(0, ClientMsg::Stop));
                    break;
                }
                n if n < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => {}
                _ => break,
            }
        });
    }

    /// Write down each session that changed since it last was (`all`:
    /// every one, as the daemon stops). A terminal's output alone is no
    /// change: it goes with the next.
    fn save(&mut self, all: bool) {
        let Some(dir) = self.dumps.clone() else { return };
        self.pin();
        let mut failed = Vec::new();
        for (key, s) in &self.sessions {
            let applied: BTreeMap<Shard, Seq> = s.view.state.applied.iter().filter(|(sh, _)| !matches!(sh, Shard::Term(_))).map(|(a, b)| (*a, *b)).collect();
            // (a terminal's program resume record is not in the log)
            let applied = (applied, s.server.resume_gen);
            if !all && self.saved.get(key) == Some(&applied) {
                continue;
            }
            let mut d = s.server.dump(&s.view);
            d.id = key.clone();
            d.label = s.label.clone();
            match crate::persist::write(&dir, key, &d) {
                Ok(()) => {
                    self.saved.insert(key.clone(), applied);
                    self.unsaved.remove(key);
                }
                Err(e) => {
                    eprintln!("apexd: session {}: not written down: {e}", s.label);
                    if self.unsaved.insert(key.clone()) {
                        failed.push((key.clone(), e.to_string()));
                    }
                }
            }
        }
        // said in the session itself, where its user is: what is unsaved
        // there is all there is of it until this is put right
        for (key, e) in failed {
            let text = format!("the session could not be saved to disk: {e}; until it can, what is not Put would be lost with the daemon ({})\n", dir.display());
            self.after(&key, vec![Proposal::Errors { dir: None, text }]);
        }
    }

    /// Hold in the store every version of a file's bytes a buffer of
    /// any session names (`Buffer::versions`): the store lets go of
    /// what was used longest ago, and a change not yet put, the steps
    /// Undo goes back over, and what a merge is made from are nowhere
    /// else. Under this daemon's name, so the next one in its place
    /// holds what it finds its sessions naming, and no more.
    fn pin(&mut self) {
        let Some(store) = &self.blobs else { return };
        let mut ids: Vec<apex_blob::Hash> = self.sessions.values().flat_map(|s| s.view.state.buffers.values()).flat_map(|b| b.versions()).filter_map(apex_blob::Hash::parse).collect();
        ids.sort();
        ids.dedup();
        // (said again each day: a pin nobody has said for long is one
        // whose daemon is no more, `Store::pin`)
        if self.pinned.as_ref().is_some_and(|(was, at)| *was == ids && at.elapsed() < std::time::Duration::from_secs(86400)) {
            return;
        }
        let who = format!("apexd-{}", &apex_blob::Hash::of(self.socket.to_string_lossy().as_bytes()).hex()[..12]);
        match store.pin(&who, &ids) {
            Ok(()) => self.pinned = Some((ids, std::time::Instant::now())),
            Err(e) => eprintln!("apexd: the store of files' bytes: versions not held: {e}"),
        }
    }

    /// The key (identity) of the session with this internal number.
    fn name_of(&self, sid: u64) -> Option<String> {
        self.sessions.iter().find(|(_, s)| s.id == sid).map(|(n, _)| n.clone())
    }

    /// Relabel a session; everything attached stays attached, and
    /// learns the label from the metalog.
    fn rename_session(&mut self, from: &str, to: &str) -> Result<(), String> {
        crate::providers::valid_label(to)?;
        let key = self.resolve(from).ok_or_else(|| format!("no session {from}"))?;
        if self.sessions.values().any(|s| s.label == to) {
            return Err(format!("session {to} exists"));
        }
        let s = self.sessions.get_mut(&key).unwrap();
        let was = std::mem::replace(&mut s.label, to.to_string());
        let e = s.log.set_label(to);
        let _ = s.view.state.apply(Shard::Meta, &e);
        // what commands started from now on see
        s.server.set_env("apexsessionlabel", to);
        eprintln!("apexd: session {was} renamed {to} ({key})");
        self.after(&key, Vec::new());
        Ok(())
    }

    /// End a session: refused while any of its windows is dirty unless
    /// forced; else its commands and terminals are killed, everything
    /// attached is told and cut off, and the session is dropped.
    fn end_session(&mut self, name: &str, force: bool) -> Result<(), String> {
        let key = self.resolve(name).ok_or_else(|| format!("no session {name}"))?;
        let s = &self.sessions[&key];
        let label = s.label.clone();
        if !force {
            let mut unsaved: BTreeSet<BufferId> = s.view.state.buffers.values().filter(|b| b.kind == apex_core::WinKind::File && !b.scratch && b.name.starts_with('/') && b.dirty()).map(|b| b.id).collect();
            let files = unsaved.len();
            // text with no file to its name is the user's all the same,
            // and nowhere else: Del's rule for it (`Node::window_unsaved`)
            for (w, x) in s.view.state.windows.values().flat_map(|x| x.bodies()) {
                let Some(b) = x.body_buffer().filter(|_| s.view.unsaved_of(w)).and_then(|b| s.view.state.buffer(b).ok()) else { continue };
                if !b.name.starts_with('/') && !b.text.is_empty() {
                    unsaved.insert(b.id);
                }
            }
            if !unsaved.is_empty() {
                let count = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
                let mut said = count(unsaved.len(), "unsaved window");
                if unsaved.len() > files {
                    said.push_str(&format!(" ({} with no file)", unsaved.len() - files));
                }
                // and what ending it would kill, while it is being said
                let terms = s.server.term_ids().into_iter().filter(|t| s.server.term(*t).is_some_and(|h| !h.exited)).count();
                // (a script of the session's own, its profile, is not the user's)
                let commands = s.server.processes().iter().filter(|r| !r.script).count().saturating_sub(terms);
                let running: Vec<String> = [(terms, "terminal"), (commands, "command")].into_iter().filter(|(n, _)| *n > 0).map(|(n, what)| count(n, what)).collect();
                if !running.is_empty() {
                    said.push_str(&format!(", {} running", running.join(" and ")));
                }
                return Err(format!("session {label}: {said}; Put them, or end it with -f"));
            }
        }
        let sid = s.id;
        let members: Vec<u64> = self.conns.iter().filter(|(_, c)| c.session == Some(sid)).map(|(id, _)| *id).collect();
        for id in members {
            self.send(id, ServerMsg::Ended { id: key.clone(), label: label.clone() });
            self.gone(id); // its streams and attachment go; dropping the sender closes it
        }
        let s = self.sessions.remove(&key).ok_or_else(|| format!("no session {name}"))?;
        for r in s.server.processes() {
            s.server.kill(&r.pid.to_string());
        }
        // the server's drop ends its terminals
        drop(s);
        // and it is not made again
        if let Some(dir) = &self.dumps {
            crate::persist::forget(dir, &key);
        }
        self.saved.remove(&key);
        eprintln!("apexd: session {label} ({key}) ended");
        Ok(())
    }

    fn accept(&mut self, id: u64, s: UnixStream) {
        let (out, orx) = channel::<ServerMsg>();
        // the first word: which apex this is
        let _ = out.send(ServerMsg::Build { protocol: crate::proto::PROTOCOL, id: crate::BUILD_ID.to_string() });
        let reader = match s.try_clone() {
            Ok(r) => r,
            Err(_) => return,
        };
        let tx = self.tx.clone();
        let pacer = std::sync::Arc::new(crate::pace::Pacer::default());
        let acked = pacer.clone();
        thread::spawn(move || {
            let mut r = BufReader::new(reader);
            loop {
                match read_frame::<_, ClientMsg>(&mut r) {
                    // what it has taken of the plane's bodies: the
                    // pacer's to know, as soon as it is read
                    Ok(Some(ClientMsg::IoAck { received })) => acked.acked(received),
                    Ok(Some(m)) => {
                        if tx.send(Event::Msg(id, m)).is_err() {
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(e) => {
                        // a frame we could not read: the connection is over,
                        // and this is why (a build of another wire, say)
                        eprintln!("apexd: connection {id}: {e}");
                        break;
                    }
                }
            }
            let _ = tx.send(Event::Gone(id));
        });
        thread::spawn(move || {
            let mut w = BufWriter::new(s);
            while let Ok(m) = orx.recv() {
                if write_frame(&mut w, &m).is_err() {
                    break;
                }
                // coalesce whatever else is queued before flushing
                while let Ok(m) = orx.try_recv() {
                    if write_frame(&mut w, &m).is_err() {
                        return;
                    }
                }
                if std::io::Write::flush(&mut w).is_err() {
                    break;
                }
            }
            // the connection is over (its sender dropped: gone, or its
            // session ended): what was queued went, and the socket closes
            // so the other side sees the end rather than waiting on it
            let _ = std::io::Write::flush(&mut w);
            if let Ok(s) = w.into_inner() {
                let _ = s.shutdown(std::net::Shutdown::Both);
            }
        });
        self.conns.insert(id, Conn { session: None, attachment: None, kind: AttachmentKind::Tool, client: String::new(), out, sent: HashMap::new(), streams: HashMap::new(), adopted: Vec::new(), paced: Default::default(), paced_in: 0, pacer });
    }

    /// (A body on the plane is counted against the connection's pace,
    /// whoever sends it: one that did not wait for room -- a refusal, a
    /// watched file's version, a relay's frame -- still fills it.)
    fn send(&self, id: u64, m: ServerMsg) {
        if let Some(c) = self.conns.get(&id) {
            if let ServerMsg::Io { frame: IoFrame::Body(b), .. } = &m {
                c.pacer.sent(b.len());
            }
            let _ = c.out.send(m);
        }
    }

    /// The pace of connection `id`, for a thread that sends it bodies.
    fn pacer(&self, id: u64) -> std::sync::Arc<crate::pace::Pacer> {
        self.conns.get(&id).map(|c| c.pacer.clone()).unwrap_or_default()
    }

    fn gone(&mut self, id: u64) {
        // its listings stop with it
        self.finds.retain(|(conn, _), _| *conn != id);
        if let Some(name) = self.conns.get(&id).and_then(|c| c.session).and_then(|sid| self.name_of(sid)) {
            self.drop_streams(id, &name);
        }
        let Some(c) = self.conns.remove(&id) else { return };
        // threads waiting for room to send it something stop
        c.pacer.close();
        let (Some(sid), Some(a)) = (c.session, c.attachment) else { return };
        let Some(name) = self.name_of(sid) else { return };
        let Some(s) = self.sessions.get_mut(&name) else { return };
        for pid in &c.adopted {
            s.server.forget_process(*pid);
        }
        for rid in apex_core::plumb::owned_by(&s.view.state.meta.rules, a) {
            let e = s.log.remove_rule(rid);
            let _ = s.view.state.apply(Shard::Meta, &e);
        }
        // a tool's windows wait for it (`window_waiting`), saying so, and
        // are nothing more: whoever ended it, a crash or the user, it is
        // not started again behind their back. The user's word for it
        // starts it, and it takes them back.
        let e = s.log.detach(a);
        let _ = s.view.state.apply(Shard::Meta, &e);
        if s.leader == Some(id) {
            s.leader = None;
            // the attachment is gone for good: its leases return to the
            // server, which leads until the next UI attaches
            for shard in s.log.shards().collect::<Vec<_>>() {
                let held = s.log.lease(shard).is_some_and(|l| l.holder == a);
                if held {
                    if let Ok(e) = s.log.reclaim(shard) {
                        let _ = s.view.state.apply(Shard::Meta, &e);
                    }
                }
            }
            let _ = s.view.catch_up(&s.log);
        }
        self.pending.retain(|_, p| !matches!(p, Pending::Tool { conn, .. } if *conn == id));
        // its faces go with it, and what was under them shows again
        let gone = if s.view.state.windows.values().any(|w| w.faces.iter().any(|f| f.by == a)) { vec![Proposal::FacesGone { by: a }] } else { Vec::new() };
        self.after(&name, gone);
    }

    fn handle(&mut self, id: u64, m: ClientMsg) {
        match m {
            ClientMsg::Hello { session, name, kind, attach, lead, client } => self.hello(id, session, name, kind, attach, lead, client),
            ClientMsg::NewSession { name, dir } => {
                // making a session that exists is fine: it is there
                match crate::providers::valid_label(&name).and_then(|()| self.new_session_in(&name, dir.as_deref(), &[]).map(|_| ())) {
                    Ok(()) => self.send(id, ServerMsg::Sessions { sessions: self.infos() }),
                    Err(text) => self.send(id, ServerMsg::Error { text }),
                }
            }
            ClientMsg::ListSessions => {
                self.send(id, ServerMsg::Sessions { sessions: self.infos() });
            }
            ClientMsg::SessionFor { name, dir, set, key } => match self.session_for(&name, dir.as_deref(), &set, key.as_ref()) {
                Ok(sid) => {
                    let session = SessionInfo { label: self.sessions[&sid].label.clone(), id: sid };
                    self.send(id, ServerMsg::Session { session });
                }
                Err(text) => self.send(id, ServerMsg::Error { text }),
            },
            ClientMsg::SessionsSaying { said } => {
                self.send(id, ServerMsg::Sessions { sessions: self.infos_saying(&said) });
            }
            ClientMsg::RenameSession { from, to } => match self.rename_session(&from, &to) {
                Ok(()) => self.send(id, ServerMsg::Sessions { sessions: self.infos() }),
                Err(text) => self.send(id, ServerMsg::Error { text }),
            },
            ClientMsg::EndSession { name, force } => match self.end_session(&name, force) {
                Ok(()) => self.send(id, ServerMsg::Sessions { sessions: self.infos() }),
                Err(text) => self.send(id, ServerMsg::Error { text }),
            },
            ClientMsg::Ping { t } => self.send(id, ServerMsg::Pong { t }),
            ClientMsg::Stop => {}
            other => {
                let Some(name) = self.conns.get(&id).and_then(|c| c.session).and_then(|sid| self.name_of(sid)) else {
                    self.send(id, ServerMsg::Error { text: "not attached".into() });
                    return;
                };
                self.in_session(id, &name, other);
            }
        }
    }

    fn hello(&mut self, id: u64, session: String, name: String, kind: AttachmentKind, attach: Option<Script>, lead: bool, client: String) {
        let Some(key) = self.resolve(&session) else {
            self.send(id, ServerMsg::Error { text: format!("no session {session}") });
            return;
        };
        let s = self.sessions.get_mut(&key).unwrap();
        let (a, e) = s.log.attach(kind, &name);
        let _ = s.view.state.apply(Shard::Meta, &e);
        // the UI that leads the session now, if one does: the client it is
        let leading = s.leader.filter(|l| *l != id).and_then(|l| self.conns.get(&l)).map(|c| c.client.as_str());
        if kind == AttachmentKind::Ui && takes_lead(lead, leading, &client) {
            // transfer else reclaim: single-player, so reclaim now
            for shard in s.log.shards().collect::<Vec<_>>() {
                if shard.is_pinned() {
                    continue;
                }
                let l = s.log.lease(shard).expect("lease");
                if l.holder != SERVER && l.released.is_none() {
                    if let Ok(e) = s.log.reclaim(shard) {
                        let _ = s.view.state.apply(Shard::Meta, &e);
                    }
                }
                if let Ok(e) = s.log.grant(shard, a) {
                    let _ = s.view.state.apply(Shard::Meta, &e);
                }
            }
            // the UI that led is fenced now; its streams stay its own
            s.leader = Some(id);
        }
        let _ = s.view.catch_up(&s.log);
        let snapshot = s.view.state.to_snapshot();
        let marks: HashMap<Shard, Seq> = s.log.shards().map(|sh| (sh, s.log.last_seq(sh))).collect();
        let sid = s.id;
        if let Some(c) = self.conns.get_mut(&id) {
            c.session = Some(sid);
            c.attachment = Some(a);
            c.kind = kind;
            c.client = client;
            c.sent = marks;
        }
        self.send(id, ServerMsg::Welcome { attachment: a, snapshot });
        // a tool started for what waits on it: that, now, in order
        if let Some(waiting) = self.held.remove(&(sid, name.clone())) {
            for h in waiting {
                match h {
                    Held::Plumb { plumb, asker, request, wait } => self.ask_tool(id, sid, plumb, asker, request, wait),
                    Held::Stream { conn, stream, method, url, headers } => self.relay_to(conn, stream, id, &method, &url, &headers),
                }
            }
        }
        // the client's attach script runs now, as the attachment's own
        if let Some(script) = attach {
            let s = self.sessions.get_mut(&key).unwrap();
            s.server.run_attach(&s.view, a, &script);
        }
        // what there was no one to tell (`notices`): a UI is someone
        let notices = if kind == AttachmentKind::Ui { std::mem::take(&mut self.notices) } else { Vec::new() };
        let props = notices.into_iter().map(|text| Proposal::Errors { dir: None, text }).collect();
        // the others learn from the metalog that the leases moved
        self.after(&key, props);
    }

    fn in_session(&mut self, id: u64, name: &str, m: ClientMsg) {
        let Some(s) = self.sessions.get_mut(name) else { return };
        let is_leader = s.leader == Some(id);
        let mut props = Vec::new();
        let mut verbs = false;
        match m {
            ClientMsg::Append { shard, entries } => {
                let mut last = 0;
                let mut failed = None;
                for e in entries {
                    let seq = e.seq;
                    match s.log.append_entry(shard, e) {
                        Ok(()) => last = seq,
                        Err(err) => {
                            failed = Some(format!("{shard} seq {seq}: {err}"));
                            break;
                        }
                    }
                }
                let _ = s.view.catch_up(&s.log);
                // the appender's own entries need no forwarding
                let mark = s.log.last_seq(shard);
                if let Some(c) = self.conns.get_mut(&id) {
                    c.sent.insert(shard, mark);
                }
                if let Some(text) = failed {
                    self.send(id, ServerMsg::Error { text });
                }
                if last > 0 {
                    self.send(id, ServerMsg::Ack { shard, seq: last });
                }
                let s = self.sessions.get_mut(name).unwrap();
                props = s.server.poll_execs(&mut s.log, &s.view);
                verbs = true;
            }
            ClientMsg::CreateShard { shard } => {
                let Some(a) = self.conns.get(&id).and_then(|c| c.attachment) else { return };
                match s.log.create_shard(shard, a) {
                    Ok(_) => {
                        let _ = s.view.catch_up(&s.log);
                        if let Some(c) = self.conns.get_mut(&id) {
                            c.sent.insert(shard, 0);
                        }
                    }
                    Err(e) => self.send(id, ServerMsg::Error { text: format!("create {shard}: {e}") }),
                }
            }
            ClientMsg::DeleteShard { shard } => {
                let _ = s.log.delete_shard(shard);
                let _ = s.view.catch_up(&s.log);
            }
            ClientMsg::TermKey { term, key } => {
                if self.conns.get(&id).is_some_and(|c| c.kind == AttachmentKind::Ui) {
                    s.last_key = Some((id, std::time::Instant::now()));
                }
                s.server.term_key(&mut s.log, term, &key)
            }
            ClientMsg::TermPaste { term, text } => {
                if self.conns.get(&id).is_some_and(|c| c.kind == AttachmentKind::Ui) {
                    s.last_key = Some((id, std::time::Instant::now()));
                }
                s.server.term_paste(&mut s.log, term, &text)
            }
            ClientMsg::TermType { term, text } => s.server.term_type(&mut s.log, term, &text),
            ClientMsg::TermText { term, p0, p1 } => {
                // the snarf for the session, and the clipboard of the UI
                // that copied alone: the snarf buffer may hold the text
                // already, and another UI's clipboard is its own
                if let Some(p) = s.server.term_text(term, p0, p1) {
                    if let Proposal::Snarf { text } = &p {
                        self.send(id, ServerMsg::Clipboard { text: text.clone() });
                    }
                    props.push(p);
                }
            }
            ClientMsg::TermFind { term, text, from, reverse } => {
                let at = s.server.term_find(&mut s.log, term, &text, from, reverse);
                self.send(id, ServerMsg::TermFound { term, at });
            }
            ClientMsg::TermEdit { window, program, dot, addr } => {
                let out = if addr { s.server.term_addr(&s.view, window, dot) } else { s.server.term_edit(&s.view, window, &program, dot) };
                self.send(id, ServerMsg::TermEdited { window, out });
                return;
            }
            ClientMsg::TermRead { term, from, to } => {
                let text = s.server.term(term).map(|h| h.text((0, from), (h.cols, to))).unwrap_or_default();
                self.send(id, ServerMsg::TermLines { term, text });
                return;
            }
            ClientMsg::TermHit { term, row } => props.extend(s.server.term_hit(&mut s.log, &s.view, term, row)),
            ClientMsg::TermResize { term, cols, rows } => s.server.term_resize(&mut s.log, term, cols, rows),
            ClientMsg::TermClear { term } => s.server.term_clear(&mut s.log, term),
            ClientMsg::TermFocus { term, focused } => s.server.term_focus(term, focused),
            ClientMsg::TermScroll { term, delta, at } => s.server.term_wheel(&mut s.log, term, delta as isize, at),
            ClientMsg::Env { set } => {
                for (k, v) in &set {
                    s.server.set_env(k, v);
                }
                let vars = s.server.env.clone();
                self.send(id, ServerMsg::Env { vars });
            }
            ClientMsg::EnvImport { vars } => {
                s.server.import_env(vars);
                let vars = s.server.env.clone();
                self.send(id, ServerMsg::Env { vars });
            }
            ClientMsg::OpenFile { col, ctx, name: file } => {
                let dir = s.server.dir_of(&s.view, ctx);
                let from = ctx.window();
                props.push(match s.server.open_file(col, from, &dir, &file, None) {
                    Ok(p) => p,
                    Err(e) => Proposal::Errors { dir: Some(dir.to_string_lossy().to_string()), text: format!("{e}\n") },
                });
            }
            ClientMsg::TermAgain { col, dir, resume } => {
                props.push(match s.server.term_again(&mut s.log, &s.view, col, &dir, resume.as_ref()) {
                    Ok(p) => p,
                    Err(e) => Proposal::Errors { dir: Some(dir), text: format!("Newterm: {e}\n") },
                });
            }
            ClientMsg::WinAgain { dir } => s.server.win_again(&s.view, &dir),
            ClientMsg::WindowAgain { col, window } => {
                props.push(match s.server.window_again(&s.view, col, &window) {
                    Ok(p) => p,
                    Err(e) => Proposal::Errors { dir: None, text: format!("Reopen: {e}\n") },
                });
            }
            ClientMsg::EditFace { window: base, name: file } => {
                // a name is read where the command that gave it ran: in
                // the window's own body, the terminal (`$winid` is a
                // window's, and a face has none)
                let ctx = ExecCtx::Window(base);
                let dir = s.server.dir_of(&s.view, ctx);
                let col = s.view.state.layout.column_of(base).or_else(|| s.view.state.layout.cols.last().map(|c| c.id));
                let (Some(col), Some(by)) = (col, self.conns.get(&id).and_then(|c| c.attachment)) else { return };
                props.push(match s.server.open_file(col, Some(base), &dir, &file, None) {
                    // (a file's bytes are a window of their own)
                    Ok(Proposal::OpenWindow { name, kind, text, hash, select_line, bytes: None, .. }) => Proposal::Face { window: base, by, body: FaceBody::File { name, kind, text, hash, select_line }, name: "editor".into() },
                    Ok(p) => p,
                    Err(e) => Proposal::Errors { dir: Some(dir.to_string_lossy().to_string()), text: format!("{e}\n") },
                });
            }
            ClientMsg::Plumb { ctx, text, dir, edit_only, dry, at, sel, alt, reverse, verb } => {
                let req = PlumbReq { ctx, text, dir: dir.map(PathBuf::from), verb: verb.unwrap_or_else(|| "plumb".into()), edit_only, dry, exec: None, at, sel, alt, reverse, word: None };
                let (pid, step) = s.server.plumb_start(&s.view, req);
                self.drive(name, pid, step, id);
                return;
            }
            ClientMsg::Answer { id: tid, answer } => {
                // a plumb a rule of the answerer's claimed, or a client's
                // question to it about a window of its
                if self.tool_plumbs.contains_key(&tid) {
                    let ok = matches!(answer, Answer::Plumb { ok: true });
                    self.tool_answered(tid, if ok { Ok(()) } else { Err("refused".into()) });
                } else {
                    self.ask_over(tid, Some(answer));
                }
                return;
            }
            ClientMsg::Ask { id: asked, request } => {
                // to the owner of the window it is about, if it is here
                let window = match &request {
                    Request::Navigate { window, .. } => Some(*window),
                    Request::Plumb { .. } => None,
                };
                let (sid, owner) = (s.id, window.and_then(|w| s.view.pane(w)).and_then(|w| w.owner));
                let to = owner.and_then(|a| self.conns.iter().find(|(_, c)| c.session == Some(sid) && c.attachment == Some(a)).map(|(cid, _)| *cid));
                match to {
                    Some(cid) => {
                        let aid = self.next_tool_plumb;
                        self.next_tool_plumb += 1;
                        self.asks.insert(aid, (id, asked));
                        self.send(cid, ServerMsg::Ask { id: aid, request });
                        let tx = self.tx.clone();
                        thread::spawn(move || {
                            thread::sleep(ASK_ANSWER);
                            let _ = tx.send(Event::AskTimeout(aid));
                        });
                    }
                    None => self.send(id, ServerMsg::Answered { id: asked, answer: None }),
                }
                return;
            }
            ClientMsg::PostToPage { window, json } => {
                // from the page's owner only, to the client that leads
                let owner = s.view.pane(window).and_then(|w| w.owner);
                let mine = owner.is_some() && self.conns.get(&id).and_then(|c| c.attachment) == owner;
                if let (true, Some(leader)) = (mine, s.leader) {
                    self.send(leader, ServerMsg::PostToPage { window, json });
                }
                return;
            }
            ClientMsg::WindowEvent { window, event } => {
                // to the window's owner, if it is here
                let (sid, owner) = (s.id, s.view.pane(window).and_then(|w| w.owner));
                let to: Vec<u64> = self.conns.iter().filter(|(_, c)| c.session == Some(sid) && owner.is_some() && c.attachment == owner).map(|(cid, _)| *cid).collect();
                for cid in to {
                    self.send(cid, ServerMsg::WindowEvent { window, event: event.clone() });
                }
                return;
            }
            ClientMsg::ClientConfig { term } => {
                // a UI's colours: what programs in terminals are told
                if self.conns.get(&id).is_some_and(|c| c.kind == AttachmentKind::Ui) {
                    s.server.term_colors = term;
                }
            }
            ClientMsg::RuleAdd { rule, priority, mine } => {
                if let Err(e) = rule.check() {
                    self.send(id, ServerMsg::Error { text: format!("rule: {e}") });
                    return;
                }
                let owner = if mine { self.conns.get(&id).and_then(|c| c.attachment).unwrap_or(SERVER) } else { SERVER };
                let (rid, e) = s.log.install_rule(owner, priority, rule);
                let _ = s.view.state.apply(Shard::Meta, &e);
                self.send(id, ServerMsg::RuleAdded { id: rid });
            }
            ClientMsg::RuleRm { id: rid, session } => {
                // its owner's to remove: an attachment's own, the session's
                // on the session's behalf
                let me = self.conns.get(&id).and_then(|c| c.attachment);
                match s.view.state.meta.rules.get(&rid).map(|r| r.attachment) {
                    None => {}
                    Some(owner) if Some(owner) == me || (owner == SERVER && session) => {
                        let e = s.log.remove_rule(rid);
                        let _ = s.view.state.apply(Shard::Meta, &e);
                    }
                    Some(owner) => {
                        let whose = if owner == SERVER { "the session's (apex plumb rule rm removes it)".to_string() } else { s.view.state.meta.attachments.get(&owner).map_or(format!("attachment {owner}'s"), |a| format!("{}'s", a.name)) };
                        self.send(id, ServerMsg::Error { text: format!("rule rm: rule {rid} is {whose}, and only its owner removes it") });
                    }
                }
            }
            ClientMsg::Set { key, value, attachment } => {
                let owner = match attachment {
                    Some(a) if s.view.state.meta.attachments.contains_key(&a) => a,
                    Some(a) => {
                        self.send(id, ServerMsg::Error { text: format!("set: no attachment {a}") });
                        return;
                    }
                    None => SERVER,
                };
                if owner == SERVER {
                    props.extend(self.say(name, &key, &value));
                } else {
                    let e = s.log.set(owner, &key, &value);
                    let _ = s.view.state.apply(Shard::Meta, &e);
                }
            }
            ClientMsg::Notify { window } => {
                let Some(me) = self.conns.get(&id).and_then(|c| c.attachment) else { return };
                if s.view.state.window(window).is_err() {
                    self.send(id, ServerMsg::Error { text: format!("notify: no window {window}") });
                    return;
                }
                // the layout left as it is: a notification moves nothing
                let e = s.log.notify(me, window);
                let _ = s.view.state.apply(Shard::Meta, &e);
            }
            ClientMsg::Unnotify { window } => {
                let Some(conn) = self.conns.get(&id) else { return };
                let Some(me) = conn.attachment else { return };
                let Some(n) = s.view.state.meta.notifications.iter().find(|n| n.window == window) else { return };
                // a tool lowers what it raised; only the user, through a
                // UI, lowers another's
                if n.by != me && conn.kind != AttachmentKind::Ui {
                    self.send(id, ServerMsg::Error { text: format!("unnotify: window {window}'s notification is not this tool's to lower") });
                    return;
                }
                let e = s.log.unnotify(window);
                let _ = s.view.state.apply(Shard::Meta, &e);
            }
            ClientMsg::Named { name: pname, group, pid, cmd } => {
                if let Some(pid) = s.server.name_process(&pname, group, pid, &cmd) {
                    if let Some(c) = self.conns.get_mut(&id) {
                        c.adopted.push(pid);
                    }
                }
            }
            ClientMsg::FindStart { id: req, dir } => {
                let Some(out) = self.conns.get(&id).map(|c| c.out.clone()) else { return };
                let job = crate::find::Job::start(req, PathBuf::from(dir), move |m| {
                    let _ = out.send(m);
                });
                self.finds.insert((id, req), job);
                return;
            }
            ClientMsg::FindQuery { id: req, gen, query, limit } => {
                if let Some(job) = self.finds.get(&(id, req)) {
                    job.query(gen, &query, limit as usize);
                }
                return;
            }
            ClientMsg::FindStop { id: req } => {
                self.finds.remove(&(id, req));
                return;
            }
            ClientMsg::Cd { dir } => match s.server.cd(&dir) {
                Ok(op) => {
                    let e = s.log.meta(op);
                    let _ = s.view.state.apply(Shard::Meta, &e);
                }
                Err(text) => {
                    self.send(id, ServerMsg::Error { text });
                    return;
                }
            },
            ClientMsg::Kill { targets } => {
                // signalled, and no more: their going is the record's
                // to say (ProcExit), not a reply after a wait here. But
                // a name that reached nothing is said, to whoever asked
                let missed: Vec<&str> = targets.iter().filter(|t| s.server.kill(t) == 0).map(String::as_str).collect();
                if !missed.is_empty() {
                    self.send(id, ServerMsg::Error { text: format!("Kill: nothing running is {}", missed.join(" or ")) });
                }
                return;
            }
            ClientMsg::Io { stream, frame } => {
                self.io(id, name, stream, frame);
                return;
            }
            // (the connection's reader takes these itself)
            ClientMsg::IoAck { .. } => return,
            ClientMsg::Candidates { view, ctx, at, prefix } => {
                // to the asker alone: a list to choose from, not an edit
                let dir = s.server.dir_of(&s.view, ctx);
                let names = s.server.candidates(&dir, &prefix);
                self.send(id, ServerMsg::Candidates(crate::proto::Candidates { view, at, prefix, names }));
                return;
            }
            ClientMsg::Propose { id: tool_id, proposal } => {
                // a tool's snarf is the clipboard too, on every UI on the
                // session, as a terminal's OSC 52 is (a UI's own snarf
                // puts its clipboard itself)
                if let Proposal::Snarf { text } = &proposal {
                    let me = self.conns.get(&id).map(|c| (c.session, c.kind));
                    if let Some((sid, _)) = me.filter(|(_, k)| *k != AttachmentKind::Ui) {
                        let uis: Vec<u64> = self.conns.iter().filter(|(_, c)| c.session == sid && c.kind == AttachmentKind::Ui).map(|(id, _)| *id).collect();
                        for ui in uis {
                            self.send(ui, ServerMsg::Clipboard { text: text.clone() });
                        }
                    }
                }
                // a tool's proposal: hand it to the leader, remembering who
                // waits for the answer
                let pid = self.next_pending;
                self.next_pending += 1;
                self.pending.insert(pid, Pending::Tool { conn: id, id: tool_id });
                self.propose(name, pid, proposal);
            }
            ClientMsg::Applied { id: pid, result } => {
                if is_leader {
                    self.answered(pid, result);
                }
            }
            ClientMsg::Hello { .. } | ClientMsg::NewSession { .. } | ClientMsg::ListSessions | ClientMsg::SessionFor { .. } | ClientMsg::SessionsSaying { .. } | ClientMsg::RenameSession { .. } | ClientMsg::EndSession { .. } | ClientMsg::Ping { .. } | ClientMsg::Stop => {}
        }
        self.after(name, props);
        if verbs {
            self.start_verbs(name);
        }
    }

    /// Route one proposal to the session's leader: the UI, or the daemon
    /// itself when none is attached.
    fn propose(&mut self, name: &str, pid: u64, p: Proposal) {
        let Some(s) = self.sessions.get_mut(name) else { return };
        match s.leader {
            Some(leader) => self.send(leader, ServerMsg::Propose { id: pid, proposal: p }),
            None => {
                let result = proposal::apply(&mut s.view, &mut s.log, p).map_err(|e| e.to_string());
                // what it did reaches everyone before the answer does, so a
                // tool's replica has the window its proposal made
                self.after(name, Vec::new());
                self.answered(pid, result);
            }
        }
    }

    // ---- the I/O plane (WEB.md §1) -------------------------------------

    /// A frame from a client on one of its streams: a paced stream's
    /// body acknowledged once it is taken.
    fn io(&mut self, id: u64, name: &str, stream: u32, frame: IoFrame) {
        let mut paced = None;
        if let Some(c) = self.conns.get_mut(&id) {
            match &frame {
                IoFrame::Request { headers, .. } if headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("paced") && !v.is_empty() && v != "0") => {
                    c.paced.insert(stream);
                }
                IoFrame::Body(b) if c.paced.contains(&stream) => paced = Some(b.len() as u64),
                IoFrame::End | IoFrame::Reset { .. } => {
                    c.paced.remove(&stream);
                }
                _ => {}
            }
        }
        let request = matches!(frame, IoFrame::Request { .. });
        self.io_frame(id, name, stream, frame);
        // a request answered at once (a drop here already, a refusal)
        // left no stream to pace
        if request {
            if let Some(c) = self.conns.get_mut(&id) {
                if !c.streams.contains_key(&stream) {
                    c.paced.remove(&stream);
                }
            }
        }
        if let Some(n) = paced {
            if let Some(c) = self.conns.get_mut(&id) {
                c.paced_in += n;
                let received = c.paced_in;
                self.send(id, ServerMsg::IoAck { received });
            }
        }
    }

    fn io_frame(&mut self, id: u64, name: &str, stream: u32, frame: IoFrame) {
        // half of a relay (a page a tool serves): to the other half; the
        // tool's end or either side's reset ends both
        if let Some(&IoStream::Relay { conn, stream: other }) = self.conns.get(&id).and_then(|c| c.streams.get(&stream)) {
            let over = matches!(frame, IoFrame::Reset { .. }) || (matches!(frame, IoFrame::End) && other < RELAYED);
            self.send(conn, ServerMsg::Io { stream: other, frame });
            if over {
                if let Some(c) = self.conns.get_mut(&id) {
                    c.streams.remove(&stream);
                }
                if let Some(c) = self.conns.get_mut(&conn) {
                    c.streams.remove(&other);
                }
            }
            return;
        }
        match frame {
            IoFrame::Request { method, url, headers } => self.io_request(id, name, stream, &method, &url, &headers),
            IoFrame::Body(bytes) => match self.conns.get_mut(&id).and_then(|c| c.streams.get_mut(&stream)) {
                Some(IoStream::Fetch { body, .. }) => body.extend_from_slice(&bytes),
                Some(IoStream::Drop(part)) => part.write(&bytes),
                Some(IoStream::ClipPut { body, .. }) | Some(IoStream::ClipAnswer { body, .. }) => body.extend_from_slice(&bytes),
                Some(IoStream::Blob { body, started: false, .. }) => body.extend_from_slice(&bytes),
                Some(IoStream::Tunnel { sock: Some(sock), .. }) => {
                    use std::io::Write;
                    let _ = sock.write_all(&bytes);
                }
                Some(IoStream::Tunnel { sock: None, pending, .. }) => pending.extend_from_slice(&bytes),
                _ => {}
            },
            IoFrame::End => {
                let Some(c) = self.conns.get_mut(&id) else { return };
                // a tunnel stays until the far end closes too; a fetch with
                // a body starts now
                match c.streams.get_mut(&stream) {
                    Some(IoStream::Tunnel { sock, .. }) => {
                        if let Some(s) = sock {
                            let _ = s.shutdown(std::net::Shutdown::Write);
                        }
                        return;
                    }
                    Some(IoStream::Fetch { started, .. }) => {
                        if !*started {
                            *started = true;
                            self.io_fetch(id, stream);
                        }
                        return;
                    }
                    // the body whole: answered now (one with none was at once)
                    Some(IoStream::Blob { started, .. }) => {
                        if !*started {
                            *started = true;
                            self.blob_answer(id, stream);
                        }
                        return;
                    }
                    Some(IoStream::BlobWatch { .. }) => return,
                    _ => {}
                }
                let Some(st) = c.streams.remove(&stream) else { return };
                match st {
                    IoStream::Drop(part) => match part.finish() {
                        Ok(path) => {
                            self.send(id, ServerMsg::Io { stream, frame: IoFrame::Response { status: 200, headers: vec![("Location".into(), path.display().to_string())] } });
                            self.send(id, ServerMsg::Io { stream, frame: IoFrame::End });
                        }
                        Err(e) => self.io_finish(id, stream, 500, e.into_bytes()),
                    },
                    IoStream::ClipPut { want, body } => self.clip_put(id, name, stream, want, body),
                    IoStream::ClipAnswer { ask, status, body } => {
                        if let Some((conn, asked)) = self.clip_asks.remove(&ask) {
                            self.io_finish(conn, asked, status, body);
                        }
                        self.io_finish(id, stream, 200, Vec::new());
                    }
                    IoStream::Tunnel { .. } | IoStream::Fetch { .. } | IoStream::Relay { .. } | IoStream::Blob { .. } => {}
                    IoStream::BlobWatch { path } => self.unwatch_unused(name, &path),
                }
            }
            IoFrame::Reset { .. } => {
                let Some(st) = self.conns.get_mut(&id).and_then(|c| c.streams.remove(&stream)) else { return };
                self.io_drop(name, st);
            }
            IoFrame::Response { .. } => {} // not a client's to send
        }
    }

    /// A request opens a stream: `file://` (GET, GET with `Watch`, PUT),
    /// `CONNECT host:port` (a tunnel), `http(s)://` (fetched by the host).
    fn io_request(&mut self, id: u64, name: &str, stream: u32, method: &str, url: &str, headers: &[(String, String)]) {
        if method == "CONNECT" {
            return self.io_connect(id, stream, url);
        }
        if let Some(rest) = url.strip_prefix("tool://") {
            return self.io_relay(id, name, stream, method, url, rest.split('/').next().unwrap_or(""), headers);
        }
        if let Some(file) = url.strip_prefix("apex-drop:") {
            return self.io_drop_request(id, stream, method, file, headers);
        }
        if let Some(ask) = url.strip_prefix("apex-clip-answer:") {
            let status = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("status")).and_then(|(_, v)| v.parse().ok()).unwrap_or(200);
            let ask = ask.parse().unwrap_or(0);
            if let Some(c) = self.conns.get_mut(&id) {
                c.streams.insert(stream, IoStream::ClipAnswer { ask, status, body: Vec::new() });
            }
            return;
        }
        if let Some(want) = url.strip_prefix("apex-clip:") {
            return self.clip_request(id, name, stream, method, want);
        }
        if let Some(rest) = url.strip_prefix(crate::blobs::SCHEME) {
            return self.blob_request(id, name, stream, method, rest, headers);
        }
        if url.starts_with("http://") || url.starts_with("https://") {
            let bodyless = matches!(method, "GET" | "HEAD" | "DELETE" | "OPTIONS");
            if let Some(c) = self.conns.get_mut(&id) {
                c.streams.insert(stream, IoStream::Fetch { method: method.to_string(), url: url.to_string(), headers: headers.to_vec(), body: Vec::new(), started: bodyless, headed: false });
            }
            if bodyless {
                self.io_fetch(id, stream);
            }
            return;
        }
        // (a file's bytes are `apex-blob:`'s, and only)
        self.io_finish(id, stream, 501, format!("{method} {url}: not something this server does").into_bytes())
    }

    /// `PUT apex-drop:NAME` with `Key` and `Length`: a file dropped on
    /// another machine, for `~/.apex/drops/KEY/NAME` (`drops.rs`). Here
    /// already (the same key, name and length): a 200 with `Have` and its
    /// `Location`, the stream over, nothing to send. Else a 100 with the
    /// `Location` it will have, the body to follow; at its end, a 200
    /// once it is there whole, or why not.
    fn io_drop_request(&mut self, id: u64, stream: u32, method: &str, file: &str, headers: &[(String, String)]) {
        let header = |k: &str| headers.iter().find(|(h, _)| h.eq_ignore_ascii_case(k)).map(|(_, v)| v.as_str());
        if method != "PUT" {
            return self.io_finish(id, stream, 405, format!("{method} apex-drop:{file}: PUT").into_bytes());
        }
        let (Some(key), Some(len)) = (header("Key"), header("Length").and_then(|l| l.parse::<u64>().ok())) else {
            return self.io_finish(id, stream, 400, format!("apex-drop:{file}: a Key and a Length").into_bytes());
        };
        crate::drops::sweep_now_and_then();
        match crate::drops::Arrival::open(&crate::drops::dir(), key, file, len) {
            Ok(crate::drops::Arrival::Have(path)) => {
                self.send(id, ServerMsg::Io { stream, frame: IoFrame::Response { status: 200, headers: vec![("Location".into(), path.display().to_string()), ("Have".into(), "1".into())] } });
                self.send(id, ServerMsg::Io { stream, frame: IoFrame::End });
            }
            Ok(crate::drops::Arrival::Part(part)) => {
                let location = part.path().display().to_string();
                if let Some(c) = self.conns.get_mut(&id) {
                    c.streams.insert(stream, IoStream::Drop(part));
                }
                self.send(id, ServerMsg::Io { stream, frame: IoFrame::Response { status: 100, headers: vec![("Location".into(), location)] } });
            }
            Err(e) => self.io_finish(id, stream, 400, e.into_bytes()),
        }
    }

    /// `GET apex-clip:WANT` (`clip.rs`): the clipboard of the app that
    /// last sent a key to a terminal here, read for a program here --
    /// only just after that key (`clip::FRESH`), so that a program can
    /// read it when the user pastes (^V) and not behind their back. The
    /// app is asked; its answer goes to the asker as it comes. `PUT`:
    /// what the program puts there, for every app attached here.
    fn clip_request(&mut self, id: u64, name: &str, stream: u32, method: &str, want: &str) {
        if !crate::clip::valid_want(want) {
            return self.io_finish(id, stream, 400, format!("apex-clip:{want}: not a kind of content").into_bytes());
        }
        match method {
            "GET" => {
                let Some(s) = self.sessions.get(name) else { return };
                let sid = s.id;
                let ui = match s.last_key {
                    Some((ui, at)) if at.elapsed() <= crate::clip::FRESH && self.conns.contains_key(&ui) => ui,
                    _ if self.conns.values().any(|c| c.session == Some(sid) && c.kind == AttachmentKind::Ui) => {
                        return self.io_finish(id, stream, 403, b"it is read only just after a key in a terminal here (the session's own snarf buffer always: apex paste -snarf)".to_vec());
                    }
                    _ => return self.io_finish(id, stream, 503, b"no app is attached to read it from (the session's own snarf buffer is here: apex paste -snarf)".to_vec()),
                };
                let ask = self.next_clip_ask;
                self.next_clip_ask += 1;
                self.clip_asks.insert(ask, (id, stream));
                self.send(ui, ServerMsg::ClipboardAsk { id: ask, want: want.to_string() });
                let tx = self.tx.clone();
                thread::spawn(move || {
                    thread::sleep(crate::clip::ANSWER_WAIT);
                    let _ = tx.send(Event::ClipTimeout(ask));
                });
            }
            "PUT" => {
                if let Some(c) = self.conns.get_mut(&id) {
                    c.streams.insert(stream, IoStream::ClipPut { want: want.to_string(), body: Vec::new() });
                }
            }
            _ => self.io_finish(id, stream, 405, format!("{method} apex-clip:{want}: GET or PUT").into_bytes()),
        }
    }

    /// A program's `PUT apex-clip:WANT`, whole: on every app attached to
    /// the session, for its clipboard -- text as a terminal's OSC 52 puts
    /// it, the snarf buffer's too; an image as it is.
    fn clip_put(&mut self, id: u64, name: &str, stream: u32, want: String, body: Vec<u8>) {
        let Some(sid) = self.sessions.get(name).map(|s| s.id) else { return };
        let uis: Vec<u64> = self.conns.iter().filter(|(_, c)| c.session == Some(sid) && c.kind == AttachmentKind::Ui).map(|(k, _)| *k).collect();
        if want == "text" {
            let text = String::from_utf8_lossy(&body).into_owned();
            for ui in &uis {
                self.send(*ui, ServerMsg::Clipboard { text: text.clone() });
            }
            self.after(name, vec![Proposal::Snarf { text }]);
        } else {
            for ui in &uis {
                self.send(*ui, ServerMsg::ClipboardPut { want: want.clone(), bytes: body.clone() });
            }
        }
        self.io_finish(id, stream, 200, Vec::new());
    }

    /// `CONNECT host:port`: a thread connects and reads; the daemon
    /// writes what the client sends through the socket it is handed.
    fn io_connect(&mut self, id: u64, stream: u32, target: &str) {
        let target = target.trim_start_matches("tcp://").to_string();
        if let Some(c) = self.conns.get_mut(&id) {
            c.streams.insert(stream, IoStream::Tunnel { sock: None, pending: Vec::new(), headed: false });
        }
        let tx = self.tx.clone();
        let pacer = self.pacer(id);
        thread::spawn(move || {
            use std::io::Read;
            use std::net::ToSocketAddrs;
            let connect = || -> Result<std::net::TcpStream, String> {
                let addrs: Vec<_> = target.to_socket_addrs().map_err(|e| format!("{target}: {e}"))?.collect();
                let mut last = format!("{target}: no address");
                for a in addrs {
                    match std::net::TcpStream::connect_timeout(&a, std::time::Duration::from_secs(15)) {
                        Ok(s) => return Ok(s),
                        Err(e) => last = format!("{target}: {e}"),
                    }
                }
                Err(last)
            };
            let mut sock = match connect() {
                Ok(s) => s,
                Err(e) => {
                    let _ = tx.send(Event::Io(id, stream, IoUp::Fail(e)));
                    return;
                }
            };
            let Ok(ours) = sock.try_clone() else {
                let _ = tx.send(Event::Io(id, stream, IoUp::Fail(format!("{target}: cannot share the socket"))));
                return;
            };
            if tx.send(Event::Io(id, stream, IoUp::Connected(ours))).is_err() {
                return;
            }
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                match sock.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        // (no room: nothing more is read, and the far
                        // end waits as it would on a slow reader)
                        if !pacer.pieces(&buf[..n], &mut |p| tx.send(Event::Io(id, stream, IoUp::Paced(p))).is_ok()) {
                            return;
                        }
                    }
                }
            }
            let _ = tx.send(Event::Io(id, stream, IoUp::End));
        });
    }

    /// An `http(s)://` request, complete: a thread fetches it with the
    /// host's network and streams the response back.
    fn io_fetch(&mut self, id: u64, stream: u32) {
        let Some(IoStream::Fetch { method, url, headers, body, .. }) = self.conns.get(&id).and_then(|c| c.streams.get(&stream)) else { return };
        let (method, url, headers, body) = (method.clone(), url.clone(), headers.clone(), body.clone());
        let tx = self.tx.clone();
        let pacer = self.pacer(id);
        thread::spawn(move || {
            let r = (|| -> Result<(), String> {
                use std::io::Read;
                let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
                let mut b = ureq::http::Request::builder().method(method.as_str()).uri(&url);
                for (k, v) in &headers {
                    if !k.eq_ignore_ascii_case("host") && !k.eq_ignore_ascii_case("content-length") {
                        b = b.header(k.as_str(), v.as_str());
                    }
                }
                let req = b.body(body).map_err(|e| format!("{url}: {e}"))?;
                let mut resp = agent.run(req).map_err(|e| format!("{url}: {e}"))?;
                let status = resp.status().as_u16();
                let hs: Vec<(String, String)> = resp.headers().iter().map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string())).collect();
                if tx.send(Event::Io(id, stream, IoUp::Head { status, headers: hs })).is_err() {
                    return Ok(());
                }
                let mut r = resp.body_mut().as_reader();
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    match r.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            if !pacer.pieces(&buf[..n], &mut |p| tx.send(Event::Io(id, stream, IoUp::Paced(p))).is_ok()) {
                                return Ok(());
                            }
                        }
                        Err(e) => return Err(format!("{url}: {e}")),
                    }
                }
                Ok(())
            })();
            let _ = tx.send(Event::Io(id, stream, match r {
                Ok(()) => IoUp::End,
                Err(e) => IoUp::Fail(e),
            }));
        });
    }

    /// What a stream's thread reports, forwarded on the plane while the
    /// stream is still open.
    fn io_up(&mut self, id: u64, stream: u32, up: IoUp) {
        let Some(st) = self.conns.get_mut(&id).and_then(|c| c.streams.get_mut(&stream)) else { return };
        match up {
            IoUp::Connected(mut s) => {
                if let IoStream::Tunnel { sock, pending, headed } = st {
                    use std::io::Write;
                    let _ = s.write_all(pending);
                    pending.clear();
                    *sock = Some(s);
                    if !*headed {
                        *headed = true;
                        self.send(id, ServerMsg::Io { stream, frame: IoFrame::Response { status: 200, headers: Vec::new() } });
                    }
                }
            }
            IoUp::Head { status, headers } => {
                if let IoStream::Fetch { headed, .. } = st {
                    *headed = true;
                }
                self.send(id, ServerMsg::Io { stream, frame: IoFrame::Response { status, headers } });
            }
            IoUp::Data(bytes) => self.send(id, ServerMsg::Io { stream, frame: IoFrame::Body(bytes) }),
            IoUp::Paced(bytes) => {
                if let Some(c) = self.conns.get(&id) {
                    let _ = c.out.send(ServerMsg::Io { stream, frame: IoFrame::Body(bytes) });
                }
            }
            IoUp::End => {
                self.send(id, ServerMsg::Io { stream, frame: IoFrame::End });
                if let Some(c) = self.conns.get_mut(&id) {
                    c.streams.remove(&stream);
                }
            }
            IoUp::Fail(reason) => {
                let headed = matches!(st, IoStream::Tunnel { headed: true, .. } | IoStream::Fetch { headed: true, .. });
                if let Some(c) = self.conns.get_mut(&id) {
                    c.streams.remove(&stream);
                }
                if headed {
                    self.send(id, ServerMsg::Io { stream, frame: IoFrame::Reset { reason } });
                } else {
                    self.io_finish(id, stream, 502, reason.into_bytes());
                }
            }
        }
    }

    /// A stream is over from our side: what it held goes.
    /// A request for a page tool `tool` serves: a stream opened on its
    /// connection with the request, the two halves relayed to each other.
    #[allow(clippy::too_many_arguments)]
    fn io_relay(&mut self, id: u64, name: &str, stream: u32, method: &str, url: &str, tool: &str, headers: &[(String, String)]) {
        let Some(s) = self.sessions.get(name) else { return };
        let sid = s.id;
        let found = self.conns.iter().find(|(_, c)| c.session == Some(sid) && c.attachment.is_some_and(|a| s.view.state.meta.attachments.get(&a).is_some_and(|x| x.name == tool))).map(|(cid, _)| *cid);
        let Some(to) = found else {
            // not there: started, if a rule says how, the request waiting
            let start = s.view.state.meta.rules.values().find(|r| matches!(&r.rule.action, apex_core::RuleAction::Tool(t) if t == tool) && r.rule.start.is_some()).and_then(|r| r.rule.start.clone());
            return match start {
                Some(cmd) => self.hold(name, tool, &cmd, Held::Stream { conn: id, stream, method: method.to_string(), url: url.to_string(), headers: headers.to_vec() }),
                None => self.io_finish(id, stream, 503, format!("{url}: no tool {tool} attached").into_bytes()),
            };
        };
        self.relay_to(id, stream, to, method, url, headers);
    }

    /// Relay stream `stream` of connection `id` (a request for a page a
    /// tool serves) to tool connection `to`, on a stream opened there.
    fn relay_to(&mut self, id: u64, stream: u32, to: u64, method: &str, url: &str, headers: &[(String, String)]) {
        let theirs = self.next_relay;
        self.next_relay = self.next_relay.wrapping_add(1).max(RELAYED);
        if let Some(c) = self.conns.get_mut(&id) {
            c.streams.insert(stream, IoStream::Relay { conn: to, stream: theirs });
        }
        if let Some(c) = self.conns.get_mut(&to) {
            c.streams.insert(theirs, IoStream::Relay { conn: id, stream });
        }
        self.send(to, ServerMsg::Io { stream: theirs, frame: IoFrame::Request { method: method.to_string(), url: url.to_string(), headers: headers.to_vec() } });
    }

    fn io_drop(&mut self, name: &str, st: IoStream) {
        match st {
            // the other half hears the stream is gone
            IoStream::Relay { conn, stream } => {
                if self.conns.get_mut(&conn).and_then(|c| c.streams.remove(&stream)).is_some() {
                    self.send(conn, ServerMsg::Io { stream, frame: IoFrame::Reset { reason: "the other end went".into() } });
                }
            }
            IoStream::BlobWatch { path } => self.unwatch_unused(name, &path),
            IoStream::Tunnel { sock: Some(s), .. } => {
                let _ = s.shutdown(std::net::Shutdown::Both);
            }
            _ => {}
        }
    }

    /// `METHOD apex-blob:REST` (`blobs`): a file's version, chunks, a
    /// patch, a file written. Answered on a thread, the host's store
    /// being disk and hashing: at once, or once a body it has is whole.
    /// A watched file's versions come as it changes (`file_changed`).
    fn blob_request(&mut self, id: u64, name: &str, stream: u32, method: &str, rest: &str, headers: &[(String, String)]) {
        let ask = match crate::blobs::Ask::of(method, rest, headers) {
            Ok(a) => a,
            Err(e) => return self.io_finish(id, stream, 400, e.into_bytes()),
        };
        if self.blobs.is_none() {
            return self.io_finish(id, stream, 503, b"the host has no store of files' bytes".to_vec());
        }
        if let crate::blobs::Ask::File { path, watch: true, .. } = &ask {
            if let Some(s) = self.sessions.get_mut(name) {
                s.server.subscribe(&s.view, path);
            }
            if let Some(c) = self.conns.get_mut(&id) {
                c.streams.insert(stream, IoStream::BlobWatch { path: path.clone() });
            }
            // (its first version, and the stream stays)
            let (tx, store) = (self.tx.clone(), self.blobs.clone().expect("here"));
            thread::spawn(move || {
                crate::blobs::answer(&store, &ask, &[], &mut |status, headers| drop(tx.send(Event::Io(id, stream, IoUp::Head { status, headers }))), &mut |b| drop(tx.send(Event::Io(id, stream, IoUp::Data(b)))));
            });
            return;
        }
        let now = !ask.has_body();
        if let Some(c) = self.conns.get_mut(&id) {
            c.streams.insert(stream, IoStream::Blob { ask, body: Vec::new(), started: now });
        }
        if now {
            self.blob_answer(id, stream);
        }
    }

    /// An `apex-blob:` stream answered, on a thread, and ended.
    fn blob_answer(&mut self, id: u64, stream: u32) {
        let Some(IoStream::Blob { ask, body, .. }) = self.conns.get_mut(&id).and_then(|c| c.streams.get_mut(&stream)) else { return };
        let (ask, body) = (ask.clone(), std::mem::take(body));
        let (tx, Some(store)) = (self.tx.clone(), self.blobs.clone()) else { return };
        let pacer = self.pacer(id);
        thread::spawn(move || {
            // each piece of the answer as the link has room for it: a
            // patch is one record however big, and goes as many frames
            // (`Records` puts it together). With the connection gone
            // the rest is dropped
            let mut there = true;
            let mut data = |b: Vec<u8>| there = there && pacer.pieces(&b, &mut |p| tx.send(Event::Io(id, stream, IoUp::Paced(p))).is_ok());
            crate::blobs::answer(&store, &ask, &body, &mut |status, headers| drop(tx.send(Event::Io(id, stream, IoUp::Head { status, headers }))), &mut data);
            let _ = tx.send(Event::Io(id, stream, IoUp::End));
        });
    }

    /// Answer a stream and end it: a status, a body, the end.
    fn io_finish(&mut self, id: u64, stream: u32, status: u16, body: Vec<u8>) {
        self.send(id, ServerMsg::Io { stream, frame: IoFrame::Response { status, headers: Vec::new() } });
        if !body.is_empty() {
            self.send(id, ServerMsg::Io { stream, frame: IoFrame::Body(body) });
        }
        self.send(id, ServerMsg::Io { stream, frame: IoFrame::End });
    }

    /// A subscribed file changed, and is `said` now: so to every watch
    /// stream on it, in every connection of the session.
    fn file_changed(&mut self, sid: u64, path: &Path, said: &apex_blob::wire::Said) {
        let watchers: Vec<(u64, u32)> = self
            .conns
            .iter()
            .filter(|(_, c)| c.session == Some(sid))
            .flat_map(|(id, c)| c.streams.iter().filter(|(_, st)| matches!(st, IoStream::BlobWatch { path: p } if p == path)).map(|(sn, _)| (*id, *sn)))
            .collect();
        for (id, stream) in watchers {
            self.io_up(id, stream, IoUp::Data(said.encode()));
        }
    }

    /// Stop watching `path` for the session unless a stream somewhere
    /// still wants it.
    fn unwatch_unused(&mut self, name: &str, path: &Path) {
        let Some(s) = self.sessions.get_mut(name) else { return };
        let sid = s.id;
        let wanted = self.conns.values().any(|c| c.session == Some(sid) && c.streams.values().any(|st| matches!(st, IoStream::BlobWatch { path: p } if p == path)));
        if !wanted {
            s.server.unsubscribe(&s.view, path);
        }
    }

    /// A connection went: its streams with it.
    fn drop_streams(&mut self, id: u64, name: &str) {
        let streams: Vec<IoStream> = self.conns.get_mut(&id).map(|c| std::mem::take(&mut c.streams).into_values().collect()).unwrap_or_default();
        for st in streams {
            self.io_drop(name, st);
        }
    }

    /// The leader's answer to something in flight.
    fn answered(&mut self, pid: u64, result: Result<Option<WindowId>, String>) {
        match self.pending.remove(&pid) {
            Some(Pending::Tool { conn, id }) => self.send(conn, ServerMsg::Applied { id, result }),
            Some(Pending::Plumb { session, plumb, asker }) => {
                let Some(name) = self.name_of(session) else { return };
                let s = self.sessions.get_mut(&name).unwrap();
                let step = s.server.plumb_next(&s.view, plumb, result.map(|_| ()));
                self.drive(&name, plumb, step, asker);
            }
            None => {}
        }
    }

    /// A tool's answer to a plumb handed to it: taken, or declined.
    fn tool_answered(&mut self, tid: u64, outcome: Result<(), String>) {
        let Some((sid, plumb, asker)) = self.tool_plumbs.remove(&tid) else { return };
        let Some(name) = self.name_of(sid) else { return };
        let s = self.sessions.get_mut(&name).unwrap();
        let step = s.server.plumb_next(&s.view, plumb, outcome);
        self.drive(&name, plumb, step, asker);
    }

    /// Hand a plumb to tool connection `cid`, its answer awaited `wait`.
    fn ask_tool(&mut self, cid: u64, sid: u64, plumb: u64, asker: u64, request: Request, wait: std::time::Duration) {
        let tid = self.next_tool_plumb;
        self.next_tool_plumb += 1;
        self.tool_plumbs.insert(tid, (sid, plumb, asker));
        self.send(cid, ServerMsg::Ask { id: tid, request });
        let tx = self.tx.clone();
        thread::spawn(move || {
            thread::sleep(wait);
            let _ = tx.send(Event::PlumbTimeout(tid));
        });
    }

    /// `h` waits for tool `tool` of session `name`, which is started with
    /// `cmd` unless it is being started already; it has `START_WAIT` to
    /// attach.
    fn hold(&mut self, name: &str, tool: &str, cmd: &str, h: Held) {
        let Some(s) = self.sessions.get_mut(name) else { return };
        let sid = s.id;
        let waiting = self.held.entry((sid, tool.to_string())).or_default();
        let first = waiting.is_empty();
        waiting.push(h);
        if !first {
            return;
        }
        s.server.start_tool(&s.view, tool, cmd);
        let (tx, tool) = (self.tx.clone(), tool.to_string());
        thread::spawn(move || {
            thread::sleep(START_WAIT);
            let _ = tx.send(Event::StartTimeout(sid, tool));
        });
    }

    /// A tool started for what waited on it never attached: the plumbs
    /// walk on, the page's requests fail.
    fn start_failed(&mut self, sid: u64, tool: &str) {
        let Some(waiting) = self.held.remove(&(sid, tool.to_string())) else { return };
        let Some(name) = self.name_of(sid) else { return };
        for h in waiting {
            match h {
                Held::Plumb { plumb, asker, .. } => {
                    let s = self.sessions.get_mut(&name).unwrap();
                    let step = s.server.plumb_failed(&s.view, plumb, format!("tool {tool} did not start"));
                    self.drive(&name, plumb, step, asker);
                }
                Held::Stream { conn, stream, url, .. } => self.io_finish(conn, stream, 503, format!("{url}: tool {tool} did not start").into_bytes()),
            }
        }
    }

    /// A client's question to a window's owner is over: answered, or not
    /// in time; the client hears which.
    fn ask_over(&mut self, aid: u64, answer: Option<Answer>) {
        if let Some((cid, asked)) = self.asks.remove(&aid) {
            if self.conns.contains_key(&cid) {
                self.send(cid, ServerMsg::Answered { id: asked, answer });
            }
        }
    }

    /// A tool that never answered: the walk goes on, but a word apex
    /// knows will not fall through to its own meaning after this.
    fn tool_failed(&mut self, tid: u64, why: String) {
        let Some((sid, plumb, asker)) = self.tool_plumbs.remove(&tid) else { return };
        let Some(name) = self.name_of(sid) else { return };
        let s = self.sessions.get_mut(&name).unwrap();
        let step = s.server.plumb_failed(&s.view, plumb, why);
        self.drive(&name, plumb, step, asker);
    }

    /// Carry out one step of a plumb walk, and whatever follows from it.
    fn drive(&mut self, name: &str, plumb: u64, step: PlumbStep, asker: u64) {
        let Some(s) = self.sessions.get_mut(name) else { return };
        let sid = s.id;
        match step {
            PlumbStep::Done(props) => {
                self.after(name, props);
                self.plumbed(asker, true, String::new());
            }
            PlumbStep::Refused { props, why } => {
                self.after(name, props);
                self.plumbed(asker, false, why);
            }
            PlumbStep::Trace(lines) => self.send(asker, ServerMsg::PlumbTrace { lines }),
            PlumbStep::Ask(proposal) => {
                let pid = self.next_pending;
                self.next_pending += 1;
                self.pending.insert(pid, Pending::Plumb { session: sid, plumb, asker });
                self.propose(name, pid, proposal);
            }
            PlumbStep::AskTool { tool, rule, ctx, verb, text, dir, groups, at, sel, swept, word } => {
                // the tool attached under that name, in this session: the
                // rule's own attachment when it is that tool (one of several
                // of a name, each with rules on windows of its own -- a
                // preview's page), else any
                let named = |a: AttachmentId| s.view.state.meta.attachments.get(&a).is_some_and(|x| x.name == tool);
                let owner = s.view.state.meta.rules.get(&rule).map(|r| r.attachment).filter(|&a| named(a));
                let found = self.conns.iter().find(|(_, c)| c.session == Some(sid) && owner.is_some() && c.attachment == owner).or_else(|| self.conns.iter().find(|(_, c)| c.session == Some(sid) && c.attachment.is_some_and(named))).map(|(id, _)| *id);
                // B3 is a search and wants to be quick; a verb is work the
                // user asked for by name, and a tool may do it (an agent, a
                // formatter) before it answers
                let wait = if verb == apex_core::plumb::PLUMB { B3_ANSWER } else { VERB_ANSWER };
                let start = s.view.state.meta.rules.get(&rule).and_then(|r| r.rule.start.clone());
                let request = Request::Plumb { rule, ctx, verb, text, dir, groups, at, sel, swept, word };
                match (found, start) {
                    (Some(cid), _) => self.ask_tool(cid, sid, plumb, asker, request, wait),
                    // not there, and the rule says how to start it: started,
                    // the plumb waiting for it (Plan 9's `plumb client`)
                    (None, Some(cmd)) => self.hold(name, &tool, &cmd, Held::Plumb { plumb, asker, request, wait }),
                    (None, None) => {
                        let step = s.server.plumb_failed(&s.view, plumb, format!("no tool {tool} attached"));
                        self.drive(name, plumb, step, asker);
                    }
                }
            }
        }
    }

    /// A plumb asked over the wire (`apex plumb`, a UI's B3) is over:
    /// whoever asked hears how it went. A verb the server started itself
    /// (asker 0) has nobody to tell.
    fn plumbed(&mut self, asker: u64, ok: bool, why: String) {
        if asker != 0 && self.conns.contains_key(&asker) {
            self.send(asker, ServerMsg::Plumbed { ok, why });
        }
    }

    /// Verb execs the server found while polling: each starts a walk.
    fn start_verbs(&mut self, name: &str) {
        let Some(s) = self.sessions.get_mut(name) else { return };
        let starts = s.server.take_plumb_starts();
        for req in starts {
            let s = self.sessions.get_mut(name).unwrap();
            let (pid, step) = s.server.plumb_start(&s.view, req);
            self.drive(name, pid, step, 0);
        }
    }

    /// Forward new entries to every connection of the session, and the
    /// server's proposals to its leader.
    /// (see `editor_command`)
    fn after(&mut self, name: &str, props: Vec<Proposal>) {
        let Some(s) = self.sessions.get_mut(name) else { return };
        // the processes' record: a program that named itself, an
        // adoption ended (the rest went in as they happened)
        s.server.flush_procs(&mut s.log);
        let mut props = props;
        s.server.close_orphan_terms(&mut s.log, &s.view);
        s.server.sync_watches(&s.view);
        let _ = s.view.catch_up(&s.log);
        // the daemon leads: its own proposals apply here and now
        if s.leader.is_none() {
            loop {
                for p in std::mem::take(&mut props) {
                    if let Err(e) = proposal::apply(&mut s.view, &mut s.log, p) {
                        eprintln!("apexd: {name}: proposal: {e}");
                    }
                }
                // places to go whose windows are not open: open them, land
                for loc in s.view.take_gotos() {
                    let col = s.view.state.layout.cols.first().map(|c| c.id);
                    let dir = PathBuf::from(&loc.name).parent().map(|d| d.to_path_buf()).unwrap_or_default();
                    if let Some(col) = col {
                        // a URL is a web window; anything else a file
                        let p = if apex_core::is_url(&loc.name) { Ok(Proposal::open_url(col, &loc.name)) } else { s.server.open_file(col, None, &dir, &loc.name, None) };
                        if let Ok(p) = p {
                            let _ = proposal::apply(&mut s.view, &mut s.log, p);
                            let _ = s.view.land(&mut s.log, &loc);
                        }
                    }
                }
                // what the daemon just did may have handed the server more
                props = s.server.poll_execs(&mut s.log, &s.view);
                s.server.close_orphan_terms(&mut s.log, &s.view);
                let _ = s.view.catch_up(&s.log);
                // and the notifications follow the statuses as they now are
                s.server.status_flags(&mut s.log, &mut s.view);
                if props.is_empty() {
                    break;
                }
            }
        } else {
            // the notifications follow the statuses as the leader left them
            s.server.status_flags(&mut s.log, &mut s.view);
        }
        let verbs = !s.server.peek_plumb_starts().is_empty();
        // the metalog first: it announces shards before their entries
        let mut shards: Vec<Shard> = s.log.shards().collect();
        shards.sort_by_key(|sh| *sh != Shard::Meta);
        let sid = s.id;
        let members: Vec<u64> = self.conns.iter().filter(|(_, c)| c.session == Some(sid)).map(|(id, _)| *id).collect();
        for id in members {
            let c = self.conns.get_mut(&id).unwrap();
            for &shard in &shards {
                let from = c.sent.get(&shard).copied().unwrap_or(0);
                let new = s.log.since(shard, from);
                if !new.is_empty() {
                    let entries = new.to_vec();
                    c.sent.insert(shard, entries.last().unwrap().seq);
                    let _ = c.out.send(ServerMsg::Entries { shard, entries });
                }
            }
        }
        // entries everyone has (every connection shipped past them, both
        // replicas past them) are forgotten: a log grows with what is
        // outstanding, not with time
        let s = self.sessions.get_mut(name).unwrap();
        for &shard in &shards {
            let mut low = s.log.last_seq(shard);
            low = low.min(s.view.state.applied(shard)).min(s.server.node.state.applied(shard));
            for id in self.conns.iter().filter(|(_, c)| c.session == Some(sid)).map(|(id, _)| *id) {
                let sent = self.conns.get(&id).and_then(|c| c.sent.get(&shard).copied()).unwrap_or(0);
                low = low.min(sent);
            }
            s.log.compact(shard, low);
        }
        if let Some(leader) = s.leader {
            for p in props {
                self.send(leader, ServerMsg::Propose { id: 0, proposal: p });
            }
        }
        if verbs {
            self.start_verbs(name);
        }
        // what Load read: sessions of their own
        let loads = self.sessions.get_mut(name).map(|s| s.server.take_loads()).unwrap_or_default();
        for d in loads {
            self.load(name, d);
        }
    }

    /// `Load` in session `from`: a session made from dump `d`, with an
    /// identity of its own and its label (made unique: `label-2`), which
    /// the UI leading `from` goes to.
    fn load(&mut self, from: &str, mut d: apex_core::dump::Dump) {
        d.id = apex_core::log::new_session_id();
        let base = if d.label.is_empty() { "loaded".to_string() } else { d.label.clone() };
        d.label = base.clone();
        let mut n = 2;
        while self.resolve(&d.label).is_some() {
            d.label = format!("{base}-{n}");
            n += 1;
        }
        let p = match self.restore_session(&d) {
            Ok(()) => Proposal::Switch { session: d.id.clone(), window: None },
            Err(e) => Proposal::Errors { dir: None, text: format!("Load: {e}\n") },
        };
        self.after(from, vec![p]);
    }
}

/// A daemon's hold on its socket path: an exclusive `flock` on
/// `PATH.lock` beside it, held for the daemon's life, so that of two
/// daemons started on one path only one gets past `take`; and, once
/// bound, the socket's dev and inode, so that the daemon removes the
/// path on its way out only while it still names its own socket.
struct Claim {
    path: PathBuf,
    lock_path: PathBuf,
    // closed (and so unlocked) only when the claim goes; close-on-exec,
    // so no shell the daemon starts keeps it
    lock: std::fs::File,
    bound: Option<(u64, u64)>,
}

impl Claim {
    /// Take `path` for a daemon: an error (`AddrInUse`) when one is
    /// already serving it, whether it holds the lock or (an apex from
    /// before the lock) only answers on the socket. A socket file nobody
    /// answers on is stale and goes.
    fn take(path: &Path) -> io::Result<Claim> {
        use std::os::unix::fs::MetadataExt;
        use std::os::unix::io::AsRawFd;
        let busy = || io::Error::new(io::ErrorKind::AddrInUse, format!("a daemon is already serving {}", path.display()));
        let mut name = path.as_os_str().to_owned();
        name.push(".lock");
        let lock_path = PathBuf::from(name);
        let lock = loop {
            let f = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&lock_path)?;
            // SAFETY: flock on a descriptor we own.
            if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
                let e = io::Error::last_os_error();
                return Err(if e.raw_os_error() == Some(libc::EWOULDBLOCK) { busy() } else { e });
            }
            // a daemon on its way out unlinks the lock file it held: the
            // one we locked must still be the one the path names
            let (held, named) = (f.metadata()?, std::fs::metadata(&lock_path));
            if named.is_ok_and(|n| (n.dev(), n.ino()) == (held.dev(), held.ino())) {
                break f;
            }
        };
        match UnixStream::connect(path) {
            Ok(_) => return Err(busy()),
            Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => std::fs::remove_file(path)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        Ok(Claim { path: path.to_path_buf(), lock_path, lock, bound: None })
    }

    fn bind(&mut self) -> io::Result<UnixListener> {
        use std::os::unix::fs::MetadataExt;
        let listener = UnixListener::bind(&self.path)?;
        let m = std::fs::symlink_metadata(&self.path)?;
        self.bound = Some((m.dev(), m.ino()));
        Ok(listener)
    }

    /// Remove the socket path if it is still the one we bound, and the
    /// lock file (still locked, see `take`), then let go of the lock.
    fn release(self) {
        use std::os::unix::fs::MetadataExt;
        if let (Some(id), Ok(m)) = (self.bound, std::fs::symlink_metadata(&self.path)) {
            if (m.dev(), m.ino()) == id {
                let _ = std::fs::remove_file(&self.path);
            }
        }
        let _ = std::fs::remove_file(&self.lock_path);
        drop(self.lock);
    }
}

/// The daemon's log (`log_path`), open to be appended to.
fn daemon_log(socket: &Path) -> Option<std::fs::File> {
    std::fs::OpenOptions::new().create(true).append(true).open(log_path(socket)?).ok()
}

/// What `$EDITOR` is in a session: one word, since `$EDITOR file` at a
/// zsh or rc prompt is not split into words (only sh and bash do that,
/// and git runs it under `sh -c`). So it is `apex-editor`, a link to the
/// binary beside it that the CLI recognises by its name and runs as
/// `apex editor`; the daemon makes the link when it is missing and the
/// directory allows. Failing that, `PATH/apex editor`, which still
/// works under `sh -c`.
fn editor_command() -> Option<String> {
    let exe = crate::self_exe()?;
    let two_words = format!("{} editor", exe.display());
    Some(link_beside("apex-editor").unwrap_or(two_words))
}

/// A link of this name to the binary, beside it, made when it is
/// missing and the directory allows: the CLI knows what to be by its
/// name (`apex-editor`, `xdg-open`). None for a test binary (its
/// directory is left alone) or when the link cannot be made.
fn link_beside(name: &str) -> Option<String> {
    let exe = crate::self_exe()?;
    if exe.file_name().and_then(|n| n.to_str()) != Some("apex") {
        return None;
    }
    let link = exe.with_file_name(name);
    if !link.exists() {
        #[cfg(unix)]
        let _ = std::os::unix::fs::symlink("apex", &link);
    }
    link.exists().then(|| link.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ui_leads_when_it_means_to_or_takes_the_lead_from_nobody() {
        // it means to: whoever leads
        assert!(takes_lead(true, Some("desk"), "laptop"));
        assert!(takes_lead(true, None, ""));
        // it does not: only where nobody leads, or it does itself (the
        // attachment it left behind on a link that dropped)
        assert!(takes_lead(false, None, "laptop"));
        assert!(takes_lead(false, Some("laptop"), "laptop"));
        assert!(!takes_lead(false, Some("desk"), "laptop"));
        // a client with no name is nobody's twin, another's with none too
        assert!(!takes_lead(false, Some(""), ""));
        assert!(!takes_lead(false, Some("desk"), ""));
    }

    #[test]
    fn a_daemon_that_did_not_start_names_its_log_and_its_last_word() {
        let log = Path::new("/tmp/apex-me/apexd.log");
        assert_eq!(did_not_start(Some(log), ""), "the daemon did not start (its log is /tmp/apex-me/apexd.log)");
        // what it wrote on the way down: the last line of it
        let said = did_not_start(Some(log), "starting\napex: /tmp/apex-me/main.sock: in use by another daemon\n\n");
        assert_eq!(said, "the daemon did not start: apex: /tmp/apex-me/main.sock: in use by another daemon (its log is /tmp/apex-me/apexd.log)");
        assert_eq!(log_path(Path::new("/tmp/apex-me/main.sock")).as_deref(), Some(log));
    }
}
