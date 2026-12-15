//! The session's state: a pure function of its logs. `apply` is
//! deterministic, does no I/O, and is the only way state changes.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

use crate::buffer::Buffer;
use crate::entry::*;
use crate::ids::*;
use crate::tiling::Rect;

// ---- windows ----------------------------------------------------------------

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum ExecStatus {
    Pending,
    Done,
    Failed(String),
    Unknown,
}

impl From<&ExecStatusOp> for ExecStatus {
    fn from(s: &ExecStatusOp) -> ExecStatus {
        match s {
            ExecStatusOp::Done => ExecStatus::Done,
            ExecStatusOp::Failed(r) => ExecStatus::Failed(r.clone()),
            ExecStatusOp::Unknown => ExecStatus::Unknown,
        }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct ExecRecord {
    pub text: String,
    pub handler: Handler,
    pub at: ExecAt,
    /// Where B2 took the text from (`ExecOp::from`).
    #[serde(default)]
    pub from: Option<Span>,
    /// The face it was run in (`ExecOp::face`); none, the window's own
    /// body, or no window.
    #[serde(default)]
    pub face: Option<FaceId>,
    pub status: ExecStatus,
}

impl ExecRecord {
    fn new(x: &ExecOp) -> ExecRecord {
        ExecRecord { text: x.text.clone(), handler: x.handler.clone(), at: x.at, from: x.from, face: x.face, status: ExecStatus::Pending }
    }
}

/// A body of a window, and what goes with a body: the window's own, or
/// a face's (`Face`). A window is one thing in one place; what it shows
/// there is one of its panes (DESIGN.md "Names", "Faces, in the model").
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Pane {
    /// The tag's words while this body shows: the user's, and what its
    /// tool wrote there. The tag is the window's (`ViewId::Tag`); the
    /// text behind it is the showing pane's.
    pub tag: BufferId,
    pub body: Body,
    /// The attachment of the tool that owns this body
    /// (`WindowOp::Own`): it made it and writes it.
    pub owner: Option<AttachmentId>,
    /// The attachment whose process is behind this body (`WindowOp::Live`).
    pub live: Option<AttachmentId>,
    /// A draft (`WindowOp::Draft`): the user's text, unsaved while
    /// dirty, though it is scratch or a tool's.
    pub draft: bool,
    /// Drawn as a document (`WindowOp::Doc`, DESIGN.md "Documents"):
    /// the body's text is markdown, and a UI shows what it says --
    /// headings, lists, tables, code -- in the text's place. The text is
    /// still the text: what is selected, looked for, addressed and
    /// copied is the source. Read only here (`Node::read_only`); another
    /// view of the same buffer edits it.
    pub doc: bool,
    /// Drawn as a diff (`WindowOp::Diff`, DESIGN.md "Diffs"): the
    /// body's text is a unified diff, and a UI shows what it says --
    /// each file under its name, its lines numbered and tinted, the old
    /// beside the new where there is the room -- in the text's place.
    /// As a document is, the text is still the text and is read only
    /// here.
    pub diff: bool,
    /// Where a body with no text of its own is: a terminal's
    /// directory, a page's address. (A text's is its buffer's name.)
    pub path: String,
    /// What is said of this body by a key (`meta`, `WindowOp::Set`): its
    /// label, its type, its tool's name and note, and whatever else was
    /// set on it. A window's own are its own body's.
    #[serde(default)]
    pub meta: BTreeMap<String, String>,
    /// How the work behind this body stands (`WindowOp::ProgramStatus`):
    /// a tool's word, or a terminal program's (OSC 7501's). The window's
    /// status is the most pressing of its panes' (`Node::window_status`).
    pub status: Option<WindowStatus>,
    /// A page's: how it fetches what it loads, and where its relative
    /// addresses resolve (ARCHITECTURE.md §5).
    pub via: Via,
    pub base: String,
    /// A page's: loaded again this many times (each client showing it
    /// fetches anew when the count moves), and a buffer page's scroll.
    pub reload: u64,
    pub scroll: Option<Scroll>,
    /// How many times a buffer page was scrolled (`WindowOp::PageScroll`):
    /// a client scrolls it again when this moves, though `scroll` is
    /// what it was (an outline's entry revealed twice).
    pub scrolls: u64,
    /// An input strip (`WindowOp::Input`): a buffer of text the user
    /// writes and the body's tool takes when it is sent -- a prompt, a
    /// line for a REPL -- drawn under the body. Replicated, as any text
    /// is: a draft is in every UI.
    pub input: Option<BufferId>,
    /// The outline of a body that is no text (`WindowOp::Outline`): a
    /// page's headings, which only a client showing the page can read,
    /// and which that client says here as a tool says a text's
    /// (`Buffer::outline`). Read through `Node::outline`.
    pub outline: Option<crate::buffer::Outline>,
}

impl Pane {
    /// What is said of this body under `key`.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.meta.get(key).map(String::as_str)
    }
    fn set(&mut self, key: &str, value: Option<String>) {
        match value {
            Some(v) => self.meta.insert(key.to_string(), v),
            None => self.meta.remove(key),
        };
    }
    /// A name beside the path: a terminal's title, a tool's window's, a
    /// conversation's.
    pub fn label(&self) -> Option<&str> {
        self.get(crate::meta::LABEL)
    }
    /// The tool that owns this body, by name: kept when the attachment
    /// goes, so the window waits for a tool of that name to take it back.
    pub fn owner_name(&self) -> Option<&str> {
        self.get(crate::meta::TOOL)
    }
    /// What kind of text it holds: what it says, else its name's suffix
    /// (`meta::kind_of`).
    pub fn kind(&self, path: &str) -> Option<String> {
        crate::meta::kind_of(self.get(crate::meta::TYPE), path)
    }
    fn new(tag: BufferId, body: Body, path: String, label: Option<String>, via: Via, base: String) -> Pane {
        let meta = label.map(|l| (crate::meta::LABEL.to_string(), l)).into_iter().collect();
        Pane { tag, body, owner: None, live: None, draft: false, doc: false, diff: false, path, meta, status: None, via, base, reload: 0, scroll: None, scrolls: 0, input: None, outline: None }
    }

    pub fn body_buffer(&self) -> Option<BufferId> {
        match self.body {
            Body::Text(b) | Body::Page(Source::Buffer(b)) => Some(b),
            Body::Term(_) | Body::Page(Source::Url) => None,
        }
    }

    /// A page, of either source.
    pub fn is_page(&self) -> bool {
        matches!(self.body, Body::Page(_))
    }

    /// An op that is a pane's, applied to this one; false for one that
    /// is the window's.
    fn apply(&mut self, op: &WindowOp) -> bool {
        match op {
            WindowOp::Path { path } => {
                self.path = path.clone();
                // a page at an address gone elsewhere is another
                // document: the entry of the last one it was scrolled
                // to (`Scroll::Outline`) is not this one's
                if matches!(self.body, Body::Page(Source::Url)) {
                    self.scroll = None;
                }
            }
            WindowOp::Reload => self.reload += 1,
            WindowOp::PageScroll { scroll } => {
                self.scroll = *scroll;
                self.scrolls += 1;
            }
            WindowOp::Set { key, value } => self.set(key, value.clone()),
            WindowOp::ProgramStatus { status } => self.status = status.clone(),
            WindowOp::Own { by, name } => {
                self.owner = *by;
                self.set(crate::meta::TOOL, name.clone());
            }
            WindowOp::Live { by } => self.live = *by,
            WindowOp::Draft { on } => self.draft = *on,
            WindowOp::Doc { on } => self.doc = *on,
            WindowOp::Diff { on } => self.diff = *on,
            WindowOp::Input { buffer } => self.input = *buffer,
            WindowOp::Outline { outline } => self.outline = outline.clone(),
            _ => return false,
        }
        true
    }
}

/// A face: a body a tool has put on a window, another way to see it --
/// a file's preview, an agent's conversation where its terminal is, the
/// file `apex editor` edits where the terminal it ran in is. It is no
/// window: it has no place of its own and no id but its number among
/// its window's faces. It is put on and taken away, nothing else; it
/// goes with its window, and with `by`, the attachment that put it on.
/// Its `name` is what its maker calls this way of seeing the window
/// (`conversation`, `preview`): the face is named by it, after its
/// window's name (`%12%conversation`; DESIGN.md "Names"). Empty when
/// the maker said nothing, which reads as `lens`.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Face {
    pub id: FaceId,
    pub name: String,
    pub by: AttachmentId,
    pub pane: Pane,
}

