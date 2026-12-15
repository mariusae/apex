//! The apex server: everything with an effect on the world. It hosts
//! terminals (pinned term shards), reads and writes files, runs external
//! commands and pipes, and performs the execs that name it as handler.
//!
//! The server never writes a shard it does not lead: everything it wants
//! done to buffers, windows or the layout is a [`Proposal`] for the leader.
//! In-process the client applies proposals at once ([`proposal::apply`]);
//! over a socket ([`daemon`], [`remote`]) they travel as messages.

/// This apex's build id (see `build.rs`): a daemon says its own first
/// thing on every connection, and a client of another build stops there.
pub const BUILD_ID: &str = env!("APEX_BUILD_ID");

pub mod agent;
pub mod blobs;
pub mod clip;
pub mod daemon;
pub mod drops;
pub mod files;
pub mod persist;
pub mod find;
pub mod outline;
pub mod pace;
pub mod plane;
pub mod proposal;
pub mod pty;
pub mod proto;
pub mod providers;
pub mod remote;
pub mod resume;
pub mod settle;
pub mod shellmarks;
pub mod term;
pub mod term_loop;
pub mod watch;

use std::collections::{BTreeSet, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};

use apex_core::state::ExecStatus;
use apex_core::plumb::{expand, Bindings};
use apex_core::*;

pub use proposal::{FaceBody, Proposal, Read};
pub use term::{TermEvent, TermHost, TermKey};
pub use proto::Script;

/// Something that happened off the main thread and needs the server's
/// attention on it.
pub enum ServerEvent {
    Term(TermId, TermEvent),
    /// A shell command finished: `(ctx, exec seq, stdout, stderr, what to do
    /// with stdout)`, its name as shown in the top row, and how it ended
    /// (acme's wait message: empty for a clean exit).
    Shell { ctx: ExecCtx, exec: Option<Seq>, out: String, err: String, mode: ShellMode, name: String, exit: String, pid: Option<u32> },
    /// A shell command started, as `pid`: the session's record of it
    /// (`MetaOp::ProcStart`). Sent before its `Shell`, on the same channel.
    ProcStarted { pid: u32, name: String, cmd: String, dir: String, ctx: ExecCtx, kind: ProcKind, out: ProcOut },
    /// A command an Edit program ran ended, as `status` (acme's wait
    /// message). Sent after its `ProcStarted`, before the program's `Edit`.
    ProcEnded { pid: u32, status: String },
    /// An Edit program with file or shell commands finished (`run_edit`).
    Edit(Box<EditRun>),
    /// A watched directory reported this path.
    File(PathBuf),
    /// A file that changed, read once it was whole (`follow`).
    Settled(Box<settle::Settled>),
    /// Time to look again without being told (`Server::rescan`).
    Rescan,
}

/// How often the files and directories behind windows are looked at
/// again, whatever the watcher says: a file system that tells nothing of
/// its own changes (EdenFS, under Sapling: a checkout changes the files
/// under the mount, and inotify hears none of it), a directory made or
/// made anew after it was watched, an event lost.
const RESCAN: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Clone, Debug)]
pub enum ShellMode {
    /// Output goes to `dir`'s errors window.
    Errors { dir: Option<String> },
    /// What it prints is what was asked for: its standard output goes
    /// to `dir`'s output window, an entry there under `title` (the
    /// command as it was run), and what it complains of to the errors
    /// window still.
    Output { dir: Option<String>, title: String },
    /// Output replaces a range of a buffer (`|cmd`, `<cmd`).
    Replace { dir: Option<String>, buffer: BufferId, version: Version, q0: usize, q1: usize },
}

/// An Edit program the server ran (`Server::run_edit`), as it ended.
pub struct EditRun {
    ctx: ExecCtx,
    exec: Seq,
    window: FaceRef,
    buffer: BufferId,
    /// The body's version the program ran over.
    version: Version,
    /// Where its errors go.
    dir: String,
    /// The program, as it was run: what its printing is the answer to.
    program: String,
    outcome: Result<apex_edit::Outcome, String>,
    /// The interpreter, with the last pattern the program left.
    edit: apex_edit::Edit,
    /// The files it wrote, with their contents' hashes.
    written: Vec<(PathBuf, String)>,
    /// The hash of the window's own file as the program last read or
    /// wrote it.
    own_hash: Option<String>,
    /// `w` refused once to write the window's file over what was there:
    /// the file, and what that was (`Server::put_warned`).
    refused: Option<(String, Option<String>)>,
}

/// The world as an Edit program run by the server reaches it: commands
/// run as B2 runs them (rc, acme's environment, in the window's
/// directory, the session's processes while they run), names relative to
/// the window's directory.
struct EditHost {
    ctx: ExecCtx,
    dir: PathBuf,
    env: Vec<(String, String)>,
    /// The buffer's file, absolute.
    own: Option<String>,
    modified: bool,
    /// What the buffer was made from, for `w` to its file: one changed
    /// under it is not written over unasked, as `Put` has it (acme's
    /// putfile refuses, then writes the next time).
    basis: files::Basis,
    known: std::sync::Arc<std::sync::Mutex<files::Known>>,
    tx: UnboundedSender<ServerEvent>,
    running: std::sync::Arc<std::sync::Mutex<Vec<Running>>>,
    written: Vec<(PathBuf, String)>,
    own_hash: Option<String>,
    refused: Option<(String, Option<String>)>,
}

impl apex_edit::Host for EditHost {
    fn path(&self, name: &str) -> String {
        resolve(&self.dir, name).to_string_lossy().to_string()
    }

    fn modified(&self) -> bool {
        self.modified
    }

    fn run(&mut self, cmd: &str, input: Option<String>) -> apex_edit::Result<apex_edit::Ran> {
        let name = command_name(cmd);
        let (tx, n, c, d, ctx) = (self.tx.clone(), name.clone(), cmd.to_string(), self.dir.display().to_string(), self.ctx);
        let started: Box<dyn FnOnce(u32) + Send> = Box::new(move |pid| {
            let _ = tx.unbounded_send(ServerEvent::ProcStarted { pid, name: n, cmd: c, dir: d, ctx, kind: ProcKind::Command, out: ProcOut::Errors { dir: None } });
        });
        let (out, err, exit, name, pid) = shell_in_started(&name, self.ctx, cmd, &self.dir, input, Some(self.running.clone()), &self.env, Some(started));
        if let Some(pid) = pid {
            let _ = self.tx.unbounded_send(ServerEvent::ProcEnded { pid, status: exit.clone() });
        }
        let mut errors = err;
        if !exit.is_empty() {
            errors.push_str(&format!("{name}: exit {exit}\n"));
        }
        Ok(apex_edit::Ran { out, errors })
    }

    fn read(&mut self, path: &str) -> apex_edit::Result<String> {
        if Path::new(path).is_dir() {
            return Err(apex_edit::Error::new(format!("{path} is a directory")));
        }
        let bytes = std::fs::read(path).map_err(|e| apex_edit::Error::new(format!("can't open {path}: {e}")))?;
        let (text, utf8) = files::decode(bytes);
        let mut known = self.known.lock().unwrap_or_else(|e| e.into_inner());
        if self.own.as_deref() == Some(path) {
            // the buffer is this text now, and `w` is over what was read
            let hash = Text::new(&text).content_hash();
            known.read(Path::new(path), utf8);
            self.basis = files::Basis { hash: Some(hash.clone()), seen: true, lossy: !utf8, ..Default::default() };
            self.own_hash = Some(hash);
        } else if !utf8 {
            // another file's text, into this one: said, and no more
            known.note(Path::new(path));
        }
        Ok(text)
    }

    fn write(&mut self, path: &str, text: &str) -> apex_edit::Result<()> {
        let own = self.own.as_deref() == Some(path);
        let hash = Text::new(text).content_hash();
        if own {
            if let Err(r) = files::may_write(path, &files::at(Path::new(path), false), &self.basis, &hash) {
                if let Some(was) = r.warned {
                    self.refused = Some((path.to_string(), was));
                }
                return Err(apex_edit::Error::new(r.text));
            }
        }
        files::write(Path::new(path), text.as_bytes()).map_err(|e| apex_edit::Error::new(format!("{path}: {e}")))?;
        self.written.push((PathBuf::from(path), hash.clone()));
        if own {
            self.known.lock().unwrap_or_else(|e| e.into_inner()).wrote(Path::new(path));
            self.refused = None;
            self.basis = files::Basis { hash: Some(hash.clone()), seen: true, ..Default::default() };
            self.own_hash = Some(hash);
        }
        Ok(())
    }
}

/// A command the server started and has not seen finish: `Kill name`
/// ends every one whose first word is `name`, as acme's does.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Running {
    pub pid: u32,
    /// As the top row and `Kill` know it: the command's first word.
    pub name: String,
    /// The whole command line, as the shell got it.
    pub cmd: String,
    pub dir: String,
    /// Where it was started from.
    pub ctx: ExecCtx,
    /// Seconds since the epoch.
    pub started: u64,
    /// Not started by us: a program that announced itself (`Named`),
    /// ended by its pid rather than a group, gone with its connection.
    #[serde(default)]
    pub adopted: bool,
    /// A script of the session's (`profile`, `attach`): what it starts in
    /// the background and that announces itself is adopted as its own.
    #[serde(default)]
    pub script: bool,
}

/// The server. `node` is its replica as the `SERVER` attachment: it leads
/// the pinned terminal shards and nothing else. Reads of the rest of the
/// session go through a `view` the caller supplies (in-process, the
/// client's own node; in the daemon, a follower kept up to date).
/// The files Preview converts with no setting saying more: the default
/// Preview rule's (`install_default_rules`). One for another a setting
/// names (`Preview.EXT`) is Preview's to add.
pub const PREVIEWED: &str = "md|markdown|html?|svg";

/// A rule's word for what Preview shows: a body of one of those types.
fn previewed() -> Vec<(String, String)> {
    vec![(apex_core::meta::TYPE.to_string(), PREVIEWED.to_string())]
}

pub struct Server {
    pub node: Node,
    terms: HashMap<TermId, TermHost>,
    tx: UnboundedSender<ServerEvent>,
    term_tx: UnboundedSender<(TermId, TermEvent)>,
    /// What every shell and command gets in its environment beyond acme's
    /// own: the session (`apexsession`) and the socket, so `apex` in a
    /// terminal works on the session it is in.
    pub env: Vec<(String, String)>,
    /// The colours the UI draws terminals in (`ClientConfig`), for the
    /// programs that ask (OSC 10, 11, 4): acme's light ones until a UI
    /// says otherwise, the latest UI's after.
    pub term_colors: crate::proto::TermColors,
    /// The environment the profile was given, in full: what its own has
    /// changed by its end is applied to the session's (`import_env`).
    profile_base: Option<Vec<(String, String)>>,
    /// Execs already performed, so a scan does not repeat them.
    performed: BTreeSet<(ExecCtx, Seq)>,
    /// Execs to perform without asking the rules: a word a tool had
    /// claimed and then declined, which now means what apex means by it.
    plain: BTreeSet<(ExecCtx, Seq)>,
    pub cwd: PathBuf,
    next_term: u64,
    /// Terminals whose window has been seen: once it goes, so do they.
    windowed: BTreeSet<TermId>,
    /// Terminals proposed but not started: the shell starts once the
    /// window is there, so `$winid` can be in its environment.
    pending_terms: HashMap<TermId, PendingTerm>,
    /// Tools to start once the window each is for is there, waiting: its
    /// name, its command, and since when.
    pending_tools: Vec<(String, String, Instant)>,
    /// Texts programs in terminals put on the clipboard (OSC 52), for
    /// the daemon to pass to the UIs.
    clips: Vec<String>,
    /// Goes up whenever a terminal's program resume record changes: the
    /// daemon writes the session down again then, though its log has not
    /// moved (`Daemon::save`).
    pub resume_gen: u64,
    watches: watch::Watches,
    /// Buffers `Put` has refused once, each with the file it was for and
    /// what was there then (its text's hash; none, the file gone): the
    /// same Put over the same thing writes (acme: the second Put writes),
    /// and one over anything else is refused anew.
    put_warned: HashMap<BufferId, (String, Option<String>)>,
    /// What reading the files told that their buffers do not say: which
    /// were there, and which are not the text shown for them (`files`).
    known: std::sync::Arc<std::sync::Mutex<files::Known>>,
    /// Why the exec being performed failed, though what it did do is to
    /// be applied (`Putall`, with some files written and some not).
    failed: Option<String>,
    /// The Edit interpreter for the programs run here, which keeps the
    /// last pattern across them.
    edit: apex_edit::Edit,
    running: std::sync::Arc<std::sync::Mutex<Vec<Running>>>,
    /// The session's record of its processes, to go into the metalog
    /// (`flush_procs`): what started, was renamed, or ended.
    procs: Vec<MetaOp>,
    /// Plumb walks in progress, by id.
    plumbs: HashMap<u64, Plumb>,
    next_plumb: u64,
    /// Verb execs seen by `poll_execs`, for the host to start.
    plumb_starts: Vec<PlumbReq>,
    /// Files clients subscribed to (`Watch`), beyond the buffers' own.
    subscribed: BTreeSet<PathBuf>,
    /// Each file behind a window (or subscribed) as `rescan` last found
    /// it: when it was changed, and how long it was. A file with none
    /// has not been looked at since it was read.
    stamps: HashMap<PathBuf, Option<(Option<std::time::SystemTime>, u64)>>,
    /// Subscribed files that changed, and what they are now, for the
    /// host to report.
    changed: Vec<(PathBuf, apex_blob::wire::Said)>,
    /// The files that changed and are waited for to be whole, each on a
    /// thread of its own, which stops when its entry here goes (`follow`).
    following: HashMap<PathBuf, std::sync::Arc<()>>,
    /// Dumps `Load` read, for the daemon to make sessions of.
    loads: Vec<apex_core::dump::Dump>,
    /// The windows whose status asks for the user (done, blocked,
    /// error), in which state, as `status_flags` last saw them; none
    /// before it first looked.
    asking: Option<HashMap<WindowId, apex_core::status::State>>,
    /// The host's store of files' bytes (`blobs`, DESIGN.md "Bytes"):
    /// what a buffer of a file that is not text holds is a version
    /// here. The daemon's own; a server in a test's or an app's process
    /// has one of its own (`here_store`) unless it is given one.
    pub blobs: std::sync::Arc<apex_blob::Store>,
}

/// A store for a server none was given: this process's, in its temp
/// directory.
pub fn here_store() -> std::sync::Arc<apex_blob::Store> {
    static STORE: std::sync::OnceLock<std::sync::Arc<apex_blob::Store>> = std::sync::OnceLock::new();
    STORE
        .get_or_init(|| {
            let root = std::env::temp_dir().join(format!("apex-here-blobs-{}", std::process::id()));
            std::sync::Arc::new(apex_blob::Store::open(root, 8 << 30).expect("a store of files' bytes"))
        })
        .clone()
}

/// The longest text a Put merges with a file that changed (and whose
/// base is kept for it, `Server::keep_base`).
const MERGED_MOST: usize = 16 << 20;

/// The version of a file's bytes, as a buffer holds it: its id in
/// hex, and its length.
pub fn bytes_of(store: &apex_blob::Store, path: &Path) -> Result<apex_core::buffer::Bytes, String> {
    match blobs::version(store, path) {
        apex_blob::wire::Said::Version { id, manifest } => Ok(apex_core::buffer::Bytes { id: id.hex(), len: manifest.len() }),
        apex_blob::wire::Said::Gone(why) => Err(why),
    }
}

/// The hits in what command `m` of terminal `h` printed, to where it
/// ended or, running still, has come.
fn command_hits(h: &term::TermHost, m: &apex_core::PromptMark) -> Option<apex_core::hits::TermHits> {
    let from = m.output?;
    let to = match m.end {
        Some(e) => e.checked_sub(1)?,
        None => u64::from(u32::MAX),
    };
    if to < from {
        return None;
    }
    apex_core::hits::TermHits::of(m.seq, &h.text((0, from), (h.cols, to)))
}

/// Terminal `id` has the current hit list, at `term` of it.
fn term_hits_in(view: &Node, id: TermId, term: Option<(u64, u32)>) -> Option<Proposal> {
    let w = view.state.windows.values().find(|w| w.body == Body::Term(id))?.id;
    Some(Proposal::Hits { hits: apex_core::hits::Current { at: w.into(), term } })
}

