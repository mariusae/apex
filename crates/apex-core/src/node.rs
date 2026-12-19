//! A node: a replica of the session that may lead some shards. The UI
//! client and the server are both nodes over the same log store. As leader
//! of a shard a node performs the built-in commands, types, selects, and
//! lowers Edit programs into entries; as follower it catches up.

use std::collections::BTreeMap;

use apex_edit::{Edit as EditLang, Intent};

use crate::entry::*;
use crate::ids::*;
use crate::log::{Log, LogError};
use crate::state::{Applied, ApplyError, Face, Layout, Pane, State};
use crate::text::Text;
use crate::tiling::{self, Rect, Warp};
use crate::words::LeaderWord;

/// What a new window's tag holds: the user's words alone. Its path,
/// label and apex's own words (Del, Snarf, Put...) are no text in it but
/// the window's state, drawn before it (`Node::window_verbs`). The
/// words unless the session's `Tag.window` setting names others.
pub const WIN_TAG: &str = "Look ";

/// Where a window's `Look` and its argument are in its tag (runes): the
/// `Look` at `at`, the argument in `[start, end)` (empty where it would
/// go when there is none), whether it is written `Look/`, and whether a
/// closing slash ends it (`Look/two words/`, the slash at `end`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LookArg {
    pub at: usize,
    pub start: usize,
    pub end: usize,
    pub arg: String,
    pub live: bool,
    pub closed: bool,
}

impl LookArg {
    /// Where the whole `Look…` is: from `Look` to past its closing slash.
    pub fn span(&self) -> (usize, usize) {
        (self.at, self.end + self.closed as usize)
    }
}

/// The closing slash of a `Look/` argument starting at `start`: the first
/// slash followed by white space or the end, so the slashes of a path
/// later in the tag are not taken for it. None on that line: the
/// argument ends at white space.
fn look_closer(text: &[char], start: usize) -> Option<usize> {
    (start..text.len()).take_while(|&i| text[i] != '\n').find(|&i| text[i] == '/' && text.get(i + 1).is_none_or(|c| c.is_whitespace()))
}

/// `Look/word` and `Look/two words/` read as `Look word`, `Look two words`.
fn look_spaced(text: &str) -> std::borrow::Cow<'_, str> {
    match text.strip_prefix("Look/") {
        Some(rest) => {
            let chars: Vec<char> = rest.chars().collect();
            let rest: String = match look_closer(&chars, 0) {
                Some(i) => chars[..i].iter().chain(&chars[i + 1..]).collect(),
                None => rest.to_string(),
            };
            format!("Look {rest}").into()
        }
        None => text.into(),
    }
}
/// The words a column's tag and the top row begin with, unless the
/// session's settings name others (`Tag.column`, `Tag.top`). The top
/// row's are without `Exit` and `End`: a word that ends the session is
/// not one ⌥-click from `Newcol`. Both work typed, there or anywhere.
pub const COL_TAG: &str = "New Cut Paste Snarf Sort Zerox Delcol ";
pub const TOP_TAG: &str = "Newcol Newterm Win Web Kill Putall ";

/// The settings that say what tags begin with (`apex set`, in the
/// profile): the top row's, a column's, a new window's.
pub const TAG_TOP: &str = "Tag.top";
pub const TAG_COLUMN: &str = "Tag.column";
pub const TAG_WINDOW: &str = "Tag.window";

/// The words a tag begins with when its setting is `value`: those,
/// ending in the one space that what is typed next goes after; apex's
/// own when the setting is unset, empty, or no tag's.
pub fn tag_text(key: &str, value: Option<&str>) -> String {
    let own = match key {
        TAG_TOP => TOP_TAG,
        TAG_COLUMN => COL_TAG,
        _ => WIN_TAG,
    };
    match value.map(str::trim).filter(|v| !v.is_empty()) {
        // (one line: a tag is)
        Some(v) => format!("{} ", v.split_whitespace().collect::<Vec<_>>().join(" ")),
        None => own.to_string(),
    }
}

/// What a new text window is, beyond its path: its kind, whether it is
/// scratch (no file behind it), and a label beside its path.
#[derive(Clone, Debug, Default)]
pub struct Spec {
    pub kind: WinKind,
    pub scratch: bool,
    pub label: Option<String>,
    /// A diagnostic window (`WindowOp::Diagnostic`): made in the stash.
    /// An +Errors window is one whatever this says.
    pub diagnostic: bool,
}

impl Spec {
    /// A scratch text window: a transcript, a tool's window.
    pub fn scratch(label: Option<String>) -> Spec {
        Spec { kind: WinKind::File, scratch: true, label, diagnostic: false }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CoreError {
    #[error(transparent)]
    Log(#[from] LogError),
    #[error(transparent)]
    Apply(#[from] ApplyError),
    #[error("not the leader of {0}")]
    NotLeader(Shard),
    #[error("{0}")]
    Missing(String),
    #[error("Edit: {0}")]
    Edit(#[from] apex_edit::Error),
}

pub type Result<T> = std::result::Result<T, CoreError>;

/// acme's `textdoubleclick`: a click next to a bracket or quote selects
/// what it encloses; on a line end, the line; else the alphanumeric word.
pub fn double_click(t: &Text, q: usize) -> (usize, usize) {
    const LEFT: [&[char]; 3] = [&['{', '[', '(', '<', '«'], &['\n'], &['\'', '"', '`']];
    const RIGHT: [&[char]; 3] = [&['}', ']', ')', '>', '»'], &['\n'], &['\'', '"', '`']];
    let n = t.len();
    let (mut q0, mut q1) = (q.min(n), q.min(n));
    for i in 0..3 {
        let (l, r) = (LEFT[i], RIGHT[i]);
        // try matching character to left, looking right
        let c = if q0 == 0 { '\n' } else { t.char_at(q0 - 1) };
        if let Some(p) = l.iter().position(|&x| x == c) {
            let mut qq = q0;
            if click_match(t, c, r[p], 1, &mut qq) {
                q1 = qq - (c != '\n') as usize;
            }
            return (q0, q1);
        }
        // try matching character to right, looking left
        let c = if q0 == n { '\n' } else { t.char_at(q0) };
        if let Some(p) = r.iter().position(|&x| x == c) {
            let mut qq = q0;
            if click_match(t, c, l[p], -1, &mut qq) {
                q1 = q0 + (q0 < n && c == '\n') as usize;
                q0 = qq;
                if c != '\n' || qq != 0 || t.char_at(0) == '\n' {
                    q0 += 1;
                }
            }
            return (q0, q1);
        }
    }
    // try filling out word to right, then to left
    while q1 < n && acme_isalnum(t.char_at(q1)) {
        q1 += 1;
    }
    while q0 > 0 && acme_isalnum(t.char_at(q0 - 1)) {
        q0 -= 1;
    }
    (q0, q1)
}

/// acme's `isalnum` (text.c): "hard to get absolutely right"; what is
/// not a control, a space, ASCII punctuation (`_` is not), or in the
/// Latin-1 control range is taken for part of a word.
pub fn acme_isalnum(c: char) -> bool {
    if c <= ' ' {
        return false;
    }
    if ('\u{7f}'..='\u{a0}').contains(&c) {
        return false;
    }
    !"!\"#$%&'()*+,-./:;<=>?@[\\]^`{|}~".contains(c)
}

/// acme's `textclickmatch`.
fn click_match(t: &Text, cl: char, cr: char, dir: i32, q: &mut usize) -> bool {
    let n = t.len();
    let mut nest = 1;
    loop {
        let c;
        if dir > 0 {
            if *q == n {
                break;
            }
            c = t.char_at(*q);
            *q += 1;
        } else {
            if *q == 0 {
                break;
            }
            *q -= 1;
            c = t.char_at(*q);
        }
        if c == cr {
            nest -= 1;
            if nest == 0 {
                return true;
            }
        } else if c == cl {
            nest += 1;
        }
    }
    cl == '\n' && nest == 1
}

/// acme's three erasing keys.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Erase {
    /// ^H, Backspace
    Char,
    /// ^U: to the start of the line
    Line,
    /// ^W: the word before the cursor
    Word,
}

/// What running a command amounted to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Executed {
    /// Ran here; the exec entry has its Done status.
    Done(Seq),
    /// Recorded for another handler (the server, a tool); pending.
    Deferred(Seq),
    /// Ran here and failed; the status entry carries the reason.
    Failed(Seq, String),
    /// `Exit`: the client should quit after flushing.
    Quit(Seq),
}

/// The result of running an Edit program as leader.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EditRun {
    pub output: String,
    pub intents: Vec<Intent>,
    pub warnings: Vec<String>,
}

pub struct Node {
    pub state: State,
    pub attachment: AttachmentId,
    /// Leases this node believes it holds, from the metalog.
    epochs: BTreeMap<Shard, Epoch>,
    next_id: u64,
    next_group: u64,
    /// The view being typed into and its undo group, so consecutive
    /// keystrokes undo together.
    typing: Option<(ViewId, GroupId)>,
    /// The most recently selected text (acme's `seltext`).
    pub seltext: Option<ViewId>,
    /// Positions for the client to bring on screen (`take_shows`): the
    /// start of what `errors` appended, a tool's `Show`.
    pub shows: Vec<(ViewId, usize)>,
    /// Places to go (`Goto`, `Back`, `Fwd`), for the client (or a headless
    /// leader) to open and select (`take_gotos`).
    pub gotos: Vec<Loc>,
    /// Looks in pages (a web window, a preview) and terminals: the text to
    /// find, and backwards or not, for the client to find in what it shows
    /// -- a page's view, which only it has, or a terminal's history, which
    /// only the host has (`take_client_finds`).
    pub client_finds: Vec<(WindowId, String, bool)>,
    /// Places in other sessions to go to (a `Goto` or `Switch` naming
    /// one): a UI switches sessions for them (`take_switches`).
    pub switches: Vec<Loc>,
    /// `Exit` was executed (by anyone: a tag, `apex exec`): the client
    /// showing this replica should close its window.
    pub quit_requested: bool,
    /// Windows that were warned once about Del on a dirty buffer.
    warned: BTreeMap<FaceRef, Version>,
    edit: EditLang,
    /// What acme's tiling needs to know about text on screen; the client
    /// supplies its measurements, a headless leader the defaults.
    pub tiling: Box<dyn tiling::Info + Send + Sync>,
    /// Where acme would move the mouse after the last layout change; the
    /// client takes it.
    pub warp: Option<Warp>,
    /// acme's `activecol`: where `New` puts its window.
    pub activecol: Option<ColumnId>,
}

/// The page a place in a file shown as itself is on: `name:12` is page
/// 12 of a PDF, as a line is of text (1-based).
pub fn page_of(pos: &Pos) -> Option<u32> {
    match pos {
        Pos::Line(n) if *n > 0 => Some(*n as u32),
        Pos::LineCol(l, _) => Some(*l as u32 + 1),
        Pos::Addr(a) => a.trim().parse::<u32>().ok().filter(|n| *n > 0),
        _ => None,
    }
}

fn count(s: &str) -> usize {
    s.chars().count()
}

/// A lens a window has (`Node::window_lenses`): its name, the verb
/// that puts it on (none for a face no rule offers), and the face it
/// is while it is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LensOf {
    pub name: String,
    pub verb: Option<String>,
    pub on: Option<FaceRef>,
}

impl Node {
    pub fn new(attachment: AttachmentId) -> Node {
        Node {
            state: State::new(),
            attachment,
            epochs: BTreeMap::new(),
            next_id: 1,
            next_group: 1,
            typing: None,
            seltext: None,
            shows: Vec::new(),
            gotos: Vec::new(),
            client_finds: Vec::new(),
            switches: Vec::new(),
            quit_requested: false,
            warned: BTreeMap::new(),
            edit: EditLang::new(),
            tiling: Box::new(tiling::Headless::default()),
            warp: None,
            activecol: None,
        }
    }

    /// Append the whole tiling as it now stands in `l`.
    pub(crate) fn arrange(&mut self, log: &mut Log, l: &Layout) -> Result<()> {
        self.append(log, Shard::Layout, Op::Layout(LayoutOp::Arrange { r: l.r, cols: l.cols.clone(), full: l.full, stash: l.stash.clone() }))?;
        Ok(())
    }

    fn place_of(&self, w: WindowId) -> Result<(usize, usize)> {
        self.state.layout.place_of(w).ok_or_else(|| CoreError::Missing(format!("window {w} is not placed")))
    }

    fn column_index(&self, col: ColumnId) -> Result<usize> {
        self.state.layout.column_index(col).ok_or_else(|| CoreError::Missing(format!("column {col}")))
    }

    /// Ids are unique per attachment without coordination.
    pub(crate) fn alloc(&mut self) -> u64 {
        let id = (self.attachment.0 << 40) | self.next_id;
        self.next_id += 1;
        id
    }

    fn new_group(&mut self) -> GroupId {
        let g = GroupId((self.attachment.0 << 40) | self.next_group);
        self.next_group += 1;
        g
    }

    pub fn leads(&self, shard: Shard) -> bool {
        self.epochs.contains_key(&shard)
    }

    // ---- replication --------------------------------------------------------

    /// Apply everything in `log` this node has not seen, metalog first.
    pub fn catch_up(&mut self, log: &Log) -> Result<()> {
        self.catch_up_shard(log, Shard::Meta)?;
        let shards: Vec<Shard> = log.shards().collect();
        for shard in shards {
            if shard != Shard::Meta {
                self.catch_up_shard(log, shard)?;
            }
        }
        self.refresh_leases(log);
        Ok(())
    }

    fn catch_up_shard(&mut self, log: &Log, shard: Shard) -> Result<()> {
        let after = self.state.applied(shard);
        for e in log.since(shard, after) {
            self.state.apply(shard, e)?;
        }
        Ok(())
    }

    /// The log store is the fencing authority (a mirror knows the leases
    /// the server will honour), so leases come from it, not from state.
    fn refresh_leases(&mut self, log: &Log) {
        self.epochs = log.held_by(self.attachment);
    }

    /// Append as leader and apply.
    pub fn append(&mut self, log: &mut Log, shard: Shard, op: Op) -> Result<(Seq, Applied)> {
        let epoch = *self.epochs.get(&shard).ok_or(CoreError::NotLeader(shard))?;
        let e = log.append(shard, self.attachment, epoch, op)?;
        let a = self.state.apply(shard, &e)?;
        Ok((e.seq, a))
    }

    /// Create a shard (pinned ones stay with the server; others come to this
    /// node at epoch 1).
    pub fn create_shard(&mut self, log: &mut Log, shard: Shard) -> Result<()> {
        self.catch_up(log)?;
        for e in log.create_shard(shard, self.attachment)? {
            self.state.apply(Shard::Meta, &e)?;
        }
        if log.is_mirror() {
            // the server's metalog entries arrive later; meanwhile the state
            // must know the shard exists so entries for it apply
            self.state.meta.shards.insert(shard);
        }
        self.refresh_leases(log);
        Ok(())
    }

    pub fn delete_shard(&mut self, log: &mut Log, shard: Shard) -> Result<()> {
        self.catch_up(log)?;
        if let Some(e) = log.delete_shard(shard)? {
            self.state.apply(Shard::Meta, &e)?;
        } else {
            // a mirror: drop the shard's state now; the metalog entry follows
            let fake = Entry { seq: 0, attachment: SERVER, epoch: 0, op: Op::Meta(MetaOp::ShardDel { shard }) };
            let _ = self.state.apply_unsequenced(&fake);
        }
        self.refresh_leases(log);
        Ok(())
    }

    /// Take the lease of a shard the server holds (or that was released).
    pub fn take_lease(&mut self, log: &mut Log, shard: Shard) -> Result<()> {
        self.catch_up(log)?;
        let e = log.grant(shard, self.attachment)?;
        self.state.apply(Shard::Meta, &e)?;
        self.refresh_leases(log);
        Ok(())
    }

    /// Flush and hand the lease back (cooperative transfer).
    pub fn release_lease(&mut self, log: &mut Log, shard: Shard) -> Result<()> {
        self.catch_up(log)?;
        let e = log.release(shard, self.attachment, log.last_seq(shard))?;
        self.state.apply(Shard::Meta, &e)?;
        self.refresh_leases(log);
        Ok(())
    }

    // ---- buffers, windows, columns -------------------------------------------

    /// A file's buffer (or a tag's, a column's: no file, no matter).
    pub fn create_buffer(&mut self, log: &mut Log, name: &str, text: impl Into<Text>, disk_hash: Option<String>) -> Result<BufferId> {
        self.create_buffer_as(log, name, text, disk_hash, WinKind::File, false)
    }

    /// A buffer of the kind given, scratch or not.
    pub fn create_buffer_as(&mut self, log: &mut Log, name: &str, text: impl Into<Text>, disk_hash: Option<String>, kind: WinKind, scratch: bool) -> Result<BufferId> {
        let id = BufferId(self.alloc());
        self.create_shard(log, Shard::Buffer(id))?;
        self.append(log, Shard::Buffer(id), Op::Buffer(BufferOp::Create { name: name.into(), text: text.into(), disk_hash, kind, scratch, bytes: None }))?;
        Ok(id)
    }

    /// A buffer of file `name`, which is not text: its `bytes`, as they
    /// are on disk.
    pub fn create_bytes_buffer(&mut self, log: &mut Log, name: &str, bytes: crate::buffer::Bytes) -> Result<BufferId> {
        let id = BufferId(self.alloc());
        self.create_shard(log, Shard::Buffer(id))?;
        let disk_hash = Some(bytes.id.clone());
        self.append(log, Shard::Buffer(id), Op::Buffer(BufferOp::Create { name: name.into(), text: Text::default(), disk_hash, kind: WinKind::File, scratch: false, bytes: Some(bytes) }))?;
        Ok(id)
    }

    /// Buffer `buffer`'s bytes now `bytes`: a step of its own.
    pub fn set_bytes(&mut self, log: &mut Log, buffer: BufferId, bytes: crate::buffer::Bytes) -> Result<()> {
        let version = self.state.buffer(buffer)?.version;
        let group = self.new_group();
        self.append(log, Shard::Buffer(buffer), Op::Buffer(BufferOp::Bytes { version, bytes, group })).map(|_| ())
    }

    /// Buffer `buffer`'s bytes now `bytes`, as its file changed on disk:
    /// nothing to undo (`Buffer::follow`).
    pub fn follow_bytes(&mut self, log: &mut Log, buffer: BufferId, bytes: crate::buffer::Bytes) -> Result<()> {
        let version = self.state.buffer(buffer)?.version;
        let group = self.new_group();
        self.append(log, Shard::Buffer(buffer), Op::Buffer(BufferOp::Follow { version, bytes, group })).map(|_| ())
    }

    /// `change` made on `buffer`'s bytes (`Buffer::made`): a step of
    /// its own, there at once.
    pub fn make(&mut self, log: &mut Log, buffer: BufferId, change: crate::buffer::Made) -> Result<()> {
        let version = self.state.buffer(buffer)?.version;
        let group = self.new_group();
        self.append(log, Shard::Buffer(buffer), Op::Buffer(BufferOp::Made { version, change, group })).map(|_| ())
    }

    /// `buffer`'s bytes with the changes made on them, as a client
    /// made them and the host now holds them: version `bytes`, with
    /// nothing more made on it. No step of its own, where it follows a
    /// change: Undo takes it and that change back together.
    pub fn bake(&mut self, log: &mut Log, buffer: BufferId, bytes: crate::buffer::Bytes) -> Result<()> {
        let b = self.state.buffer(buffer)?;
        let version = b.version;
        let group = match b.bake_group() {
            Some(g) => g,
            None => self.new_group(),
        };
        self.append(log, Shard::Buffer(buffer), Op::Buffer(BufferOp::Bytes { version, bytes, group })).map(|_| ())
    }

    /// Whether body `at` shows a file's bytes (`Buffer::bytes`): drawn
    /// as what they are -- a PDF, an image -- by the client.
    pub fn is_bytes(&self, at: impl Into<FaceRef>) -> bool {
        let at = at.into();
        match self.pane(at).map(|w| w.body) {
            Some(Body::Text(b)) => self.state.buffer(b).is_ok_and(|b| b.bytes.is_some()),
            _ => false,
        }
    }

