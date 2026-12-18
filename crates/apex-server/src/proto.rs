//! The attach protocol: postcard-encoded messages in length-prefixed frames
//! over a Unix socket (or any byte stream, e.g. ssh's stdio).
//!
//! `PROTOCOL` is the version of everything on the wire: the messages
//! here, the proposals (`proposal.rs`), the entries, ops and state they
//! carry (apex-core's `entry.rs`, `state.rs`, `ids.rs`), `TermKey`,
//! `Running`. Postcard is not self-describing, so any change to any of
//! those is a new protocol: **bump `PROTOCOL` with the change.** A daemon
//! says its version first on every connection (`ServerMsg::Build`), and
//! a client of another version stops there with advice.

use std::io::{self, Read, Write};

use serde::{Deserialize, Serialize};

use apex_core::*;

use crate::proposal::Proposal;
use crate::term::TermKey;

/// The wire's version. Bump it whenever anything on the wire changes
/// (see the module doc); nothing else tells a daemon and a client apart.
pub const PROTOCOL: u32 = 102;

/// A client's terminal colours, RGB: the ink, the paper, and the
/// sixteen ANSI colours its theme draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermColors {
    pub fg: u32,
    pub bg: u32,
    pub ansi: [u32; 16],
}

impl TermColors {
    /// acme's paper and black ink with xterm's sixteen: what a session
    /// with no UI attached answers.
    pub const LIGHT: TermColors = TermColors {
        fg: 0x000000,
        bg: 0xFFFFEA,
        ansi: [0x000000, 0xCC241D, 0x3C8A2A, 0xB08A00, 0x1C4FD6, 0x9A2D9A, 0x0F8A8A, 0xBBBBBB, 0x555555, 0xFF5555, 0x55C055, 0xD6C000, 0x5580FF, 0xDD55DD, 0x33C0C0, 0xFFFFFF],
    };

