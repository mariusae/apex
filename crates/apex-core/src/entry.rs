//! Log entries: what a shard's log is made of. Every entry is concrete and
//! `apply` is deterministic given the state it applies to.

use serde::{Deserialize, Serialize};

use crate::ids::*;

/// One log entry, as stored and replicated.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub seq: Seq,
    /// Who sequenced it.
    pub attachment: AttachmentId,
    /// Under which fence epoch.
    pub epoch: Epoch,
    pub op: Op,
}

/// An operation on some shard.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum Op {
    Buffer(BufferOp),
    Window(WindowOp),
    Layout(LayoutOp),
    Term(TermOp),
    Meta(MetaOp),
}

impl Op {
    /// Does this op belong on that shard?
    pub fn fits(&self, shard: Shard) -> bool {
        matches!(
            (self, shard),
            (Op::Buffer(_), Shard::Buffer(_))
                | (Op::Window(_), Shard::Window(_))
                | (Op::Layout(_), Shard::Layout)
                | (Op::Term(_), Shard::Term(_))
                | (Op::Meta(_), Shard::Meta)
        )
    }
}

// ---- buffer ---------------------------------------------------------------

/// The body of a window: what its content is (ARCHITECTURE.md §5). A
/// window's kind is this and nothing else; its status, owner and the
/// rest are every window's.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Body {
    Text(BufferId),
    Term(TermId),
    /// A page, drawn by the client from what the window's state says:
    /// where its document is (`Source`), and how it and what it loads
    /// are fetched (`Window::via`, from `Window::base`).
    Page(Source),
}

/// Where a page's document is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Source {
    /// A buffer's text, drawn as HTML: written with the ordinary edits,
    /// in the log, patched in place as it changes.
    Buffer(BufferId),
    /// At the window's address (`Window::path`), fetched `via`.
    Url,
}

/// How a page fetches its document and what it loads.
#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Via {
    /// Through the session's host: its network, and its files as
    /// `file:///...` (the I/O plane).
    #[default]
    Host,
    /// By the machine showing it, on its own network. Only the user
    /// makes these: never a tool.
    Client,
    /// Served by the tool of this name.
    Tool(String),
}

/// A page to open (`Node::open_page`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NewPage {
    pub content: NewContent,
    #[serde(default)]
    pub via: Via,
    /// Where its relative addresses resolve; empty: a buffer's name's
    /// folder.
    #[serde(default)]
    pub base: String,
    #[serde(default)]
    pub label: Option<String>,
}

/// A new page's document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum NewContent {
    /// A buffer of HTML, named as the file it shows.
    Html { name: String, text: String },
    /// At an address.
    Url(String),
}

