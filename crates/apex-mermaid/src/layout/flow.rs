//! Flowcharts: each node sized for its shape and words, the graph laid
//! out, and each shape drawn where it was put.

use super::graph::{self, Shape};
use super::{cluster, edge, edge_label, gaps, Ctx, Label, Paint, Tip};
use crate::model::{Flow, FlowEnd, NodeShape, Stroke};
use crate::{Boxes, Item, Role, Scene};

/// A node's size for its words (`tw` by `th`), how far down from its
/// centre its words sit, and the outline edges end on. The sizes are
/// Pele's (`svg/shapes.ts`).
fn size(shape: NodeShape, tw: f32, th: f32, u: f32) -> (f32, f32, f32, Shape) {
    let (px, py) = (18. * u, 12. * u);
    let h = th + 2. * py;
    match shape {
        NodeShape::Rect => ((tw + 2. * px).max(2. * px + 12. * u), h, 0., Shape::Rect(4. * u)),
        NodeShape::Round => ((tw + 2. * px).max(2. * px + 12. * u), h, 0., Shape::Rect((12. * u).min(h / 2.))),
        NodeShape::Stadium => (tw + h * 0.5 + 2. * px - 8. * u, h, 0., Shape::Rect(h / 2.)),
        NodeShape::Subroutine => (tw + 2. * px + 16. * u, h, 0., Shape::Rect(4. * u)),
        NodeShape::Cylinder => {
            let w = (tw + 2. * px).max(56. * u);
            let ry = (w / 14.).clamp(6. * u, 12. * u);
            (w, h + 2. * ry, ry / 2., Shape::Rect(0.))
        }
        NodeShape::Circle => {
            let d = ((tw * tw + th * th).sqrt() + 16. * u).max(44. * u);
            (d, d, 0., Shape::Ellipse)
        }
        NodeShape::DoubleCircle => {
            let d = ((tw * tw + th * th).sqrt() + 26. * u).max(54. * u);
            (d, d, 0., Shape::Ellipse)
        }
        NodeShape::Diamond => {
            let (a, b) = (tw + 16. * u, th + 8. * u);
            let (w, h) = (a + 1.6 * b, a / 1.6 + b);
            (w, h, 0., Shape::Poly(outline(shape, w, h)))
        }
        NodeShape::Flag => {
            let w = tw + 2. * px + h / 4.;
            (w, h, 0., Shape::Rect(0.))
        }
        NodeShape::Hexagon | NodeShape::Lean | NodeShape::LeanBack | NodeShape::Trapezoid | NodeShape::TrapezoidInv => {
            let w = tw + 2. * px + h / 2.;
            (w, h, 0., Shape::Poly(outline(shape, w, h)))
        }
    }
}

/// The corners of the shapes that are drawn as polygons, about their
/// centre.
fn outline(shape: NodeShape, w: f32, h: f32) -> Vec<(f32, f32)> {
    let (x, y, s) = (w / 2., h / 2., h / 4.);
    match shape {
        NodeShape::Diamond => vec![(0., -y), (x, 0.), (0., y), (-x, 0.)],
        NodeShape::Hexagon => vec![(-x + s, -y), (x - s, -y), (x, 0.), (x - s, y), (-x + s, y), (-x, 0.)],
        NodeShape::Flag => vec![(-x, -y), (x, -y), (x, y), (-x, y), (-x + s, 0.)],
        NodeShape::Lean => vec![(-x + s, -y), (x, -y), (x - s, y), (-x, y)],
        NodeShape::LeanBack => vec![(-x, -y), (x - s, -y), (x, y), (-x + s, y)],
        NodeShape::Trapezoid => vec![(-x + s, -y), (x - s, -y), (x, y), (-x, y)],
        NodeShape::TrapezoidInv => vec![(-x, -y), (x, -y), (x - s, y), (-x + s, y)],
        _ => vec![(-x, -y), (x, -y), (x, y), (-x, y)],
    }
}