    /// The colour a program asks for by index: 0..15 the palette, 256
    /// the ink, 257 the paper; anything else xterm's cube and greys.
    pub fn color(&self, index: usize) -> crate::term::Rgb8 {
        let hex = match index {
            0..=15 => self.ansi[index],
            256 => self.fg,
            257 => self.bg,
            _ => return crate::term::default_color(index),
        };
        crate::term::Rgb8 { r: (hex >> 16) as u8, g: (hex >> 8) as u8, b: hex as u8 }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ClientMsg {
    /// Attach to a session as a new attachment. A tool follows and
    /// proposes. A UI leads -- it is given the leases -- when it means to
    /// (`lead`: the user took the lead there), and otherwise only when
    /// that takes them from nobody: no UI leads the session, or the one
    /// that does is this same client (`client`), an attachment it left
    /// behind on a link that dropped. Else it joins watching, and the UI
    /// that leads goes on leading. `client` is the app's own name for
    /// itself, the same on every link it makes and from launch to launch;
    /// empty for a client that has none, which is nobody's twin.
    /// `session`: its id, a unique prefix of it, its label, or
    /// `KEY=VALUE` that one session and no other says of itself
    /// (`SessionFor`).
    Hello { session: String, name: String, kind: AttachmentKind, attach: Option<Script>, lead: bool, client: String },
    /// Make a session labelled `name` (fine if it exists: it is left as
    /// it is, its directory too), starting in `dir` (absolute, on the
    /// daemon's host) or else where the daemon is.
    NewSession { name: String, dir: Option<String> },
    ListSessions,
    /// The session for a thing a tool keeps one for, by what the
    /// session says of itself and not by its label, which is its
    /// user's to change: the one whose own settings (`apex set`) say
    /// `key`, whatever it is called now; with none, the one labelled
    /// `name` if it says nothing under that key, which says it from
    /// now on; else one made as `NewSession` makes it, saying `key`
    /// and each of `set` before its profile runs. Two that say `key`,
    /// or one labelled `name` that says another thing under it, is an
    /// error and nothing is made. With no `key` it is `NewSession`
    /// with what a new session says: one that exists is left as it is.
    /// Answered by `Session`.
    SessionFor { name: String, dir: Option<String>, set: Vec<(String, String)>, key: Option<(String, String)> },
    /// The sessions that say every one of `said` of themselves; all of
    /// them when it is empty. Answered by `Sessions`.
    SessionsSaying { said: Vec<(String, String)> },
    /// Rename a session; attachments to it stay attached.
    RenameSession { from: String, to: String },
    /// End a session: its commands and terminals killed, everything
    /// attached told (`Ended`) and cut off, the session gone. Refused
    /// while a window is dirty unless `force`. Answered by `Sessions`.
    EndSession { name: String, force: bool },
    /// Entries this client sequenced as leader.
    Append { shard: Shard, entries: Vec<Entry> },
    /// The client allocated a shard; the server records it and grants the
    /// lease before processing the appends that follow.
    CreateShard { shard: Shard },
    DeleteShard { shard: Shard },
    TermKey { term: TermId, key: TermKey },
    TermPaste { term: TermId, text: String },
    /// Text typed into a terminal (`Send`, B2 on its text): newlines are
    /// Return and nothing is bracketed, so what is sent runs.
    TermType { term: TermId, text: String },
    TermResize { term: TermId, cols: u16, rows: u16 },
    /// What the client shows: sent on attach and whenever it changes
    /// (the theme), for what is not presentation alone. The terminal's
    /// colours as programs may ask for them (OSC 10, 11 and 4): a
    /// program deciding its own palette by the background must learn
    /// the paper it is drawn on.
    ClientConfig { term: TermColors },
    /// The terminal's scrollback dropped (`Clear`); the screen stays.
    TermClear { term: TermId },
    /// The terminal gained or lost the keyboard: in acme's model, the
    /// pointer came over it or left it, or the app came to the front or
    /// went behind. A program that asked (DECSET 1004) is told, and
    /// many ask their colours again on gaining focus.
    TermFocus { term: TermId, focused: bool },
    /// The wheel over a terminal, `delta` lines (positive: down), `at`
    /// the cell under the pointer when it was the wheel (the program
    /// may be reporting the mouse), none from the scrollbar (on the
    /// alternate screen, a Page Up or Page Down to the program).
    TermScroll { term: TermId, delta: i64, at: Option<(u16, u16)> },
    /// Snarf the text between two `(column, history line)` positions of a
    /// terminal (the end exclusive); the answer is a `Snarf` proposal.
    TermText { term: TermId, p0: (u16, u64), p1: (u16, u64) },
    /// The text of history lines `[from, to)` of a terminal, scrollback
    /// included, answered by `TermLines` (what a client reads to find the
    /// last command's output).
    TermRead { term: TermId, from: u64, to: u64 },
    /// B3 on a place that begins the line at history line `row`: the
    /// command that printed it is the current hit list
    /// (`apex_core::hits`).
    TermHit { term: TermId, row: u64 },
    /// An Edit program run over the text of window `window`, a
    /// terminal's (`Server::term_edit`): one that only reads -- an
    /// address, `p`, `=`, the loops round them -- since a terminal is
    /// read, not written. Its dot is `dot`, the sender's selection in
    /// the terminal as `(column, history line)` places, or the text's
    /// end when it has none. Answered by `TermEdited`.
    ///
    /// `k` is allowed with them: a mark changes nothing a reader of
    /// the terminal sees. With `addr`, the program is not run: the
    /// answer is the reference `Addr` copies for `dot`, the selection
    /// marked first where it is no command's (`Server::term_addr`).
    TermEdit {
        window: WindowId,
        program: String,
        #[serde(default)]
        dot: Option<((u16, u64), (u16, u64))>,
        #[serde(default)]
        addr: bool,
    },
    /// Look in a terminal: `text` found in its screen and history from
    /// `from` (`(column, history line)`), forwards or back, wrapping
    /// round; the view moved onto it. Answered by `TermFound`.
    TermFind { term: TermId, text: String, from: (u16, u64), reverse: bool },
    /// Open a file (relative to the window's directory) in a column.
    OpenFile { col: ColumnId, ctx: ExecCtx, name: String },
    /// A terminal in `dir` again, for one the client closed (its
    /// recently closed): the user's shell there, and `resume` -- what the
    /// closed one's program said it is brought back by (OSC 7577) --
    /// started in it as a restored terminal's is. Never what it ran.
    TermAgain { col: ColumnId, dir: String, resume: Option<apex_core::dump::DumpResume> },
    /// `Win` in `dir` again, for a transcript the client closed there.
    WinAgain { dir: String },
    /// A window of text the client closed and kept (`dump::Kept`, as
    /// JSON) made again: the daemon reads what its file is now, and
    /// proposes it (`Proposal::WindowAgain`).
    WindowAgain { col: ColumnId, window: String },
    /// Open a file (relative to the window's directory) as a face
    /// called `editor` on window `window` (`apex editor`): the file
    /// where the window is, the window as it was when the face goes;
    /// the sender's (`state::Face`).
    EditFace { window: WindowId, name: String },
    /// B3, or `apex plumb`: the rule table decides. `dir` stands in for
    /// the context's directory (a terminal's cwd); `edit_only` is plan 9's
    /// `B` (only rules that open in the session, else the text as a path);
    /// `dry` only reports what would happen (`PlumbTrace`).
    /// `at` is where the pointer (or dot) was, `sel` the text as
    /// expanded or swept, when the plumb came from a buffer.
    /// `alt` is the word within `text` (acme's isalnum expansion), tried
    /// when no rule takes `text` (the file-name expansion).
    /// B3 (`verb` None: plumb), or a rule's verb at the pointer (cmd-B3
    /// is `Def`), walked with `at` and `sel` as B3's would be.
    Plumb { ctx: ExecCtx, text: String, dir: Option<String>, edit_only: bool, dry: bool, at: Option<Span>, sel: Option<Span>, alt: Option<(String, Span)>, reverse: bool, verb: Option<String> },
    /// The answer to an `Ask` (a plumb a rule of ours claimed, where a
    /// link in a page of ours goes).
    Answer { id: u64, answer: Answer },
    /// A question for a window's owner, from the client that leads (where
    /// a link in the page goes): `Answered{id}` comes back.
    Ask { id: u64, request: Request },
    /// What happened in a body of a window (its own, or a face), for
    /// that body's owner (a page navigated, loaded, titled, or its
    /// script said something): from the client that leads.
    WindowEvent { window: FaceRef, event: WindowEvent },
    /// A message for the script of a page this owner's (`apex.onmessage`):
    /// to the client that leads, which shows it. JSON; not logged.
    PostToPage { window: FaceRef, json: String },
    /// Install a plumbing rule: owned by this attachment when `mine`
    /// (gone when it detaches), else by the session. Answered by
    /// `RuleAdded`.
    RuleAdd { rule: PlumbRule, priority: i32, mine: bool },
    /// Remove a rule: only its owner's to do -- an attachment its own
    /// rules; the session's (`mine` false, a rule's `start` among them)
    /// with `session`, as `apex plumb rule rm` asks on the user's behalf.
    /// Another's is refused, with an `Error`.
    RuleRm {
        id: RuleId,
        #[serde(default)]
        session: bool,
    },
    /// A tool asks the leader to do something; `id` comes back in `Applied`.
    Propose { id: u64, proposal: Proposal },
    /// The leader's answer to a `Propose` it was handed (id 0: nobody waits).
    Applied { id: u64, result: Result<Option<WindowId>, String> },
    /// Latency probe.
    Ping { t: u64 },
    /// Set variables in the session's environment (what terminals and
    /// commands get); the answer is the whole environment.
    Env { set: Vec<(String, String)> },
    /// A script's environment at its end (`apex env -import` from the
    /// profile's exit hook): what it changed, against the environment
    /// the server gave it, is applied to the session's; the answer is
    /// the whole environment.
    EnvImport { vars: Vec<(String, String)> },
    /// The daemon exits (to run a newer build): its sessions written
    /// down first, for the daemon that starts next (`persist`).
    Stop,
    /// A setting: the session's, or `attachment`'s (an attach script
    /// names the attaching client through `$apexattachment`).
    Set { key: String, value: String, attachment: Option<AttachmentId> },
    /// Notify a window (`MetaOp::Notify`): its handle shows it, the
    /// session's does while any window is notified, and a click on the
    /// session's takes the user to the oldest.
    Notify { window: WindowId },
    /// Lower a window's notification: from a tool, one it raised; from a
    /// UI, any -- the user taking it, or using the window.
    Unnotify { window: WindowId },
    /// End commands by name or pid (acme's Kill). What is running is in
    /// the replicated record (`Meta::procs`), which says when they have
    /// gone; an `Error` comes back only for a target that named nothing
    /// running, so nothing was signalled for it.
    Kill { targets: Vec<String> },
    /// Change the session's current directory (`apex cd`, the title bar's
    /// crumbs): `dir` absolute, or relative to the session's. A directory
    /// on the host, or an `Error` answers.
    Cd { dir: String },
    /// ⌘O: list everything under `dir` on the host, as request `id` of
    /// this connection (`find.rs`); the matches come as `Found`.
    FindStart { id: u64, dir: String },
    /// Match `query` from now on, the best `limit` sent (a page), as
    /// generation `gen` (answers to an older one are not sent).
    FindQuery { id: u64, gen: u64, query: String, limit: u32 },
    /// Done with request `id`: its walk and matching stop.
    FindStop { id: u64 },
    /// A running program says what it is called: the command of process
    /// group `group` (the shell's pid) takes `name` in the top row, `ps`
    /// and `Kill`; a program of no known group (started from the profile,
    /// say) is adopted under `pid` for as long as this connection lasts.
    Named { name: String, group: u32, pid: u32, cmd: String },
    /// The I/O plane (WEB.md §1): a stream this connection opened with
    /// `IoFrame::Request`, then its body frames and end. Streams belong
    /// to the connection and end with it.
    Io { stream: u32, frame: IoFrame },
    /// The bytes of the daemon's bodies on the I/O plane (every
    /// `ServerMsg::Io` `Body`) this connection has taken, in all: what
    /// the daemon's pacer for it steers by (`pace.rs`).
    IoAck { received: u64 },
    /// ^F in a text: the names in the file system that complete `prefix`
    /// (the path fragment before `at` in `view`, from `ctx`'s directory),
    /// for the asker to show and choose from. Answered with `Candidates`.
    Candidates { view: ViewId, ctx: ExecCtx, at: usize, prefix: String },
}

/// A frame on the I/O plane. HTTP-shaped: a `Request` opens a stream
/// (the client picks the id), `Response` answers it, `Body` carries
/// bytes either way, `End` finishes a side, `Reset` aborts. A file's
/// bytes go one way, `apex-blob:` (`blobs`, DESIGN.md "Bytes"): its
/// version, watched or not, the chunks or a patch, a version written.
/// A request with a `Paced` header has its body acknowledged as the
/// daemon takes it (`ServerMsg::IoAck`), and is sent only as fast as the
/// link takes it (`pace.rs`): a key is not left behind a file.
/// The daemon's own bodies are paced the same way, every one of them:
/// the client says what it has taken (`ClientMsg::IoAck`), and what an
/// answer's thread sends waits for room -- in pieces, so a patch of
/// megabytes is not one frame a key waits behind.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum IoFrame {
    Request { method: String, url: String, headers: Vec<(String, String)> },
    Response { status: u16, headers: Vec<(String, String)> },
    Body(Vec<u8>),
    End,
    Reset { reason: String },
}

/// The path a `file://` URL names on this host, percent-decoded;
/// `file:///p`, `file://localhost/p` and a bare absolute path all do.
pub fn file_url_path(url: &str) -> Option<std::path::PathBuf> {
    let rest = if let Some(r) = url.strip_prefix("file://") {
        r.strip_prefix("localhost").unwrap_or(r)
    } else if url.starts_with('/') {
        url
    } else {
        return None;
    };
    if !rest.starts_with('/') {
        return None;
    }
    let mut out = Vec::with_capacity(rest.len());
    let b = rest.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&rest[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    Some(std::path::PathBuf::from(String::from_utf8_lossy(&out).to_string()))
}

/// A client's script, run on the host: its `~/.apex/attach` whenever it
/// attaches; and its name, for `$apexclient`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Script {
    pub client: String,
    pub text: String,
}

/// What completes a path fragment: each name there that starts with its
/// last part, with whether it is a directory; or why there are none.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidates {
    pub view: ViewId,
    pub at: usize,
    pub prefix: String,
    pub names: Result<Vec<(String, bool)>, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ServerMsg {
    /// The daemon's build id, its first frame on every connection. This
    /// variant stays first, and as it is, so that any client can read it
    /// whatever else changed.
    /// The first frame on every connection, frozen in this shape: the
    /// daemon's `PROTOCOL` and, to say which binary it is, its build id.
    Build { protocol: u32, id: String },
    /// The attachment id and a snapshot of the whole session state, with
    /// this attachment already holding its leases.
    Welcome { attachment: AttachmentId, snapshot: Vec<u8> },
    /// Entries of a shard this client follows (or metalog entries).
    Entries { shard: Shard, entries: Vec<Entry> },
    /// The leader is asked to apply this; answer with `Applied{id}` unless
    /// `id` is 0.
    Propose { id: u64, proposal: Proposal },
    /// The outcome of a tool's `Propose`.
    Applied { id: u64, result: Result<Option<WindowId>, String> },
    Sessions { sessions: Vec<SessionInfo> },
    /// The session `SessionFor` found or made.
    Session { session: SessionInfo },
    /// The server stored the client's entries of `shard` up to `seq`.
    Ack { shard: Shard, seq: Seq },
    Error { text: String },
    Pong { t: u64 },
    /// The session's environment, after an `Env`.
    Env { vars: Vec<(String, String)> },
    /// What a dry-run plumb would do, rule by rule.
    PlumbTrace { lines: Vec<String> },
    /// A plumb this connection asked for is over: a rule took it, or
    /// none did (`why` says; what was done instead, a Look, is done).
    Plumbed { ok: bool, why: String },
    /// A question for us: a rule of ours claimed a plumb (does it take
    /// it?), a link in a page of ours was followed (where does it go?).
    /// Answer with `Answer{id}`.
    Ask { id: u64, request: Request },
    /// The answer to an `Ask` of ours; none when nobody answered in time
    /// (or no one owns the window).
    Answered { id: u64, answer: Option<Answer> },
    /// What happened in a window of ours (`ClientMsg::WindowEvent`).
    WindowEvent { window: FaceRef, event: WindowEvent },
    /// A message from a page's owner for its script (`PostToPage`).
    PostToPage { window: FaceRef, json: String },
    RuleAdded { id: RuleId },
    TermLines { term: TermId, text: String },
    /// What a `TermEdit` printed, or why it was refused.
    TermEdited { window: WindowId, out: Result<String, String> },
    /// Where `TermFind` found its text (start, exclusive end), or None.
    TermFound { term: TermId, at: Option<((u16, u64), (u16, u64))> },
    /// A program in a terminal set the clipboard (OSC 52): the snarf
    /// buffer has the text already; a UI puts it on its own clipboard.
    Clipboard { text: String },
    /// The I/O plane: a frame on a stream this connection opened.
    Io { stream: u32, frame: IoFrame },
    /// The session this connection was attached to has been ended; the
    /// connection closes right after.
    Ended { id: String, label: String },
    /// The answer to `ClientMsg::Candidates`, to the connection that asked.
    Candidates(Candidates),
    /// ⌘O's matches for request `id`'s generation `gen`: the best first
    /// (paths relative to its directory, and whether each is one), how
    /// many match, how many are indexed, whether the walk is done or
    /// stopped at its cap, and why it could not walk at all.
    Found { id: u64, gen: u64, items: Vec<(String, bool)>, matched: u64, indexed: u64, done: bool, capped: bool, error: Option<String> },
    /// The bytes of paced streams (those opened with a `Paced` header) the
    /// daemon has taken from this connection, in all: what the client's
    /// pacer steers by (`pace.rs`).
    IoAck { received: u64 },
    /// A program in a terminal reads the clipboard (`clip.rs`: a stand-in
    /// for xclip, wl-paste, xsel): the app's, which answers on a stream of
    /// its own, `PUT apex-clip-answer:ID` with a `Status` (200, or 404
    /// when there is none of `want`), paced. `want` is `TARGETS` (what
    /// there is, a line each: `image/png`, `image/jpeg`, `text`), `text`,
    /// `image/png` or `image/jpeg`.
    ClipboardAsk { id: u64, want: String },
    /// A program in a terminal put this on the clipboard (`want` as for
    /// `ClipboardAsk`): the app puts it on its own.
    ClipboardPut { want: String, bytes: Vec<u8> },
}

/// Write one frame: u32 little-endian length, then postcard bytes.
pub fn write_frame<W: Write, T: Serialize>(w: &mut W, msg: &T) -> io::Result<()> {
    let bytes = postcard::to_stdvec(msg).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let len = bytes.len() as u32;
    w.write_all(&len.to_le_bytes())?;
    w.write_all(&bytes)?;
    Ok(())
}

/// Read one frame; `Ok(None)` at a clean end of stream.
pub fn read_frame<R: Read, T: for<'de> Deserialize<'de>>(r: &mut R) -> io::Result<Option<T>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_le_bytes(len) as usize;
    if len > 256 * 1024 * 1024 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too large"));
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)?;
    postcard::from_bytes(&buf).map(Some).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod io_tests {
    use super::*;

    #[test]
    fn file_urls_name_paths() {
        assert_eq!(file_url_path("file:///a/b c.txt").unwrap(), std::path::PathBuf::from("/a/b c.txt"));
        assert_eq!(file_url_path("file:///a/b%20c.txt").unwrap(), std::path::PathBuf::from("/a/b c.txt"));
        assert_eq!(file_url_path("file://localhost/a").unwrap(), std::path::PathBuf::from("/a"));
        assert_eq!(file_url_path("/plain").unwrap(), std::path::PathBuf::from("/plain"));
        assert!(file_url_path("http://x/").is_none());
        assert!(file_url_path("file://host/a").is_none());
        assert!(file_url_path("relative").is_none());
    }
}