/// Where a buffer page is scrolled to, as the log keeps it.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Scroll {
    /// The last mark at or before this source line (a converter's
    /// `data-line`): where a preview follows its file's caret.
    Line(u32),
    /// This fraction of the way down.
    Fraction(f32),
    /// To the page's nth outline entry (`OutlineItem::at` in a page's
    /// outline, the client's `TOC_SCRIPT`): where an outline's entry is
    /// revealed.
    Outline(u32),
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum BufferOp {
    /// First entry of a buffer's log: its name (a file's or directory's
    /// path, the directory an errors window is for, the file a preview
    /// shows), what it is, and whether it is scratch -- no file behind
    /// it to Put, nothing for Del to ask about (a transcript, a tool's
    /// window, errors, a preview).
    /// A file that is not text has its `bytes`, and no text.
    Create { name: String, text: crate::text::Text, disk_hash: Option<String>, kind: WinKind, scratch: bool, bytes: Option<crate::buffer::Bytes> },
    /// Replace `nd` runes at `q0` (of the text at `version`) with `text`.
    /// Consecutive edits with the same `group` undo together.
    Edit { version: Version, q0: usize, nd: usize, text: String, group: GroupId },
    /// The buffer's bytes now `bytes` (of the text at `version`), a
    /// version the host's store holds whole: Highlight in a PDF, Get.
    /// Undone as an edit is.
    Bytes { version: Version, bytes: crate::buffer::Bytes, group: GroupId },
    /// The buffer's bytes now `bytes`, the file's as it changed on disk
    /// (`Buffer::follow`): nothing to undo, or after changes made here
    /// one step, however often it changes.
    Follow { version: Version, bytes: crate::buffer::Bytes, group: GroupId },
    /// A change made on the bytes held, not in them yet
    /// (`Buffer::made`): shown at once by whoever draws them, and made
    /// into a version when they are put.
    Made { version: Version, change: crate::buffer::Made, group: GroupId },
    /// Undo the most recent group (its inverse is derived from history).
    Undo { version: Version },
    /// Redo the most recently undone group.
    Redo { version: Version },
    /// The file on disk equals the text at `version`.
    Clean { version: Version, disk_hash: Option<String> },
    /// What is on disk now (none: the file is gone), where the buffer
    /// did not take it: `disk_hash` alone moves, and the buffer is stale
    /// while that is neither what it was made from nor what it is.
    Disk { hash: Option<String> },
    /// Dirty until the next load or Put, though the text has not
    /// changed: acme's 1-2 or 1-3 chord (or Cut or Paste) in a body,
    /// which marks the file even when it cuts nothing.
    Mark,
    Rename { name: String },
    /// A window started viewing this buffer.
    ViewAdd { view: ViewId },
    ViewDel { view: ViewId },
    /// Selection of a view; sequenced with edits so replicas agree.
    Select { view: ViewId, q0: usize, q1: usize },
    /// Scroll origin of a view.
    Origin { view: ViewId, origin: usize },
    /// The text's outline (`Buffer::outline`), a tool's, or none.
    Outline { outline: Option<crate::buffer::Outline> },
    /// Mark `name` set to `q0..q1` (`Buffer::marks`), by `by` at `at`
    /// (ms since the epoch): in place of the one of that name. The
    /// text is not changed, and the buffer no dirtier.
    SetMark { name: String, q0: usize, q1: usize, by: AttachmentId, at: u64 },
    /// Mark `name` taken away.
    ClearMark { name: String },
    /// The hit list in the text, and the hit it is at (`crate::hits`).
    Hits { hits: Option<crate::hits::Listed> },
}

// ---- window ---------------------------------------------------------------

/// Who performs an exec.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Handler {
    /// The leader of the window's shard ran it locally (built-ins).
    Leader,
    /// The server: files, processes, terminals, the plumber.
    Server,
    /// A registered tool.
    Tool(String),
}

/// What an exec acted on, so readers never guess at cross-shard order.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct ExecAt {
    pub buffer: Option<BufferId>,
    pub version: Version,
    pub q0: usize,
    pub q1: usize,
}

/// B2 (or the CLI) executed `text`.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct ExecOp {
    pub text: String,
    pub handler: Handler,
    pub at: ExecAt,
    /// Where the text run was, when B2 took it from a window's text: a
    /// word in a list acts on the item it is in, as acme's event file
    /// says where a command was. `None` when it was typed or given.
    #[serde(default)]
    pub from: Option<Span>,
    /// The face of the window it was run in (`ExecCtx::Face`): which of
    /// the window's bodies the word acts on. None: its own, or no
    /// window.
    #[serde(default)]
    pub face: Option<FaceId>,
}