impl Server {
    /// A server over `log`; returns the receiver the host must drain into
    /// [`Server::pump`].
    pub fn new(log: &Log) -> (Server, UnboundedReceiver<ServerEvent>) {
        let (tx, rx) = unbounded();
        let (term_tx, mut term_rx) = unbounded::<(TermId, TermEvent)>();
        // forward terminal events into the one server channel
        {
            let tx = tx.clone();
            std::thread::spawn(move || {
                use futures::StreamExt;
                futures::executor::block_on(async move {
                    while let Some((id, ev)) = term_rx.next().await {
                        if tx.unbounded_send(ServerEvent::Term(id, ev)).is_err() {
                            break;
                        }
                    }
                });
            });
        }
        let mut node = Node::new(SERVER);
        node.catch_up(log).expect("fresh log");
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
        let watches = {
            let tx = tx.clone();
            watch::Watches::new(move |p| {
                let _ = tx.unbounded_send(ServerEvent::File(p));
            })
        };
        // and a look every so often regardless, until no one is listening
        {
            let tx = tx.clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(RESCAN);
                if tx.unbounded_send(ServerEvent::Rescan).is_err() {
                    break;
                }
            });
        }
        let server = Server {
            node,
            terms: HashMap::new(),
            tx,
            term_tx,
            env: Vec::new(),
            term_colors: crate::proto::TermColors::LIGHT,
            profile_base: None,
            performed: BTreeSet::new(),
            plain: BTreeSet::new(),
            cwd,
            next_term: 1,
            windowed: BTreeSet::new(),
            pending_terms: HashMap::new(),
            pending_tools: Vec::new(),
            clips: Vec::new(),
            resume_gen: 0,
            watches,
            put_warned: HashMap::new(),
            known: Default::default(),
            blobs: here_store(),
            failed: None,
            edit: apex_edit::Edit::new(),
            running: Default::default(),
            procs: Vec::new(),
            plumbs: HashMap::new(),
            next_plumb: 1,
            plumb_starts: Vec::new(),
            subscribed: BTreeSet::new(),
            stamps: HashMap::new(),
            changed: Vec::new(),
            following: HashMap::new(),
            loads: Vec::new(),
            asking: None,
        };
        (server, rx)
    }

    pub fn term(&self, id: TermId) -> Option<&TermHost> {
        self.terms.get(&id)
    }

    pub fn term_mut(&mut self, id: TermId) -> Option<&mut TermHost> {
        self.terms.get_mut(&id)
    }

    pub fn term_ids(&self) -> Vec<TermId> {
        self.terms.keys().copied().collect()
    }

    /// Directory a window works in: its file's directory, or the cwd.
    pub fn dir_of(&self, leader: &Node, ctx: ExecCtx) -> PathBuf {
        if let Some(w) = ctx.at() {
            if let Some(win) = leader.pane(w) {
                if let Body::Term(t) = win.body {
                    if let Some(h) = self.terms.get(&t) {
                        return h.dir.clone();
                    }
                }
                if win.body == Body::Page(apex_core::Source::Url) {
                    return self.cwd.clone(); // a page has no directory here
                }
            }
            let name = leader.where_of(w);
            let p = Path::new(&name);
            // a path with its slash is a directory, and the window's own:
            // a directory's, an errors window's, and a scratch window's
            // at one (win's shell, a tool's pane), whatever its kind
            if (name.ends_with('/') || matches!(leader.kind_of(w), WinKind::Dir | WinKind::Errors | WinKind::Output)) && p.is_dir() {
                return p.to_path_buf();
            }
            if let Some(parent) = p.parent() {
                if parent.is_dir() {
                    return parent.to_path_buf();
                }
            }
        }
        self.cwd.clone()
    }

    // ---- files -------------------------------------------------------------

    /// Read a file or directory listing; returns (display name, text) --
    /// a directory's name with its slash.
    pub fn read_path(&self, path: &Path) -> std::io::Result<(String, String)> {
        let meta = std::fs::metadata(path)?;
        if meta.is_dir() {
            let mut entries: Vec<String> = std::fs::read_dir(path)?
                .filter_map(|e| e.ok())
                .map(|e| {
                    let mut n = e.file_name().to_string_lossy().to_string();
                    if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                        n.push('/');
                    }
                    n
                })
                .collect();
            entries.sort();
            let mut d = path.to_string_lossy().to_string();
            if !d.ends_with('/') {
                d.push('/');
            }
            // (one name a line: `listing::names`'s form, an empty
            // directory's nothing)
            Ok((d, apex_core::listing::names(&entries.join("\n"))))
        } else {
            let (text, utf8) = files::decode(std::fs::read(path)?);
            self.known().read(path, utf8);
            Ok((path.to_string_lossy().to_string(), text))
        }
    }

    fn known(&self) -> std::sync::MutexGuard<'_, files::Known> {
        self.known.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// What reading files gave to say (one that is not UTF-8), for the
    /// errors windows.
    fn take_notes(&mut self) -> Vec<Proposal> {
        std::mem::take(&mut self.known().notes).into_iter().map(|(dir, text)| Proposal::Errors { dir: Some(dir), text }).collect()
    }

    /// Propose a window of `col` on a file (or a directory listing). The
    /// leader reuses a window already showing it.
    pub fn open_file(&self, col: ColumnId, from: Option<WindowId>, dir: &Path, name: &str, select_line: Option<usize>) -> Result<Proposal, String> {
        let path = resolve(dir, name);
        // a file that is not text: its buffer holds its bytes, a version
        // in the store, and the client draws them as what they are
        if path.is_file() && files::head(&path).is_ok_and(|h| files::is_media(&path, &h)) {
            let bytes = bytes_of(&self.blobs, &path)?;
            let hash = bytes.id.clone();
            return Ok(Proposal::OpenWindow { col, from, name: path.to_string_lossy().to_string(), kind: WinKind::File, text: Text::default(), hash, select_line, bytes: Some(bytes) });
        }
        let (display, text) = self.read_path(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        if path.is_file() {
            self.keep_base(&text);
        }
        // (a large one of its chunks, kept to be fetched: `Text::new`)
        let text = Text::new(&text);
        let hash = text.content_hash();
        let kind = if path.is_dir() { WinKind::Dir } else { WinKind::File };
        Ok(Proposal::OpenWindow { col, from, name: display, kind, text, hash, select_line, bytes: None })
    }

    fn put(&mut self, view: &Node, w: FaceRef, arg: Option<&str>) -> Result<Vec<Proposal>, String> {
        let b = view.state.pane(w).map_err(|e| e.to_string())?.body_buffer().ok_or("Put: not a text window")?;
        let buf = view.state.buffer(b).map_err(|e| e.to_string())?;
        let (buf_name, text, version) = (buf.name.clone(), buf.text.to_string(), buf.version);
        // a scratch window (errors, a preview, a transcript) or a
        // directory has no file to be written to, unless one is named
        let bytes = buf.bytes.clone();
        // bytes with changes made on them that are not in them: only a
        // client that can make them (a PDF's marks) can say
        // what is to be written. It is asked to, and puts them then
        if bytes.is_some() && !buf.made.is_empty() {
            return Ok(vec![Proposal::ClientDo { verb: "pdfput".into(), args: w.window.0.to_string() }]);
        }
        if arg.is_none() && (buf.scratch || buf.kind != WinKind::File) {
            return Err("Put: no file name".into());
        }
        let dir = self.dir_of(view, w.ctx());
        // a name given (or renamed to) may be relative: it is resolved
        // where the window is, and the buffer takes the absolute name
        let name = match arg {
            Some(a) => resolve(&dir, a).to_string_lossy().to_string(),
            None if !buf_name.is_empty() && !buf_name.starts_with('/') => resolve(&dir, &buf_name).to_string_lossy().to_string(),
            // text of no name yet is put under its label, where it
            // lives: `untitled` in ./foo/ is ./foo/untitled (a file
            // already there is not written over unasked: `may_write`)
            None if buf_name.is_empty() => match view.label_of(w).filter(|_| view.unnamed_of(w)) {
                Some(l) => resolve(&dir, l.trim()).to_string_lossy().to_string(),
                None => String::new(),
            },
            None => buf_name.clone(),
        };
        if name.is_empty() || name.ends_with('/') {
            return Err("Put: no file name".into());
        }
        let renamed = name != buf_name;
        let (disk_hash, stale) = (buf.clean_hash.clone(), buf.stale());
        // acme's trimspaces: autoindent is the leading cause of blanks at
        // the ends of lines, so Put in an autoindent window writes the
        // text without them, and the buffer loses them too, as an undo
        // step of its own
        let autoindent = view.state.window(w.window).map(|x| x.autoindent).unwrap_or(false);
        // (bytes are written as they are: the version, from the store)
        let (data, hash, runs) = match &bytes {
            Some(b) => {
                let id = apex_blob::Hash::parse(&b.id).ok_or("Put: not a version")?;
                let data = self.blobs.read(&id).ok_or_else(|| format!("Put: {name}: not all of its bytes are here"))?;
                (data, b.id.clone(), Vec::new())
            }
            None => {
                let (text, runs) = if autoindent { apex_core::text::trim_trailing_blanks(&text) } else { (text, Vec::new()) };
                let hash = Text::new(&text).content_hash();
                (text.into_bytes(), hash, runs)
            }
        };
        // the file as it is this moment, not as the watcher last said: a
        // change it has yet to tell of is not written over unasked, and a
        // warning is for what was there when it was given
        let target = PathBuf::from(&name);
        let (seen, lossy) = {
            let known = self.known();
            (known.seen.contains(&target) || self.watches.written.contains_key(&target), known.lossy.contains(&target))
        };
        let warned = self.put_warned.get(&b).filter(|(n, _)| *n == name).map(|(_, was)| was.clone());
        let basis = files::Basis { hash: disk_hash, stale, seen, lossy, renamed, warned };
        let at = files::at(&target, bytes.is_some());
        // a text over a file that changed since it was read: what was
        // changed there and here, apart, are both kept -- the file and
        // the buffer are the merge -- and nothing is asked, since
        // nothing is lost. Changed in the same place, it is asked of
        // as ever (`may_write`): once, then the Put writes over it
        if let (None, false, false, files::At::Holds { hash: theirs, utf8: true }) = (&bytes, renamed, basis.lossy, &at) {
            if basis.hash.as_ref().is_some_and(|base| base != theirs) && *theirs != hash {
                if let Some((there, merged)) = self.merged(basis.hash.as_deref().expect("some"), std::str::from_utf8(&data).unwrap_or_default(), &target, theirs) {
                    files::write(&target, merged.as_bytes()).map_err(|e| format!("{name}: {e}"))?;
                    let read = Read::text(merged.as_str());
                    let hash = read.id().to_string();
                    self.put_warned.remove(&b);
                    self.known().wrote(&target);
                    self.keep_base(&merged);
                    self.watches.written.insert(target, hash.clone());
                    let Read::Text { text: merged, .. } = read else { unreachable!() };
                    let dir = Path::new(&name).parent().map(|d| d.to_string_lossy().to_string());
                    return Ok(vec![
                        Proposal::Merged { buffer: b, version, theirs: Read::text(there.as_str()), merged, hash },
                        Proposal::Errors { dir, text: format!("{name}: changed on disk since it was read: put with what was changed there (Undo: the file as it was there)\n") },
                    ]);
                }
            }
        }
        if let Err(r) = files::may_write(&name, &at, &basis, &hash) {
            if let Some(was) = r.warned {
                self.put_warned.insert(b, (name, was));
            }
            return Err(r.text);
        }
        files::write(&target, &data).map_err(|e| format!("{name}: {e}"))?;
        if bytes.is_none() {
            self.keep_base(std::str::from_utf8(&data).unwrap_or_default());
        }
        self.put_warned.remove(&b);
        self.known().wrote(&target);
        self.watches.written.insert(target, hash.clone());
        let mut out = Vec::new();
        if renamed {
            out.push(Proposal::SetPath { window: w, path: name });
        }
        out.push(if runs.is_empty() { Proposal::Clean { buffer: b, version, hash: Some(hash) } } else { Proposal::PutTrimmed { buffer: b, version, runs, hash } });
        Ok(out)
    }

    fn get(&self, view: &Node, w: FaceRef) -> Result<Proposal, String> {
        let b = view.state.pane(w).map_err(|e| e.to_string())?.body_buffer().ok_or("Get: not a text window")?;
        let buf = view.state.buffer(b).map_err(|e| e.to_string())?;
        // the file as it is, whatever was held
        let read = self.read_as(buf, Path::new(&buf.name)).map_err(|e| format!("{}: {e}", buf.name))?;
        Ok(Proposal::Reread { buffer: b, version: None, read })
    }

    /// The text a file was read as or written with, kept in the store
    /// under its hash (a text's hash is the id of the version its bytes
    /// are): what a buffer was made from (`Buffer::clean_hash`), there
    /// for a Put over a changed file to merge with, and held while a
    /// buffer names it (`Daemon::pin`). Not one too large to merge.
    fn keep_base(&self, text: &str) {
        if text.len() <= MERGED_MOST {
            let _ = self.blobs.add(text.as_bytes());
        }
    }

    /// `ours`, made from the text hashing to `base`, merged with the
    /// file at `path` as it is now (hashing to `theirs`): the file's
    /// text and the merge. None when what it was made from is no
    /// longer kept, the file is another again, or both changed the same
    /// lines (`merge::merge3`).
    fn merged(&self, base: &str, ours: &str, path: &Path, theirs: &str) -> Option<(String, String)> {
        let base = String::from_utf8(self.blobs.read(&apex_blob::Hash::parse(base)?)?).ok()?;
        let (there, utf8) = files::decode(std::fs::read(path).ok()?);
        if !utf8 || there.len() > MERGED_MOST || ours.len() > MERGED_MOST || Text::new(&there).content_hash() != theirs {
            return None;
        }
        let merged = apex_core::merge::merge3(&base, ours, &there)?;
        Some((there, merged))
    }

    /// The file at `path` read as `buf` holds one: the version of its
    /// bytes, now in the store, or its text (a directory's, its names).
    fn read_as(&self, buf: &apex_core::buffer::Buffer, path: &Path) -> std::io::Result<Read> {
        if buf.bytes.is_some() {
            // (said as the reading of it would: gone is gone)
            std::fs::metadata(path)?;
            return bytes_of(&self.blobs, path).map(Read::Bytes).map_err(std::io::Error::other);
        }
        // (a file's buffer is not to take a directory's names, should
        // one now be where the file was)
        if buf.kind == WinKind::File && path.is_dir() {
            return Err(std::io::Error::other("a directory now"));
        }
        let (_, text) = self.read_path(path)?;
        if buf.kind == WinKind::File {
            self.keep_base(&text);
        }
        Ok(Read::text(text.as_str()))
    }

    // ---- terminals ------------------------------------------------------------

    /// Start a shell in a new pinned terminal shard; propose its window.
    /// A terminal window in `col`: the user's shell, or `cmd` run by it
    /// (acme's `win cmd`), named `dir/-host` or `dir/-cmd`.
    /// `shell`: the session's `Newterm.shell` setting, if any.
    /// `scrollback`: the `Newterm.scrollback` setting, lines of history.
    pub fn new_term(&mut self, log: &mut Log, col: ColumnId, dir: &Path, cmd: Option<&str>, shell: Option<&str>, scrollback: usize) -> Result<Proposal, String> {
        let id = TermId(self.next_term);
        self.next_term += 1;
        self.node.create_shard(log, Shard::Term(id)).map_err(|e| e.to_string())?;
        self.node
            .append(log, Shard::Term(id), Op::Term(TermOp::Create { cols: 80, rows: 24 }))
            .map_err(|e| e.to_string())?;
        // the shell starts once the window is there (`spawn_pending`),
        // with the window's id in its environment as acme's win has
        self.pending_terms.insert(id, PendingTerm { dir: dir.to_path_buf(), cmd: cmd.map(String::from), shell: shell.map(String::from), cols: 80, rows: 24, scrollback, prelude: Vec::new(), resume: None });
        // win's naming: the directory, and the host (`awd` keeps it so)
        // or the command as the label
        let label = cmd.map(command_name).filter(|n| !n.is_empty()).unwrap_or_else(term::sysname);
        let (dir, label) = term::place(None, None, dir, &label);
        Ok(Proposal::TermWindow { col, dir, label: Some(label), term: id })
    }

    /// A terminal for a window made again from a dump (`dump::Host`):
    /// the user's shell in `dir` (home, if it is gone), never the
    /// command it ran, its old output above it and a line saying it was
    /// restored. Its window is the loader's to make.
    pub fn restored_term(&mut self, log: &mut Log, dir: &str, history: &str, shell: Option<&str>, scrollback: usize, resume: Option<&apex_core::dump::DumpResume>) -> Option<TermId> {
        let id = TermId(self.next_term);
        self.next_term += 1;
        self.node.create_shard(log, Shard::Term(id)).ok()?;
        self.node.append(log, Shard::Term(id), Op::Term(TermOp::Create { cols: 80, rows: 24 })).ok()?;
        let dir = Some(PathBuf::from(term::expand_tilde(dir.trim_end_matches('/')))).filter(|d| d.is_dir()).or_else(|| std::env::var_os("HOME").map(PathBuf::from)).unwrap_or_else(|| self.cwd.clone());
        self.pending_terms.insert(id, PendingTerm { dir, cmd: None, shell: shell.map(String::from), cols: 80, rows: 24, scrollback, prelude: term::restored_prelude(history), resume: resume.cloned() });
        Some(id)
    }

    /// A terminal in `dir` again, for one closed (a client's recently
    /// closed): the user's shell there (home, if the directory is gone),
    /// with nothing above it; and `resume`, the program the closed one
    /// said it is brought back by (OSC 7577), started in it as a restored
    /// terminal's is -- at its shell's first prompt (`resume_start`) --
    /// when the session's `Resume.programs` still names it. Never the
    /// command the closed one ran.
    pub fn term_again(&mut self, log: &mut Log, view: &Node, col: ColumnId, dir: &str, resume: Option<&apex_core::dump::DumpResume>) -> Result<Proposal, String> {
        let shell = view.state.meta.setting(SERVER, "Newterm.shell").map(String::from);
        let programs = view.state.meta.setting(SERVER, "Resume.programs").map(|s| s.to_string()).unwrap_or_else(|| resume::DEFAULT_PROGRAMS.to_string());
        let resume = resume.filter(|r| r.argv.first().is_some_and(|a| resume::allowed(&programs, a)));
        let id = TermId(self.next_term);
        self.next_term += 1;
        self.node.create_shard(log, Shard::Term(id)).map_err(|e| e.to_string())?;
        self.node.append(log, Shard::Term(id), Op::Term(TermOp::Create { cols: 80, rows: 24 })).map_err(|e| e.to_string())?;
        let dir = Some(PathBuf::from(term::expand_tilde(dir.trim_end_matches('/')))).filter(|d| d.is_dir()).or_else(|| std::env::var_os("HOME").map(PathBuf::from)).unwrap_or_else(|| self.cwd.clone());
        self.pending_terms.insert(id, PendingTerm { dir: dir.clone(), cmd: None, shell, cols: 80, rows: 24, scrollback: scrollback_setting(view), prelude: Vec::new(), resume: resume.cloned() });
        let (dir, label) = term::place(None, None, &dir, &term::sysname());
        Ok(Proposal::TermWindow { col, dir, label: Some(label), term: id })
    }

    /// `Win` run in `dir` (home, if it is gone), for a transcript closed
    /// there: the tool, as the command starts it, with the user's shell.
    pub fn win_again(&mut self, view: &Node, dir: &str) {
        let dir = Some(PathBuf::from(term::expand_tilde(dir.trim_end_matches('/')))).filter(|d| d.is_dir()).or_else(|| std::env::var_os("HOME").map(PathBuf::from)).unwrap_or_else(|| self.cwd.clone());
        let apex = self_exe().map(|e| e.display().to_string()).unwrap_or_else(|| "apex".into());
        let command = format!("{} tool win ", shell_quote(&apex));
        let env = self.command_env(view, ExecCtx::Top);
        let errdir = Some(dir.to_string_lossy().to_string());
        self.spawn_shell_as("Win".into(), ExecCtx::Top, None, command, dir, None, ShellMode::Errors { dir: errdir }, env);
    }

    /// A window of text closed and kept (`dump::Kept`, as JSON) to be
    /// made again in `col`: with its file as it is now, which the leader
    /// may be too far off to read. A tool's window is the tool's again
    /// when that can be -- none of its name is here, and it said how it
    /// is started, which it is once the window is there
    /// (`spawn_pending`). Else it is what it showed and nobody's: a tool
    /// that runs has let go of it, and would not know it.
    pub fn window_again(&mut self, view: &Node, col: ColumnId, window: &str) -> Result<Proposal, String> {
        use apex_core::dump::{Found, Host, Kept};
        use apex_core::meta;
        let mut k: Kept = serde_json::from_str(window).map_err(|e| format!("what was kept of the window cannot be read: {e}"))?;
        let mut found = Found::default();
        if let Some(file) = k.file().map(String::from) {
            let mut host = persist::Loader { server: self, shell: None, scrollback: 0 };
            match &k.buffer.bytes {
                Some(b) => {
                    found.bytes = host.bytes(&file);
                    found.held = host.has_bytes(&b.id);
                }
                None => found.text = host.read(&file).map(|(_, t)| t.into()),
            }
        }
        let said = k.window.said();
        let here = |tool: &str| view.state.meta.attachments.values().any(|a| a.name == tool);
        match (said.get(meta::TOOL).filter(|t| !here(t)), said.get(meta::START)) {
            (Some(tool), Some(cmd)) => self.pending_tools.push((tool.clone(), cmd.clone(), Instant::now())),
            _ => {
                for key in [meta::TOOL, meta::NOTE, meta::START] {
                    k.window.meta.remove(key);
                }
            }
        }
        Ok(Proposal::WindowAgain { col, window: serde_json::to_string(&k).map_err(|e| e.to_string())?, found })
    }

    /// Start the tools of the windows made again (`window_again`) that
    /// are there now, waiting. One not there in good time was not made.
    fn start_pending_tools(&mut self, view: &Node) {
        self.pending_tools.retain(|(_, _, at)| at.elapsed() < Duration::from_secs(30));
        let there = |(tool, cmd, _): &(String, String, Instant)| view.state.windows.keys().any(|&w| view.waiting_of(w) == Some(tool) && view.window_start(w) == Some(cmd));
        let (ready, rest) = std::mem::take(&mut self.pending_tools).into_iter().partition::<Vec<_>, _>(there);
        self.pending_tools = rest;
        for (tool, cmd, _) in ready {
            self.start_tool(view, &tool, &cmd);
        }
    }

    /// The session written down (`apex_core::dump`): its windows, its
    /// identity and label, its directory and settings.
    pub fn dump(&self, view: &Node) -> apex_core::dump::Dump {
        let mut d = apex_core::dump::dump(&view.state, &mut |t| self.term_history(t).map(|h| (h, self.term_resume(t))));
        d.id = view.state.meta.id.clone();
        d.label = view.state.meta.label.clone();
        d.cwd = self.cwd.display().to_string();
        d.settings = view.state.meta.settings.get(&SERVER).cloned().unwrap_or_default();
        d.saved = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|t| t.as_secs()).unwrap_or(0);
        d
    }

    /// The dumps `Load` read since the last call.
    pub fn take_loads(&mut self) -> Vec<apex_core::dump::Dump> {
        std::mem::take(&mut self.loads)
    }

    /// The program in terminal `t` to start again when the session is,
    /// for a dump: its record's command and directory (program resume).
    pub fn term_resume(&self, t: TermId) -> Option<apex_core::dump::DumpResume> {
        self.terms.get(&t)?.resume_said()
    }

    /// What terminal `t` has shown, as text, for a dump: its last
    /// `RESTORED_LINES` lines.
    pub fn term_history(&self, t: TermId) -> Option<String> {
        self.terms.get(&t).map(|h| h.history(RESTORED_LINES))
    }

    /// Start the shells of terminals whose windows have appeared, with
    /// `winid` set to the window's, as acme's win has it.
    pub fn spawn_pending(&mut self, log: &mut Log, view: &Node) {
        self.start_pending_tools(view);
        let ready: Vec<(TermId, WindowId)> = self
            .pending_terms
            .keys()
            .filter_map(|&t| view.state.windows.values().find(|w| w.body == Body::Term(t)).map(|w| (t, w.id)))
            .collect();
        for (id, w) in ready {
            let Some(p) = self.pending_terms.remove(&id) else { continue };
            let mut env = self.spawn_env();
            env.push(("winid".into(), w.0.to_string()));
            // its prompts marked, unless the session says not
            let marks = shellmarks::dir().filter(|_| shellmarks::on(view.state.meta.setting(SERVER, shellmarks::SETTING)));
            match TermHost::spawn(id, &p.dir, p.cols, p.rows, self.term_tx.clone(), &env, p.cmd.as_deref(), p.shell.as_deref(), p.scrollback, &p.prelude, marks.as_deref()) {
                Ok(mut host) => {
                    host.set_colors(&self.term_colors);
                    // restored with a program to resume: it is this
                    // terminal's record until the program reports (or
                    // goes), and it starts once the shell prompts -- or,
                    // a shell that marks no prompts, a moment after
                    if let Some(r) = p.resume {
                        host.resume = Some(resume::Record { pid: None, started: None, time: 0, argv: r.argv.clone(), cwd: r.cwd.clone() });
                        host.resume_pending = Some(r);
                        let tx = self.term_tx.clone();
                        std::thread::spawn(move || {
                            std::thread::sleep(RESUME_FALLBACK);
                            let _ = tx.unbounded_send((id, TermEvent::ResumeDue));
                        });
                    }
                    self.procs.push(MetaOp::ProcStart { pid: host.pid, name: host.name.clone(), cmd: host.cmd.clone(), dir: host.dir.display().to_string(), origin: ExecCtx::Window(w), kind: ProcKind::Term, out: ProcOut::None, started: host.started });
                    if (p.cols, p.rows) != (80, 24) {
                        let _ = self.node.append(log, Shard::Term(id), Op::Term(TermOp::Resize { cols: p.cols, rows: p.rows }));
                    }
                    // what it is to resume is its record from the start,
                    // and said as any record is (`TermOp::Resume`)
                    if host.resume.is_some() {
                        let _ = self.node.append(log, Shard::Term(id), Op::Term(TermOp::Resume { resume: host.resume_said() }));
                    }
                    self.terms.insert(id, host);
                    self.windowed.insert(id);
                }
                Err(e) => {
                    let _ = self.node.append(log, Shard::Term(id), Op::Term(TermOp::Exit { status: 1 }));
                    let _ = self.node.errors(log, None, &format!("Newterm: {e}\n"));
                }
            }
        }
        self.flush_procs(log);
    }

    /// What programs in terminals put on the clipboard (OSC 52) since
    /// the last call.
    pub fn take_clips(&mut self) -> Vec<String> {
        std::mem::take(&mut self.clips)
    }

    /// Publish what changed in a terminal's grid since it was last
    /// published: nothing when nothing did (a pty wakes often), the rows
    /// that differ otherwise, so the term shard grows with the output,
    /// not with the wakeups.
    pub fn publish_term(&mut self, log: &mut Log, id: TermId) {
        let Some(h) = self.terms.get_mut(&id) else { return };
        // back at the bottom: a size the window took meanwhile applies now
        if !h.scrolled_back() {
            if let Some((cols, rows)) = h.held_size.take() {
                if cols != h.cols || rows != h.rows {
                    h.resize(cols, rows);
                    let _ = self.node.append(log, Shard::Term(id), Op::Term(TermOp::Resize { cols, rows }));
                }
            }
        }
        let ops = h.changed_ops();
        for op in ops {
            let _ = self.node.append(log, Shard::Term(id), Op::Term(op));
        }
    }

    /// Keys go to the live screen: a terminal scrolled back comes back
    /// to the bottom first (its rows are republished by the next event).
    pub fn term_key(&mut self, log: &mut Log, id: TermId, key: &TermKey) {
        if let Some(h) = self.terms.get_mut(&id) {
            let scrolled = h.scroll_to_bottom();
            h.key(key);
            if scrolled {
                self.publish_term(log, id);
            }
        }
    }

    /// Type text into a terminal, as `Send` and B2 do: what is sent runs.
    pub fn term_type(&mut self, log: &mut Log, id: TermId, text: &str) {
        if let Some(h) = self.terms.get_mut(&id) {
            let scrolled = h.scroll_to_bottom();
            h.type_in(text);
            if scrolled {
                self.publish_term(log, id);
            }
        }
    }

    pub fn term_paste(&mut self, log: &mut Log, id: TermId, text: &str) {
        if let Some(h) = self.terms.get_mut(&id) {
            let scrolled = h.scroll_to_bottom();
            h.paste(text);
            if scrolled {
                self.publish_term(log, id);
            }
        }
    }

    /// A terminal selection's text (it may run into the scrollback only
    /// the server has), as a proposal that snarfs it.
    pub fn term_text(&self, id: TermId, p0: (u16, u64), p1: (u16, u64)) -> Option<Proposal> {
        let text = self.terms.get(&id)?.text(p0, p1);
        if text.is_empty() {
            return None;
        }
        Some(Proposal::Snarf { text })
    }

    /// An Edit program run over a terminal's text, window `w`'s
    /// (`TermHost::body`), here where its scrollback is: what it
    /// printed. A terminal is a buffer that refuses writes (DESIGN.md
    /// "Names"): every address works in it, and the commands that only
    /// read (`TERM_READS`); a program with any other in it is refused
    /// whole, before anything runs. Its dot is its end -- a terminal's
    /// selection is each client's, and with nothing selected the place
    /// one is at is the end -- and `=` names it `%N`.
    ///
    /// Its sections are its commands (`term_sections`), so `@34` is the
    /// thirty-fourth command run in it and `$@` the last. `dot` is a
    /// client's selection in it, as `(column, history line)` places.
    pub fn term_edit(&mut self, view: &Node, w: WindowId, program: &str, dot: Option<((u16, u64), (u16, u64))>) -> Result<String, String> {
        let Ok(Body::Term(t)) = view.state.window(w).map(|x| x.body) else { return Err(format!("%{}: not a terminal", w.0)) };
        let cmds = apex_edit::commands(program).map_err(|e| e.0)?;
        if cmds.iter().any(|c| !TERM_READS.contains(c)) {
            return Err(TERM_READ_ONLY.into());
        }
        let (text, sections) = self.term_sections(view, w).ok_or_else(|| format!("%{}: its terminal is not running here", w.0))?;
        let end = text.len();
        let dot = match (dot, self.terms.get(&t)) {
            (Some((p0, p1)), Some(h)) => {
                let at = h.body_places(&text, &[p0, p1]);
                (at[0].min(at[1]), at[0].max(at[1]))
            }
            _ => (end, end),
        };
        let name = view.name_of(w);
        let out = self.edit.run_over(&text, &sections, dot, Some(&name), program, &mut apex_edit::NoHost).map_err(|e| e.0)?;
        if !out.changes.is_empty() || !out.intents.is_empty() {
            return Err(TERM_READ_ONLY.into());
        }
        // what `k` marked: the host's to keep, by the rows it is on
        if let Some(h) = self.terms.get_mut(&t) {
            for m in &out.marks {
                match m.range {
                    Some((q0, q1)) => h.set_mark(&text, &m.name, q0, q1)?,
                    None => {
                        h.clear_mark(&m.name);
                    }
                }
            }
        }
        Ok(out.output_string())
    }

    /// `Addr` in a terminal, window `w`: the reference to `dot`, a
    /// client's selection there (the text's end with none), as `Edit
    /// =@` prints it -- after the selection is marked, where it is one
    /// that is exactly no command and no mark (`marks::wants_mark`, the
    /// rule a text's `Addr` has): under the next of the terminal's
    /// numbers, `m1`, `m2`. So the same selection asked of twice is one
    /// mark, and a click, which is a caret, is its command.
    pub fn term_addr(&mut self, view: &Node, w: WindowId, dot: Option<((u16, u64), (u16, u64))>) -> Result<String, String> {
        let Ok(Body::Term(t)) = view.state.window(w).map(|x| x.body) else { return Err(format!("%{}: not a terminal", w.0)) };
        let (text, sections) = self.term_sections(view, w).ok_or_else(|| format!("%{}: its terminal is not running here", w.0))?;
        if let (Some((p0, p1)), Some(h)) = (dot, self.terms.get_mut(&t)) {
            let at = h.body_places(&text, &[p0, p1]);
            let (q0, q1) = (at[0].min(at[1]), at[0].max(at[1]));
            if apex_core::marks::wants_mark(&sections, q0, q1) {
                let name = format!("m{}", h.minted + 1);
                // (refused, a terminal full of named marks: the range is said)
                let _ = h.set_mark(&text, &name, q0, q1);
            }
        }
        self.term_edit(view, w, "=@", dot)
    }

    /// The text of terminal window `w` (`TermHost::body`) and its
    /// sections: its outline -- its commands, as every reader of
    /// outlines has them (`apex_core::outline::of_marks`, the one place
    /// a mark becomes an entry) -- with each entry's history row taken
    /// to its place in the text, which only the host can do: the text
    /// joins rows that wrapped (`TermHost::body_offsets`). A command
    /// runs from its prompt's line to the next command's, or the text's
    /// end. With them, the terminal's marks that are still there
    /// (`TermHost::body_marks`). None when its terminal is not hosted
    /// here.
    pub fn term_sections(&self, view: &Node, w: WindowId) -> Option<(Vec<char>, apex_edit::Outline)> {
        let Ok(Body::Term(t)) = view.state.window(w).map(|x| x.body) else { return None };
        let h = self.terms.get(&t)?;
        let text: Vec<char> = h.body().chars().collect();
        // (the host's own marks: the rows are its history's as it is now)
        let mut items = apex_core::outline::of_marks(&h.marks);
        let starts = h.body_offsets(&text, &items.iter().map(|it| it.at as u64).collect::<Vec<_>>());
        for (it, at) in items.iter_mut().zip(starts) {
            it.at = at;
        }
        let sections = apex_core::outline::sections(&items, text.len()).named(view.name_of(w)).marked(h.body_marks(&text));
        Some((text, sections))
    }

    /// Terminal window `w` scrolled to show what `address` means in its
    /// text: the line it starts on at the top (a section: the command's
    /// prompt), unless that is on the screen already. What going to a
    /// place in a terminal does; nothing is selected, a terminal's
    /// selection being its client's.
    pub fn term_show(&mut self, view: &Node, w: WindowId, address: &str) -> Result<(), String> {
        let Ok(Body::Term(t)) = view.state.window(w).map(|x| x.body) else { return Err(format!("%{}: not a terminal", w.0)) };
        let (text, sections) = self.term_sections(view, w).ok_or_else(|| format!("%{}: its terminal is not running here", w.0))?;
        let end = text.len();
        let (q0, _) = apex_core::names::range(&text, &sections, (end, end), address)?;
        let line = text[..q0.min(end)].iter().filter(|c| **c == '\n').count();
        let Some(h) = self.terms.get_mut(&t) else { return Ok(()) };
        let row = h.row_of_line(line);
        let top = view.state.terms.get(&t).map(|x| x.top).unwrap_or(0);
        if row < top || row >= top + h.rows as u64 {
            h.scroll(row as isize - top as isize);
            // published as any change to it is, when the server next turns
            let _ = self.tx.unbounded_send(ServerEvent::Term(t, TermEvent::Wakeup));
        }
        Ok(())
    }

    /// Look in a terminal: `text` found in its screen and history from
    /// `from` (`TermHost::find`), the view moved onto it; where it is.
    /// B3 on a place at history line `row` of terminal `id`: the hits
    /// its command printed are the current list, at that one
    /// (`apex_core::hits`). Nothing where no command printed it.
    pub fn term_hit(&mut self, log: &mut Log, view: &Node, id: TermId, row: u64) -> Option<Proposal> {
        let h = self.terms.get(&id)?;
        let m = h.marks.iter().rev().find(|m| m.output.is_some_and(|o| o <= row))?;
        if m.end.is_some_and(|e| row >= e) {
            return None;
        }
        let hits = command_hits(h, m)?;
        // (which of them: as many as there are to the end of its row)
        let to_it = apex_core::hits::TermHits::of(m.seq, &h.text((0, m.output?), (h.cols, row)))?.places.len();
        let at = (hits.run, to_it as u32 - 1);
        if view.state.terms.get(&id).is_none_or(|t| t.hits.as_ref() != Some(&hits)) {
            let _ = self.node.append(log, Shard::Term(id), Op::Term(TermOp::Hits { hits: Some(hits) }));
        }
        term_hits_in(view, id, Some(at))
    }

    pub fn term_find(&mut self, log: &mut Log, id: TermId, text: &str, from: (u16, u64), reverse: bool) -> Option<((u16, u64), (u16, u64))> {
        let found = self.terms.get_mut(&id)?.find(text, from, reverse);
        if found.is_some() {
            self.publish_term(log, id);
        }
        found
    }

    pub fn term_resize(&mut self, log: &mut Log, id: TermId, cols: u16, rows: u16) {
        if let Some(p) = self.pending_terms.get_mut(&id) {
            // not started yet: it starts at this size
            (p.cols, p.rows) = (cols, rows);
            return;
        }
        if let Some(h) = self.terms.get_mut(&id) {
            if cols == h.cols && rows == h.rows {
                h.held_size = None;
                return;
            }
            if h.scrolled_back() {
                // read on: the size waits until the terminal is back at
                // the bottom (`publish_term` applies it then)
                h.held_size = Some((cols, rows));
                return;
            }
            h.held_size = None;
            h.resize(cols, rows);
            let _ = self.node.append(log, Shard::Term(id), Op::Term(TermOp::Resize { cols, rows }));
            self.publish_term(log, id);
        }
    }

    pub fn term_scroll(&mut self, log: &mut Log, id: TermId, delta: isize) {
        self.term_wheel(log, id, delta, None)
    }

    /// The terminal gained or lost the keyboard; a program that asked is
    /// told (`TermHost::focus`).
    pub fn term_focus(&mut self, id: TermId, on: bool) {
        if let Some(h) = self.terms.get(&id) {
            h.focus(on);
        }
    }

    /// `Clear`: the terminal's scrollback dropped; the screen stays.
    pub fn term_clear(&mut self, log: &mut Log, id: TermId) {
        if let Some(h) = self.terms.get_mut(&id) {
            h.clear_history();
            // the history the marks were in is gone with them
            if !h.marks.is_empty() {
                h.marks.clear();
                let _ = self.node.append(log, Shard::Term(id), Op::Term(TermOp::Marks { marks: Vec::new() }));
            }
            if self.node.state.terms.get(&id).is_some_and(|t| t.hits.is_some()) {
                let _ = self.node.append(log, Shard::Term(id), Op::Term(TermOp::Hits { hits: None }));
            }
            self.publish_term(log, id);
        }
    }

    /// The wheel at a cell: the program's when it asked for the mouse
    /// (or wants arrows on its alternate screen), else the scrollback.
    pub fn term_wheel(&mut self, log: &mut Log, id: TermId, delta: isize, at: Option<(u16, u16)>) {
        if let Some(h) = self.terms.get_mut(&id) {
            // the wheel at a cell, or the scrollbar (no cell)
            let theirs = match at {
                Some(_) => h.wheel(delta, at),
                None => h.page(delta),
            };
            if !theirs {
                h.scroll(delta);
            }
            self.publish_term(log, id);
        }
    }

    /// Kill a terminal (its window was deleted).
    pub fn close_term(&mut self, log: &mut Log, id: TermId) {
        // its window gone: the shell is hung up, and ends with it
        if let Some(h) = self.terms.remove(&id).filter(|h| !h.exited) {
            self.procs.push(MetaOp::ProcExit { pid: h.pid, status: "hangup".into(), ended: now_secs() });
            self.flush_procs(log);
        }
        let _ = self.node.delete_shard(log, Shard::Term(id));
    }

    /// Terminals kept in step with their windows: shells started for
    /// windows that have appeared (`spawn_pending`), terminals closed
    /// whose windows are gone. A terminal whose window has not appeared
    /// yet (the proposal is in flight) is left alone.
    /// A window's notification follows its status: raised when the
    /// status comes to ask for the user (done, blocked, error) -- in the
    /// name of whoever said it, so a tool's goes with the tool -- the
    /// layout left as it is (its handle, its strip's or its stash card
    /// says so wherever it is); raised already, no matter; lowered when the
    /// status no longer asks. Between, the user may take it, and the
    /// status stays. Another of the three is news again (blocked, then
    /// done); the same one with other words is not. Statuses that stood
    /// when the daemon came up are where they were: their flags too.
    pub fn status_flags(&mut self, log: &mut Log, view: &mut Node) {
        use apex_core::status::State;
        let now: HashMap<WindowId, (State, AttachmentId)> = view
            .state
            .windows
            .keys()
            .filter_map(|&w| view.window_status(w).filter(|s| matches!(s.state, State::Done | State::Blocked | State::Error)).map(|s| (w, (s.state, s.by))))
            .collect();
        let Some(was) = self.asking.replace(now.iter().map(|(w, (s, _))| (*w, *s)).collect()) else { return };
        for (&w, &(state, by)) in &now {
            if was.get(&w) != Some(&state) {
                let e = log.notify(by, w);
                let _ = view.state.apply(Shard::Meta, &e);
            }
        }
        for &w in was.keys().filter(|w| !now.contains_key(w)) {
            if view.window_notified(w) {
                let e = log.unnotify(w);
                let _ = view.state.apply(Shard::Meta, &e);
            }
        }
    }

    pub fn close_orphan_terms(&mut self, log: &mut Log, view: &Node) {
        self.spawn_pending(log, view);
        let live: BTreeSet<TermId> = view
            .state
            .windows
            .values()
            .filter_map(|w| match w.body {
                Body::Term(t) => Some(t),
                _ => None,
            })
            .collect();
        for t in self.term_ids() {
            if live.contains(&t) {
                self.windowed.insert(t);
            } else if self.windowed.remove(&t) {
                self.close_term(log, t);
            }
        }
    }

    // ---- events and execs -------------------------------------------------------

    /// Handle one event from the receiver returned by [`Server::new`].
    /// Terminal output goes straight to the term shard; shell results
    /// become proposals.
    pub fn pump(&mut self, log: &mut Log, view: &Node, ev: ServerEvent) -> Vec<Proposal> {
        let mut props = Vec::new();
        // a client's colours are the terminal's: it answers a program
        // asking (OSC 4, 10, 11) from them, and resolves its cells
        // against them
        let colors = self.term_colors;
        for h in self.terms.values_mut() {
            h.set_colors(&colors);
        }
        match ev {
            ServerEvent::File(path) => props.extend(self.file_changed(view, &path)),
            ServerEvent::Settled(s) => props.extend(self.settled(view, *s)),
            ServerEvent::Rescan => props.extend(self.rescan(view)),
            ServerEvent::Term(id, ev) => {
                let Some(h) = self.terms.get_mut(&id) else { return props };
                let was = h.window_place();
                let mut status_changed = false;
                match ev {
                    // the screen changed; the publish below carries it
                    TermEvent::Wakeup | TermEvent::Bell => {}
                    // a program saying how to resume it (OSC 7577)
                    TermEvent::Resume(body) => {
                        let programs = view.state.meta.setting(SERVER, "Resume.programs").map(|s| s.to_string()).unwrap_or_else(|| resume::DEFAULT_PROGRAMS.to_string());
                        if resume_report(h, &body, &programs) {
                            self.resume_gen += 1;
                            let _ = self.node.append(log, Shard::Term(id), Op::Term(TermOp::Resume { resume: h.resume_said() }));
                        }
                    }
                    // a restored shell has had its moment: what it is to
                    // resume, now, if its prompt has not run it already
                    TermEvent::ResumeDue => resume_start(h),
                    // an xterm title is the window's title
                    TermEvent::Title(t) => h.title = Some(t),
                    // OSC 52: into the snarf buffer, and (through the
                    // daemon) onto the UIs' clipboards
                    TermEvent::Clipboard(text) => {
                        if !text.is_empty() {
                            self.clips.push(text.clone());
                            props.push(Proposal::Snarf { text });
                        }
                    }
                    // a program saying it is at work (OSC 9;4): the
                    // window's handle pulses while it is, as it does for
                    // a tool at work behind one
                    TermEvent::Working(on, at) => {
                        // (not once its programs speak OSC 7501: theirs is
                        // the word on it)
                        if !h.status_heard && (h.working, h.progress) != (on, at) {
                            (h.working, h.progress) = (on, at);
                            // the terminal carries the bar, the window its
                            // handle -- turning, or filled as far as it says
                            let _ = self.node.append(log, Shard::Term(id), Op::Term(TermOp::Progress { going: on, at }));
                            if let Some(w) = view.state.windows.values().find(|w| w.body == Body::Term(id)).map(|w| w.id) {
                                let status = on.then(|| term_status(apex_core::status::State::Working, None, at, None));
                                props.extend(terms_status(view, w, status));
                            }
                        }
                    }
                    // OSC 7501: what its programs say they are doing, the
                    // window's marks from it
                    TermEvent::Status(report) => {
                        h.status_heard = true;
                        if h.status.apply(report) {
                            status_changed = true;
                        }
                    }
                    TermEvent::Reset => {
                        h.status_heard = false;
                        if h.status.reset() {
                            status_changed = true;
                        }
                    }
                    TermEvent::Exit(status) => {
                        h.exited = true;
                        // what was at work or waiting ends with the program
                        if h.status.settle() {
                            status_changed = true;
                        }
                        self.procs.push(MetaOp::ProcExit { pid: h.pid, status: if status == 0 { String::new() } else { status.to_string() }, ended: now_secs() });
                        // a program that said it was at work and then
                        // ended is at work no longer, whatever it said
                        if std::mem::take(&mut h.working) {
                            h.progress = None;
                            let _ = self.node.append(log, Shard::Term(id), Op::Term(TermOp::Progress { going: false, at: None }));
                            if let Some(w) = view.state.windows.values().find(|w| w.body == Body::Term(id)).map(|w| w.id) {
                                props.extend(terms_status(view, w, None));
                            }
                        }
                        let _ = self.node.append(log, Shard::Term(id), Op::Term(TermOp::Exit { status }));
                    }
                    // plan9port's label is the title too
                    TermEvent::Name(t) => h.title = Some(t),
                    // OSC 133: a command marked -- its prompt, its output,
                    // its end and how it went -- for the terminal to carry
                    TermEvent::Input(line, col) => h.input_at = Some((col, line)),
                    TermEvent::Mark(kind, line, exit, cmd) => {
                        let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
                        let before = h.marks.clone();
                        match kind {
                            b'A' => {
                                // the shell prompts again: what was at work
                                // or waiting is over
                                if h.status.settle() {
                                    status_changed = true;
                                }
                                // a restored terminal's first prompt: its
                                // program resumed; and a program resume's
                                // record for a program that has gone, gone
                                resume_start(h);
                                if h.resume.as_ref().is_some_and(|r| r.gone()) {
                                    h.resume = None;
                                    self.resume_gen += 1;
                                    let _ = self.node.append(log, Shard::Term(id), Op::Term(TermOp::Resume { resume: None }));
                                }
                                h.input_at = None;
                                if h.marks.last().is_none_or(|m| m.prompt != line) {
                                    h.marks.push(apex_core::PromptMark { prompt: line, output: None, end: None, exit: None, cmd: None, started: None, ended: None, seq: 0 });
                                }
                                // a long history keeps its latest commands
                                let n = h.marks.len();
                                if n > 1000 {
                                    h.marks.drain(..n - 1000);
                                }
                            }
                            b'C' => {
                                // what was run: as the shell said it; else
                                // what is after the prompt's end, where
                                // the shell marked that (`B`); else as the
                                // prompt's line reads, the prompt left
                                // off by its look
                                let typed = h.input_at.take();
                                let read = h.marks.last().filter(|m| m.cmd.is_none() && cmd.is_none()).map(|m| match typed {
                                    Some(at) if at.1 >= m.prompt => Some(h.text(at, (0, line))),
                                    _ => command_read(&h.text((0, m.prompt), (0, line))),
                                });
                                let ran = h.commands + 1;
                                if let Some(m) = h.marks.last_mut() {
                                    // run: the next of its terminal's commands
                                    if m.seq == 0 {
                                        m.seq = ran;
                                        h.commands = ran;
                                    }
                                    m.output = Some(line);
                                    m.started = Some(now_ms);
                                    m.cmd = cmd.clone().or(read.flatten()).map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).or(m.cmd.take());
                                }
                            }
                            b'D' => {
                                if let Some(m) = h.marks.last_mut() {
                                    if m.end.is_none() {
                                        m.end = Some(line);
                                        m.exit = exit;
                                        m.ended = Some(now_ms);
                                    }
                                }
                            }
                            _ => {}
                        }
                        if h.marks != before {
                            let _ = self.node.append(log, Shard::Term(id), Op::Term(TermOp::Marks { marks: h.marks.clone() }));
                        }
                        // ended, with hits in what it printed: the
                        // current list
                        let ended = h.marks.last().filter(|m| m.ended.is_some() && before.last().is_some_and(|b| b.ended.is_none()));
                        if let Some(hits) = ended.and_then(|m| command_hits(h, m)) {
                            let _ = self.node.append(log, Shard::Term(id), Op::Term(TermOp::Hits { hits: Some(hits) }));
                            props.extend(term_hits_in(view, id, None));
                        }
                    }
                    // OSC 7: the directory, for the name and for B2/B3 there
                    TermEvent::Cwd(s) => {
                        if let Some(p) = term::cwd_path(&s) {
                            if p.is_dir() {
                                h.dir = p.clone();
                            }
                            h.cwd = Some(p);
                        }
                    }
                }
                if status_changed {
                    let w = view.state.windows.values().find(|w| w.body == Body::Term(id)).map(|w| w.id);
                    status_marks(&mut self.node, log, id, h, w, &mut props);
                }
                let now = h.window_place();
                if now != was {
                    if let Some(w) = view.state.windows.values().find(|w| w.body == Body::Term(id)).map(|w| w.id) {
                        if now.0 != was.0 {
                            props.push(Proposal::SetPath { window: w.into(), path: now.0 });
                        }
                        if now.1 != was.1 {
                            props.push(Proposal::label(w, Some(now.1)));
                        }
                    }
                }
                self.publish_term(log, id);
            }
            ServerEvent::ProcStarted { pid, name, cmd, dir, ctx, kind, out } => {
                self.procs.push(MetaOp::ProcStart { pid, name, cmd, dir, origin: ctx, kind, out, started: now_secs() });
            }
            ServerEvent::ProcEnded { pid, status } => {
                self.procs.push(MetaOp::ProcExit { pid, status, ended: now_secs() });
            }
            ServerEvent::Edit(run) => props.append(&mut self.edit_done(view, *run)),
            ServerEvent::Shell { ctx, exec, out, err, mode, name, exit, pid } => {
                let dir = mode_dir(&mode);
                // acme's waitthread: the process ends, then any exit
                // message is reported
                if let Some(pid) = pid {
                    self.procs.push(MetaOp::ProcExit { pid, status: exit.clone(), ended: now_secs() });
                }
                if !exit.is_empty() {
                    props.push(Proposal::Errors { dir: dir.clone(), text: format!("{name}: exit {exit}\n") });
                }
                match mode {
                    ShellMode::Errors { dir } => {
                        if !out.is_empty() {
                            props.push(Proposal::Errors { dir, text: out });
                        }
                    }
                    ShellMode::Output { dir, title } => {
                        if !out.is_empty() {
                            props.push(Proposal::Output { dir, title, text: out, exit: Some(exit_code(&exit)) });
                        }
                    }
                    ShellMode::Replace { dir, buffer, version, q0, q1 } => {
                        props.push(Proposal::ReplaceRange { select: true, dir, buffer, version, q0, q1, text: out });
                    }
                }
                if !err.is_empty() {
                    props.push(Proposal::Errors { dir, text: err });
                }
                if let Some(exec) = exec {
                    props.push(Proposal::Status { ctx, exec, status: ExecStatusOp::Done });
                }
            }
        }
        props.append(&mut self.take_notes());
        self.flush_procs(log);
        props
    }

    /// A setting of the session's is about to change from what makes
    /// `was` of it: for one that names a tag's first words (`Tag.top`,
    /// `Tag.column`), the top row, or each column's tag, that still reads
    /// as those words made it -- nothing typed into it -- is given the
    /// new ones. So a profile, which runs once the session is laid out,
    /// sets the tags of the session it is making; and a tag anyone has
    /// typed in is theirs and stays. A window's tag is made when the
    /// window is, after the profile, and is never rewritten.
    pub fn tags_follow(view: &Node, key: &str, value: &str) -> Vec<Proposal> {
        use apex_core::node::{tag_text, TAG_COLUMN, TAG_TOP};
        let tags: Vec<BufferId> = match key {
            TAG_TOP => view.state.layout.top.into_iter().collect(),
            TAG_COLUMN => view.state.layout.cols.iter().map(|c| c.tag).collect(),
            _ => return Vec::new(),
        };
        let (was, now) = (view.tag_words(key), tag_text(key, Some(value)));
        if was == now {
            return Vec::new();
        }
        tags.into_iter()
            .filter_map(|b| view.state.buffer(b).ok())
            .filter(|b| b.text.to_string() == was)
            .map(|b| Proposal::ReplaceRange { select: false, dir: None, buffer: b.id, version: b.version, q0: 0, q1: b.text.len(), text: now.clone() })
            .collect()
    }

    /// Keep the directory watches in step with the files open in `view`.
    /// Watch `path` for a subscriber (beyond the buffers).
    pub fn subscribe(&mut self, view: &Node, path: &Path) {
        self.subscribed.insert(path.to_path_buf());
        self.sync_watches(view);
    }

    pub fn unsubscribe(&mut self, view: &Node, path: &Path) {
        self.subscribed.remove(path);
        self.sync_watches(view);
    }

    /// Subscribed files that changed since the last call, as they are now.
    pub fn take_changed(&mut self) -> Vec<(PathBuf, apex_blob::wire::Said)> {
        std::mem::take(&mut self.changed)
    }

    pub fn sync_watches(&mut self, view: &Node) {
        let mut files: Vec<PathBuf> = view
            .state
            .buffers
            .values()
            .filter(|b| b.kind == WinKind::File && !b.scratch && b.name.starts_with('/'))
            .map(|b| PathBuf::from(&b.name))
            .collect();
        files.extend(self.subscribed.iter().cloned());
        // directory windows: the directory itself, for its entries
        let dirs: Vec<PathBuf> = view.state.buffers.values().filter(|b| b.kind == WinKind::Dir && b.name.starts_with('/')).map(|b| PathBuf::from(b.name.trim_end_matches('/'))).filter(|p| !p.as_os_str().is_empty()).collect();
        self.watches.sync(files.iter().map(|p| p.as_path()), dirs.iter().map(|p| p.as_path()));
    }

    /// Every so often (`RESCAN`), whatever the watcher has said: each
    /// directory window listed again, each file behind a window (or
    /// subscribed) looked at again when its time or length moved, or
    /// when it has not been looked at before -- the same as an event
    /// would have it, so nothing comes of what has not
    /// changed (the content's hash says) -- and the directories asked for
    /// that were not there to watch, asked again.
    fn rescan(&mut self, view: &Node) -> Vec<Proposal> {
        self.watches.recheck();
        let mut props = Vec::new();
        for buf in view.state.buffers.values().filter(|b| b.kind == WinKind::Dir && b.name.starts_with('/')) {
            let dir = PathBuf::from(&buf.name);
            if let Ok((_, listing)) = self.read_path(&dir) {
                props.extend(self.disk_changed(buf, Read::text(listing.as_str())));
            }
        }
        let mut files: Vec<PathBuf> = view.state.buffers.values().filter(|b| b.kind == WinKind::File && !b.scratch && b.name.starts_with('/')).map(|b| PathBuf::from(&b.name)).collect();
        files.extend(self.subscribed.iter().cloned());
        self.stamps.retain(|p, _| files.contains(p));
        // (one no one shows any more is waited for no longer)
        self.following.retain(|p, _| files.contains(p));
        for p in files {
            let now = std::fs::metadata(&p).ok().map(|m| (m.modified().ok(), m.len()));
            // one not looked at before is looked at as one that moved:
            // it was read when its window was opened or its watch asked
            // for, and what happened to it between that and now, before
            // any watch of its directory had started, nothing else tells
            if self.stamps.insert(p.clone(), now) != Some(now) {
                props.extend(self.path_changed(view, &p));
            }
        }
        props
    }

    /// A watched path changed. A clean buffer follows the disk; a dirty one
    /// is flagged stale so `Get` appears in its tag (§9). A window on the
    /// path's directory lists it anew the same way.
    fn file_changed(&mut self, view: &Node, path: &Path) -> Vec<Proposal> {
        let path = &self.watches.as_named(path);
        let mut props = self.path_changed(view, path);
        if let Some(parent) = path.parent() {
            let mut d = parent.to_string_lossy().to_string();
            if !d.ends_with('/') {
                d.push('/');
            }
            if let Some(buf) = view.state.buffers.values().find(|b| b.kind == WinKind::Dir && b.name == d) {
                if let Ok((_, listing)) = self.read_path(parent) {
                    props.extend(self.disk_changed(buf, Read::text(listing.as_str())));
                }
            }
        }
        props
    }

    /// The file window on `path`, if one is open: its buffer.
    fn buffer_on<'a>(view: &'a Node, path: &Path) -> Option<&'a apex_core::buffer::Buffer> {
        let name = path.to_string_lossy();
        view.state.buffers.values().find(|b| b.name == name && b.kind == WinKind::File && !b.scratch)
    }

    /// A text is read now; a file's bytes, and a file subscribed to,
    /// once it is whole (`follow`).
    fn path_changed(&mut self, view: &Node, path: &Path) -> Vec<Proposal> {
        let buf = Self::buffer_on(view, path);
        let held = buf.and_then(|b| b.bytes.as_ref());
        if held.is_some() || self.subscribed.contains(path) {
            self.follow(path, held.and_then(|b| apex_blob::Hash::parse(&b.id)));
        }
        match buf {
            Some(buf) if buf.bytes.is_none() => {
                let read = self.read_as(buf, path);
                self.path_read(buf, path, read)
            }
            _ => Vec::new(),
        }
    }

    /// `path` changed: read on a thread once it is whole
    /// (`settle::settle`), which says so (`ServerEvent::Settled`). One
    /// waited for already is waited for by the same.
    fn follow(&mut self, path: &Path, held: Option<apex_blob::Hash>) {
        if self.following.contains_key(path) {
            return;
        }
        let here = std::sync::Arc::new(());
        let wanted = std::sync::Arc::downgrade(&here);
        self.following.insert(path.to_path_buf(), here);
        let (tx, store, path) = (self.tx.clone(), self.blobs.clone(), path.to_path_buf());
        std::thread::spawn(move || {
            if let Some(s) = settle::settle(&store, &path, held, &|| wanted.strong_count() > 0) {
                let _ = tx.unbounded_send(ServerEvent::Settled(Box::new(s)));
            }
        });
    }

    /// A file that changed is whole, and this is what it is: said to
    /// those subscribed, and its buffer's if it has one of bytes. One
    /// changed again since it was read is waited for again, and what was
    /// read let go.
    fn settled(&mut self, view: &Node, s: settle::Settled) -> Vec<Proposal> {
        self.following.remove(&s.path);
        if settle::stamp(&s.path) != s.stamp {
            let again = self.path_changed(view, &s.path);
            if !s.restless {
                return again;
            }
        }
        let read = match &s.said {
            apex_blob::wire::Said::Version { id, manifest } => Ok(Read::Bytes(apex_core::buffer::Bytes { id: id.hex(), len: manifest.len() })),
            apex_blob::wire::Said::Gone(_) if s.stamp.is_none() => Err(std::io::ErrorKind::NotFound.into()),
            apex_blob::wire::Said::Gone(why) => Err(std::io::Error::other(why.clone())),
        };
        if self.subscribed.contains(&s.path) {
            self.changed.push((s.path.clone(), s.said));
        }
        let Some(buf) = Self::buffer_on(view, &s.path).filter(|b| b.bytes.is_some()) else { return Vec::new() };
        match read {
            // never finished: what is held stays, as it does when the
            // file is gone, and is stale; `Get` takes it as it is
            Ok(read) if !s.whole => {
                let id = read.id().to_string();
                if buf.disk_hash.as_deref() == Some(id.as_str()) { Vec::new() } else { vec![Proposal::Disk { buffer: buf.id, hash: Some(id) }] }
            }
            read => self.path_read(buf, &s.path, read),
        }
    }

    /// The file at `path`, which changed, read as `buf` holds one.
    fn path_read(&mut self, buf: &apex_core::buffer::Buffer, path: &Path, read: std::io::Result<Read>) -> Vec<Proposal> {
        let read = match read {
            Ok(read) => read,
            // was there, now gone (deleted, renamed away): what is held
            // stays, a clean buffer's too, and the buffer is stale as a
            // dirty one is whose file changed, so `Get` shows and `Put`
            // asks first. A name that never had a file is only new.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let was_here = buf.bytes.is_some() || self.known().seen.contains(path) || self.watches.written.contains_key(path);
                if !was_here || buf.disk_hash.is_none() {
                    return Vec::new();
                }
                return vec![Proposal::Disk { buffer: buf.id, hash: None }];
            }
            Err(_) => return Vec::new(),
        };
        if self.watches.written.get(path).map(String::as_str) == Some(read.id()) && buf.disk_hash.is_some() {
            return Vec::new(); // our own write
        }
        self.disk_changed(buf, read)
    }

    /// What the disk now says a buffer's file is, a text's or a file's
    /// bytes alike: nothing new; for a clean buffer, to be taken
    /// (`Reread`); for a dirty one, told (`Disk`), each time it changes --
    /// it keeps what it holds, and is stale by it. One whose content
    /// that is already (its file gone and back, by a program that
    /// removes a file to write it) is as clean or as dirty as it was.
    fn disk_changed(&mut self, buf: &apex_core::buffer::Buffer, read: Read) -> Vec<Proposal> {
        let id = read.id();
        if buf.disk_hash.as_deref() == Some(id) {
            return Vec::new(); // nothing new
        }
        if buf.dirty() || buf.disk_form_hash() == id {
            vec![Proposal::Disk { buffer: buf.id, hash: Some(id.to_string()) }]
        } else {
            // valid at the version this replica saw: if the leader has
            // changed it since, it is only told, and stale
            vec![Proposal::Reread { buffer: buf.id, version: Some(buf.version), read }]
        }
    }

    /// The commands running now (what the top row names and `Kill` ends),
    /// and the terminals' shells while they run.
    pub fn processes(&self) -> Vec<Running> {
        let mut out = self.running.lock().unwrap().clone();
        for (id, h) in &self.terms {
            if h.exited {
                continue;
            }
            let ctx = self.node.state.windows.values().find(|w| w.body == Body::Term(*id)).map(|w| ExecCtx::Window(w.id)).unwrap_or(ExecCtx::Top);
            out.push(Running { pid: h.pid, name: h.name.clone(), cmd: h.cmd.clone(), dir: h.dir.display().to_string(), ctx, started: h.started, adopted: false, script: false });
        }
        out.sort_by_key(|r| r.started);
        out
    }

    /// A program said what it is called (`Named`): the entry of its group
    /// takes the name (the top row follows); a program of no known group
    /// is adopted. Returns the pid to forget when the announcer goes, for
    /// an adoption.
    pub fn name_process(&mut self, name: &str, group: u32, pid: u32, cmd: &str) -> Option<u32> {
        let mut running = self.running.lock().unwrap();
        if let Some(r) = running.iter_mut().find(|r| r.pid == group) {
            // a name the server gave on purpose (Win) stays; the default
            // one, the command's first word (apex), gives way; and what a
            // script started in the background is its own (adopted below)
            if !r.script {
                if r.name != name && r.name == command_name(&r.cmd) {
                    self.procs.push(MetaOp::ProcRename { pid: r.pid, name: name.to_string() });
                    r.name = name.to_string();
                }
                return None;
            }
        }
        if running.iter().any(|r| r.pid == pid) {
            return None;
        }
        let started = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        running.push(Running { pid, name: name.to_string(), cmd: cmd.to_string(), dir: String::new(), ctx: ExecCtx::Top, started, adopted: true, script: false });
        self.procs.push(MetaOp::ProcStart { pid, name: name.to_string(), cmd: cmd.to_string(), dir: String::new(), origin: ExecCtx::Top, kind: ProcKind::Adopted, out: ProcOut::None, started });
        Some(pid)
    }

    /// The processes' starts, renames and ends so far into the metalog,
    /// in the order they happened: the session's record of what runs.
    /// `pump` and `poll_execs` do it as they go; the daemon after what
    /// else it did (a program naming itself, an adoption ending).
    pub fn flush_procs(&mut self, log: &mut Log) {
        for op in std::mem::take(&mut self.procs) {
            log.meta(op);
        }
    }

    /// An adopted program's announcer went: the entry goes too.
    pub fn forget_process(&mut self, pid: u32) {
        let mut running = self.running.lock().unwrap();
        if let Some(i) = running.iter().position(|r| r.pid == pid && r.adopted) {
            let r = running.remove(i);
            self.procs.push(MetaOp::ProcExit { pid: r.pid, status: String::new(), ended: now_secs() });
        }
    }

    /// acme's xkill: end every running command whose name (or pid) is
    /// `target`, with its process group (rc and what it started). How
    /// many were signalled.
    pub fn kill(&self, target: &str) -> usize {
        // signalled with the list held: a command is taken off it before
        // it is reaped (`shell_in_started`), so a group signalled here is
        // one whose number is still its own
        let running = self.running.lock().unwrap();
        let mut n = 0;
        let mut again = Vec::new();
        for r in running.iter() {
            if r.name == target || r.pid.to_string() == target {
                // SAFETY: a plain signal to a group we made, or to a
                // program that announced itself
                unsafe {
                    libc::kill(if r.adopted { r.pid as i32 } else { -(r.pid as i32) }, libc::SIGTERM);
                }
                if !r.adopted {
                    again.push((r.pid, r.started));
                }
                n += 1;
            }
        }
        drop(running);
        // and once more, a moment on, to a command still there: a shell
        // signalled as it starts may note the signal and run its command
        // all the same (rc does, in its first few milliseconds), and the
        // command, started after, never had it. A Kill that comes as a
        // command starts would end nothing
        if !again.is_empty() {
            let running = self.running.clone();
            std::thread::spawn(move || {
                std::thread::sleep(KILL_AGAIN);
                let running = running.lock().unwrap();
                for r in running.iter().filter(|r| again.contains(&(r.pid, r.started))) {
                    // SAFETY: as above; on the list, so not yet reaped
                    unsafe {
                        libc::kill(-(r.pid as i32), libc::SIGTERM);
                    }
                }
            });
        }
        // a terminal's shell: hung up, as closing its window would
        for h in self.terms.values() {
            if !h.exited && (h.name == target || h.pid.to_string() == target) {
                // SAFETY: a signal to the shell we started
                unsafe {
                    libc::kill(h.pid as i32, libc::SIGHUP);
                }
                n += 1;
            }
        }
        n
    }

    /// Perform every pending exec addressed to the server, as seen in
    /// `view`. Returns the proposals that carry the results.
    pub fn poll_execs(&mut self, log: &mut Log, view: &Node) -> Vec<Proposal> {
        self.sync_watches(view);
        let mut todo: Vec<(ExecCtx, Seq, String, ExecAt, Option<Span>)> = Vec::new();
        for (w, win) in &view.state.windows {
            for (seq, e) in &win.execs {
                // run in the window, in the body it says
                let ctx = FaceRef { window: *w, face: e.face }.ctx();
                if e.handler == Handler::Server && e.status == ExecStatus::Pending && !self.performed.contains(&(ctx, *seq)) {
                    todo.push((ctx, *seq, e.text.clone(), e.at, e.from));
                }
            }
        }
        for (seq, (ctx, e)) in &view.state.layout.execs {
            if e.handler == Handler::Server && e.status == ExecStatus::Pending && !self.performed.contains(&(*ctx, *seq)) {
                todo.push((*ctx, *seq, e.text.clone(), e.at, e.from));
            }
        }
        let mut props = Vec::new();
        for (ctx, seq, text, at, from) in todo {
            self.performed.insert((ctx, seq));
            self.failed = None;
            let r = self.perform(log, view, ctx, seq, &text, at, from);
            self.flush_procs(log);
            match r {
                Ok(Some(mut p)) => {
                    props.append(&mut p);
                    // (done in part: what was done is above, and it failed)
                    let status = self.failed.take().map_or(ExecStatusOp::Done, ExecStatusOp::Failed);
                    props.push(Proposal::Status { ctx, exec: seq, status });
                }
                Ok(None) => {} // asynchronous; status comes with the result
                Err(reason) => {
                    let dir = self.dir_of(view, ctx).to_string_lossy().to_string();
                    props.push(Proposal::Errors { dir: Some(dir), text: format!("{reason}\n") });
                    props.push(Proposal::Status { ctx, exec: seq, status: ExecStatusOp::Failed(reason) });
                }
            }
        }
        props.append(&mut self.take_notes());
        props
    }

    /// `Ok(Some(proposals))` if finished now, `Ok(None)` if the result
    /// arrives later through [`Server::pump`].
    fn perform(&mut self, log: &mut Log, view: &Node, ctx: ExecCtx, seq: Seq, text: &str, at: ExecAt, from: Option<Span>) -> Result<Option<Vec<Proposal>>, String> {
        let dir = self.dir_of(view, ctx);
        let col = column_of(view, ctx)?;
        let errdir = Some(dir.to_string_lossy().to_string());
        // the window it was run in, and which of its bodies
        let win = ctx.window();
        let body = ctx.at();
        // pipes
        if let Some(rest) = text.strip_prefix('|').or_else(|| text.strip_prefix('<')).or_else(|| text.strip_prefix('>')) {
            let kind = text.as_bytes()[0];
            let input = at
                .buffer
                .and_then(|b| view.state.buffer(b).ok())
                .map(|b| b.text.slice(at.q0, at.q1))
                .unwrap_or_default();
            let mode = match (kind, at.buffer) {
                // (what a command makes of the selection, or of nothing,
                // and puts nowhere in the text: an answer)
                (b'>', _) | (_, None) => ShellMode::Output { dir: errdir, title: text.trim().to_string() },
                (_, Some(b)) => ShellMode::Replace { dir: errdir, buffer: b, version: at.version, q0: at.q0, q1: at.q1 },
            };
            let stdin = if kind == b'<' { None } else { Some(input) };
            let env = self.command_env(view, ctx);
            self.spawn_shell(ctx, seq, rest.trim().to_string(), dir, stdin, mode, env);
            return Ok(None);
        }
        // a tool has claimed this word in this window: the rules take it,
        // and fall back here if the tool declines (§6.2)
        let plainly = self.plain.remove(&(ctx, seq));
        if !plainly && view.claimed(ctx, text) {
            if let Some(req) = self.verb_request(view, ctx, seq, text, from) {
                self.plumb_starts.push(req);
                return Ok(None);
            }
        }
        let mut words = text.split_whitespace();
        let cmd = words.next().unwrap_or("");
        let arg = words.clone().next();
        // the leader's own built-ins reach the server only this way: a
        // claimed word, declined, whose meaning is the leader's to perform
        if plainly && Node::resolve(text) == Handler::Leader {
            return Ok(Some(vec![Proposal::Builtin { ctx, text: text.to_string() }]));
        }
        let mut props = Vec::new();
        // the server's words (`ServerWord`, of the table of apex's words),
        // every one: a word the table gives the server has an arm here,
        // or this does not compile
        use apex_core::words::ServerWord as W;
        match W::of(cmd) {
            Some(W::Edit) => {
                // one with file or shell commands (`Node::edit_is_servers`)
                let w = body.ok_or("Edit needs a window")?;
                // or one in a terminal, whose text is here: read, and what
                // it prints shown as any Edit's is
                if matches!(view.pane(w).map(|x| x.body), Some(Body::Term(_))) {
                    let out = self.term_edit(view, w.window, text[cmd.len()..].trim(), None)?;
                    if !out.is_empty() {
                        props.push(Proposal::Errors { dir: errdir, text: out });
                    }
                    return Ok(Some(props));
                }
                self.run_edit(view, w, seq, text[cmd.len()..].trim(), dir)?;
                return Ok(None);
            }
            Some(W::Put) => {
                let w = body.ok_or("Put needs a window")?;
                props.append(&mut self.put(view, w, arg)?);
            }
            Some(W::Putall) => {
                let mut failures = Vec::new();
                // every body that is a file's, each file once (a preview
                // of a file is its text under another view)
                let mut seen = BTreeSet::new();
                for (w, x) in view.state.windows.values().flat_map(|x| x.bodies()) {
                    let dirty = x
                        .body_buffer()
                        .filter(|b| seen.insert(*b))
                        .and_then(|b| view.state.buffer(b).ok())
                        .is_some_and(|b| b.dirty() && !b.name.is_empty() && b.kind == WinKind::File && !b.scratch);
                    // every one tried: a file that cannot be written is
                    // no reason to leave the others unwritten, nor to
                    // forget the ones that were
                    if dirty {
                        match self.put(view, w, None) {
                            Ok(mut p) => props.append(&mut p),
                            Err(e) => failures.push(e),
                        }
                    }
                }
                if !failures.is_empty() {
                    props.push(Proposal::Errors { dir: errdir, text: failures.iter().map(|e| format!("{e}\n")).collect() });
                    self.failed = Some(format!("Putall: {} not written", if failures.len() == 1 { "1 file".to_string() } else { format!("{} files", failures.len()) }));
                }
            }
            Some(W::Get) => {
                let w = body.ok_or("Get needs a window")?;
                props.push(self.get(view, w)?);
            }
            Some(W::New) => {
                let name = arg.ok_or("New needs a name here")?;
                let path = resolve(&dir, name);
                if path.exists() {
                    props.push(self.open_file(col, win, &dir, name, None)?);
                } else {
                    props.push(Proposal::NewWindow { col, name: path.to_string_lossy().to_string(), label: None, scratch: false, diagnostic: false });
                }
            }
            Some(W::Newterm) => {
                // `Newterm cmd args`: the terminal runs that instead of a shell
                let rest = text[cmd.len()..].trim();
                let shell = view.state.meta.setting(SERVER, "Newterm.shell").map(String::from);
                props.push(self.new_term(log, col, &dir, if rest.is_empty() { None } else { Some(rest) }, shell.as_deref(), scrollback_setting(view))?);
            }
            Some(W::Win) => {
                // acme's win: the tool, run as a command named Win (so Kill
                // Win ends it), with $acmeshell or the command given
                let rest = text[cmd.len()..].trim();
                let apex = self_exe().map(|e| e.display().to_string()).unwrap_or_else(|| "apex".into());
                let command = format!("{} tool win {rest}", shell_quote(&apex));
                let env = self.command_env(view, ctx);
                self.spawn_shell_as("Win".into(), ctx, Some(seq), command, dir, None, ShellMode::Errors { dir: errdir }, env);
                return Ok(None);
            }
            Some(W::Kill) => {
                // acme's xkill: every running command whose name is given
                for name in words {
                    self.kill(name);
                }
            }
            Some(W::Dump) => {
                // acme's Dump: the session written down, to be had back
                // by Load (the daemon keeps its own as it goes)
                let path = arg.map(|a| resolve(&dir, a)).unwrap_or_else(default_dump);
                let text = serde_json::to_vec_pretty(&self.dump(view)).map_err(|e| e.to_string())?;
                files::write(&path, &text).map_err(|e| format!("Dump: {}: {e}", path.display()))?;
            }
            Some(W::Load) => {
                // acme's Load: here, a session of its own made from the
                // dump, which the UI goes to (`take_loads`)
                let path = arg.map(|a| resolve(&dir, a)).unwrap_or_else(default_dump);
                let bytes = std::fs::read(&path).map_err(|e| format!("Load: {}: {e}", path.display()))?;
                let d: apex_core::dump::Dump = serde_json::from_slice(&bytes).map_err(|e| format!("Load: {}: not a dump: {e}", path.display()))?;
                if d.version > apex_core::dump::VERSION {
                    return Err(format!("Load: {}: a dump of a later apex", path.display()));
                }
                self.loads.push(d);
            }
            Some(W::Send) => {
                // acme's sendx for a terminal: the snarf buffer, with a
                // newline, typed into the shell
                let w = body.ok_or("Send needs a window")?;
                let Some(Body::Term(t)) = view.pane(w).map(|x| x.body) else { return Err("Send: not a terminal".into()) };
                let mut text = view.state.layout.snarf.clone();
                if !text.ends_with('\n') {
                    text.push('\n');
                }
                self.term_type(log, t, &text);
            }
            None => {
                // a rule's verb offered in this window: the rules take it,
                // unless they had it and declined
                if let Some(req) = self.verb_request(view, ctx, seq, text, from).filter(|_| !plainly) {
                    self.plumb_starts.push(req);
                    return Ok(None);
                }
                // in a terminal, a word nothing else took is typed to the
                // program there, as win does with B2 on an old command
                // line: the window already has a shell, and running a
                // second one beside it is never what was meant
                if let Some(Body::Term(t)) = body.and_then(|w| view.pane(w)).map(|x| x.body) {
                    let mut text = text.trim_end_matches('\n').to_string();
                    text.push('\n');
                    self.term_type(log, t, &text);
                    return Ok(Some(props));
                }
                // anything else is a shell command: what it prints goes to
                // the directory's output window, what it complains of to
                // its errors window
                let env = self.command_env(view, ctx);
                self.spawn_shell(ctx, seq, text.to_string(), dir, None, ShellMode::Output { dir: errdir, title: text.trim().to_string() }, env);
                return Ok(None);
            }
        }
        Ok(Some(props))
    }

    /// Run an Edit program over window `w`'s body on a thread of its own:
    /// the commands it runs and the files it reads and writes are done as
    /// the program reaches them (`EditHost`), so they happen in its order,
    /// as in acme, and its changes all come back at the end, to be made
    /// only if the body is still the text the program ran over.
    fn run_edit(&mut self, view: &Node, w: FaceRef, seq: Seq, program: &str, dir: PathBuf) -> Result<(), String> {
        let cmds = apex_edit::commands(program).map_err(|e| e.0)?;
        // u acts on the leader's history at once, and that is not here
        if cmds.contains(&'u') {
            return Err("Edit: u cannot be used with file and shell commands".into());
        }
        let ctx = w.ctx();
        let b = view.state.pane(w).map_err(|e| e.to_string())?.body_buffer().ok_or("Edit: not a text window")?;
        let buf = view.state.buffer(b).map_err(|e| e.to_string())?;
        let v = buf.view(w.view());
        let own = match buf.name.as_str() {
            "" => None,
            n if n.starts_with('/') => Some(n.to_string()),
            n => Some(resolve(&dir, n).to_string_lossy().to_string()),
        };
        let mut host = EditHost {
            ctx,
            dir: dir.clone(),
            env: self.command_env(view, ctx),
            own: own.clone(),
            modified: buf.dirty() && buf.kind == WinKind::File && !buf.scratch,
            basis: {
                let path = own.as_deref().map(PathBuf::from).unwrap_or_default();
                let known = self.known();
                files::Basis {
                    hash: buf.disk_hash.clone(),
                    stale: buf.stale(),
                    seen: known.seen.contains(&path) || self.watches.written.contains_key(&path),
                    lossy: known.lossy.contains(&path),
                    renamed: false,
                    warned: self.put_warned.get(&b).filter(|(n, _)| Some(n.as_str()) == own.as_deref()).map(|(_, was)| was.clone()),
                }
            },
            known: self.known.clone(),
            tx: self.tx.clone(),
            running: self.running.clone(),
            written: Vec::new(),
            own_hash: None,
            refused: None,
        };
        let (text, dot, version, program) = (buf.text.clone(), (v.q0, v.q1), buf.version, program.to_string());
        let sections = view.sections(w);
        let mut edit = self.edit.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let outcome = edit.run_over(&text, &sections, dot, own.as_deref(), &program, &mut host).map_err(|e| e.0);
            let run = EditRun { ctx, exec: seq, window: w, buffer: b, version, dir: dir.to_string_lossy().to_string(), program, outcome, edit, written: host.written, own_hash: host.own_hash, refused: host.refused };
            let _ = tx.unbounded_send(ServerEvent::Edit(Box::new(run)));
        });
        Ok(())
    }

    /// An Edit program's end: what it printed to the errors window, its
    /// changes to the leader (`Proposal::EditDone`), then what it did to
    /// the window's name and the windows it opened or closed.
    fn edit_done(&mut self, view: &Node, run: EditRun) -> Vec<Proposal> {
        let EditRun { ctx, exec, window: w, buffer: b, version, dir, program, outcome, edit, written, own_hash, refused } = run;
        self.edit = edit;
        for (path, hash) in written {
            self.watches.written.insert(path, hash);
        }
        if let Some(was) = refused {
            self.put_warned.insert(b, was);
        } else if own_hash.is_some() {
            self.put_warned.remove(&b);
        }
        let mut props = Vec::new();
        let errdir = Some(dir.clone());
        let out = match outcome {
            Ok(out) => out,
            Err(reason) => {
                props.push(Proposal::Errors { dir: errdir, text: format!("{reason}\n") });
                props.push(Proposal::Status { ctx, exec, status: ExecStatusOp::Failed(reason) });
                return props;
            }
        };
        // (what `p` and `=` printed is what was asked for)
        let output = out.output_string();
        if !output.is_empty() {
            props.push(Proposal::Output { dir: errdir.clone(), title: format!("Edit {program}"), text: output, exit: None });
        }
        for wmsg in &out.warnings {
            props.push(Proposal::Errors { dir: errdir.clone(), text: format!("{wmsg}\n") });
        }
        let clean = if out.clean == Some(true) { own_hash } else { None };
        let mark = out.clean == Some(false);
        let changes: Vec<(usize, usize, String)> = out.changes.iter().map(|c| (c.q0, c.nd, c.text.iter().collect())).collect();
        let marks: Vec<(String, Option<(usize, usize)>)> = out.marks.iter().map(|m| (m.name.clone(), m.range)).collect();
        if changes.is_empty() && clean.is_none() && !mark && marks.is_empty() {
            // nothing to hold to the text it ran over: dot, wherever it is
            props.push(Proposal::Select { view: w.view(), q0: out.dot.0, q1: out.dot.1 });
        } else {
            props.push(Proposal::EditDone { window: w, version, changes, dot: out.dot, clean, mark, marks });
        }
        if let Some(name) = out.name {
            props.push(Proposal::SetPath { window: w, path: name });
        }
        let path = Path::new(&dir);
        for i in out.intents {
            match i {
                apex_edit::Intent::Open { names } => {
                    let col = column_of(view, ctx).ok().or_else(|| view.state.layout.cols.last().map(|c| c.id));
                    for name in names {
                        match col.ok_or_else(|| "no column".to_string()).and_then(|col| self.open_file(col, Some(w.window), path, &name, None)) {
                            Ok(p) => props.push(p),
                            Err(e) => props.push(Proposal::Errors { dir: errdir.clone(), text: format!("{e}\n") }),
                        }
                    }
                }
                apex_edit::Intent::Delete { names } if names.is_empty() => props.push(Proposal::Exec { ctx, text: "Del".into() }),
                apex_edit::Intent::Delete { names } => {
                    // acme's D1 on each window on the file: Del's rule
                    for name in names {
                        let wins: Vec<WindowId> = view.state.windows.keys().copied().filter(|x| view.path_of(*x) == name).collect();
                        if wins.is_empty() {
                            props.push(Proposal::Errors { dir: errdir.clone(), text: format!("no such file \"{name}\"\n") });
                        }
                        for x in wins {
                            props.push(Proposal::Exec { ctx: ExecCtx::Window(x), text: "Del".into() });
                        }
                    }
                }
                apex_edit::Intent::Undo { .. } => {} // refused before it ran
            }
        }
        props.push(Proposal::Status { ctx, exec, status: ExecStatusOp::Done });
        props
    }

    fn spawn_shell(&mut self, ctx: ExecCtx, exec: Seq, cmd: String, dir: PathBuf, stdin: Option<String>, mode: ShellMode, env: Vec<(String, String)>) {
        let name = command_name(&cmd);
        self.spawn_shell_as(name, ctx, Some(exec), cmd, dir, stdin, mode, env);
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_shell_as(&mut self, name: String, ctx: ExecCtx, exec: Option<Seq>, cmd: String, dir: PathBuf, stdin: Option<String>, mode: ShellMode, env: Vec<(String, String)>) {
        let tx = self.tx.clone();
        let running = self.running.clone();
        std::thread::spawn(move || {
            // acme's waitthread: the process is the session's while it
            // runs, said so as soon as it has a pid, before it can end
            let (tx2, kind, out, dir2) = (tx.clone(), if matches!(name.as_str(), "profile" | "attach") { ProcKind::Script } else { ProcKind::Command }, proc_out(&mode), dir.display().to_string());
            let (n2, c2) = (name.clone(), cmd.clone());
            let started: Box<dyn FnOnce(u32) + Send> = Box::new(move |pid| {
                let _ = tx2.unbounded_send(ServerEvent::ProcStarted { pid, name: n2, cmd: c2, dir: dir2, ctx, kind, out });
            });
            // the name as it is at the end: the program may have renamed itself
            let (out, err, exit, name, pid) = shell_in_started(&name, ctx, &cmd, &dir, stdin, Some(running), &env, Some(started));
            let _ = tx.unbounded_send(ServerEvent::Shell { ctx, exec, out, err, mode, name, exit, pid });
        });
    }

    /// Set a variable in the session's environment: what terminals and
    /// commands started from now on get.
    pub fn set_env(&mut self, k: &str, v: &str) {
        match self.env.iter_mut().find(|(n, _)| n == k) {
            Some(e) => e.1 = v.to_string(),
            None => self.env.push((k.to_string(), v.to_string())),
        }
    }

    /// A new session's setup: the host's file (`host_profile`, normally
    /// `~/.apex/profile`) sourced by one shell, run like any command,
    /// named `profile` in the top row, its output in `+Errors`.
    pub fn run_profile(&mut self, view: &Node, host_profile: Option<&Path>) {
        let Some(p) = host_profile.filter(|p| p.is_file()) else { return };
        let script = format!(". {}\n", shell_quote(&p.display().to_string()));
        let dir = self.cwd.clone();
        let env = self.command_env(view, ExecCtx::Top);
        // the profile's environment at its end is the session's: an exit
        // hook (rc's sigexit, sh's trap) sends it back, and what it
        // changed against what it was given here is applied
        self.profile_base = Some(child_env(&env));
        let import = format!("{} env -import", shell_quote(&apex_command()));
        let hook = if Path::new(&command_shell()).file_name().map(|n| n == "rc").unwrap_or(false) {
            format!("fn sigexit {{ {import} }}\n")
        } else {
            format!("trap {} EXIT\n", shell_quote(&import))
        };
        let script = format!("{hook}{script}");
        self.spawn_shell_as("profile".into(), ExecCtx::Top, None, script, dir, None, ShellMode::Errors { dir: None }, env);
    }

    /// Start tool `name` with `cmd` (a rule's `start`, ARCHITECTURE.md
    /// §5): a process of the session's, named after the tool, `apex` in
    /// it this daemon's own, run where the session is.
    pub fn start_tool(&mut self, view: &Node, name: &str, cmd: &str) {
        let script = match cmd.strip_prefix("apex ") {
            Some(rest) => format!("{} {rest}", shell_quote(&apex_command())),
            None => cmd.to_string(),
        };
        let (dir, env) = (self.cwd.clone(), self.command_env(view, ExecCtx::Top));
        self.spawn_shell_as(name.to_string(), ExecCtx::Top, None, script, dir, None, ShellMode::Errors { dir: None }, env);
    }

    /// A script's environment at its end (`EnvImport`): what differs from
    /// the environment the profile was given is set in the session's, and
    /// what it dropped is unset; the shell's own bookkeeping is ignored.
    /// From anywhere but the profile, the base is what a command gets now.
    pub fn import_env(&mut self, vars: Vec<(String, String)>) {
        let base = self.profile_base.take().unwrap_or_else(|| child_env(&self.spawn_env()));
        for (k, v) in &vars {
            if SHELL_OWN.contains(&k.as_str()) {
                continue;
            }
            if base.iter().find(|(b, _)| b == k).map(|(_, bv)| bv) != Some(v) {
                self.set_env(k, v);
            }
        }
        for (k, _) in &base {
            if !vars.iter().any(|(n, _)| n == k) {
                self.env.retain(|(n, _)| n != k);
            }
        }
    }

    /// A client's attach script (`~/.apex/attach` where it runs), run on
    /// this host every time it attaches, with `apexattachment` naming it
    /// so `apex set` there is the attachment's own; output in `+Errors`.
    pub fn run_attach(&mut self, view: &Node, attachment: AttachmentId, script: &Script) {
        if script.text.trim().is_empty() {
            return;
        }
        let dir = self.cwd.clone();
        let mut env = self.command_env(view, ExecCtx::Top);
        env.push(("apexattachment".into(), attachment.0.to_string()));
        env.push(("apexclient".into(), script.client.clone()));
        let mut text = script.text.clone();
        if !text.ends_with('\n') {
            text.push('\n');
        }
        self.spawn_shell_as("attach".into(), ExecCtx::Top, None, text, dir, None, ShellMode::Errors { dir: None }, env);
    }

    /// acme's `textcomplete`, the file-system half: what to insert after
    /// `prefix` (a path fragment typed at `at` in `view`, relative to
    /// `dir`), or the candidates in `+Errors` when it is not decided.
    /// The names that complete the path fragment `prefix` from `dir`:
    /// each in the fragment's directory starting with its last part,
    /// sorted, with whether it is a directory; or why there are none.
    pub fn candidates(&self, dir: &Path, prefix: &str) -> Result<Vec<(String, bool)>, String> {
        let (dirpart, base) = match prefix.rsplit_once('/') {
            Some((d, b)) => (if d.is_empty() { "/".to_string() } else { d.to_string() }, b.to_string()),
            None => (String::new(), prefix.to_string()),
        };
        let where_ = if dirpart.is_empty() { dir.to_path_buf() } else { resolve(dir, &dirpart) };
        let mut names: Vec<(String, bool)> = std::fs::read_dir(&where_)
            .map_err(|e| format!("{}: {e}", where_.display()))?
            .filter_map(|e| e.ok())
            // a dot file only when the fragment asks for one
            .filter(|e| base.starts_with('.') || !e.file_name().to_string_lossy().starts_with('.'))
            .map(|e| (e.file_name().to_string_lossy().to_string(), e.path().is_dir()))
            .filter(|(n, _)| n.starts_with(&base))
            .collect();
        names.sort();
        Ok(names)
    }

    /// The plumbing rules a session starts with, owned by the session at
    /// a low priority so that anything installed later wins: what B3 did
    /// before there were rules. `.,;:)` after a name are forgiven.
    pub fn install_default_rules(&mut self, log: &mut Log) {
        let r = |text: &str, isfile: Option<&str>, isdir: Option<&str>, edit: &str| PlumbRule { start: None, lens: None,
            verb: "plumb".into(),
            owner: None, says: Vec::new(),
            unlisted: false,
            tag: false,
            text: Some(text.into()),
            file: None,
            kind: None,
            isfile: isfile.map(String::from),
            isdir: isdir.map(String::from),
            action: RuleAction::Edit(edit.into()),
            win: None, to: None,
        };
        let defaults = [
            r(r"(\S+?):(\d+)(:\d+)?[.,;:)]*", Some("$1"), None, "$1:$2"),
            r(r"(\S+?)[.,;:)]*", Some("$1"), None, "$1"),
            r(r"(\S+?)[.,;:)]*", None, Some("$1"), "$1"),
        ];
        for rule in defaults {
            let (_, e) = log.install_rule(SERVER, -100, rule);
            let _ = self.node.state.apply(Shard::Meta, &e);
        }
        let apex = self_exe().map(|e| shell_quote(&e.display().to_string())).unwrap_or_else(|| "apex".into());
        // a manual page's name, `cat(1)`: the page, read in a window of
        // its own at /man/cat(1), as plan9port's plumbing shows one
        let man = PlumbRule { start: None, lens: None,
            verb: "plumb".into(),
            owner: None, says: Vec::new(),
            unlisted: false,
            tag: false,
            text: Some(r"([A-Za-z0-9_.+\-]+)\(([0-9][A-Za-z0-9]*)\)".into()),
            file: None,
            kind: None,
            isfile: None,
            isdir: None,
            action: RuleAction::Run(format!("MANPAGER=cat man $2 $1 | col -b | {apex} new -scratch '/man/$1($2)'")),
            win: None, to: None,
        };
        let (_, e) = log.install_rule(SERVER, -100, man);
        let _ = self.node.state.apply(Shard::Meta, &e);
        // Clear in a terminal's tools menu (or typed in its tag): the
        // scrollback dropped, through the CLI
        let clear = PlumbRule { start: None, lens: None,
            verb: "Clear".into(),
            owner: None, says: Vec::new(),
            unlisted: false,
            tag: false,
            text: None,
            file: None,
            kind: Some(WinKind::Term),
            isfile: None,
            isdir: None,
            action: RuleAction::Run(format!("{apex} term clear $win")),
            win: None, to: None,
        };
        let (_, e) = log.install_rule(SERVER, -10, clear);
        let _ = self.node.state.apply(Shard::Meta, &e);
        // the tools that come with apex, started when first wanted
        // (ARCHITECTURE.md §5): Preview on the formats it converts as
        // things are, Web and Newweb anywhere
        let tool = |verb: &str, file: Option<&str>, kind: Option<WinKind>, unlisted: bool, name: &str| PlumbRule {
            verb: verb.into(),
            owner: None, says: Vec::new(),
            unlisted,
            tag: false,
            text: None,
            file: file.map(String::from),
            kind,
            isfile: None,
            isdir: None,
            action: RuleAction::Tool(name.into()),
            win: None,
            to: None,
            start: Some(format!("apex tool {name}")),
            lens: None,
        };
        for rule in [
            // (what Preview shows is known by its type: a file's suffix,
            // or what a window with no such name says its text is)
            PlumbRule { says: previewed(), ..tool("Preview", None, Some(WinKind::File), false, "preview") },
            // ⌘↩ on such a file: its preview a lens on it (a claim on the
            // word, so scoped to the files and kind Preview's are)
            // -- the lens `preview`, which those files' tags say they
            // have, so that it is seen that there is another way to
            // see them
            PlumbRule { lens: Some("preview".into()), says: previewed(), ..tool("View", None, Some(WinKind::File), true, "preview") },
            tool("Web", None, None, true, "web"),
            tool("Newweb", None, None, true, "web"),
            // any window's outline, a lens on it to filter and go to
            tool("Outline", None, None, false, "outline"),
        ] {
            let (_, e) = log.install_rule(SERVER, -10, rule);
            let _ = self.node.state.apply(Shard::Meta, &e);
        }
    }

    /// Start a plumb: the first step of walking the rules. The id names
    /// the walk to `plumb_next` when a step's answer comes from elsewhere.
    pub fn plumb_start(&mut self, view: &Node, req: PlumbReq) -> (u64, PlumbStep) {
        let id = self.next_plumb;
        self.next_plumb += 1;
        let dir = req.dir.clone().unwrap_or_else(|| self.dir_of(view, req.ctx));
        let (name, kind) = match req.ctx.at() {
            Some(w) => (view.path_of(w), view.kind_of(w)),
            None => (String::new(), WinKind::File),
        };
        // acme's expand, here where the files are: from the pointer (a
        // click), or over what was swept or selected, the text B3 takes
        // and whether it names a file; the rules see that text
        let mut req = req;
        // what B3 took was swept, or a selection it was in, not expanded
        // from a click: a tool may read the one as "find" and the other
        // as "open"
        let swept = req.verb == "plumb" && req.sel.is_some_and(|s| s.q1 > s.q0);
        let mut file = None;
        let mut trace = Vec::new();
        let mut nothing = false;
        // a name is a file when a window is called it, or there is one
        // on disk from here; `~/` is the home directory (`resolve`)
        let is_file = |n: &str| n.is_empty() || view.at_path(n).is_some() || resolve(&dir, n).exists();
        if let Some(at) = req.at.filter(|_| req.verb == "plumb") {
            if let Ok(buf) = view.state.buffer(at.buffer) {
                let (q0, q1) = req.sel.map(|s| (s.q0, s.q1)).unwrap_or((at.q0, at.q0));
                // a click on a manual page's name, `cat(1)`: all of it
                let man = req.sel.is_none().then(|| {
                    let n = buf.text.line_of(q0);
                    let (s, e) = buf.text.line_range(n)?;
                    let line: Vec<char> = buf.text.slice(s, e).chars().collect();
                    apex_core::expand::man_ref_at(&line, q0 - s).map(|(a, b)| (s + a, s + b))
                });
                // a click on a place's address, `apex://…`: all of it
                let place = req.sel.is_none().then(|| {
                    let n = buf.text.line_of(q0);
                    let (s, e) = buf.text.line_range(n)?;
                    let line: Vec<char> = buf.text.slice(s, e).chars().collect();
                    address_at(&line, q0 - s).map(|(a, b)| (s + a, s + b))
                });
                // or on a window's name, `%12%conversation:3`: all of it
                let named = req.sel.is_none().then(|| {
                    let n = buf.text.line_of(q0);
                    let (s, e) = buf.text.line_range(n)?;
                    let line: Vec<char> = buf.text.slice(s, e).chars().collect();
                    view.reference_at(&line, q0 - s, &|p| resolve(&dir, p).display().to_string()).map(|(a, b)| (s + a, s + b))
                });
                if let Some((a0, a1)) = place.flatten().filter(|(a, b)| address(&buf.text.slice(*a, *b)).is_some()) {
                    req.text = buf.text.slice(a0, a1);
                    req.sel = Some(Span { buffer: at.buffer, q0: a0, q1: a1 });
                    req.alt = None;
                    trace.push(format!("expanded to {:?}: a place", req.text));
                } else if let Some((a0, a1)) = named.flatten() {
                    req.text = buf.text.slice(a0, a1);
                    req.sel = Some(Span { buffer: at.buffer, q0: a0, q1: a1 });
                    req.alt = None;
                    trace.push(format!("expanded to {:?}: a window's name", req.text));
                } else if let Some((m0, m1)) = man.flatten() {
                    req.text = buf.text.slice(m0, m1);
                    req.sel = Some(Span { buffer: at.buffer, q0: m0, q1: m1 });
                    req.alt = None;
                    trace.push(format!("expanded to {:?}: a manual page", req.text));
                } else {
                match apex_core::expand::expand(&buf.text, q0, q1, &is_file) {
                    Some(e) => {
                        req.text = buf.text.slice(e.q0, e.q1);
                        req.sel = Some(Span { buffer: at.buffer, q0: e.q0, q1: e.q1 });
                        req.alt = None;
                        if let Some((fname, addr)) = e.file {
                            let target = if fname.is_empty() { name.clone() } else { resolve(&dir, &fname).display().to_string() };
                            trace.push(format!("expanded to {:?}: the file {target} at {addr:?}", req.text));
                            file = Some((target, addr));
                        } else {
                            trace.push(format!("expanded to {:?}", req.text));
                        }
                    }
                    None => {
                        trace.push("nothing to expand at the pointer".into());
                        nothing = true;
                    }
                }
                }
            }
        } else if req.verb == "plumb" && !req.text.is_empty() {
            // text without a place (a terminal's, `apex plumb`'s): read as
            // acme reads a selection, for a file's name and its address
            let t = apex_core::text::Text::new(&req.text);
            // (a name, though: an address alone has no window of its own
            // here to be in)
            if let Some((fname, addr)) = apex_core::expand::expand(&t, 0, t.len(), &is_file).and_then(|e| e.file).filter(|(f, _)| !f.is_empty()) {
                let target = resolve(&dir, &fname).display().to_string();
                trace.push(format!("the file {target} at {addr:?}"));
                file = Some((target, addr));
            }
        }
        let sel = view.seltext.and_then(|v| view.selected_text(v).ok()).unwrap_or_default();
        let base = Bindings {
            groups: Vec::new(),
            file: name.clone(),
            dir: dir.display().to_string(),
            win: req.ctx.window().map(|w| w.0.to_string()).unwrap_or_default(),
            line: String::new(),
            sel,
        };
        let remaining: Vec<(RuleId, apex_core::state::Rule)> = apex_core::plumb::ordered(&view.state.meta.rules).into_iter().map(|(i, r)| (i, r.clone())).collect();
        // a place's address is apex's own to follow, before any rule: the
        // leader goes there, switching session if it is another's
        if let Some(loc) = address(&req.text).filter(|_| req.verb == "plumb") {
            let dry = req.dry;
            let at = match &loc.pos {
                Pos::Line(n) => format!(":{n}"),
                Pos::Addr(a) => format!(":{a}"),
                Pos::Chars(n, _) => format!(":#{n}"),
                _ => String::new(),
            };
            let session = loc.session.as_deref().unwrap_or("");
            // a path or a window's name (`%7`) as it is written; a bare
            // number is a window's, the older way
            trace.push(if loc.name.starts_with(['/', '%']) { format!("apex: would go to {}{at} in session {session}", loc.name) } else { format!("apex: would go to window {} in session {session}", loc.name) });
            self.plumbs.insert(id, Plumb { req, dir, name, kind, base, remaining: Vec::new(), file: None, trace, failed: false, swept });
            return (id, if dry { self.plumb_trace(id) } else { self.plumb_finish(id, vec![Proposal::Goto { loc }]) });
        }
        // so is a window's name, `%12`, and a face of one, with the
        // address after it: no rule is asked, as none is for a place
        if let Some(found) = reference(view, &req.text, &dir).filter(|_| req.verb == "plumb") {
            let dry = req.dry;
            let step = match found {
                Ok((w, addr)) => {
                    // by its window's number, and its face's name where
                    // it is one: what reads back as this body
                    let place = view.numbered_name(w);
                    let to = match &addr {
                        Some(a) => format!("{place}:{a}"),
                        None => place.clone(),
                    };
                    let said = view.said_of(w);
                    trace.push(if said.is_empty() { format!("apex: would go to {to}") } else { format!("apex: would go to {to} ({said})") });
                    let loc = Loc { session: None, name: place, pos: addr.as_deref().map(address_pos).unwrap_or(Pos::Keep) };
                    // in a terminal the place is shown by its host, which
                    // has its text: scrolled to, where the address is one
                    // it has (what is not found is said, and not gone to)
                    let hosted = matches!(view.pane(w).map(|x| x.body), Some(Body::Term(t)) if self.terms.contains_key(&t));
                    let shown = match &addr {
                        Some(a) if hosted && !dry => self.term_show(view, w.window, a),
                        // a page is gone to by a section of its outline
                        // (`%N:@id`), which its client scrolls it to;
                        // it has no text here for another address
                        Some(a) if !dry && view.pane(w).is_some_and(|x| x.is_page()) => view.page_entry(w, a).map(|_| ()),
                        _ => Ok(()),
                    };
                    self.plumbs.insert(id, Plumb { req, dir, name, kind, base, remaining: Vec::new(), file: None, trace, failed: false, swept });
                    match shown {
                        Err(why) => {
                            self.plumbs.remove(&id);
                            PlumbStep::Refused { props: vec![Proposal::Errors { dir: None, text: format!("{why}\n") }], why }
                        }
                        Ok(()) if dry => self.plumb_trace(id),
                        Ok(()) => self.plumb_finish(id, vec![Proposal::Goto { loc }]),
                    }
                }
                Err(why) => {
                    trace.push(format!("apex: {why}"));
                    let errors = Proposal::Errors { dir: Some(dir.display().to_string()), text: format!("{why}\n") };
                    self.plumbs.insert(id, Plumb { req, dir, name, kind, base, remaining: Vec::new(), file: None, trace, failed: false, swept });
                    if dry {
                        self.plumb_trace(id)
                    } else {
                        self.plumbs.remove(&id);
                        PlumbStep::Refused { props: vec![errors], why }
                    }
                }
            };
            return (id, step);
        }
        if nothing {
            self.plumbs.insert(id, Plumb { req, dir, name, kind, base, remaining: Vec::new(), file, trace, failed: false, swept });
            return (id, if self.plumbs[&id].req.dry { self.plumb_trace(id) } else { self.plumb_finish(id, Vec::new()) });
        }
        self.plumbs.insert(id, Plumb { req, dir, name, kind, base, remaining, file, trace, failed: false, swept });
        let step = self.plumb_advance(view, id);
        (id, step)
    }

    /// The answer to an `Ask`/`AskTool` step: taken (`Ok`) or refused,
    /// after which the walk goes on.
    pub fn plumb_next(&mut self, view: &Node, id: u64, outcome: Result<(), String>) -> PlumbStep {
        if let Some(p) = self.plumbs.get_mut(&id) {
            match outcome {
                Ok(()) => {
                    p.trace.push("taken".into());
                    return self.plumb_finish(id, Vec::new());
                }
                Err(e) => p.trace.push(format!("refused: {e}")),
            }
        }
        self.plumb_advance(view, id)
    }

    /// A step that did not answer at all: no tool there, no answer in
    /// time, a client that could not. The walk goes on to the next rule,
    /// but a word apex knows will not fall through to apex's own meaning
    /// afterwards -- silence is not a decision, and Get would reload a
    /// generated window over a tool that merely died.
    pub fn plumb_failed(&mut self, view: &Node, id: u64, why: String) -> PlumbStep {
        if let Some(p) = self.plumbs.get_mut(&id) {
            p.failed = true;
            p.trace.push(format!("failed: {why}"));
        }
        self.plumb_advance(view, id)
    }

    /// Verb execs (a rule's word in a tag, B2'd) found by `poll_execs`,
    /// to be started by the host.
    pub fn take_plumb_starts(&mut self) -> Vec<PlumbReq> {
        std::mem::take(&mut self.plumb_starts)
    }

    pub fn peek_plumb_starts(&self) -> &[PlumbReq] {
        &self.plumb_starts
    }

    fn plumb_finish(&mut self, id: u64, mut props: Vec<Proposal>) -> PlumbStep {
        let Some(p) = self.plumbs.remove(&id) else { return PlumbStep::Done(props) };
        if let Some(exec) = p.req.exec {
            if !p.req.dry {
                props.push(Proposal::Status { ctx: p.req.ctx, exec, status: ExecStatusOp::Done });
            }
        }
        PlumbStep::Done(props)
    }

    fn plumb_advance(&mut self, view: &Node, id: u64) -> PlumbStep {
        loop {
            let Some(p) = self.plumbs.get_mut(&id) else { return PlumbStep::Done(Vec::new()) };
            if p.remaining.is_empty() {
                break;
            }
            let (rid, rule) = p.remaining.remove(0);
            let r = &rule.rule;
            if r.verb != p.req.verb {
                continue;
            }
            if p.req.edit_only && !matches!(r.action, RuleAction::Edit(_)) {
                continue;
            }
            let owner = if rule.attachment == SERVER { "session".to_string() } else { view.state.meta.attachments.get(&rule.attachment).map(|a| a.name.clone()).unwrap_or_else(|| rule.attachment.to_string()) };
            let who = format!("{rid} ({owner}, p{})", rule.priority);
            let pw = p.req.ctx.at();
            if !r.applies_to(&p.name, p.kind, pw, pw.map_or(apex_core::plumb::Said::none(), |w| view.says_of(w))) {
                p.trace.push(format!("{who}: not this window"));
                continue;
            }
            let Some(groups) = r.match_text(&p.req.text) else {
                p.trace.push(format!("{who}: text does not match"));
                continue;
            };
            let mut b = p.base.clone();
            b.groups = groups;
            if let Some(t) = &r.isfile {
                let path = resolve(&p.dir, &expand(t, &b));
                if !path.is_file() {
                    p.trace.push(format!("{who}: {} is not a file", path.display()));
                    continue;
                }
            }
            if let Some(t) = &r.isdir {
                let path = resolve(&p.dir, &expand(t, &b));
                if !path.is_dir() {
                    p.trace.push(format!("{who}: {} is not a directory", path.display()));
                    continue;
                }
            }
            let dry = p.req.dry;
            let (ctx, dir) = (p.req.ctx, p.dir.clone());
            match &r.action {
                RuleAction::Edit(t) => {
                    let target = expand(t, &b);
                    let (path, line) = split_line(&target);
                    let full = resolve(&dir, &path);
                    // (asked dry too: a rule that would not take it is not
                    // what would happen)
                    if !full.exists() {
                        p.trace.push(format!("{who}: {target}: no such file"));
                        continue;
                    }
                    if dry {
                        p.trace.push(format!("{who}: would open {target}"));
                        return self.plumb_trace(id);
                    }
                    p.trace.push(format!("{who}: opened {target}"));
                    let loc = Loc { session: None, name: full.display().to_string(), pos: line.map(Pos::Line).unwrap_or(Pos::Keep) };
                    return self.plumb_finish(id, vec![Proposal::Goto { loc }]);
                }
                RuleAction::Run(t) => {
                    let cmd = expand(t, &b);
                    if dry {
                        p.trace.push(format!("{who}: would run {cmd}"));
                        return self.plumb_trace(id);
                    }
                    p.trace.push(format!("{who}: ran {cmd}"));
                    let stdin = if b.sel.is_empty() { None } else { Some(b.sel.clone()) };
                    let exec = p.req.exec;
                    let errdir = Some(dir.display().to_string());
                    let env = self.command_env(view, ctx);
                    let name = command_name(&cmd);
                    self.spawn_shell_as(name, ctx, exec, cmd, dir, stdin, ShellMode::Errors { dir: errdir }, env);
                    // the shell reports the status when it is done
                    self.plumbs.remove(&id);
                    return PlumbStep::Done(Vec::new());
                }
                RuleAction::Client { verb, args } => {
                    let args = expand(args, &b);
                    if dry {
                        p.trace.push(format!("{who}: would ask the client to {verb} {args}"));
                        return self.plumb_trace(id);
                    }
                    p.trace.push(format!("{who}: asked the client to {verb} {args}"));
                    return PlumbStep::Ask(Proposal::ClientDo { verb: verb.clone(), args });
                }
                RuleAction::Tool(name) => {
                    if dry {
                        p.trace.push(format!("{who}: would ask {name}"));
                        return self.plumb_trace(id);
                    }
                    p.trace.push(format!("{who}: asked {name}"));
                    let (verb, text, at, sel) = (p.req.verb.clone(), p.req.text.clone(), p.req.at, p.req.sel);
                    let (swept, word) = (p.swept, p.req.word);
                    return PlumbStep::AskTool { tool: name.clone(), rule: rid, ctx, verb, text, dir: dir.display().to_string(), groups: b.groups.clone(), at, sel, swept, word };
                }
            }
        }
        // no rule took it
        let Some(p) = self.plumbs.get_mut(&id) else { return PlumbStep::Done(Vec::new()) };
        if let Some((word, span)) = p.req.alt.take() {
            // acme's expand: the word, now that the longer text found nothing
            p.trace.push(format!("nothing took {:?}: as the word {word:?}", p.req.text));
            p.req.text = word;
            p.req.sel = Some(span);
            p.remaining = apex_core::plumb::ordered(&view.state.meta.rules).into_iter().map(|(i, r)| (i, r.clone())).collect();
            return self.plumb_advance(view, id);
        }
        if p.req.dry {
            p.trace.push(if p.req.verb == "plumb" { "no rule: Look".into() } else { format!("no rule takes {}", p.req.verb) });
            return self.plumb_trace(id);
        }
        let (ctx, text, verb, edit_only, dir) = (p.req.ctx, p.req.text.clone(), p.req.verb.clone(), p.req.edit_only, p.dir.clone());
        let exec = p.req.exec;
        if edit_only {
            // B: a window named anywhere (session.N, a line after), else
            // the text as a path
            if let Some(loc) = global_window(&text).or_else(|| address(&text)) {
                return self.plumb_finish(id, vec![Proposal::Goto { loc }]);
            }
            let (path, line) = split_line(&text);
            let full = resolve(&dir, &path);
            let prop = if full.exists() {
                Proposal::Goto { loc: Loc { session: None, name: full.display().to_string(), pos: line.map(Pos::Line).unwrap_or(Pos::Keep) } }
            } else {
                Proposal::Errors { dir: Some(dir.display().to_string()), text: format!("{text}: no such file\n") }
            };
            return self.plumb_finish(id, vec![prop]);
        }
        if verb == "plumb" {
            let p = &self.plumbs[&id];
            let reverse = p.req.reverse;
            if let Some((target, addr)) = p.file.clone() {
                // acme's look3: a file name opens the file at its address
                let pos = address_pos(&addr);
                return self.plumb_finish(id, vec![Proposal::Goto { loc: Loc { session: None, name: target, pos } }]);
            }
            // B3 on a terminal's or a page's own text, not a tag's (a tag
            // click brings its spans): looked for where it is, the client
            // finding it in the terminal's history or the page
            // (`found_by_client`). Any other window with no text of its
            // own has nothing to look in, and the last text selected
            // elsewhere (seltext, where acme would search) is another
            // window's business
            let from_grid = p.req.at.is_none()
                && p.req.sel.is_none()
                && view.found_by_client(ctx).is_none()
                && ctx.at().and_then(|w| view.pane(w)).is_some_and(|x| !matches!(x.body, Body::Text(_)));
            if from_grid {
                self.plumbs.remove(&id);
                return PlumbStep::Refused { props: Vec::new(), why: format!("no rule takes {text:?}") };
            }
            let why = format!("no rule takes {text:?}: looked for it instead");
            return match self.plumb_finish(id, vec![Proposal::Look { ctx, text, reverse }]) {
                PlumbStep::Done(props) => PlumbStep::Refused { props, why },
                step => step,
            };
        }
        // every rule declined a word apex has its own meaning for: that
        // meaning is the last step of the walk, as opening the file is
        // for B3 (§6.2). The exec is performed again, plainly this time.
        // So is a command every rule for every command here declined:
        // the tool wanted only some of them, and the rest run as they
        // would anywhere else.
        let failed = self.plumbs.get(&id).is_some_and(|p| p.failed);
        if let Some(exec) = exec {
            if (apex_core::plumb::is_builtin(&verb) || verb == apex_core::plumb::EXEC) && !failed {
                self.plumbs.remove(&id);
                self.plain.insert((ctx, exec));
                self.performed.remove(&(ctx, exec));
                return PlumbStep::Done(Vec::new());
            }
        }
        let mut props = vec![Proposal::Errors { dir: Some(dir.display().to_string()), text: format!("{verb}: no rule takes it here\n") }];
        if let Some(exec) = exec {
            props.push(Proposal::Status { ctx, exec, status: ExecStatusOp::Failed(format!("{verb}: no rule")) });
        }
        self.plumbs.remove(&id);
        PlumbStep::Refused { props, why: format!("{verb}: no rule takes it here") }
    }

    fn plumb_trace(&mut self, id: u64) -> PlumbStep {
        let lines = self.plumbs.remove(&id).map(|p| p.trace).unwrap_or_default();
        PlumbStep::Trace(lines)
    }

    /// A rule's verb, B2'd in a window: the request that walks the rules
    /// with that verb, if any rule offers it there.
    fn verb_request(&self, view: &Node, ctx: ExecCtx, seq: Seq, text: &str, from: Option<Span>) -> Option<PlumbReq> {
        let mut words = text.split_whitespace();
        let verb = words.next()?;
        let cw = ctx.at();
        let (name, kind) = match cw {
            Some(w) => (view.path_of(w), view.kind_of(w)),
            None => (String::new(), WinKind::File),
        };
        let owner = cw.map_or(apex_core::plumb::Said::none(), |w| view.says_of(w));
        let offered = apex_core::plumb::offers_verb(&view.state.meta.rules, verb, &name, kind, cw, owner);
        // no rule offers the word: a rule for every command here (win's
        // exec) takes the whole line
        let (verb, rest) = if offered {
            (verb, text[verb.len()..].trim().to_string())
        } else if apex_core::plumb::offers_verb(&view.state.meta.rules, apex_core::plumb::EXEC, &name, kind, cw, owner) {
            (apex_core::plumb::EXEC, text.trim().to_string())
        } else {
            return None;
        };
        // a verb acts on the window's dot
        let at = cw.and_then(|w| view.view_buffer(w.view()).ok().and_then(|b| view.selection(w.view()).ok().map(|(q0, q1)| Span { buffer: b, q0, q1 })));
        // and where the word was, in the window's text
        let word = cw.and_then(|w| from.filter(|s| view.view_buffer(w.view()).is_ok_and(|b| b == s.buffer)));
        Some(PlumbReq { ctx, text: rest, dir: None, verb: verb.to_string(), edit_only: false, dry: false, exec: Some(seq), at, sel: None, alt: None, reverse: false, word })
    }

}

