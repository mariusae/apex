//! State diagrams: states as rounded boxes, the start a dot and the end
//! a ringed one, composite states as boxes around their own states.
//! The sizes are Pele's (`diagrams/state/render.ts`).

use super::graph::{self, Shape};
use super::{edge, edge_label, gaps, Ctx, Label, Paint, Tip};
use crate::model::{Dir, StateKind, States};
use crate::{Boxes, Item, Role, Scene};

pub(super) fn layout(s: &States, ctx: &Ctx) -> (Scene, Boxes) {
    let u = ctx.u;
    let n = s.states.len();
    // a composite state with nothing in it is a state like any other
    let holds: Vec<bool> = (0..n).map(|i| s.states[i].kind == StateKind::Composite && s.states.iter().any(|c| c.parent == Some(i))).collect();
    let mut cluster_of = vec![None; n];
    let mut node_of = vec![None; n];
    let mut clusters = Vec::new();
    let mut titles: Vec<Label> = Vec::new();
    for i in 0..n {
        if holds[i] {
            cluster_of[i] = Some(clusters.len());
            let title = ctx.label(&s.states[i].label, ctx.base(), None);
            // (its parent is put right below, once every cluster has its number)
            clusters.push(graph::Cluster { parent: None, title: if title.is_empty() { (0., 0.) } else { (title.w + 12. * u, title.h) }, dir: s.states[i].dir });
            titles.push(title);
        }
    }
    for i in 0..n {
        if let Some(c) = cluster_of[i] {
            clusters[c].parent = s.states[i].parent.and_then(|p| cluster_of[p]);
        }
    }
    // how many transitions meet each state: a fork's bar is as long as they need
    let mut degree = vec![0usize; n];
    for e in &s.edges {
        degree[e.from] += 1;
        degree[e.to] += 1;
    }
    let across = |i: usize| {
        let mut p = s.states[i].parent;
        let mut dir = None;
        while let (Some(x), None) = (p, dir) {
            dir = s.states[x].dir;
            p = s.states[x].parent;
        }
        matches!(dir.unwrap_or(s.dir), Dir::TB | Dir::BT)
    };
    let mut nodes = Vec::new();
    let mut labels: Vec<Label> = Vec::new();
    let mut owner = Vec::new();
    for i in 0..n {
        if holds[i] {
            continue;
        }
        let st = &s.states[i];
        let label = ctx.label(&st.label, ctx.base(), Some(200. * u));
        let (w, h, shape) = match st.kind {
            StateKind::Start => (14. * u, 14. * u, Shape::Ellipse),
            StateKind::End => (18. * u, 18. * u, Shape::Ellipse),
            StateKind::Choice => (30. * u, 30. * u, Shape::Poly(vec![(0., -15. * u), (15. * u, 0.), (0., 15. * u), (-15. * u, 0.)])),
            StateKind::Fork | StateKind::Join => {
                let length = (40. * degree[i] as f32 + 16.).clamp(72., 320.) * u;
                if across(i) {
                    (length, 8. * u, Shape::Rect(0.))
                } else {
                    (8. * u, length, Shape::Rect(0.))
                }
            }
            _ => {
                let h = label.h.max(ctx.size * 1.5) + 20. * u;
                ((label.w + 32. * u).max(56. * u), h, Shape::Rect((10. * u).min(h / 2.)))
            }
        };
        node_of[i] = Some(nodes.len());
        nodes.push(graph::Node { w, h, shape, cluster: st.parent.and_then(|p| cluster_of[p]) });
        labels.push(label);
        owner.push(i);
    }
    let end = |i: usize| match (node_of[i], cluster_of[i]) {
        (Some(n), _) => graph::End::Node(n),
        (_, Some(c)) => graph::End::Cluster(c),
        _ => graph::End::Node(0),
    };
    let edge_labels: Vec<Label> = s.edges.iter().map(|e| ctx.label(&e.label, ctx.small(), Some(200. * u))).collect();
    let mut edges: Vec<graph::Edge> = s.edges.iter().zip(&edge_labels).map(|(e, l)| graph::Edge { from: end(e.from), to: end(e.to), label: if l.is_empty() { None } else { Some((l.w + 12. * u, l.h + 4. * u)) }, minlen: 1, trim: (0., Tip::Arrow.trim(u)) }).collect();
    // a note is a node of its own, tied to its state
    let note_labels: Vec<Label> = s.notes.iter().map(|n| ctx.label(&n.text, ctx.small(), Some(320. * u))).collect();
    let first_note = nodes.len();
    for (note, label) in s.notes.iter().zip(&note_labels) {
        let at = nodes.len();
        nodes.push(graph::Node { w: label.w + 24. * u, h: label.h + 16. * u, shape: Shape::Rect(0.), cluster: s.states[note.of].parent.and_then(|p| cluster_of[p]) });
        let (from, to) = if note.left { (graph::End::Node(at), end(note.of)) } else { (end(note.of), graph::End::Node(at)) };
        edges.push(graph::Edge { from, to, label: None, minlen: 1, trim: (0., 0.) });
    }
    let g = graph::Graph { dir: s.dir, nodes, edges, clusters, gaps: gaps(u, 44., 16., 28.) };
    let laid = graph::lay(&g);

    let mut paint = Paint::new(4);
    let (line, border) = (Some(Role::Line), Some(Role::Border));
    // outer composite states under the ones they hold
    let depth = |mut c: usize| {
        let mut d = 0;
        while let Some(p) = g.clusters[c].parent {
            c = p;
            d += 1;
            if d > g.clusters.len() {
                break;
            }
        }
        d
    };
    let mut order: Vec<usize> = (0..g.clusters.len()).collect();
    order.sort_by_key(|c| depth(*c));
    for c in order {
        let r = laid.clusters[c];
        let out = &mut paint.layers[0];
        out.push(Item::Rect { x: r.0, y: r.1, w: r.2, h: r.3, radius: 10. * u, fill: Some(Role::Group), stroke: border, width: u, dashed: false });
        if !titles[c].is_empty() {
            // the title in a band of its own, ruled off
            let band = titles[c].h + 12. * u;
            out.push(Item::Path { points: vec![(r.0, r.1 + band), (r.0 + r.2, r.1 + band)], closed: false, curved: false, fill: None, stroke: border, width: u, dashed: false });
            titles[c].left(out, r.0 + 10. * u, r.1 + 6. * u, Role::Ink);
        }
    }
    for (c, r) in laid.clusters.iter().enumerate() {
        let inside = |i: usize| {
            let mut p = s.states[i].parent;
            while let Some(x) = p {
                if cluster_of[x] == Some(c) {
                    return true;
                }
                p = s.states[x].parent;
            }
            false
        };
        paint.boxes.groups.push((*r, (0..owner.len()).filter(|k| inside(owner[*k])).collect()));
    }
    for (i, route) in laid.edges.iter().enumerate() {
        let note = i >= s.edges.len();
        edge(&mut paint.layers[1], route, Tip::None, if note { Tip::None } else { Tip::Arrow }, u, note, u);
        if let (Some(at), Some(label)) = (route.label, edge_labels.get(i)) {
            edge_label(&mut paint.layers[2], label, at, u);
        }
    }
    for (k, c) in laid.nodes.iter().enumerate() {
        let (w, h) = (g.nodes[k].w, g.nodes[k].h);
        let out = &mut paint.layers[3];
        paint.boxes.nodes.push((c.0 - w / 2., c.1 - h / 2., w, h));
        if k >= first_note {
            // a sheet with its corner folded
            let (l, t, r, b, f) = (c.0 - w / 2., c.1 - h / 2., c.0 + w / 2., c.1 + h / 2., 8. * u);
            out.push(Item::Path { points: vec![(l, t), (r - f, t), (r, t + f), (r, b), (l, b)], closed: true, curved: false, fill: Some(Role::Note), stroke: border, width: u, dashed: false });
            out.push(Item::Path { points: vec![(r - f, t), (r - f, t + f), (r, t + f)], closed: false, curved: false, fill: None, stroke: border, width: u, dashed: false });
            note_labels[k - first_note].centred(out, c.0, c.1, Role::Dim);
            continue;
        }
        match s.states[owner[k]].kind {
            StateKind::Start => out.push(Item::Ellipse { cx: c.0, cy: c.1, rx: 7. * u, ry: 7. * u, fill: line, stroke: None, width: 0. }),
            StateKind::End => {
                out.push(Item::Ellipse { cx: c.0, cy: c.1, rx: 8.5 * u, ry: 8.5 * u, fill: Some(Role::Paper), stroke: line, width: u });
                out.push(Item::Ellipse { cx: c.0, cy: c.1, rx: 5. * u, ry: 5. * u, fill: line, stroke: None, width: 0. });
            }
            StateKind::Choice => out.push(Item::Path { points: vec![(c.0, c.1 - h / 2.), (c.0 + w / 2., c.1), (c.0, c.1 + h / 2.), (c.0 - w / 2., c.1)], closed: true, curved: false, fill: Some(Role::Node), stroke: border, width: u, dashed: false }),
            StateKind::Fork | StateKind::Join => out.push(Item::Rect { x: c.0 - w / 2., y: c.1 - h / 2., w, h, radius: 2. * u, fill: line, stroke: None, width: 0., dashed: false }),
            _ => {
                out.push(Item::Rect { x: c.0 - w / 2., y: c.1 - h / 2., w, h, radius: (10. * u).min(h / 2.), fill: Some(Role::Node), stroke: border, width: u, dashed: false });
                labels[k].centred(out, c.0, c.1, Role::Ink);
            }
        }
    }
    paint.finish(ctx)
}