impl std::ops::Deref for Face {
    type Target = Pane;
    fn deref(&self) -> &Pane {
        &self.pane
    }
}

/// A window: one thing in one place, with one or more bodies -- its own
/// (`pane`, which the window reads as: `w.body` is its own body), and
/// the faces tools have put on it, in the order they were. The last
/// face shows; with none, its own body does.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Window {
    pub id: WindowId,
    /// Its own body, and what goes with it.
    pub pane: Pane,
    /// The faces on it, the first put on first: the last is the one
    /// showing.
    pub faces: Vec<Face>,
    /// How many faces it has ever had: the next one's id.
    pub faces_made: u64,
    pub mono: bool,
    /// acme's `tabstop` (default 4) and `autoindent`, which is on unless
    /// `Indent off` says otherwise (acme's `-a`, always): Enter copies the
    /// line's leading blanks, and Put trims the trailing ones.
    pub tabstop: u32,
    pub autoindent: bool,
    /// acme's `tagexpand`: false after Up in the tag, true after Down.
    pub tagexpand: bool,
    pub execs: BTreeMap<Seq, ExecRecord>,
}

impl Window {
    /// The owning tool's note on the window (`meta::NOTE`).
    pub fn note(&self) -> Option<&str> {
        self.pane.get(crate::meta::NOTE)
    }
    /// How the owning tool is started again (`meta::START`).
    pub fn start(&self) -> Option<&str> {
        self.pane.get(crate::meta::START)
    }
    /// A diagnostic window (`meta::DIAGNOSTIC`): made stashed, its news
    /// said in toasts, as an +Errors window's are.
    pub fn diagnostic(&self) -> bool {
        self.pane.get(crate::meta::DIAGNOSTIC).is_some()
    }
}

impl std::ops::Deref for Window {
    type Target = Pane;
    fn deref(&self) -> &Pane {
        &self.pane
    }
}

/// A window's status (`WindowOp::ProgramStatus`), as the Program Status
/// Protocol (OSC 7501) has a program's: its state, what it waits on when
/// blocked, how far along (in percent) when working or blocked, and a
/// message; who said it, which it holds only while that attachment is
/// here (the session's own, `SERVER`, always); and since when, in
/// seconds since the epoch, for its age.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct WindowStatus {
    pub state: crate::status::State,
    pub kind: Option<crate::status::Kind>,
    pub progress: Option<u8>,
    pub msg: Option<String>,
    pub by: AttachmentId,
    pub since: u64,
}

impl WindowStatus {
    /// What it says in a word or a line: its message, else its state's
    /// word (`status::word`); an idle one with no message, nothing.
    pub fn text(&self) -> Option<String> {
        self.msg.clone().filter(|m| !m.trim().is_empty()).or_else(|| crate::status::word(self.state, self.kind).map(str::to_string))
    }
}

impl Window {
    /// The face showing: the last put on. None while the window's own
    /// body shows.
    pub fn top(&self) -> Option<&Face> {
        self.faces.last()
    }

    /// The body showing, as a reference names it.
    pub fn shown(&self) -> FaceRef {
        FaceRef { window: self.id, face: self.top().map(|f| f.id) }
    }

    /// The pane showing: the top face's, else the window's own.
    pub fn showing(&self) -> &Pane {
        self.top().map_or(&self.pane, |f| &f.pane)
    }

    pub fn face(&self, id: FaceId) -> Option<&Face> {
        self.faces.iter().find(|f| f.id == id)
    }

    /// The pane of its own body (`None`) or of a face.
    pub fn pane_of(&self, face: Option<FaceId>) -> Option<&Pane> {
        match face {
            None => Some(&self.pane),
            Some(f) => self.face(f).map(|f| &f.pane),
        }
    }

    /// The body under `face` in the stack: the face put on before it,
    /// or the window's own. None for the window's own body, which has
    /// nothing under it, and for a face it has not.
    pub fn under(&self, face: Option<FaceId>) -> Option<FaceRef> {
        let i = self.faces.iter().position(|f| Some(f.id) == face)?;
        Some(FaceRef { window: self.id, face: i.checked_sub(1).map(|j| self.faces[j].id) })
    }

    /// Every body it has, its own first and then its faces as they were
    /// put on.
    pub fn bodies(&self) -> impl Iterator<Item = (FaceRef, &Pane)> {
        std::iter::once((FaceRef::body(self.id), &self.pane)).chain(self.faces.iter().map(|f| (FaceRef::of(self.id, f.id), &f.pane)))
    }
}