/// The outcome of an exec, reported by its performer.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum ExecStatusOp {
    Done,
    Failed(String),
    /// The performer died between seeing the exec and reporting.
    Unknown,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum WindowOp {
    /// First entry of a window's log: its tag (the user's words alone:
    /// apex's own are drawn from the window's state), its body, and for a
    /// window with no text of its own, where it is (a terminal's
    /// directory, a page's address); and a label beside that (a
    /// terminal's title, a tool's window's name).
    /// A page's too: how it fetches, and where its relative addresses
    /// resolve (a preview's file's folder).
    Create {
        tag: BufferId,
        body: Body,
        path: String,
        label: Option<String>,
        #[serde(default)]
        via: Via,
        #[serde(default)]
        base: String,
    },
    /// A terminal's directory, a page's address, changed: a page
    /// navigated.
    Path { path: String },
    /// A page loaded again: every client showing it fetches anew.
    Reload,
    /// A buffer page scrolled (a preview following its file's caret).
    PageScroll { scroll: Option<Scroll> },
    /// Something said of the body, by a key: `value` under `key` in
    /// its `Pane::meta`, or, `None`, nothing under it any more. What
    /// apex itself reads there is in `meta` (its label, its type, its
    /// tool's note); the rest is whoever set it's to read.
    Set { key: String, value: Option<String> },
    /// How the work behind the window stands, as a program says its own
    /// (OSC 7501): its state (at work, its handle turning, as far along
    /// as it says; done, blocked, failed), and what it says beside the
    /// window's label; who says so, and since when. None: it says
    /// nothing.
    ProgramStatus { status: Option<crate::state::WindowStatus> },
    /// Toggle the alternate (monospace) font.
    Font { mono: bool },
    /// acme's `Tab n`: the body's tab stop.
    Tab { n: u32 },
    /// acme's `Indent on|off`: copy the previous line's indentation on newline.
    Indent { on: bool },
    /// acme's `tagexpand`: whether the tag shows all its lines (Down) or one (Up).
    TagExpand { on: bool },
    /// A tool owns this window: it made it and writes it, and what is
    /// in it is the tool's doing rather than a file's contents. `by` is
    /// the attachment, and `name` which tool it is. acme says this by a
    /// program holding the window's `event` file open (`xfid.c`, which
    /// turns `filemenu` off for as long as it is held), and it means the
    /// same here: no file menu in the tag, nothing for `Del` to ask
    /// about, and a rule may name the owner to speak to that tool's
    /// windows and no others. It is not `Live`, which comes and goes
    /// with the work.
    ///
    /// The window stays that tool's when the attachment goes, and in a
    /// dump: it waits, saying so, until a tool of that name takes it
    /// back (`by` again, the same `name`). `by` `None` with a `name` is
    /// such a window, made again from a dump; both `None`, the window is
    /// nobody's.
    Own {
        by: Option<AttachmentId>,
        #[serde(default)]
        name: Option<String>,
    },
    /// A process is behind this window (a win tool's shell): live, a
    /// state beside clean and dirty. `by` is the attachment that keeps
    /// it so; the state ends with that attachment, or with `None`.
    Live { by: Option<AttachmentId> },
    /// The window is a draft: text of the user's that no file holds (a
    /// tool's window they write in), unsaved while it is dirty -- its
    /// handle says so and Del asks -- though no Put saves it.
    Draft { on: bool },
    /// The window's input strip (`Window::input`): a buffer its owner
    /// takes the text of when it is sent, drawn under the body; or none.
    Input { buffer: Option<BufferId> },
    /// B2 (or the CLI) executed something in this window.
    Exec(ExecOp),
    Status { exec: Seq, status: ExecStatusOp },
    /// The window was closed.
    Delete,
    /// The window's body is drawn as the document its text describes
    /// (`Window::doc`, DESIGN.md "Documents"), or as the text it is.
    Doc { on: bool },
    /// The outline of a body that is no text (`Pane::outline`): a
    /// page's, as the page says it and the client showing it passes on;
    /// or none.
    Outline { outline: Option<crate::buffer::Outline> },
    /// A face put on the window (`state::Face`): a body called `name`,
    /// `by`'s, over whatever was showing, and showing now. Its tag's
    /// words, its body, and for a body with no text where it is, as
    /// `Create` says a window's.
    Face {
        id: FaceId,
        name: String,
        by: AttachmentId,
        tag: BufferId,
        body: Body,
        path: String,
        label: Option<String>,
        via: Via,
        base: String,
    },
    /// A face taken away, and those put on over it with it: what was
    /// under it shows.
    Unface { face: FaceId },
    /// A face is `by`'s now: the session's (`SERVER`), when the tool
    /// that put it on went and it holds text not yet put.
    FaceBy { face: FaceId, by: AttachmentId },
    /// An op on a face's pane rather than the window's own: one of
    /// those a body has (`Path`, `Reload`, `PageScroll`, `Set`,
    /// `ProgramStatus`, `Own`, `Live`, `Draft`, `Doc`, `Input`,
    /// `Outline`); any other is refused.
    In { face: FaceId, op: Box<WindowOp> },
    /// The window's body is drawn as the diff its text is (`Pane::diff`,
    /// DESIGN.md "Diffs"), or as the text it is.
    Diff { on: bool },
}