    /// Whether body `at` is a picture drawn of its text: an SVG file's
    /// own window (DESIGN.md "Files shown as themselves"). Its text is a
    /// text's -- dirty, undone, Put, Got -- and is written in another
    /// view of it, its `%source` lens; here it is read only.
    pub fn is_picture(&self, at: impl Into<FaceRef>) -> bool {
        let at = at.into();
        at.face.is_none()
            && match self.pane(at).map(|w| w.body) {
                Some(Body::Text(b)) => self.state.buffer(b).is_ok_and(|b| b.bytes.is_none() && b.kind == WinKind::File && b.name.to_ascii_lowercase().ends_with(".svg")),
                _ => false,
            }
    }

    /// The bytes body `at` shows, if it shows a file's bytes.
    pub fn bytes_of(&self, at: impl Into<FaceRef>) -> Option<&crate::buffer::Bytes> {
        let at = at.into();
        match self.pane(at)?.body {
            Body::Text(b) => self.state.buffer(b).ok()?.bytes.as_ref(),
            _ => None,
        }
    }

    /// The words a tag made now begins with: the session's setting
    /// (`TAG_TOP`, `TAG_COLUMN`, `TAG_WINDOW`), else apex's own. A tag
    /// that is there keeps its text; it is the user's.
    pub fn tag_words(&self, key: &str) -> String {
        tag_text(key, self.state.meta.setting(crate::ids::SERVER, key))
    }

    /// Set up a fresh session's layout: the top row and one column. The
    /// row's rectangle is a guess until a client resizes it.
    /// The session laid out as acme starts: the top row and two columns
    /// (acme's `-c` defaults to 2). Returns the last column, where acme
    /// puts the files it was started with.
    pub fn init_session(&mut self, log: &mut Log) -> Result<ColumnId> {
        let top = self.create_buffer(log, "", &self.tag_words(TAG_TOP), None)?;
        self.append(log, Shard::Buffer(top), Op::Buffer(BufferOp::ViewAdd { view: ViewId::Top }))?;
        self.create_shard(log, Shard::Layout)?;
        self.append(log, Shard::Layout, Op::Layout(LayoutOp::Init { top, r: Rect::new(0, 0, 1100, 700) }))?;
        self.new_column(log, None)?;
        self.new_column(log, None)
    }

    /// A column at `x` (acme's `rowadd`), or with no `x`, taking 40% of
    /// the last column.
    pub fn new_column(&mut self, log: &mut Log, x: Option<i32>) -> Result<ColumnId> {
        let id = ColumnId(self.alloc());
        let tag = self.create_buffer(log, "", &self.tag_words(TAG_COLUMN), None)?;
        self.append(log, Shard::Buffer(tag), Op::Buffer(BufferOp::ViewAdd { view: ViewId::ColTag(id) }))?;
        let mut l = self.state.layout.clone();
        if tiling::rowadd(&mut l, tiling::AddingCol::New { id, tag }, x, &*self.tiling).is_none() {
            self.delete_shard(log, Shard::Buffer(tag))?;
            return Err(CoreError::Missing("no room for a column".into()));
        }
        self.arrange(log, &l)?;
        Ok(id)
    }

    pub fn delete_column(&mut self, log: &mut Log, col: ColumnId) -> Result<()> {
        let ci = self.column_index(col)?;
        let c = &self.state.layout.cols[ci];
        if !c.wins.is_empty() {
            return Err(CoreError::Missing("column not empty".into()));
        }
        let tag = c.tag;
        let mut l = self.state.layout.clone();
        tiling::rowclose(&mut l, ci, &*self.tiling);
        self.arrange(log, &l)?;
        if self.activecol == Some(col) {
            self.activecol = None;
        }
        self.delete_shard(log, Shard::Buffer(tag))
    }

    /// A window on a new buffer, in `col`, splitting the last window: a
    /// file's, at `name`.
    pub fn new_window(&mut self, log: &mut Log, col: ColumnId, name: &str, text: &str) -> Result<WindowId> {
        self.new_window_as(log, col, name, text, &Spec::default())
    }

    /// A window on a new buffer at `name`, as `spec` says it is.
    pub fn new_window_as(&mut self, log: &mut Log, col: ColumnId, name: &str, text: &str, spec: &Spec) -> Result<WindowId> {
        let body = self.create_buffer_as(log, name, text, None, spec.kind, spec.scratch)?;
        let diagnostic = spec.diagnostic || spec.kind == WinKind::Errors;
        self.open_window_as(log, col, Body::Text(body), String::new(), spec.label.clone(), None, diagnostic)
    }

    /// A window on an existing buffer in `col`, at `y` if given, else
    /// splitting the last window (acme's `coladd`).
    pub fn open_window(&mut self, log: &mut Log, col: ColumnId, body: BufferId) -> Result<WindowId> {
        self.open_window_at(log, col, body, None)
    }

    pub fn open_window_at(&mut self, log: &mut Log, col: ColumnId, body: BufferId, y: Option<i32>) -> Result<WindowId> {
        self.open_window_as(log, col, Body::Text(body), String::new(), None, y, false)
    }

    /// A window of any body: its tag (the user's words: `WIN_TAG`), its
    /// log, its views, its place in `col` (at `y`, or splitting the last
    /// window). `path` and `label` for a window with no text of its own.
    /// A `diagnostic` one is made in the stash instead (`place`).
    fn open_window_as(&mut self, log: &mut Log, col: ColumnId, body: Body, path: String, label: Option<String>, y: Option<i32>, diagnostic: bool) -> Result<WindowId> {
        self.open_window_via(log, col, body, path, label, y, diagnostic, Via::Host, String::new())
    }

    /// `open_window_as`, a page's how and base given.
    #[allow(clippy::too_many_arguments)]
    fn open_window_via(&mut self, log: &mut Log, col: ColumnId, body: Body, path: String, label: Option<String>, y: Option<i32>, diagnostic: bool, via: Via, base: String) -> Result<WindowId> {
        let id = self.make_window_shards(log, body, path, label, diagnostic, via, base)?;
        self.place(log, col, id, y)?;
        Ok(id)
    }