fn draw(out: &mut Vec<Item>, shape: NodeShape, c: (f32, f32), w: f32, h: f32, u: f32) {
    let (fill, stroke) = (Some(Role::Node), Some(Role::Border));
    let rect = |radius: f32| Item::Rect { x: c.0 - w / 2., y: c.1 - h / 2., w, h, radius, fill, stroke, width: u, dashed: false };
    match shape {
        NodeShape::Rect => out.push(rect(4. * u)),
        NodeShape::Round => out.push(rect((12. * u).min(h / 2.))),
        NodeShape::Stadium => out.push(rect(h / 2.)),
        NodeShape::Subroutine => {
            out.push(rect(4. * u));
            for x in [c.0 - w / 2. + 8. * u, c.0 + w / 2. - 8. * u] {
                out.push(Item::Path { points: vec![(x, c.1 - h / 2.), (x, c.1 + h / 2.)], closed: false, curved: false, fill: None, stroke, width: u, dashed: false });
            }
        }
        NodeShape::Cylinder => {
            let (rx, ry) = (w / 2., (w / 14.).clamp(6. * u, 12. * u));
            let (top, bottom) = (c.1 - h / 2. + ry, c.1 + h / 2. - ry);
            // the body: down the sides and round the bottom, then the lid on it
            let arc = |cy: f32, from: f32, to: f32| (0..=16).map(move |i| from + (to - from) * i as f32 / 16.).map(move |a: f32| (c.0 + rx * a.cos(), cy + ry * a.sin()));
            let pi = std::f32::consts::PI;
            let mut body: Vec<(f32, f32)> = arc(top, pi, 2. * pi).collect();
            body.extend(arc(bottom, 0., pi));
            out.push(Item::Path { points: body, closed: true, curved: false, fill, stroke, width: u, dashed: false });
            out.push(Item::Path { points: arc(top, 0., pi).collect(), closed: false, curved: false, fill: None, stroke, width: u, dashed: false });
        }
        NodeShape::Circle => out.push(Item::Ellipse { cx: c.0, cy: c.1, rx: w / 2., ry: h / 2., fill, stroke, width: u }),
        NodeShape::DoubleCircle => {
            out.push(Item::Ellipse { cx: c.0, cy: c.1, rx: w / 2., ry: h / 2., fill, stroke, width: u });
            out.push(Item::Ellipse { cx: c.0, cy: c.1, rx: w / 2. - 5. * u, ry: h / 2. - 5. * u, fill: None, stroke, width: u });
        }
        _ => out.push(Item::Path { points: outline(shape, w, h).into_iter().map(|p| (p.0 + c.0, p.1 + c.1)).collect(), closed: true, curved: false, fill, stroke, width: u, dashed: false }),
    }
}

/// A flowchart measured: its words, and the graph of boxes they make.
struct Sized {
    labels: Vec<Label>,
    dys: Vec<f32>,
    titles: Vec<Label>,
    edge_labels: Vec<Label>,
    g: graph::Graph,
}

fn tip(t: crate::model::Tip) -> Tip {
    match t {
        crate::model::Tip::None => Tip::None,
        crate::model::Tip::Arrow => Tip::Arrow,
        crate::model::Tip::Cross => Tip::Cross,
        crate::model::Tip::Circle => Tip::Circle,
    }
}

fn sized(f: &Flow, ctx: &Ctx) -> Sized {
    let u = ctx.u;
    let wrap = Some(200. * u);
    let labels: Vec<Label> = f.nodes.iter().map(|n| ctx.label(&n.label, ctx.base(), wrap)).collect();
    let mut dys = Vec::new();
    let mut nodes = Vec::new();
    for (n, l) in f.nodes.iter().zip(&labels) {
        let (w, h, dy, shape) = size(n.shape, l.w, if l.is_empty() { 0. } else { l.h }, u);
        dys.push(dy);
        nodes.push(graph::Node { w, h, shape, cluster: n.group });
    }
    let titles: Vec<Label> = f.groups.iter().map(|g| ctx.label(&g.title, ctx.base(), None)).collect();
    let clusters = f.groups.iter().zip(&titles).map(|(g, t)| graph::Cluster { parent: g.parent, title: if t.is_empty() { (0., 0.) } else { t.size() }, dir: g.dir }).collect();
    let edge_labels: Vec<Label> = f.edges.iter().map(|e| ctx.label(&e.label, ctx.small(), wrap)).collect();
    let end = |e: FlowEnd| match e {
        FlowEnd::Node(n) => graph::End::Node(n),
        FlowEnd::Group(g) => graph::End::Cluster(g),
    };
    let edges = f
        .edges
        .iter()
        .zip(&edge_labels)
        .map(|(e, l)| graph::Edge { from: end(e.from), to: end(e.to), label: if l.is_empty() { None } else { Some((l.w + 12. * u, l.h + 4. * u)) }, minlen: e.len, trim: if e.stroke == Stroke::Invisible { (0., 0.) } else { (tip(e.tail).trim(u), tip(e.head).trim(u)) } })
        .collect();
    let g = graph::Graph { dir: f.dir, nodes, edges, clusters, gaps: gaps(u, 48., 20., 16.) };
    Sized { labels, dys, titles, edge_labels, g }
}