/// The Edit commands that only read, which are all a terminal's text
/// takes (`Server::term_edit`): a bare address, `p` and `=`, the loops
/// and guards round them, and a block of them. And `k`, which writes a
/// mark and no text: nothing a reader of the terminal sees is changed
/// by it.
pub const TERM_READS: &[char] = &['\n', 'p', '=', 'k', 'x', 'y', 'g', 'v', '{'];

/// What an Edit program that would write to a terminal is told.
pub const TERM_READ_ONLY: &str = "Edit: a terminal is read, not written";

/// The position an address after a name's colon means. A line (`12`)
/// and a character (`#12`) are positions of their own, as they were
/// when they were all that was read; what follows a line number's colon
/// (`12:3`, a column) is ignored, as acme's `address` stops there. Any
/// other Edit address (`12,40`, `/re/`, `$`) goes as it is written, to
/// be evaluated where it lands (`Pos::Addr`); `12-40` is read as
/// `12,40`. What is no address leaves the selection alone.
fn address_pos(addr: &str) -> Pos {
    let digits = |s: &str| s.chars().take_while(|c| c.is_ascii_digit()).collect::<String>();
    let line = digits(addr);
    if !line.is_empty() && matches!(addr[line.len()..].chars().next(), None | Some(':')) {
        return line.parse().map(Pos::Line).unwrap_or(Pos::Keep);
    }
    if let Some(rest) = addr.strip_prefix('#') {
        if !rest.is_empty() && digits(rest) == rest {
            return rest.parse().map(|n| Pos::Chars(n, n)).unwrap_or(Pos::Keep);
        }
    }
    // `12-40`, as a range of lines is written everywhere but in Edit
    // (where it is line 12 and then 40 lines back): lines 12 to 40
    if let Some((from, to)) = addr.split_once('-') {
        if let (true, true, Ok(a), Ok(b)) = (digits(from) == from, digits(to) == to, from.parse::<usize>(), to.parse::<usize>()) {
            if b >= a {
                return Pos::Addr(format!("{a},{b}"));
            }
        }
    }
    if apex_core::names::is_address(addr) {
        return Pos::Addr(addr.to_string());
    }
    // (not an address as it stands: the number it starts with, if any)
    match addr.strip_prefix('#') {
        Some(rest) => digits(rest).parse().map(|n| Pos::Chars(n, n)).unwrap_or(Pos::Keep),
        None => line.parse().map(Pos::Line).unwrap_or(Pos::Keep),
    }
}