// ---- layout -----------------------------------------------------------------

/// A window's place in a column, as acme keeps it: its rectangle `r`
/// (bottom trimmed to whole body lines), the body's rectangle, how many
/// lines the tag takes, how many lines of text the body shows, and
/// acme's `w->maxlines` (the most lines it has shown, which `colgrow`
/// uses as its natural size).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Slot {
    pub window: WindowId,
    pub r: Rect,
    pub body: Rect,
    pub taglines: i32,
    pub nlines: i32,
    /// acme's `body.fr.maxlines`: whole lines that fit the body. Zero for
    /// a window obscured by a full-column one, whose rectangles go stale.
    pub frmax: i32,
    pub maxlines: i32,
    /// The pixels the body gave up to end on a whole line (acme trims
    /// `t->all` so): the window's allocation is `r.dy() + extra`, and
    /// a column resize scales that, not the trimmed height, else every
    /// resize would hand a window's remainder to the one below it and
    /// the bottom window would take the column over, a few pixels at a
    /// time.
    #[serde(default)]
    pub extra: i32,
    /// The window's share of its column's window space, in parts per
    /// million, as the user last left it (a drag, a grow, an add, a
    /// close); a column resize sizes the windows by their shares and
    /// leaves the shares alone, so resizing back and forth returns the
    /// layout it started from. Zero until the next resize reads it off
    /// the rectangles.
    #[serde(default)]
    pub share: i32,
    /// Given its column by B2 on another's box (or on its own): the share
    /// it had before, which B1 on the maximized window's box gives back.
    /// Zero otherwise.
    #[serde(default)]
    pub premax: i32,
}

/// A window put away in the session's stash (⌘M, `Stash`): out of the
/// tiling, and brought back where it was, at the size it had.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Stashed {
    /// Its place as it was: the share it comes back with among them.
    pub slot: Slot,
    /// The column it was in, which it comes back to (the active one if
    /// that is gone).
    pub col: ColumnId,
    /// The window just above it in the column (laid out or stashed
    /// itself) when it was put away, which it comes back under; None at
    /// the top. A window leaving the column hands its own on.
    pub above: Option<WindowId>,
}

/// A window grown to the whole column (B3 on its box, acme's): the
/// others are hidden behind it, their rectangles stale, until B3 again
/// or B1 on its box gives them back.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Full {
    pub window: WindowId,
    /// Its share of the column before, which it goes back to.
    pub share: i32,
    /// Its rectangle and remainder before, and the column's rectangle
    /// then: in a column still the same, each window goes back exactly
    /// where it was.
    pub r: Rect,
    pub extra: i32,
    pub col: Rect,
}

/// A column: its rectangle (the tag is its first line) and its windows
/// top to bottom.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Column {
    pub id: ColumnId,
    pub tag: BufferId,
    pub r: Rect,
    pub wins: Vec<Slot>,
    /// The window grown to the whole column, when one is (acme's
    /// `safe` is false while it is).
    #[serde(default)]
    pub full: Option<Full>,
    /// The width it had when it last became a strip (folded by B2 on
    /// another's box or by a drag, stashed by B3), as a share of the row
    /// in parts per million: what bringing it back gives it. For a
    /// column with room, the width it had before it took a strip's (or
    /// was maximized), which it goes back to. Zero when there is none.
    #[serde(default)]
    pub restore: i32,
    /// Stashed (B3 on its box): a strip at the row's right, after those
    /// already there. A strip that is not stashed is folded: where it
    /// stands, among the others in their order.
    #[serde(default)]
    pub stashed: bool,
    /// Stashed: the column it stood right of, which it comes back
    /// beside; None at the left.
    #[serde(default)]
    pub after: Option<ColumnId>,
}

impl Column {
    /// Whether window `w` is hidden behind one grown to the whole column.
    pub fn hides(&self, w: WindowId) -> bool {
        self.full.is_some_and(|f| f.window != w)
    }
    /// Whether a window is grown to the whole column, which it has
    /// taken: its tag where the column's was, alone in it or not.
    pub fn taken(&self) -> bool {
        self.full.is_some()
    }
    /// Whether a window is grown to the whole column with others hidden
    /// behind it (not merely alone in it).
    pub fn hiding(&self) -> bool {
        self.full.is_some() && self.wins.len() > 1
    }
}

#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct Layout {
    pub top: Option<BufferId>,
    /// The row's rectangle: the top tag is its first line.
    pub r: Rect,
    pub cols: Vec<Column>,
    pub snarf: String,
    /// Where the current hit list is (`crate::hits`): what `Next` and
    /// `Prev` go through. Its buffer, or its terminal, says the rest.
    #[serde(default)]
    pub hits: Option<crate::hits::Current>,
    /// Execs from column tags and the top row.
    pub execs: BTreeMap<Seq, (ExecCtx, ExecRecord)>,
    /// Where jumps left from, latest last (`Back`), and where `Back`
    /// left from (`Fwd`).
    pub nav_back: Vec<Loc>,
    pub nav_forward: Vec<Loc>,
    /// The column grown to the whole row (B3 on its box), when one is:
    /// the row's `safe`, as a column's is for its windows. The others are
    /// hidden and their rectangles go stale, until a click on its box
    /// lays the row out again.
    #[serde(default)]
    pub full: Option<ColumnId>,
    /// The windows put away (⌘M, `Stash`), in the order they went.
    #[serde(default)]
    pub stash: Vec<Stashed>,
}

impl Layout {
    /// Whether column `ci` is on screen: every one is, unless another has
    /// been grown to the whole row.
    pub fn shows(&self, ci: usize) -> bool {
        match self.full {
            Some(f) => self.cols.get(ci).is_some_and(|c| c.id == f),
            None => ci < self.cols.len(),
        }
    }

    /// The index of the column grown to the whole row, when one is.
    pub fn full_index(&self) -> Option<usize> {
        self.full.and_then(|f| self.column_index(f))
    }

