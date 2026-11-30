//! Class diagrams: a box for each class -- its name, then its
//! attributes, then its methods -- and the relations between them, each
//! end with its marker. The sizes are Pele's
//! (`diagrams/class/render.ts`).

use super::graph::{self, Shape};
use super::{edge, edge_label, gaps, Ctx, Label, Paint, Tip};
use crate::model::{Classes, Marker, Member};
use crate::{Boxes, Font, Item, Role, Scene};

/// A class's box, measured: its name and what is above it, and its two
/// lists.
struct Card {
    name: Label,
    stereotype: Label,
    attributes: Vec<Label>,
    methods: Vec<Label>,
    w: f32,
    title_h: f32,
    attributes_h: f32,
    methods_h: f32,
}

pub(super) fn layout(d: &Classes, ctx: &Ctx) -> (Scene, Boxes) {
    let u = ctx.u;
    let small = ctx.small();
    let tiny = Font { size: (ctx.size * 0.75).round().max(1.), ..ctx.base() };
    let member = |m: &Member| ctx.label(&m.text, Font { italic: m.abstract_, ..small }, None);
    let section = |rows: &[Label]| if rows.is_empty() { 10. * u } else { 12. * u + rows.iter().map(|r| r.h).sum::<f32>() };
    let cards: Vec<Card> = d
        .classes
        .iter()
        .map(|c| {
            let name = ctx.label(&c.label, ctx.bold(ctx.base()), None);
            let stereotype = ctx.label(&c.stereotype.as_ref().map_or(String::new(), |s| format!("«{s}»")), small, None);
            let attributes: Vec<Label> = c.attributes.iter().map(member).collect();
            let methods: Vec<Label> = c.methods.iter().map(member).collect();
            let widest = attributes.iter().chain(&methods).map(|l| l.w).fold(name.w.max(stereotype.w), f32::max);
            let title_h = 16. * u + if stereotype.is_empty() { 0. } else { stereotype.h } + name.h.max((ctx.size * 1.5).round());
            Card { w: (widest + 24. * u).max(64. * u), title_h, attributes_h: section(&attributes), methods_h: section(&methods), name, stereotype, attributes, methods }
        })
        .collect();
    let mut nodes: Vec<graph::Node> = cards.iter().map(|c| graph::Node { w: c.w, h: c.title_h + c.attributes_h + c.methods_h, shape: Shape::Rect(4. * u), cluster: None }).collect();
    let tip = |m: Marker| match m {
        Marker::None => Tip::None,
        Marker::Arrow => Tip::Arrow,
        Marker::Triangle => Tip::Triangle,
        Marker::Diamond => Tip::Diamond,
        Marker::DiamondHollow => Tip::DiamondHollow,
    };
    let edge_labels: Vec<Label> = d.relations.iter().map(|r| ctx.label(&r.label, small, Some(200. * u))).collect();
    let mut edges: Vec<graph::Edge> = d.relations.iter().zip(&edge_labels).map(|(r, l)| graph::Edge { from: graph::End::Node(r.from), to: graph::End::Node(r.to), label: if l.is_empty() { None } else { Some((l.w + 12. * u, l.h + 4. * u)) }, minlen: 1, trim: (tip(r.from_end).trim(u), tip(r.to_end).trim(u)) }).collect();
    let note_labels: Vec<Label> = d.notes.iter().map(|n| ctx.label(&n.text, small, Some(320. * u))).collect();
    let first_note = nodes.len();
    for (note, label) in d.notes.iter().zip(&note_labels) {
        if let Some(of) = note.of {
            edges.push(graph::Edge { from: graph::End::Node(of), to: graph::End::Node(nodes.len()), label: None, minlen: 1, trim: (0., 0.) });
        }
        nodes.push(graph::Node { w: label.w + 24. * u, h: label.h + 16. * u, shape: Shape::Rect(0.), cluster: None });
    }
    // cardinalities at both ends of an edge want a little more room between ranks
    let lettered = d.relations.iter().any(|r| !r.from_card.is_empty() || !r.to_card.is_empty());
    let g = graph::Graph { dir: d.dir, nodes, edges, clusters: Vec::new(), gaps: gaps(u, if lettered { 72. } else { 56. }, 20., 16.) };
    let laid = graph::lay(&g);

    let mut paint = Paint::new(3);
    let border = Some(Role::Border);
    for (i, route) in laid.edges.iter().enumerate() {
        let Some(r) = d.relations.get(i) else {
            // a note's tie
            edge(&mut paint.layers[0], route, Tip::None, Tip::None, u, true, u);
            continue;
        };
        edge(&mut paint.layers[0], route, tip(r.from_end), tip(r.to_end), u, r.dashed, u);
        if let Some(at) = route.label {
            edge_label(&mut paint.layers[1], &edge_labels[i], at, u);
        }
        // a cardinality beside its end of the line, clear of the marker there
        let n = route.points.len();
        if n < 2 {
            continue;
        }
        for (text, at, toward, marker) in [(&r.from_card, route.from, route.points[1.min(n - 1)], r.from_end), (&r.to_card, route.to, route.points[n.saturating_sub(2)], r.to_end)] {
            let label = ctx.label(text, tiny, None);
            if label.is_empty() {
                continue;
            }
            let (dx, dy) = (toward.0 - at.0, toward.1 - at.1);
            let len = (dx * dx + dy * dy).sqrt().max(0.01);
            let (dx, dy) = (dx / len, dy / len);
            let along = 10. * u + if marker == Marker::None { 0. } else { 6. * u };
            let aside = 8. * u + label.w / 2. * dy.abs() + label.h / 2. * dx.abs();
            label.centred(&mut paint.layers[1], at.0 + dx * along - dy * aside, at.1 + dy * along + dx * aside, Role::Dim);
        }
    }
    for (k, c) in laid.nodes.iter().enumerate() {
        let (w, h) = (g.nodes[k].w, g.nodes[k].h);
        let (l, t) = (c.0 - w / 2., c.1 - h / 2.);
        let out = &mut paint.layers[2];
        paint.boxes.nodes.push((l, t, w, h));
        if k >= first_note {
            let (r, b, f) = (l + w, t + h, 8. * u);
            out.push(Item::Path { points: vec![(l, t), (r - f, t), (r, t + f), (r, b), (l, b)], closed: true, curved: false, fill: Some(Role::Note), stroke: border, width: u, dashed: false });
            out.push(Item::Path { points: vec![(r - f, t), (r - f, t + f), (r, t + f)], closed: false, curved: false, fill: None, stroke: border, width: u, dashed: false });
            note_labels[k - first_note].centred(out, c.0, c.1, Role::Dim);
            continue;
        }
        let card = &cards[k];
        out.push(Item::Rect { x: l, y: t, w, h, radius: 4. * u, fill: Some(Role::Node), stroke: border, width: u, dashed: false });
        let mut y = t + 8. * u;
        if !card.stereotype.is_empty() {
            card.stereotype.centred(out, c.0, y + card.stereotype.h / 2., Role::Dim);
            y += card.stereotype.h;
        }
        card.name.centred(out, c.0, (y + t + card.title_h - 8. * u) / 2., Role::Ink);
        let mut y = t + card.title_h;
        for (rows, section_h) in [(&card.attributes, card.attributes_h), (&card.methods, card.methods_h)] {
            out.push(Item::Path { points: vec![(l, y), (l + w, y)], closed: false, curved: false, fill: None, stroke: border, width: u, dashed: false });
            let mut at = y + 6. * u;
            for row in rows {
                row.left(out, l + 12. * u, at, Role::Ink);
                at += row.h;
            }
            y += section_h;
        }
    }
    paint.finish(ctx)
}