/// `text` read as a reference that only apex can follow -- a window by
/// its number, `%12`, or a face of a window, `%12%conversation`,
/// `notes.md%preview`, with the address after it -- written in `dir`:
/// the body it names and its address, or what was not found. None for
/// anything else: a path (the rules' to take, and then a file to open),
/// a path whose own name ends in `%word` (it is a window's name, or a
/// file's on disk), and a `%word` after what is neither a window nor a
/// file (prose: `100%sure`).
fn reference(view: &Node, text: &str, dir: &Path) -> Option<Result<(FaceRef, Option<String>), String>> {
    use apex_core::names::{parse, Base, Named};
    let r = parse(text).ok().filter(|r| r.session.is_none() && r.is_window())?.rooted(|p| resolve(dir, p).display().to_string());
    if let Some(l) = r.literal() {
        if view.window_at(&l).is_some() || Path::new(&l).exists() {
            return None;
        }
    }
    if let Base::Path(p) = &r.base {
        if view.window_at(p).is_none() && !Path::new(p).exists() {
            return None;
        }
    }
    let addr = r.address.map(str::to_string);
    Some(match view.resolve_name(&r) {
        Ok(Named::Window(w)) => Ok((w, addr)),
        Ok(Named::File(p)) => Err(format!("no window {p}")),
        Err(why) => Err(why),
    })
}