    /// The column a window is in (a stashed one: the column it came
    /// from, while there is one).
    pub fn column_of(&self, w: WindowId) -> Option<ColumnId> {
        match self.cols.iter().find(|c| c.wins.iter().any(|s| s.window == w)) {
            Some(c) => Some(c.id),
            None => self.stashed_of(w).map(|si| self.stash[si].col).filter(|&c| self.column(c).is_some()),
        }
    }
    /// A stashed window's index in the stash.
    pub fn stashed_of(&self, w: WindowId) -> Option<usize> {
        self.stash.iter().position(|s| s.slot.window == w)
    }
    pub fn is_stashed(&self, w: WindowId) -> bool {
        self.stashed_of(w).is_some()
    }
    pub fn column(&self, id: ColumnId) -> Option<&Column> {
        self.cols.iter().find(|c| c.id == id)
    }
    pub fn column_index(&self, id: ColumnId) -> Option<usize> {
        self.cols.iter().position(|c| c.id == id)
    }
    /// The column and window indices of a placed window.
    pub fn place_of(&self, w: WindowId) -> Option<(usize, usize)> {
        self.cols.iter().enumerate().find_map(|(ci, c)| c.wins.iter().position(|s| s.window == w).map(|wi| (ci, wi)))
    }
    pub fn slot(&self, w: WindowId) -> Option<&Slot> {
        self.place_of(w).map(|(ci, wi)| &self.cols[ci].wins[wi])
    }
    fn unplace(&mut self, w: WindowId) {
        for c in &mut self.cols {
            c.wins.retain(|s| s.window != w);
        }
        self.stash.retain(|s| s.slot.window != w);
    }
}

// ---- terminals --------------------------------------------------------------

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Term {
    pub cols: u16,
    pub rows: u16,
    pub grid: Vec<Vec<Cell>>,
    /// OSC 8 hyperlinks the grid's cells point into (`Cell::link` - 1).
    pub links: Vec<String>,
    pub cursor: (u16, u16),
    pub cursor_visible: bool,
    pub exit: Option<i32>,
    /// The history line shown in the viewport's first row.
    pub top: u64,
    /// The rows the whole screen holds, the history and the viewport
    /// together: what the scrollbar measures the view against.
    pub total: u64,
    /// A program at work in it (OSC 9;4), and how far along it says it
    /// is: the bar across the top of the terminal.
    pub working: bool,
    pub progress: Option<u8>,
    /// The shell's prompt marks (OSC 133): each command's prompt,
    /// output and end.
    pub marks: Vec<PromptMark>,
    /// The hits of one of its commands: the last that printed any, or
    /// the one whose hit was gone to (`crate::hits`).
    #[serde(default)]
    pub hits: Option<crate::hits::TermHits>,
    /// A full-screen program has the alternate screen (`TermOp::Screen`).
    #[serde(default)]
    pub alt: bool,
    /// What its programs say they are doing (OSC 7501, `TermOp::Status`).
    #[serde(default)]
    pub status: Vec<crate::status::Record>,
    /// How its program is brought back, when it has said (OSC 7577,
    /// `TermOp::Resume`).
    #[serde(default)]
    pub resume: Option<crate::dump::DumpResume>,
}

// ---- meta -------------------------------------------------------------------

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Lease {
    pub holder: AttachmentId,
    pub epoch: Epoch,
    /// Sequence the holder leads from.
    pub seq: Seq,
    /// An attachment waiting for a transfer.
    pub pending: Option<AttachmentId>,
    /// The holder has released at this sequence.
    pub released: Option<Seq>,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Attachment {
    pub kind: AttachmentKind,
    pub name: String,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Rule {
    pub attachment: AttachmentId,
    pub priority: i32,
    pub rule: PlumbRule,
}

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct Meta {
    /// The session's identity (a UUID), and its label for people.
    pub id: String,
    pub label: String,
    pub shards: BTreeSet<Shard>,
    pub attachments: BTreeMap<AttachmentId, Attachment>,
    pub leases: BTreeMap<Shard, Lease>,
    pub rules: BTreeMap<RuleId, Rule>,
    /// Settings by owner: the session's under `SERVER`, an attachment's
    /// under its id (gone when it detaches).
    pub settings: BTreeMap<AttachmentId, BTreeMap<String, String>>,
    /// The session's notifications, oldest first: at most one a window,
    /// gone when the tool retracts it, when the user dismisses it, or when
    /// the tool that raised it detaches. One whose window has gone counts
    /// for nothing (`Node::notifications`). A window is notified while it
    /// has one, and the session while any window is.
    #[serde(default)]
    pub notifications: Vec<Notification>,
    /// The processes running for the session, and the last few that
    /// ended, oldest first (`MetaOp::ProcStart`).
    #[serde(default)]
    pub procs: Vec<Proc>,
    /// The host the session runs on, and its current directory, with its
    /// slash (`MetaOp::Cwd`); empty until said.
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub cwd: String,
}

/// A process of the session's (`MetaOp::ProcStart`): what it is, where
/// it came from and where its output goes, and how it ended once it has.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Proc {
    /// The metalog entry that started it: its identity (pids are reused).
    pub id: Seq,
    pub pid: u32,
    /// What it is called: the command's first word, or its own name.
    pub name: String,
    /// The whole command line.
    pub cmd: String,
    pub dir: String,
    /// Where it was run from.
    pub origin: ExecCtx,
    pub kind: crate::entry::ProcKind,
    pub out: crate::entry::ProcOut,
    /// Seconds since the epoch.
    pub started: u64,
    /// Once it has ended: its status (empty for a clean exit) and when.
    pub exit: Option<(String, u64)>,
}

impl Proc {
    pub fn running(&self) -> bool {
        self.exit.is_none()
    }
}

/// How many ended processes the session remembers.
pub const PROCS_ENDED: usize = 16;

/// A window's flag raised for the user (`MetaOp::Notify`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Notification {
    /// The window it is about: where taking it brings the user.
    pub window: WindowId,
    /// The attachment that raised it, whose detaching lowers it.
    pub by: AttachmentId,
    /// The metalog entry that first raised it: raised again, it is the
    /// same notification; lowered and raised, another.
    pub at: Seq,
}

impl Meta {
    /// A setting as `a` sees it: its own, else the session's.
    pub fn setting(&self, a: AttachmentId, key: &str) -> Option<&str> {
        self.settings.get(&a).and_then(|m| m.get(key)).or_else(|| self.settings.get(&SERVER).and_then(|m| m.get(key))).map(String::as_str)
    }
}

// ---- state ------------------------------------------------------------------

