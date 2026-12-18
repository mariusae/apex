//! The Rust API for apex tools: a program that takes part in a session,
//! makes and writes windows, offers verbs in their tools menus, answers
//! them when they are used, and follows what others type.
//!
//! A tool attaches by name and then asks for events:
//!
//! ```no_run
//! use apex_tool::{Event, Rule, Tool};
//!
//! let mut t = Tool::attach("shout")?;
//! let w = t.new_window("/tmp/shout")?;
//! let shout = t.offer(Rule::verb("Shout").window(w))?;
//! loop {
//!     let ev = match t.next_event(None) {
//!         Ok(Some(ev)) => ev,
//!         Ok(None) => continue,
//!         Err(e) if e.is_closed() => break,
//!         Err(e) => return Err(e),
//!     };
//!     if let Event::Plumb(p) = ev {
//!         let taken = p.rule == shout && t.append(w, &format!("{}\n", p.text.to_uppercase())).is_ok();
//!         t.answer(&p, taken)?;
//!     }
//! }
//! # Ok::<(), apex_tool::Error>(())
//! ```
//!
//! `next_event` returns `Ok(None)` when its wait ran out, and an error
//! for which `is_closed` holds once the session is over. A plumb must be
//! answered before its deadline, or the tool is taken to have failed and
//! the next rule is tried: a second for B3 text, which is a search, and
//! ten for a verb, which may be work the tool does before it answers.
//!
//! A window a tool makes is claimed with `set_owner`: what is in it is
//! the tool's doing and not a file's contents, so its tag has no file
//! menu and `Del` asks nothing about it, as acme does for as long as a
//! program holds a window's `event` file. The owner is named, so a rule
//! may say `Rule::owner("win-.*")` and be about one tool's windows and
//! no others.
//!
//! A window a tool writes is written with `insert_following`, so that
//! a dot sitting at the point it writes at moves along with the output
//! and the reader need click nothing to go on typing at the end; a dot
//! anywhere else, in a draft being typed, is left where it is.
//!
//! A verb is a word in the tools menu of the windows its rule applies
//! to, and runs wherever B2 takes it. `Rule::unlisted` keeps it out of
//! the menu without taking it away: for a word the tool writes into a
//! window to be clicked where it stands, or one that wants an argument
//! after it, a menu entry is only clutter.
//!
//! A rule may take a word apex has its own meaning for -- `Put`, `Get`,
//! `Del`, any built-in -- so long as it says which windows it is about
//! (`.window(w)`, or a `.file(..)`/`.kind(..)` pattern). Answering such
//! a plumb `taken` means the word meant what the tool says and nothing
//! else happens; answering it refused hands it back, and apex does what
//! it always does with that word. A formatter claims `Put`, reshapes the
//! buffer, and refuses, so the ordinary `Put` writes the tidy text. A
//! tool that never answers decides nothing: the word fails rather than
//! falling through, so a dead tool cannot make `Get` reload a generated
//! window. Text offsets count characters, as apex does throughout. The
//! tool finds its session as any command does: `APEX_SOCKET` and
//! `apexsession`, which apex sets for everything it runs.
//!
//! Nothing of the wire protocol or the replicated state shows through;
//! `apex tool bridge` (JSON on stdin and stdout, for tools in other
//! languages) is a client of this crate, and its commands and events
//! are these methods and events one for one.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::Duration;

use apex_core::*;
use apex_server::proto::{ClientMsg, ServerMsg};
use apex_server::remote::{Remote, ToolPlumb};
use apex_server::Proposal;

pub use apex_core::entry::{AttachmentKind, Scroll, WinKind};
pub use apex_core::buffer::{Crop, OutlineItem, Show as OutlineShow};
/// A window's outline's entries, and where each is (`Tool::outline`).
pub use apex_server::outline::{At as OutlineAt, Entry as OutlineEntry};
pub use apex_core::ids::{FaceId, FaceRef, RuleId, WindowId};
pub use apex_core::status::{Kind, State};
pub use apex_core::meta;

/// How the work behind a window stands, as a program says its own in
/// the Program Status Protocol (OSC 7501): its state; what it waits on,
/// when blocked; how far along, in percent, when working or blocked; and
/// a message, said beside the window's label and in the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub state: State,
    pub kind: Option<Kind>,
    pub progress: Option<u8>,
    pub msg: Option<String>,
}

impl Status {
    pub fn new(state: State) -> Status {
        Status { state, kind: None, progress: None, msg: None }
    }

    pub fn msg(self, msg: impl Into<String>) -> Status {
        Status { msg: Some(msg.into()), ..self }
    }

    pub fn progress(self, at: Option<u8>) -> Status {
        Status { progress: at.map(|p| p.min(100)), ..self }
    }

    pub fn kind(self, kind: Option<Kind>) -> Status {
        Status { kind, ..self }
    }
}

/// What went wrong, in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<String> for Error {
    fn from(s: String) -> Error {
        Error(s)
    }
}

impl From<&str> for Error {
    fn from(s: &str) -> Error {
        Error(s.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// What `next_event` says when the session is over.
const CLOSED: &str = "the session is over";

impl Error {
    /// The session is over (`next_event`'s end): no more events will
    /// come, and nothing more can be done in it.
    pub fn is_closed(&self) -> bool {
        self.0 == CLOSED
    }
}

/// As an offset to `replace`: the end of the text.
pub const END: usize = usize::MAX;

/// How long a proposal may take to be answered.
const TIMEOUT: Duration = Duration::from_secs(10);

/// A window as `windows` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowInfo {
    pub id: WindowId,
    /// Where it is: a file's or directory's path, the directory an errors
    /// window is for, the file a preview shows, a terminal's directory, a
    /// page's address. Empty for a window not yet named.
    pub path: String,
    /// The label beside the path: a terminal's title, a tool's window's.
    pub label: Option<String>,
    /// How the work behind it stands.
    pub status: Option<Status>,
    pub kind: WinKind,
    /// No file behind it (errors, a preview, a transcript, a terminal).
    pub scratch: bool,
    /// A process is behind it (a shell's, a tool's).
    pub live: bool,
    /// It holds text its file has not had: what `Del` asks about, and
    /// what an agent reading the file from disk does not see. Never for
    /// scratch windows, directories, terminals, or windows a tool owns.
    pub dirty: bool,
    /// Put away in the stash (⌘M, a diagnostic window as it is made):
    /// open, and not in any column.
    pub stashed: bool,
    /// The tool that owns it, by name, here or not.
    pub owner: Option<String>,
    /// Its owner is not here: the window waits for a tool of that name
    /// to take it back (`set_owner`).
    pub waiting: bool,
    /// Its owner's note on it (`set_note`).
    pub note: Option<String>,
    /// All that is said of it, a value under a key (`set_meta`): its
    /// label, its tool and note among them, and whatever else anyone
    /// said.
    pub meta: std::collections::BTreeMap<String, String>,
    /// What kind of text it holds: what it says (`type`), else its
    /// name's suffix.
    pub text_type: Option<String>,
    /// The faces on the window, as they were put on, each with its
    /// name: the last is the one showing. What is said above is the
    /// window's own body's (or, from `Tool::window` given a face, that
    /// face's), whatever shows.
    pub faces: Vec<(FaceRef, String)>,
}

/// A range of characters in a window's body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Range {
    pub q0: usize,
    pub q1: usize,
}

/// A use of one of the tool's rules: the verb run, or text plumbed, in
/// a window. Answer it with `Tool::answer`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plumb {
    pub id: u64,
    /// The rule of ours that matched.
    pub rule: RuleId,
    pub verb: String,
    /// The verb's arguments, or the text plumbed.
    pub text: String,
    /// The window's directory, where relative names resolve.
    pub dir: String,
    /// The window it happened in; `None` from the top row.
    pub window: Option<WindowId>,
    /// The face of that window it happened in (the one showing, for a
    /// word run there); `None` in the window's own body. `Plumb::body`
    /// is the two together.
    pub face: Option<FaceId>,
    /// The rule's text regexp's groups, `$0` first.
    pub groups: Vec<String>,
    /// Where it happened in the window's body: for a verb, the window's
    /// dot (the selection, or the insertion point); for B3, the pointer.
    pub at: Option<Range>,
    /// What B3 took, the text swept or expanded; `None` for a verb.
    pub sel: Option<Range>,
    /// B3 took text swept, or a selection it was in: acme's "find
    /// this", not a click's "open this".
    pub swept: bool,
    /// For a verb B2 took from the window's body, where the word was,
    /// as acme's event file says where a command was: a word in a list
    /// acts on the item it is in, wherever dot is. `None` from the tag,
    /// or typed.
    pub word: Option<Range>,
}

impl Plumb {
    /// The body it happened in: the window's own, or a face of it.
    pub fn body(&self) -> Option<FaceRef> {
        self.window.map(|window| FaceRef { window, face: self.face })
    }

    /// The text a handler should act on: what B3 took when there is
    /// such a thing, else the window's dot; `None` when neither, or empty.
    pub fn range(&self) -> Option<Range> {
        [self.sel, self.at].into_iter().flatten().find(|r| r.q1 > r.q0)
    }
}

/// A change someone else made to a watched window's body: `nd`
/// characters deleted at `q0` and `text` inserted there, in the text as
/// the tool last saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub window: WindowId,
    /// The face of the window whose text it is; `None`, its own body's.
    pub face: Option<FaceId>,
    pub q0: usize,
    pub nd: usize,
    pub text: String,
}

