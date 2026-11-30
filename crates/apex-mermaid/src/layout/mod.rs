//! Laying out: a diagram into a scene.
//!
//! Flowcharts, state diagrams and class diagrams are graphs, and share
//! one layout (`graph`): each says how big its nodes are, and draws
//! them where the layout puts them. Sequence diagrams are a table of
//! lifelines and are laid out on their own.

mod class;
mod flow;
mod graph;
mod sequence;
mod state;

use crate::{Boxes, Diagram, Font, Item, Kind, Measure, Options, Role, Scene, Weight};

pub(crate) type P = (f32, f32);

pub(crate) fn layout(diagram: &Diagram, measure: &dyn Measure, options: &Options) -> (Scene, Boxes) {
    let size = if options.font_size.is_finite() && options.font_size > 0. { options.font_size } else { 13. };
    let ctx = Ctx { m: measure, size, u: size / 13. };
    match &diagram.0 {
        Kind::Flow(f) => flow::layout(f, &ctx),
        Kind::Sequence(s) => sequence::layout(s, &ctx),
        Kind::State(s) => state::layout(s, &ctx),
        Kind::Class(c) => class::layout(c, &ctx),
    }
}

/// What every layout works with: the measure, the size of the words,
/// and the unit every other length is a multiple of (a point, when the
/// words are 13 points: Pele's lengths are in pixels whatever the size of
/// the words, and at 13 these layouts are its own).
pub(crate) struct Ctx<'a> {
    pub m: &'a dyn Measure,
    pub size: f32,
    pub u: f32,
}

impl Ctx<'_> {
    /// The face of a node's words.
    pub fn base(&self) -> Font {
        Font { size: self.size, weight: Weight::Regular, italic: false, mono: false }
    }
    /// A step smaller: an edge's label, a note.
    pub fn small(&self) -> Font {
        Font { size: (self.size * 0.875).round().max(1.), ..self.base() }
    }
    pub fn bold(&self, font: Font) -> Font {
        Font { weight: Weight::Bold, ..font }
    }

    /// Words as lines, measured: broken where they say (`\n`), and, if
    /// `wrap` is given, between words where a line would be wider.
    pub fn label(&self, text: &str, font: Font, wrap: Option<f32>) -> Label {
        let mut lines = Vec::new();
        for line in text.split('\n') {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let w = self.m.width(line, font);
            match wrap {
                Some(max) if w > max => {
                    let mut cur = String::new();
                    for word in line.split_whitespace() {
                        let with = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
                        if !cur.is_empty() && self.m.width(&with, font) > max {
                            lines.push((cur.clone(), self.m.width(&cur, font)));
                            cur = word.to_string();
                        } else {
                            cur = with;
                        }
                    }
                    if !cur.is_empty() {
                        lines.push((cur.clone(), self.m.width(&cur, font)));
                    }
                }
                _ => lines.push((line.to_string(), w)),
            }
        }
        let lh = self.m.line_height(font);
        // one line stands in a taller box than it has among others (Pele: 1.5 of its size alone, 1.3 in a block)
        let h = if lines.len() == 1 { font.size * 1.5 } else { lines.len() as f32 * lh };
        Label { w: lines.iter().map(|l| l.1).fold(0., f32::max), h, lines, font, lh }
    }
}

/// Words measured: their lines, each with its width, and the box they
/// fill.
pub(crate) struct Label {
    pub lines: Vec<(String, f32)>,
    pub w: f32,
    pub h: f32,
    pub font: Font,
    pub lh: f32,
}

impl Label {
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }
    pub fn size(&self) -> P {
        (self.w, self.h)
    }
    /// Each line centred on `cx`, the lot centred on `cy`.
    pub fn centred(&self, out: &mut Vec<Item>, cx: f32, cy: f32, color: Role) {
        for (i, (text, w)) in self.lines.iter().enumerate() {
            out.push(Item::Text { x: cx - w / 2., y: cy - self.lines.len() as f32 * self.lh / 2. + i as f32 * self.lh, text: text.clone(), font: self.font, color });
        }
    }
    /// Each line from `x`, the label's box with its top at `y`.
    pub fn left(&self, out: &mut Vec<Item>, x: f32, y: f32, color: Role) {
        let top = y + (self.h - self.lines.len() as f32 * self.lh) / 2.;
        for (i, (text, _)) in self.lines.iter().enumerate() {
            out.push(Item::Text { x, y: top + i as f32 * self.lh, text: text.clone(), font: self.font, color });
        }
    }
}