// ---- layout ---------------------------------------------------------------

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum LayoutOp {
    /// First entry: the top row's tag buffer and the row's rectangle.
    Init { top: BufferId, r: crate::tiling::Rect },
    /// The whole tiling after an acme layout operation (§tiling): the
    /// row's rectangle and every column with its windows, in order, with
    /// their rectangles. The leader computes it; replicas just take it.
    /// `full` is the column grown to the whole row (B3 on its box), when
    /// one is: the others are hidden, their rectangles stale.
    Arrange {
        r: crate::tiling::Rect,
        cols: Vec<crate::state::Column>,
        #[serde(default)]
        full: Option<ColumnId>,
        /// The session's stash: windows put away, out of every column.
        #[serde(default)]
        stash: Vec<crate::state::Stashed>,
    },
    /// The snarf buffer (acme's is global; the client mirrors the system clipboard).
    Snarf { text: String },
    /// Where the session's current hit list is (`crate::hits`).
    Hits { hits: Option<crate::hits::Current> },
    /// A jump (`Goto`): where it left from goes on the back stack, and
    /// the forward stack is cleared.
    Visit { from: Option<Loc>, to: Loc },
    /// `Back` or `Fwd`: the top of that stack goes, and where the user
    /// was goes on the other.
    NavPop { back: bool, at: Option<Loc> },
    /// Executed from a column tag or the top row.
    Exec { ctx: ExecCtx, op: ExecOp },
    Status { exec: Seq, status: ExecStatusOp },
}

// ---- term -----------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Cell {
    pub ch: char,
    /// A colour, by its top byte: `0xff` a colour the program named,
    /// RGB in the low bytes; `0xfe` one of the sixteen ANSI colours by
    /// index (the low byte), the program not having set that entry, so
    /// the client draws it from its theme's palette; `0xfd` the theme's
    /// own ink (0) or paper (1), where a program inverted the defaults.
    /// `fg` 0 is the theme's ink; `bg` 0 is no background of its own.
    pub fg: u32,
    pub bg: u32,
    pub flags: u8,
    /// An OSC 8 hyperlink: 1-based index into the terminal's `links`, 0
    /// for none.
    pub link: u16,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum TermOp {
    Create { cols: u16, rows: u16 },
    /// Replace viewport rows starting at `first`.
    Rows { first: u16, rows: Vec<Vec<Cell>> },
    /// The hyperlinks the viewport's cells refer to (OSC 8), by index.
    Links { links: Vec<String> },
    Cursor { col: u16, row: u16, visible: bool },
    Resize { cols: u16, rows: u16 },
    Exit { status: i32 },
    /// The viewport's first row is this line of the terminal's history
    /// (0 is the oldest line kept); the client anchors selections to it,
    /// and measures the view against `total`, the rows the whole screen
    /// holds, history and viewport together, for the scrollbar.
    View { top: u64, total: u64 },
    /// OSC 9;4: the program says its work goes on (`going`), this far
    /// along when it gives a percentage. The window's handle pulses
    /// while it does, and its terminal carries a bar.
    Progress { going: bool, at: Option<u8> },
    /// The shell's prompt marks (OSC 133, its semantic prompts), each
    /// command's: the whole list, as it now stands.
    Marks { marks: Vec<PromptMark> },
    /// The hits a command printed here, as the host read them
    /// (`crate::hits`).
    Hits { hits: Option<crate::hits::TermHits> },
    /// A full-screen program has the alternate screen (DECSET 1049: a
    /// coding agent, an editor, a pager), or has given it back: what is
    /// on the screen is the program's to redraw, as any input may have
    /// it do.
    Screen { alt: bool },
    /// What the programs in it say they are doing (OSC 7501, the Program
    /// Status Protocol): every record, as they now stand.
    Status { records: Vec<crate::status::Record> },
    /// How the program in it says it is brought back (OSC 7577, program
    /// resume): its command and directory, as the daemon holds them for
    /// the terminal now; none when it holds none. A client reads it to
    /// offer a closed terminal again (its recently closed).
    Resume { resume: Option<crate::dump::DumpResume> },
}