/// What `next_event` brings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A rule of the tool's matched: answer it.
    Plumb(Plumb),
    /// A watched window's body was edited by someone else.
    Edit(Edit),
    /// A window the tool made, opened or watches is somewhere else now (a
    /// Put under a new name, a rename, a shell's cd), by someone else's
    /// doing: the tool's own `rename` is not reported, nor its `set_label`.
    Renamed { window: WindowId, path: String },
    /// Such a window's label changed (a terminal's title).
    Relabeled { window: WindowId, label: Option<String> },
    /// Such a window was deleted.
    Deleted { window: WindowId },
    /// A face the tool put on a window is gone: taken away (`Del` in
    /// it, the tool's own `delete`), or its window closed.
    Unfaced { face: FaceRef },
    /// A link was followed in a page the tool owns: answer where it goes
    /// (`answer_navigation`). Only once the tool said it handles its
    /// pages (`handle_pages`); before that the link does what it would.
    Navigate(Navigation),
    /// Something happened in a page the tool owns: it went somewhere,
    /// loaded, took a title, or its script said something. Only once the
    /// tool said it handles its pages.
    Page { window: FaceRef, event: PageEvent },
    /// A request for a page the tool serves (`tool://NAME/...`, a page
    /// `via` the tool): answer it with `respond`.
    Request(Served),
}

/// A request for something the tool serves (`Event::Request`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Served {
    pub stream: u32,
    pub method: String,
    /// The whole address, `tool://NAME/path?query`.
    pub url: String,
    /// The part after the tool's name: `/path?query`.
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// What happened in a page (`Event::Page`).
pub use apex_server::proto::WindowEvent as PageEvent;
/// Where a followed link goes (`answer_navigation`).
pub use apex_server::proto::NavAnswer;

/// A link followed in a page of the tool's (`Event::Navigate`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Navigation {
    pub id: u64,
    /// The page: a window's own body, or a face of one.
    pub window: FaceRef,
    pub url: String,
}

/// The verb of a rule that takes every B2 command in its windows that
/// no word took (`Rule::verb(EXEC)`): the whole command is `Plumb::text`.
/// One the tool declines runs as it would anywhere else.
pub const EXEC: &str = apex_core::plumb::EXEC;

/// Where a verb of the tool's is offered. `Rule::verb(..)` or
/// `Rule::plumb()`, then narrowed: each setter is a further condition.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rule {
    verb: Option<String>,
    owner: Option<String>,
    says: Vec<(String, String)>,
    unlisted: bool,
    tag: bool,
    text: Option<String>,
    file: Option<String>,
    kind: Option<WinKind>,
    window: Option<FaceRef>,
    priority: i32,
    start: Option<String>,
    lens: Option<String>,
}

impl Rule {
    /// A word offered in the tools menu of matching windows, and run by
    /// B2 wherever it is written: a tag, the menu, `apex exec`. A word
    /// apex knows may be taken too, if the rule says which windows it is
    /// about; see the crate documentation.
    pub fn verb(verb: &str) -> Rule {
        Rule { verb: Some(verb.to_string()), ..Rule::default() }
    }

    /// B3 (Look) on text the rule matches goes to the tool.
    pub fn plumb() -> Rule {
        Rule::default()
    }

    /// The plumbed text (or the verb's arguments) must match this
    /// regexp whole; its groups arrive in `Plumb::groups`.
    pub fn text(mut self, re: &str) -> Rule {
        self.text = Some(re.to_string());
        self
    }

    /// The window's name must match this regexp.
    pub fn file(mut self, re: &str) -> Rule {
        self.file = Some(re.to_string());
        self
    }

    /// The tool that owns the window (`set_owner`) must be named by
    /// this regexp: `win-.*` for any win's window, `acp` for the
    /// agent's. A window no tool owns is owned by nobody and its name
    /// is the empty one, so `.owner("")` means a real file and not a
    /// tool's window. What says a rule is about one tool's windows and
    /// no others, where a name pattern would be guessing.
    pub fn owner(mut self, re: &str) -> Rule {
        self.owner = Some(re.to_string());
        self
    }

    /// What the window says of itself under `key` (`set_meta`) must be
    /// named by this regexp, whole; nothing said is the empty word.
    /// `type` is the kind of text it holds: what it says, else its
    /// name's suffix, so `.says("type", "md")` is every Markdown there
    /// is. May be asked of more than one key.
    pub fn says(mut self, key: &str, re: &str) -> Rule {
        self.says.push((key.to_string(), re.to_string()));
        self
    }

    pub fn kind(mut self, kind: WinKind) -> Rule {
        self.kind = Some(kind);
        self
    }

    /// This one window only, whatever its name (ids are never reused):
    /// its own body, or -- given a face -- that face of it, where the
    /// rule applies while the face shows and not in what is under it.
    pub fn window(mut self, w: impl Into<FaceRef>) -> Rule {
        self.window = Some(w.into());
        self
    }

    /// Higher goes first among rules that match; 0 is usual.
    /// How to start the tool when the rule matches and it is not
    /// attached (`offer_lasting`): a command, `apex tool NAME` say.
    pub fn start(mut self, cmd: &str) -> Rule {
        self.start = Some(cmd.to_string());
        self
    }

    /// The verb puts a lens of this name on the window: every window
    /// the rule applies to has that lens, and its tag says so -- lit
    /// while it is on, quiet while it is not -- and a press there runs
    /// the verb to put it on, or takes the face away. The tool keeps
    /// what the lens was (its scroll, a draft) and gives it back. Its
    /// icon is the set `lens-NAME` (`offer_icon`), where the tool gives
    /// one; else its name is written.
    pub fn lens(mut self, name: &str) -> Rule {
        self.lens = Some(name.to_string());
        self
    }

    pub fn priority(mut self, p: i32) -> Rule {
        self.priority = p;
        self
    }

    /// The verb is no word in the tools menu. It still runs when B2
    /// takes it -- from the tag, from the window's own text, from
    /// `apex exec` -- so this is for verbs that want a place or an
    /// argument, and would only crowd a menu: a word the tool writes
    /// into the window to be clicked where it stands (`Allow`), or one
    /// that means nothing without what follows it (`Mode plan`).
    pub fn unlisted(mut self) -> Rule {
        self.unlisted = true;
        self
    }

    /// The verb is drawn in the tag of each window the rule applies to,
    /// after apex's own words and before the user's, where the user
    /// cannot erase it: the words a tool's window always has (`Reply`,
    /// `Send`). It is in the tools menu as well, unless `unlisted`.
    pub fn in_tag(mut self) -> Rule {
        self.tag = true;
        self
    }
}

/// The tool's attachment to a session.
pub struct Tool {
    remote: Remote,
    /// Windows whose body edits (by others) are reported.
    watched: BTreeSet<FaceRef>,
    /// Windows we made, opened, own or watch, with their names as last
    /// seen: renames and deletions are reported for these.
    ours: BTreeMap<FaceRef, (String, Option<String>)>,
    events: VecDeque<Event>,
    /// Replacements of ours in watched windows still to come back: the
    /// leader applies proposals as itself, so an edit's entries do not
    /// say who asked for it, and ours are known by their shape.
    own: VecDeque<(BufferId, usize, usize, String)>,
    /// Requests for pages the tool serves, still arriving: by stream.
    incoming: BTreeMap<u32, Served>,
}

/// The icon set of a diff's window (`Tool::diff`), and its drawing.
pub const DIFF_ICON: &str = "diff";
pub const DIFF_ICON_SVG: &str = include_str!("icons/diff.svg");

impl Tool {
    /// Attach to the session this program was started in, as the tool
    /// called `name` (what rules and `apex ps` know it by).
    pub fn attach(name: &str) -> Result<Tool> {
        let socket = apex_server::daemon::default_socket();
        let session = std::env::var("apexsession").or_else(|_| std::env::var("APEX_SESSION")).unwrap_or_else(|_| apex_server::providers::DEFAULT_SESSION.to_string());
        Tool::attach_to(&socket, &session, name)
    }

    /// Attach to the session `session` of the daemon at `socket`.
    pub fn attach_to(socket: &Path, session: &str, name: &str) -> Result<Tool> {
        let remote = Remote::connect_as(socket, session, name, AttachmentKind::Tool).map_err(|e| format!("{}: {e}", socket.display()))?;
        // called by our name, not apex, in the top row and ps
        remote.announce(name);
        Ok(Tool { remote, watched: BTreeSet::new(), ours: BTreeMap::new(), events: VecDeque::new(), own: VecDeque::new(), incoming: BTreeMap::new() })
    }

    /// The session's id, and its label: what `apexsession` and
    /// `apexsessionlabel` say in a command the session runs, so a tool
    /// can tell whether a window a record names is one of this
    /// session's and offer verbs on it.
    pub fn session(&self) -> (String, String) {
        let meta = &self.remote.node.state.meta;
        (meta.id.clone(), meta.label.clone())
    }

    /// This tool's attachment: one of `meta().attachments`.
    pub fn attachment(&self) -> AttachmentId {
        self.remote.attachment()
    }

    /// The attachment's name.
    pub fn name(&self) -> String {
        self.remote.node.state.meta.attachments.get(&self.remote.attachment()).map(|a| a.name.clone()).unwrap_or_default()
    }

    /// The daemon's socket, for a tool starting others.
    pub fn socket(&self) -> PathBuf {
        apex_server::daemon::default_socket()
    }

    /// The ids of the daemon's sessions, those there are now: asked of
    /// it on a connection of its own.
    pub fn sessions(&self) -> Result<Vec<String>> {
        apex_server::remote::list_sessions(&self.socket()).map(|l| l.into_iter().map(|s| s.id).collect()).map_err(|e| Error(e.to_string()))
    }

