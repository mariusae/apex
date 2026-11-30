//! Sequence diagrams: participants across the top (and again along the
//! bottom), a lifeline under each, and the messages, notes and blocks
//! in order down the page. The lifelines are as far apart as the widest
//! thing between them needs. The spacing is Pele's
//! (`diagrams/sequence/render.ts`).

use super::{tip, Ctx, Label, Paint, Tip};
use crate::model::{Block, Head, Place, Sequence, Step};
use crate::{Boxes, Font, Item, Role, Scene};

const RECTS: usize = 0;
const LIFELINES: usize = 1;
const ACTIVATIONS: usize = 2;
const FRAMES: usize = 3;
const EDGES: usize = 4;
const LABELS: usize = 5;
const NOTES: usize = 6;
const ACTORS: usize = 7;

/// What a step draws, sized before anything is placed.
enum View {
    Line { a: usize, b: usize, label: Label },
    Own { a: usize, label: Label },
    Note { a: usize, b: usize, place: Place, label: Label, x: f32, w: f32 },
}

/// A block's frame: how far it reaches, found from what is in it.
struct Frame {
    block: Block,
    x0: f32,
    x1: f32,
    top: f32,
    title: Label,
    tab: f32,
    /// The words of each part after the first, and where its line is.
    parts: Vec<Label>,
    lines: Vec<f32>,
}