/// A command as the shell marked it (OSC 133): the history line its
/// prompt began on (`A`), the line its output began on (`C`), the line
/// it ended on and how it exited (`D`) -- lines as `TermOp::View` counts
/// them, the oldest kept being 0; what was run, as the shell said it
/// (`C`'s `cmdline_url`, fish's and ghostty's) or as the prompt's line
/// read; and when it began and ended, the server's clock, in
/// milliseconds since the epoch.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct PromptMark {
    pub prompt: u64,
    pub output: Option<u64>,
    pub end: Option<u64>,
    pub exit: Option<i32>,
    #[serde(default)]
    pub cmd: Option<String>,
    #[serde(default)]
    pub started: Option<u64>,
    #[serde(default)]
    pub ended: Option<u64>,
    /// Which command of its terminal's it is, counted from 1 as each is
    /// run: its id as a section (`%12:@34`), which stays its own while
    /// scrollback is trimmed and the marks before it go. 0 until it is
    /// run.
    #[serde(default)]
    pub seq: u64,
}

// ---- meta -----------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum AttachmentKind {
    Ui,
    Tool,
}

/// A plumbing rule. The predicate language is the plumber's business; the
/// metalog only stores and orders rules.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct PlumbRule {
    /// The command this rule answers: `plumb` is B3; anything else is a
    /// word in the tools menu of every window the rule applies to,
    /// executed by B2 wherever it is written.
    pub verb: String,
    /// The tool that owns the window (`WindowOp::Own`) must be named
    /// by this regexp: `win-.*` for any win's window, `acp` for the
    /// agent's. A window no tool owns is owned by nobody and its name
    /// is the empty one, so the empty regexp means a real file and not
    /// a tool's window. What a rule says to one tool's windows and no
    /// others, where a name pattern would be guessing.
    #[serde(default)]
    pub owner: Option<String>,
    /// What the window must say of itself (`meta`): under each key, a
    /// value this regexp names whole -- nothing said being the empty
    /// one, as with `owner`, which is the key `tool` by another flag.
    /// The key `type` is asked of what kind of text the window holds:
    /// what it says, else its name's suffix (`meta::kind_of`), so that
    /// one rule is about every Markdown there is, a file `notes.md` and
    /// a tool's window that says `type=md` alike.
    #[serde(default)]
    pub says: Vec<(String, String)>,
    /// Whether the verb is no word in the menu. It still runs when B2
    /// takes it -- from the tag, from the window's own text, from
    /// `apex exec` -- so it is for verbs that want a place or an
    /// argument: a word written in the window to be clicked where it
    /// stands, or one that means nothing without what follows it.
    /// Nothing for a `plumb` rule, which is in no menu anyway.
    #[serde(default)]
    pub unlisted: bool,
    /// Whether the verb is drawn in the tag of each window the rule
    /// applies to, after apex's own words and before the user's: a word
    /// the window always has, which the user cannot erase as they can
    /// the tag's text. For a tool's words for its own windows.
    #[serde(default)]
    pub tag: bool,
    /// The plumbed text (for `plumb`) or the arguments (a verb) must match
    /// this regexp; its groups bind `$0`..`$9`.
    pub text: Option<String>,
    /// The window's name must match this regexp.
    pub file: Option<String>,
    /// The window must be of this kind.
    pub kind: Option<WinKind>,
    /// The rule is for this one body of one window (ids are never
    /// reused, so it can never come to mean another): a tool's own
    /// window, whatever its name becomes, or the face it put on one. A
    /// rule for a window's own body does not apply in a face of it.
    #[serde(default)]
    pub win: Option<FaceRef>,
    /// This (expanded, relative to the window's directory) must be a file.
    pub isfile: Option<String>,
    /// This must be a directory.
    pub isdir: Option<String>,
    pub action: RuleAction,
    /// Where a `Run` command's output goes.
    pub to: Option<RunTo>,
    /// For a `Tool(name)` action: the command that starts that tool when
    /// none of that name is attached (Plan 9's `plumb client`); what the
    /// rule matched waits for it (ARCHITECTURE.md §5).
    #[serde(default)]
    pub start: Option<String>,
    /// The verb puts a lens of this name on the window (a face:
    /// `conversation`, `preview`), and so every window the rule
    /// applies to *has* that lens, on it or not: its tag says so, and
    /// a press there puts it on (the verb, run in the window) or takes
    /// it away (`Unface`). What the lens was is its tool's to keep and
    /// give back. Its icon is the session's set `lens-NAME`, where a
    /// tool has given one (`meta::lens_icon`).
    #[serde(default)]
    pub lens: Option<String>,
}

