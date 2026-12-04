//! Mermaid diagrams, natively: read (`parse`), laid out (`layout`) and
//! drawn (`draw`, with gpui), with no browser and no script.
//!
//! - **Read**: the diagram's source, as a fenced block of markdown holds
//!   it, into a `Diagram`. The kinds read are the ones a document can
//!   then draw (`supported`): flowcharts (`flowchart`, `graph`), sequence
//!   diagrams, state diagrams and class diagrams.
//! - **Laid out**: a `Diagram` into a `Scene` -- shapes, lines and words
//!   at their places, in points from the scene's top left -- knowing
//!   nothing of what draws it but how wide words are (`Measure`).
//!   Colours are roles (`Role`), not values: a scene is the same in every
//!   theme, and may be kept.
//! - **Drawn**: a `Scene` painted into a gpui window (`draw::paint`,
//!   feature `gpui`), at a scale, in a palette.
//!
//! The reading and the laying out are plain Rust with no dependencies,
//! and are where the tests are.
//!
//! The look -- the sizes of boxes, the gaps between them, how an edge
//! leaves a node and curves to the next, the heads of arrows, where a
//! label sits -- is that of Pele (<https://pele.run>, MIT, © kepano),
//! whose lengths and proportions these layouts take; none of its code is
//! here.

/// Why a diagram could not be read.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

/// A diagram as read: what it is, with nothing yet of where things go.
#[derive(Clone, PartialEq, Debug)]
pub struct Diagram(pub(crate) Kind);

/// The kinds of diagram read.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Kind {
    Flow(model::Flow),
    Sequence(model::Sequence),
    State(model::States),
    Class(model::Classes),
}

impl Diagram {
    /// This diagram run downwards, where it is written to run across
    /// (`LR`, `RL`) -- its groups too: what a reader with less room
    /// across than it takes is given, there being more room down a page
    /// than across it. None for one that runs down already, or has no
    /// way it runs (a sequence).
    pub fn turned(&self) -> Option<Diagram> {
        use model::Dir;
        let across = |d: Dir| matches!(d, Dir::LR | Dir::RL);
        let down = |d: &mut Option<Dir>| {
            if d.is_some_and(across) {
                *d = Some(Dir::TB);
            }
        };
        let mut kind = self.0.clone();
        let dir = match &mut kind {
            Kind::Flow(f) => {
                f.groups.iter_mut().for_each(|g| down(&mut g.dir));
                &mut f.dir
            }
            Kind::State(s) => {
                s.states.iter_mut().for_each(|g| down(&mut g.dir));
                &mut s.dir
            }
            Kind::Class(c) => &mut c.dir,
            Kind::Sequence(_) => return None,
        };
        if !across(*dir) {
            return None;
        }
        *dir = Dir::TB;
        Some(Diagram(kind))
    }
}

/// Read a diagram's source (the text of a fenced `mermaid` block, with
/// or without its fences).
pub fn parse(src: &str) -> Result<Diagram, Error> {
    parse::parse(src).map(Diagram)
}

/// Can this source be drawn: is it of a kind that is read, and does it
/// read? What decides whether a document draws a diagram itself or
/// leaves it to a page.
pub fn supported(src: &str) -> bool {
    parse(src).is_ok()
}

/// How heavy words are set.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Weight {
    Regular,
    Bold,
}

/// The face words are set in: a size in points, and which of the faces
/// the drawer has (its text face, or its fixed one).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Font {
    pub size: f32,
    pub weight: Weight,
    pub italic: bool,
    pub mono: bool,
}

/// What laying out asks of whatever will draw: how wide words are, and
/// how tall a line of them.
pub trait Measure {
    fn width(&self, text: &str, font: Font) -> f32;
    fn line_height(&self, font: Font) -> f32;
}

/// A measure by rule of thumb, for tests and for callers that only want
/// to know a diagram reads: a rune 0.55 of its size wide (0.6 in the
/// fixed face), a line 1.3 of it tall.
pub struct Rough;

impl Measure for Rough {
    fn width(&self, text: &str, font: Font) -> f32 {
        text.chars().count() as f32 * font.size * if font.mono { 0.6 } else { 0.55 } * if font.weight == Weight::Bold { 1.05 } else { 1. }
    }
    fn line_height(&self, font: Font) -> f32 {
        font.size * 1.3
    }
}

/// How a diagram is laid out.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Options {
    /// The size its words are set at: the text's own.
    pub font_size: f32,
}

/// What a colour in a scene is for: resolved to a colour when it is
/// drawn, by the theme then in force.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Role {
    /// Words.
    Ink,
    /// Quieter words: an edge's label, a note.
    Dim,
    /// Lines: an edge and its head.
    Line,
    /// A node's fill.
    Node,
    /// A group's fill (a subgraph, a composite state, an `alt` block).
    Group,
    /// A note's fill.
    Note,
    /// What stands out: an actor's box, a start state.
    Accent,
    /// The paper the diagram is on: under a label that crosses a line.
    Paper,
    /// Outlines: a node's, a group's, a participant's, a note's. Quieter
    /// than `Line`, which is for what joins them.
    Border,
    /// What a diagram marks as critical.
    Critical,
}

/// A diagram laid out: its size, and what is in it, back to front, in
/// points from its top left.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Scene {
    pub width: f32,
    pub height: f32,
    pub items: Vec<Item>,
}

/// One thing in a scene.
#[derive(Clone, PartialEq, Debug)]
pub enum Item {
    /// A box, its corners rounded by `radius`.
    Rect { x: f32, y: f32, w: f32, h: f32, radius: f32, fill: Option<Role>, stroke: Option<Role>, width: f32, dashed: bool },
    /// An ellipse.
    Ellipse { cx: f32, cy: f32, rx: f32, ry: f32, fill: Option<Role>, stroke: Option<Role>, width: f32 },
    /// A line through `points` -- straight from each to the next, or,
    /// `curved`, a smooth curve through them -- closed into a shape or
    /// not (a diamond, an arrow's head, an edge).
    Path { points: Vec<(f32, f32)>, closed: bool, curved: bool, fill: Option<Role>, stroke: Option<Role>, width: f32, dashed: bool },
    /// A line of words, its top left at (`x`, `y`).
    Text { x: f32, y: f32, text: String, font: Font, color: Role },
}

/// Lay a diagram out.
pub fn layout(diagram: &Diagram, measure: &dyn Measure, options: &Options) -> Scene {
    layout::layout(diagram, measure, options).0
}

/// Where a layout put its boxes: for tests, which hold a layout to not
/// laying one box over another.
#[doc(hidden)]
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Boxes {
    /// Each node's box, as (x, y, w, h).
    pub nodes: Vec<(f32, f32, f32, f32)>,
    /// Each group's box, and which of `nodes` are in it.
    pub groups: Vec<((f32, f32, f32, f32), Vec<usize>)>,
}

/// `layout`, and where it put the boxes.
#[doc(hidden)]
pub fn layout_boxes(diagram: &Diagram, measure: &dyn Measure, options: &Options) -> (Scene, Boxes) {
    layout::layout(diagram, measure, options)
}

#[doc(hidden)]
pub mod curve;
#[cfg(feature = "gpui")]
pub mod draw;
mod layout;
mod model;
mod parse;
mod svg;

#[doc(hidden)]
pub use svg::svg;
