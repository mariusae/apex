//! Identifiers. All are plain integers issued by whoever creates the thing;
//! uniqueness within a session is the metalog's business.

use serde::{Deserialize, Serialize};
use std::fmt;

macro_rules! id {
    ($(#[$m:meta])* $name:ident, $prefix:literal) => {
        $(#[$m])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
        pub struct $name(pub u64);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}{}", $prefix, self.0)
            }
        }
    };
}

id!(/// A buffer (acme's `File`): a text with a name and history.
    BufferId, "b");
id!(/// A window: a tag view and a body.
    WindowId, "w");
id!(/// A face of a window (`state::Face`): its number among its window's
    /// faces, from 1 as each is put on. It is the window's to count, and
    /// while the window lives it is never another face's.
    FaceId, "f");
id!(/// A column of the layout.
    ColumnId, "c");
id!(/// A terminal.
    TermId, "t");
id!(/// A fenced client identity within a session.
    AttachmentId, "a");
id!(/// A plumbing rule.
    RuleId, "r");
id!(/// An undo group: the edits of one command or one run of typing.
    GroupId, "g");

/// Sequence number within a shard's log; the first entry is 1.
pub type Seq = u64;
/// Fence epoch of a lease.
pub type Epoch = u32;
/// A buffer's version: the number of modifying entries applied to it.
pub type Version = u64;

/// The attachment id the server itself uses when it leads a shard.
pub const SERVER: AttachmentId = AttachmentId(0);

/// A shard: one independently replicated log and state machine.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
pub enum Shard {
    Buffer(BufferId),
    Window(WindowId),
    Layout,
    Term(TermId),
    /// The session's metalog: shards, attachments, leases, plumb rules.
    Meta,
}

impl Shard {
    /// Pinned shards never lease out; the server always leads them.
    pub fn is_pinned(&self) -> bool {
        matches!(self, Shard::Term(_) | Shard::Meta)
    }
}

impl fmt::Display for Shard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Shard::Buffer(b) => write!(f, "buffer/{b}"),
            Shard::Window(w) => write!(f, "window/{w}"),
            Shard::Layout => write!(f, "layout"),
            Shard::Term(t) => write!(f, "term/{t}"),
            Shard::Meta => write!(f, "meta"),
        }
    }
}

/// A body of a window: its own (`face` none), or a face's. What a
/// `WindowId` alone cannot say once a window has more than one body
/// (DESIGN.md "Names", "Faces, in the model"). A `WindowId` reads as
/// the window's own body.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
pub struct FaceRef {
    pub window: WindowId,
    pub face: Option<FaceId>,
}

impl FaceRef {
    /// Window `window`'s own body.
    pub fn body(window: WindowId) -> FaceRef {
        FaceRef { window, face: None }
    }
    /// Face `face` of window `window`.
    pub fn of(window: WindowId, face: FaceId) -> FaceRef {
        FaceRef { window, face: Some(face) }
    }
    /// The view of this body's text.
    pub fn view(self) -> ViewId {
        match self.face {
            Some(f) => ViewId::Face(self.window, f),
            None => ViewId::Body(self.window),
        }
    }
    /// The view of this body's input strip.
    pub fn input(self) -> ViewId {
        match self.face {
            Some(f) => ViewId::FaceInput(self.window, f),
            None => ViewId::Input(self.window),
        }
    }
    /// Where a word run in this body is run.
    pub fn ctx(self) -> ExecCtx {
        match self.face {
            Some(f) => ExecCtx::Face(self.window, f),
            None => ExecCtx::Window(self.window),
        }
    }
}

impl From<WindowId> for FaceRef {
    fn from(window: WindowId) -> FaceRef {
        FaceRef::body(window)
    }
}

impl fmt::Display for FaceRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.face {
            Some(face) => write!(f, "{}/{face}", self.window),
            None => write!(f, "{}", self.window),
        }
    }
}

/// The two texts of a window.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
pub enum Part {
    Tag,
    Body,
}

/// A view: one text's selection and origin on a buffer (acme's `Text`).
/// Window tags and bodies, column tags and the top row all have one.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
pub enum ViewId {
    Tag(WindowId),
    Body(WindowId),
    ColTag(ColumnId),
    Top,
    /// A window's input strip (`Pane::input`): text its tool takes.
    Input(WindowId),
    /// A face's body (`state::Face`), and its input strip: its own
    /// whether or not the face is the one showing, so that its tool
    /// writes and scrolls it under another, and it is where it was left
    /// when it shows again.
    Face(WindowId, FaceId),
    FaceInput(WindowId, FaceId),
}

impl ViewId {
    pub fn window(&self) -> Option<WindowId> {
        match self {
            ViewId::Tag(w) | ViewId::Body(w) | ViewId::Input(w) | ViewId::Face(w, _) | ViewId::FaceInput(w, _) => Some(*w),
            _ => None,
        }
    }

    /// The body this is the view of, or of the input strip of: none for
    /// a tag, which is its window's.
    pub fn face(&self) -> Option<FaceRef> {
        match self {
            ViewId::Body(w) | ViewId::Input(w) => Some(FaceRef::body(*w)),
            ViewId::Face(w, f) | ViewId::FaceInput(w, f) => Some(FaceRef::of(*w, *f)),
            _ => None,
        }
    }

    /// A body's text (not a tag, not a strip).
    pub fn is_body(&self) -> bool {
        matches!(self, ViewId::Body(_) | ViewId::Face(..))
    }

    /// An input strip.
    pub fn is_input(&self) -> bool {
        matches!(self, ViewId::Input(_) | ViewId::FaceInput(..))
    }
}

impl fmt::Display for ViewId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ViewId::Tag(w) => write!(f, "{w}/tag"),
            ViewId::Body(w) => write!(f, "{w}/body"),
            ViewId::ColTag(c) => write!(f, "{c}/tag"),
            ViewId::Top => write!(f, "top"),
            ViewId::Input(w) => write!(f, "{w}/input"),
            ViewId::Face(w, x) => write!(f, "{w}/{x}/body"),
            ViewId::FaceInput(w, x) => write!(f, "{w}/{x}/input"),
        }
    }
}

/// Where a command was executed from.
/// A range of a buffer, as a plumb reports where its text came from:
/// `q0 == q1` is a point.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Span {
    pub buffer: BufferId,
    pub q0: usize,
    pub q1: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
pub enum ExecCtx {
    /// In a window, its own body.
    Window(WindowId),
    Column(ColumnId),
    Top,
    /// In a face of a window: what a word run in the window is run in
    /// while that face shows.
    Face(WindowId, FaceId),
}

impl ExecCtx {
    /// The window it is in, when it is in one.
    pub fn window(self) -> Option<WindowId> {
        match self {
            ExecCtx::Window(w) | ExecCtx::Face(w, _) => Some(w),
            _ => None,
        }
    }
    /// The body it is in, when it is in a window.
    pub fn at(self) -> Option<FaceRef> {
        match self {
            ExecCtx::Window(w) => Some(FaceRef::body(w)),
            ExecCtx::Face(w, f) => Some(FaceRef::of(w, f)),
            _ => None,
        }
    }
}