pub(super) fn layout(s: &Sequence, ctx: &Ctx) -> (Scene, Boxes) {
    let u = ctx.u;
    let mut paint = Paint::new(8);
    let n = s.participants.len();
    if n == 0 {
        return paint.finish(ctx);
    }
    let small = ctx.small();
    let tiny = Font { size: (ctx.size * 0.75).round().max(1.), ..ctx.base() };
    let border = Some(Role::Border);
    let line = Some(Role::Line);

    // ---- participants ----
    let names: Vec<Label> = s.participants.iter().map(|p| ctx.label(&p.label, ctx.base(), None)).collect();
    let min_h = (ctx.size * 1.5).round() + 20. * u;
    let sizes: Vec<(f32, f32)> = s.participants.iter().zip(&names).map(|(p, l)| if p.actor { ((40. * u).max(l.w + 8. * u), 34. * u + if l.is_empty() { 0. } else { 4. * u + l.h }) } else { ((64. * u).max(l.w + 32. * u), min_h.max(l.h + 20. * u)) }).collect();

    // ---- what each step draws, and how far apart it wants its lifelines ----
    let mut number = 0;
    let mut numbers: Vec<Option<Label>> = Vec::new();
    let mut views: Vec<Option<View>> = Vec::new();
    let mut needs: Vec<(usize, usize, f32)> = Vec::new();
    let mut need = |lo: isize, hi: isize, w: f32| {
        if lo >= 0 && (hi as usize) < n {
            needs.push((lo as usize, hi as usize, w));
        }
    };
    for step in &s.steps {
        let mut badge = None;
        views.push(match step {
            Step::Note { place, a, b, text } => {
                let label = ctx.label(text, small, None);
                let w = label.w + 20. * u;
                let (a, b) = (*a.min(b), *a.max(b));
                let (ia, ib) = (a as isize, b as isize);
                match place {
                    Place::LeftOf => need(ia - 1, ia, w + 30. * u),
                    Place::RightOf => need(ia, ia + 1, w + 30. * u),
                    Place::Over if a == b => {
                        need(ia - 1, ia, w / 2. + 10. * u);
                        need(ia, ia + 1, w / 2. + 10. * u);
                    }
                    Place::Over => need(ia, ib, w - 32. * u),
                }
                Some(View::Note { a, b, place: *place, label, x: 0., w })
            }
            Step::Message { from, to, text, .. } => {
                let label = ctx.label(text, small, None);
                let mut bw = 0.;
                if s.autonumber {
                    number += 1;
                    let l = ctx.label(&number.to_string(), tiny, None);
                    bw = (16. * u).max(l.w + 8. * u);
                    badge = Some(l);
                }
                if from == to {
                    need(*from as isize, *from as isize + 1, 28. * u + 8. * u + label.w + 16. * u + 10. * u + bw);
                    Some(View::Own { a: *from, label })
                } else {
                    need(*from.min(to) as isize, *from.max(to) as isize, label.w + 24. * u + 10. * u + bw);
                    Some(View::Line { a: *from, b: *to, label })
                }
            }
            _ => None,
        });
        numbers.push(badge);
    }

    // ---- lifelines: each gap what its neighbours need, then what spans several shared out ----
    let mut gaps: Vec<f32> = (0..n - 1).map(|i| sizes[i].0 / 2. + sizes[i + 1].0 / 2. + 40. * u).collect();
    for &(lo, hi, w) in &needs {
        if hi == lo + 1 {
            gaps[lo] = gaps[lo].max(w);
        }
    }
    let mut spans: Vec<(usize, usize, f32)> = needs.iter().copied().filter(|(lo, hi, _)| hi - lo > 1).collect();
    spans.sort_by(|p, q| (p.1 - p.0).cmp(&(q.1 - q.0)).then(p.0.cmp(&q.0)).then(q.2.total_cmp(&p.2)));
    for (lo, hi, w) in spans {
        let total: f32 = gaps[lo..hi].iter().sum();
        if total < w {
            let share = (w - total) / (hi - lo) as f32;
            for g in &mut gaps[lo..hi] {
                *g += share;
            }
        }
    }
    let mut xs = vec![0f32; n];
    for i in 1..n {
        xs[i] = xs[i - 1] + gaps[i - 1];
    }

    // ---- frames: as wide as what they hold ----
    let mut frames: Vec<Frame> = Vec::new();
    let mut frame_at: Vec<Option<usize>> = vec![None; s.steps.len()];
    let mut open: Vec<usize> = Vec::new();
    for (i, step) in s.steps.iter().enumerate() {
        match step {
            Step::Open { block, .. } => {
                frame_at[i] = Some(frames.len());
                open.push(frames.len());
                frames.push(Frame { block: *block, x0: f32::MAX, x1: f32::MIN, top: 0., title: ctx.label("", small, None), tab: 0., parts: Vec::new(), lines: Vec::new() });
            }
            Step::Divide { .. } => frame_at[i] = open.last().copied(),
            Step::Close => {
                let Some(f) = open.pop() else { continue };
                frame_at[i] = Some(f);
                if frames[f].x0 > frames[f].x1 {
                    (frames[f].x0, frames[f].x1) = (xs[0] - 20. * u, xs[n - 1] + 20. * u);
                }
                if frames[f].block != Block::Rect {
                    let kind = ctx.label(kind_word(frames[f].block), ctx.bold(tiny), None);
                    frames[f].tab = kind.w + 14. * u;
                    // the words of its parts, in brackets; a frame grows to hold them
                    let mut k = 0;
                    for (j, st) in s.steps.iter().enumerate().take(i) {
                        let words = match st {
                            Step::Open { label, .. } | Step::Divide { label } if frame_at[j] == Some(f) => label,
                            _ => continue,
                        };
                        let tab = if k == 0 { frames[f].tab + 8. * u } else { 0. };
                        let room = frames[f].x1 - frames[f].x0 - 16. * u - tab;
                        let label = if words.is_empty() { ctx.label("", small, None) } else { ctx.label(&format!("[{words}]"), small, Some(room.max(240. * u))) };
                        if label.w > room {
                            frames[f].x1 += label.w - room;
                        }
                        if k == 0 {
                            frames[f].title = label;
                        } else {
                            frames[f].parts.push(label);
                        }
                        k += 1;
                    }
                }
                if let Some(&p) = open.last() {
                    frames[p].x0 = frames[p].x0.min(frames[f].x0 - 10. * u);
                    frames[p].x1 = frames[p].x1.max(frames[f].x1 + 10. * u);
                }
            }
            _ => {}
        }
        let badge = numbers[i].as_ref().map_or(0., |l| (16. * u).max(l.w + 8. * u));
        let reach = match &mut views[i] {
            Some(View::Note { a, b, place, label, x, w }) => {
                match place {
                    Place::LeftOf => *x = xs[*a] - 10. * u - *w,
                    Place::RightOf => *x = xs[*a] + 10. * u,
                    Place::Over if a == b => *x = xs[*a] - *w / 2.,
                    Place::Over => {
                        let (lo, hi) = (xs[*a] - 16. * u, xs[*b] + 16. * u);
                        *w = (hi - lo).max(label.w + 20. * u);
                        *x = (lo + hi - *w) / 2.;
                    }
                }
                Some((*x, *x + *w))
            }
            Some(View::Own { a, label }) => Some((xs[*a], xs[*a] + 10. * u + 28. * u + 8. * u + label.w + badge)),
            Some(View::Line { a, b, .. }) => Some((xs[*a].min(xs[*b]), xs[*a].max(xs[*b]))),
            None => None,
        };
        if let (Some((x0, x1)), Some(&f)) = (reach, open.last()) {
            frames[f].x0 = frames[f].x0.min(x0 - 20. * u);
            frames[f].x1 = frames[f].x1.max(x1 + 20. * u);
        }
    }

    // ---- down the page ----
    let row_h = sizes.iter().map(|s| s.1).fold(0., f32::max);
    let crosses = |x0: f32, x1: f32| xs.iter().any(|x| *x > x0 && *x < x1);
    // a label over a lifeline stands on paper
    let backed = |out: &mut Vec<Item>, label: &Label, cx: f32, cy: f32, color: Role| {
        if label.is_empty() {
            return;
        }
        let l = cx - label.w / 2.;
        if crosses(l, l + label.w) {
            out.push(Item::Rect { x: l - 3. * u, y: cy - label.h / 2. + 2. * u, w: label.w + 6. * u, h: label.h - 4. * u, radius: 3. * u, fill: Some(Role::Paper), stroke: None, width: 0., dashed: false });
        }
        label.centred(out, cx, cy, color);
    };
    let mut acts: Vec<Vec<f32>> = vec![Vec::new(); n];
    let left_edge = |acts: &[Vec<f32>], c: usize, extra: usize| if acts[c].len() + extra > 0 { xs[c] - 5. * u } else { xs[c] };
    let right_edge = |acts: &[Vec<f32>], c: usize, extra: usize| {
        let depth = acts[c].len() + extra;
        if depth > 0 {
            xs[c] + 5. * u + (depth - 1) as f32 * 4. * u
        } else {
            xs[c]
        }
    };
    let end_activation = |paint: &mut Paint, acts: &mut [Vec<f32>], c: usize, end: f32| -> f32 {
        let Some(start) = acts[c].pop() else { return end };
        let bottom = end.max(start + 14. * u);
        // deeper ones first, so that an outer bar lies under the bars it holds
        paint.layers[ACTIVATIONS].insert(0, Item::Rect { x: xs[c] - 5. * u + acts[c].len() as f32 * 4. * u, y: start, w: 10. * u, h: bottom - start, radius: 2. * u, fill: Some(Role::Node), stroke: border, width: u, dashed: false });
        bottom
    };
    let mut stack: Vec<usize> = Vec::new();
    let mut y = row_h + 6. * u;
    for (i, step) in s.steps.iter().enumerate() {
        match step {
            Step::Activate(c) => acts[*c].push(y),
            Step::Deactivate(c) => {
                if !acts[*c].is_empty() {
                    y = y.max(end_activation(&mut paint, &mut acts, *c, y));
                }
            }
            Step::Open { .. } => {
                let Some(f) = frame_at[i] else { continue };
                stack.push(f);
                if frames[f].block == Block::Rect {
                    frames[f].top = y + 8. * u;
                    y = frames[f].top;
                } else {
                    frames[f].top = y + 12. * u;
                    y = frames[f].top + (20. * u).max(frames[f].title.h + 2. * u);
                }
            }
            Step::Divide { .. } => {
                let Some(f) = frame_at[i] else { continue };
                let k = frames[f].lines.len();
                frames[f].lines.push(y + 12. * u);
                y += 12. * u + frames[f].parts.get(k).map_or(0., |l| if l.is_empty() { 0. } else { l.h });
            }
            Step::Close => {
                let Some(f) = frame_at[i] else { continue };
                stack.pop();
                let bottom = y + 12. * u;
                let fr = &frames[f];
                let (x, w, h) = (fr.x0, fr.x1 - fr.x0, bottom - fr.top);
                if fr.block == Block::Rect {
                    paint.layers[RECTS].insert(0, Item::Rect { x, y: fr.top, w, h, radius: 4. * u, fill: Some(Role::Group), stroke: None, width: 0., dashed: false });
                } else {
                    let out = &mut paint.layers[FRAMES];
                    out.push(Item::Rect { x, y: fr.top, w, h, radius: 4. * u, fill: None, stroke: border, width: u, dashed: false });
                    for (k, dy) in fr.lines.iter().enumerate() {
                        out.push(Item::Path { points: vec![(x, *dy), (fr.x1, *dy)], closed: false, curved: false, fill: None, stroke: border, width: u, dashed: true });
                        if let Some(label) = fr.parts.get(k) {
                            backed(out, label, x + 8. * u + label.w / 2., dy + 2. * u + label.h / 2., Role::Dim);
                        }
                    }
                    out.push(Item::Rect { x, y: fr.top, w: fr.tab, h: 20. * u, radius: 4. * u, fill: Some(Role::Node), stroke: border, width: u, dashed: false });
                    ctx.label(kind_word(fr.block), ctx.bold(tiny), None).centred(out, x + fr.tab / 2., fr.top + 10. * u, Role::Dim);
                    backed(out, &fr.title, x + fr.tab + 8. * u + fr.title.w / 2., fr.top + (20. * u).max(fr.title.h) / 2., Role::Dim);
                }
                y = bottom;
            }
            Step::Note { .. } => {
                let Some(View::Note { a, place, label, x, w, .. }) = &views[i] else { continue };
                let h = label.h + 12. * u;
                let top = y + 10. * u;
                let x = match place {
                    Place::RightOf => x + right_edge(&acts, *a, 0) - xs[*a],
                    Place::LeftOf => x + left_edge(&acts, *a, 0) - xs[*a],
                    Place::Over => *x,
                };
                paint.layers[NOTES].push(Item::Rect { x, y: top, w: *w, h, radius: 4. * u, fill: Some(Role::Note), stroke: border, width: u, dashed: false });
                label.centred(&mut paint.layers[NOTES], x + w / 2., top + h / 2., Role::Ink);
                paint.boxes.nodes.push((x, top, *w, h));
                y = top + h;
            }
            Step::Message { dashed, head, both, activate, deactivate, to, from, .. } => {
                // how many bars start on the target with this message: its head stops at the new bar
                let mut starting = usize::from(*activate);
                for later in &s.steps[i + 1..] {
                    match later {
                        Step::Activate(c) if c == to => starting += 1,
                        Step::Activate(_) | Step::Deactivate(_) => {}
                        _ => break,
                    }
                }
                let kind = match head {
                    Head::None => Tip::None,
                    Head::Filled => Tip::Arrow,
                    Head::Cross => Tip::Cross,
                    Head::Open => Tip::Open,
                };
                let trim = kind.trim(u);
                let badge = numbers[i].as_ref();
                let bw = badge.map_or(0., |l| (16. * u).max(l.w + 8. * u));
                let put_badge = |paint: &mut Paint, cx: f32, cy: f32| {
                    if let Some(l) = badge {
                        paint.layers[EDGES + 1].push(Item::Rect { x: cx - bw / 2., y: cy - 8. * u, w: bw, h: 16. * u, radius: 8. * u, fill: line, stroke: None, width: 0., dashed: false });
                        l.centred(&mut paint.layers[EDGES + 1], cx, cy, Role::Paper);
                    }
                };
                let line_y;
                match &views[i] {
                    Some(View::Own { a, label }) => {
                        let top = y + 14. * u + ((label.h - 22. * u) / 2.).max(0.);
                        let bottom = top + 22. * u;
                        let (mut x0, x1) = (right_edge(&acts, *a, 0), right_edge(&acts, *a, starting));
                        let out = x0.max(x1) + 28. * u + bw / 2.;
                        if bw > 0. {
                            put_badge(&mut paint, x0, top);
                            x0 += bw / 2.;
                        }
                        // out along the top, round two corners, back along the bottom
                        let r = 6. * u;
                        let corner = |cx: f32, cy: f32, from: f32| (1..4).map(move |k| from + k as f32 * 22.5).map(move |a: f32| (cx + r * a.to_radians().cos(), cy + r * a.to_radians().sin()));
                        let mut pts = vec![(x0 + if *both { trim } else { 0. }, top), (out - r, top)];
                        pts.extend(corner(out - r, top + r, -90.));
                        pts.push((out, top + r));
                        pts.push((out, bottom - r));
                        pts.extend(corner(out - r, bottom - r, 0.));
                        pts.push((out - r, bottom));
                        pts.push((x1 + trim, bottom));
                        let edges = &mut paint.layers[EDGES];
                        edges.push(Item::Path { points: pts, closed: false, curved: false, fill: None, stroke: line, width: u, dashed: *dashed });
                        tip(edges, kind, (x1, bottom), (x1 + 10., bottom), u);
                        if *both {
                            tip(edges, kind, (x0, top), (x0 + 10., top), u);
                        }
                        label.centred(&mut paint.layers[LABELS], out + 8. * u + label.w / 2., (top + bottom) / 2., Role::Ink);
                        line_y = bottom.max((top + bottom) / 2. + label.h / 2.);
                    }
                    Some(View::Line { a, b, label }) => {
                        let dir = if xs[*b] > xs[*a] { 1. } else { -1. };
                        line_y = y + 14. * u + if label.is_empty() { 6. * u } else { label.h + 2. * u };
                        let mut x0 = if dir > 0. { right_edge(&acts, *a, 0) } else { left_edge(&acts, *a, 0) };
                        let x1 = if dir > 0. { left_edge(&acts, *b, starting) } else { right_edge(&acts, *b, starting) };
                        if bw > 0. {
                            put_badge(&mut paint, x0, line_y);
                            x0 += dir * bw / 2.;
                        }
                        let edges = &mut paint.layers[EDGES];
                        edges.push(Item::Path { points: vec![(x0 + if *both { dir * trim } else { 0. }, line_y), (x1 - dir * trim, line_y)], closed: false, curved: false, fill: None, stroke: line, width: u, dashed: *dashed });
                        tip(edges, kind, (x1, line_y), (x0, line_y), u);
                        if *both {
                            tip(edges, kind, (x0, line_y), (x1, line_y), u);
                        }
                        backed(&mut paint.layers[LABELS], label, (x0.min(x1) + x0.max(x1)) / 2., line_y - 4. * u - label.h / 2., Role::Ink);
                    }
                    _ => continue,
                }
                y = y.max(line_y);
                if *activate {
                    acts[*to].push(y);
                }
                if *deactivate && !acts[*from].is_empty() {
                    y = y.max(end_activation(&mut paint, &mut acts, *from, y));
                }
            }
        }
    }
    y += 20. * u;
    for c in 0..n {
        while !acts[c].is_empty() {
            end_activation(&mut paint, &mut acts, c, y);
        }
    }

    // ---- the participants, top and bottom, and their lifelines ----
    for c in 0..n {
        paint.layers[LIFELINES].push(Item::Path { points: vec![(xs[c], row_h), (xs[c], y)], closed: false, curved: false, fill: None, stroke: border, width: u, dashed: false });
        for top in [row_h - sizes[c].1, y] {
            let (w, h) = sizes[c];
            let out = &mut paint.layers[ACTORS];
            if s.participants[c].actor {
                // a figure, its name under it
                let at = |dx: f32, dy: f32| (xs[c] + dx * u, top + dy * u);
                out.push(Item::Ellipse { cx: xs[c], cy: top + 7. * u, rx: 6. * u, ry: 6. * u, fill: Some(Role::Node), stroke: border, width: u });
                for limb in [vec![at(0., 13.), at(0., 24.)], vec![at(-10., 17.), at(10., 17.)], vec![at(-8., 34.), at(0., 24.), at(8., 34.)]] {
                    out.push(Item::Path { points: limb, closed: false, curved: false, fill: None, stroke: border, width: u, dashed: false });
                }
                names[c].centred(out, xs[c], top + 38. * u + names[c].h / 2., Role::Ink);
            } else {
                out.push(Item::Rect { x: xs[c] - w / 2., y: top, w, h, radius: 4. * u, fill: Some(Role::Node), stroke: border, width: u, dashed: false });
                names[c].centred(out, xs[c], top + h / 2., Role::Ink);
            }
            paint.boxes.nodes.push((xs[c] - w / 2., top, w, h));
        }
    }
    paint.finish(ctx)
}

fn kind_word(block: Block) -> &'static str {
    match block {
        Block::Alt => "alt",
        Block::Opt => "opt",
        Block::Loop => "loop",
        Block::Par => "par",
        Block::Critical => "critical",
        Block::Break => "break",
        Block::Rect => "rect",
    }
}