/// A scene being made: layers, painted in order, so that what is put
/// down late in the laying out can still lie under what was put down
/// early.
pub(crate) struct Paint {
    pub layers: Vec<Vec<Item>>,
    pub boxes: Boxes,
}

impl Paint {
    pub fn new(layers: usize) -> Paint {
        Paint { layers: vec![Vec::new(); layers], boxes: Boxes::default() }
    }

    /// The scene: everything moved so that it starts a small margin from
    /// the top left, and the scene's size what then holds it all.
    pub fn finish(self, ctx: &Ctx) -> (Scene, Boxes) {
        let mut items: Vec<Item> = self.layers.into_iter().flatten().collect();
        let mut boxes = self.boxes;
        let mut b = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        let mut grow = |x0: f32, y0: f32, x1: f32, y1: f32| {
            if x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite() {
                b = (b.0.min(x0), b.1.min(y0), b.2.max(x1), b.3.max(y1));
            }
        };
        for item in &items {
            match item {
                Item::Rect { x, y, w, h, width, .. } => grow(x - width / 2., y - width / 2., x + w + width / 2., y + h + width / 2.),
                Item::Ellipse { cx, cy, rx, ry, width, .. } => grow(cx - rx - width / 2., cy - ry - width / 2., cx + rx + width / 2., cy + ry + width / 2.),
                Item::Path { points, closed, curved, width, .. } => {
                    for p in points {
                        grow(p.0 - width / 2., p.1 - width / 2., p.0 + width / 2., p.1 + width / 2.);
                    }
                    if *curved {
                        // a curve lies within its control points
                        for piece in crate::curve::beziers(points, *closed) {
                            for p in &piece[1..3] {
                                grow(p.0 - width / 2., p.1 - width / 2., p.0 + width / 2., p.1 + width / 2.);
                            }
                        }
                    }
                }
                Item::Text { x, y, text, font, .. } => grow(*x, *y, x + ctx.m.width(text, *font), y + ctx.m.line_height(*font)),
            }
        }
        if b.0 > b.2 {
            return (Scene::default(), boxes);
        }
        let margin = 8. * ctx.u;
        let (dx, dy) = (margin - b.0, margin - b.1);
        for item in &mut items {
            match item {
                Item::Rect { x, y, .. } | Item::Text { x, y, .. } => {
                    *x += dx;
                    *y += dy;
                }
                Item::Ellipse { cx, cy, .. } => {
                    *cx += dx;
                    *cy += dy;
                }
                Item::Path { points, .. } => {
                    for p in points {
                        *p = (p.0 + dx, p.1 + dy);
                    }
                }
            }
        }
        for r in boxes.nodes.iter_mut().chain(boxes.groups.iter_mut().map(|g| &mut g.0)) {
            r.0 += dx;
            r.1 += dy;
        }
        (Scene { width: b.2 - b.0 + 2. * margin, height: b.3 - b.1 + 2. * margin, items }, boxes)
    }
}

/// What a line ends in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Tip {
    None,
    /// A filled arrowhead.
    Arrow,
    /// An open one: two strokes.
    Open,
    Cross,
    Circle,
    /// A hollow triangle (inheritance).
    Triangle,
    /// A filled diamond (composition), or a hollow one (aggregation).
    Diamond,
    DiamondHollow,
}

impl Tip {
    /// How far a line is cut back from where it ends, for this to be
    /// drawn there (Pele's `markerTrim`, and its class markers').
    pub fn trim(self, u: f32) -> f32 {
        u * match self {
            Tip::None | Tip::Open => 0.,
            Tip::Arrow => 7.,
            Tip::Circle => 8.,
            Tip::Cross => 4.,
            Tip::Triangle => 12.,
            Tip::Diamond | Tip::DiamondHollow => 16.,
        }
    }
}