/// `session.N` or `session.N:line`, a window named anywhere: the
/// session by id or a prefix of it (hex and dashes, four or more), the
/// window by id.
pub fn global_window(text: &str) -> Option<Loc> {
    let (rest, line) = match text.rsplit_once(':') {
        Some((r, l)) if l.chars().all(|c| c.is_ascii_digit()) && !l.is_empty() => (r, l.parse().ok()),
        _ => (text, None),
    };
    let (session, win) = rest.rsplit_once('.')?;
    // (`session.%N` too: a window's name as commands print it)
    let win: u64 = win.strip_prefix('%').unwrap_or(win).parse().ok()?;
    if session.len() < 4 || !session.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return None;
    }
    Some(Loc { session: Some(session.to_string()), name: win.to_string(), pos: line.map(Pos::Line).unwrap_or(Pos::Keep) })
}

/// The scheme of a place's address (`address`).
pub const ADDRESS: &str = "apex://";

/// A place written down, in any session the app knows: the session by
/// its id (or a prefix of it, four or more), and then a name and an
/// address as anywhere (`apex_core::names`): a window by its number,
/// `apex://SESSION/%N`, a file by its path on the session's host,
/// `apex://SESSION/abs/path`, either with faces (`%N%conversation`) and
/// an address after a colon (`address_pos`). The first form of a
/// window's, `apex://SESSION/#N[:LINE]`, is still read.
pub fn address(text: &str) -> Option<Loc> {
    let r = apex_core::names::parse(text).ok()?;
    let session = Some(r.session?.to_string());
    let pos = r.address.map(address_pos).unwrap_or(Pos::Keep);
    Some(Loc { session, name: r.name(), pos })
}