pub(super) fn layout(f: &Flow, ctx: &Ctx) -> (Scene, Boxes) {
    let u = ctx.u;
    let Sized { labels, dys, titles, edge_labels, g } = sized(f, ctx);
    let laid = graph::lay(&g);

    // back to front: groups, edges, their labels, nodes
    let mut paint = Paint::new(4);
    // a group inside another is drawn after it
    let depth = |mut c: usize| {
        let mut d = 0;
        while let Some(p) = f.groups[c].parent {
            c = p;
            d += 1;
            if d > f.groups.len() {
                break;
            }
        }
        d
    };
    let mut order: Vec<usize> = (0..f.groups.len()).collect();
    order.sort_by_key(|c| depth(*c));
    for c in order {
        cluster(&mut paint.layers[0], laid.clusters[c], &titles[c], g.gaps.pad, u);
    }
    for (c, _) in f.groups.iter().enumerate() {
        let inside = |mut at: Option<usize>| {
            let mut hops = 0;
            while let Some(x) = at {
                if x == c {
                    return true;
                }
                at = f.groups[x].parent;
                hops += 1;
                if hops > f.groups.len() {
                    break;
                }
            }
            false
        };
        paint.boxes.groups.push((laid.clusters[c], (0..f.nodes.len()).filter(|n| inside(f.nodes[*n].group)).collect()));
    }
    for (i, e) in f.edges.iter().enumerate() {
        let route = &laid.edges[i];
        if e.stroke != Stroke::Invisible {
            edge(&mut paint.layers[1], route, tip(e.tail), tip(e.head), if e.stroke == Stroke::Thick { 2.5 * u } else { u }, e.stroke == Stroke::Dotted, u);
        }
        if let Some(at) = route.label {
            edge_label(&mut paint.layers[2], &edge_labels[i], at, u);
        }
    }
    for (n, node) in f.nodes.iter().enumerate() {
        let (c, w, h) = (laid.nodes[n], g.nodes[n].w, g.nodes[n].h);
        draw(&mut paint.layers[3], node.shape, c, w, h, u);
        labels[n].centred(&mut paint.layers[3], c.0, c.1 + dys[n], Role::Ink);
        paint.boxes.nodes.push((c.0 - w / 2., c.1 - h / 2., w, h));
    }
    paint.finish(ctx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Kind, Rough};

    /// Every flowchart of the corpus, measured and laid out.
    fn corpus() -> Vec<(String, graph::Graph, graph::Laid)> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
        let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
        files.sort();
        let ctx = Ctx { m: &Rough, size: 13., u: 1. };
        let mut out = Vec::new();
        for file in files {
            if let Ok(Kind::Flow(f)) = crate::parse::parse(&std::fs::read_to_string(&file).unwrap()) {
                let g = sized(&f, &ctx).g;
                let laid = graph::lay(&g);
                out.push((file.file_name().unwrap().to_string_lossy().to_string(), g, laid));
            }
        }
        assert!(out.len() > 30);
        out
    }

    /// The level stretches of a route: where it runs across the flow.
    fn runs(points: &[(f32, f32)], horiz: bool) -> Vec<(f32, f32, f32)> {
        let mut out: Vec<(f32, f32, f32)> = Vec::new();
        for w in points.windows(2) {
            let ((a, la), (b, lb)) = if horiz { ((w[0].1, w[0].0), (w[1].1, w[1].0)) } else { (w[0], w[1]) };
            if (la - lb).abs() < 0.01 && (a - b).abs() > 0.5 {
                match out.last_mut() {
                    Some(last) if (last.0 - la).abs() < 0.01 => (last.1, last.2) = (last.1.min(a.min(b)), last.2.max(a.max(b))),
                    _ => out.push((la, a.min(b), a.max(b))),
                }
            }
        }
        out.retain(|r| r.2 - r.1 > 6.);
        out
    }

    #[test]
    fn no_two_edges_of_the_corpus_run_along_one_level() {
        let mut wrong = Vec::new();
        for (name, g, laid) in corpus() {
            let horiz = matches!(g.dir, crate::model::Dir::LR | crate::model::Dir::RL);
            let all: Vec<Vec<(f32, f32, f32)>> = laid.edges.iter().map(|r| runs(&r.points, horiz)).collect();
            for i in 0..all.len() {
                for j in i + 1..all.len() {
                    for p in &all[i] {
                        for q in &all[j] {
                            if (p.0 - q.0).abs() < 3. && p.1 < q.2 - 1. && q.1 < p.2 - 1. {
                                wrong.push(format!("{name}: edges {i} and {j} share a level: {p:?} {q:?}"));
                            }
                        }
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn no_edge_of_the_corpus_crosses_a_group_it_has_no_end_in() {
        let mut wrong = Vec::new();
        for (name, g, laid) in corpus() {
            let around = |mut c: Option<usize>| {
                let mut all = Vec::new();
                while let Some(x) = c {
                    all.push(x);
                    c = g.clusters[x].parent;
                }
                all
            };
            let of = |e: graph::End| match e {
                graph::End::Node(n) => around(g.nodes[n].cluster),
                graph::End::Cluster(c) => around(Some(c)),
            };
            for (i, e) in g.edges.iter().enumerate() {
                let mine: Vec<usize> = of(e.from).into_iter().chain(of(e.to)).collect();
                for (c, r) in laid.clusters.iter().enumerate() {
                    if mine.contains(&c) {
                        continue;
                    }
                    let inside = |p: (f32, f32)| p.0 > r.0 + 1. && p.0 < r.0 + r.2 - 1. && p.1 > r.1 + 1. && p.1 < r.1 + r.3 - 1.;
                    let crossing = laid.edges[i].points.windows(2).any(|w| (0..=8).any(|s| inside((w[0].0 + (w[1].0 - w[0].0) * s as f32 / 8., w[0].1 + (w[1].1 - w[0].1) * s as f32 / 8.))));
                    if crossing {
                        wrong.push(format!("{name}: edge {i} crosses group {c}"));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