    /// A window's log, its tag and its views -- not yet anywhere in the
    /// tiling.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn make_window_shards(&mut self, log: &mut Log, body: Body, path: String, label: Option<String>, diagnostic: bool, via: Via, base: String) -> Result<WindowId> {
        let id = WindowId(self.alloc());
        let tag = self.create_buffer(log, "", &self.tag_words(TAG_WINDOW), None)?;
        self.create_shard(log, Shard::Window(id))?;
        self.append(log, Shard::Window(id), Op::Window(WindowOp::Create { tag, body, path, label, via, base }))?;
        if diagnostic {
            self.append(log, Shard::Window(id), Op::Window(WindowOp::diagnostic(true)))?;
        }
        self.append(log, Shard::Buffer(tag), Op::Buffer(BufferOp::ViewAdd { view: ViewId::Tag(id) }))?;
        if let Body::Text(b) | Body::Page(Source::Buffer(b)) = body {
            self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::ViewAdd { view: ViewId::Body(id) }))?;
        }
        Ok(id)
    }

    // ---- faces --------------------------------------------------------------

    /// The body window `w` shows: its top face, else its own
    /// (`state::Window::shown`). A window that is not there reads as its
    /// own body, which every reader then finds missing.
    pub fn shown(&self, w: WindowId) -> FaceRef {
        self.state.window(w).map_or(FaceRef::body(w), |x| x.shown())
    }

    /// The body under `at` in its window: what shows when `at` is taken
    /// away. None for a window's own body.
    pub fn under(&self, at: FaceRef) -> Option<FaceRef> {
        self.state.window(at.window).ok()?.under(at.face)
    }

    /// The pane of a body, when the body is there.
    pub fn pane(&self, at: impl Into<FaceRef>) -> Option<&Pane> {
        self.state.pane(at.into()).ok()
    }

    /// A face, when `at` is one that is there.
    pub fn face(&self, at: FaceRef) -> Option<&Face> {
        self.state.window(at.window).ok()?.face(at.face?)
    }

    /// The view of what window `w` shows, and of its input strip when
    /// what shows has one.
    pub fn body_view(&self, w: WindowId) -> ViewId {
        self.shown(w).view()
    }
    pub fn input_view(&self, w: WindowId) -> Option<ViewId> {
        let at = self.shown(w);
        self.pane(at)?.input.map(|_| at.input())
    }

    /// Where a word run in window `w` is run: in the body it shows.
    pub fn ctx_of(&self, w: WindowId) -> ExecCtx {
        self.shown(w).ctx()
    }

    /// An op on a body's pane: the window's own, or wrapped for a face
    /// (`WindowOp::In`).
    fn append_pane(&mut self, log: &mut Log, at: FaceRef, op: WindowOp) -> Result<()> {
        let op = match at.face {
            Some(face) => WindowOp::In { face, op: Box::new(op) },
            None => op,
        };
        self.append(log, Shard::Window(at.window), Op::Window(op))?;
        Ok(())
    }

    /// A face on window `w`, put on by `by` (`state::Face`): a body
    /// called `name` over whatever the window shows, and showing now --
    /// `apex editor` from a terminal, the file where the terminal was,
    /// the terminal again when it goes. A name that is no face's
    /// (`names::is_face`) leaves it unnamed, which reads as `lens`.
    #[allow(clippy::too_many_arguments)]
    pub fn put_face(&mut self, log: &mut Log, w: WindowId, name: &str, body: Body, path: String, label: Option<String>, via: Via, dir: String, by: AttachmentId) -> Result<FaceRef> {
        let win = self.state.window(w)?;
        if self.state.layout.place_of(w).is_none() && !self.state.layout.is_stashed(w) {
            return Err(CoreError::Missing(format!("window {w} is not placed")));
        }
        let id = FaceId(win.faces_made + 1);
        let name = if crate::names::is_face(name) { name.to_string() } else { String::new() };
        let tag = self.create_buffer(log, "", &self.tag_words(TAG_WINDOW), None)?;
        self.append(log, Shard::Window(w), Op::Window(WindowOp::Face { id, name, by, tag, body, path, label, via, base: dir }))?;
        self.append(log, Shard::Buffer(tag), Op::Buffer(BufferOp::ViewAdd { view: ViewId::Tag(w) }))?;
        if let Body::Text(b) | Body::Page(Source::Buffer(b)) = body {
            self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::ViewAdd { view: ViewId::Face(w, id) }))?;
        }
        // another tag, another strip: the window fitted to what it shows
        // (and the mouse stays where it is: a lens is the same window
        // seen another way, not a new one to be taken to)
        let _ = self.refit_window(log, w);
        Ok(FaceRef::of(w, id))
    }

    /// A face on `w` that is a view of text `body`.
    pub fn face_text(&mut self, log: &mut Log, w: WindowId, name: &str, body: BufferId, by: AttachmentId) -> Result<FaceRef> {
        self.put_face(log, w, name, Body::Text(body), String::new(), None, Via::Host, String::new(), by)
    }

    /// A page that is a face on `w` (as `open_page` makes a page in a
    /// column).
    pub fn face_page(&mut self, log: &mut Log, w: WindowId, name: &str, page: NewPage, by: AttachmentId) -> Result<FaceRef> {
        let NewPage { content, via, base: dir, label } = page;
        match content {
            NewContent::Html { name: file, text } => {
                let dir = if dir.is_empty() { base_of(&file) } else { dir };
                let body = self.create_buffer_as(log, &file, &text, None, WinKind::Page, true)?;
                self.put_face(log, w, name, Body::Page(Source::Buffer(body)), String::new(), label, via, dir, by)
            }
            NewContent::Url(url) => self.put_face(log, w, name, Body::Page(Source::Url), url, label, via, dir, by),
        }
    }

    /// Face `at` taken away, and those put on over it with it, the top
    /// first: what was under it shows. Each one's strip, its tag's
    /// words and its views go, and its body's buffer with its last view.
    /// (The pointer is left be: onto the Del of what comes back -- a
    /// terminal -- a second click would close that too.)
    pub fn take_face(&mut self, log: &mut Log, at: FaceRef) -> Result<()> {
        let w = at.window;
        let win = self.state.window(w)?;
        let Some(i) = win.faces.iter().position(|f| Some(f.id) == at.face) else {
            return Err(CoreError::Missing(format!("window {w} has no such face")));
        };
        let going: Vec<Face> = win.faces[i..].iter().rev().cloned().collect();
        for f in &going {
            let x = FaceRef::of(w, f.id);
            if f.input.is_some() {
                self.set_input(log, x, None)?;
            }
            self.append(log, Shard::Buffer(f.tag), Op::Buffer(BufferOp::ViewDel { view: ViewId::Tag(w) }))?;
            if let Some(b) = f.body_buffer() {
                self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::ViewDel { view: x.view() }))?;
            }
        }
        self.append(log, Shard::Window(w), Op::Window(WindowOp::Unface { face: going.last().expect("at least the one").id }))?;
        for f in &going {
            self.delete_shard(log, Shard::Buffer(f.tag))?;
            if let Some(b) = f.body_buffer() {
                if self.state.buffer(b).map(|b| b.views.is_empty()).unwrap_or(false) {
                    self.delete_shard(log, Shard::Buffer(b))?;
                }
            }
            self.warned.remove(&FaceRef::of(w, f.id));
        }
        if self.seltext.is_some_and(|v| v.window() == Some(w) && v.face().is_some_and(|x| going.iter().any(|f| Some(f.id) == x.face))) {
            self.seltext = None;
        }
        let _ = self.refit_window(log, w);
        Ok(())
    }

    /// The faces `by` put on, gone with it, and those over each with it.
    /// One that would take text that is nowhere else and not put stays,
    /// the session's now (`SERVER`'s), for the user to Put or Del.
    pub fn drop_faces_of(&mut self, log: &mut Log, by: AttachmentId) -> Result<()> {
        loop {
            let found = self.state.windows.values().find_map(|w| w.faces.iter().position(|f| f.by == by).map(|i| (w.id, i)));
            let Some((w, i)) = found else { return Ok(()) };
            let faces: Vec<FaceId> = self.state.window(w)?.faces[i..].iter().map(|f| f.id).collect();
            if faces.iter().any(|f| self.lone_dirty(FaceRef::of(w, *f))) {
                self.append(log, Shard::Window(w), Op::Window(WindowOp::FaceBy { face: faces[0], by: SERVER }))?;
                continue;
            }
            self.take_face(log, FaceRef::of(w, faces[0]))?;
        }
    }

    /// Does body `at` hold the only view of text not yet put?
    fn lone_dirty(&self, at: FaceRef) -> bool {
        let Some(b) = self.pane(at).and_then(|p| p.body_buffer()) else { return false };
        self.state.buffer(b).is_ok_and(|b| !b.name.is_empty() && !b.scratch && b.dirty() && b.views.len() <= 1)
    }

    /// acme's `makenewwindow`: a window on `body` in the active column
    /// (else the column of `from`, else `fallback`), where the biggest
    /// empty space or the biggest window is.
    pub fn make_window(&mut self, log: &mut Log, from: Option<WindowId>, fallback: ColumnId, body: BufferId) -> Result<WindowId> {
        let col = self
            .activecol
            .filter(|c| self.state.layout.column(*c).is_some())
            .or_else(|| self.seltext.and_then(|v| v.window()).and_then(|w| self.state.layout.column_of(w)))
            .or_else(|| from.and_then(|w| self.state.layout.column_of(w)))
            .unwrap_or(fallback);
        self.activecol = Some(col);
        let ci = self.column_index(col)?;
        // a column with a window grown to the whole of it gives the
        // others back first, so the new one lands among them
        if self.state.layout.cols[ci].full.is_some() {
            let mut l = self.state.layout.clone();
            tiling::unfull(&mut l, ci, &*self.tiling);
            self.arrange(log, &l)?;
        }
        let y = tiling::newwindow_y(&self.state.layout, ci, from, &*self.tiling);
        let w = self.open_window_at(log, col, body, y)?;
        // if(w->body.fr.maxlines < 2) colgrow(w->col, w, 1)
        let few = self.state.layout.slot(w).is_some_and(|s| s.fr_maxlines(self.tiling.body_font_height(w).max(1)) < 2);
        if few && from.is_some() {
            self.grow_window(log, w, 1)?;
            self.warp = Some(Warp::NewWindow(w));
        }
        Ok(w)
    }

    /// A window whose body is a terminal (the term shard exists already),
    /// in directory `dir`, its label (a title, its command) beside it.
    pub fn open_term_window(&mut self, log: &mut Log, col: ColumnId, dir: &str, label: Option<String>, term: TermId) -> Result<WindowId> {
        self.open_window_as(log, col, Body::Term(term), dir.to_string(), label, None, false)
    }

    /// A page in `col` (ARCHITECTURE.md §5): its document a buffer of
    /// HTML (named as the file it shows: a preview's, a diff's; scratch)
    /// or at an address (the window's path, as a terminal's is its
    /// directory); fetching `via` the host, the client or a tool, its
    /// relative addresses from `base` (for a buffer, its name's folder
    /// when none is given); `label` beside its name.
    pub fn open_page(&mut self, log: &mut Log, col: ColumnId, page: NewPage) -> Result<WindowId> {
        let NewPage { content, via, base, label } = page;
        match content {
            NewContent::Html { name, text } => {
                let base = if base.is_empty() { base_of(&name) } else { base };
                let body = self.create_buffer_as(log, &name, &text, None, WinKind::Page, true)?;
                self.open_window_via(log, col, Body::Page(Source::Buffer(body)), String::new(), label, None, false, via, base)
            }
            NewContent::Url(url) => self.open_window_via(log, col, Body::Page(Source::Url), url, label, None, false, via, base),
        }
    }

    /// A page at `url` in `col`, fetched through the host.
    pub fn open_web_window(&mut self, log: &mut Log, col: ColumnId, url: &str) -> Result<WindowId> {
        self.open_page(log, col, NewPage { content: NewContent::Url(url.to_string()), via: Via::Host, base: String::new(), label: None })
    }

    /// A page whose document is a buffer of HTML named `path` (a
    /// preview of that file, a diff), fetching through the host.
    pub fn open_html_window(&mut self, log: &mut Log, col: ColumnId, path: &str, text: &str, label: Option<String>) -> Result<WindowId> {
        self.open_page(log, col, NewPage { content: NewContent::Html { name: path.to_string(), text: text.to_string() }, via: Via::Host, base: String::new(), label })
    }

    /// What window `w` shows is a page at an address (a web page).
    pub fn is_url_page(&self, w: WindowId) -> bool {
        self.state.window(w).is_ok_and(|x| x.showing().body == Body::Page(Source::Url))
    }

    /// What window `w` shows is a page whose document is a buffer (a
    /// preview, a diff).
    pub fn is_buffer_page(&self, w: WindowId) -> bool {
        self.state.window(w).is_ok_and(|x| matches!(x.showing().body, Body::Page(Source::Buffer(_))))
    }

    /// Page `w` loaded again: every client showing it fetches anew.
    pub fn reload_page(&mut self, log: &mut Log, w: impl Into<FaceRef>) -> Result<()> {
        let w = w.into();
        // (a page, or a file drawn as itself: read again)
        if !self.state.pane(w)?.is_page() && !self.is_bytes(w) {
            return Err(CoreError::Missing(format!("window {w}: not a page")));
        }
        self.append_pane(log, w, WindowOp::Reload)
    }

    /// Buffer page `w` scrolled to `scroll` (a preview following its
    /// file's caret); an address's page scrolls on the client, but to
    /// an entry of its outline (`Scroll::Outline`), which any page is
    /// gone to by.
    pub fn scroll_page(&mut self, log: &mut Log, w: impl Into<FaceRef>, scroll: Option<Scroll>) -> Result<()> {
        let w = w.into();
        let win = self.state.pane(w)?;
        let entry = matches!(scroll, Some(Scroll::Outline(_))) && win.is_page();
        // (a file shown as itself goes to a page, `Line`, or an entry of
        // its outline)
        let media = self.is_bytes(w);
        if !matches!(win.body, Body::Page(Source::Buffer(_))) && !entry && !media {
            return Err(CoreError::Missing(format!("window {w}: not a buffer page")));
        }
        // a scroll asked for is gone to however often it is asked for (a
        // conversation's end once a prompt is sent, though it was there
        // before the user scrolled up); none, once
        if win.scroll != scroll || scroll.is_some() {
            self.append_pane(log, w, WindowOp::PageScroll { scroll })?;
        }
        Ok(())
    }

    /// Where window `w` is, set: a text window's buffer renamed (acme's
    /// wincommit, and Put's rename), a terminal's directory or a page's
    /// address changed.
    pub fn set_window_path(&mut self, log: &mut Log, w: impl Into<FaceRef>, path: &str) -> Result<()> {
        let w = w.into();
        let win = self.state.pane(w)?;
        let win_path_empty = win.path.is_empty();
        match win.body_buffer() {
            // text of no name yet, given a directory: where it lives
            Some(_) if self.unnamed_of(w) && (path.is_empty() || path.ends_with('/')) => {
                if win.path != path {
                    self.append_pane(log, w, WindowOp::Path { path: path.to_string() })?;
                }
            }
            Some(b) => {
                let was = &self.state.buffer(b)?.name;
                if was != path {
                    let named = !was.is_empty();
                    // ... and given a name: that is what it is called
                    // now, and where it is -- its label and its place
                    // have become the file's
                    if self.unnamed_of(w) {
                        self.set_window_label(log, w, None)?;
                        if !win_path_empty {
                            self.append_pane(log, w, WindowOp::Path { path: String::new() })?;
                        }
                    }
                    self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::Rename { name: path.to_string() }))?;
                    // acme's wincommit: a file under its new name is not
                    // yet on disk, so Put shows (a Put to a new name
                    // cleans it straight after); a window first given a
                    // name (`apex new NAME`) has no file to differ from
                    // and stays clean, as acme's New NAME does
                    if named {
                        self.mark(log, w.view())?;
                    }
                }
            }
            None => {
                if win.path != path {
                    self.append_pane(log, w, WindowOp::Path { path: path.to_string() })?;
                }
            }
        }
        Ok(())
    }

    /// Window `w`'s label, set (none, empty).
    pub fn set_window_label(&mut self, log: &mut Log, w: impl Into<FaceRef>, label: Option<&str>) -> Result<()> {
        let w = w.into();
        let label = label.map(str::trim).filter(|l| !l.is_empty()).map(str::to_string);
        if self.state.pane(w)?.label() != label.as_deref() {
            self.append_pane(log, w, WindowOp::label(label))?;
        }
        Ok(())
    }

    /// What body `w` says of its work, set (none: it says nothing). The
    /// same state, kind and message as it stands keeps the time it was
    /// first said: only its progress has moved.
    pub fn set_window_status(&mut self, log: &mut Log, w: impl Into<FaceRef>, status: Option<crate::state::WindowStatus>) -> Result<()> {
        let w = w.into();
        self.state.pane(w)?;
        let was = self.status_of(w);
        let status = status.map(|mut s| {
            s.msg = s.msg.map(|m| m.trim().to_string()).filter(|m| !m.is_empty());
            if let Some(o) = was.as_ref().filter(|o| (o.state, o.kind, &o.msg) == (s.state, s.kind, &s.msg)) {
                s.since = o.since;
            }
            s
        });
        if status != was || self.state.pane(w)?.status != status {
            self.append_pane(log, w, WindowOp::ProgramStatus { status })?;
        }
        Ok(())
    }

    /// A page at an address went somewhere: its path follows it.
    pub fn web_navigate(&mut self, log: &mut Log, w: impl Into<FaceRef>, url: &str) -> Result<()> {
        let w = w.into();
        let win = self.state.pane(w)?;
        if win.body != Body::Page(Source::Url) {
            return Err(CoreError::Missing(format!("window {w}: not a page at an address")));
        }
        let from = self.path_of(w);
        if from == url {
            return Ok(());
        }
        // (its history is its tool's: the session's back stack is for
        // places in its files, not a page's every link)
        self.append_pane(log, w, WindowOp::Path { path: url.to_string() })
    }

    /// Put a (new) window into a column (acme's `coladd`) and record the
    /// mouse warp acme makes: near the layout box, in the body.
    pub(crate) fn place(&mut self, log: &mut Log, col: ColumnId, w: WindowId, y: Option<i32>) -> Result<()> {
        // a column hidden behind one grown to the whole row: the window
        // goes where it can be seen, at no height meant for another column
        let (col, y) = match self.state.layout.full {
            Some(f) if f != col => (f, None),
            _ => (col, y),
        };
        // a column put away (a strip at the row's right, by B3 or B4 on
        // its box, or B2 on another's): the nearest column that shows
        // windows -- the rightmost of those, beside the strips -- has it
        // instead, rather than opening the strip
        let (col, y) = match tiling::nearest_open(&self.state.layout, self.column_index(col)?) {
            Some(ci) if self.state.layout.cols[ci].id != col => (self.state.layout.cols[ci].id, None),
            _ => (col, y),
        };
        let ci = self.column_index(col)?;
        let mut l = self.state.layout.clone();
        tiling::coladd(&mut l, ci, tiling::Adding::New(w), y, &*self.tiling);
        // a diagnostic window is made stashed: in the column, to come
        // back to, and put away in the same breath -- never laid out
        if self.window_diagnostic(w) {
            if let Some(wi) = l.cols[ci].wins.iter().position(|s| s.window == w) {
                tiling::stash(&mut l, ci, wi, &*self.tiling);
            }
            return self.arrange(log, &l);
        }
        self.arrange(log, &l)?;
        self.warp = Some(Warp::NewWindow(w));
        Ok(())
    }

    /// A window's tag changed shape (or the client measured it anew):
    /// refit it in its own space, as acme's `winsettag` does.
    pub fn refit_window(&mut self, log: &mut Log, w: WindowId) -> Result<()> {
        // a stashed one has no place to refit in until it comes back
        if self.state.layout.is_stashed(w) {
            return Ok(());
        }
        let (ci, wi) = self.place_of(w)?;
        let mut l = self.state.layout.clone();
        if l.cols[ci].full.is_some() {
            // the whole column's (or hidden, with nowhere to fit)
            tiling::colgrow(&mut l, ci, wi, -1, &*self.tiling);
            if l != self.state.layout {
                self.arrange(log, &l)?;
            }
            return Ok(());
        }
        let r = l.cols[ci].wins[wi].r;
        let mut full = r;
        full.y1 = if wi + 1 < l.cols[ci].wins.len() { l.cols[ci].wins[wi + 1].r.y0 - tiling::BORDER } else { l.cols[ci].r.y1 };
        let last = wi + 1 == l.cols[ci].wins.len();
        tiling::winresize(&mut l, ci, wi, full, last, &*self.tiling);
        if l != self.state.layout {
            self.arrange(log, &l)?;
        }
        Ok(())
    }

    /// A window the user is being taken to (a warp onto it): its column is
    /// brought out if it is a strip or hidden behind a column given the
    /// row, so they land on something they can see.
    pub fn uncover(&mut self, log: &mut Log, w: WindowId) -> Result<()> {
        let Some((ci, _)) = self.state.layout.place_of(w) else { return Ok(()) };
        let mut l = self.state.layout.clone();
        if l.cols[ci].hides(w) {
            tiling::unfull(&mut l, ci, &*self.tiling);
        }
        tiling::uncover(&mut l, ci, &*self.tiling);
        if l != self.state.layout {
            self.arrange(log, &l)?;
        }
        Ok(())
    }

    /// acme's `textshow` on a window showing no lines (squeezed to its
    /// tag, or obscured): grow it a little (`colgrow` with button 1) so
    /// what is shown can be seen. No mouse warp: that is the caller's.
    pub fn reveal(&mut self, log: &mut Log, w: WindowId) -> Result<()> {
        // a stashed window is never a dead end: whatever goes to it
        // brings it back where it was; nor is one hidden behind a window
        // grown to the whole column
        if self.state.layout.is_stashed(w) {
            return self.unstash_window(log, w);
        }
        let Some((ci, wi)) = self.state.layout.place_of(w) else { return Ok(()) };
        if self.state.layout.cols[ci].hides(w) {
            let mut l = self.state.layout.clone();
            tiling::unfull(&mut l, ci, &*self.tiling);
            self.arrange(log, &l)?;
        }
        let bf = self.tiling.body_font_height(w).max(1);
        if self.state.layout.cols[ci].wins[wi].fr_maxlines(bf) > 0 {
            return Ok(());
        }
        let mut l = self.state.layout.clone();
        tiling::colgrow(&mut l, ci, wi, 1, &*self.tiling);
        self.arrange(log, &l)
    }

    /// Window `w` notified: not left where it cannot be seen, and nothing
    /// moved more than it must be. A maximize that hides it (B3) becomes
    /// one that shows the rest as tags or strips (B2's), the maximized
    /// window or column keeping the room -- so its handle shows, in a tag
    /// behind a window grown to its column, in a strip behind a column
    /// given the row (and both, a window hidden in a column hidden so).
    /// What each had before the B3 is still what B1 on the box gives
    /// back. A stashed window stays put: its card in the stash says so.
    pub fn notice(&mut self, log: &mut Log, w: WindowId) -> Result<()> {
        let Some((ci, _)) = self.state.layout.place_of(w) else { return Ok(()) };
        let mut l = self.state.layout.clone();
        let mut moved = false;
        if let Some(fi) = l.full_index().filter(|&fi| fi != ci) {
            let id = l.cols[fi].id;
            // the row as it was (a click on the box), then B2's
            tiling::rowgrow(&mut l, fi, 1, &*self.tiling);
            if let Some(fi) = l.column_index(id) {
                tiling::rowmaximize(&mut l, fi, &*self.tiling);
            }
            moved = true;
        }
        // (the window's column found again: the row laid out anew)
        if let Some((ci, _)) = l.place_of(w).filter(|&(ci, _)| l.cols[ci].hides(w)) {
            if let Some(gi) = l.cols[ci].full.and_then(|f| l.cols[ci].wins.iter().position(|s| s.window == f.window)) {
                tiling::colmaximize(&mut l, ci, gi, &*self.tiling);
                moved = true;
            }
        }
        if moved {
            self.arrange(log, &l)?;
        }
        Ok(())
    }

    /// Window `w` folded where it stands (shift-B1 on its box): down to
    /// its tag, as `tiling::colfold` has it.
    pub fn fold_window(&mut self, log: &mut Log, w: WindowId) -> Result<()> {
        let (ci, wi) = self.place_of(w)?;
        let mut l = self.state.layout.clone();
        tiling::colfold(&mut l, ci, wi, &*self.tiling);
        if l != self.state.layout {
            self.arrange(log, &l)?;
        }
        Ok(())
    }

    /// Column `col` folded where it stands (shift-B1 on its box), a
    /// strip, as `tiling::rowfold` has it.
    pub fn fold_column(&mut self, log: &mut Log, col: ColumnId) -> Result<()> {
        let ci = self.column_index(col)?;
        let mut l = self.state.layout.clone();
        tiling::rowfold(&mut l, ci, &*self.tiling);
        if l != self.state.layout {
            self.arrange(log, &l)?;
        }
        Ok(())
    }

    /// Window `w` put in the session's stash (⌘M, `Stash`): out of its
    /// column, its space going to a neighbour.
    pub fn stash_window(&mut self, log: &mut Log, w: WindowId) -> Result<()> {
        let Some((ci, wi)) = self.state.layout.place_of(w) else { return Ok(()) };
        let mut l = self.state.layout.clone();
        tiling::stash(&mut l, ci, wi, &*self.tiling);
        self.arrange(log, &l)
    }

    /// Stashed window `w` made the latest in the stash (worked in where
    /// the stash shows it): first among its cards.
    pub fn restash_window(&mut self, log: &mut Log, w: WindowId) -> Result<()> {
        let Some(si) = self.state.layout.stashed_of(w) else { return Ok(()) };
        if si + 1 == self.state.layout.stash.len() {
            return Ok(());
        }
        let mut l = self.state.layout.clone();
        tiling::restash(&mut l, si);
        self.arrange(log, &l)
    }

    /// Stashed window `w` brought back where it was: under the window it
    /// was under in its column, or at the foot of the active column when
    /// its own is gone.
    pub fn unstash_window(&mut self, log: &mut Log, w: WindowId) -> Result<()> {
        let Some(si) = self.state.layout.stashed_of(w) else { return Ok(()) };
        let mut l = self.state.layout.clone();
        let or = self.activecol.and_then(|c| l.column_index(c)).or_else(|| l.cols.len().checked_sub(1));
        let Some(ci) = tiling::recall(&mut l, si, or, &*self.tiling) else { return Ok(()) };
        self.arrange(log, &l)?;
        self.activecol = Some(self.state.layout.cols[ci].id);
        Ok(())
    }

    /// A click on a window's layout box: button 1 grows it a bit (acme's
    /// `colgrow`) -- or, on the window 2 maximized, gives the others back
    /// their sizes -- 2 maximizes it (the others down to their tags), 3
    /// grows it to the whole column, the others hidden, and 3 again (or
    /// 1) gives them back.
    pub fn grow_window(&mut self, log: &mut Log, w: WindowId, but: i32) -> Result<()> {
        if self.state.layout.is_stashed(w) {
            return self.unstash_window(log, w);
        }
        let mut l = self.state.layout.clone();
        let (ci, wi) = self.place_of(w)?;
        match but {
            2 => tiling::colmaximize(&mut l, ci, wi, &*self.tiling),
            3 => tiling::colfull(&mut l, ci, wi, &*self.tiling),
            1 if l.cols[ci].full.is_some() => {
                tiling::unfull(&mut l, ci, &*self.tiling);
            }
            1 if tiling::is_maximized_win(&l.cols[ci], wi) => tiling::colunmaximize(&mut l, ci, &*self.tiling),
            _ => tiling::colgrow(&mut l, ci, wi, but, &*self.tiling),
        }
        self.arrange(log, &l)?;
        self.warp = Some(Warp::WinButton(w));
        Ok(())
    }

    /// acme's `coldragwin`: a window's layout box pressed with `but` at
    /// `op` and released at `p` (row coordinates).
    pub fn drag_window(&mut self, log: &mut Log, w: WindowId, but: i32, op: (i32, i32), p: (i32, i32)) -> Result<()> {
        // let go near a column's edge: a new column there, the window in it
        let (ci, wi) = self.place_of(w)?;
        if let Some((tc, side)) = tiling::split_at(&self.state.layout, ci, wi, op, p) {
            let id = ColumnId(self.alloc());
            let tag = self.create_buffer(log, "", &self.tag_words(TAG_COLUMN), None)?;
            self.append(log, Shard::Buffer(tag), Op::Buffer(BufferOp::ViewAdd { view: ViewId::ColTag(id) }))?;
            let mut l = self.state.layout.clone();
            match tiling::coldragsplit(&mut l, ci, wi, tc, side, tiling::AddingCol::New { id, tag }, &*self.tiling) {
                Some(warp) => {
                    self.arrange(log, &l)?;
                    self.activecol = Some(id);
                    self.warp = Some(warp);
                }
                None => self.delete_shard(log, Shard::Buffer(tag))?,
            }
            return Ok(());
        }
        let (l, warp) = self.dragged(w, but, op, p)?;
        if l != self.state.layout {
            self.arrange(log, &l)?;
        }
        if let Some(c) = self.state.layout.column_of(w) {
            self.activecol = Some(c);
        }
        self.warp = warp;
        Ok(())
    }

    /// The layout a drag of window `w`'s box from `op` to `p` makes, and
    /// where the mouse goes.
    fn dragged(&self, w: WindowId, but: i32, op: (i32, i32), p: (i32, i32)) -> Result<(Layout, Option<Warp>)> {
        let mut l = self.state.layout.clone();
        let (ci, wi) = self.place_of(w)?;
        // a split: the new column made with ids that are no one's, for the
        // preview (`drag_window` makes it with its own)
        if let Some((tc, side)) = tiling::split_at(&l, ci, wi, op, p) {
            let new = tiling::AddingCol::New { id: ColumnId(u64::MAX), tag: BufferId(u64::MAX) };
            if let Some(warp) = tiling::coldragsplit(&mut l, ci, wi, tc, side, new, &*self.tiling) {
                return Ok((l, Some(warp)));
            }
            l = self.state.layout.clone();
        }
        let warp = tiling::coldragwin(&mut l, ci, wi, but, op, p, &*self.tiling);
        Ok((l, warp))
    }

    /// Where window `w` would stand if its box, pressed at `op`, were let
    /// go at `p`: the drag done on a copy of the layout (Manifold's
    /// placement preview). None for what is not yet a drag.
    pub fn drag_window_preview(&self, w: WindowId, but: i32, op: (i32, i32), p: (i32, i32)) -> Option<Rect> {
        if (p.0 - op.0).abs() < 5 && (p.1 - op.1).abs() < 5 {
            return None;
        }
        let (l, _) = self.dragged(w, but, op, p).ok()?;
        l.slot(w).map(|s| s.r)
    }

    /// Where column `col` would stand if its box, pressed at `op`, were
    /// let go at `p`.
    pub fn drag_column_preview(&self, col: ColumnId, but: i32, op: (i32, i32), p: (i32, i32)) -> Option<Rect> {
        if (p.0 - op.0).abs() < 5 && (p.1 - op.1).abs() < 5 {
            return None;
        }
        let ci = self.state.layout.column_index(col)?;
        let mut l = self.state.layout.clone();
        tiling::rowdragcol(&mut l, ci, but, op, p, &*self.tiling);
        l.column(col).map(|c| c.r)
    }

    /// The line on column `col`'s left moved to `x` (the line itself
    /// dragged): only the widths change.
    pub fn move_column_edge(&mut self, log: &mut Log, col: ColumnId, x: i32) -> Result<()> {
        let ci = self.column_index(col)?;
        let mut l = self.state.layout.clone();
        tiling::rowmovecol(&mut l, ci, x, &*self.tiling);
        if l != self.state.layout {
            self.arrange(log, &l)?;
        }
        Ok(())
    }

    /// The columns made as wide as each other (a line between two
    /// clicked twice): those that are strips left the strips they are,
    /// the rest sharing what room those leave.
    pub fn even_columns(&mut self, log: &mut Log) -> Result<()> {
        let mut l = self.state.layout.clone();
        let kept = |r: Rect| tiling::is_strip(r);
        let open = l.cols.iter().filter(|c| !kept(c.r)).count() as i32;
        if open < 2 {
            return Ok(());
        }
        let room: i32 = l.cols.iter().filter(|c| !kept(c.r)).map(|c| c.r.dx()).sum();
        // where each line is to be, from the left
        let mut at = l.cols.first().map_or(0, |c| c.r.x0);
        let k = 0;
        // (a line is where the column before it ends)
        let (mut k, mut lines) = (k, vec![at]);
        for (i, c) in l.cols.iter().enumerate() {
            at += if kept(c.r) {
                c.r.dx()
            } else {
                k += 1;
                room * k / open - room * (k - 1) / open
            };
            lines.push(at);
            // (and what there is between it and the next)
            at += l.cols.get(i + 1).map_or(0, |n| n.r.x0 - c.r.x1);
        }
        lines.pop();
        // (a line is not moved past the next, so to and fro until all
        // are where they go)
        for _ in 0..3 {
            for ci in (1..lines.len()).chain((1..lines.len()).rev()) {
                tiling::rowmovecol(&mut l, ci, lines[ci], &*self.tiling);
            }
        }
        if l != self.state.layout {
            self.arrange(log, &l)?;
        }
        Ok(())
    }

    /// The windows of `w`'s column made as high as each other (a line
    /// between two clicked twice): those folded to their tags left so.
    pub fn even_windows(&mut self, log: &mut Log, w: WindowId) -> Result<()> {
        let (ci, _) = self.place_of(w)?;
        let mut l = self.state.layout.clone();
        let kept = |s: &crate::state::Slot| s.body.dy() <= 0;
        let wins = &l.cols[ci].wins;
        let open = wins.iter().filter(|s| !kept(s)).count() as i32;
        if open < 2 || l.cols[ci].full.is_some() {
            return Ok(());
        }
        let room: i32 = wins.iter().filter(|s| !kept(s)).map(|s| s.r.dy()).sum();
        let mut at = wins.first().map_or(0, |s| s.r.y0);
        let k = 0;
        let (mut k, mut lines) = (k, vec![at]);
        for (i, s) in wins.iter().enumerate() {
            at += if kept(s) {
                s.r.dy()
            } else {
                k += 1;
                room * k / open - room * (k - 1) / open
            };
            lines.push(at);
            at += wins.get(i + 1).map_or(0, |n| n.r.y0 - s.r.y1);
        }
        lines.pop();
        for _ in 0..3 {
            for wi in (1..lines.len()).chain((1..lines.len()).rev()) {
                tiling::colmovewin(&mut l, ci, wi, lines[wi], &*self.tiling);
            }
        }
        if l != self.state.layout {
            self.arrange(log, &l)?;
        }
        Ok(())
    }

    /// Where column `col` would stand with the line on its left at `x`.
    pub fn column_edge_preview(&self, col: ColumnId, x: i32) -> Option<Rect> {
        let ci = self.state.layout.column_index(col)?;
        let mut l = self.state.layout.clone();
        tiling::rowmovecol(&mut l, ci, x, &*self.tiling);
        l.column(col).map(|c| c.r)
    }

    /// The line above window `w` moved to `y` (the line itself dragged):
    /// only it and the window above change height.
    pub fn move_window_edge(&mut self, log: &mut Log, w: WindowId, y: i32) -> Result<()> {
        let (ci, wi) = self.place_of(w)?;
        let mut l = self.state.layout.clone();
        tiling::colmovewin(&mut l, ci, wi, y, &*self.tiling);
        if l != self.state.layout {
            self.arrange(log, &l)?;
        }
        Ok(())
    }

    /// Where window `w` would stand with the line above it at `y`.
    pub fn window_edge_preview(&self, w: WindowId, y: i32) -> Option<Rect> {
        let (ci, wi) = self.state.layout.place_of(w)?;
        let mut l = self.state.layout.clone();
        tiling::colmovewin(&mut l, ci, wi, y, &*self.tiling);
        l.slot(w).map(|s| s.r)
    }

    /// acme's `rowdragcol`: a column's layout box dragged from `op` to `p`.
    pub fn drag_column(&mut self, log: &mut Log, col: ColumnId, but: i32, op: (i32, i32), p: (i32, i32)) -> Result<()> {
        let ci = self.column_index(col)?;
        let mut l = self.state.layout.clone();
        let warp = tiling::rowdragcol(&mut l, ci, but, op, p, &*self.tiling);
        if l != self.state.layout {
            self.arrange(log, &l)?;
        }
        self.activecol = Some(col);
        self.warp = warp;
        Ok(())
    }

    /// The row's rectangle changed (the window was resized): acme's
    /// `rowresize`, keeping every proportion.
    pub fn resize_layout(&mut self, log: &mut Log, r: Rect) -> Result<()> {
        if r == self.state.layout.r {
            return Ok(());
        }
        let mut l = self.state.layout.clone();
        tiling::rowresize(&mut l, r, &*self.tiling);
        self.arrange(log, &l)
    }

    /// acme's `Sort`: a column's windows in name order.
    pub fn sort_column(&mut self, log: &mut Log, col: ColumnId) -> Result<()> {
        let ci = self.column_index(col)?;
        let mut l = self.state.layout.clone();
        let names: BTreeMap<WindowId, String> = l.cols[ci].wins.iter().map(|s| (s.window, self.window_path(s.window))).collect();
        tiling::colsort(&mut l, ci, |w| names.get(&w).cloned().unwrap_or_default(), &*self.tiling);
        self.arrange(log, &l)
    }

    /// Replace a buffer's whole content (a `Get`, a watcher reload) in one
    /// undo group, keeping views where the text still allows.
    /// A large text read again is changed where its chunks differ, and
    /// no more of either is read (`Text::same_ends`).
    pub fn set_content(&mut self, log: &mut Log, buffer: BufferId, text: impl Into<Text>) -> Result<()> {
        let new: Text = text.into();
        let old = &self.state.buffer(buffer)?.text;
        let (p, s) = old.same_ends(&new);
        let (len, n) = (old.len(), new.len());
        let p = p.min(len).min(n);
        let s = s.min(len - p).min(n - p);
        let mid = new.slice(p, n - s);
        self.replace_text(log, buffer, p, len - p - s, &mid)
    }

    /// A directory's buffer, just read (`hash` the disk's), laid out in
    /// columns to fit the first window showing it, as acme's
    /// `textcolumnate` lays it on each read: the text in columns, the
    /// buffer as clean as it was read. Nothing for another buffer, one
    /// no window shows (or only one folded to a strip), or a leader
    /// that measures nothing (`tiling::Info::columnate`).
    pub fn columnate_dir(&mut self, log: &mut Log, buffer: BufferId, hash: String) -> Result<()> {
        let b = self.state.buffer(buffer)?;
        if b.kind != WinKind::Dir || b.dirty() {
            return Ok(());
        }
        let shown = self.state.windows.values().filter(|w| w.showing().body_buffer() == Some(buffer)).find_map(|w| self.state.layout.slot(w.id).filter(|s| !tiling::is_strip(s.r)).map(|s| (s.body.dx().max(s.r.dx()), w.mono, w.tabstop)));
        let Some((width, mono, tabstop)) = shown else { return Ok(()) };
        let text = b.text.to_string();
        let Some(laid) = self.tiling.columnate(&text, width, mono, tabstop) else { return Ok(()) };
        if laid == text {
            return Ok(());
        }
        self.set_content(log, buffer, &laid)?;
        let version = self.state.buffer(buffer)?.version;
        self.append(log, Shard::Buffer(buffer), Op::Buffer(BufferOp::Clean { version, disk_hash: Some(hash) })).map(|_| ())
    }

    /// The name shown in a window's tag: its body buffer's name.
    /// Insert `text` at `q0` in a buffer without touching any view's dot
    /// beyond the shift an insert makes (a tool writing at an address,
    /// as win writes its shell's output).
    pub fn insert_text(&mut self, log: &mut Log, buffer: BufferId, q0: usize, text: &str) -> Result<()> {
        let group = self.new_group();
        self.edit_op(log, buffer, q0, 0, text, group)
    }

    /// Replace `nd` characters at `q0` with `text`, as a write to acme's
    /// `data` file does: the edit alone, every view's dot left where the
    /// edit leaves it, nothing selected.
    /// Delete the runs `[q0, q1)`, given from the end of the text backwards,
    /// as one undo step: what Put's trim does to an autoindent window, so
    /// the first Undo after a Put brings every blank back at once.
    pub fn delete_runs(&mut self, log: &mut Log, buffer: BufferId, runs: &[(usize, usize)]) -> Result<()> {
        self.end_typing();
        let group = self.new_group();
        for &(q0, q1) in runs {
            self.edit_op(log, buffer, q0, q1.saturating_sub(q0), "", group)?;
        }
        Ok(())
    }

    /// Replace the runs `[q0, q1)` with their texts, given from the end
    /// of the text backwards, as one undo step: a tool writing a window
    /// it renders afresh, whose changes are several and must land
    /// together or not at all.
    pub fn replace_runs(&mut self, log: &mut Log, buffer: BufferId, runs: &[(usize, usize, String)]) -> Result<()> {
        self.end_typing();
        let group = self.new_group();
        for (q0, q1, text) in runs {
            self.edit_op(log, buffer, *q0, q1.saturating_sub(*q0), text, group)?;
        }
        Ok(())
    }

    ///
    /// What is replaced is mostly what it was, when a text is written
    /// again by whoever keeps it (a file read again, a window rendered
    /// afresh): only the lines that differ are replaced (`rewrite`), in
    /// one undo group, so that each view stays on the lines it shows
    /// and each dot on its text, and a reader is not put at the top by
    /// every write.
    pub fn replace_text(&mut self, log: &mut Log, buffer: BufferId, q0: usize, nd: usize, text: &str) -> Result<()> {
        self.end_typing();
        let group = self.new_group();
        if nd == 0 || text.is_empty() {
            return self.edit_op(log, buffer, q0, nd, text, group);
        }
        let old = self.state.buffer(buffer)?.text.slice(q0, q0 + nd);
        for (a, b, new) in crate::rewrite::runs(&old, text) {
            self.edit_op(log, buffer, q0 + a, b - a, &new, group)?;
        }
        Ok(())
    }

    /// The tool that owns this window, by its name (`WindowOp::Own`),
    /// whether it is here or the window waits for it. What it holds is
    /// the tool's doing and not a file's contents: no file menu,
    /// nothing for `Del` to ask about, and a rule may name it to speak
    /// to that tool's windows and no others. acme says the same by a
    /// program holding the window's `event` file (`xfid.c`).
    pub fn window_owner(&self, w: WindowId) -> Option<&str> {
        self.owner_of(self.shown(w))
    }

    /// The tool that owns body `at` (`window_owner`, of one body).
    pub fn owner_of(&self, at: impl Into<FaceRef>) -> Option<&str> {
        self.pane(at)?.owner_name()
    }

    /// The tool this window waits for: it owns what the window shows,
    /// and is not here -- gone, or not yet back since the session was
    /// made again from a dump. Until a tool of that name takes it back,
    /// the window says so, and nothing in it is answered.
    pub fn window_waiting(&self, w: WindowId) -> Option<&str> {
        self.waiting_of(self.shown(w))
    }

    /// The tool body `at` waits for (`window_waiting`, of one body).
    pub fn waiting_of(&self, at: impl Into<FaceRef>) -> Option<&str> {
        let x = self.pane(at)?;
        let here = x.owner.is_some_and(|a| self.state.meta.attachments.contains_key(&a));
        x.owner_name().filter(|_| !here)
    }

    /// Is a process behind what this window shows: a terminal whose
    /// program runs, or a text a tool (win) keeps live? A third state
    /// beside clean and dirty; it ends with the program, or with the
    /// tool's attachment.
    pub fn window_live(&self, w: WindowId) -> bool {
        self.live_of(self.shown(w))
    }

    /// Is a process behind body `at` (`window_live`, of one body)?
    pub fn live_of(&self, at: impl Into<FaceRef>) -> bool {
        let Some(win) = self.pane(at) else { return false };
        match win.body {
            Body::Term(t) => self.state.terms.get(&t).is_some_and(|t| t.exit.is_none()),
            _ => win.live.is_some_and(|a| self.state.meta.attachments.contains_key(&a)),
        }
    }

    /// Is work going on behind this window: its status, working?
    pub fn window_working(&self, w: WindowId) -> bool {
        self.window_status(w).is_some_and(|s| s.state == crate::status::State::Working)
    }

    /// How far along the work behind the window says it is, in percent,
    /// while it is working and says.
    pub fn window_progress(&self, w: WindowId) -> Option<u8> {
        self.window_status(w).filter(|s| s.state == crate::status::State::Working).and_then(|s| s.progress)
    }

    /// Is it a diagnostic window (`WindowOp::Diagnostic`)?
    pub fn window_diagnostic(&self, w: WindowId) -> bool {
        self.state.window(w).is_ok_and(|x| x.diagnostic())
    }

    /// The session's notifications, oldest first, of the windows still
    /// here: a window's goes with it.
    pub fn notifications(&self) -> impl Iterator<Item = &crate::state::Notification> {
        self.state.meta.notifications.iter().filter(|n| self.state.windows.contains_key(&n.window))
    }

    /// Is the window notified: has a tool asked for the user about it, and
    /// the user not yet taken it or used the window?
    pub fn window_notified(&self, w: WindowId) -> bool {
        self.notifications().any(|n| n.window == w)
    }

    /// What kind of window `window` is as it shows, as the table of
    /// apex's words tells them apart (`words::Kind`): what a word may be
    /// for.
    pub fn window_sort(&self, window: WindowId) -> crate::words::Kind {
        self.sort_of(self.shown(window))
    }

    /// What kind of body `at` is (`window_sort`, of one body).
    pub fn sort_of(&self, at: impl Into<FaceRef>) -> crate::words::Kind {
        use crate::words::Kind;
        let at = at.into();
        match self.pane(at).map(|w| w.body) {
            Some(Body::Term(_)) => Kind::Term,
            Some(Body::Page(Source::Url)) => Kind::Web,
            Some(Body::Page(Source::Buffer(_))) => Kind::Page,
            _ if self.kind_of(at) == WinKind::Dir => Kind::Dir,
            _ if self.is_bytes(at) => Kind::Media,
            _ => Kind::Text,
        }
    }

    /// What this window shows: its text's kind (a file, a directory,
    /// errors, a preview), or a terminal, or a page. Said when it was
    /// made; for plumbing rules too.
    pub fn window_kind(&self, window: WindowId) -> WinKind {
        self.kind_of(self.shown(window))
    }

    /// What body `at` is (`window_kind`, of one body).
    /// A face on a file shown as itself, on the text written on it (a
    /// PDF's `%notes`), is that text: a file's, not the file as itself.
    pub fn kind_of(&self, at: impl Into<FaceRef>) -> WinKind {
        let at = at.into();
        let Some(w) = self.pane(at) else { return WinKind::File };
        match w.body {
            Body::Text(b) | Body::Page(Source::Buffer(b)) => self.state.buffer(b).map(|b| b.kind).unwrap_or_default(),
            Body::Term(_) => WinKind::Term,
            Body::Page(Source::Url) => WinKind::Page,
        }
    }

    /// Where what a window shows is: its file's or directory's path
    /// (the directory an errors window is for, the file a preview
    /// shows), a terminal's directory, a page's address. Empty for a new
    /// window not yet named.
    pub fn window_path(&self, window: WindowId) -> String {
        self.path_of(self.shown(window))
    }

    /// Where body `at` is (`window_path`, of one body).
    pub fn path_of(&self, at: impl Into<FaceRef>) -> String {
        let Some(w) = self.pane(at) else { return String::new() };
        match w.body_buffer() {
            Some(b) => self.state.buffer(b).map(|b| b.name.clone()).unwrap_or_default(),
            None => w.path.clone(),
        }
    }

    /// Where body `at` is, as its tag says it: its path, or -- text
    /// with no name yet (`untitled`) -- the directory it lives in, with
    /// its slash, which is where it is put when it is.
    pub fn where_of(&self, at: impl Into<FaceRef>) -> String {
        let at = at.into();
        let path = self.path_of(at);
        match self.pane(at) {
            Some(p) if path.is_empty() && p.body_buffer().is_some() => p.path.clone(),
            _ => path,
        }
    }

    /// Is body `at` text of no name yet, that could have one: a file's
    /// to be, known by its label and where it lives (`where_of`)?
    pub fn unnamed_of(&self, at: impl Into<FaceRef>) -> bool {
        let at = at.into();
        self.pane(at).and_then(|p| p.body_buffer()).and_then(|b| self.state.buffer(b).ok()).is_some_and(|b| b.name.is_empty() && b.kind == WinKind::File && !b.scratch) && self.owner_of(at).is_none()
    }

    /// The directory a word run at `ctx` is about, with its slash, as
    /// far as the session says it (the server knows more: a terminal's
    /// as its shell moves): a directory's own, a file's, an untitled
    /// window's; the session's where there is no window.
    fn dir_said(&self, ctx: ExecCtx) -> String {
        let said = ctx.at().map(|at| self.where_of(at)).map(|p| base_of(&p)).filter(|d| !d.is_empty() && !crate::is_url(d));
        said.unwrap_or_else(|| {
            let cwd = &self.state.meta.cwd;
            if cwd.is_empty() || cwd.ends_with('/') { cwd.clone() } else { format!("{cwd}/") }
        })
    }

    /// Window `w`, new and of no name, is `untitled` and lives in
    /// `dir`: a label, as a terminal's is, and a place. Put makes of
    /// the two a file's name (`apex-server`'s `put`).
    fn untitled(&mut self, log: &mut Log, w: WindowId, dir: &str) -> Result<()> {
        self.set_window_label(log, w, Some(UNTITLED))?;
        if !dir.is_empty() {
            self.append_pane(log, w.into(), WindowOp::Path { path: dir.to_string() })?;
        }
        Ok(())
    }

    /// The label beside a window's path as it shows: a terminal's
    /// title, a tool's window's name, a conversation's.
    pub fn window_label(&self, window: WindowId) -> Option<String> {
        self.label_of(self.shown(window))
    }

    /// Body `at`'s label (`window_label`, of one body).
    pub fn label_of(&self, at: impl Into<FaceRef>) -> Option<String> {
        self.pane(at)?.label().map(String::from)
    }

    /// How the work behind one body stands, while whoever said so is
    /// here: a tool's status goes with the tool, the session's own (a
    /// program in a terminal saying it) is here as long as the session is.
    /// A body waiting for its tool says that, whatever was said before.
    pub fn status_of(&self, at: impl Into<FaceRef>) -> Option<crate::state::WindowStatus> {
        let at = at.into();
        if let Some(tool) = self.waiting_of(at) {
            return Some(crate::state::WindowStatus { state: crate::status::State::Idle, kind: None, progress: None, msg: Some(format!("{tool} not running")), by: SERVER, since: 0 });
        }
        let s = self.pane(at)?.status.clone()?;
        (s.by == SERVER || self.state.meta.attachments.contains_key(&s.by)).then_some(s)
    }

    /// How the work behind a window stands: the most pressing of what
    /// its bodies say (`status_of`), the topmost's of those alike -- an
    /// agent done under its conversation is done. The status is the
    /// window's, whoever says it and whichever body shows.
    pub fn window_status(&self, window: WindowId) -> Option<crate::state::WindowStatus> {
        let w = self.state.window(window).ok()?;
        w.bodies().filter_map(|(at, _)| self.status_of(at)).max_by_key(|s| s.state.rank())
    }

    /// The body a window's tag names -- whose path and label it shows,
    /// and a rename or a Put is of: the window's own, whatever lens is on
    /// it (a lens is a way of seeing the window, and does not rename
    /// it) -- but for a face that holds another file's text (`apex
    /// editor` run in a terminal), which is then what the tag is about.
    pub fn named_by(&self, w: WindowId) -> FaceRef {
        let (own, shown) = (FaceRef::from(w), self.shown(w));
        let other_file = shown.face.is_some()
            && self.kind_of(shown) == WinKind::File
            && !self.scratch_of(shown)
            && matches!((self.pane(shown).and_then(|p| p.body_buffer()), self.pane(own).and_then(|p| p.body_buffer())), (Some(a), b) if Some(a) != b);
        if other_file { shown } else { own }
    }

    /// The lenses window `w` has, each on it or not: those its rules
    /// say its own body has (`PlumbRule::lens`), with the verb that
    /// puts each on, and any face on it besides (one put there with no
    /// rule to say so, which can only be taken away). `on` is the face
    /// while the lens is on. None of a window whose tag names a face
    /// (`named_by`: another file's text over it), which is then what
    /// the tag is about.
    pub fn window_lenses(&self, w: WindowId) -> Vec<LensOf> {
        let own = FaceRef::from(w);
        let Ok(win) = self.state.window(w) else { return Vec::new() };
        if self.named_by(w) != own {
            return Vec::new();
        }
        let on = |name: &str| win.faces.iter().find(|f| f.name == name).map(|f| FaceRef::of(w, f.id));
        let mut out: Vec<LensOf> = crate::plumb::lenses_for(&self.state.meta.rules, &self.path_of(own), self.kind_of(own), Some(own), self.says_of(own))
            .into_iter()
            .map(|(name, verb)| LensOf { on: on(&name), name, verb: Some(verb) })
            .collect();
        for f in &win.faces {
            let at = FaceRef::of(w, f.id);
            let name = self.face_name(at).unwrap_or(crate::names::LENS).to_string();
            if !out.iter().any(|l| l.on == Some(at)) {
                out.push(LensOf { name, verb: None, on: Some(at) });
            }
        }
        out
    }

    /// What body `at` says of itself, as a rule asks it (`plumb::Said`).
    pub fn says_of(&self, at: impl Into<FaceRef>) -> crate::plumb::Said<'_> {
        crate::plumb::Said(self.pane(at).map(|p| &p.meta))
    }

    /// What the body window `w` shows says of itself.
    pub fn window_says(&self, w: WindowId) -> crate::plumb::Said<'_> {
        self.says_of(self.shown(w))
    }

    /// Window `w`'s icon: the set it names (`meta::ICON`, said of the
    /// body its tag names), as the session has it -- its name, its
    /// drawing in outline, and filled when it has one. None for a
    /// window that names none, or one nobody has drawn.
    pub fn window_icon(&self, w: WindowId) -> Option<(&str, &str, Option<&str>)> {
        let name = self.meta(self.named_by(w), crate::meta::ICON).filter(|n| crate::meta::valid_icon(n))?;
        let said = |key: &str| self.state.meta.settings.get(&SERVER).and_then(|m| m.get(key)).or_else(|| self.state.meta.settings.values().find_map(|m| m.get(key))).map(String::as_str).filter(|s| !s.is_empty());
        let outline = said(&crate::meta::icon_key(name, false))?;
        Some((name, outline, said(&crate::meta::icon_key(name, true))))
    }

    /// What is said of body `at` under `key` (`meta`).
    pub fn meta(&self, at: impl Into<FaceRef>, key: &str) -> Option<&str> {
        self.pane(at)?.get(key)
    }

    /// `value` said of body `at` under `key`, or nothing said there any
    /// more; nothing done where that is how it stands.
    pub fn set_meta(&mut self, log: &mut Log, at: impl Into<FaceRef>, key: &str, value: Option<String>) -> Result<()> {
        let at = at.into();
        if !crate::meta::valid_key(key) {
            return Err(CoreError::Missing(format!("{key:?}: not a key (a word of letters, digits, . - and _)")));
        }
        if self.state.pane(at)?.get(key) != value.as_deref() {
            self.append_pane(log, at, WindowOp::set(key, value))?;
        }
        Ok(())
    }

    /// What kind of text body `at` holds: what it says (`meta::TYPE`),
    /// else its name's suffix.
    pub fn type_of(&self, at: impl Into<FaceRef>) -> Option<String> {
        let at = at.into();
        self.pane(at)?.kind(&self.path_of(at))
    }

    /// The owning tool's note on a window (`meta::NOTE`).
    pub fn window_note(&self, window: WindowId) -> Option<&str> {
        self.state.window(window).ok()?.note()
    }

    /// How a window's tool is started again (`WindowOp::Start`).
    pub fn window_start(&self, window: WindowId) -> Option<&str> {
        self.state.window(window).ok()?.start()
    }

    /// Is what a window shows scratch: no file behind it (a transcript,
    /// a tool's window, errors, a preview; a terminal, a page)?
    pub fn window_scratch(&self, window: WindowId) -> bool {
        self.scratch_of(self.shown(window))
    }

    /// Is body `at` scratch (`window_scratch`, of one body)?
    pub fn scratch_of(&self, at: impl Into<FaceRef>) -> bool {
        let Some(w) = self.pane(at) else { return true };
        match w.body_buffer() {
            Some(b) => self.state.buffer(b).map(|b| b.scratch).unwrap_or(true),
            None => true,
        }
    }

    /// The words apex gives a window (acme's `winsettag1`), from the
    /// state of what it shows: `Del Snarf`, then `Undo`, `Redo`, `Put`,
    /// `Get` as they apply to a file's (or directory's) body; `Back Fwd
    /// Get` on a page, `Send` on a terminal. Drawn before the user's
    /// words, and run as any word is.
    pub fn window_verbs(&self, w: WindowId) -> Vec<&'static str> {
        let at = self.shown(w);
        let mut out = vec!["Del", "Snarf"];
        let Some(win) = self.pane(at) else { return out };
        // live is a third state beside clean and dirty: the text is a
        // program's, so there is nothing to Put; a tool that owns it
        // says the same (acme drops the file menu while a program holds
        // the window's `event` file); and a scratch window has no file
        let filemenu = self.owner_of(at).is_none() && !self.scratch_of(at);
        if let (Some(b), true) = (win.body_buffer(), filemenu) {
            if let Ok(buf) = self.state.buffer(b) {
                if !buf.undo.is_empty() {
                    out.push("Undo");
                }
                if !buf.redo.is_empty() {
                    out.push("Redo");
                }
                let isdir = buf.kind == WinKind::Dir;
                // (text of no name yet has its label to be put under)
                let nameable = !buf.name.is_empty() || (self.unnamed_of(at) && self.label_of(at).is_some());
                // a file that went from under its text (`BufferOp::Disk`
                // of none, where there was one): the text is all there
                // is of it, changed or not, and Put writes it back --
                // there is nothing to get
                let gone = !isdir && buf.disk_hash.is_none() && buf.clean_hash.is_some();
                if !isdir && nameable && (buf.dirty() || gone) && !self.live_of(at) {
                    out.push("Put");
                }
                // only when there is something to get: the file (or the
                // folder) changed under edits not yet put -- a clean
                // buffer takes the change itself
                if buf.stale() && !gone {
                    out.push("Get");
                }
            }
        }
        match win.body {
            // a page's history and reload (the client does them)
            Body::Page(Source::Url) => out.extend(["Back", "Fwd", "Get"]),
            // win's Send: the selection, else the snarf buffer, to the shell
            Body::Term(_) => out.push("Send"),
            _ => {}
        }
        out
    }

    /// acme's `zeroxx`: `coladd(w->col, nil, w, -1)`, another window on
    /// the same buffer, splitting the column's last window. The body
    /// copied is the one named: a face's is a window of its own, on its
    /// text, and the faces stay where they are.
    pub fn zerox(&mut self, log: &mut Log, at: impl Into<FaceRef>) -> Result<WindowId> {
        let at = at.into();
        let w = self.state.pane(at)?.clone();
        let col = self.column_of(at.window)?;
        // a page's copy is the page again (a preview's, its document the
        // same buffer, kept up as the preview is), not its HTML as text
        if let Body::Page(_) = w.body {
            return self.open_window_via(log, col, w.body, w.path.clone(), w.label().map(String::from), None, false, w.via.clone(), w.base.clone());
        }
        let body = w.body_buffer().ok_or_else(|| CoreError::Missing("no body buffer".into()))?;
        self.open_window_as(log, col, Body::Text(body), String::new(), w.label().map(String::from), None, false)
    }

    /// Close a window (acme's `colclose`), all of it: its faces go with
    /// it, the top first. The body buffer's shard goes away with its
    /// last view. When the next window down takes the space, acme moves
    /// the mouse onto its `Del`; that is recorded in `warp`.
    pub fn delete_window(&mut self, log: &mut Log, window: WindowId) -> Result<()> {
        if let Some(f) = self.state.window(window)?.faces.first().map(|f| f.id) {
            self.take_face(log, FaceRef::of(window, f))?;
        }
        // its input strip with it
        if self.state.window(window)?.input.is_some() {
            self.set_input(log, window, None)?;
        }
        let w = self.state.window(window)?.clone();
        self.append(log, Shard::Buffer(w.tag), Op::Buffer(BufferOp::ViewDel { view: ViewId::Tag(window) }))?;
        if let Some(b) = w.body_buffer() {
            self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::ViewDel { view: ViewId::Body(window) }))?;
        }
        let mut next = None;
        if let Some((ci, wi)) = self.state.layout.place_of(window) {
            let mut l = self.state.layout.clone();
            let above = tiling::stash_above(&l, ci, window);
            let (_, n) = tiling::colclose(&mut l, ci, wi, &*self.tiling);
            // the stash hands on what was under it
            tiling::left(&mut l, ci, window, above);
            next = n;
            self.arrange(log, &l)?;
        } else if let Some(si) = self.state.layout.stashed_of(window) {
            let mut l = self.state.layout.clone();
            tiling::unstash(&mut l, si);
            self.arrange(log, &l)?;
        }
        self.warp = Some(Warp::Closed { window, next });
        self.append(log, Shard::Window(window), Op::Window(WindowOp::Delete))?;
        self.delete_shard(log, Shard::Window(window))?;
        self.delete_shard(log, Shard::Buffer(w.tag))?;
        if let Some(b) = w.body_buffer() {
            if self.state.buffer(b).map(|b| b.views.is_empty()).unwrap_or(false) {
                self.delete_shard(log, Shard::Buffer(b))?;
            }
        }
        if self.seltext.and_then(|v| v.window()) == Some(window) {
            self.seltext = None;
        }
        self.warned.remove(&FaceRef::body(window));
        Ok(())
    }

    pub fn column_of(&self, window: WindowId) -> Result<ColumnId> {
        self.state.layout.column_of(window).ok_or_else(|| CoreError::Missing(format!("window {window} is not placed")))
    }

    /// The buffer a view looks at.
    pub fn view_buffer(&self, view: ViewId) -> Result<BufferId> {
        match view {
            // the window's one tag: its words are the showing body's
            ViewId::Tag(w) => Ok(self.state.window(w)?.showing().tag),
            ViewId::Body(_) | ViewId::Face(..) => self.state.pane(view.face().expect("a body's"))?.body_buffer().ok_or_else(|| CoreError::Missing("terminal body".into())),
            ViewId::ColTag(c) => {
                self.state.layout.column(c).map(|c| c.tag).ok_or_else(|| CoreError::Missing(format!("column {c}")))
            }
            ViewId::Top => self.state.layout.top.ok_or_else(|| CoreError::Missing("no top row".into())),
            ViewId::Input(w) | ViewId::FaceInput(w, _) => self.state.pane(view.face().expect("a strip's"))?.input.ok_or_else(|| CoreError::Missing(format!("window {w} has no input strip"))),
        }
    }

    /// Buffer `b`'s outline, given by `by` (`Buffer::outline`), or taken
    /// away (`None`).
    pub fn set_outline(&mut self, log: &mut Log, b: BufferId, by: AttachmentId, items: Option<Vec<crate::buffer::OutlineItem>>) -> Result<()> {
        self.set_outline_shown(log, b, by, items, Default::default())
    }

    /// `set_outline`, with how its provider would have its list shown
    /// (`Show`).
    pub fn set_outline_shown(&mut self, log: &mut Log, b: BufferId, by: AttachmentId, items: Option<Vec<crate::buffer::OutlineItem>>, show: crate::buffer::Show) -> Result<()> {
        let was = self.state.buffer(b)?.outline.as_ref().map(|o| o.items.clone()).unwrap_or_default();
        let outline = items.map(|items| crate::buffer::Outline { by, items, show });
        self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::Outline { outline: outline.clone() }))?;
        self.runs_ended(log, b, &was, &outline.map(|o| o.items).unwrap_or_default())
    }

    /// Page `w`'s outline, said by `by` (`Window::outline`) -- the
    /// client showing it, which alone sees the page -- or taken away
    /// (`None`). Each item's `at` is its place among them. Said only
    /// when it is another than the one there, so a page that says its
    /// outline again and again writes nothing.
    pub fn set_page_outline(&mut self, log: &mut Log, w: impl Into<FaceRef>, by: AttachmentId, items: Option<Vec<crate::buffer::OutlineItem>>) -> Result<()> {
        self.set_page_outline_shown(log, w, by, items, Default::default())
    }

    /// `set_page_outline`, with how the page would have its list shown
    /// (`Show`): another showing is another outline, and is written.
    pub fn set_page_outline_shown(&mut self, log: &mut Log, w: impl Into<FaceRef>, by: AttachmentId, items: Option<Vec<crate::buffer::OutlineItem>>, show: crate::buffer::Show) -> Result<()> {
        let w = w.into();
        let win = self.state.pane(w)?;
        // (a file shown as itself has its outline from its client too:
        // a PDF's table of contents, each entry at its page)
        if !win.is_page() && !self.is_bytes(w) {
            return Err(CoreError::Missing(format!("window {w}: not a page")));
        }
        let outline = items.map(|items| crate::buffer::Outline { by, items, show });
        // (whose it is counts only while that one is here to say it)
        let here = |o: &crate::buffer::Outline| o.by == SERVER || self.state.meta.attachments.contains_key(&o.by);
        let same = match (&win.outline, &outline) {
            (Some(a), Some(b)) => a.items == b.items && a.show == b.show && (a.by == b.by || here(a)),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.append_pane(log, w, WindowOp::Outline { outline })?;
        }
        Ok(())
    }

    /// What a provider said body `w`'s outline is, as it said it, while
    /// it is here to say it (the session's own always): a tool's for a
    /// text, the client's for a page. The store under `Node::outline`,
    /// which is what a reader of outlines wants; this has the Outline
    /// face's lines too (`OutlineItem::of`), which are no outline.
    pub fn said_outline(&self, w: impl Into<FaceRef>) -> Option<&crate::buffer::Outline> {
        let w = w.into();
        let win = self.pane(w)?;
        let o = match win.body {
            // (a file shown as itself: its client's, on the pane, at pages)
            Body::Text(_) if self.is_bytes(w) => win.outline.as_ref()?,
            Body::Text(b) => self.state.buffer(b).ok()?.outline.as_ref()?,
            Body::Page(_) => win.outline.as_ref()?,
            Body::Term(_) => return None,
        };
        (o.by == SERVER || self.state.meta.attachments.contains_key(&o.by)).then_some(o)
    }

    /// Body `w`'s input strip (`Pane::input`) made, with `text` in it,
    /// or taken away (`None`). Made again, it is a new one.
    pub fn set_input(&mut self, log: &mut Log, w: impl Into<FaceRef>, text: Option<&str>) -> Result<Option<BufferId>> {
        let w = w.into();
        let view = w.input();
        if let Some(b) = self.state.pane(w)?.input {
            self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::ViewDel { view }))?;
            self.append_pane(log, w, WindowOp::Input { buffer: None })?;
            self.delete_shard(log, Shard::Buffer(b))?;
        }
        let Some(text) = text else { return Ok(None) };
        let b = self.create_buffer_as(log, "", text, None, WinKind::File, true)?;
        self.append_pane(log, w, WindowOp::Input { buffer: Some(b) })?;
        self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::ViewAdd { view }))?;
        let end = text.chars().count();
        self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::Select { view, q0: end, q1: end }))?;
        Ok(Some(b))
    }

    /// Body `w` drawn as a document (`Pane::doc`), or as its text.
    pub fn set_doc(&mut self, log: &mut Log, w: impl Into<FaceRef>, on: bool) -> Result<()> {
        self.append_pane(log, w.into(), WindowOp::Doc { on })
    }

    /// Body `w` drawn as the diff its text is (`Pane::diff`), or as its
    /// text.
    pub fn set_diff(&mut self, log: &mut Log, w: impl Into<FaceRef>, on: bool) -> Result<()> {
        self.append_pane(log, w.into(), WindowOp::Diff { on })
    }

    /// Body `w` its tool's (`by`, here called `name`), or nobody's
    /// (`WindowOp::Own`); a process of `by`'s behind it, or none
    /// (`WindowOp::Live`); a draft, or not (`WindowOp::Draft`).
    pub fn set_owner(&mut self, log: &mut Log, w: impl Into<FaceRef>, by: Option<AttachmentId>) -> Result<()> {
        let name = by.and_then(|a| self.state.meta.attachments.get(&a)).map(|a| a.name.clone());
        self.append_pane(log, w.into(), WindowOp::Own { by, name })
    }
    pub fn set_live(&mut self, log: &mut Log, w: impl Into<FaceRef>, by: Option<AttachmentId>) -> Result<()> {
        self.append_pane(log, w.into(), WindowOp::Live { by })
    }
    pub fn set_draft(&mut self, log: &mut Log, w: impl Into<FaceRef>, on: bool) -> Result<()> {
        self.append_pane(log, w.into(), WindowOp::Draft { on })
    }

    pub fn selection(&self, view: ViewId) -> Result<(usize, usize)> {
        let b = self.view_buffer(view)?;
        let v = self.state.buffer(b)?.view(view);
        Ok((v.q0, v.q1))
    }

    pub fn selected_text(&self, view: ViewId) -> Result<String> {
        let b = self.view_buffer(view)?;
        let buf = self.state.buffer(b)?;
        let v = buf.view(view);
        Ok(buf.text.slice(v.q0, v.q1))
    }

    // ---- editing as leader ----------------------------------------------------

    fn typing_group(&mut self, view: ViewId) -> GroupId {
        match self.typing {
            Some((v, g)) if v == view => g,
            _ => {
                let g = self.new_group();
                self.typing = Some((view, g));
                g
            }
        }
    }

    /// Is this view's text not the user's to change? A window's body when
    /// the window has an input strip (an agent lens's prompt, an outline's
    /// filter): what is typed goes there, and the body is its tool's, to
    /// read, select in and copy from. Its tool still writes it (a
    /// proposal's edits, not a view's).
    /// And a body drawn as a document (`Window::doc`) or as a diff
    /// (`Pane::diff`): what is on screen is not the runes that would be
    /// typed among.
    pub fn read_only(&self, view: ViewId) -> bool {
        view.is_body() && view.face().and_then(|at| self.pane(at)).is_some_and(|x| x.input.is_some() || x.doc || x.diff || matches!(x.body, Body::Text(b) if self.state.buffer(b).is_ok_and(|b| b.bytes.is_some()))) || view.face().is_some_and(|at| self.is_picture(at))
    }

    /// Is what window `w` shows drawn as a document (`Pane::doc`)?
    pub fn window_doc(&self, w: WindowId) -> bool {
        self.state.window(w).is_ok_and(|x| x.showing().doc)
    }

    /// The user's edit in `view` refused when it is `read_only`.
    fn writable(&self, view: ViewId) -> Result<()> {
        if self.read_only(view) && view.face().is_some_and(|at| self.is_bytes(at)) {
            return Err(CoreError::Missing("read-only: a file's bytes, not text".into()));
        }
        if self.read_only(view) && view.face().is_some_and(|at| self.is_picture(at)) {
            return Err(CoreError::Missing("read-only: a picture; its text is in Source".into()));
        }
        if self.read_only(view) {
            return Err(CoreError::Missing("read-only: this window's text is its tool's; type in its input strip".into()));
        }
        Ok(())
    }

    /// A mouse action or command ends the current run of typing.
    pub fn end_typing(&mut self) {
        self.typing = None;
    }

    fn edit_op(&mut self, log: &mut Log, buffer: BufferId, q0: usize, nd: usize, text: &str, group: GroupId) -> Result<()> {
        let version = self.state.buffer(buffer)?.version;
        self.append(log, Shard::Buffer(buffer), Op::Buffer(BufferOp::Edit { version, q0, nd, text: text.into(), group }))?;
        Ok(())
    }

    /// A mouse selection (B1): ends the current run of typing.
    pub fn select(&mut self, log: &mut Log, view: ViewId, q0: usize, q1: usize) -> Result<()> {
        self.end_typing();
        let b = self.view_buffer(view)?;
        self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::Select { view, q0, q1 }))?;
        self.seltext = Some(view);
        Ok(())
    }

    pub fn set_origin(&mut self, log: &mut Log, view: ViewId, origin: usize) -> Result<()> {
        let b = self.view_buffer(view)?;
        self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::Origin { view, origin }))?;
        Ok(())
    }

    /// Keyboard insertion at the selection (replacing it).
    pub fn insert(&mut self, log: &mut Log, view: ViewId, text: &str) -> Result<()> {
        self.writable(view)?;
        let b = self.view_buffer(view)?;
        let (q0, q1) = self.selection(view)?;
        let group = self.typing_group(view);
        let mut text = text.to_string();
        if text == "\n" && view.is_body() {
            // acme's autoindent: copy the previous line's leading blanks
            let auto = view.window().and_then(|w| self.state.window(w).ok()).is_some_and(|w| w.autoindent);
            if auto {
                let t = &self.state.buffer(b)?.text;
                let nnb = Self::bswidth(t, q0, Erase::Line);
                let mut ws = String::new();
                for i in 0..nnb {
                    let c = t.char_at(q0 - nnb + i);
                    if c != ' ' && c != '\t' {
                        break;
                    }
                    ws.push(c);
                }
                text.push_str(&ws);
            }
        }
        let text = text.as_str();
        self.edit_op(log, b, q0, q1 - q0, text, group)?;
        let p = q0 + count(text);
        self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::Select { view, q0: p, q1: p }))?;
        Ok(())
    }

    /// acme's `textbswidth`: how many runes ^H, ^U or ^W erase before `q0`.
    pub fn bswidth(text: &Text, q0: usize, kind: Erase) -> usize {
        if kind == Erase::Char {
            return 1;
        }
        let mut q = q0;
        let mut skipping = true;
        while q > 0 {
            let r = text.char_at(q - 1);
            if r == '\n' {
                // eat at most one more character
                if q == q0 {
                    q -= 1; // eat the newline
                }
                break;
            }
            if kind == Erase::Word {
                let eq = r.is_alphanumeric();
                if eq && skipping {
                    skipping = false; // found one; stop skipping
                } else if !eq && !skipping {
                    break;
                }
            }
            q -= 1;
        }
        q0 - q
    }

    /// acme's `texttype` for ^H, ^U and ^W (and Backspace, which is ^H):
    /// a selection is deleted first (the client snarfs it beforehand, as
    /// for any key typed over a selection), then the width is erased,
    /// never past the window's origin.
    pub fn erase(&mut self, log: &mut Log, view: ViewId, kind: Erase) -> Result<()> {
        self.writable(view)?;
        let b = self.view_buffer(view)?;
        let (q0, q1) = self.selection(view)?;
        let group = self.typing_group(view);
        let mut q0 = q0;
        if q1 > q0 {
            self.edit_op(log, b, q0, q1 - q0, "", group)?;
            self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::Select { view, q0, q1: q0 }))?;
        }
        if q0 == 0 {
            return Ok(()); // nothing to erase
        }
        let nnb = {
            let buf = self.state.buffer(b)?;
            Self::bswidth(&buf.text, q0, kind)
        };
        let q1 = q0;
        q0 = q1 - nnb;
        // if selection is at beginning of window, avoid deleting invisible text
        let org = self.state.buffer(b)?.views.get(&view).map(|v| v.origin).unwrap_or(0);
        if q0 < org {
            q0 = org;
        }
        if q1 <= q0 {
            return Ok(());
        }
        self.edit_op(log, b, q0, q1 - q0, "", group)?;
        self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::Select { view, q0, q1: q0 }))?;
        Ok(())
    }

    pub fn backspace(&mut self, log: &mut Log, view: ViewId) -> Result<()> {
        self.writable(view)?;
        let b = self.view_buffer(view)?;
        let (q0, q1) = self.selection(view)?;
        let group = self.typing_group(view);
        if q1 > q0 {
            self.edit_op(log, b, q0, q1 - q0, "", group)?;
            self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::Select { view, q0, q1: q0 }))?;
        } else if q0 > 0 {
            self.edit_op(log, b, q0 - 1, 1, "", group)?;
            self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::Select { view, q0: q0 - 1, q1: q0 - 1 }))?;
        }
        Ok(())
    }

    pub fn delete_forward(&mut self, log: &mut Log, view: ViewId) -> Result<()> {
        self.writable(view)?;
        let b = self.view_buffer(view)?;
        let (q0, q1) = self.selection(view)?;
        let len = self.state.buffer(b)?.text.len();
        let group = self.typing_group(view);
        if q1 > q0 {
            self.edit_op(log, b, q0, q1 - q0, "", group)?;
        } else if q0 < len {
            self.edit_op(log, b, q0, 1, "", group)?;
        }
        self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::Select { view, q0, q1: q0 }))?;
        Ok(())
    }

    /// Replace the selection and select the inserted text (acme's Paste).
    pub fn replace_selection(&mut self, log: &mut Log, view: ViewId, text: &str) -> Result<()> {
        self.writable(view)?;
        self.end_typing();
        let b = self.view_buffer(view)?;
        let (q0, q1) = self.selection(view)?;
        let group = self.new_group();
        self.edit_op(log, b, q0, q1 - q0, text, group)?;
        self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::Select { view, q0, q1: q0 + count(text) }))?;
        Ok(())
    }

    pub fn snarf(&mut self, log: &mut Log, view: ViewId) -> Result<()> {
        let text = self.selected_text(view)?;
        if !text.is_empty() {
            self.append(log, Shard::Layout, Op::Layout(LayoutOp::Snarf { text }))?;
        }
        Ok(())
    }

    pub fn cut(&mut self, log: &mut Log, view: ViewId) -> Result<()> {
        self.writable(view)?;
        self.snarf(log, view)?;
        let (q0, q1) = self.selection(view)?;
        if q1 > q0 {
            self.end_typing();
            let b = self.view_buffer(view)?;
            let group = self.new_group();
            self.edit_op(log, b, q0, q1 - q0, "", group)?;
            self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::Select { view, q0, q1: q0 }))?;
        }
        Ok(())
    }

    /// Mark a window's file changed, so Put shows in its tag (and Putall
    /// writes it) even if nothing then changes it: acme's chords and its
    /// Cut and Paste do this first, so a 1-2 chord with nothing selected
    /// is how to make Put appear in a clean window.
    pub fn mark(&mut self, log: &mut Log, view: ViewId) -> Result<()> {
        if !view.is_body() || self.read_only(view) {
            return Ok(());
        }
        let b = self.view_buffer(view)?;
        let buf = self.state.buffer(b)?;
        if buf.kind != WinKind::File || buf.scratch || buf.dirty() {
            return Ok(());
        }
        self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::Mark))?;
        Ok(())
    }

    pub fn paste(&mut self, log: &mut Log, view: ViewId) -> Result<()> {
        let text = self.state.layout.snarf.clone();
        self.replace_selection(log, view, &text)
    }

    pub fn undo(&mut self, log: &mut Log, view: ViewId) -> Result<bool> {
        // (a file's bytes have no text to type, and are undone all the same)
        if !view.face().is_some_and(|at| self.is_bytes(at) || self.is_picture(at)) {
            self.writable(view)?;
        }
        self.end_typing();
        let b = self.view_buffer(view)?;
        let version = self.state.buffer(b)?.version;
        if self.state.buffer(b)?.undo.is_empty() {
            return Ok(false);
        }
        let (_, a) = self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::Undo { version }))?;
        if let Applied::UndoRange(Some((q0, q1))) = a {
            self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::Select { view, q0, q1 }))?;
        }
        Ok(true)
    }

    pub fn redo(&mut self, log: &mut Log, view: ViewId) -> Result<bool> {
        // (a file's bytes have no text to type, and are undone all the same)
        if !view.face().is_some_and(|at| self.is_bytes(at) || self.is_picture(at)) {
            self.writable(view)?;
        }
        self.end_typing();
        let b = self.view_buffer(view)?;
        let version = self.state.buffer(b)?.version;
        if self.state.buffer(b)?.redo.is_empty() {
            return Ok(false);
        }
        let (_, a) = self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::Redo { version }))?;
        if let Applied::UndoRange(Some((q0, q1))) = a {
            self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::Select { view, q0, q1 }))?;
        }
        Ok(true)
    }

    /// Search the body forward from the selection, wrapping; select a hit.
    /// acme's `search`, in the text `view`: forward from its selection's
    /// end, wrapping around; the match becomes the selection.
    /// The first `Look` in window `w`'s tag and its argument: the word
    /// after it, up to white space (a tag's later `Look`s are its words).
    /// `Look/word` is `Look word` written to be looked for as it is typed:
    /// the slash is what says so, in the text, for a client to see. A
    /// closing slash lets it have spaces: `Look/two words/`.
    pub fn look_arg(&self, w: WindowId) -> Option<LookArg> {
        let tag = self.state.window(w).ok()?.showing().tag;
        let text: Vec<char> = self.state.buffer(tag).ok()?.text.to_string().chars().collect();
        let word = ['L', 'o', 'o', 'k'];
        let gap = |c: char| c == ' ' || c == '\t';
        let at = (0..text.len().saturating_sub(3)).find(|&i| text[i..i + 4] == word && (i == 0 || text[i - 1].is_whitespace()) && text.get(i + 4).is_none_or(|&c| c.is_whitespace() || c == '/'))?;
        let live = text.get(at + 4) == Some(&'/');
        let mut start = at + 4;
        if live {
            start += 1;
        } else {
            while start < text.len() && gap(text[start]) {
                start += 1;
            }
        }
        let closer = if live { look_closer(&text, start) } else { None };
        let end = closer.unwrap_or_else(|| (start..text.len()).find(|&i| text[i].is_whitespace()).unwrap_or(text.len()));
        Some(LookArg { at, start, end, arg: text[start..end].iter().collect(), live, closed: closer.is_some() })
    }

    /// The first `Look`'s argument in window `w`'s tag made `arg` (what B3
    /// looked for there), written `Look/arg/`: on one line, and with no
    /// slash before white space in it, which would end it; and a tag
    /// with no `Look` is left as it is.
    pub fn set_look_arg(&mut self, log: &mut Log, w: WindowId, arg: &str) -> Result<()> {
        let chars: Vec<char> = arg.chars().collect();
        if arg.is_empty() || arg.contains('\n') || look_closer(&chars, 0).is_some() {
            return Ok(());
        }
        let Some(a) = self.look_arg(w) else { return Ok(()) };
        if a.closed && a.arg == arg {
            return Ok(());
        }
        let tag = self.state.window(w)?.showing().tag;
        let (from, to) = (a.at + 4, a.span().1);
        let group = self.new_group();
        self.edit_op(log, tag, from, to - from, &format!("/{arg}/"), group)
    }

    /// The first `Look`'s argument in window `w`'s tag emptied (`Look//`
    /// left, or a bare `Look `), to type the next in. False where it was
    /// empty already, or the tag has no `Look`.
    pub fn clear_look_arg(&mut self, log: &mut Log, w: WindowId) -> Result<bool> {
        let Some(a) = self.look_arg(w).filter(|a| a.end > a.start) else { return Ok(false) };
        let tag = self.state.window(w)?.showing().tag;
        let group = self.new_group();
        self.edit_op(log, tag, a.start, a.end - a.start, "", group)?;
        Ok(true)
    }

    /// The first `Look` in window `w`'s tag made `Look/arg/`, its argument
    /// kept: looked for as it is typed from now on, spaces and all.
    pub fn make_look_live(&mut self, log: &mut Log, w: WindowId) -> Result<()> {
        let Some(a) = self.look_arg(w) else { return Ok(()) };
        if a.closed {
            return Ok(());
        }
        let tag = self.state.window(w)?.showing().tag;
        let group = self.new_group();
        // the closer first, so the opening's edit leaves where it goes be
        self.edit_op(log, tag, a.end, 0, "/", group)?;
        if !a.live {
            self.edit_op(log, tag, a.at + 4, a.start - (a.at + 4), "/", group)?;
        }
        Ok(())
    }

    pub fn look(&mut self, log: &mut Log, view: ViewId, needle: &str) -> Result<bool> {
        self.look_dir(log, view, needle, false)
    }

    /// `look`, backwards when `reverse`: the last occurrence ending at or
    /// before the selection's start, wrapping from the end (acme's
    /// `search` with reverse, shift-B3).
    pub fn look_dir(&mut self, log: &mut Log, view: ViewId, needle: &str, reverse: bool) -> Result<bool> {
        let b = self.view_buffer(view)?;
        let buf = self.state.buffer(b)?;
        let (q0, q1) = self.selection(view)?;
        let n: Vec<char> = needle.chars().collect();
        if n.is_empty() {
            return Ok(false);
        }
        let text: Vec<char> = buf.text.to_string().chars().collect();
        if n.len() > text.len() {
            return Ok(false);
        }
        let find = |start: usize, end: usize| -> Option<usize> {
            (start..end.saturating_sub(n.len() - 1)).find(|&i| text[i..i + n.len()] == n[..])
        };
        let rfind = |start: usize, end: usize| -> Option<usize> {
            // matches starting in [start, end - n) with the match ending at most at end
            (start..end.saturating_sub(n.len() - 1)).rev().find(|&i| text[i..i + n.len()] == n[..])
        };
        let hit = if reverse {
            rfind(0, q0).or_else(|| rfind(q0, text.len()))
        } else {
            let from = q1;
            // around, to a match overlapping the start; never past the end
            find(from, text.len()).or_else(|| find(0, (from + n.len() - 1).min(text.len())))
        };
        match hit {
            Some(i) => {
                self.select(log, view, i, i + n.len())?;
                self.seltext = Some(view);
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// acme's `winclean`: may this window go? Scratch windows (errors,
    /// previews, transcripts) and directories always; a dirty window warns once
    /// ("name modified") and goes the second time, as acme clears its
    /// dirty flag after warning.
    pub fn winclean(&mut self, log: &mut Log, w: impl Into<FaceRef>, _conservative: bool) -> Result<bool> {
        let w = w.into();
        if !self.unsaved_of(w) {
            return self.input_clean(log, w);
        }
        let name = self.path_of(w);
        let Some(b) = self.state.pane(w)?.body_buffer() else { return Ok(true) };
        let (version, len) = {
            let buf = self.state.buffer(b)?;
            (buf.version, buf.text.len())
        };
        if self.warned.get(&w) == Some(&version) {
            return Ok(true);
        }
        let dir = self.error_dir_of(Some(w));
        if !name.is_empty() {
            self.errors(log, dir.as_deref(), &format!("{name} modified\n"))?;
        } else {
            if len < 100 {
                return Ok(true); // don't whine if it's too small
            }
            self.errors(log, dir.as_deref(), "unnamed file modified\n")?;
        }
        self.warned.insert(w, version);
        Ok(false)
    }

    /// `winclean`, of what is typed in body `w`'s input strip and not
    /// sent (`unsent_of`): it warns once for what the strip holds now.
    fn input_clean(&mut self, log: &mut Log, w: FaceRef) -> Result<bool> {
        let Some(b) = self.pane(w).and_then(|p| p.input).filter(|_| self.unsent_of(w)) else { return Ok(true) };
        let version = self.state.buffer(b)?.version;
        if self.warned.get(&w) == Some(&version) {
            return Ok(true);
        }
        let named = self.named_by(w.window);
        let name = self.label_of(named).unwrap_or_else(|| self.path_of(named));
        let dir = self.error_dir_of(Some(w));
        self.errors(log, dir.as_deref(), &format!("{name}: what is typed in it is not sent\n"))?;
        self.warned.insert(w, version);
        Ok(false)
    }

    /// `End` without `-f`: may the session go? Del's rule (`winclean`)
    /// asked of every file it has open, laid out or stashed: one that is
    /// modified warns in +Errors, once for what it holds now, and holds
    /// the session; asked again with nothing changed, it lets it go. Each
    /// file once, by the first window on it -- unlike Del, another window
    /// on the same file is no reason to let it go, since End closes them
    /// all.
    pub fn session_clean(&mut self, log: &mut Log) -> Result<bool> {
        let mut seen = std::collections::HashSet::new();
        let mut clean = true;
        let bodies: Vec<(FaceRef, Option<BufferId>)> = self.state.windows.values().flat_map(|w| w.bodies().map(|(at, p)| (at, p.body_buffer()))).collect();
        for (at, b) in bodies {
            // (a body that is no text may still have a prompt typed
            // under it)
            if b.is_none_or(|b| seen.insert(b)) {
                clean &= self.winclean(log, at, true)?;
            }
        }
        Ok(clean)
    }

    /// acme's `colclean`.
    pub fn colclean(&mut self, log: &mut Log, col: ColumnId) -> Result<bool> {
        let wins: Vec<WindowId> = self.state.layout.column(col).map(|c| c.wins.iter().map(|s| s.window).collect()).unwrap_or_default();
        let mut clean = true;
        for w in wins {
            let bodies: Vec<FaceRef> = self.state.window(w).map(|x| x.bodies().map(|(at, _)| at).collect()).unwrap_or_default();
            for at in bodies {
                clean &= self.winclean(log, at, true)?;
            }
        }
        Ok(clean)
    }

    /// Run an Edit program on a body as leader and lower its
    /// changes into entries. Effects come back as intents. A program with
    /// file or shell commands is the server's (`edit_is_servers`); here
    /// they fail, before anything is changed.
    pub fn run_edit(&mut self, log: &mut Log, window: impl Into<FaceRef>, program: &str) -> Result<EditRun> {
        self.end_typing();
        let window = window.into();
        let view = window.view();
        let b = self.view_buffer(view)?;
        let (buf_name, dot, text) = {
            let buf = self.state.buffer(b)?;
            let v = buf.view(view);
            (buf.name.clone(), (v.q0, v.q1), buf.text.clone())
        };
        let name = if buf_name.is_empty() { None } else { Some(buf_name.as_str()) };
        let sections = self.sections(window);
        let out = self.edit.run_over(&text, &sections, dot, name, program, &mut apex_edit::NoHost)?;
        let changes: Vec<(usize, usize, String)> = out.changes.iter().map(|c| (c.q0, c.nd, c.text.iter().collect())).collect();
        if !changes.is_empty() {
            self.writable(view)?;
        }
        // the marks `k` set are in the text as it was: set first, and
        // moved by the changes as any mark is. They write no text, and
        // are allowed where the changes would not be
        self.marking(log, window, &out.marks)?;
        self.lower_edit(log, view, &changes, out.dot)?;
        let output = out.output_string();
        let warnings = out.warnings.clone();
        let mut intents = Vec::new();
        for i in out.intents {
            match i {
                Intent::Undo { n } => {
                    for _ in 0..n.unsigned_abs() {
                        if n < 0 { self.redo(log, view)? } else { self.undo(log, view)? };
                    }
                }
                other => intents.push(other),
            }
        }
        Ok(EditRun { output, intents, warnings })
    }

    /// An Edit program's changes (in original coordinates, in application
    /// order) made to a view's buffer as one undo step, and its dot.
    fn lower_edit(&mut self, log: &mut Log, view: ViewId, changes: &[(usize, usize, String)], dot: (usize, usize)) -> Result<()> {
        if !changes.is_empty() {
            self.writable(view)?;
        }
        let b = self.view_buffer(view)?;
        let group = self.new_group();
        for (q0, nd, t) in changes {
            self.edit_op(log, b, *q0, *nd, t, group)?;
        }
        self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::Select { view, q0: dot.0, q1: dot.1 }))?;
        Ok(())
    }

    /// An Edit program the server ran (`edit_is_servers`), its changes
    /// made to the window's body: only if the body is still at `version`,
    /// the text the program ran over. Then the buffer is clean at the
    /// version that leaves, with `clean` on disk, if its file commands
    /// left it so, or marked changed (`mark`).
    pub fn apply_edit(&mut self, log: &mut Log, window: impl Into<FaceRef>, version: Version, changes: &[(usize, usize, String)], marks: &[apex_edit::Marking], dot: (usize, usize), clean: Option<String>, mark: bool) -> Result<()> {
        self.end_typing();
        let window = window.into();
        let view = window.view();
        let b = self.view_buffer(view)?;
        let now = self.state.buffer(b)?.version;
        if now != version {
            return Err(CoreError::Missing("Edit: not applied: the window changed while it ran".into()));
        }
        if !changes.is_empty() {
            self.writable(view)?;
        }
        self.marking(log, window, marks)?;
        self.lower_edit(log, view, changes, dot)?;
        if let Some(hash) = clean {
            let version = self.state.buffer(b)?.version;
            self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::Clean { version, disk_hash: Some(hash) }))?;
        } else if mark {
            self.mark(log, view)?;
        }
        Ok(())
    }

    /// Is this Edit program the server's to run? One with file or shell
    /// commands, or that acts on other windows, reaches the world, which
    /// is the server's: it runs the whole program there, each command as
    /// the program reaches it, as acme does. One that does not parse is
    /// the leader's, to say why.
    pub fn edit_is_servers(program: &str) -> bool {
        apex_edit::commands(program).map(|cs| cs.iter().any(|c| apex_edit::WORLDLY.contains(c))).unwrap_or(false)
    }

    /// acme's `errorwin`: the directory a window's errors go to, as it
    /// shows -- its file's, a directory's own, a terminal's, an errors
    /// window's. `None` for unnamed windows (their errors are the
    /// session's).
    pub fn error_dir(&self, w: Option<WindowId>) -> Option<String> {
        self.error_dir_of(w.map(|w| self.shown(w)))
    }

    /// The directory body `w`'s errors go to (`error_dir`, of one body).
    pub fn error_dir_of(&self, w: Option<FaceRef>) -> Option<String> {
        let w = w?;
        let path = self.path_of(w);
        if path.is_empty() {
            return None;
        }
        match self.kind_of(w) {
            WinKind::Dir | WinKind::Errors | WinKind::Output | WinKind::Term => Some(match path.trim_end_matches('/') {
                "" => "/".to_string(),
                d => d.to_string(),
            }),
            WinKind::Page if matches!(self.pane(w).map(|x| x.body), Some(Body::Page(Source::Url))) => None,
            _ => path.rsplit_once('/').map(|(d, _)| if d.is_empty() { "/".to_string() } else { d.to_string() }),
        }
    }

    /// A directory's errors window (acme's `dir/+Errors`), or the
    /// session's with no directory: its path the directory's, with its
    /// slash.
    pub fn errors_window(&self, dir: Option<&str>) -> Option<WindowId> {
        self.window_of(&errors_path(dir), WinKind::Errors)
    }

    /// The window whose own body is of this kind at this path: a
    /// directory's errors window, a file's preview.
    pub fn window_of(&self, path: &str, kind: WinKind) -> Option<WindowId> {
        self.state.windows.keys().copied().find(|w| self.kind_of(*w) == kind && self.path_of(*w) == path)
    }

    /// The body of this kind at this path: a window's own before any
    /// face (a file open in a window of its own, before the same file
    /// `apex editor` shows over a terminal).
    pub fn body_at(&self, path: &str, kind: WinKind) -> Option<FaceRef> {
        let is = |at: &FaceRef| self.kind_of(*at) == kind && self.path_of(*at) == path;
        let own = self.state.windows.keys().map(|w| FaceRef::body(*w)).find(is);
        own.or_else(|| self.state.windows.values().flat_map(|w| w.bodies().map(|(at, _)| at)).find(is))
    }

    /// acme's `errorwin1`: append `text` to `dir`'s errors window (or the
    /// session's), making it in the last column if there is none.
    pub fn errors(&mut self, log: &mut Log, dir: Option<&str>, text: &str) -> Result<WindowId> {
        let path = errors_path(dir);
        let window = match self.errors_window(dir) {
            Some(w) => w,
            None => {
                let col = match self.state.layout.cols.last() {
                    Some(c) => c.id,
                    None => self.new_column(log, None)?,
                };
                self.new_window_as(log, col, &path, "", &Spec { kind: WinKind::Errors, scratch: true, label: None, diagnostic: true })?
            }
        };
        let view = ViewId::Body(window);
        let b = self.view_buffer(view)?;
        let q0 = self.state.buffer(b)?.text.len();
        let group = self.new_group();
        self.edit_op(log, b, q0, 0, text, group)?;
        let end = self.state.buffer(b)?.text.len();
        // acme's flushwarnings: textshow(q0, end): the new text selected,
        // and its start brought on screen
        self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::Select { view, q0, q1: end }))?;
        self.shows.push((view, q0));
        self.hits_printed(log, window.into(), q0, end, text)?;
        Ok(window)
    }

    /// A directory's output window, or the session's with no directory:
    /// its path the directory's, with its slash, as its errors window's
    /// is.
    pub fn output_window(&self, dir: Option<&str>) -> Option<WindowId> {
        self.window_of(&errors_path(dir), WinKind::Output)
    }

    /// What was asked for in `dir` (or of the session), and answered:
    /// `text`, what a command run there printed or a tool found, put at
    /// the end of the directory's output window under a line that says
    /// what it answers (`title`: the command), and an entry of the
    /// window's outline -- the line its title, the text its output,
    /// `exit` how it ended. The window is made in the last column if
    /// there is none, and brought back from the stash if it is there:
    /// it is what was asked for, and is on screen, the new entry shown
    /// and selected as an errors window's new text is. Nothing printed
    /// is no entry. With hits in it, it is the current hit list, as what
    /// is put in an errors window is (`crate::hits`).
    pub fn output(&mut self, log: &mut Log, dir: Option<&str>, title: &str, text: &str, exit: Option<i32>) -> Result<Option<WindowId>> {
        if text.is_empty() {
            return Ok(None);
        }
        let window = match self.output_window(dir) {
            Some(w) => w,
            None => {
                let col = match self.state.layout.cols.last() {
                    Some(c) => c.id,
                    None => self.new_column(log, None)?,
                };
                self.new_window_as(log, col, &errors_path(dir), "", &Spec { kind: WinKind::Output, scratch: true, label: None, diagnostic: false })?
            }
        };
        // seen, wherever it had been put: back from the stash, out from
        // behind a window grown to its column, and given some lines if it
        // was squeezed to its tag
        self.reveal(log, window)?;
        let view = ViewId::Body(window);
        let b = self.view_buffer(view)?;
        let (q0, ends) = {
            let t = &self.state.buffer(b)?.text;
            (t.len(), t.len() == 0 || t.char_at(t.len() - 1) == '\n')
        };
        // (what was last there may have been cut short of its newline)
        let lead = if ends { "" } else { "\n" };
        let title = title.trim().lines().next().unwrap_or("").to_string();
        let head = format!("{lead}{OUTPUT_PROMPT}{title}\n");
        let tail = if text.ends_with('\n') { "" } else { "\n" };
        let group = self.new_group();
        self.edit_op(log, b, q0, 0, &format!("{head}{text}{tail}"), group)?;
        let at = q0 + lead.chars().count();
        let from = q0 + head.chars().count();
        let end = self.state.buffer(b)?.text.len();
        // the entries there are, and this one: numbered as they come,
        // one more than the highest there
        let mut items = self.state.buffer(b)?.outline.as_ref().map(|o| o.items.clone()).unwrap_or_default();
        let n = items.iter().filter_map(|i| i.id.as_deref()?.parse::<u64>().ok()).max().unwrap_or(0) + 1;
        items.push(crate::buffer::OutlineItem { level: 1, title, at, output: Some((from, Some(end))), end: Some(end), exit, id: Some(n.to_string()), ..Default::default() });
        // (the session's, as the window is: whoever leads may go, and
        // what was printed is no less a run)
        self.set_outline(log, b, SERVER, Some(items))?;
        self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::Select { view, q0: from, q1: end }))?;
        self.shows.push((view, at));
        self.hits_printed(log, window.into(), from, end, text)?;
        Ok(Some(window))
    }

    /// The session's `+Recovered` window, if it has one.
    pub fn recovered_window(&self) -> Option<WindowId> {
        self.window_of(RECOVERED, WinKind::File)
    }

    /// Append `text` to the session's `+Recovered` window, making it in
    /// the last column if there is none: where text goes that was typed
    /// into a client and could not be put where it was typed (its link
    /// dropped before the daemon had it, and the replica it was in is
    /// gone). A scratch window, on screen, the new text selected and
    /// shown as an errors window's is. Nothing is lost silently
    /// (DESIGN.md §4.4).
    pub fn recovered(&mut self, log: &mut Log, text: &str) -> Result<WindowId> {
        let window = match self.recovered_window() {
            Some(w) => w,
            None => {
                let col = match self.state.layout.cols.last() {
                    Some(c) => c.id,
                    None => self.new_column(log, None)?,
                };
                self.new_window_as(log, col, RECOVERED, "", &Spec::scratch(None))?
            }
        };
        let view = ViewId::Body(window);
        let b = self.view_buffer(view)?;
        let q0 = self.state.buffer(b)?.text.len();
        let group = self.new_group();
        self.edit_op(log, b, q0, 0, text, group)?;
        let end = self.state.buffer(b)?.text.len();
        self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::Select { view, q0, q1: end }))?;
        self.shows.push((view, q0));
        Ok(window)
    }

    /// A scratch window named `name` holding `text` and nothing else:
    /// made in the last column if there is none of the name, and what
    /// one there already held replaced. Where the app says something of
    /// itself that is more than a line of `+Errors` -- what it is, its
    /// keys -- since it has no dialogs. Shown from its top.
    pub fn written(&mut self, log: &mut Log, name: &str, text: &str) -> Result<WindowId> {
        let window = match self.window_of(name, WinKind::File) {
            Some(w) => w,
            None => {
                let col = match self.state.layout.cols.last() {
                    Some(c) => c.id,
                    None => self.new_column(log, None)?,
                };
                self.new_window_as(log, col, name, "", &Spec::scratch(None))?
            }
        };
        let view = ViewId::Body(window);
        let b = self.view_buffer(view)?;
        let len = self.state.buffer(b)?.text.len();
        let group = self.new_group();
        self.edit_op(log, b, 0, len, text, group)?;
        self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::Select { view, q0: 0, q1: 0 }))?;
        self.shows.push((view, 0));
        Ok(window)
    }

    pub fn take_switches(&mut self) -> Vec<Loc> {
        std::mem::take(&mut self.switches)
    }

    /// Is this place in another session than this one?
    pub fn elsewhere(&self, loc: &Loc) -> bool {
        match &loc.session {
            // by its id, a prefix of it, or its label: `apex switch default`
            // from a terminal on default is a goto here, not a leaving
            Some(s) => !self.state.meta.id.is_empty() && *s != self.state.meta.id && !self.state.meta.id.starts_with(s.as_str()) && (self.state.meta.label.is_empty() || *s != self.state.meta.label),
            None => false,
        }
    }

    /// The body a place names: by its window's id as digits, or as a
    /// reference names one (`names`): `%N`, a path, either with faces.
    /// A path several windows are at is the file's (or directory's) own
    /// window, not its errors window or preview; a path only a preview
    /// is at names no window (the file is to be opened). A path whose
    /// faces no window has is read as the path it is written as.
    pub fn named(&self, name: &str) -> Option<FaceRef> {
        if let Ok(n) = name.parse::<u64>() {
            let w = WindowId(n);
            if self.state.window(w).is_ok() {
                return Some(FaceRef::body(w));
            }
        }
        match crate::names::parse(name) {
            Ok(r) if r.session.is_none() && r.address.is_none() && r.is_window() => match self.resolve_name(&r) {
                Ok(crate::names::Named::Window(w)) => Some(w),
                _ => None,
            },
            _ => self.at_path(name),
        }
    }

    /// The window a place names (`named`), whichever of its bodies.
    pub fn window_named(&self, name: &str) -> Option<WindowId> {
        self.named(name).map(|at| at.window)
    }

    pub fn take_gotos(&mut self) -> Vec<Loc> {
        std::mem::take(&mut self.gotos)
    }

    /// The window a Look in `ctx` finds in when it is not a buffer's: a
    /// page (a web window, a preview), whose text the user sees is the
    /// page, or a terminal, whose text is its screen and history.
    pub fn found_by_client(&self, ctx: ExecCtx) -> Option<WindowId> {
        let at = ctx.at()?;
        let win = self.pane(at)?;
        (win.is_page() || matches!(win.body, Body::Term(_)) || self.is_bytes(at)).then_some(at.window)
    }

    /// A Look in a page, a terminal or a file shown as itself (a PDF):
    /// for the client (`found_by_client`).
    /// An empty text is the window's own selection. A leader with no
    /// screen never takes them, so only the latest few are kept.
    pub fn find_in_client(&mut self, w: WindowId, text: &str, reverse: bool) {
        self.client_finds.push((w, text.to_string(), reverse));
        if self.client_finds.len() > 8 {
            self.client_finds.remove(0);
        }
    }

    pub fn take_client_finds(&mut self) -> Vec<(WindowId, String, bool)> {
        std::mem::take(&mut self.client_finds)
    }

    /// Where the user is: the window last selected in, and its dot.
    /// A page's place (a preview, a web window): its window, by id --
    /// its name is its file's or its address, which a text window may
    /// have too. None for any other window.
    pub fn page_loc(&self, w: WindowId) -> Option<Loc> {
        self.state.window(w).ok().filter(|x| x.showing().is_page())?;
        let session = (!self.state.meta.id.is_empty()).then(|| self.state.meta.id.clone());
        Some(Loc { session, name: w.0.to_string(), pos: Pos::Keep })
    }

    /// A place that was a page (`page_loc`) whose window is gone.
    pub fn gone_page(&self, loc: &Loc) -> bool {
        loc.name.parse::<u64>().is_ok_and(|n| self.state.window(WindowId(n)).is_err()) && loc.pos == Pos::Keep
    }

    pub fn current_loc(&self) -> Option<Loc> {
        let v = self.seltext?;
        // (a tag's place is the body its window shows)
        let at = v.face().or_else(|| v.window().map(|w| self.shown(w)))?;
        let name = self.path_of(at);
        if name.is_empty() {
            return None;
        }
        let (q0, q1) = self.selection(at.view()).ok()?;
        let session = (!self.state.meta.id.is_empty()).then(|| self.state.meta.id.clone());
        Some(Loc { session, name, pos: Pos::Chars(q0, q1) })
    }

    /// The character range a position names in body `w`.
    pub fn loc_range(&self, w: impl Into<FaceRef>, pos: &Pos) -> Option<(usize, usize)> {
        let w = w.into();
        let b = self.view_buffer(w.view()).ok()?;
        let t = &self.state.buffer(b).ok()?.text;
        let n = t.len();
        Some(match pos {
            Pos::Keep => return None,
            Pos::Chars(q0, q1) => ((*q0).min(n), (*q1).min(n).max((*q0).min(n))),
            Pos::Line(l) => {
                // the whole line, its newline included, as acme's address does
                let line = l.saturating_sub(1).min(t.line_count().saturating_sub(1));
                t.line_range(line).map(|(s, e)| (s, (e + 1).min(n))).unwrap_or((n, n))
            }
            Pos::LineCol(line, col) => {
                let line = (*line).min(t.line_count().saturating_sub(1));
                let Some((s, e)) = t.line_range(line) else { return Some((n, n)) };
                let mut units = 0;
                let mut chars = 0;
                for c in t.slice(s, e).chars() {
                    if units >= *col {
                        break;
                    }
                    units += c.len_utf16();
                    chars += 1;
                }
                (s + chars, s + chars)
            }
            // an address, from the window's dot; one that finds nothing
            // leaves the selection alone
            Pos::Addr(a) => {
                let dot = self.selection(w.view()).ok()?;
                return crate::names::range(t, &self.sections(w), dot, a).ok();
            }
        })
    }

    /// Land at a location whose window is open: select, show, warp.
    pub fn land(&mut self, log: &mut Log, loc: &Loc) -> Result<Option<WindowId>> {
        let Some(at) = self.named(&loc.name) else {
            // `%N` is a window or nothing: there is no file to open for it
            return match crate::names::parse(&loc.name) {
                Ok(r) if matches!(r.base, crate::names::Base::Window(_)) => Err(CoreError::Missing(self.resolve_name(&r).err().unwrap_or_else(|| format!("no window {}", loc.name)))),
                _ => Ok(None),
            };
        };
        // what shows: the window is shown as it is, whatever body was
        // named, and the pointer goes to what it shows
        let w = at.window;
        let top = self.shown(w);
        let is_page = |n: &Self, x: FaceRef| n.pane(x).is_some_and(|x| x.is_page()) || n.is_bytes(x);
        // a file shown as itself: its page `n` for `name:n` (`page_of`),
        // as the client shows it; its text is what is written on it, not
        // what an address means
        if self.is_bytes(at) {
            // (`@ID`, an entry of its outline: that entry's page)
            let entry = match &loc.pos {
                Pos::Addr(a) => self.page_entry(at, a).ok(),
                _ => None,
            };
            if let Some(n) = entry.or_else(|| page_of(&loc.pos)) {
                self.scroll_page(log, at, Some(Scroll::Line(n)))?;
            }
            self.reveal(log, w)?;
            self.warp = Some(Warp::Sel(top.view()));
            return Ok(Some(w));
        }
        // a page: shown, and the pointer onto it -- its HTML is no text to
        // select in, nor for commands to act on (`seltext`)
        if is_page(self, at) {
            // a section of it (`%N:@id`): scrolled to that heading, as
            // its outline's go does; any other address has no text here
            // to mean anything in, and the page is shown as it is
            if let Pos::Addr(a) = &loc.pos {
                if let Ok(i) = self.page_entry(at, a) {
                    self.scroll_page(log, at, Some(Scroll::Outline(i)))?;
                }
            }
            self.reveal(log, w)?;
            self.warp = Some(Warp::Sel(top.view()));
            return Ok(Some(w));
        }
        if let Some((q0, q1)) = self.loc_range(at, &loc.pos) {
            self.select(log, at.view(), q0, q1)?;
        }
        self.reveal(log, w)?;
        if !is_page(self, top) {
            self.seltext = Some(top.view());
        }
        self.warp = Some(Warp::Sel(top.view()));
        Ok(Some(w))
    }

    /// `Back` (or `Fwd`): to the top of that stack, which goes, the place
    /// left put on the other. `from` is the window it was asked in; a
    /// page there is where it goes back (or forward) from, as its own
    /// place, not the text last selected. The window landed in, or none
    /// if it must be opened first (`gotos`) or is another session's
    /// (`switches`).
    pub fn nav(&mut self, log: &mut Log, back: bool, from: Option<WindowId>) -> Result<Option<WindowId>> {
        let stack = if back { &self.state.layout.nav_back } else { &self.state.layout.nav_forward };
        let Some(loc) = stack.last().cloned() else {
            return Err(CoreError::Missing(if back { "nothing to go back to".into() } else { "nothing to go forward to".into() }));
        };
        let at = from.and_then(|w| self.page_loc(w)).or_else(|| self.current_loc());
        self.append(log, Shard::Layout, Op::Layout(LayoutOp::NavPop { back, at }))?;
        // a page closed since: its place is gone with it (its name is
        // its window's, no file's)
        if !self.elsewhere(&loc) && self.gone_page(&loc) {
            return Err(CoreError::Missing("the window it was is closed".into()));
        }
        if self.elsewhere(&loc) {
            self.switches.push(loc); // back to another session
            return Ok(None);
        }
        let w = self.land(log, &loc)?;
        if w.is_none() {
            self.gotos.push(loc);
        }
        Ok(w)
    }

    /// Positions a client should bring on screen (acme's `textshow`),
    /// since the last call: the start of new `+Errors` text, a tool's
    /// `Show`.
    pub fn take_shows(&mut self) -> Vec<(ViewId, usize)> {
        std::mem::take(&mut self.shows)
    }

    // ---- commands (B2) ---------------------------------------------------------

    /// Where editing commands executed from `ctx` apply.
    pub fn edit_target(&self, ctx: ExecCtx) -> Option<ViewId> {
        match ctx.at() {
            // what is selected in that body, its strip, or the window's
            // tag; else the body
            Some(at) => match self.seltext {
                Some(v) if v.window() == Some(at.window) && v.face().is_none_or(|x| x == at) && self.selection(v).map(|(a, b)| a < b).unwrap_or(false) => Some(v),
                _ => Some(at.view()),
            },
            None => self.seltext,
        }
    }

    fn exec_at(&self, ctx: ExecCtx) -> ExecAt {
        let view = self.edit_target(ctx);
        let (buffer, version, q0, q1) = view
            .and_then(|v| {
                let b = self.view_buffer(v).ok()?;
                let buf = self.state.buffer(b).ok()?;
                let s = buf.view(v);
                Some((Some(b), buf.version, s.q0, s.q1))
            })
            .unwrap_or((None, 0, 0, 0));
        ExecAt { buffer, version, q0, q1 }
    }

    fn append_exec(&mut self, log: &mut Log, ctx: ExecCtx, op: ExecOp) -> Result<Seq> {
        match ctx {
            ExecCtx::Window(w) | ExecCtx::Face(w, _) => Ok(self.append(log, Shard::Window(w), Op::Window(WindowOp::Exec(op)))?.0),
            _ => Ok(self.append(log, Shard::Layout, Op::Layout(LayoutOp::Exec { ctx, op }))?.0),
        }
    }

    /// Report the outcome of an exec (the performer does this).
    pub fn append_status(&mut self, log: &mut Log, ctx: ExecCtx, exec: Seq, status: ExecStatusOp) -> Result<()> {
        match ctx {
            ExecCtx::Window(w) | ExecCtx::Face(w, _) => {
                self.append(log, Shard::Window(w), Op::Window(WindowOp::Status { exec, status }))?;
            }
            _ => {
                self.append(log, Shard::Layout, Op::Layout(LayoutOp::Status { exec, status }))?;
            }
        }
        Ok(())
    }

    /// Which handler a command resolves to.
    pub fn resolve(text: &str) -> Handler {
        let t = &*look_spaced(text.trim_start());
        if t.starts_with('|') || t.starts_with('<') || t.starts_with('>') {
            return Handler::Server;
        }
        let verb = t.split_whitespace().next().unwrap_or("");
        if verb == "Edit" && Node::edit_is_servers(&t[verb.len()..]) {
            return Handler::Server;
        }
        // the leader's are the words `builtin` performs (`LeaderWord`,
        // of the table of apex's words): but New with a name, which is a
        // file to open, and that is the server's
        match LeaderWord::of(verb) {
            Some(LeaderWord::New) if t.split_whitespace().nth(1).is_some() => Handler::Server,
            Some(_) => Handler::Leader,
            None => Handler::Server,
        }
    }

    /// Has a rule claimed this word in this window? Rules are consulted
    /// before apex's own meaning of a word, but only a rule that says
    /// which windows it is about may take one (§6.2). The rule table is
    /// replicated, so every node answers this the same way, and the
    /// question costs nothing when nobody has claimed anything.
    pub fn claimed(&self, ctx: ExecCtx, text: &str) -> bool {
        let Some(at) = ctx.at() else { return false };
        let text = look_spaced(text.trim_start());
        let Some(verb) = text.split_whitespace().next() else { return false };
        crate::plumb::claims_verb(&self.state.meta.rules, verb, &self.path_of(at), self.kind_of(at), at, self.says_of(at))
    }

    /// Which handler a command resolves to here: the rules first, so a
    /// tool that has claimed the word gets it, then `Node::resolve`.
    pub fn resolve_in(&self, ctx: ExecCtx, text: &str) -> Handler {
        if self.claimed(ctx, text) {
            // the walk runs on the server, whatever the word means
            return Handler::Server;
        }
        // Edit in a terminal: its text is where its scrollback is, with
        // the server that hosts it, and is read there (DESIGN.md "Names")
        if let Some(at) = ctx.at() {
            let verb = look_spaced(text.trim_start()).split_whitespace().next().map(str::to_string);
            if verb.as_deref() == Some("Edit") && matches!(self.pane(at).map(|x| x.body), Some(Body::Term(_))) {
                return Handler::Server;
            }
        }
        Node::resolve(text)
    }

    /// Execute `text` as B2 would from `ctx`. Built-ins run here; anything
    /// else is recorded for the server.
    pub fn exec(&mut self, log: &mut Log, ctx: ExecCtx, text: &str) -> Result<Executed> {
        self.exec_from(log, ctx, text, None)
    }

    /// `exec`, B2 having taken `text` from `from`: where it was is
    /// recorded with it, for a tool that acts on what it is in.
    pub fn exec_from(&mut self, log: &mut Log, ctx: ExecCtx, text: &str, from: Option<Span>) -> Result<Executed> {
        // acme's get: a dirty window is asked once before reloading
        if text.trim() == "Get" && !self.claimed(ctx, "Get") {
            if let Some(w) = ctx.at() {
                let len = self.pane(w).and_then(|x| x.body_buffer()).and_then(|b| self.state.buffer(b).ok()).map(|b| b.text.len()).unwrap_or(0);
                if len > 0 && self.kind_of(w) != WinKind::Dir && !self.winclean(log, w, true)? {
                    return Ok(Executed::Done(0));
                }
            }
        }
        // acme's e_cmd: a dirty window is asked once before it is loaded
        // over (the server runs the program; the asking is here)
        if let (Some(w), Some(prog)) = (ctx.at(), text.trim().strip_prefix("Edit")) {
            let loads = apex_edit::commands(prog).map(|cs| cs.contains(&'e')).unwrap_or(false);
            if loads && !prog.starts_with(|c: char| !c.is_whitespace()) && !self.winclean(log, w, true)? {
                return Ok(Executed::Done(0));
            }
        }
        self.end_typing();
        let text = text.trim().to_string();
        let mut handler = self.resolve_in(ctx, &text);
        if text == "Send" {
            if let Some(w) = ctx.at() {
                if matches!(self.pane(w).map(|x| x.body), Some(Body::Term(_))) {
                    handler = Handler::Server; // the shell gets it
                }
            }
        }
        let at = self.exec_at(ctx);
        let seq = self.append_exec(log, ctx, ExecOp { text: text.clone(), handler: handler.clone(), at, from, face: ctx.at().and_then(|a| a.face) })?;
        if handler != Handler::Leader {
            return Ok(Executed::Deferred(seq));
        }
        match self.builtin(log, ctx, &text) {
            Ok(quit) => {
                // Del removes the window and its log; the metalog's ShardDel
                // is the record then.
                let gone = ctx.window().is_some_and(|w| self.state.window(w).is_err());
                if !gone {
                    self.append_status(log, ctx, seq, ExecStatusOp::Done)?;
                }
                if quit {
                    self.quit_requested = true;
                }
                Ok(if quit { Executed::Quit(seq) } else { Executed::Done(seq) })
            }
            Err(CoreError::Missing(reason)) | Err(CoreError::Edit(apex_edit::Error(reason))) => {
                self.append_status(log, ctx, seq, ExecStatusOp::Failed(reason.clone()))?;
                Ok(Executed::Failed(seq, reason))
            }
            Err(e) => Err(e),
        }
    }

    fn column_ctx(&self, ctx: ExecCtx) -> Result<ColumnId> {
        match ctx {
            ExecCtx::Window(w) | ExecCtx::Face(w, _) => self.column_of(w),
            ExecCtx::Column(c) => Ok(c),
            ExecCtx::Top => self.state.layout.cols.first().map(|c| c.id).ok_or_else(|| CoreError::Missing("no column".into())),
        }
    }

    /// Perform apex's own meaning of a word, whatever the rules say: what
    /// a claimed word falls through to when the tool declines it
    /// (`Proposal::Builtin`). The exec entry is the walk's, so no status
    /// is appended here.
    pub fn run_builtin(&mut self, log: &mut Log, ctx: ExecCtx, text: &str) -> Result<()> {
        if self.builtin(log, ctx, text.trim())? {
            self.quit_requested = true;
        }
        Ok(())
    }

    /// Returns `Ok(true)` for Exit. The words are `LeaderWord`'s, and
    /// the match is over them all: a word the table of apex's words
    /// gives the leader has an arm here, or this does not compile.
    fn builtin(&mut self, log: &mut Log, ctx: ExecCtx, text: &str) -> Result<bool> {
        let text = &*look_spaced(text);
        let mut words = text.split_whitespace();
        let cmd = words.next().unwrap_or("");
        let rest = text[cmd.len()..].trim();
        let arg = rest.split_whitespace().next();
        // the window it was run in, and which of its bodies
        let win = ctx.window();
        let body = ctx.at();
        use LeaderWord as W;
        let Some(word) = W::of(cmd) else { return Err(CoreError::Missing(format!("{cmd}: not a built-in"))) };
        match word {
            W::Cut | W::Paste | W::Snarf | W::Undo | W::Redo => {
                let Some(target) = self.edit_target(ctx) else { return Ok(false) };
                match word {
                    W::Cut => {
                        self.mark(log, target)?;
                        self.cut(log, target)?
                    }
                    W::Paste => {
                        self.mark(log, target)?;
                        self.paste(log, target)?
                    }
                    W::Snarf => self.snarf(log, target)?,
                    W::Undo => {
                        self.undo(log, target)?;
                    }
                    _ => {
                        self.redo(log, target)?;
                    }
                }
            }
            W::Look => {
                let w = win.ok_or_else(|| CoreError::Missing("Look needs a window".into()))?;
                // in a page or a terminal: found in what the user sees, by
                // the client
                if self.found_by_client(ctx).is_some() {
                    self.find_in_client(w, rest, false);
                    return Ok(false);
                }
                let v = body.map_or(ViewId::Body(w), |at| at.view());
                let needle = if rest.is_empty() { self.selected_text(v)? } else { rest.to_string() };
                self.look(log, v, &needle)?;
            }
            W::Edit => {
                let w = body.ok_or_else(|| CoreError::Missing("Edit needs a window".into()))?;
                let run = self.run_edit(log, w, rest)?;
                let dir = self.error_dir_of(Some(w));
                if !run.output.is_empty() {
                    // (what `p` and `=` printed is what was asked for)
                    self.output(log, dir.as_deref(), &format!("Edit {rest}"), &run.output, None)?;
                }
                for wmsg in run.warnings {
                    self.errors(log, dir.as_deref(), &format!("{wmsg}\n"))?;
                }
                if !run.intents.is_empty() {
                    return Err(CoreError::Missing("Edit: B and D are not supported here".into()));
                }
            }
            W::New => {
                let col = match self.column_ctx(ctx) {
                    Ok(c) => c,
                    Err(_) if self.state.layout.cols.is_empty() => self.new_column(log, None)?,
                    Err(e) => return Err(e),
                };
                let dir = self.dir_said(ctx);
                let body = self.create_buffer(log, "", "", None)?;
                let w = self.make_window(log, win, col, body)?;
                self.untitled(log, w, &dir)?;
                self.seltext = Some(ViewId::Body(w));
            }
            W::Newcol => {
                // acme's newcol: a column with one empty window in it
                let dir = self.dir_said(ctx);
                let col = self.new_column(log, None)?;
                let body = self.create_buffer(log, "", "", None)?;
                let w = self.open_window(log, col, body)?;
                self.untitled(log, w, &dir)?;
            }
            W::Delcol => {
                // acme's delcol: colclean warns for each dirty window and
                // refuses; the second Delcol goes through
                let col = self.column_ctx(ctx)?;
                if !self.colclean(log, col)? {
                    return Ok(false);
                }
                let wins: Vec<WindowId> = self.state.layout.column(col).map(|c| c.wins.iter().map(|s| s.window).collect()).unwrap_or_default();
                for w in wins {
                    self.delete_window(log, w)?;
                }
                self.delete_column(log, col)?;
            }
            W::Del | W::Delete => {
                // acme's del: Delete forces; another view on the file, or a
                // clean window, goes at once; a dirty one warns first
                // Del has one meaning, wherever it is run: what the tag
                // names is closed (`named_by`). That is the window, all
                // of it, whatever lens shows on it -- a lens is taken
                // away by its own × in the tag (`Unface`), or by the word
                // that put it there (View). Only a face holding another
                // file's text is what the tag names, and it alone goes
                let at = body.ok_or_else(|| CoreError::Missing("Del needs a window".into()))?;
                let at = self.named_by(at.window);
                // What goes with it is asked about first, all of it:
                // the window's text, and every lens on it, and what is
                // typed under any of them and not sent
                let going: Vec<FaceRef> = match at.face {
                    Some(_) => vec![at],
                    None => self.state.window(at.window)?.bodies().map(|(b, _)| b).collect(),
                };
                let mut clean = true;
                if word != W::Delete {
                    for b in going {
                        // (another view on a file keeps its edits: only
                        // what is typed under this one would go)
                        clean &= if self.last_view(b) { self.winclean(log, b, false)? } else { self.input_clean(log, b)? };
                    }
                }
                if clean {
                    match at.face {
                        Some(_) => self.take_face(log, at)?,
                        None => self.delete_window(log, at.window)?,
                    }
                }
            }
            W::Stash => {
                let w = win.ok_or_else(|| CoreError::Missing("Stash needs a window".into()))?;
                self.stash_window(log, w)?;
            }
            // ⌘↩: a window's other way of being seen -- a file's preview,
            // an agent's conversation. apex has none of its own: the tools
            // that make one claim the word where they do (DESIGN.md
            // "Lenses"), and where none does, nothing happens
            W::View => {}
            // the session's stack of places, which every Goto pushes: the
            // top of it, from the window asked in. With nowhere to go
            // nothing happens, and that is no failure to write down -- a
            // key pressed once too often is not an error
            W::Back | W::Fwd => {
                let back = word == W::Back;
                let l = &self.state.layout;
                if !(if back { &l.nav_back } else { &l.nav_forward }).is_empty() {
                    self.nav(log, back, win)?;
                }
            }
            W::Tab => {
                let w = win.ok_or_else(|| CoreError::Missing("Tab needs a window".into()))?;
                match arg.and_then(|a| a.parse::<u32>().ok()) {
                    Some(n) if n > 0 => {
                        self.append(log, Shard::Window(w), Op::Window(WindowOp::Tab { n }))?;
                    }
                    _ => {
                        let (name, tab) = (self.window_path(w), self.state.window(w)?.tabstop);
                        let dir = self.error_dir(Some(w));
                        self.errors(log, dir.as_deref(), &format!("{name}: Tab {tab}\n"))?;
                    }
                }
            }
            W::Indent => {
                let w = win.ok_or_else(|| CoreError::Missing("Indent needs a window".into()))?;
                let on = match arg {
                    Some("on") | Some("ON") => true,
                    Some("off") | Some("OFF") => false,
                    _ => return Err(CoreError::Missing("Indent on|off".into())),
                };
                self.append(log, Shard::Window(w), Op::Window(WindowOp::Indent { on }))?;
            }
            W::ID => {
                let w = win.ok_or_else(|| CoreError::Missing("ID needs a window".into()))?;
                let dir = self.error_dir(Some(w));
                self.errors(log, dir.as_deref(), &format!("{}\n", w.0))?;
            }
            W::Zerox => {
                let w = body.ok_or_else(|| CoreError::Missing("Zerox needs a window".into()))?;
                let name = self.path_of(w);
                if self.kind_of(w) == WinKind::Dir {
                    let dir = self.error_dir_of(Some(w));
                    self.errors(log, dir.as_deref(), &format!("{name} is a directory; Zerox illegal\n"))?;
                } else {
                    self.zerox(log, w)?;
                }
            }
            W::Send => {
                // acme's sendx on a text window: the selection, else the
                // snarf buffer, appended to the body with a newline
                let w = body.ok_or_else(|| CoreError::Missing("Send needs a window".into()))?;
                let v = w.view();
                let mut text = self.selected_text(v).unwrap_or_default();
                if text.is_empty() {
                    text = self.state.layout.snarf.clone();
                }
                if text.is_empty() {
                    return Ok(false);
                }
                if !text.ends_with('\n') {
                    text.push('\n');
                }
                let b = self.view_buffer(v)?;
                let end = self.state.buffer(b)?.text.len();
                self.select(log, v, end, end)?;
                self.replace_selection(log, v, &text)?;
                let end = self.state.buffer(b)?.text.len();
                self.select(log, v, end, end)?;
            }
            W::Font => {
                let w = win.ok_or_else(|| CoreError::Missing("Font needs a window".into()))?;
                let mono = !self.state.window(w)?.mono;
                self.append(log, Shard::Window(w), Op::Window(WindowOp::Font { mono }))?;
            }
            W::Sort => {
                let col = self.column_ctx(ctx)?;
                self.sort_column(log, col)?;
            }
            W::Exit => return Ok(true),
        }
        Ok(false)
    }

    /// Does the window hold edits a file has not had, in any of its
    /// bodies (`unsaved_of`)?
    pub fn window_unsaved(&self, w: WindowId) -> bool {
        self.state.window(w).is_ok_and(|x| x.bodies().any(|(at, _)| self.unsaved_of(at)))
    }

    /// Is anything in the window the user's and not yet where it is to
    /// go, in any of its bodies -- its own text, a lens on it, shown or
    /// not: edits a file has not had (`unsaved_of`), or what is typed
    /// in an input strip and not sent (`unsent_of`)? What a handle
    /// shows filled, and what Del asks about before the window goes.
    pub fn window_uncommitted(&self, w: WindowId) -> bool {
        self.state.window(w).is_ok_and(|x| x.bodies().any(|(at, _)| self.unsaved_of(at) || self.unsent_of(at)))
    }

    /// Is something typed in body `at`'s input strip and not sent: any
    /// text but blanks, in a strip that is for sending (one that says
    /// it is a filter, `meta::INPUT`, holds nothing to lose)? Nothing
    /// is asked of the tool behind it: the strip is emptied when its
    /// text is taken.
    pub fn unsent_of(&self, at: impl Into<FaceRef>) -> bool {
        let at = at.into();
        let Some(p) = self.pane(at) else { return false };
        if p.meta.get(crate::meta::INPUT).map(String::as_str) == Some(crate::meta::INPUT_FILTER) {
            return false;
        }
        p.input.and_then(|b| self.state.buffer(b).ok()).is_some_and(|b| b.text.to_string().chars().any(|c| !c.is_whitespace()))
    }

    /// Does body `at` hold edits a file has not had: dirty, and a
    /// file's body at all? Scratch texts (errors, previews, transcripts,
    /// a tool's), directories, and bodies a tool owns or keeps live are
    /// not: their text is not a file's, so it is never unsaved however
    /// it changed -- unless it is a draft, the user's text, which is
    /// unsaved until its tool says otherwise. What `Del` asks about.
    pub fn unsaved_of(&self, at: impl Into<FaceRef>) -> bool {
        let at = at.into();
        let draft = self.pane(at).is_some_and(|x| x.draft);
        if !draft && (self.scratch_of(at) || self.kind_of(at) == WinKind::Dir || self.owner_of(at).is_some() || self.live_of(at)) {
            return false;
        }
        self.pane(at).and_then(|x| x.body_buffer()).and_then(|b| self.state.buffer(b).ok()).is_some_and(|b| b.dirty())
    }

    /// Is body `at` the last view of its text as a body (a tag's or a
    /// strip's view is none)?
    fn last_view(&self, at: FaceRef) -> bool {
        self.pane(at).and_then(|x| x.body_buffer()).and_then(|b| self.state.buffer(b).ok()).is_some_and(|b| b.views.iter().filter(|(v, _)| v.is_body()).count() <= 1)
    }
}