#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct State {
    pub buffers: BTreeMap<BufferId, Buffer>,
    pub windows: BTreeMap<WindowId, Window>,
    pub layout: Layout,
    pub terms: BTreeMap<TermId, Term>,
    pub meta: Meta,
    /// Last applied sequence per shard.
    pub applied: BTreeMap<Shard, Seq>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ApplyError {
    #[error("{op} does not belong on shard {shard}")]
    WrongShard { shard: Shard, op: String },
    #[error("{shard}: expected seq {expected}, got {got}")]
    Sequence { shard: Shard, expected: Seq, got: Seq },
    #[error("{shard}: expected version {expected}, got {got}")]
    Version { shard: Shard, expected: Version, got: Version },
    #[error("{0} does not exist")]
    Missing(String),
    #[error("{0} already exists")]
    Exists(String),
}

/// What `apply` did, when the caller needs to know more than "ok".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Applied {
    Ok,
    /// The range an undo or redo affected, if anything was undone.
    UndoRange(Option<(usize, usize)>),
}

impl State {
    pub fn new() -> State {
        State::default()
    }

    pub fn buffer(&self, id: BufferId) -> Result<&Buffer, ApplyError> {
        self.buffers.get(&id).ok_or_else(|| ApplyError::Missing(format!("buffer {id}")))
    }

    fn buffer_mut(&mut self, id: BufferId) -> Result<&mut Buffer, ApplyError> {
        self.buffers.get_mut(&id).ok_or_else(|| ApplyError::Missing(format!("buffer {id}")))
    }

    pub fn window(&self, id: WindowId) -> Result<&Window, ApplyError> {
        self.windows.get(&id).ok_or_else(|| ApplyError::Missing(format!("window {id}")))
    }

    fn window_mut(&mut self, id: WindowId) -> Result<&mut Window, ApplyError> {
        self.windows.get_mut(&id).ok_or_else(|| ApplyError::Missing(format!("window {id}")))
    }

    /// The pane of a body: a window's own, or a face's.
    pub fn pane(&self, at: FaceRef) -> Result<&Pane, ApplyError> {
        self.window(at.window)?.pane_of(at.face).ok_or_else(|| ApplyError::Missing(format!("face {at}")))
    }

    pub fn applied(&self, shard: Shard) -> Seq {
        self.applied.get(&shard).copied().unwrap_or(0)
    }

    /// Apply a metalog op out of band (a mirror dropping a shard before the
    /// server's entry arrives). Does not advance any sequence.
    pub fn apply_unsequenced(&mut self, e: &Entry) -> Result<Applied, ApplyError> {
        match &e.op {
            Op::Meta(m) => self.apply_meta(m, e.seq),
            _ => Err(ApplyError::WrongShard { shard: Shard::Meta, op: format!("{:?}", e.op) }),
        }
    }

    /// Apply one entry of `shard`'s log. Entries must arrive in sequence.
    pub fn apply(&mut self, shard: Shard, e: &Entry) -> Result<Applied, ApplyError> {
        if !e.op.fits(shard) {
            return Err(ApplyError::WrongShard { shard, op: format!("{:?}", e.op) });
        }
        let expected = self.applied(shard) + 1;
        if e.seq != expected {
            return Err(ApplyError::Sequence { shard, expected, got: e.seq });
        }
        let r = match (&e.op, shard) {
            (Op::Buffer(op), Shard::Buffer(id)) => self.apply_buffer(id, op)?,
            (Op::Window(op), Shard::Window(id)) => self.apply_window(id, op, e.seq)?,
            (Op::Layout(op), Shard::Layout) => self.apply_layout(op, e.seq)?,
            (Op::Term(op), Shard::Term(id)) => self.apply_term(id, op)?,
            (Op::Meta(op), Shard::Meta) => self.apply_meta(op, e.seq)?,
            _ => unreachable!("fits() checked"),
        };
        self.applied.insert(shard, e.seq);
        Ok(r)
    }

    fn apply_buffer(&mut self, id: BufferId, op: &BufferOp) -> Result<Applied, ApplyError> {
        match op {
            BufferOp::Create { name, text, disk_hash, kind, scratch, bytes } => {
                if self.buffers.contains_key(&id) {
                    return Err(ApplyError::Exists(format!("buffer {id}")));
                }
                let mut b = Buffer::new(id, name, text.clone(), disk_hash.clone());
                b.kind = *kind;
                b.scratch = *scratch;
                b.bytes = bytes.clone();
                self.buffers.insert(id, b);
            }
            BufferOp::Edit { version, q0, nd, text, group } => {
                let b = self.buffer_mut(id)?;
                if b.version != *version {
                    return Err(ApplyError::Version { shard: Shard::Buffer(id), expected: b.version, got: *version });
                }
                b.edit(*q0, *nd, text, *group);
            }
            BufferOp::Bytes { version, bytes, group } => {
                let b = self.buffer_mut(id)?;
                if b.version != *version {
                    return Err(ApplyError::Version { shard: Shard::Buffer(id), expected: b.version, got: *version });
                }
                b.set_bytes(bytes.clone(), *group);
            }
            BufferOp::Follow { version, bytes, group } => {
                let b = self.buffer_mut(id)?;
                if b.version != *version {
                    return Err(ApplyError::Version { shard: Shard::Buffer(id), expected: b.version, got: *version });
                }
                b.follow(bytes.clone(), *group);
            }
            BufferOp::Made { version, change, group } => {
                let b = self.buffer_mut(id)?;
                if b.version != *version {
                    return Err(ApplyError::Version { shard: Shard::Buffer(id), expected: b.version, got: *version });
                }
                if b.bytes.is_none() {
                    return Err(ApplyError::Missing(format!("buffer {id}: not a file's bytes")));
                }
                b.make(change.clone(), *group);
            }
            BufferOp::Undo { version } => {
                let b = self.buffer_mut(id)?;
                if b.version != *version {
                    return Err(ApplyError::Version { shard: Shard::Buffer(id), expected: b.version, got: *version });
                }
                return Ok(Applied::UndoRange(b.undo()));
            }
            BufferOp::Redo { version } => {
                let b = self.buffer_mut(id)?;
                if b.version != *version {
                    return Err(ApplyError::Version { shard: Shard::Buffer(id), expected: b.version, got: *version });
                }
                return Ok(Applied::UndoRange(b.redo()));
            }
            BufferOp::Clean { version, disk_hash } => {
                let b = self.buffer_mut(id)?;
                b.clean_version = *version;
                b.disk_hash = disk_hash.clone();
                b.clean_hash = disk_hash.clone();
                b.marked = false;
            }
            BufferOp::Disk { hash } => {
                self.buffer_mut(id)?.disk_hash = hash.clone();
            }
            BufferOp::Mark => {
                self.buffer_mut(id)?.marked = true;
            }
            BufferOp::Rename { name } => {
                self.buffer_mut(id)?.name = name.clone();
            }
            BufferOp::ViewAdd { view } => {
                self.buffer_mut(id)?.views.entry(*view).or_default();
            }
            BufferOp::ViewDel { view } => {
                self.buffer_mut(id)?.views.remove(view);
            }
            BufferOp::Select { view, q0, q1 } => {
                self.buffer_mut(id)?.set_select(*view, *q0, *q1);
            }
            BufferOp::Origin { view, origin } => {
                self.buffer_mut(id)?.set_origin(*view, *origin);
            }
            BufferOp::Outline { outline } => {
                let b = self.buffer_mut(id)?;
                let len = b.text.len();
                b.outline = outline.clone().map(|mut o| {
                    for it in &mut o.items {
                        it.at = it.at.min(len);
                        it.end = it.end.map(|e| e.clamp(it.at, len));
                    }
                    o
                });
            }
            BufferOp::SetMark { name, q0, q1, by, at } => {
                self.buffer_mut(id)?.set_mark(name, *q0, *q1, *by, *at);
            }
            BufferOp::ClearMark { name } => {
                self.buffer_mut(id)?.clear_mark(name);
            }
            BufferOp::Hits { hits } => {
                self.buffer_mut(id)?.hits = *hits;
            }
        }
        Ok(Applied::Ok)
    }