/// A marker with its tip at `at`, pointing the way `from` -> `at` runs.
pub(crate) fn tip(out: &mut Vec<Item>, kind: Tip, at: P, from: P, u: f32) {
    let len = ((at.0 - from.0).powi(2) + (at.1 - from.1).powi(2)).sqrt();
    if len < 0.001 || kind == Tip::None {
        return;
    }
    let (dx, dy) = ((at.0 - from.0) / len, (at.1 - from.1) / len);
    let (nx, ny) = (-dy, dx);
    let back = |along: f32, across: f32| (at.0 - dx * along * u + nx * across * u, at.1 - dy * along * u + ny * across * u);
    let line = Some(Role::Line);
    match kind {
        Tip::None => {}
        Tip::Arrow => out.push(Item::Path { points: vec![at, back(8., 3.36), back(8., -3.36)], closed: true, curved: false, fill: line, stroke: None, width: 0., dashed: false }),
        Tip::Open => out.push(Item::Path { points: vec![back(8., 4.), at, back(8., -4.)], closed: false, curved: false, fill: None, stroke: line, width: u, dashed: false }),
        Tip::Cross => {
            out.push(Item::Path { points: vec![back(7.5, 3.5), back(0.5, -3.5)], closed: false, curved: false, fill: None, stroke: line, width: u, dashed: false });
            out.push(Item::Path { points: vec![back(7.5, -3.5), back(0.5, 3.5)], closed: false, curved: false, fill: None, stroke: line, width: u, dashed: false });
        }
        Tip::Circle => {
            let c = back(4., 0.);
            out.push(Item::Ellipse { cx: c.0, cy: c.1, rx: 3.5 * u, ry: 3.5 * u, fill: line, stroke: None, width: 0. });
        }
        Tip::Triangle => out.push(Item::Path { points: vec![at, back(12., 6.), back(12., -6.)], closed: true, curved: false, fill: None, stroke: line, width: u, dashed: false }),
        Tip::Diamond | Tip::DiamondHollow => {
            let fill = if kind == Tip::Diamond { line } else { None };
            out.push(Item::Path { points: vec![at, back(8., 5.), back(16., 0.), back(8., -5.)], closed: true, curved: false, fill, stroke: line, width: u, dashed: false });
        }
    }
}

/// An edge as its layout routed it: the line, and the markers at its
/// two ends, each pointing at where the edge meets its node.
pub(crate) fn edge(out: &mut Vec<Item>, route: &graph::Route, tail: Tip, head: Tip, width: f32, dashed: bool, u: f32) {
    let n = route.points.len();
    if n < 2 {
        return;
    }
    out.push(Item::Path { points: route.points.clone(), closed: false, curved: n > 2, fill: None, stroke: Some(Role::Line), width, dashed });
    // the way the line runs into each end: from its cut-back end if it was cut back, else along its last step
    let toward = |end: P, cut: P, before: P| if (end.0 - cut.0).abs() + (end.1 - cut.1).abs() > 0.5 { cut } else { before };
    tip(out, head, route.to, toward(route.to, route.points[n - 1], route.points[n - 2]), u);
    tip(out, tail, route.from, toward(route.from, route.points[0], route.points[1]), u);
}

/// An edge's label where the layout left room for it: on paper, so that
/// a line crossing behind it does not run through the words.
pub(crate) fn edge_label(out: &mut Vec<Item>, label: &Label, at: P, u: f32) {
    if label.is_empty() {
        return;
    }
    out.push(Item::Rect { x: at.0 - label.w / 2. - 4. * u, y: at.1 - label.h / 2., w: label.w + 8. * u, h: label.h, radius: 3. * u, fill: Some(Role::Paper), stroke: None, width: 0., dashed: false });
    label.centred(out, at.0, at.1, Role::Ink);
}

/// The lengths Pele lays a graph out with, at this size of words.
pub(crate) fn gaps(u: f32, rank: f32, pad: f32, title: f32) -> graph::Gaps {
    graph::Gaps { node: 40. * u, edge: 16. * u, rank: rank * u, pad: pad * u, title: title * u, reach: 26. * u, u }
}

/// A cluster's box and its title, at the top left inside it.
pub(crate) fn cluster(out: &mut Vec<Item>, r: graph::R, title: &Label, pad: f32, u: f32) {
    out.push(Item::Rect { x: r.0, y: r.1, w: r.2, h: r.3, radius: 4. * u, fill: Some(Role::Group), stroke: Some(Role::Border), width: u, dashed: false });
    title.left(out, r.0 + pad - 6. * u, r.1 + 8. * u, Role::Dim);
}