/// The name of the window text is recovered into (`Node::recovered`).
pub const RECOVERED: &str = "+Recovered";

/// What begins the line over a run of output in an output window
/// (`Node::output`), before what the run answers.
pub const OUTPUT_PROMPT: &str = "% ";

/// The path of a directory's errors window: the directory with its
/// slash, or empty for the session's own.
pub fn errors_path(dir: Option<&str>) -> String {
    match dir {
        Some(d) if !d.is_empty() => format!("{}/", d.trim_end_matches('/')),
        _ => String::new(),
    }
}

#[cfg(test)]
mod click_tests {
    use super::*;

    #[test]
    fn double_click_takes_acmes_words() {
        let t = Text::new("foo_bar() x→y  ab\n");
        // an underscore is part of a word, as in acme; the parens are not
        assert_eq!(double_click(&t, 1), (0, 7));
        assert_eq!(double_click(&t, 5), (0, 7));
        // a rune above Latin-1 is a word character too
        assert_eq!(double_click(&t, 11), (10, 13));
        // brackets: inside them, the whole
        assert_eq!(double_click(&t, 8), (8, 8));
        assert!(!acme_isalnum(' ') && !acme_isalnum('(') && acme_isalnum('_') && acme_isalnum('é'));
        // the blank written down (`term::word` puts it in a terminal's
        // name for the blanks of an xterm title): a word character, so
        // the name is still one word under a double-click
        assert!(acme_isalnum('␣'));
    }
}

/// The folder a buffer page's relative addresses resolve from: its
/// name's, or the name itself when it is a folder.
/// What a new window of no name is called, until it is called
/// something else.
pub const UNTITLED: &str = "untitled";

pub fn base_of(name: &str) -> String {
    if name.ends_with('/') {
        return name.to_string();
    }
    match name.rfind('/') {
        Some(i) => name[..=i].to_string(),
        None => String::new(),
    }
}