    fn apply_window(&mut self, id: WindowId, op: &WindowOp, seq: Seq) -> Result<Applied, ApplyError> {
        match op {
            WindowOp::Create { tag, body, path, label, via, base } => {
                if self.windows.contains_key(&id) {
                    return Err(ApplyError::Exists(format!("window {id}")));
                }
                let pane = Pane::new(*tag, *body, path.clone(), label.clone(), via.clone(), base.clone());
                self.windows.insert(id, Window { id, pane, faces: Vec::new(), faces_made: 0, mono: false, tabstop: 4, autoindent: true, tagexpand: true, execs: BTreeMap::new() });
            }
            WindowOp::Face { id: face, name, by, tag, body, path, label, via, base } => {
                let w = self.window_mut(id)?;
                if w.face(*face).is_some() {
                    return Err(ApplyError::Exists(format!("face {face} of window {id}")));
                }
                w.faces_made = w.faces_made.max(face.0);
                w.faces.push(Face { id: *face, name: name.clone(), by: *by, pane: Pane::new(*tag, *body, path.clone(), label.clone(), via.clone(), base.clone()) });
            }
            WindowOp::Unface { face } => {
                // it, and those put on over it
                let w = self.window_mut(id)?;
                let i = w.faces.iter().position(|f| f.id == *face).ok_or_else(|| ApplyError::Missing(format!("face {face} of window {id}")))?;
                w.faces.truncate(i);
            }
            WindowOp::FaceBy { face, by } => {
                let w = self.window_mut(id)?;
                let f = w.faces.iter_mut().find(|f| f.id == *face).ok_or_else(|| ApplyError::Missing(format!("face {face} of window {id}")))?;
                f.by = *by;
            }
            WindowOp::In { face, op } => {
                let w = self.window_mut(id)?;
                let f = w.faces.iter_mut().find(|f| f.id == *face).ok_or_else(|| ApplyError::Missing(format!("face {face} of window {id}")))?;
                if !f.pane.apply(op) {
                    return Err(ApplyError::WrongShard { shard: Shard::Window(id), op: format!("{op:?} in a face") });
                }
            }
            WindowOp::Path { .. } | WindowOp::Reload | WindowOp::PageScroll { .. } | WindowOp::Set { .. } | WindowOp::ProgramStatus { .. } | WindowOp::Own { .. } | WindowOp::Live { .. } | WindowOp::Draft { .. } | WindowOp::Doc { .. } | WindowOp::Diff { .. } | WindowOp::Input { .. } | WindowOp::Outline { .. } => {
                self.window_mut(id)?.pane.apply(op);
            }
            WindowOp::Font { mono } => self.window_mut(id)?.mono = *mono,
            WindowOp::Tab { n } => self.window_mut(id)?.tabstop = (*n).max(1),
            WindowOp::Indent { on } => self.window_mut(id)?.autoindent = *on,
            WindowOp::TagExpand { on } => self.window_mut(id)?.tagexpand = *on,
            WindowOp::Exec(x) => {
                self.window_mut(id)?.execs.insert(seq, ExecRecord::new(x));
            }
            WindowOp::Status { exec, status } => {
                let w = self.window_mut(id)?;
                let r = w.execs.get_mut(exec).ok_or_else(|| ApplyError::Missing(format!("exec {exec} of window {id}")))?;
                r.status = ExecStatus::from(status);
            }
            WindowOp::Delete => {
                self.windows.remove(&id);
                self.layout.unplace(id);
            }
        }
        Ok(Applied::Ok)
    }

    fn apply_layout(&mut self, op: &LayoutOp, seq: Seq) -> Result<Applied, ApplyError> {
        let l = &mut self.layout;
        match op {
            LayoutOp::Exec { ctx, op } => {
                l.execs.insert(seq, (*ctx, ExecRecord::new(op)));
            }
            LayoutOp::Status { exec, status } => {
                let r = l.execs.get_mut(exec).ok_or_else(|| ApplyError::Missing(format!("layout exec {exec}")))?;
                r.1.status = ExecStatus::from(status);
            }
            LayoutOp::Init { top, r } => {
                l.top = Some(*top);
                l.r = *r;
            }
            LayoutOp::Arrange { r, cols, full, stash } => {
                // a window may sit in one place only
                let mut seen = std::collections::BTreeSet::new();
                for w in cols.iter().flat_map(|c| c.wins.iter().map(|s| s.window)).chain(stash.iter().map(|s| s.slot.window)) {
                    if !seen.insert(w) {
                        return Err(ApplyError::Exists(format!("window {w} placed twice")));
                    }
                }
                l.r = *r;
                l.cols = cols.clone();
                l.stash = stash.clone();
                l.full = full.filter(|f| cols.iter().any(|c| c.id == *f));
            }
            LayoutOp::Snarf { text } => l.snarf = text.clone(),
            LayoutOp::Hits { hits } => l.hits = *hits,
            LayoutOp::Visit { from, to } => {
                if let Some(f) = from {
                    if f != to && l.nav_back.last() != Some(f) {
                        l.nav_back.push(f.clone());
                        if l.nav_back.len() > 50 {
                            l.nav_back.remove(0);
                        }
                    }
                }
                l.nav_forward.clear();
            }
            LayoutOp::NavPop { back, at } => {
                let (from, onto) = if *back { (&mut l.nav_back, &mut l.nav_forward) } else { (&mut l.nav_forward, &mut l.nav_back) };
                if from.pop().is_some() {
                    if let Some(a) = at {
                        onto.push(a.clone());
                    }
                }
            }
        }
        Ok(Applied::Ok)
    }