/// A session as the daemon lists it: its identity, and its label for
/// people. Ids are what sessions are known by; labels can change.
/// What an attachment is asked, and answers (ARCHITECTURE.md §5): one
/// framework of requests for every kind of window, plumbing among them.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum Request {
    /// A rule of ours claimed what was plumbed: the walk waits for the
    /// answer (within a second for B3, longer for a verb).
    /// `swept`: what B3 took was swept or selected, not a click's.
    Plumb { rule: RuleId, ctx: ExecCtx, verb: String, text: String, dir: String, groups: Vec<String>, at: Option<Span>, sel: Option<Span>, swept: bool, word: Option<Span> },
    /// A link in a page of ours was followed: where does it go?
    Navigate { window: FaceRef, url: String },
}

/// An answer to a `Request`.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum Answer {
    /// The plumb was taken, or not.
    Plumb { ok: bool },
    Navigate(NavAnswer),
}

/// Where a followed link goes, as the page's owner says.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum NavAnswer {
    /// There: the page navigates to it.
    Allow,
    /// Somewhere else instead.
    Redirect(String),
    /// Nowhere: the owner has done what it means (opened a file in
    /// apex, given an address to the system).
    Handled,
    /// What the client would do with no owner to ask.
    Default,
}

/// What happened in a window, for its owner: the notifications of the
/// event framework (requests are `Request`).
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum WindowEvent {
    /// A page went to this address (followed, or the state moved it).
    Navigated { url: String },
    /// A page started or finished loading.
    Loading { started: bool },
    /// A page's title changed.
    Title { title: String },
    /// A page's script said this (`apex.send`): JSON.
    Message { json: String },
    /// A buffer page scrolled: the source line of the last mark at or
    /// above its top (a converter's `data-line`), and whether it is at
    /// its end, as they change. What a preview puts its file at as its
    /// face goes; where a conversation is, for the next time.
    Scrolled { line: u32, end: bool },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub id: String,
    pub label: String,
}