/// Is this name a URL (a web window's), not a path? `scheme://...`.
pub fn is_url(name: &str) -> bool {
    match name.split_once("://") {
        Some((scheme, rest)) => !scheme.is_empty() && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) && !rest.is_empty(),
        None => false,
    }
}

/// A place in the session: a window by name (a file's path), and where
/// in it. Session state, so that a session re-attached elsewhere has the
/// same headspace.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Loc {
    /// The session, by identity, when it is not the one at hand: a
    /// place in another session, which a UI switches to.
    #[serde(default)]
    pub session: Option<String>,
    /// A window's name, as a reference writes one (`names`): its path,
    /// `%N`, either with faces after it; or its id as bare digits, the
    /// older way (`<session>.<win>`).
    pub name: String,
    pub pos: Pos,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Pos {
    /// Leave the selection as it is (a bare path).
    Keep,
    /// Character offsets.
    Chars(usize, usize),
    /// A line, 1-based (`name:12`).
    Line(usize),
    /// A line and column as language servers count: 0-based, the column
    /// in UTF-16 units.
    LineCol(usize, usize),
    /// An Edit address, as written after a name's colon (`12,40`,
    /// `/re/`): evaluated where the place is landed on, against the
    /// body there and its dot (`names::range`).
    Addr(String),
}

/// What a window is -- said when it is made, never read off its name --
/// and what kind of window a rule applies to.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum WinKind {
    /// A file's text (or text with no file: a scratch window's).
    #[default]
    File,
    /// A directory's listing.
    Dir,
    Term,
    /// A directory's errors (acme's `dir/+Errors`).
    Errors,
    /// A page (`Body::Page`): a web page, a file shown as one (a
    /// Markdown preview, a diff).
    Page,
    /// What a file that is not text was before its buffer held its
    /// bytes (`Buffer::bytes`, a `File`'s): read in a dump an older apex
    /// wrote, and opened as such a file again. Nothing is made of it.
    Media,
    /// A directory's output (`Node::output`): what was asked for there
    /// -- what a command run there printed, a tool's answer -- a run of
    /// it after another, each an entry of its outline. On screen, where
    /// an errors window is not.
    Output,
}

impl WinKind {
    pub fn parse(s: &str) -> Option<WinKind> {
        match s {
            "file" => Some(WinKind::File),
            "dir" => Some(WinKind::Dir),
            "term" => Some(WinKind::Term),
            "errors" => Some(WinKind::Errors),
            // (the two kinds pages were before they were one)
            "page" | "web" | "preview" => Some(WinKind::Page),
            "media" => Some(WinKind::Media),
            "output" => Some(WinKind::Output),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            WinKind::File => "file",
            WinKind::Dir => "dir",
            WinKind::Term => "term",
            WinKind::Errors => "errors",
            WinKind::Page => "page",
            WinKind::Media => "media",
            WinKind::Output => "output",
        }
    }
}