/// The address a click at `at` in `line` is on, if it is on one: from
/// its scheme to the next blank, less what closes a sentence or a
/// bracket round it.
pub fn address_at(line: &[char], at: usize) -> Option<(usize, usize)> {
    let blank = |c: &char| c.is_whitespace();
    let at = at.min(line.len());
    let start = line[..at].iter().rposition(blank).map_or(0, |i| i + 1);
    let end = line[at..].iter().position(blank).map_or(line.len(), |i| at + i);
    let token: String = line[start..end].iter().collect();
    let s = token.find(ADDRESS)?;
    let from = start + token[..s].chars().count();
    let mut to = end;
    while to > from && ".,;:!?)]}>\"'`".contains(line[to - 1]) {
        to -= 1;
    }
    (from <= at && at <= to && to > from + ADDRESS.len()).then_some((from, to))
}

fn split_line(target: &str) -> (String, Option<usize>) {
    match target.rsplit_once(':') {
        Some((p, l)) if !p.is_empty() && !l.is_empty() && l.chars().all(|c| c.is_ascii_digit()) => (p.to_string(), l.parse().ok()),
        _ => (target.to_string(), None),
    }
}

/// A plumb, or a verb, to walk the rules with.
#[derive(Clone, Debug)]
pub struct PlumbReq {
    pub ctx: ExecCtx,
    /// The plumbed text, or a verb's arguments.
    pub text: String,
    /// The directory, when the context has none of its own to trust (a
    /// terminal's cwd, `apex plumb` from a shell).
    pub dir: Option<PathBuf>,
    /// `plumb` for B3; a rule's word otherwise.
    pub verb: String,
    /// Plan 9's `B`: only rules that open in the session.
    pub edit_only: bool,
    /// Only say what would happen.
    pub dry: bool,
    /// The exec entry a verb came from, for its status.
    pub exec: Option<Seq>,
    /// Where the pointer or dot was, and what was expanded or swept.
    pub at: Option<Span>,
    pub sel: Option<Span>,
    /// The word within `text`: acme's `expand` tries the file-name
    /// expansion first and, should nothing take it, the word.
    pub alt: Option<(String, Span)>,
    /// shift-B3: the Look at the end runs backwards.
    pub reverse: bool,
    /// A verb B2 took from the window's text: where it was.
    pub word: Option<Span>,
}