    // ---- events ----------------------------------------------------------

    /// The next thing that happened, waiting up to `timeout` (`None`:
    /// as long as it takes): `Ok(None)` when the wait ran out with
    /// nothing; an error with `is_closed` once the session is over.
    pub fn next_event(&mut self, timeout: Option<Duration>) -> Result<Option<Event>> {
        let deadline = timeout.map(|t| std::time::Instant::now() + t);
        loop {
            // whatever the link has already brought, even with no time to wait
            let alive = self.drain();
            if let Some(ev) = self.events.pop_front() {
                return Ok(Some(ev));
            }
            if !alive {
                return Err(CLOSED.into());
            }
            let wait = match deadline {
                Some(d) => {
                    let left = d.saturating_duration_since(std::time::Instant::now());
                    if left.is_zero() {
                        return Ok(None);
                    }
                    left.min(Duration::from_millis(100))
                }
                None => Duration::from_millis(100),
            };
            if !self.step(wait) {
                return Ok(None);
            }
        }
    }

    /// Every message the link holds, without waiting; false when the
    /// link ended.
    fn drain(&mut self) -> bool {
        loop {
            match self.remote.link.rx.try_recv() {
                Ok(m) => {
                    self.before(&m);
                    if !self.remote.handle(m) {
                        return false;
                    }
                    self.after();
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return true,
                Err(_) => return false,
            }
        }
    }

    /// One message from the link, or a moment's wait; false when the
    /// link ended.
    fn step(&mut self, timeout: Duration) -> bool {
        match self.remote.link.rx.recv_timeout(timeout) {
            Ok(m) => {
                self.before(&m);
                let alive = self.remote.handle(m);
                self.after();
                alive
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                self.after();
                true
            }
            Err(_) => false,
        }
    }

    /// Edits by others to a watched window's body, seen before they land
    /// in the replica.
    fn before(&mut self, m: &ServerMsg) {
        let ServerMsg::Entries { shard, entries } = m else { return };
        let Shard::Buffer(b) = shard else { return };
        let Some(w) = self.watched.iter().copied().find(|w| self.remote.node.pane(*w).and_then(|x| x.body_buffer()) == Some(*b)) else { return };
        for e in entries {
            if let Op::Buffer(BufferOp::Edit { q0, nd, text, .. }) = &e.op {
                if let Some(i) = self.own.iter().position(|(ob, oq0, ond, otext)| ob == b && oq0 == q0 && ond == nd && otext == text) {
                    self.own.remove(i);
                    continue;
                }
                self.events.push_back(Event::Edit(Edit { window: w.window, face: w.face, q0: *q0, nd: *nd, text: text.clone() }));
            }
        }
    }

    /// After messages: plumbs for our rules, and our windows renamed or
    /// gone.
    fn after(&mut self) {
        // requests for what it serves: gathered until their end, then one
        // event each; other streams' frames left where they were
        let frames = std::mem::take(&mut self.remote.link.io);
        for (stream, frame) in frames {
            if stream < 0x8000_0000 {
                self.remote.link.io.push((stream, frame));
                continue;
            }
            match frame {
                apex_server::proto::IoFrame::Request { method, url, headers } => {
                    let path = url.strip_prefix("tool://").and_then(|r| r.find('/').map(|i| r[i..].to_string())).unwrap_or_else(|| "/".into());
                    self.incoming.insert(stream, Served { stream, method, url, path, headers, body: Vec::new() });
                }
                apex_server::proto::IoFrame::Body(b) => {
                    if let Some(s) = self.incoming.get_mut(&stream) {
                        s.body.extend_from_slice(&b);
                    }
                }
                apex_server::proto::IoFrame::End => {
                    if let Some(s) = self.incoming.remove(&stream) {
                        self.events.push_back(Event::Request(s));
                    }
                }
                apex_server::proto::IoFrame::Reset { .. } => {
                    self.incoming.remove(&stream);
                }
                apex_server::proto::IoFrame::Response { .. } => {}
            }
        }
        // its pages': links followed, and what happened in them
        for (id, request) in std::mem::take(&mut self.remote.link.asks) {
            if let apex_server::proto::Request::Navigate { window, url } = request {
                self.events.push_back(Event::Navigate(Navigation { id, window, url }));
            }
        }
        for (window, event) in std::mem::take(&mut self.remote.link.window_events) {
            self.events.push_back(Event::Page { window, event });
        }
        let plumbs: Vec<ToolPlumb> = std::mem::take(&mut self.remote.link.plumbs);
        for p in plumbs {
            let (window, face) = (p.ctx.window(), p.ctx.at().and_then(|at| at.face));
            let range = |s: Option<Span>| s.map(|s| Range { q0: s.q0, q1: s.q1 });
            self.events.push_back(Event::Plumb(Plumb { id: p.id, rule: p.rule, verb: p.verb, text: p.text, dir: p.dir, window, face, groups: p.groups, at: range(p.at), sel: range(p.sel), swept: p.swept, word: range(p.word) }));
        }
        let mut gone = Vec::new();
        for (w, (path, label)) in self.ours.iter_mut() {
            match self.remote.node.pane(*w) {
                // (a face is where its tool put it and called what its
                // tool called it: only a window's own are news)
                Some(_) if w.face.is_some() => {}
                Some(_) => {
                    let now = self.remote.node.path_of(*w);
                    if now != *path {
                        *path = now.clone();
                        self.events.push_back(Event::Renamed { window: w.window, path: now });
                    }
                    let now = self.remote.node.label_of(*w);
                    if now != *label {
                        *label = now.clone();
                        self.events.push_back(Event::Relabeled { window: w.window, label: now });
                    }
                }
                None => gone.push(*w),
            }
        }
        for w in gone {
            self.ours.remove(&w);
            self.watched.remove(&w);
            self.events.push_back(match w.face {
                Some(_) => Event::Unfaced { face: w },
                None => Event::Deleted { window: w.window },
            });
        }
    }

    /// Answer a request for something the tool serves: its status, its
    /// headers (`Content-Type` above all) and its body.
    pub fn respond(&mut self, req: &Served, status: u16, headers: &[(&str, &str)], body: &[u8]) -> Result<()> {
        use apex_server::proto::{ClientMsg, IoFrame};
        let stream = req.stream;
        let headers: Vec<(String, String)> = headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        self.remote.send(&ClientMsg::Io { stream, frame: IoFrame::Response { status, headers } });
        for chunk in body.chunks(256 * 1024) {
            self.remote.send(&ClientMsg::Io { stream, frame: IoFrame::Body(chunk.to_vec()) });
        }
        self.remote.send(&ClientMsg::Io { stream, frame: IoFrame::End });
        Ok(())
    }

    /// The tool handles the pages it owns: links followed in them come to
    /// it to answer (`Event::Navigate`), and what happens in them
    /// (`Event::Page`). Before this, a link does what it would with no
    /// owner, and nothing is said.
    pub fn handle_pages(&mut self) {
        self.remote.link.answers_navigation = true;
        self.remote.link.wants_window_events = true;
    }

    /// Say `json` to the script of a page the tool owns: its
    /// `apex.onmessage` is handed it, on the client showing it. Not kept:
    /// a page that wants it again asks (`apex.send`).
    pub fn post_to_page(&mut self, w: impl Into<FaceRef>, json: &str) -> Result<()> {
        let w = w.into();
        self.remote.send(&apex_server::proto::ClientMsg::PostToPage { window: w, json: json.to_string() });
        Ok(())
    }

    /// Answer a followed link: there, somewhere else, or nowhere (the
    /// tool has done what it means).
    pub fn answer_navigation(&mut self, n: &Navigation, answer: NavAnswer) -> Result<()> {
        self.remote.answer(n.id, apex_server::proto::Answer::Navigate(answer));
        Ok(())
    }

    /// Answer a plumb: taken, or refused (the next rule is tried).
    pub fn answer(&mut self, p: &Plumb, taken: bool) -> Result<()> {
        self.remote.plumb_ack(p.id, taken);
        Ok(())
    }

    /// Propose and wait for the answer, every message on the way seen
    /// for events.
    fn propose(&mut self, p: Proposal) -> Result<Option<WindowId>> {
        let id = self.remote.link.propose(p);
        let deadline = std::time::Instant::now() + TIMEOUT;
        loop {
            if let Some(r) = self.remote.link.applied.remove(&id) {
                return r.map_err(Error);
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return Err("timed out waiting for the session".into());
            }
            if !self.step(left.min(Duration::from_millis(50))) {
                return Err("the session is gone".into());
            }
        }
    }

    // ---- windows ---------------------------------------------------------

    /// The session's windows.
    pub fn windows(&self) -> Vec<WindowInfo> {
        let node = &self.remote.node;
        let mut out: Vec<WindowInfo> = node.state.windows.keys().copied().map(|w| self.window_info(w.into())).collect();
        out.sort_by_key(|w| w.id);
        out
    }

    /// Body `w` as a `WindowInfo`: a window's own body (what a
    /// `WindowId` reads as), or a face's, under its window's id.
    fn window_info(&self, w: FaceRef) -> WindowInfo {
        let node = &self.remote.node;
        let faces = node.state.window(w.window).map(|x| x.faces.iter().map(|f| (FaceRef::of(w.window, f.id), node.face_name(FaceRef::of(w.window, f.id)).unwrap_or_default().to_string())).collect()).unwrap_or_default();
        WindowInfo {
            id: w.window,
            path: node.path_of(w),
            label: node.label_of(w),
            status: node.status_of(w).map(|s| Status { state: s.state, kind: s.kind, progress: s.progress, msg: s.msg }),
            kind: node.kind_of(w),
            scratch: node.scratch_of(w),
            live: node.live_of(w),
            dirty: node.unsaved_of(w),
            stashed: node.state.layout.is_stashed(w.window),
            owner: node.owner_of(w).map(String::from),
            waiting: node.waiting_of(w).is_some(),
            note: node.window_note(w.window).map(String::from),
            meta: node.pane(w).map(|p| p.meta.clone()).unwrap_or_default(),
            text_type: node.type_of(w),
            faces,
        }
    }

    /// A window, if it exists: its path, label, kind and so on.
    pub fn window(&self, w: impl Into<FaceRef>) -> Option<WindowInfo> {
        let w = w.into();
        self.remote.node.pane(w).map(|_| self.window_info(w))
    }

    fn body_of(&self, w: impl Into<FaceRef>) -> Result<BufferId> {
        let w = w.into();
        self.remote.node.pane(w).ok_or_else(|| Error(format!("no window {w}")))?.body_buffer().ok_or_else(|| "not a text window".into())
    }

    /// A new, empty window for a file at `path` in the last column.
    pub fn new_window(&mut self, path: &str) -> Result<WindowId> {
        self.new_window_as(path, None, false, false)
    }

    /// A new, empty scratch window (no file behind it: a transcript, a
    /// report) at `path` -- a directory, say -- labelled.
    pub fn new_scratch(&mut self, path: &str, label: Option<&str>) -> Result<WindowId> {
        self.new_window_as(path, label, true, false)
    }

    /// A new diagnostic window (scratch, at `path`, labelled): the
    /// tool's report on how things stand -- its errors, a server's
    /// diagnostics and state -- made stashed, as an +Errors window is,
    /// what is new in it said in a toast; its progress (`set_status`)
    /// shown on its card in the stash.
    pub fn new_diagnostic(&mut self, path: &str, label: Option<&str>) -> Result<WindowId> {
        self.new_window_as(path, label, true, true)
    }

    fn new_window_as(&mut self, path: &str, label: Option<&str>, scratch: bool, diagnostic: bool) -> Result<WindowId> {
        let col = self.remote.node.state.layout.cols.last().map(|c| c.id).ok_or("no column")?;
        let w = self.propose(Proposal::NewWindow { col, name: path.to_string(), label: label.map(str::to_string), scratch, diagnostic })?.ok_or("no window made")?;
        self.remember(w);
        Ok(w)
    }

    /// A new window in the last column showing `html` as a page (WEB.md
    /// §3), at `path` (the file or directory it is about), labelled. Its
    /// body is the HTML, so `replace` rewrites the page in place: a tool
    /// with something to show that is not text keeps one window and
    /// writes it again. It is scratch, so nothing for Del to ask about.
    pub fn new_page(&mut self, path: &str, label: Option<&str>, html: &str) -> Result<WindowId> {
        let col = self.remote.node.state.layout.cols.last().map(|c| c.id).ok_or("no column")?;
        let w = self.propose(Proposal::open_html(col, path, html, label.map(str::to_string)))?.ok_or("no window made")?;
        self.remember(w);
        Ok(w)
    }

    /// A page of `html` as a lens on window `base` (DESIGN.md "Lenses"):
    /// a face of it, shown in its place over whatever it showed, until
    /// the face is taken away (`delete`), the window goes, or this tool
    /// does. Ours, as `new_page`'s is. `face` is what this way of seeing
    /// the window is called (`[a-z][a-z0-9-]*`): it is named by it after
    /// its window, `%12%face` (DESIGN.md "Names"). What comes back is
    /// the face, which every call that takes a window takes: it has no
    /// window id of its own.
    pub fn lens_page(&mut self, base: WindowId, face: &str, path: &str, label: Option<&str>, html: &str) -> Result<FaceRef> {
        let page = apex_core::NewPage { content: apex_core::NewContent::Html { name: path.to_string(), text: html.to_string() }, via: apex_core::Via::Host, base: String::new(), label: label.map(str::to_string) };
        self.put_face(base, face, apex_server::FaceBody::Page(page))
    }

    /// A face put on `base`, ours: the one of ours on top of it once
    /// the session has answered.
    fn put_face(&mut self, base: WindowId, face: &str, body: apex_server::FaceBody) -> Result<FaceRef> {
        let me = self.remote.attachment();
        let had: Vec<FaceId> = self.remote.node.state.window(base).map(|w| w.faces.iter().map(|f| f.id).collect()).unwrap_or_default();
        self.propose(Proposal::Face { window: base, by: me, body, name: face.to_string() })?.ok_or("no lens made")?;
        let made = self.remote.node.state.window(base).ok().and_then(|w| w.faces.iter().rev().find(|f| f.by == me && !had.contains(&f.id)).map(|f| FaceRef::of(base, f.id))).ok_or("no lens made")?;
        self.remember(made);
        Ok(made)
    }

    /// Give window `w`'s text an outline: its items (a symbol each, say),
    /// in order, each where it is in the text -- which moves with the
    /// edits -- or none. The client shows it down the window's scrollbar,
    /// and the pointer there lists it to go to; it goes with this tool.
    pub fn set_outline(&mut self, w: impl Into<FaceRef>, items: Option<Vec<apex_core::OutlineItem>>) -> Result<()> {
        self.set_outline_shown(w, items, OutlineShow::default())
    }

    /// `set_outline`, with how its list is to be shown (`OutlineShow`):
    /// a lead its titles share, listed once over them and left off each
    /// (a diff's files' directory), and whether the list is made wide
    /// enough to read them whole. Where a title too long for its row is
    /// cut is each item's own to say (`OutlineItem::crop`). The means
    /// are apex's; which to use is the tool's, which knows what its
    /// entries are.
    pub fn set_outline_shown(&mut self, w: impl Into<FaceRef>, items: Option<Vec<apex_core::OutlineItem>>, show: OutlineShow) -> Result<()> {
        let w = w.into();
        let b = self.body_of(w)?;
        let by = self.remote.attachment();
        self.propose(Proposal::Outline { buffer: b, by, items, show })?;
        Ok(())
    }

    /// How window `w`'s outline is to be shown, as its provider said.
    pub fn outline_show(&self, w: impl Into<FaceRef>) -> OutlineShow {
        self.remote.node.outline_show(w)
    }

    /// A text lens of the tool's on window `base` (DESIGN.md "Lenses"):
    /// `text` in a scratch buffer called `path`, a face of `base` shown
    /// in its place until the face is taken away, the window goes, or
    /// this tool does. Ours, as `new_window`'s is; `replace` rewrites
    /// it. `face` names it after its window, as `lens_page`'s does.
    pub fn lens_text(&mut self, base: WindowId, face: &str, path: &str, text: &str) -> Result<FaceRef> {
        self.put_face(base, face, apex_server::FaceBody::Scratch { name: path.to_string(), text: text.to_string() })
    }

    /// The body window `w` shows: its top face, or its own.
    pub fn shown(&self, w: WindowId) -> FaceRef {
        self.remote.node.shown(w)
    }

    /// The body under face `w` in its window: what shows when it goes.
    pub fn under(&self, w: FaceRef) -> Option<FaceRef> {
        self.remote.node.under(w)
    }

    /// Window `w`'s outline, whatever its body, as the scrollbar shows
    /// it (`apex_server::outline`): the outline a tool gave its text, a
    /// terminal's commands, a page's headings or marked elements. Each
    /// entry says where it is, for `reveal`; `None` when it has none.
    pub fn outline(&self, w: impl Into<FaceRef>) -> Option<Vec<OutlineEntry>> {
        let w = w.into();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        apex_server::outline::of(&self.remote.node, w, now)
    }

    /// Which of window `w`'s outline's `entries` it is showing: the last
    /// at or before the top of its view. `None` for a page, whose scroll
    /// only its clients know.
    pub fn outline_current(&self, w: impl Into<FaceRef>, entries: &[OutlineEntry]) -> Option<usize> {
        let w = w.into();
        apex_server::outline::current(&self.remote.node, w, entries)
    }

    /// Window `w` shown at `at`, one of its outline's entries, on every
    /// client: a text with the entry's line at the top and dot there, a
    /// terminal scrolled to the command's prompt, a page to the entry.
    pub fn reveal(&mut self, w: impl Into<FaceRef>, at: OutlineAt) -> Result<()> {
        let w = w.into();
        match (self.window_body(w), at) {
            (Some(apex_core::Body::Text(b)), OutlineAt::Text(a)) => {
                let (a, start) = self.remote.node.state.buffer(b).map(|buf| {
                    let a = a.min(buf.text.len());
                    (a, buf.text.line_start(buf.text.line_of(a)))
                }).map_err(|e| Error(e.to_string()))?;
                self.propose(Proposal::Origin { view: w.view(), at: start })?;
                self.propose(Proposal::Select { view: w.view(), q0: a, q1: a })?;
            }
            (Some(apex_core::Body::Term(t)), OutlineAt::Term(line)) => {
                let top = self.remote.node.state.terms.get(&t).map(|x| x.top).unwrap_or(0);
                self.remote.send(&ClientMsg::TermScroll { term: t, delta: line as i64 - top as i64, at: None });
            }
            (Some(apex_core::Body::Page(_)), OutlineAt::Page(i)) => {
                self.propose(Proposal::PageScroll { window: w, scroll: Some(Scroll::Outline(i)) })?;
            }
            // a file shown as itself: its page, as `name:n` goes to it
            (Some(apex_core::Body::Text(_)), OutlineAt::Sheet(n)) => {
                self.propose(Proposal::PageScroll { window: w, scroll: Some(Scroll::Line(n)) })?;
            }
            (None, _) => return Err(Error(format!("no window {w}"))),
            _ => return Err("not where that window's outline is".into()),
        }
        Ok(())
    }

    /// Scroll page `w`, on every client showing it: to a source line's
    /// mark (a converter's `data-line`), or a fraction of the way down.
    pub fn scroll_page(&mut self, w: impl Into<FaceRef>, scroll: apex_core::Scroll) -> Result<()> {
        let w = w.into();
        self.propose(Proposal::PageScroll { window: w, scroll: Some(scroll) })?;
        Ok(())
    }

    /// Give window `w` an input strip with `text` in it (a draft put
    /// back), the caret at its end, or take it away (`None`). Text the
    /// user writes there is the tool's to take (`take_input`), when the
    /// user sends it (`Send`, ⌘↩ in the strip).
    pub fn set_input(&mut self, w: impl Into<FaceRef>, text: Option<&str>) -> Result<()> {
        let w = w.into();
        self.propose(Proposal::Input { window: w, text: text.map(str::to_string) })?;
        Ok(())
    }

    /// What is in window `w`'s input strip, if it has one.
    pub fn input(&self, w: impl Into<FaceRef>) -> Option<String> {
        let w = w.into();
        let b = self.remote.node.pane(w)?.input?;
        self.remote.node.state.buffer(b).ok().map(|b| b.text.to_string())
    }

    /// The text in window `w`'s input strip, taken: the strip left empty.
    /// An error, and the text left, when the user typed meanwhile.
    pub fn take_input(&mut self, w: impl Into<FaceRef>) -> Result<String> {
        let w = w.into();
        let b = self.remote.node.pane(w).and_then(|x| x.input).ok_or("no input strip")?;
        let buf = self.remote.node.state.buffer(b).map_err(|e| e.to_string())?;
        let (text, len, version) = (buf.text.to_string(), buf.text.len(), buf.version);
        if len > 0 {
            self.propose(Proposal::ReplaceRange { select: false, dir: None, buffer: b, version, q0: 0, q1: len, text: String::new() })?;
        }
        Ok(text)
    }

    /// Type `text` into window `w`'s terminal, as a paste (bracketed,
    /// where the program asks for it); a final newline is the Enter key.
    pub fn term_send(&mut self, w: WindowId, text: &str) -> Result<()> {
        let t = self.term_of(w)?;
        let (text, enter) = match text.strip_suffix('\n').or_else(|| text.strip_suffix('\r')) {
            Some(t) => (t, true),
            None => (text, false),
        };
        if !text.is_empty() {
            self.remote.send(&ClientMsg::TermPaste { term: t, text: text.to_string() });
        }
        if enter {
            // apart from the paste, or the program may take it for part
            // of it (`term_enter`)
            if text.is_empty() {
                self.term_key(w, "enter", Some("\r"))?;
            } else {
                self.term_enter(w)?;
            }
        }
        Ok(())
    }

    /// Type `text` into window `w`'s terminal as keys, byte for byte: no
    /// paste brackets round it and nothing made of its newlines (a line
    /// feed is ^J, what an agent's prompt takes as a line break where
    /// Enter, a return, would send it).
    pub fn term_keys(&mut self, w: WindowId, text: &str) -> Result<()> {
        let t = self.term_of(w)?;
        self.remote.send(&ClientMsg::TermKey { term: t, key: apex_server::TermKey { key: String::new(), text: Some(text.to_string()), shift: false, control: false, alt: false } });
        Ok(())
    }

    /// Enter in window `w`'s terminal after text just put there, a moment
    /// apart from it (`term::ENTER_AFTER`): a program reading both at
    /// once can take the return for part of the text, and submit nothing.
    pub fn term_enter(&mut self, w: WindowId) -> Result<()> {
        std::thread::sleep(apex_server::term::ENTER_AFTER);
        self.term_key(w, "enter", Some("\r"))
    }

    /// Press a key in window `w`'s terminal: its name (`enter`,
    /// `escape`, `c` with control...) and the text it types.
    pub fn term_key(&mut self, w: WindowId, key: &str, text: Option<&str>) -> Result<()> {
        let t = self.term_of(w)?;
        self.remote.send(&ClientMsg::TermKey { term: t, key: apex_server::TermKey { key: key.to_string(), text: text.map(str::to_string), shift: false, control: false, alt: false } });
        Ok(())
    }

    fn term_of(&self, w: WindowId) -> Result<TermId> {
        match self.window_body(w) {
            Some(apex_core::Body::Term(t)) => Ok(t),
            _ => Err(Error(format!("window {} is not a terminal", w.0))),
        }
    }

    /// What window `w`'s body is: text, a terminal, a page (and whose
    /// document: a buffer's, or at an address).
    pub fn window_body(&self, w: impl Into<FaceRef>) -> Option<apex_core::Body> {
        let w = w.into();
        self.remote.node.pane(w).map(|x| x.body)
    }

    /// The attachment that owns window `w`, if a tool does.
    pub fn window_owner(&self, w: impl Into<FaceRef>) -> Option<AttachmentId> {
        let w = w.into();
        let a = self.remote.node.pane(w).and_then(|x| x.owner)?;
        self.remote.node.state.meta.attachments.contains_key(&a).then_some(a)
    }

    /// What the programs in window `w`'s terminal say they are doing
    /// (OSC 7501, `apex_core::status`): its records, by id; none for a
    /// window not a terminal's, or a terminal whose programs say nothing.
    /// A terminal that has them is marked by apex from them (its handle,
    /// its notification): a tool need not mark it too.
    pub fn term_status(&self, w: WindowId) -> Vec<apex_core::status::Record> {
        let node = &self.remote.node;
        match node.state.window(w).map(|x| x.body) {
            Ok(apex_core::Body::Term(t)) => node.state.terms.get(&t).map(|x| x.status.clone()).unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// A page at an address (ARCHITECTURE.md §5), fetched through the
    /// session's host: in window `near`'s column, else the last. The tool
    /// owns it: its links come to it (`handle_pages`), and its tag's
    /// words are the tool's to answer.
    pub fn new_web_page(&mut self, url: &str, near: Option<WindowId>) -> Result<WindowId> {
        let node = &self.remote.node;
        let col = near.and_then(|w| node.column_of(w).ok()).or_else(|| node.state.layout.cols.last().map(|c| c.id)).ok_or("no column")?;
        let w = self.propose(Proposal::open_url(col, url))?.ok_or("no window made")?;
        self.set_owner(w, true)?;
        self.remember(w);
        Ok(w)
    }

    /// Page `w` goes to `url` (every client showing it follows).
    pub fn navigate(&mut self, w: impl Into<FaceRef>, url: &str) -> Result<()> {
        let w = w.into();
        self.propose(Proposal::Navigate { window: w, url: url.to_string() })?;
        Ok(())
    }

    /// Page `w` loaded again, on every client showing it.
    pub fn reload(&mut self, w: impl Into<FaceRef>) -> Result<()> {
        let w = w.into();
        self.propose(Proposal::Reload { window: w })?;
        Ok(())
    }

    /// Window `w`'s text drawn as the diff it is (`diff`, which makes
    /// such a window, says how), or as its text again: for a tool that
    /// keeps a diff in a window of its own.
    pub fn set_diff(&mut self, w: impl Into<FaceRef>, on: bool) -> Result<()> {
        self.propose(Proposal::Diff { window: w.into(), on })?;
        Ok(())
    }

    /// A diff (what `diff -u` or `git diff` writes) shown as one
    /// (DESIGN.md "Diffs"): its text in a window, drawn by the client
    /// as the diff it is -- each file under its name, its lines numbered
    /// and tinted, the old beside the new where the window is wide
    /// enough, the lines between hunks brought by a press on what
    /// stands for them. The text is the diff's own (its colour taken
    /// out), so what is selected, looked for and copied is the diff; a
    /// line's number opens its file there, the paths in the diff taken
    /// under `dir` (the tool's own directory when empty). It is `dir`'s
    /// window labelled Diff, made in the last column the first time and
    /// written over after that, and shown either way; a scratch window,
    /// so there is nothing for `Del` to ask about.
    pub fn diff(&mut self, text: &str, dir: &str) -> Result<WindowId> {
        let dir = if dir.is_empty() { std::env::current_dir().map_err(|e| e.to_string())? } else { std::path::absolute(dir).map_err(|e| format!("{dir}: {e}"))? };
        let text = apex_diff::uncoloured(text);
        let path = format!("{}/", dir.display().to_string().trim_end_matches('/'));
        let was = self.windows().into_iter().find(|w| w.kind != WinKind::Page && w.scratch && w.path == path && w.label.as_deref() == Some(apex_diff::LABEL));
        let was_there = was.is_some();
        let w = match was {
            Some(w) => w.id,
            None => self.new_scratch(&path, Some(apex_diff::LABEL))?,
        };
        self.replace(w, 0, END, &text)?;
        self.propose(Proposal::Diff { window: w.into(), on: true })?;
        // what it is, where windows say that by an icon: a plus over
        // a minus (an outline only: a diff holds nothing unsaved)
        if self.offer_icon(DIFF_ICON, DIFF_ICON_SVG, None).is_ok() {
            let _ = self.set_icon(w, Some(DIFF_ICON));
        }
        // shown: a new one from its top; one written again where it is
        // showing, so that whoever is reading it is not scrolled away
        let at = was_there.then(|| self.remote.node.pane(w).and_then(|p| p.body_buffer()).and_then(|b| self.remote.node.state.buffer(b).ok()).and_then(|b| b.views.get(&ViewId::Body(w)).map(|v| v.origin))).flatten().unwrap_or(0);
        self.propose(Proposal::Show { view: ViewId::Body(w), at })?;
        Ok(w)
    }

    /// The file (or directory) of this name shown, opened if it is not
    /// open, at `line` (1-based) when given.
    pub fn open(&mut self, name: &str, line: Option<usize>) -> Result<WindowId> {
        let pos = line.map(Pos::Line).unwrap_or(Pos::Keep);
        self.propose(Proposal::Goto { loc: Loc { session: None, name: name.to_string(), pos } })?;
        // the file may be on its way: wait for its window
        let deadline = std::time::Instant::now() + TIMEOUT;
        loop {
            if let Some(w) = self.remote.node.window_named(name) {
                self.remember(w);
                return Ok(w);
            }
            if std::time::Instant::now() > deadline {
                return Err(format!("{name}: not opened").into());
            }
            if !self.step(Duration::from_millis(50)) {
                return Err("the session is gone".into());
            }
        }
    }

    /// Take the user to one of the session's windows (as `open` does a
    /// file's): shown, and landed on.
    pub fn bring(&mut self, w: WindowId) -> Result<()> {
        self.tag_of(w)?;
        self.propose(Proposal::Goto { loc: Loc { session: None, name: w.0.to_string(), pos: Pos::Keep } })?;
        Ok(())
    }

    /// Show another session, at a window there when given: a UI leading
    /// this session switches to it. The session is named by its id, a
    /// unique prefix of it, or its label; the window by its id there.
    pub fn switch(&mut self, session: &str, window: Option<WindowId>) -> Result<()> {
        self.propose(Proposal::Switch { session: session.to_string(), window })?;
        Ok(())
    }

    /// The window's whole text.
    pub fn read(&self, w: impl Into<FaceRef>) -> Result<String> {
        let w = w.into();
        let b = self.body_of(w)?;
        Ok(self.remote.node.state.buffer(b).map_err(|e| e.to_string())?.text.to_string())
    }

    /// The window's selection (dot).
    pub fn selection(&self, w: impl Into<FaceRef>) -> Result<Range> {
        let w = w.into();
        let (q0, q1) = self.remote.node.selection(w.view()).map_err(|e| e.to_string())?;
        Ok(Range { q0, q1 })
    }

    /// Replace the characters `[q0, q1)` with `text`; `END` for either
    /// means the end of the text. Dot is left where the edit leaves it;
    /// nothing is selected on the tool's behalf. An error, and nothing
    /// written, when the text changed since this tool's replica last saw
    /// it (the user typing meanwhile): read again and retry.
    pub fn replace(&mut self, w: impl Into<FaceRef>, q0: usize, q1: usize, text: &str) -> Result<()> {
        let w = w.into();
        let b = self.body_of(w)?;
        let buf = self.remote.node.state.buffer(b).map_err(|e| e.to_string())?;
        let (len, version) = (buf.text.len(), buf.version);
        let (q0, q1) = (q0.min(len), q1.min(len));
        if q1 < q0 {
            return Err("q1 before q0".into());
        }
        if self.watched.contains(&w) {
            // ours, when it comes back; a bounded memory, should the
            // leader have changed it on the way
            self.own.push_back((b, q0, q1 - q0, text.to_string()));
            if self.own.len() > 256 {
                self.own.pop_front();
            }
        }
        let r = self.propose(Proposal::ReplaceRange { select: false, dir: None, buffer: b, version, q0, q1, text: text.to_string() });
        if r.is_err() && self.watched.contains(&w) {
            // it did not land: not ours to expect back
            self.own.pop_back();
        }
        r?;
        Ok(())
    }

    /// Replace several ranges at once: each `(q0, q1, text)` in the text
    /// as it stands now, in order and apart (`END` for the end). One
    /// undo step, and all or nothing: an error, and nothing written,
    /// when the text changed since this tool's replica last saw it, as
    /// for `replace`. What a tool writing a window it renders afresh
    /// wants, its changes several and none of them to land alone.
    pub fn edit(&mut self, w: impl Into<FaceRef>, edits: &[(usize, usize, String)]) -> Result<()> {
        let w = w.into();
        let b = self.body_of(w)?;
        let buf = self.remote.node.state.buffer(b).map_err(|e| e.to_string())?;
        let (len, version) = (buf.text.len(), buf.version);
        let edits: Vec<(usize, usize, String)> = edits.iter().map(|(q0, q1, t)| ((*q0).min(len), (*q1).min(len), t.clone())).collect();
        if edits.iter().any(|(q0, q1, _)| q1 < q0) || edits.windows(2).any(|p| p[1].0 < p[0].1) {
            return Err("edits out of order or overlapping".into());
        }
        if edits.is_empty() {
            return Ok(());
        }
        let watched = self.watched.contains(&w);
        if watched {
            // ours, when they come back: the leader applies them last
            // first, each where it stood
            for (q0, q1, t) in edits.iter().rev() {
                self.own.push_back((b, *q0, q1 - q0, t.clone()));
            }
            while self.own.len() > 256 {
                self.own.pop_front();
            }
        }
        let r = self.propose(Proposal::Edits { buffer: b, version, edits: edits.clone() });
        if r.is_err() && watched {
            for _ in 0..edits.len().min(self.own.len()) {
                self.own.pop_back();
            }
        }
        r?;
        Ok(())
    }

    /// Add text at the end.
    pub fn append(&mut self, w: impl Into<FaceRef>, text: &str) -> Result<()> {
        let w = w.into();
        self.replace(w, END, END, text)
    }

    /// Add text at `at`, the dot following it: a dot sitting exactly
    /// there is moved past the text, in the same round trip, as a win's
    /// output moves along the point its reader types at. A dot anywhere
    /// else is left where the edit leaves it, so a draft half-typed
    /// keeps its cursor in it while output arrives before it. What a
    /// window a program writes wants: nothing need be clicked to go on
    /// typing at the end of it, and what is typed is not interrupted.
    pub fn insert_following(&mut self, w: impl Into<FaceRef>, at: usize, text: &str) -> Result<()> {
        let w = w.into();
        let b = self.body_of(w)?;
        let buf = self.remote.node.state.buffer(b).map_err(|e| e.to_string())?;
        let (len, version) = (buf.text.len(), buf.version);
        let at = at.min(len);
        if self.watched.contains(&w) {
            // ours, when it comes back, as `replace` remembers its own
            self.own.push_back((b, at, 0, text.to_string()));
            if self.own.len() > 256 {
                self.own.pop_front();
            }
        }
        self.propose(Proposal::Insert { buffer: b, version, at, text: text.to_string(), follow: true })?;
        Ok(())
    }

    pub fn select(&mut self, w: impl Into<FaceRef>, q0: usize, q1: usize) -> Result<()> {
        let w = w.into();
        self.body_of(w)?;
        self.propose(Proposal::Select { view: w.view(), q0, q1 })?;
        Ok(())
    }

    /// Bring the text at `at` into view: the window is scrolled only if
    /// `at` is off screen (and grown if it shows no lines). Nothing else
    /// moves: not dot, not the mouse, not the back stack. What a tool
    /// keeping a line it changed in sight wants, where `open` would jump
    /// the user there. acme's `show` after `addr=`.
    pub fn show(&mut self, w: impl Into<FaceRef>, at: usize) -> Result<()> {
        let w = w.into();
        self.body_of(w)?;
        self.propose(Proposal::Show { view: w.view(), at })?;
        Ok(())
    }

    /// Where window `w`'s text is scrolled to: the place of the first
    /// rune it shows. None for a window that is not text.
    pub fn origin(&self, w: impl Into<FaceRef>) -> Option<usize> {
        let w = w.into();
        let node = &self.remote.node;
        let b = node.pane(w)?.body_buffer()?;
        node.state.buffer(b).ok()?.views.get(&w.view()).map(|v| v.origin)
    }

    /// Window `w`'s text scrolled so that `at` is on its first line: put
    /// back where it was (`origin`), as a lens going leaves the window
    /// under it. Dot is not moved, and the window is not brought out.
    pub fn set_origin(&mut self, w: impl Into<FaceRef>, at: usize) -> Result<()> {
        let w = w.into();
        self.body_of(w)?;
        self.propose(Proposal::Origin { view: w.view(), at })?;
        Ok(())
    }

    /// `show` at the start of line `n` (1-based).
    pub fn show_line(&mut self, w: impl Into<FaceRef>, n: usize) -> Result<()> {
        let w = w.into();
        let at = self.line_start(w, n)?;
        self.show(w, at)
    }

    /// The characters `[q0, q1)` of line `n` (1-based), the newline
    /// excluded; an error past the last line.
    pub fn line(&self, w: impl Into<FaceRef>, n: usize) -> Result<Range> {
        let w = w.into();
        let b = self.body_of(w)?;
        let text = &self.remote.node.state.buffer(b).map_err(|e| e.to_string())?.text;
        let (q0, q1) = text.line_range(n.saturating_sub(1)).ok_or_else(|| format!("no line {n}"))?;
        Ok(Range { q0, q1 })
    }

    fn line_start(&self, w: impl Into<FaceRef>, n: usize) -> Result<usize> {
        let w = w.into();
        Ok(self.line(w, n)?.q0)
    }

    /// The window's tag: the user's words (and a tool's). apex's own
    /// (`Del Snarf Undo Put` ...) are no text in it but the window's
    /// state, and its path and label are its own (`window`).
    pub fn tag(&self, w: impl Into<FaceRef>) -> Result<String> {
        let w = w.into();
        let b = self.tag_of(w)?;
        Ok(self.remote.node.state.buffer(b).map_err(|e| e.to_string())?.text.to_string())
    }

    /// Write it: `text`, the whole of it -- nothing that was there is put
    /// back, `Look` included, so a tool furnishing its window's tag says
    /// all of it (`"Look Send"`).
    pub fn set_tag(&mut self, w: impl Into<FaceRef>, text: &str) -> Result<()> {
        let w = w.into();
        let b = self.tag_of(w)?;
        let buf = self.remote.node.state.buffer(b).map_err(|e| e.to_string())?;
        let (len, version) = (buf.text.len(), buf.version);
        self.propose(Proposal::ReplaceRange { select: false, dir: None, buffer: b, version, q0: 0, q1: len, text: format!("{} ", text.trim()) })?;
        Ok(())
    }

    /// The session's top row: its text, the user's words, as a window's
    /// tag has them.
    pub fn top(&self) -> Result<String> {
        let b = self.remote.node.state.layout.top.ok_or_else(|| Error("no top row".into()))?;
        Ok(self.remote.node.state.buffer(b).map_err(|e| e.to_string())?.text.to_string())
    }

    /// `word` put at the end of the top row, unless a word of the row is
    /// it already: the user's words are left as they are, and a word the
    /// user took away is put back only by asking again. Whether it was
    /// put there.
    pub fn top_word(&mut self, word: &str) -> Result<bool> {
        let b = self.remote.node.state.layout.top.ok_or_else(|| Error("no top row".into()))?;
        let buf = self.remote.node.state.buffer(b).map_err(|e| e.to_string())?;
        let text = buf.text.to_string();
        if text.split_whitespace().any(|w| w == word) {
            return Ok(false);
        }
        let (len, version) = (buf.text.len(), buf.version);
        let at = text.trim_end().chars().count();
        let sep = if at == 0 { "" } else { " " };
        self.propose(Proposal::ReplaceRange { select: false, dir: None, buffer: b, version, q0: at, q1: len, text: format!("{sep}{word} ") })?;
        Ok(true)
    }

    fn tag_of(&self, w: impl Into<FaceRef>) -> Result<BufferId> {
        let w = w.into();
        Ok(self.remote.node.pane(w).ok_or_else(|| Error(format!("no window {w}")))?.tag)
    }

    /// Put the window somewhere else: a text window's file renamed (its
    /// buffer's, and so every window on it), a terminal's directory.
    pub fn rename(&mut self, w: impl Into<FaceRef>, path: &str) -> Result<()> {
        let w = w.into();
        self.tag_of(w)?;
        // known before it comes back, as it does while the proposal is
        // answered: not an event of ours
        self.ours.entry(w).and_modify(|(p, _)| *p = path.to_string());
        self.propose(Proposal::SetPath { window: w, path: path.to_string() })?;
        Ok(())
    }

    /// Give the session an icon set called `name` (a word, `meta::
    /// valid_icon`): a drawing in outline and, for a window with
    /// something in it the user has not sent or saved, one filled --
    /// each an SVG in one ink, of which only where it has ink is read.
    /// Simple drawings: they are shown a dozen points across. With no
    /// filled drawing the outline is marked. A window is given it by
    /// name (`set_icon`); the set is the session's, and stays.
    pub fn offer_icon(&mut self, name: &str, outline: &str, filled: Option<&str>) -> Result<()> {
        if !meta::valid_icon(name) {
            return Err(format!("{name}: not an icon's name").into());
        }
        if outline.len().max(filled.map_or(0, str::len)) > meta::ICON_MOST {
            return Err(format!("{name}: an icon's drawing is {} bytes at most", meta::ICON_MOST).into());
        }
        for (filled, svg) in [(false, outline), (true, filled.unwrap_or(""))] {
            let key = meta::icon_key(name, filled);
            if self.remote.node.state.meta.settings.get(&SERVER).and_then(|m| m.get(&key)).map(String::as_str).unwrap_or("") != svg {
                self.set(&key, svg);
            }
        }
        Ok(())
    }

    /// The window's icon, by the name of a set (`offer_icon`); none to
    /// take it away. What the window is, where icons are shown: say it
    /// when that changes, not for how its work stands (`set_status`).
    pub fn set_icon(&mut self, w: impl Into<FaceRef>, name: Option<&str>) -> Result<()> {
        self.set_meta(w, meta::ICON, name)
    }

    /// Give the window a label beside its path (none to take it away).
    pub fn set_label(&mut self, w: impl Into<FaceRef>, label: Option<&str>) -> Result<()> {
        let w = w.into();
        self.tag_of(w)?;
        let label = label.map(str::trim).filter(|l| !l.is_empty()).map(str::to_string);
        self.ours.entry(w).and_modify(|(_, l)| *l = label.clone());
        self.propose(Proposal::label(w, label))?;
        Ok(())
    }

    /// Say how the work behind the window stands (none: it says
    /// nothing): working, its handle turning (its circle filled as far
    /// as the progress says); done, blocked or failed, asking for the
    /// user; its message beside the label and in the sidebar, with how
    /// long it has stood, which the same state and message said again do
    /// not change. It holds while the tool is attached.
    pub fn set_status(&mut self, w: impl Into<FaceRef>, status: Option<Status>) -> Result<()> {
        let w = w.into();
        self.tag_of(w)?;
        let by = self.remote.attachment();
        let now = self.remote.node.status_of(w);
        let same = match (&now, &status) {
            (None, None) => true,
            (Some(n), Some(s)) => n.by == by && (n.state, n.kind, n.progress, &n.msg) == (s.state, s.kind, s.progress, &s.msg),
            _ => false,
        };
        if same {
            return Ok(());
        }
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let status = status.map(|s| apex_core::WindowStatus { state: s.state, kind: s.kind, progress: s.progress.map(|p| p.min(100)), msg: s.msg, by, since });
        self.propose(Proposal::SetStatus { window: w, status })?;
        Ok(())
    }

    /// Ask for the user's attention about a window: an agent ready for
    /// more, a build done. The window is notified, which its handle shows;
    /// while any window is, the session's handle (the square at the top
    /// left) and its tab in the app take the notification colour, and a
    /// click on the session's handle takes the user to the oldest. A
    /// window has one notification at a time: raised again, it keeps its
    /// place in the queue. It goes when the tool retracts it (`unnotify`),
    /// when the user takes it or uses the window (a click or a key in it),
    /// when the window goes, or when the tool detaches.
    pub fn notify(&mut self, w: impl Into<FaceRef>) -> Result<()> {
        let w = w.into();
        self.remote.send(&ClientMsg::Notify { window: w.window });
        Ok(())
    }

    /// Retract the window's notification, if this tool raised one.
    pub fn unnotify(&mut self, w: impl Into<FaceRef>) -> Result<()> {
        let w = w.into();
        self.remote.send(&ClientMsg::Unnotify { window: w.window });
        Ok(())
    }

    /// Whether the window is still notified: false once the notification
    /// has been retracted, or the user has taken it or used the window.
    pub fn notified(&self, w: impl Into<FaceRef>) -> bool {
        let w = w.into();
        self.remote.node.window_notified(w.window)
    }

    /// Whether the session is still there, taking in whatever the link
    /// has brought: false once it has ended. A tool with a window of its
    /// own knows it is over when the window goes; one with none -- a tool
    /// that only offers verbs on other windows, or only raises a
    /// notification -- asks this.
    pub fn alive(&mut self) -> bool {
        self.drain()
    }

    /// Claim the window as this tool's: it made it and writes it, so
    /// what is in it is the tool's doing and not a file's contents.
    /// The tag loses its file menu (no `Undo`, `Redo`, `Put`, `Get`)
    /// and `Del` asks nothing, as acme does for as long as a program
    /// holds a window's `event` file. A rule may name the owner
    /// (`Rule::owner`) to speak to one tool's windows and no others,
    /// which is better than guessing at their names. It is not
    /// `set_live`, which comes and goes with the work.
    ///
    /// The claim is by the tool's name, and outlasts it: when the tool
    /// goes the window waits for one of that name, saying so, and so it
    /// is in a dump. A tool takes back what waits for it by claiming it
    /// again, finding what each is by its note (`set_note`); `false`
    /// gives the window up, to be nobody's. A window claimed is the
    /// tool's as one it made is: its renames and its deletion are
    /// reported, though another made it.
    pub fn set_owner(&mut self, w: impl Into<FaceRef>, on: bool) -> Result<()> {
        let w = w.into();
        let by = on.then_some(self.remote.attachment());
        self.propose(Proposal::Own { window: w, by })?;
        if on && !self.ours.contains_key(&w) {
            self.remember(w);
        }
        Ok(())
    }

    /// Say how this tool is started to serve window `w` again -- a command,
    /// as a rule's `start` is -- which a session made again from a dump
    /// runs for a window that waits for it. `None` drops it. A tool that
    /// goes in a session is not started again by it.
    pub fn set_start(&mut self, w: WindowId, start: Option<&str>) -> Result<()> {
        if self.remote.node.window_start(w) == start {
            return Ok(());
        }
        self.propose(Proposal::start(w, start.map(String::from)))?;
        Ok(())
    }

    /// Say `value` of a window under `key` (`apex_core::meta`: a word
    /// of letters, digits, `.`, `-` and `_`; a tool's own keys best
    /// under its name, `agent.thread`), or take back what was said
    /// (`None`). Kept with the window and in a dump; read back by
    /// `WindowInfo::meta`, by `apex win get`, and by a rule's `-says`.
    pub fn set_meta(&mut self, w: impl Into<FaceRef>, key: &str, value: Option<&str>) -> Result<()> {
        let w = w.into();
        if self.remote.node.meta(w, key) == value {
            return Ok(());
        }
        self.propose(Proposal::Set { window: w, key: key.to_string(), value: value.map(String::from) })?;
        Ok(())
    }

    /// Note on a window of ours what we need to take it back -- after
    /// we went, or the session was made again from a dump -- in our own
    /// words; kept with the window, and in a dump. `None` drops it.
    pub fn set_note(&mut self, w: WindowId, note: Option<&str>) -> Result<()> {
        if self.remote.node.window_note(w) == note {
            return Ok(());
        }
        self.propose(Proposal::note(w, note.map(String::from)))?;
        Ok(())
    }

    /// Say the window is clean: what it holds is what it should hold.
    /// The handle stops saying otherwise and `Del` stops asking. A
    /// window a tool writes is dirtied by the writing, and this is how
    /// it says the writing was the point -- acme's `ctl clean`, which
    /// win writes after every write of its own. What the user types
    /// into it afterwards makes it dirty again, which is then worth
    /// saying: it is theirs, and has not been acted on.
    pub fn set_clean(&mut self, w: impl Into<FaceRef>) -> Result<()> {
        let w = w.into();
        let b = self.body_of(w)?;
        let version = self.remote.node.state.buffer(b).map_err(|e| e.to_string())?.version;
        self.propose(Proposal::Clean { buffer: b, version, hash: None })?;
        Ok(())
    }

    /// Mark the window as having this tool behind it: its handle shows
    /// so, and Del does not ask about unsaved text. The mark goes when
    /// the tool detaches.
    pub fn set_live(&mut self, w: impl Into<FaceRef>, on: bool) -> Result<()> {
        let w = w.into();
        let by = on.then_some(self.remote.attachment());
        self.propose(Proposal::Live { window: w, by })?;
        Ok(())
    }

    /// Have window `w`'s body drawn as the document its text describes
    /// (DESIGN.md "Documents"), or as its text again: markdown, with the
    /// few containers a document has beside (`:::prompt`, `:::aside`,
    /// `:::fold`). The text stays what is selected, looked for and
    /// copied; in this window it is read only. With `lens_text`, a
    /// rendered lens of the tool's own; on a lens over a file's own
    /// buffer, that file's preview, always what the file says.
    pub fn set_doc(&mut self, w: impl Into<FaceRef>, on: bool) -> Result<()> {
        let w = w.into();
        self.propose(Proposal::Doc { window: w, on })?;
        Ok(())
    }

    /// Mark the window as a draft: what is in it is the user's, though
    /// no file holds it (a tool's window they write in, a message to
    /// send). Dirty, its handle says so and `Del` asks, as for a file;
    /// `set_clean` when it has been acted on.
    pub fn set_draft(&mut self, w: impl Into<FaceRef>, on: bool) -> Result<()> {
        let w = w.into();
        self.propose(Proposal::Draft { window: w, on })?;
        Ok(())
    }

    /// Set the window in the alternate, fixed-width font, or not: acme's
    /// `Font`, run there when the window is not so already.
    pub fn set_mono(&mut self, w: WindowId, on: bool) -> Result<()> {
        let mono = self.remote.node.state.window(w).map_err(|_| Error(format!("no window {}", w.0)))?.mono;
        if mono != on {
            self.exec_in(Some(w), "Font")?;
        }
        Ok(())
    }

    /// Close the window (Del there): all of it, whatever face it
    /// shows. Given a face, take the face away, and what was under it
    /// shows; nothing is asked, the face being the tool's own.
    pub fn delete(&mut self, w: impl Into<FaceRef>) -> Result<()> {
        let w = w.into();
        match w.face {
            Some(_) => self.propose(Proposal::Unface { face: w }).map(|_| ()),
            None => self.exec_in(Some(w.window), "Del"),
        }
    }

    /// Run `text` as a command, as B2 on it would: in a window (its
    /// own body), or in the top row.
    pub fn exec_in(&mut self, w: Option<WindowId>, text: &str) -> Result<()> {
        self.exec_at(w.map(FaceRef::body), text)
    }

    /// Run `text` as a command in body `w`: a window's own, or a face
    /// of it, where a word acts on that face's text.
    pub fn exec_at(&mut self, w: Option<FaceRef>, text: &str) -> Result<()> {
        let ctx = match w {
            Some(w) => {
                self.remote.node.pane(w).ok_or_else(|| Error(format!("no window {w}")))?;
                w.ctx()
            }
            None => ExecCtx::Top,
        };
        self.propose(Proposal::Exec { ctx, text: text.to_string() })?;
        Ok(())
    }

    /// Run `text` as a command in the top row.
    pub fn exec(&mut self, text: &str) -> Result<()> {
        self.exec_in(None, text)
    }

    /// A note in `+Errors` (of `dir`, or the session's), where tools
    /// say things.
    pub fn errors(&mut self, dir: Option<&str>, text: &str) -> Result<()> {
        self.propose(Proposal::Errors { dir: dir.map(String::from), text: text.to_string() })?;
        Ok(())
    }

    /// An answer in the output window (of `dir`, or the session's):
    /// what the user asked this tool for, which is put on screen and
    /// kept, an entry there under `title` (what was asked, as its
    /// command would be written). Where `errors` is for what went wrong
    /// or is worth a note, which is shown in passing.
    pub fn output(&mut self, dir: Option<&str>, title: &str, text: &str) -> Result<()> {
        self.propose(Proposal::Output { dir: dir.map(String::from), title: title.to_string(), text: text.to_string(), exit: None })?;
        Ok(())
    }

    /// Put `text` in the snarf buffer, where Paste and Send find it, and
    /// on the clipboard of every UI on the session.
    pub fn snarf(&mut self, text: &str) -> Result<()> {
        self.propose(Proposal::Snarf { text: text.to_string() })?;
        Ok(())
    }

    /// Report edits by others to the window's body as `Event::Edit`.
    pub fn watch(&mut self, w: impl Into<FaceRef>) -> Result<()> {
        let w = w.into();
        self.body_of(w)?;
        self.watched.insert(w);
        self.remember(w);
        Ok(())
    }

    pub fn unwatch(&mut self, w: impl Into<FaceRef>) {
        let w = w.into();
        self.watched.remove(&w);
    }

    fn remember(&mut self, w: impl Into<FaceRef>) {
        let w = w.into();
        let (path, label) = (self.remote.node.path_of(w), self.remote.node.label_of(w));
        self.ours.insert(w, (path, label));
    }

    // ---- rules ------------------------------------------------------------

    /// Install a rule answered by this tool: its `Plumb` events say
    /// which rule matched.
    pub fn offer(&mut self, r: Rule) -> Result<RuleId> {
        self.offer_as(r, true)
    }

    /// A rule that is the session's, not the tool's: it stays when the
    /// tool goes, and with `Rule::start` it starts the tool again when it
    /// matches (ARCHITECTURE.md §5).
    pub fn offer_lasting(&mut self, r: Rule) -> Result<RuleId> {
        self.offer_as(r, false)
    }

    fn offer_as(&mut self, r: Rule, mine: bool) -> Result<RuleId> {
        let rule = PlumbRule {
            says: r.says,
            start: r.start,
            verb: r.verb.unwrap_or_else(|| "plumb".to_string()),
            owner: r.owner,
            unlisted: r.unlisted,
            tag: r.tag,
            text: r.text,
            file: r.file,
            kind: r.kind,
            win: r.window,
            isfile: None,
            isdir: None,
            action: RuleAction::Tool(self.name()),
            to: None,
            lens: r.lens,
        };
        rule.check()?;
        self.remote.rule_add(rule, r.priority, mine, TIMEOUT).map_err(Error)
    }

    /// The session's rule (`offer_lasting`) that sends `verb` to this
    /// tool, if there is one: what a tool looks for before offering its
    /// lasting rules, so that each is offered once however often the
    /// tool is started.
    pub fn lasting(&self, verb: &str) -> Option<RuleId> {
        let name = self.name();
        self.remote.node.state.meta.rules.iter().find(|(_, r)| r.rule.verb == verb && r.rule.start.is_some() && matches!(&r.rule.action, RuleAction::Tool(n) if *n == name)).map(|(id, _)| *id)
    }

    /// Remove a rule of the tool's own; another's (the session's, one
    /// `offer_lasting` made among them) is not the tool's to remove.
    pub fn withdraw(&mut self, id: RuleId) {
        self.remote.send(&ClientMsg::RuleRm { id, session: false });
    }

    // ---- settings ---------------------------------------------------------

    /// Record a setting of the tool's own (gone when it detaches).
    pub fn set(&mut self, key: &str, value: &str) {
        self.remote.send(&ClientMsg::Set { key: key.to_string(), value: value.to_string(), attachment: None });
    }

    /// The session's record as the tool's replica has it: its settings
    /// (every owner's), rules and attachments.
    pub fn meta(&self) -> &apex_core::state::Meta {
        &self.remote.node.state.meta
    }

    /// A setting: the tool's own, else the session's.
    pub fn setting(&self, key: &str) -> Option<String> {
        self.remote.node.state.meta.setting(self.remote.attachment(), key).map(String::from)
    }
}