/// What a matching rule does. Templates expand `$0`..`$9`, `$file`,
/// `$dir`, `$win`, `$line`, `$sel`.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum RuleAction {
    /// Open this path (`name` or `name:line`) in the session: plan 9's
    /// edit port.
    Edit(String),
    /// Run this command on the host, in the window's directory, the
    /// selection on its stdin.
    Run(String),
    /// Ask the UI that asked to do `verb` with `args`; it may refuse.
    Client { verb: String, args: String },
    /// Ask the tool attached under this name; it may refuse (NACK).
    Tool(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum RunTo {
    /// `dir/+Errors`, as B2's output.
    Errors,
    /// A new window named after the command.
    Window,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum MetaOp {
    /// First entry of a session's metalog.
    Init,
    /// The session's identity, minted when it is made and never
    /// changed: what sessions are known by (`<id>.<win>` names a
    /// window anywhere).
    Identity { id: String },
    /// The session's label, for people: changed by a rename.
    Label { label: String },
    ShardNew { shard: Shard },
    ShardDel { shard: Shard },
    Attach { attachment: AttachmentId, kind: AttachmentKind, name: String },
    Detach { attachment: AttachmentId },
    LeaseRequest { shard: Shard, to: AttachmentId },
    /// The holder flushed up to `seq` and released.
    LeaseRelease { shard: Shard, from: AttachmentId, seq: Seq },
    LeaseGrant { shard: Shard, to: AttachmentId, epoch: Epoch, seq: Seq },
    /// The holder did not answer; the lease was taken at `seq`.
    LeaseReclaim { shard: Shard, from: AttachmentId, epoch: Epoch, seq: Seq },
    PlumbRuleInstall { id: RuleId, attachment: AttachmentId, priority: i32, rule: PlumbRule },
    PlumbRuleRemove { id: RuleId },
    /// A setting: the session's (`SERVER`) or one attachment's, which go
    /// with it. A client reads its own, then the session's.
    Set { owner: AttachmentId, key: String, value: String },
    Unset { owner: AttachmentId, key: String },
    /// A tool wants the user's attention about a window (an agent ready
    /// for more, a build done): the window is notified, and the session is
    /// while any of its windows is. One notification a window; raised
    /// again, it keeps its place in the queue.
    Notify { attachment: AttachmentId, window: WindowId },
    /// The window's notification lowered: retracted by the tool, or
    /// dismissed by the user (taken, or the window used).
    Unnotify { window: WindowId },
    /// A process the server started (a command run from a tag, a script
    /// of the session's) or that announced itself: running from now.
    ProcStart { pid: u32, name: String, cmd: String, dir: String, origin: ExecCtx, kind: ProcKind, out: ProcOut, started: u64 },
    /// It is called something else now (a program naming itself).
    ProcRename { pid: u32, name: String },
    /// It ended: `status` as acme's wait message has it, empty for a
    /// clean exit (`2`, `signal 15`).
    ProcExit { pid: u32, status: String, ended: u64 },
    /// The session's place: the host it runs on, and its current
    /// directory (with its slash) -- where commands from the top row run
    /// and terminals start, and what paths are shown relative to.
    Cwd { host: String, dir: String },
}

/// What a process is to the session.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum ProcKind {
    /// A command run from a tag (B2), or by a rule.
    #[default]
    Command,
    /// A script of the session's own: the profile, an attach script.
    Script,
    /// A program the server did not start that said what it is.
    Adopted,
    /// A terminal's shell (or the command it was made to run): its
    /// window is where it is seen.
    Term,
}

/// Where a process's output goes.
#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum ProcOut {
    /// A directory's errors window (or the session's).
    Errors { dir: Option<String> },
    /// A buffer, over what was selected (`|cmd`, `<cmd`).
    Buffer(BufferId),
    /// Nowhere apex sees.
    #[default]
    None,
    /// A directory's output window (or the session's), what it says
    /// that it should not in the directory's errors window.
    Output { dir: Option<String> },
}

impl WindowOp {
    /// `value` under `key` of the body (`meta`), or nothing there.
    pub fn set(key: &str, value: Option<String>) -> WindowOp {
        WindowOp::Set { key: key.to_string(), value }
    }
    /// The body's label (`meta::LABEL`).
    pub fn label(label: Option<String>) -> WindowOp {
        WindowOp::set(crate::meta::LABEL, label)
    }
    /// The owning tool's note on the window (`meta::NOTE`).
    pub fn note(note: Option<String>) -> WindowOp {
        WindowOp::set(crate::meta::NOTE, note)
    }
    /// How the owning tool is started again (`meta::START`).
    pub fn start(start: Option<String>) -> WindowOp {
        WindowOp::set(crate::meta::START, start)
    }
    /// The window is a diagnostic one, or is not (`meta::DIAGNOSTIC`).
    pub fn diagnostic(on: bool) -> WindowOp {
        WindowOp::set(crate::meta::DIAGNOSTIC, on.then(|| "on".to_string()))
    }
}