    fn apply_term(&mut self, id: TermId, op: &TermOp) -> Result<Applied, ApplyError> {
        match op {
            TermOp::Create { cols, rows } => {
                if self.terms.contains_key(&id) {
                    return Err(ApplyError::Exists(format!("term {id}")));
                }
                let blank = vec![Cell { ch: ' ', fg: 0, bg: 0, flags: 0, link: 0 }; *cols as usize];
                self.terms.insert(
                    id,
                    Term {
                        cols: *cols,
                        rows: *rows,
                        grid: vec![blank; *rows as usize],
                        links: Vec::new(),
                        cursor: (0, 0),
                        cursor_visible: true,
                        exit: None,
                        top: 0,
                        total: *rows as u64,
                        working: false,
                        progress: None,
                        marks: Vec::new(),
                        hits: None,
                        alt: false,
                        status: Vec::new(),
                        resume: None,
                    },
                );
            }
            _ => {
                let t = self.terms.get_mut(&id).ok_or_else(|| ApplyError::Missing(format!("term {id}")))?;
                match op {
                    TermOp::Rows { first, rows } => {
                        for (i, row) in rows.iter().enumerate() {
                            let r = *first as usize + i;
                            if r < t.grid.len() {
                                t.grid[r] = row.clone();
                            }
                        }
                    }
                    TermOp::Links { links } => t.links = links.clone(),
                    TermOp::Cursor { col, row, visible } => {
                        t.cursor = (*col, *row);
                        t.cursor_visible = *visible;
                    }
                    TermOp::Resize { cols, rows } => {
                        t.cols = *cols;
                        t.rows = *rows;
                        let blank = Cell { ch: ' ', fg: 0, bg: 0, flags: 0, link: 0 };
                        t.grid.resize(*rows as usize, vec![blank; *cols as usize]);
                        for r in &mut t.grid {
                            r.resize(*cols as usize, blank);
                        }
                    }
                    TermOp::Exit { status } => t.exit = Some(*status),
                    TermOp::View { top, total } => {
                        t.top = *top;
                        t.total = *total;
                    }
                    TermOp::Progress { going, at } => {
                        t.working = *going;
                        t.progress = *at;
                    }
                    TermOp::Marks { marks } => t.marks = marks.clone(),
                    TermOp::Hits { hits } => t.hits = hits.clone(),
                    TermOp::Status { records } => t.status = records.clone(),
                    TermOp::Screen { alt } => t.alt = *alt,
                    TermOp::Resume { resume } => t.resume = resume.clone(),
                    TermOp::Create { .. } => unreachable!(),
                }
            }
        }
        Ok(Applied::Ok)
    }

    fn apply_meta(&mut self, op: &MetaOp, seq: Seq) -> Result<Applied, ApplyError> {
        let m = &mut self.meta;
        match op {
            MetaOp::Init => {}
            MetaOp::Identity { id } => m.id = id.clone(),
            MetaOp::Label { label } => m.label = label.clone(),
            MetaOp::ShardNew { shard } => {
                m.shards.insert(*shard);
                m.leases.entry(*shard).or_insert(Lease { holder: SERVER, epoch: 0, seq: 0, pending: None, released: None });
            }
            MetaOp::ShardDel { shard } => {
                m.shards.remove(shard);
                m.leases.remove(shard);
                match shard {
                    Shard::Buffer(b) => {
                        self.buffers.remove(b);
                    }
                    Shard::Window(w) => {
                        self.windows.remove(w);
                        self.layout.unplace(*w);
                    }
                    Shard::Term(t) => {
                        self.terms.remove(t);
                    }
                    _ => {}
                }
                self.applied.remove(shard);
            }
            MetaOp::Attach { attachment, kind, name } => {
                m.attachments.insert(*attachment, Attachment { kind: *kind, name: name.clone() });
            }
            MetaOp::Detach { attachment } => {
                m.attachments.remove(attachment);
                m.settings.remove(attachment);
                m.notifications.retain(|n| n.by != *attachment);
            }
            MetaOp::LeaseRequest { shard, to } => {
                let l = m.leases.get_mut(shard).ok_or_else(|| ApplyError::Missing(format!("lease {shard}")))?;
                l.pending = Some(*to);
            }
            MetaOp::LeaseRelease { shard, seq, .. } => {
                let l = m.leases.get_mut(shard).ok_or_else(|| ApplyError::Missing(format!("lease {shard}")))?;
                l.released = Some(*seq);
            }
            MetaOp::LeaseGrant { shard, to, epoch, seq } => {
                let l = m.leases.get_mut(shard).ok_or_else(|| ApplyError::Missing(format!("lease {shard}")))?;
                *l = Lease { holder: *to, epoch: *epoch, seq: *seq, pending: None, released: None };
            }
            MetaOp::LeaseReclaim { shard, epoch, seq, .. } => {
                let l = m.leases.get_mut(shard).ok_or_else(|| ApplyError::Missing(format!("lease {shard}")))?;
                *l = Lease { holder: SERVER, epoch: *epoch, seq: *seq, pending: l.pending, released: None };
            }
            MetaOp::PlumbRuleInstall { id, attachment, priority, rule } => {
                m.rules.insert(*id, Rule { attachment: *attachment, priority: *priority, rule: rule.clone() });
            }
            MetaOp::PlumbRuleRemove { id } => {
                m.rules.remove(id);
            }
            MetaOp::Set { owner, key, value } => {
                m.settings.entry(*owner).or_default().insert(key.clone(), value.clone());
            }
            MetaOp::Notify { attachment, window } => match m.notifications.iter_mut().find(|n| n.window == *window) {
                Some(n) => n.by = *attachment,
                None => m.notifications.push(Notification { window: *window, by: *attachment, at: seq }),
            },
            MetaOp::Unnotify { window } => m.notifications.retain(|n| n.window != *window),
            MetaOp::ProcStart { pid, name, cmd, dir, origin, kind, out, started } => {
                m.procs.push(Proc { id: seq, pid: *pid, name: name.clone(), cmd: cmd.clone(), dir: dir.clone(), origin: *origin, kind: *kind, out: out.clone(), started: *started, exit: None });
            }
            MetaOp::Cwd { host, dir } => {
                m.host = host.clone();
                m.cwd = dir.clone();
            }
            MetaOp::ProcRename { pid, name } => {
                if let Some(p) = m.procs.iter_mut().find(|p| p.pid == *pid && p.running()) {
                    p.name = name.clone();
                }
            }
            MetaOp::ProcExit { pid, status, ended } => {
                if let Some(p) = m.procs.iter_mut().find(|p| p.pid == *pid && p.running()) {
                    p.exit = Some((status.clone(), *ended));
                }
                // the last few that ended kept, for what they said
                let ended = m.procs.iter().filter(|p| !p.running()).count();
                let mut drop = ended.saturating_sub(PROCS_ENDED);
                m.procs.retain(|p| {
                    if drop > 0 && !p.running() {
                        drop -= 1;
                        return false;
                    }
                    true
                });
            }
            MetaOp::Unset { owner, key } => {
                if let Some(s) = m.settings.get_mut(owner) {
                    s.remove(key);
                    if s.is_empty() {
                        m.settings.remove(owner);
                    }
                }
            }
        }
        Ok(Applied::Ok)
    }