/// One step of a plumb walk, for the host to carry out.
#[derive(Debug)]
pub enum PlumbStep {
    /// Finished: these proposals carry the outcome.
    Done(Vec<Proposal>),
    /// Finished, but no rule took the text: what is done instead (a
    /// Look, a line in +Errors) and why, for whoever asked (`apex plumb`
    /// exits with it; `xdg-open` reports it).
    Refused { props: Vec<Proposal>, why: String },
    /// Ask the leader (a UI) to do this; `plumb_next` with the answer.
    Ask(Proposal),
    /// Ask this tool; `plumb_next` with its answer, or refusal after a
    /// second of silence.
    AskTool { tool: String, rule: RuleId, ctx: ExecCtx, verb: String, text: String, dir: String, groups: Vec<String>, at: Option<Span>, sel: Option<Span>, swept: bool, word: Option<Span> },
    /// A dry run's report.
    Trace(Vec<String>),
}

struct Plumb {
    req: PlumbReq,
    dir: PathBuf,
    name: String,
    kind: WinKind,
    base: Bindings,
    /// The expansion named a file (resolved) with this address text:
    /// opened when no rule takes the text (acme's look3 after plumbing).
    file: Option<(String, String)>,
    remaining: Vec<(RuleId, apex_core::state::Rule)>,
    trace: Vec<String>,
    /// A step neither took the word nor declined it: it never answered.
    failed: bool,
    /// B3 took what was swept (or a selection), not a click's expansion.
    swept: bool,
}

impl Server {
}

/// In-process convenience: apply proposals through the leader, reporting
/// failures to the column's `+Errors`.
pub fn perform(node: &mut Node, log: &mut Log, props: Vec<Proposal>) -> Option<WindowId> {
    let mut made = None;
    for p in props {
        match proposal::apply(node, log, p) {
            Ok(w) => made = w.or(made),
            Err(e) => eprintln!("proposal: {e}"),
        }
    }
    made
}

/// Where a shell command's output goes, for the session's record.
fn proc_out(m: &ShellMode) -> ProcOut {
    match m {
        ShellMode::Errors { dir } => ProcOut::Errors { dir: dir.clone() },
        ShellMode::Output { dir, .. } => ProcOut::Output { dir: dir.clone() },
        ShellMode::Replace { buffer, .. } => ProcOut::Buffer(*buffer),
    }
}

/// A time (seconds since the epoch) as apex says it to people, at the
/// resolution that tells it apart: the time of day within a day
/// (`3:04PM`, Go's time.Kitchen), the weekday and the time within a
/// week (`Mon3:04PM`), the date beyond it (`2Jan06`). In this machine's
/// zone, the one the day is being had in.
pub fn when(t: u64) -> String {
    when_at(t, now_secs())
}

/// A command as its prompt's line reads (`PromptMark::cmd`, when the
/// shell does not say it): the last line with anything on it, the prompt
/// before it left off -- up to the last of the usual prompts' ends.
pub fn command_read(text: &str) -> Option<String> {
    // (a space after it, as a prompt with nothing typed after it ends)
    let line = format!("{} ", text.lines().rev().map(str::trim_end).find(|l| !l.trim().is_empty())?);
    let line = line.as_str();
    let cut = ["$ ", "% ", "❯ ", "> ", "# ", "→ ", "λ ", "; "].iter().filter_map(|p| line.rfind(p).map(|i| i + p.len())).max();
    let cmd = match cut {
        Some(i) => &line[i..],
        None => line,
    };
    Some(cmd.trim().to_string()).filter(|c| !c.is_empty())
}

/// When a command began, as Manifold says it: within the hour how long
/// ago ("4m ago", "just now"), within the day its time ("4:05pm"), within
/// the week its day and time ("Wed 4:05pm"), else its date ("2 Jan 2026").
/// Milliseconds since the epoch.
pub fn began(t_ms: u64, now_ms: u64) -> String {
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let ago = now_ms.saturating_sub(t_ms) / 1000;
    if ago < 60 {
        return "just now".into();
    }
    if ago < 3600 {
        return format!("{}m ago", ago / 60);
    }
    let secs = (t_ms / 1000) as libc::time_t;
    // SAFETY: tm is a plain struct localtime_r fills in
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&secs, &mut tm) }.is_null() {
        return String::new();
    }
    let clock = format!("{}:{:02}{}", if tm.tm_hour % 12 == 0 { 12 } else { tm.tm_hour % 12 }, tm.tm_min, if tm.tm_hour < 12 { "am" } else { "pm" });
    match ago {
        d if d > 7 * 24 * 3600 => format!("{} {} {}", tm.tm_mday, MONTHS[(tm.tm_mon as usize).min(11)], tm.tm_year + 1900),
        d if d > 18 * 3600 => format!("{} {clock}", DAYS[(tm.tm_wday as usize).min(6)]),
        _ => clock,
    }
}

/// A while, as Manifold says one: "40ms", "3.2s", "15s", "2m 52s",
/// "1h 4m", "2d 3h".
pub fn took(ms: u64) -> String {
    let s = ms / 1000;
    match ms {
        m if m < 1000 => format!("{m}ms"),
        m if m < 10_000 => format!("{:.1}s", m as f64 / 1000.),
        _ if s < 60 => format!("{s}s"),
        _ if s < 3600 => format!("{}m {}s", s / 60, s % 60),
        _ if s < 86_400 => format!("{}h {}m", s / 3600, (s % 3600) / 60),
        _ => format!("{}d {}h", s / 86_400, (s % 86_400) / 3600),
    }
}

/// A command's run in a line, as Manifold's outline says it: when it
/// began, then how it went -- "18m ago › took 2m 52s", "4:05pm › failed
/// after 5.0s (exit 2)", "just now › running".
pub fn run_said(m: &apex_core::PromptMark, now_ms: u64) -> Option<String> {
    run_said_of(m.started, m.ended, m.exit, now_ms)
}

/// `run_said` of a run's parts: when it began and ended, and its status
/// (a prompt mark's, or a text outline's command, win's).
pub fn run_said_of(started: Option<u64>, ended: Option<u64>, exit: Option<i32>, now_ms: u64) -> Option<String> {
    let start = started?;
    let how = match (ended, exit) {
        (None, _) => "running".to_string(),
        (Some(e), Some(x)) if x != 0 => format!("failed after {} (exit {x})", took(e.saturating_sub(start))),
        (Some(e), _) => format!("took {}", took(e.saturating_sub(start))),
    };
    Some(format!("{} › {how}", began(start, now_ms)))
}

/// `when`, as it would be said at `now`.
pub fn when_at(t: u64, now: u64) -> String {
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let secs = t as libc::time_t;
    // SAFETY: tm is a plain struct localtime_r fills in
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&secs, &mut tm) }.is_null() {
        return String::new();
    }
    let clock = format!("{}:{:02}{}", if tm.tm_hour % 12 == 0 { 12 } else { tm.tm_hour % 12 }, tm.tm_min, if tm.tm_hour < 12 { "AM" } else { "PM" });
    match now.saturating_sub(t) {
        d if d > 7 * 24 * 3600 => format!("{}{}{:02}", tm.tm_mday, MONTHS[(tm.tm_mon as usize).min(11)], (tm.tm_year + 1900).rem_euclid(100)),
        d if d > 24 * 3600 => format!("{}{clock}", DAYS[(tm.tm_wday as usize).min(6)]),
        _ => clock,
    }
}

impl Server {
    /// Change the session's current directory to `dir` (absolute, or
    /// relative to the one it has): where commands from the top row run
    /// and terminals start from now on. The record to append, or why not.
    pub fn cd(&mut self, dir: &str) -> Result<MetaOp, String> {
        let path = resolve(&self.cwd, dir);
        if !path.is_dir() {
            return Err(format!("cd: {}: not a directory", path.display()));
        }
        self.cwd = path.clone();
        Ok(MetaOp::Cwd { host: term::sysname(), dir: with_slash(&path) })
    }

    /// The session's place as it is: its record, for a session just made.
    pub fn place(&self) -> MetaOp {
        MetaOp::Cwd { host: term::sysname(), dir: with_slash(&self.cwd) }
    }
}

/// The program waiting on this process: the first of its ancestors that
/// is not a shell (git, which runs $EDITOR through `sh -c`), by the last
/// part of its command's name. None when only shells are found.
pub fn waiting_program() -> Option<String> {
    // SAFETY: a plain query
    let mut pid = unsafe { libc::getppid() } as u32;
    for _ in 0..6 {
        let out = Command::new("ps").args(["-o", "ppid=,comm=", "-p", &pid.to_string()]).output().ok()?;
        let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let (ppid, comm) = line.split_once(char::is_whitespace)?;
        let name = comm.trim().rsplit('/').next().unwrap_or("").trim_start_matches('-').to_string();
        if name.is_empty() {
            return None;
        }
        if !matches!(name.as_str(), "sh" | "bash" | "zsh" | "dash" | "ksh" | "fish" | "rc" | "tcsh" | "csh" | "env") {
            return Some(name);
        }
        pid = ppid.trim().parse().ok()?;
        if pid <= 1 {
            return None;
        }
    }
    None
}

/// Set when SIGINT, SIGTERM or SIGHUP has come, once `catch_interrupts`
/// is called: for a command that waits to undo what it did first.
pub static INTERRUPTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// From now on, SIGINT, SIGTERM and SIGHUP set `INTERRUPTED` rather than
/// end the process.
pub fn catch_interrupts() {
    extern "C" fn caught(_: libc::c_int) {
        INTERRUPTED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    // SAFETY: the handler only stores to an atomic, which is
    // async-signal-safe
    unsafe {
        for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            libc::signal(sig, caught as extern "C" fn(libc::c_int) as libc::sighandler_t);
        }
    }
}

/// A directory's path with its slash, as a directory's window has it.
fn with_slash(p: &Path) -> String {
    let s = p.display().to_string();
    if s.ends_with('/') { s } else { format!("{s}/") }
}

/// Now, in seconds since the epoch.
fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn mode_dir(m: &ShellMode) -> Option<String> {
    match m {
        ShellMode::Errors { dir } | ShellMode::Output { dir, .. } | ShellMode::Replace { dir, .. } => dir.clone(),
    }
}

/// How a command ended, as a number, of what its wait message says
/// (`exit`: empty for one that ended well, else acme's `exit status N`,
/// or a signal's name): 0, the status, or 1 for an end that has none.
fn exit_code(exit: &str) -> i32 {
    if exit.is_empty() {
        return 0;
    }
    exit.split(|c: char| !c.is_ascii_digit()).find(|s| !s.is_empty()).and_then(|n| n.parse().ok()).filter(|n| *n != 0).unwrap_or(1)
}

pub fn column_of(leader: &Node, ctx: ExecCtx) -> Result<ColumnId, String> {
    match ctx {
        ExecCtx::Window(w) | ExecCtx::Face(w, _) => leader.column_of(w).map_err(|e| e.to_string()),
        ExecCtx::Column(c) => Ok(c),
        ExecCtx::Top => leader.state.layout.cols.first().map(|c| c.id).ok_or_else(|| "no column".to_string()),
    }
}

/// A terminal's records changed (OSC 7501): carried in its shard, and
/// the window marked from them -- its handle at work (filled as far as
/// a working record says, the terminal's bar with it) while one is at
/// work; a notification when the most pressing becomes one wanting the
/// user (blocked, failed, or done and not yet seen), lowered when none
/// does.
fn status_marks(node: &mut Node, log: &mut Log, id: TermId, h: &mut term::TermHost, w: Option<WindowId>, props: &mut Vec<Proposal>) {
    use apex_core::status::State;
    let records = h.status.sorted();
    let summary = apex_core::status::summary(&records);
    let said = apex_core::status::top(&records).map(|r| {
        // a working one's progress the root's first, as the handle's
        let progress = if r.state == State::Working { summary.and_then(|s| s.1) } else { None };
        (r.state, r.kind, progress, apex_core::status::said(r))
    });
    let _ = node.append(log, Shard::Term(id), Op::Term(TermOp::Status { records }));
    let working = records_working(&summary);
    if working != h.status_marked {
        h.status_marked = working;
        let _ = node.append(log, Shard::Term(id), Op::Term(TermOp::Progress { going: working.0, at: working.1 }));
    }
    // the window's status: the most pressing record's, as it changes --
    // its state, what it waits on, how far along, its message
    if said != h.status_said {
        if let Some(w) = w {
            let status = said.clone().map(|(state, kind, progress, msg)| term_status(state, kind, progress, msg));
            props.push(Proposal::SetStatus { window: w.into(), status });
        }
        h.status_said = said;
    }
}

/// A terminal's window's status, as the session says it (`SERVER`'s:
/// here as long as the session is), from now.
fn term_status(state: apex_core::status::State, kind: Option<apex_core::status::Kind>, progress: Option<u8>, msg: Option<String>) -> apex_core::WindowStatus {
    apex_core::WindowStatus { state, kind, progress, msg, by: SERVER, since: now_secs() }
}

/// A terminal's window's status set to `status` -- or, none, taken away
/// when it was the terminal's to take (a tool's is the tool's).
fn terms_status(view: &Node, w: WindowId, status: Option<apex_core::WindowStatus>) -> Option<Proposal> {
    if status.is_none() && !view.status_of(w).is_some_and(|s| s.by == SERVER) {
        return None;
    }
    Some(Proposal::SetStatus { window: w.into(), status })
}

/// At work, and how far along, by a terminal's records' summary.
fn records_working(summary: &Option<(apex_core::status::State, Option<u8>)>) -> (bool, Option<u8>) {
    match summary {
        Some((apex_core::status::State::Working, at)) => (true, *at),
        _ => (false, None),
    }
}

/// Resolve a user-typed path against a directory, expanding `~`.
pub fn resolve(dir: &Path, name: &str) -> PathBuf {
    let p = if let Some(rest) = name.strip_prefix("~/") {
        PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(rest)
    } else {
        PathBuf::from(name)
    };
    let p = if p.is_absolute() { p } else { dir.join(p) };
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Run `sh -c cmd` in `dir`, feeding `input` on stdin. Returns (stdout, stderr).
pub fn shell(cmd: &str, dir: &Path, input: Option<String>) -> (String, String) {
    let (out, err, _) = shell_tracked(cmd, dir, input, None);
    (out, err)
}

/// The shell commands run with, as acme's `runproc`: `$acmeshell` if
/// set, else `rc` (ours, beside us, in `~/.apex/bin`, or on the PATH),
/// else `sh`.
pub fn command_shell() -> String {
    if let Ok(s) = std::env::var("acmeshell") {
        if !s.is_empty() {
            return s;
        }
    }
    let mut candidates = Vec::new();
    if let Some(exe) = self_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("rc"));
            // a dev tree: target/rc-host/bin/rc beside target/release or target/debug/deps
            for up in 1..=3 {
                let mut d = dir.to_path_buf();
                for _ in 0..up {
                    d = match d.parent() {
                        Some(p) => p.to_path_buf(),
                        None => break,
                    };
                }
                candidates.push(d.join("rc-host/bin/rc"));
            }
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        candidates.push(PathBuf::from(home).join(".apex/bin/rc"));
    }
    if let Some(p) = candidates.into_iter().find(|p| p.is_file()) {
        return p.to_string_lossy().to_string();
    }
    if let Some(path) = std::env::var_os("PATH") {
        if std::env::split_paths(&path).any(|d| d.join("rc").is_file()) {
            return "rc".into();
        }
    }
    "sh".into()
}

/// The variables a shell keeps for itself, no part of what a profile
/// means to set: rc's, then sh's.
const SHELL_OWN: &[&str] = &["0", "*", "cflag", "pid", "status", "bqstatus", "apid", "ifs", "prompt", "home", "path", "rcname", "PLAN9", "_", "PWD", "OLDPWD", "SHLVL"];

/// The whole environment a command started with `env` gets: this
/// process's, less what `runproc` clears, with `env` on top.
fn child_env(env: &[(String, String)]) -> Vec<(String, String)> {
    let mut all: Vec<(String, String)> = std::env::vars_os().map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned())).filter(|(k, _)| !["acmeaddr", "winid", "%", "samfile"].contains(&k.as_str())).collect();
    for (k, v) in env {
        match all.iter_mut().find(|(n, _)| n == k) {
            Some(e) => e.1 = v.clone(),
            None => all.push((k.clone(), v.clone())),
        }
    }
    all
}

/// A terminal proposed, its shell not started until its window exists.
struct PendingTerm {
    dir: PathBuf,
    cmd: Option<String>,
    shell: Option<String>,
    cols: u16,
    rows: u16,
    scrollback: usize,
    /// What it shows before its shell's first word (`restored_prelude`).
    prelude: Vec<u8>,
    /// Restored: the program to start again in it (program resume).
    resume: Option<apex_core::dump::DumpResume>,
}

/// How long a restored terminal's shell is given to prompt before what it
/// is to resume starts anyway (a shell that marks no prompts, OSC 133).
const RESUME_FALLBACK: std::time::Duration = std::time::Duration::from_secs(2);

