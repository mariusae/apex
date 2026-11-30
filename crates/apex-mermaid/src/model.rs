//! What each kind of diagram is, as read: no sizes and no places.

/// Which way a graph runs: its ranks top to bottom, bottom to top, left
/// to right or right to left.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Dir {
    TB,
    BT,
    LR,
    RL,
}

impl Dir {
    pub(crate) fn read(word: &str) -> Option<Dir> {
        match word {
            "TB" | "TD" => Some(Dir::TB),
            "BT" => Some(Dir::BT),
            "LR" => Some(Dir::LR),
            "RL" => Some(Dir::RL),
            _ => None,
        }
    }
}

// ---- flowcharts ----

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Flow {
    pub dir: Dir,
    pub nodes: Vec<FlowNode>,
    pub edges: Vec<FlowEdge>,
    pub groups: Vec<FlowGroup>,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct FlowNode {
    pub id: String,
    pub label: String,
    pub shape: NodeShape,
    /// The subgraph it is in: the first to mention it.
    pub group: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum NodeShape {
    Rect,
    Round,
    Stadium,
    Subroutine,
    Cylinder,
    Circle,
    DoubleCircle,
    Diamond,
    Hexagon,
    Lean,
    LeanBack,
    Trapezoid,
    TrapezoidInv,
    Flag,
}

/// An edge's end: a node, or a whole subgraph.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FlowEnd {
    Node(usize),
    Group(usize),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Stroke {
    Solid,
    Dotted,
    Thick,
    Invisible,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Tip {
    None,
    Arrow,
    Cross,
    Circle,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct FlowEdge {
    pub from: FlowEnd,
    pub to: FlowEnd,
    pub label: String,
    pub stroke: Stroke,
    pub tail: Tip,
    pub head: Tip,
    /// How many ranks it asks to span: 1, and one more for each extra dash.
    pub len: usize,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct FlowGroup {
    pub id: String,
    pub title: String,
    pub parent: Option<usize>,
    pub dir: Option<Dir>,
}

// ---- sequence diagrams ----

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Sequence {
    pub participants: Vec<Participant>,
    pub steps: Vec<Step>,
    pub autonumber: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Participant {
    pub id: String,
    pub label: String,
    pub actor: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Head {
    /// `->`: a line and no more.
    None,
    /// `->>`: a filled head.
    Filled,
    /// `-x`: a cross.
    Cross,
    /// `-)`: an open head, for what is not waited for.
    Open,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Block {
    Alt,
    Opt,
    Loop,
    Par,
    Critical,
    Break,
    Rect,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Place {
    LeftOf,
    RightOf,
    Over,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Step {
    Message { from: usize, to: usize, text: String, dashed: bool, head: Head, both: bool, activate: bool, deactivate: bool },
    Note { place: Place, a: usize, b: usize, text: String },
    Activate(usize),
    Deactivate(usize),
    /// A block opens (`alt`, `loop`, ...).
    Open { block: Block, label: String },
    /// A block's next part (`else`, `and`, `option`).
    Divide { label: String },
    Close,
}

// ---- state diagrams ----

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct States {
    pub dir: Dir,
    pub states: Vec<State>,
    pub edges: Vec<Transition>,
    pub notes: Vec<StateNote>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum StateKind {
    Plain,
    Start,
    End,
    Choice,
    Fork,
    Join,
    Composite,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct State {
    pub id: String,
    pub label: String,
    pub kind: StateKind,
    /// The composite state it is in.
    pub parent: Option<usize>,
    pub dir: Option<Dir>,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Transition {
    pub from: usize,
    pub to: usize,
    pub label: String,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct StateNote {
    pub of: usize,
    pub left: bool,
    pub text: String,
}

// ---- class diagrams ----

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Classes {
    pub dir: Dir,
    pub classes: Vec<Class>,
    pub relations: Vec<Relation>,
    pub notes: Vec<ClassNote>,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Class {
    pub id: String,
    pub label: String,
    pub stereotype: Option<String>,
    pub attributes: Vec<Member>,
    pub methods: Vec<Member>,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Member {
    pub text: String,
    /// `*`: abstract, set in italics.
    pub abstract_: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Marker {
    None,
    Arrow,
    /// Inheritance, realization: a hollow triangle.
    Triangle,
    /// Composition: a filled diamond.
    Diamond,
    /// Aggregation: a hollow one.
    DiamondHollow,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Relation {
    pub from: usize,
    pub to: usize,
    pub from_end: Marker,
    pub to_end: Marker,
    pub dashed: bool,
    pub label: String,
    pub from_card: String,
    pub to_card: String,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct ClassNote {
    pub of: Option<usize>,
    pub text: String,
}