    // ---- hashing and snapshots ----------------------------------------------

    /// A hash of the whole state, for divergence checks between replicas.
    pub fn hash(&self) -> [u8; 32] {
        let mut h = blake3::Hasher::new();
        for b in self.buffers.values() {
            b.hash_into(&mut h);
        }
        h.update(b"windows");
        for w in self.windows.values() {
            h.update(&w.id.0.to_le_bytes());
            h.update(&w.tag.0.to_le_bytes());
            match w.body {
                Body::Text(b) => {
                    h.update(&[1]);
                    h.update(&b.0.to_le_bytes());
                }
                Body::Term(t) => {
                    h.update(&[2]);
                    h.update(&t.0.to_le_bytes());
                }
                Body::Page(Source::Url) => {
                    h.update(&[3]);
                }
                Body::Page(Source::Buffer(b)) => {
                    h.update(&[4]);
                    h.update(&b.0.to_le_bytes());
                }
            }
            // a page's: how it fetches, its base, its reloads and scroll
            h.update(&postcard::to_stdvec(&(&w.via, &w.base, w.reload, w.scroll)).unwrap_or_default());
            h.update(&[w.mono as u8, w.autoindent as u8, w.tagexpand as u8]);
            h.update(&w.tabstop.to_le_bytes());
            h.update(w.path.as_bytes());
            h.update(&[0]);
            h.update(&postcard::to_stdvec(&w.meta).unwrap_or_default());
            h.update(&postcard::to_stdvec(&w.status).unwrap_or_default());
            // who owns it, keeps it live; whether it is diagnostic:
            // replicated, so compared (its status above)
            h.update(&postcard::to_stdvec(&(w.owner, w.live, w.draft)).unwrap_or_default());
            h.update(&postcard::to_stdvec(&w.input).unwrap_or_default());
            // its faces, whole: their order is which shows
            h.update(&postcard::to_stdvec(&(&w.faces, w.faces_made)).unwrap_or_default());
            for (seq, e) in &w.execs {
                h.update(&seq.to_le_bytes());
                h.update(e.text.as_bytes());
                h.update(format!("{:?}{:?}", e.handler, e.status).as_bytes());
            }
        }
        h.update(b"layout");
        h.update(&self.layout.top.map(|b| b.0).unwrap_or(0).to_le_bytes());
        h.update(&postcard::to_stdvec(&self.layout.r).unwrap_or_default());
        h.update(&self.layout.full.map(|c| c.0).unwrap_or(0).to_le_bytes());
        for c in &self.layout.cols {
            h.update(&c.id.0.to_le_bytes());
            h.update(&c.tag.0.to_le_bytes());
            h.update(&postcard::to_stdvec(&(c.r, c.full, c.restore, c.stashed, c.after)).unwrap_or_default());
            for s in &c.wins {
                h.update(&postcard::to_stdvec(s).unwrap_or_default());
            }
        }
        h.update(b"stash");
        for s in &self.layout.stash {
            h.update(&postcard::to_stdvec(s).unwrap_or_default());
        }
        h.update(b"nav");
        h.update(&postcard::to_stdvec(&(&self.layout.nav_back, &self.layout.nav_forward)).unwrap_or_default());
        h.update(self.layout.snarf.as_bytes());
        for (seq, (ctx, e)) in &self.layout.execs {
            h.update(&seq.to_le_bytes());
            h.update(format!("{ctx:?}{}{:?}{:?}", e.text, e.handler, e.status).as_bytes());
        }
        h.update(b"terms");
        for (id, t) in &self.terms {
            h.update(&id.0.to_le_bytes());
            h.update(&t.cols.to_le_bytes());
            h.update(&t.rows.to_le_bytes());
            for row in &t.grid {
                for c in row {
                    h.update(&(c.ch as u32).to_le_bytes());
                    h.update(&c.fg.to_le_bytes());
                    h.update(&c.bg.to_le_bytes());
                    h.update(&[c.flags]);
                    h.update(&c.link.to_le_bytes());
                }
            }
            h.update(&[t.cursor.0 as u8, t.cursor.1 as u8, t.cursor_visible as u8, t.alt as u8]);
            h.update(&postcard::to_stdvec(&(&t.links, t.top, t.total, t.working, t.progress)).unwrap_or_default());
            h.update(&postcard::to_stdvec(&t.marks).unwrap_or_default());
            h.update(&t.exit.unwrap_or(-1).to_le_bytes());
        }
        h.update(b"meta");
        h.update(&postcard::to_stdvec(&self.meta).unwrap_or_default());
        h.update(b"applied");
        for (s, q) in &self.applied {
            h.update(format!("{s}={q};").as_bytes());
        }
        *h.finalize().as_bytes()
    }

    /// A compact binary snapshot of the whole state.
    pub fn to_snapshot(&self) -> Vec<u8> {
        postcard::to_stdvec(self).expect("state serializes")
    }

    pub fn from_snapshot(bytes: &[u8]) -> Result<State, postcard::Error> {
        postcard::from_bytes(bytes)
    }
}