/// A program's resume report (OSC 7577) to terminal `h`, its body as it
/// came: believed or not, and taken or not, as the spec says -- forged
/// or out of its time, nothing changes; genuine but not to be taken (a
/// command the session's `Resume.programs` does not name, a process not
/// the user's or not on this terminal), the terminal's record goes.
/// Whether the record changed.
fn resume_report(h: &mut term::TermHost, body: &str, programs: &str) -> bool {
    // SAFETY: geteuid only reads
    if unsafe { libc::geteuid() } == 0 {
        return false; // root takes no reports
    }
    let report = match resume::parse(body, &h.resume_token, resume::now()) {
        Ok(r) => r,
        Err(resume::Reject::Forged | resume::Reject::Stale) => return false,
        Err(resume::Reject::Unacceptable(_)) => return h.resume.take().is_some(),
    };
    // a report earlier than the last taken from its process is old news
    if h.resume.as_ref().is_some_and(|r| r.pid == Some(report.pid) && report.time < r.time) {
        return false;
    }
    let me = unsafe { libc::getuid() };
    let proc = resume::proc_info(report.pid).filter(|p| p.uid == me && resume::in_session(report.pid, h.pid));
    let Some(proc) = proc else { return h.resume.take().is_some() };
    let record = match report.ask {
        resume::Ask::Clear => {
            // its own record, or one a resume left for it to take up
            let mine = h.resume.as_ref().is_some_and(|r| r.pid.is_none_or(|p| p == report.pid));
            return mine && h.resume.take().is_some();
        }
        resume::Ask::Resume { argv, cwd } => {
            if !resume::allowed(programs, &argv[0]) {
                return h.resume.take().is_some();
            }
            // where it runs: where it said, else where it is now
            let cwd = cwd.or_else(|| resume::proc_cwd(report.pid));
            resume::Record { pid: Some(report.pid), started: Some(proc.started), time: report.time, argv, cwd }
        }
    };
    if h.resume.as_ref() == Some(&record) {
        return false;
    }
    h.resume = Some(record);
    true
}

/// Start what a restored terminal is to resume, once (the first of its
/// shell's first prompt and `RESUME_FALLBACK`): its command and directory
/// written to a ticket only the user can read, and `apex resume TICKET`
/// typed at the prompt -- so the shell, its startup files run, finds the
/// program on the user's PATH, and never reads the program's arguments
/// as shell (`apex resume` runs them as they are). Not when the session
/// no longer allows the program, nor where the daemon runs as root.
fn resume_start(h: &mut term::TermHost) {
    let Some(r) = h.resume_pending.take() else { return };
    // SAFETY: geteuid only reads
    if unsafe { libc::geteuid() } == 0 || r.argv.is_empty() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let Ok(ticket) = resume_ticket(&r) else { return };
    let line = format!("{} resume {}\r", shell_quote(&exe.display().to_string()), shell_quote(&ticket.display().to_string()));
    h.type_in(&line);
}

/// The ticket `apex resume` reads (and removes): the command and its
/// directory as JSON, in `~/.apex/resume/`, the directory and file the
/// user's alone.
fn resume_ticket(r: &apex_core::dump::DumpResume) -> std::io::Result<PathBuf> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let home = std::env::var_os("HOME").map(PathBuf::from).ok_or_else(|| std::io::Error::other("no HOME"))?;
    let dir = home.join(".apex").join("resume");
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    let path = dir.join(format!("{}.json", resume::token()));
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
    f.write_all(&serde_json::to_vec(r).map_err(std::io::Error::other)?)?;
    Ok(path)
}

/// Where `Dump` and `Load` with no file name write and read: acme's
/// `$home/acme.dump`, as apex's.
fn default_dump() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("apex.dump")
}

/// How much of a terminal's output a dump keeps for it: its last lines.
pub const RESTORED_LINES: usize = 2000;

/// Lines of scrollback a new terminal keeps: the `Newterm.scrollback`
/// setting, else 10000.
pub const DEFAULT_SCROLLBACK: usize = 10_000;

pub fn scrollback_setting(view: &Node) -> usize {
    view.state.meta.setting(SERVER, "Newterm.scrollback").and_then(|s| s.trim().parse().ok()).unwrap_or(DEFAULT_SCROLLBACK)
}

/// What acme's `runproc` puts in a command's environment: `winid`, and
/// for a window on a file, `%` and `samfile` naming it.
impl Server {
    /// acme's environment for a command, plus this server's (`apexsession`).
    fn command_env(&self, view: &Node, ctx: ExecCtx) -> Vec<(String, String)> {
        let mut env = command_env(view, ctx);
        env.extend(self.spawn_env());
        env
    }

    /// What everything the session starts gets beyond the daemon's own
    /// environment: the agent link (`agent`), then the session's
    /// variables, which may set another.
    fn spawn_env(&self) -> Vec<(String, String)> {
        let mut env = agent::spawn_vars();
        env.extend(self.env.iter().cloned());
        env
    }
}

pub fn command_env(view: &Node, ctx: ExecCtx) -> Vec<(String, String)> {
    let mut env = Vec::new();
    // the body it was run in; with none, the one last selected in
    let w = ctx.at().or_else(|| view.seltext.and_then(|v| v.face().or_else(|| v.window().map(|w| view.shown(w)))));
    // (a face has no id: `$winid` in one is its window's, and a command
    // that opens a file there -- `apex editor` -- puts it over the face)
    env.push(("winid".into(), w.map(|w| w.window.0.to_string()).unwrap_or_else(|| "0".into())));
    if let Some(w) = w {
        let name = view.path_of(w);
        if !name.is_empty() {
            env.push(("%".into(), name.clone()));
            env.push(("samfile".into(), name));
        }
    }
    env
}

/// acme's name for a command (`runproc`): the first word, without any
/// directory, as it appears in the top row and as `Kill` knows it.
pub fn command_name(cmd: &str) -> String {
    let first = cmd.split_whitespace().next().unwrap_or("");
    first.rsplit('/').next().unwrap_or(first).to_string()
}

/// `shell`, registering the child in `running` (by acme's name for it)
/// for `Kill` while it lives. The third result is how it ended: empty for
/// a clean exit, else the status or signal, as acme's wait message.
pub fn shell_tracked(cmd: &str, dir: &Path, input: Option<String>, running: Option<std::sync::Arc<std::sync::Mutex<Vec<Running>>>>) -> (String, String, String) {
    shell_in(cmd, dir, input, running, &[])
}

/// `shell_tracked` with acme's environment for the command (`winid`,
/// `%`, `samfile`), run by `rc -c` as acme's `runproc` does.
pub fn shell_in(cmd: &str, dir: &Path, input: Option<String>, running: Option<std::sync::Arc<std::sync::Mutex<Vec<Running>>>>, env: &[(String, String)]) -> (String, String, String) {
    shell_in_as(&command_name(cmd), cmd, dir, input, running, env)
}

/// A single-quoted word for rc or sh.
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// `shell_in`, the command known (to `Kill` and the top row) as `name`.
pub fn shell_in_as(name: &str, cmd: &str, dir: &Path, input: Option<String>, running: Option<std::sync::Arc<std::sync::Mutex<Vec<Running>>>>, env: &[(String, String)]) -> (String, String, String) {
    shell_in_ctx(name, ExecCtx::Top, cmd, dir, input, running, env)
}

/// `shell_in_as`, recording where it was started from.
pub fn shell_in_ctx(name: &str, ctx: ExecCtx, cmd: &str, dir: &Path, input: Option<String>, running: Option<std::sync::Arc<std::sync::Mutex<Vec<Running>>>>, env: &[(String, String)]) -> (String, String, String) {
    let (out, err, exit, _) = shell_in_named(name, ctx, cmd, dir, input, running, env);
    (out, err, exit)
}

/// `shell_in_ctx`, returning as well the command's name as it was when
/// it ended (a program may have said what it is called meanwhile).
pub fn shell_in_named(name: &str, ctx: ExecCtx, cmd: &str, dir: &Path, input: Option<String>, running: Option<std::sync::Arc<std::sync::Mutex<Vec<Running>>>>, env: &[(String, String)]) -> (String, String, String, String) {
    let (out, err, exit, name, _) = shell_in_started(name, ctx, cmd, dir, input, running, env, None);
    (out, err, exit, name)
}

/// For a child, between fork and exec: every signal at its default and
/// none blocked, as a program expects them, whatever this process was
/// given. An ignored disposition survives exec: a daemon started with
/// SIGTERM ignored (by whatever started the app) passed it to everything
/// it ran, and Kill, the pills' ×, `apex kill` ended nothing.
pub fn default_signals() -> std::io::Result<()> {
    // SAFETY: signal and sigprocmask are async-signal-safe
    unsafe {
        for sig in [libc::SIGHUP, libc::SIGINT, libc::SIGQUIT, libc::SIGTERM, libc::SIGPIPE, libc::SIGCHLD, libc::SIGALRM, libc::SIGUSR1, libc::SIGUSR2, libc::SIGTSTP, libc::SIGTTIN, libc::SIGTTOU] {
            libc::signal(sig, libc::SIG_DFL);
        }
        let mut none: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut none);
        libc::sigprocmask(libc::SIG_SETMASK, &none, std::ptr::null_mut());
    }
    Ok(())
}

/// `shell_in_named`, telling `started` the pid once the command runs,
/// and returning the pid (none when it could not be started).
#[allow(clippy::too_many_arguments)]
pub fn shell_in_started(name: &str, ctx: ExecCtx, cmd: &str, dir: &Path, input: Option<String>, running: Option<std::sync::Arc<std::sync::Mutex<Vec<Running>>>>, env: &[(String, String)], started: Option<Box<dyn FnOnce(u32) + Send>>) -> (String, String, String, String, Option<u32>) {
    let mut command = Command::new(command_shell());
    // acme's runproc clears these before setting its own
    for k in ["acmeaddr", "winid", "%", "samfile", agent::BRIDGED] {
        command.env_remove(k);
    }
    for (k, v) in env {
        command.env(k, v);
    }
    use std::os::unix::process::CommandExt;
    // SAFETY: default_signals makes only async-signal-safe calls
    unsafe {
        command.pre_exec(default_signals);
    }
    let child = command
        .arg("-c")
        .arg(cmd)
        .process_group(0) // its own group, so Kill reaches what the shell started
        .current_dir(dir)
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => return (String::new(), format!("{cmd}: {e}\n"), String::new(), name.to_string(), None),
    };
    let pid = child.id();
    // on the list, then announced: whoever hears of the command can kill
    // it, and a Kill that comes with the news finds it
    if let Some(r) = &running {
        let started = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let script = matches!(name, "profile" | "attach");
        r.lock().unwrap().push(Running { pid, name: name.to_string(), cmd: cmd.to_string(), dir: dir.display().to_string(), ctx, started, adopted: false, script });
    }
    if let Some(f) = started {
        f(pid);
    }
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        std::thread::spawn(move || {
            let _ = stdin.write_all(input.as_bytes());
        });
    }
    // the output is read on threads and the command waited for: a command
    // is over when it exits, not when its pipes close (a program it left
    // in the background, `apex tool lsp &` in a profile, holds those)
    let (stdout_buf, stderr_buf) = (std::sync::Arc::new(std::sync::Mutex::new(Vec::new())), std::sync::Arc::new(std::sync::Mutex::new(Vec::new())));
    let done = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    for (pipe, buf) in [(child.stdout.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>), stdout_buf.clone()), (child.stderr.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>), stderr_buf.clone())] {
        let done = done.clone();
        match pipe {
            Some(mut p) => {
                std::thread::spawn(move || {
                    let mut chunk = [0u8; 8192];
                    loop {
                        match p.read(&mut chunk) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => buf.lock().unwrap().extend_from_slice(&chunk[..n]),
                        }
                    }
                    done.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                });
            }
            None => {
                done.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }
    // off the list once it has ended and before it is reaped: until the
    // wait below its number is its own, and after it the number may be
    // another program's, which a Kill must not reach
    let mut final_name = name.to_string();
    await_exit(pid);
    if let Some(r) = &running {
        let mut r = r.lock().unwrap();
        if let Some(x) = r.iter().find(|x| x.pid == pid) {
            final_name = x.name.clone();
        }
        r.retain(|x| x.pid != pid);
    }
    let out = match child.wait() {
        Ok(status) => {
            // a moment for the last of the output to be read
            let until = std::time::Instant::now() + std::time::Duration::from_millis(300);
            while done.load(std::sync::atomic::Ordering::Relaxed) < 2 && std::time::Instant::now() < until {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            use std::os::unix::process::ExitStatusExt;
            let exit = match (status.code(), status.signal()) {
                (Some(0), _) => String::new(),
                (Some(n), _) => n.to_string(),
                (None, Some(sig)) => format!("signal {sig}"),
                _ => "?".to_string(),
            };
            let o = String::from_utf8_lossy(&stdout_buf.lock().unwrap()).to_string();
            let e = String::from_utf8_lossy(&stderr_buf.lock().unwrap()).to_string();
            (o, e, exit)
        }
        Err(e) => (String::new(), format!("{cmd}: {e}\n"), String::new()),
    };
    (out.0, out.1, out.2, final_name, Some(pid))
}

/// How long after a Kill a command still running is signalled again
/// (`Server::kill`).
const KILL_AGAIN: std::time::Duration = std::time::Duration::from_millis(250);

/// Wait until child `pid` has ended, leaving it to be reaped: its number
/// stays its own until then.
fn await_exit(pid: u32) {
    loop {
        // SAFETY: waitid fills the siginfo we give it; WNOWAIT leaves the
        // child as it is
        let r = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, libc::WEXITED | libc::WNOWAIT)
        };
        if r == 0 || std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            return;
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.terms.clear();
    }
}

/// This program's binary, as a path to run it by. On Linux, once the
/// file has been replaced under a running daemon (a newer apex uploaded
/// over it), `current_exe` reports the old one as `apex (deleted)`; the
/// path without the suffix is the new binary, and the one to run.
pub fn self_exe() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let exe = undeleted(&exe);
    if exe.exists() { Some(exe) } else { None }
}

/// The `apex` binary, for scripts the server writes: this executable
/// when it is apex, else (a test binary in a dev tree) the `apex` beside
/// it or in a directory above it -- as far up as cargo puts a test's
/// binary under the profile's directory, `debug/build/PKG/HASH/out`
/// since Rust 1.100, `debug/deps` before -- else `apex` on the path.
pub fn apex_command() -> String {
    if let Some(exe) = self_exe() {
        if exe.file_name().map(|n| n == "apex").unwrap_or(false) {
            return exe.display().to_string();
        }
        if let Some(dir) = exe.parent() {
            for d in dir.ancestors().take(5) {
                let p = d.join("apex");
                if p.is_file() {
                    return p.display().to_string();
                }
            }
        }
    }
    "apex".into()
}

/// `path (deleted)` → `path`, as Linux reports a replaced executable.
pub fn undeleted(exe: &Path) -> PathBuf {
    let s = exe.to_string_lossy();
    match s.strip_suffix(" (deleted)") {
        Some(p) => PathBuf::from(p),
        None => exe.to_path_buf(),
    }
}

#[cfg(test)]
mod exe_tests {
    #[test]
    fn a_replaced_binary_is_still_itself() {
        assert_eq!(super::undeleted(std::path::Path::new("/home/me/.apex/bin/apex (deleted)")), std::path::PathBuf::from("/home/me/.apex/bin/apex"));
        assert_eq!(super::undeleted(std::path::Path::new("/usr/local/bin/apex")), std::path::PathBuf::from("/usr/local/bin/apex"));
    }
}

#[cfg(test)]
mod again_tests {
    use super::*;

    /// (Nothing is pumped: no shell starts, and nothing is typed in one.)
    #[test]
    fn a_closed_terminal_is_made_again_where_it_was_with_what_it_resumes_and_never_what_it_ran() {
        let mut log = Log::new();
        let (a, _) = log.attach(AttachmentKind::Ui, "test");
        let mut node = Node::new(a);
        node.catch_up(&log).unwrap();
        let col = node.init_session(&mut log).unwrap();
        let (mut server, _rx) = Server::new(&log);
        let dir = std::env::temp_dir().canonicalize().unwrap();
        let there = format!("{}/", dir.display());
        let claude = apex_core::dump::DumpResume { argv: vec!["claude".into(), "--resume".into(), "s1".into()], cwd: Some(dir.display().to_string()) };
        // one that resumes: a shell there, the program to start in it
        let p = server.term_again(&mut log, &node, col, &there, Some(&claude)).unwrap();
        let Proposal::TermWindow { dir: at, term, .. } = &p else { panic!("{p:?}") };
        assert_eq!(*at, there);
        let pending = &server.pending_terms[term];
        assert_eq!((pending.cmd.as_deref(), pending.resume.as_ref(), pending.prelude.is_empty()), (None, Some(&claude), true));
        // a program the session does not resume is not started: a shell
        let vim = apex_core::dump::DumpResume { argv: vec!["nvim".into(), "notes".into()], cwd: None };
        let Proposal::TermWindow { term, .. } = server.term_again(&mut log, &node, col, &there, Some(&vim)).unwrap() else { panic!() };
        assert_eq!(server.pending_terms[&term].resume, None);
        // none: a shell; a directory that is gone: home
        let Proposal::TermWindow { term, dir: at, .. } = server.term_again(&mut log, &node, col, "/no/such/place/", None).unwrap() else { panic!() };
        assert_eq!((server.pending_terms[&term].resume.as_ref(), server.pending_terms[&term].cmd.as_deref()), (None, None));
        assert_eq!(at.trim_end_matches('/'), std::env::var("HOME").unwrap().trim_end_matches('/'));
    }
}

#[cfg(test)]
mod when_tests {
    use super::when_at;

    #[test]
    fn a_time_is_the_clock_today_the_weekday_this_week_and_the_date_before() {
        // in this machine's zone, whatever it is: the shapes, and the
        // switches at a day and at a week
        let now = 1_790_000_000u64;
        let clock = when_at(now - 60, now);
        assert!(clock.ends_with("AM") || clock.ends_with("PM"), "{clock}");
        assert!(clock.chars().next().unwrap().is_ascii_digit(), "{clock}");
        let week = when_at(now - 2 * 24 * 3600, now);
        assert!(["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"].iter().any(|d| week.starts_with(d)) && week.ends_with('M'), "{week}");
        let date = when_at(now - 30 * 24 * 3600, now);
        assert!(date.chars().next().unwrap().is_ascii_digit() && !date.ends_with('M') && date.len() <= 7, "{date}");
        // a day exactly is still the clock; a week exactly the weekday
        assert!(when_at(now - 24 * 3600, now).chars().next().unwrap().is_ascii_digit());
        assert!(!when_at(now - 7 * 24 * 3600, now).chars().next().unwrap().is_ascii_digit());
    }
}

#[cfg(test)]
mod said {
    use super::*;

    #[test]
    fn a_while_and_a_run_are_said_as_manifold_says_them() {
        assert_eq!(took(40), "40ms");
        assert_eq!(took(3_210), "3.2s");
        assert_eq!(took(15_000), "15s");
        assert_eq!(took(172_000), "2m 52s");
        assert_eq!(took(3_840_000), "1h 4m");
        assert_eq!(took(183_600_000), "2d 3h");
        let now = 1_800_000_000_000;
        assert_eq!(began(now - 20_000, now), "just now");
        assert_eq!(began(now - 18 * 60_000, now), "18m ago");
        let mark = |end: Option<u64>, exit| apex_core::PromptMark { prompt: 0, output: Some(1), end: end.map(|_| 2), exit, cmd: Some("make".into()), started: Some(now - 18 * 60_000), ended: end, seq: 1 };
        assert_eq!(run_said(&mark(Some(now - 18 * 60_000 + 172_000), Some(0)), now).as_deref(), Some("18m ago › took 2m 52s"));
        assert_eq!(run_said(&mark(Some(now - 18 * 60_000 + 5_000), Some(2)), now).as_deref(), Some("18m ago › failed after 5.0s (exit 2)"));
        assert_eq!(run_said(&mark(None, None), now).as_deref(), Some("18m ago › running"));
    }

    #[test]
    fn a_command_is_read_off_its_prompts_line() {
        assert_eq!(command_read("~/src/apex $ make test\n").as_deref(), Some("make test"));
        assert_eq!(command_read("apex on main\n❯ cargo build\n\n").as_deref(), Some("cargo build"));
        assert_eq!(command_read("% \n").as_deref(), None);
    }
}


#[cfg(test)]
mod address_tests {
    use super::{address, address_at};
    use apex_core::{Loc, Pos};

    #[test]
    fn a_place_written_down_is_read_back() {
        let s = |x: &str| Some(x.to_string());
        // a window by its number, a file by its path on the host
        assert_eq!(address("apex://3f2a9c1e/%7"), Some(Loc { session: s("3f2a9c1e"), name: "%7".into(), pos: Pos::Keep }));
        assert_eq!(address("apex://3f2a9c1e/%7%conversation:3,5"), Some(Loc { session: s("3f2a9c1e"), name: "%7%conversation".into(), pos: Pos::Addr("3,5".into()) }));
        assert_eq!(address("apex://3f2a9c1e/a/notes.md%preview:/Design/"), Some(Loc { session: s("3f2a9c1e"), name: "/a/notes.md%preview".into(), pos: Pos::Addr("/Design/".into()) }));
        // the form it was first written in
        assert_eq!(address("apex://3f2a9c1e/#7"), Some(Loc { session: s("3f2a9c1e"), name: "%7".into(), pos: Pos::Keep }));
        assert_eq!(address("apex://3f2a9c1e/#7:12"), Some(Loc { session: s("3f2a9c1e"), name: "%7".into(), pos: Pos::Line(12) }));
        assert_eq!(address("apex://3f2a-9c1e/src/main.rs:42"), Some(Loc { session: s("3f2a-9c1e"), name: "/src/main.rs".into(), pos: Pos::Line(42) }));
        assert_eq!(address("apex://3f2a9c1e/src/main.rs"), Some(Loc { session: s("3f2a9c1e"), name: "/src/main.rs".into(), pos: Pos::Keep }));
        assert_eq!(address("apex://3f2a9c1e/src/a.rs:#120"), Some(Loc { session: s("3f2a9c1e"), name: "/src/a.rs".into(), pos: Pos::Chars(120, 120) }));
        // not one: no session's id, no place, another scheme, a bad number
        for bad in ["apex://work/src/x", "apex://3f2a9c1e", "apex://3f2a9c1e/", "apex://3f/#1", "apex://3f2a9c1e/#x", "apex://3f2a9c1e/#7:x", "https://3f2a9c1e/#7", "3f2a9c1e.7"] {
            assert_eq!(address(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_click_on_an_address_takes_all_of_it() {
        let line: Vec<char> = "see (apex://3f2a9c1e/src/main.rs:42), and more".chars().collect();
        let text = |r: (usize, usize)| line[r.0..r.1].iter().collect::<String>();
        // anywhere in it, its end and its scheme too; not the bracket or
        // the comma round it
        for at in [5, 12, 30, 35] {
            assert_eq!(address_at(&line, at).map(text).as_deref(), Some("apex://3f2a9c1e/src/main.rs:42"), "{at}");
        }
        // and nothing beside it
        assert_eq!(address_at(&line, 1), None);
        assert_eq!(address_at(&line, 40), None);
        assert_eq!(address_at(&"apex://".chars().collect::<Vec<_>>(), 3), None);
    }
}
