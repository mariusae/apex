//! The layout of a graph in ranks (after Sugiyama, as dagre and Pele
//! do it), which flowcharts, state diagrams and class diagrams share.
//!
//! In order: cycles are broken (the edges that close one are laid out
//! backwards); nodes are ranked by longest path, then pulled toward the
//! side they have more edges on; an edge that passes a rank gets a dummy
//! node there, and a labelled edge a dummy as big as its label, so that
//! labels have room of their own; ranks are ordered to cross few edges
//! (barycentre sweeps down and up, the best order kept); places across
//! the ranks are given by the priority method (each node toward the
//! median of its neighbours, the ones that matter more pushing the
//! others aside) over one set of separation constraints, which is what
//! keeps boxes apart; and edges are drawn through their dummies, leaving
//! and reaching a node square to its side, as one S where the two ends
//! are not in line.
//!
//! Clusters (subgraphs, composite states) are kept together in each
//! rank, in the same order in every rank, with a variable for each of
//! their two sides in the constraints: a node outside can then never be
//! placed inside. A cluster no edge crosses into is laid out alone, in
//! its own direction, and stands in its parent as one node.
//!
//! Where clusters' edges do not run in a ring, each cluster is ranked
//! as a unit, wholly before the clusters its edges lead into, so that
//! they stand along the flow and not side by side across it.
//!
//! Where two curves in the gap between two ranks would run along each
//! other, each instead turns at a level of its own in the gap (Pele's
//! tracks), and the gap grows to hold the levels. What hangs side by
//! side from one node is set evenly about it, and a node where branches
//! join again is put back in line with the node they parted at.
//!
//! All of it works with ranks running down; other directions are the
//! same layout turned.

use std::collections::BTreeSet;

use super::P;
use crate::model::Dir;

/// A box: x, y, w, h.
pub(crate) type R = (f32, f32, f32, f32);

/// A node's outline, for an edge to end on.
#[derive(Clone, Debug)]
pub(crate) enum Shape {
    /// A box, its corners rounded by this much.
    Rect(f32),
    Ellipse,
    /// A convex outline, as points about the node's centre.
    Poly(Vec<P>),
}

#[derive(Clone, Debug)]
pub(crate) struct Node {
    pub w: f32,
    pub h: f32,
    pub shape: Shape,
    pub cluster: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum End {
    Node(usize),
    Cluster(usize),
}

#[derive(Clone, Debug)]
pub(crate) struct Edge {
    pub from: End,
    pub to: End,
    /// The room its label wants, if it has one.
    pub label: Option<P>,
    pub minlen: usize,
    /// What its ends are cut back by, for the markers there.
    pub trim: (f32, f32),
}

#[derive(Clone, Debug)]
pub(crate) struct Cluster {
    pub parent: Option<usize>,
    /// The size of its title.
    pub title: P,
    pub dir: Option<Dir>,
}

/// The lengths a layout is made with.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Gaps {
    /// Between two nodes in a rank, and between two edges there.
    pub node: f32,
    pub edge: f32,
    /// Between two ranks.
    pub rank: f32,
    /// Between a cluster's edge and what it holds.
    pub pad: f32,
    /// What a cluster keeps above its contents, over its title's height.
    pub title: f32,
    /// How far a self-loop reaches from its node.
    pub reach: f32,
    /// The unit: a point when the words are 13 points.
    pub u: f32,
}

#[derive(Clone, Debug)]
pub(crate) struct Graph {
    pub dir: Dir,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub clusters: Vec<Cluster>,
    pub gaps: Gaps,
}

/// Where an edge runs: a smooth line through `points` (already a curve
/// in many short steps), and where its label is centred.
#[derive(Clone, Debug, Default)]
pub(crate) struct Route {
    pub points: Vec<P>,
    pub label: Option<P>,
    /// Where it meets its nodes, before its ends were cut back.
    pub from: P,
    pub to: P,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Laid {
    pub w: f32,
    pub h: f32,
    /// Each node's centre.
    pub nodes: Vec<P>,
    pub edges: Vec<Route>,
    pub clusters: Vec<R>,
}

/// How much above its contents a cluster keeps for its title.
fn title_room(title: P, g: &Gaps) -> f32 {
    if title.1 > 0. {
        title.1 + g.title
    } else {
        g.pad
    }
}

pub(crate) fn lay(g: &Graph) -> Laid {
    let nc = g.clusters.len();
    let within = |mut c: Option<usize>, top: usize| -> bool {
        let mut hops = 0;
        while let Some(x) = c {
            if x == top {
                return true;
            }
            c = g.clusters[x].parent;
            hops += 1;
            if hops > nc {
                break;
            }
        }
        false
    };
    let end_in = |e: End, c: usize| match e {
        End::Node(n) => within(g.nodes[n].cluster, c),
        End::Cluster(k) => k != c && within(Some(k), c),
    };
    // a cluster is sealed if no edge has one end in it and one out
    let sealed: Vec<bool> = (0..nc).map(|c| g.nodes.iter().any(|n| within(n.cluster, c)) && g.edges.iter().all(|e| end_in(e.from, c) == end_in(e.to, c))).collect();
    let tops: Vec<usize> = (0..nc).filter(|c| sealed[*c] && !(0..nc).any(|a| a != *c && sealed[a] && within(Some(*c), a))).collect();
    if tops.is_empty() {
        return flat(g);
    }
    let top_of = |c: Option<usize>| tops.iter().copied().find(|t| within(c, *t));

    // each sealed cluster alone
    let mut subs = Vec::new();
    for &t in &tops {
        let mut cmap = vec![None; nc];
        let mut clusters = Vec::new();
        for k in 0..nc {
            if k != t && within(Some(k), t) {
                cmap[k] = Some(clusters.len());
                clusters.push(g.clusters[k].clone());
            }
        }
        for (k, to) in cmap.iter().enumerate() {
            if let Some(to) = to {
                clusters[*to].parent = g.clusters[k].parent.and_then(|p| cmap[p]);
            }
        }
        let mut nmap = vec![None; g.nodes.len()];
        let mut nodes = Vec::new();
        for (n, node) in g.nodes.iter().enumerate() {
            if within(node.cluster, t) {
                nmap[n] = Some(nodes.len());
                nodes.push(Node { cluster: node.cluster.and_then(|c| cmap[c]), ..node.clone() });
            }
        }
        let map_end = |e: End| match e {
            End::Node(n) => nmap[n].map(End::Node),
            End::Cluster(k) => cmap[k].map(End::Cluster),
        };
        let mut emap = Vec::new();
        let mut edges = Vec::new();
        for (i, e) in g.edges.iter().enumerate() {
            if let (Some(from), Some(to)) = (map_end(e.from), map_end(e.to)) {
                emap.push(i);
                edges.push(Edge { from, to, ..e.clone() });
            }
        }
        let sub = Graph { dir: g.clusters[t].dir.unwrap_or(g.dir), nodes, edges, clusters, gaps: g.gaps };
        subs.push((t, lay(&sub), nmap, cmap, emap));
    }

    // what is left, each sealed cluster one node of it
    let mut cmap = vec![None; nc];
    let mut clusters = Vec::new();
    for k in 0..nc {
        if top_of(Some(k)).is_none() {
            cmap[k] = Some(clusters.len());
            clusters.push(g.clusters[k].clone());
        }
    }
    for (k, to) in cmap.iter().enumerate() {
        if let Some(to) = to {
            clusters[*to].parent = g.clusters[k].parent.and_then(|p| cmap[p]);
        }
    }
    let mut nmap = vec![None; g.nodes.len()];
    let mut nodes = Vec::new();
    for (n, node) in g.nodes.iter().enumerate() {
        if top_of(node.cluster).is_none() {
            nmap[n] = Some(nodes.len());
            nodes.push(Node { cluster: node.cluster.and_then(|c| cmap[c]), ..node.clone() });
        }
    }
    let mut stand = vec![None; nc];
    for (t, sub, ..) in &subs {
        let title = g.clusters[*t].title;
        stand[*t] = Some(nodes.len());
        nodes.push(Node { w: sub.w.max(title.0 - 12. * g.gaps.u) + 2. * g.gaps.pad, h: sub.h + title_room(title, &g.gaps) + g.gaps.pad, shape: Shape::Rect(0.), cluster: g.clusters[*t].parent.and_then(|p| cmap[p]) });
    }
    let map_end = |e: End| match e {
        End::Node(n) => nmap[n].map(End::Node),
        End::Cluster(k) => stand[k].map(End::Node).or(cmap[k].map(End::Cluster)),
    };
    let mut emap = Vec::new();
    let mut edges = Vec::new();
    for (i, e) in g.edges.iter().enumerate() {
        if let (Some(from), Some(to)) = (map_end(e.from), map_end(e.to)) {
            emap.push(i);
            edges.push(Edge { from, to, ..e.clone() });
        }
    }
    let outer = flat(&Graph { dir: g.dir, nodes, edges, clusters, gaps: g.gaps });

    let mut out = Laid { w: outer.w, h: outer.h, nodes: vec![(0., 0.); g.nodes.len()], edges: vec![Route::default(); g.edges.len()], clusters: vec![(0., 0., 0., 0.); nc] };
    for (n, to) in nmap.iter().enumerate() {
        if let Some(to) = to {
            out.nodes[n] = outer.nodes[*to];
        }
    }
    for (k, to) in cmap.iter().enumerate() {
        if let Some(to) = to {
            out.clusters[k] = outer.clusters[*to];
        }
    }
    for (i, to) in emap.iter().enumerate() {
        out.edges[*to] = outer.edges[i].clone();
    }
    for (t, sub, nmap, cmap, emap) in &subs {
        let Some(at) = stand[*t] else { continue };
        let c = outer.nodes[at];
        let title = g.clusters[*t].title;
        let (w, h) = (sub.w.max(title.0 - 12. * g.gaps.u) + 2. * g.gaps.pad, sub.h + title_room(title, &g.gaps) + g.gaps.pad);
        let rect = (c.0 - w / 2., c.1 - h / 2., w, h);
        out.clusters[*t] = rect;
        let (dx, dy) = (rect.0 + (w - sub.w) / 2., rect.1 + title_room(title, &g.gaps));
        for (n, to) in nmap.iter().enumerate() {
            if let Some(to) = to {
                out.nodes[n] = (sub.nodes[*to].0 + dx, sub.nodes[*to].1 + dy);
            }
        }
        for (k, to) in cmap.iter().enumerate() {
            if let Some(to) = to {
                let r = sub.clusters[*to];
                out.clusters[k] = (r.0 + dx, r.1 + dy, r.2, r.3);
            }
        }
        for (i, to) in emap.iter().enumerate() {
            let r = &sub.edges[i];
            out.edges[*to] = Route { points: r.points.iter().map(|p| (p.0 + dx, p.1 + dy)).collect(), label: r.label.map(|p| (p.0 + dx, p.1 + dy)), from: (r.from.0 + dx, r.from.1 + dy), to: (r.to.0 + dx, r.to.1 + dy) };
        }
    }
    out
}

/// What a place in a rank holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum VK {
    Real,
    /// Where an edge passes a rank.
    Dummy,
    /// Where an edge's label is.
    Label,
    /// A cluster's place in a rank it has nothing else in.
    Hold,
}

#[derive(Clone, Debug)]
struct V {
    kind: VK,
    /// How far it reaches left and right of its place, and its size along the ranks.
    wl: f32,
    wr: f32,
    hh: f32,
    cluster: Option<usize>,
    rank: usize,
}

/// An edge as laid out: between two nodes, perhaps backwards.
struct E {
    idx: usize,
    a: usize,
    b: usize,
    rev: bool,
    minlen: usize,
    label: Option<P>,
    /// The places it passes, from `a` to `b`.
    chain: Vec<usize>,
}

/// The separation constraints, and the places that satisfy them.
struct Places {
    x: Vec<f32>,
    succ: Vec<Vec<(usize, f32)>>,
    pred: Vec<Vec<(usize, f32)>>,
    prio: Vec<i32>,
    memo: Vec<f32>,
    stamp: Vec<u32>,
    now: u32,
}

impl Places {
    fn arc(&mut self, a: usize, b: usize, d: f32) {
        self.succ[a].push((b, d));
        self.pred[b].push((a, d));
    }

    /// How far `v` can move right (or left) by pushing aside only what
    /// matters less than `p`.
    fn room(&mut self, v: usize, p: i32, right: bool) -> f32 {
        if self.stamp[v] == self.now {
            return self.memo[v];
        }
        // marked first, so that a cycle (there should be none) ends
        self.stamp[v] = self.now;
        self.memo[v] = 0.;
        let mut best = f32::MAX;
        let arcs = if right { self.succ[v].clone() } else { self.pred[v].clone() };
        for (s, d) in arcs {
            let slack = if right { self.x[s] - self.x[v] - d } else { self.x[v] - self.x[s] - d }.max(0.);
            let r = if self.prio[s] >= p { slack } else { slack + self.room(s, p, right) };
            best = best.min(r);
        }
        self.memo[v] = best;
        best
    }

    fn push(&mut self, v: usize, right: bool) {
        let mut stack = vec![v];
        while let Some(v) = stack.pop() {
            let arcs = if right { &self.succ[v] } else { &self.pred[v] };
            for i in 0..arcs.len() {
                let (s, d) = if right { self.succ[v][i] } else { self.pred[v][i] };
                if right && self.x[s] < self.x[v] + d {
                    self.x[s] = self.x[v] + d;
                    stack.push(s);
                } else if !right && self.x[s] > self.x[v] - d {
                    self.x[s] = self.x[v] - d;
                    stack.push(s);
                }
            }
        }
    }

    /// Move `v` toward `want`, as far as what matters as much lets it.
    fn shift(&mut self, v: usize, want: f32) {
        let delta = want - self.x[v];
        if delta.abs() < 0.01 {
            return;
        }
        self.now += 1;
        let right = delta > 0.;
        let step = delta.abs().min(self.room(v, self.prio[v], right));
        if step > 0.01 {
            self.x[v] += if right { step } else { -step };
            self.push(v, right);
        }
    }
}

fn median(mut xs: Vec<f32>) -> f32 {
    xs.sort_by(|a, b| a.total_cmp(b));
    let n = xs.len();
    if n % 2 == 1 {
        xs[n / 2]
    } else {
        (xs[n / 2 - 1] + xs[n / 2]) / 2.
    }
}

fn flat(g: &Graph) -> Laid {
    let gaps = g.gaps;
    let u = gaps.u;
    let horiz = matches!(g.dir, Dir::LR | Dir::RL);
    let flip = matches!(g.dir, Dir::BT | Dir::RL);
    let ab = |w: f32, h: f32| if horiz { (h, w) } else { (w, h) };
    let (nn, nc) = (g.nodes.len(), g.clusters.len());
    let mut out = Laid { w: 0., h: 0., nodes: vec![(0., 0.); nn], edges: vec![Route::default(); g.edges.len()], clusters: vec![(0., 0., 0., 0.); nc] };
    if nn == 0 {
        return out;
    }

    // each cluster's ancestors, outermost first, ending in itself
    let chains: Vec<Vec<usize>> = (0..nc)
        .map(|c| {
            let mut chain = vec![c];
            let mut p = g.clusters[c].parent;
            while let Some(x) = p {
                if chain.contains(&x) {
                    break;
                }
                chain.push(x);
                p = g.clusters[x].parent;
            }
            chain.reverse();
            chain
        })
        .collect();
    const NONE: &[usize] = &[];
    let chain_of = |c: Option<usize>| -> &[usize] { c.map_or(NONE, |c| &chains[c]) };
    let lca = |a: Option<usize>, b: Option<usize>| -> Option<usize> { chain_of(a).iter().zip(chain_of(b)).take_while(|(x, y)| x == y).last().map(|(x, _)| *x) };
    let rep = |e: End| -> Option<usize> {
        match e {
            End::Node(n) => Some(n),
            End::Cluster(c) => (0..nn).find(|n| chain_of(g.nodes[*n].cluster).contains(&c)),
        }
    };

    // ---- nodes, with room beside them for their self-loops ----
    let mut loops: Vec<Vec<usize>> = vec![Vec::new(); nn];
    let mut es: Vec<E> = Vec::new();
    for (i, e) in g.edges.iter().enumerate() {
        let (Some(a), Some(b)) = (rep(e.from), rep(e.to)) else { continue };
        if a == b {
            if e.from == e.to {
                loops[a].push(i);
            }
            continue;
        }
        let label = e.label.map(|l| ab(l.0, l.1));
        es.push(E { idx: i, a, b, rev: false, minlen: e.minlen.max(1), label, chain: Vec::new() });
    }
    // where any edge has a label, every edge spans two ranks for each it asks for: labels are then in ranks between the ranks of nodes, which hold nothing else
    let doubled = es.iter().any(|e| e.label.is_some());
    if doubled {
        for e in &mut es {
            e.minlen *= 2;
        }
    }
    // how far a level is kept from the ranks either side of its gap: Pele's 28, or a little less where every edge has two gaps to turn in
    let level_margin = if doubled { 20. * u } else { 28. * u };
    let loop_slot = |i: usize| g.edges[i].label.map_or(0., |l| ab(l.0, l.1).1) + 4. * u;
    let mut vs: Vec<V> = Vec::with_capacity(nn);
    for (n, node) in g.nodes.iter().enumerate() {
        let (a, b) = ab(node.w, node.h);
        let (mut wr, mut hh) = (a / 2., b);
        if !loops[n].is_empty() {
            let k = loops[n].len() as f32;
            let widest = loops[n].iter().map(|i| g.edges[*i].label.map_or(0., |l| ab(l.0, l.1).0)).fold(0., f32::max);
            wr += gaps.reach + (k - 1.) * 8. * u + 4. * u + if widest > 0. { widest + 8. * u } else { 0. };
            hh = hh.max(loops[n].iter().map(|i| loop_slot(*i)).sum());
        }
        vs.push(V { kind: VK::Real, wl: a / 2., wr, hh, cluster: node.cluster, rank: 0 });
    }

    // ---- cycles: an edge back to a node still being walked is laid out backwards ----
    let mut outs: Vec<Vec<usize>> = vec![Vec::new(); nn];
    for (k, e) in es.iter().enumerate() {
        outs[e.a].push(k);
    }
    let mut state = vec![0u8; nn];
    for s in 0..nn {
        if state[s] != 0 {
            continue;
        }
        state[s] = 1;
        let mut stack = vec![(s, 0usize)];
        while let Some((n, i)) = stack.last().copied() {
            if i < outs[n].len() {
                stack.last_mut().unwrap().1 += 1;
                let k = outs[n][i];
                let t = es[k].b;
                if state[t] == 1 {
                    es[k].rev = true;
                } else if state[t] == 0 {
                    state[t] = 1;
                    stack.push((t, 0));
                }
            } else {
                state[n] = 2;
                stack.pop();
            }
        }
    }
    for e in &mut es {
        if e.rev {
            std::mem::swap(&mut e.a, &mut e.b);
        }
    }

    // ---- ranks: the longest path, then each node toward where more of its edges are ----
    let mut ins: Vec<Vec<usize>> = vec![Vec::new(); nn];
    let mut outs: Vec<Vec<usize>> = vec![Vec::new(); nn];
    for (k, e) in es.iter().enumerate() {
        outs[e.a].push(k);
        ins[e.b].push(k);
    }
    // with clusters, each is ranked as a unit: an edge from one into another puts the whole of the second after the whole of the first, so that they stand one after the other along the flow and not side by side across it. Each cluster has a first and a last place for that; where the clusters' edges run in a ring, there is no such order, and nodes are ranked alone
    let (top, bot) = (|c: usize| nn + 2 * c, |c: usize| nn + 2 * c + 1);
    let ne = nn + 2 * nc;
    let mut arcs_out: Vec<Vec<(usize, usize)>> = vec![Vec::new(); ne];
    let mut arcs_in: Vec<Vec<(usize, usize)>> = vec![Vec::new(); ne];
    let mut arc = |a: usize, b: usize, len: usize| {
        arcs_out[a].push((b, len));
        arcs_in[b].push((a, len));
    };
    for c in 0..nc {
        if let Some(p) = g.clusters[c].parent {
            arc(top(p), top(c), 0);
            arc(bot(c), bot(p), 0);
        }
    }
    for n in 0..nn {
        if let Some(c) = g.nodes[n].cluster {
            arc(top(c), n, 0);
            arc(n, bot(c), 0);
        }
    }
    for e in &es {
        let (ca, cb) = (chain_of(g.nodes[e.a].cluster), chain_of(g.nodes[e.b].cluster));
        let k = ca.iter().zip(cb).take_while(|(x, y)| x == y).count();
        arc(if ca.len() > k { bot(ca[k]) } else { e.a }, if cb.len() > k { top(cb[k]) } else { e.b }, e.minlen);
    }
    let mut rank = vec![0usize; ne];
    let mut waiting: Vec<usize> = arcs_in.iter().map(Vec::len).collect();
    let mut topo: Vec<usize> = (0..ne).filter(|n| waiting[*n] == 0).collect();
    let mut at = 0;
    while at < topo.len() {
        let n = topo[at];
        at += 1;
        for &(b, len) in &arcs_out[n] {
            rank[b] = rank[b].max(rank[n] + len);
            waiting[b] -= 1;
            if waiting[b] == 0 {
                topo.push(b);
            }
        }
    }
    let units = nc > 0 && topo.len() == ne;
    if units {
        // a node in no cluster moves toward the side it has more edges on
        for _ in 0..6 {
            let mut moved = false;
            for &n in topo.iter().rev() {
                if n < nn && g.nodes[n].cluster.is_none() && arcs_out[n].len() > arcs_in[n].len() {
                    let slack = arcs_out[n].iter().map(|(b, len)| rank[*b] - rank[n] - len).min().unwrap_or(0);
                    if slack > 0 {
                        rank[n] += slack;
                        moved = true;
                    }
                }
            }
            for &n in &topo {
                if n < nn && g.nodes[n].cluster.is_none() && arcs_in[n].len() > arcs_out[n].len() {
                    let slack = arcs_in[n].iter().map(|(a, len)| rank[n] - rank[*a] - len).min().unwrap_or(0);
                    if slack > 0 {
                        rank[n] -= slack;
                        moved = true;
                    }
                }
            }
            if !moved {
                break;
            }
        }
    }
    rank.truncate(nn);
    if !units {
        rank = vec![0usize; nn];
        let mut waiting: Vec<usize> = ins.iter().map(Vec::len).collect();
        let mut topo: Vec<usize> = (0..nn).filter(|n| waiting[*n] == 0).collect();
        let mut at = 0;
        while at < topo.len() {
            let n = topo[at];
            at += 1;
            for &k in &outs[n] {
                let b = es[k].b;
                rank[b] = rank[b].max(rank[n] + es[k].minlen);
                waiting[b] -= 1;
                if waiting[b] == 0 {
                    topo.push(b);
                }
            }
        }
        for _ in 0..6 {
            let mut moved = false;
            for &n in topo.iter().rev() {
                if outs[n].len() > ins[n].len() {
                    let slack = outs[n].iter().map(|k| rank[es[*k].b] - rank[n] - es[*k].minlen).min().unwrap_or(0);
                    if slack > 0 {
                        rank[n] += slack;
                        moved = true;
                    }
                }
            }
            for &n in &topo {
                if ins[n].len() > outs[n].len() {
                    let slack = ins[n].iter().map(|k| rank[n] - rank[es[*k].a] - es[*k].minlen).min().unwrap_or(0);
                    if slack > 0 {
                        rank[n] -= slack;
                        moved = true;
                    }
                }
            }
            if !moved {
                break;
            }
        }
    }
    // a node nothing leads to, in a cluster, goes with the nodes of its cluster that something does lead to: else it would sit in the first rank and stretch its cluster back to there
    for &c in &{
        let mut deep: Vec<usize> = if units { Vec::new() } else { (0..nc).collect() };
        deep.sort_by_key(|c| (std::cmp::Reverse(chains[*c].len()), *c));
        deep
    } {
        let member = |n: usize| chain_of(g.nodes[n].cluster).contains(&c);
        let Some(base) = (0..nn).filter(|n| member(*n) && !ins[*n].is_empty()).map(|n| rank[n]).min() else { continue };
        for n in 0..nn {
            if member(n) && ins[n].is_empty() {
                let limit = outs[n].iter().map(|k| rank[es[*k].b] - es[*k].minlen).min().unwrap_or(usize::MAX);
                rank[n] = rank[n].max(base.min(limit));
            }
        }
    }
    let low = rank.iter().copied().min().unwrap_or(0);
    for (n, v) in vs.iter_mut().enumerate() {
        v.rank = rank[n] - low;
    }

    // the ranks each cluster's nodes are in, first and last
    let mut cluster_ranks = vec![(usize::MAX, 0usize); nc];
    for v in &vs {
        for &c in chain_of(v.cluster) {
            cluster_ranks[c] = (cluster_ranks[c].0.min(v.rank), cluster_ranks[c].1.max(v.rank));
        }
    }

    // ---- dummies where an edge passes a rank, its label in the middle one ----
    let mut segs: Vec<(usize, usize)> = Vec::new();
    for e in &mut es {
        let (ra, rb) = (vs[e.a].rank, vs[e.b].rank);
        let cluster = lca(vs[e.a].cluster, vs[e.b].cluster);
        // the label midway along the part of the edge that is between its ends' clusters, where it has such a part
        let (ca, cb) = (chain_of(vs[e.a].cluster), chain_of(vs[e.b].cluster));
        let k = ca.iter().zip(cb).take_while(|(x, y)| x == y).count();
        let lo = if ca.len() > k { cluster_ranks[ca[k]].1 } else { ra };
        let hi = if cb.len() > k { cluster_ranks[cb[k]].0 } else { rb };
        let label_rank = if rb > ra + 1 { (if lo < hi { (lo + hi) / 2 } else { (ra + rb) / 2 }).clamp(ra + 1, rb - 1) } else { 0 };
        let mut chain = vec![e.a];
        for r in ra + 1..rb {
            let v = match e.label {
                Some((la, lb)) if r == label_rank => V { kind: VK::Label, wl: la / 2., wr: la / 2., hh: lb, cluster, rank: r },
                _ => V { kind: VK::Dummy, wl: 0., wr: 0., hh: 0., cluster, rank: r },
            };
            chain.push(vs.len());
            vs.push(v);
        }
        chain.push(e.b);
        for w in chain.windows(2) {
            segs.push((w[0], w[1]));
        }
        e.chain = chain;
    }
    // among clusters, an edge's places in the ranks it passes are kept on one side of each cluster, as if they were a cluster themselves: else the edge would cut through one
    let mut strand: Vec<Option<usize>> = vec![None; vs.len()];
    if nc > 0 {
        for (k, e) in es.iter().enumerate() {
            for &v in &e.chain[1..e.chain.len() - 1] {
                strand[v] = Some(nc + k);
            }
        }
    }

    // ---- a cluster is somewhere in every rank it spans ----
    let mut present: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); nc];
    for v in &vs {
        for &c in chain_of(v.cluster) {
            present[c].insert(v.rank);
        }
    }
    let mut deep: Vec<usize> = (0..nc).collect();
    deep.sort_by_key(|c| (std::cmp::Reverse(chains[*c].len()), *c));
    for &c in &deep {
        let (Some(&lo), Some(&hi)) = (present[c].first(), present[c].last()) else { continue };
        for r in lo..=hi {
            if !present[c].contains(&r) {
                vs.push(V { kind: VK::Hold, wl: 0., wr: 0., hh: 0., cluster: Some(c), rank: r });
                for &a in &chains[c] {
                    present[a].insert(r);
                }
            }
        }
    }
    let span: Vec<Option<(usize, usize)>> = present.iter().map(|p| p.first().copied().zip(p.last().copied())).collect();

    strand.resize(vs.len(), None);
    let nv = vs.len();
    let nr = vs.iter().map(|v| v.rank).max().unwrap_or(0) + 1;
    let mut up: Vec<Vec<usize>> = vec![Vec::new(); nv];
    let mut down: Vec<Vec<usize>> = vec![Vec::new(); nv];
    for &(a, b) in &segs {
        down[a].push(b);
        up[b].push(a);
    }

    // ---- order within ranks ----
    let mut ranks: Vec<Vec<usize>> = vec![Vec::new(); nr];
    let mut seen = vec![false; nv];
    for s in 0..nv {
        if seen[s] {
            continue;
        }
        seen[s] = true;
        let mut stack = vec![s];
        while let Some(v) = stack.pop() {
            ranks[vs[v].rank].push(v);
            for &d in down[v].iter().rev() {
                if !seen[d] {
                    seen[d] = true;
                    stack.push(d);
                }
            }
        }
    }
    let mut pos = vec![0usize; nv];
    let place = |ranks: &[Vec<usize>], pos: &mut [usize]| {
        for rank in ranks {
            for (i, v) in rank.iter().enumerate() {
                pos[*v] = i;
            }
        }
    };
    place(&ranks, &mut pos);
    // the order of clusters among their siblings: the same in every rank
    let cluster_order = |ranks: &[Vec<usize>], pos: &[usize]| -> Vec<usize> {
        let mut sum = vec![(0f32, 0f32); nc + es.len()];
        for (v, x) in vs.iter().enumerate() {
            for &c in chain_of(x.cluster).iter().chain(strand[v].iter()) {
                sum[c].0 += (pos[v] as f32 + 0.5) / ranks[x.rank].len() as f32;
                sum[c].1 += 1.;
            }
        }
        let mut by: Vec<usize> = (0..nc + es.len()).collect();
        by.sort_by(|a, b| (sum[*a].0 / sum[*a].1.max(1.)).total_cmp(&(sum[*b].0 / sum[*b].1.max(1.))).then(a.cmp(b)));
        let mut order = vec![0; nc + es.len()];
        for (i, c) in by.iter().enumerate() {
            order[*c] = i;
        }
        order
    };
    // one rank put in order: by `key` where a place has one, where it was otherwise; each cluster's places together
    struct Sorter<'a> {
        vs: &'a [V],
        chains: &'a [Vec<usize>],
        corder: &'a [usize],
        strand: &'a [Option<usize>],
        key: &'a dyn Fn(usize) -> Option<f32>,
    }
    impl Sorter<'_> {
        fn sort(&self, items: &[usize], depth: usize) -> (Vec<usize>, f32, f32) {
            // (cluster, members, sum of keys, how many had one)
            let mut ents: Vec<(Option<usize>, Vec<usize>, f32, f32)> = Vec::new();
            let mut where_: Vec<(usize, usize)> = Vec::new();
            for &v in items {
                let path = self.vs[v].cluster.map_or(&[][..], |c| &self.chains[c][..]);
                let group = path.get(depth).copied().or(if depth == path.len() { self.strand[v] } else { None });
                match group {
                    Some(c) => match where_.iter().find(|w| w.0 == c) {
                        Some(w) => ents[w.1].1.push(v),
                        None => {
                            where_.push((c, ents.len()));
                            ents.push((Some(c), vec![v], 0., 0.));
                        }
                    },
                    None => {
                        let k = (self.key)(v);
                        ents.push((None, vec![v], k.unwrap_or(0.), if k.is_some() { 1. } else { 0. }));
                    }
                }
            }
            for e in &mut ents {
                if e.0.is_some() {
                    let (members, sum, n) = self.sort(&e.1, depth + 1);
                    (e.1, e.2, e.3) = (members, sum, n);
                }
            }
            let (sum, n) = ents.iter().fold((0., 0.), |a, e| (a.0 + e.2, a.1 + e.3));
            // those with a key, sorted by it into the places they together held
            let slots: Vec<usize> = (0..ents.len()).filter(|i| ents[*i].3 > 0.).collect();
            let mut keyed = slots.clone();
            keyed.sort_by(|a, b| (ents[*a].2 / ents[*a].3).total_cmp(&(ents[*b].2 / ents[*b].3)).then(a.cmp(b)));
            let mut order: Vec<usize> = (0..ents.len()).collect();
            for (slot, e) in slots.iter().zip(&keyed) {
                order[*slot] = *e;
            }
            // and the clusters among them in their one order
            let slots: Vec<usize> = (0..order.len()).filter(|i| ents[order[*i]].0.is_some()).collect();
            let mut cs: Vec<usize> = slots.iter().map(|i| order[*i]).collect();
            cs.sort_by_key(|e| self.corder[ents[*e].0.unwrap_or(0)]);
            for (slot, e) in slots.iter().zip(&cs) {
                order[*slot] = *e;
            }
            let mut flat = Vec::with_capacity(items.len());
            for e in order {
                flat.extend_from_slice(&ents[e].1);
            }
            (flat, sum, n)
        }
    }
    let by_rank: Vec<Vec<(usize, usize)>> = {
        let mut by = vec![Vec::new(); nr];
        for &(a, b) in &segs {
            by[vs[a].rank].push((a, b));
        }
        by
    };
    let crossings = |pos: &[usize], ranks: &[Vec<usize>]| -> usize {
        let mut total = 0;
        for r in 0..nr.saturating_sub(1) {
            let mut pairs: Vec<(usize, usize)> = by_rank[r].iter().map(|(a, b)| (pos[*a], pos[*b])).collect();
            pairs.sort();
            let n = ranks[r + 1].len();
            let mut tree = vec![0usize; n + 1];
            let mut placed = 0;
            for (_, b) in pairs {
                // how many placed so far end right of this one
                let mut i = b + 1;
                let mut le = 0;
                while i > 0 {
                    le += tree[i];
                    i -= i & i.wrapping_neg();
                }
                total += placed - le;
                let mut i = b + 1;
                while i <= n {
                    tree[i] += 1;
                    i += i & i.wrapping_neg();
                }
                placed += 1;
            }
        }
        total
    };
    let mut corder = cluster_order(&ranks, &pos);
    let none = |_: usize| -> Option<f32> { None };
    for r in 0..nr {
        ranks[r] = Sorter { vs: &vs, chains: &chains, corder: &corder, strand: &strand, key: &none }.sort(&ranks[r], 0).0;
    }
    place(&ranks, &mut pos);
    let mut best = (crossings(&pos, &ranks), ranks.clone());
    let mut stale = 0;
    for sweep in 0..24 {
        if best.0 == 0 {
            break;
        }
        let order: Vec<usize> = if sweep % 2 == 0 { (1..nr).collect() } else { (0..nr.saturating_sub(1)).rev().collect() };
        for r in order {
            let key = |v: usize| -> Option<f32> {
                let near = if sweep % 2 == 0 { &up[v] } else { &down[v] };
                if near.is_empty() {
                    None
                } else {
                    Some(near.iter().map(|n| pos[*n] as f32).sum::<f32>() / near.len() as f32)
                }
            };
            let sorted = Sorter { vs: &vs, chains: &chains, corder: &corder, strand: &strand, key: &key }.sort(&ranks[r], 0).0;
            for (i, v) in sorted.iter().enumerate() {
                pos[*v] = i;
            }
            ranks[r] = sorted;
        }
        corder = cluster_order(&ranks, &pos);
        for r in 0..nr {
            ranks[r] = Sorter { vs: &vs, chains: &chains, corder: &corder, strand: &strand, key: &none }.sort(&ranks[r], 0).0;
        }
        place(&ranks, &mut pos);
        let c = crossings(&pos, &ranks);
        if c < best.0 {
            best = (c, ranks.clone());
            stale = 0;
        } else {
            stale += 1;
            if stale >= 4 {
                break;
            }
        }
    }
    ranks = best.1;
    place(&ranks, &mut pos);

    // ---- places across the ranks ----
    let title_side = |c: usize| title_room(g.clusters[c].title, &gaps);
    let pad_l = |c: usize| if horiz { title_side(c) } else { gaps.pad };
    let (lvar, rvar) = (|c: usize| nv + 2 * c, |c: usize| nv + 2 * c + 1);
    let nvar = nv + 2 * nc;
    let mut pl = Places { x: vec![0.; nvar], succ: vec![Vec::new(); nvar], pred: vec![Vec::new(); nvar], prio: vec![-1; nvar], memo: vec![0.; nvar], stamp: vec![0; nvar], now: 0 };
    for c in 0..nc {
        if span[c].is_none() {
            continue;
        }
        let min = if horiz { 0. } else { g.clusters[c].title.0 + 2. * gaps.pad - 12. * u };
        pl.arc(lvar(c), rvar(c), min.max(0.));
        if let Some(p) = g.clusters[c].parent {
            pl.arc(lvar(p), lvar(c), pad_l(p));
            pl.arc(rvar(c), rvar(p), gaps.pad);
        }
    }
    for (v, x) in vs.iter().enumerate() {
        if let Some(c) = x.cluster {
            pl.arc(lvar(c), v, pad_l(c) + x.wl);
            pl.arc(v, rvar(c), x.wr + gaps.pad);
        }
    }
    let half = |k: VK| match k {
        VK::Real => gaps.node / 2.,
        VK::Dummy => gaps.edge / 2.,
        VK::Label => gaps.edge / 2.,
        VK::Hold => 0.,
    };
    for rank in &ranks {
        for w in rank.windows(2) {
            let (a, b) = (w[0], w[1]);
            let (ca, cb) = (chain_of(vs[a].cluster), chain_of(vs[b].cluster));
            let k = ca.iter().zip(cb).take_while(|(x, y)| x == y).count();
            let (from, da) = if ca.len() > k { (rvar(ca[k]), None) } else { (a, Some(vs[a].kind)) };
            let (to, db) = if cb.len() > k { (lvar(cb[k]), None) } else { (b, Some(vs[b].kind)) };
            let gap = match (da, db) {
                (Some(x), Some(y)) => vs[a].wr + vs[b].wl + half(x) + half(y),
                (Some(x), None) => vs[a].wr + gaps.node / 2. + half(x),
                (None, Some(y)) => vs[b].wl + gaps.node / 2. + half(y),
                (None, None) => gaps.node,
            };
            pl.arc(from, to, gap);
        }
    }
    // as far left as the constraints allow
    let mut waiting: Vec<usize> = pl.pred.iter().map(Vec::len).collect();
    let mut order: Vec<usize> = (0..nvar).filter(|v| waiting[*v] == 0).collect();
    let mut at = 0;
    while at < order.len() {
        let v = order[at];
        at += 1;
        for i in 0..pl.succ[v].len() {
            let (s, d) = pl.succ[v][i];
            pl.x[s] = pl.x[s].max(pl.x[v] + d);
            waiting[s] -= 1;
            if waiting[s] == 0 {
                order.push(s);
            }
        }
    }
    // nothing is moved further out than this first packing reaches: two walls, which nothing pushes
    let wide = (0..nv).map(|v| pl.x[v] + vs[v].wr).chain((0..nc).map(|c| pl.x[rvar(c)])).fold(0., f32::max);
    let (wall_l, wall_r) = (nvar, nvar + 1);
    for list in [&mut pl.succ, &mut pl.pred] {
        list.push(Vec::new());
        list.push(Vec::new());
    }
    // (with half as much again to either side where there are no clusters to be kept from drifting apart, for what is set evenly about something off the middle)
    let slack = if nc == 0 { wide / 2. } else { 0. };
    pl.x.extend([-slack, wide + slack]);
    pl.prio.extend([i32::MAX, i32::MAX]);
    pl.memo.extend([0., 0.]);
    pl.stamp.extend([0, 0]);
    for v in 0..nv {
        pl.arc(wall_l, v, vs[v].wl);
        pl.arc(v, wall_r, vs[v].wr);
    }
    for c in 0..nc {
        pl.arc(wall_l, lvar(c), 0.);
        pl.arc(rvar(c), wall_r, 0.);
    }
    // then each toward the median of its neighbours, down the ranks and up, the ones with more at stake first
    // where a node wants to be: at the median of its neighbours on the side the sweep comes from. With an even number of them anywhere between the middle two is as good, and of those places it takes the one in line with what is beyond its neighbours: a node where two branches join is then back under the node they parted at
    let wanted = |pl: &Places, v: usize, downward: bool| -> Option<f32> {
        let side = |v: usize| if downward { &up[v] } else { &down[v] };
        let near = side(v);
        if near.is_empty() {
            return None;
        }
        let mut xs: Vec<f32> = near.iter().map(|n| pl.x[*n]).collect();
        xs.sort_by(|a, b| a.total_cmp(b));
        let n = xs.len();
        if n % 2 == 1 {
            return Some(xs[n / 2]);
        }
        let (lo, hi) = (xs[n / 2 - 1], xs[n / 2]);
        // back along each branch, while it is a plain chain, to the first node that every branch comes from
        let node = |mut m: usize| {
            while vs[m].kind != VK::Real && !side(m).is_empty() {
                m = side(m)[0];
            }
            m
        };
        let walks: Vec<Vec<usize>> = near
            .iter()
            .map(|m| {
                let mut walk = vec![node(*m)];
                while walk.len() < 64 {
                    let at = walk[walk.len() - 1];
                    if side(at).len() != 1 {
                        break;
                    }
                    walk.push(node(side(at)[0]));
                }
                walk
            })
            .collect();
        match walks[0].iter().find(|m| walks.iter().all(|w| w.contains(m))) {
            Some(shared) => Some(pl.x[*shared].clamp(lo, hi)),
            None => Some((lo + hi) / 2.),
        }
    };
    for sweep in 0..9 {
        let downward = sweep % 2 == 0;
        for v in 0..nv {
            pl.prio[v] = match vs[v].kind {
                VK::Hold => 0,
                VK::Dummy | VK::Label => 1000,
                VK::Real => (if downward { up[v].len() } else { down[v].len() }) as i32,
            };
        }
        let order: Vec<usize> = if downward { (0..nr).collect() } else { (0..nr).rev().collect() };
        for r in order {
            // what hangs side by side from one neighbour is set about it evenly, as one: two branches leave a node to its left and its right, not one straight on and one aside
            let side = |v: usize| if downward { &up[v] } else { &down[v] };
            let row = &ranks[r];
            let mut together = vec![false; nv];
            let mut i = 0;
            while i < row.len() {
                let from = side(row[i]);
                let mut j = i + 1;
                while from.len() == 1 && j < row.len() && side(row[j]).len() == 1 && side(row[j])[0] == from[0] && vs[row[j]].cluster == vs[row[i]].cluster {
                    j += 1;
                }
                if j - i >= 2 {
                    let mut off = vec![0f32; j - i];
                    for t in 1..j - i {
                        let (a, b) = (row[i + t - 1], row[i + t]);
                        off[t] = off[t - 1] + vs[a].wr + vs[b].wl + half(vs[a].kind) + half(vs[b].kind);
                    }
                    let base = pl.x[from[0]] - off[j - i - 1] / 2.;
                    for t in 0..j - i {
                        together[row[i + t]] = true;
                        if base + off[t] < pl.x[row[i + t]] {
                            pl.shift(row[i + t], base + off[t]);
                        }
                    }
                    for t in (0..j - i).rev() {
                        if base + off[t] > pl.x[row[i + t]] {
                            pl.shift(row[i + t], base + off[t]);
                        }
                    }
                }
                i = j;
            }
            let mut by: Vec<usize> = ranks[r].iter().copied().filter(|v| !together[*v]).collect();
            by.sort_by_key(|v| std::cmp::Reverse(pl.prio[*v]));
            for v in by {
                if let Some(want) = wanted(&pl, v, downward) {
                    pl.shift(v, want);
                }
            }
        }
    }
    // an edge that passes ranks runs in line with one of its ends and turns once, at the other: with the end that has fewer edges beside it, which is the one nearer the middle of its side
    for v in 0..nv {
        pl.prio[v] = if vs[v].kind == VK::Real { 2000 } else { 1000 };
    }
    for e in &es {
        if e.chain.len() < 3 {
            continue;
        }
        let inner = &e.chain[1..e.chain.len() - 1];
        let (beside_a, beside_b) = (outs[e.a].len(), ins[e.b].len());
        let want = if beside_b < beside_a {
            pl.x[e.b]
        } else if beside_a < beside_b {
            pl.x[e.a]
        } else {
            median(inner.iter().map(|v| pl.x[*v]).collect())
        };
        for &v in inner {
            pl.prio[v] = 1500;
        }
        for &v in inner {
            pl.shift(v, want);
        }
        // as far as they all could go, so that they are in line with each other at least
        let reached = if want > pl.x[inner[0]] { inner.iter().map(|v| pl.x[*v]).fold(f32::MAX, f32::min) } else { inner.iter().map(|v| pl.x[*v]).fold(f32::MIN, f32::max) };
        for &v in inner {
            pl.shift(v, reached);
            pl.prio[v] = 1000;
        }
    }
    let left = (0..nv).map(|v| pl.x[v] - vs[v].wl).chain((0..nc).filter(|c| span[*c].is_some()).map(|c| pl.x[lvar(c)])).fold(f32::MAX, f32::min);
    for x in &mut pl.x {
        *x -= left;
    }
    let across = (0..nv).map(|v| pl.x[v] + vs[v].wr).chain((0..nc).filter(|c| span[*c].is_some()).map(|c| pl.x[rvar(c)])).fold(0., f32::max);
    let x = &pl.x;

    // ---- where edges meet their nodes ----
    // where each end meets its node's side: alone, at the middle, or where that makes the edge straight; several, spread about the middle in the order of where they lead
    let node_half = |n: usize| ab(g.nodes[n].w, g.nodes[n].h).0 / 2.;
    let side_span = |n: usize| -> f32 {
        let a = node_half(n) * 2.;
        match &g.nodes[n].shape {
            Shape::Rect(r) => (a - 2. * r.max(12. * u)).max(0.),
            _ => a * 0.6,
        }
    };
    // (edge, which end: false = at `a`, the lower side of the upper node)
    let mut port: Vec<[f32; 2]> = vec![[0., 0.]; es.len()];
    let mut sides: Vec<[Vec<(f32, usize)>; 2]> = (0..nn).map(|_| [Vec::new(), Vec::new()]).collect();
    for (k, e) in es.iter().enumerate() {
        sides[e.a][0].push((x[e.chain[1]], k));
        sides[e.b][1].push((x[e.chain[e.chain.len() - 2]], k));
    }
    // spread about the middle of the side first; then each end slides to where its edge runs straight, where that is on the side, keeping the order of the ends and a little room between them
    for side in 0..2 {
        for n in 0..nn {
            let ends = &mut sides[n][side];
            ends.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.cmp(&q.1)));
            let count = ends.len();
            if count == 0 {
                continue;
            }
            let reach = side_span(n) / 2.;
            let pitch = if count > 1 { (16. * u).min(2. * reach / (count - 1) as f32) } else { 0. };
            let mut at: Vec<f32> = (0..count).map(|i| (i as f32 - (count - 1) as f32 / 2.) * pitch).collect();
            for (i, (_, k)) in ends.iter().enumerate() {
                let e = &es[*k];
                // what the end's piece of the edge leads to: the edge's next place, or the other node's own end
                let other = if side == 0 { e.chain[1] } else { e.chain[e.chain.len() - 2] };
                let toward = x[other] + if e.chain.len() == 2 { port[*k][1 - side] } else { 0. } - x[n];
                if toward.abs() <= reach {
                    at[i] = toward;
                }
            }
            let least = (8. * u).min(pitch);
            for i in 1..count {
                at[i] = at[i].max(at[i - 1] + least);
            }
            for i in (0..count).rev() {
                at[i] = at[i].min(if i + 1 < count { at[i + 1] - least } else { reach.max(at[i].min(reach)) });
            }
            for (i, (_, k)) in ends.iter().enumerate() {
                port[*k][side] = at[i];
            }
        }
    }

    // ---- levels: where two curves in one gap would run along each other, each turns at a level of its own ----
    // the place across the ranks of each end of each piece of each edge
    let piece_x = |k: usize, i: usize| x[es[k].chain[i]] + if i == 0 { port[k][0] } else if i == es[k].chain.len() - 1 { port[k][1] } else { 0. };
    let mut level: Vec<Vec<Option<usize>>> = es.iter().map(|e| vec![None; e.chain.len() - 1]).collect();
    let mut levels = vec![0usize; nr];
    for r in 0..nr.saturating_sub(1) {
        // (edge, piece, from, to), for the pieces that are not straight
        let mut pieces: Vec<(usize, usize, f32, f32)> = Vec::new();
        for (k, e) in es.iter().enumerate() {
            for i in 0..e.chain.len() - 1 {
                if vs[e.chain[i]].rank == r {
                    let (from, to) = (piece_x(k, i), piece_x(k, i + 1));
                    if (from - to).abs() > 0.5 {
                        pieces.push((k, i, from, to));
                    }
                }
            }
        }
        // two that overlap and do not cross would run side by side
        let beside = |p: &(usize, usize, f32, f32), q: &(usize, usize, f32, f32)| {
            let overlap = p.2.min(p.3) < q.2.max(q.3) - 4. * u && q.2.min(q.3) < p.2.max(p.3) - 4. * u;
            overlap && (p.2 - q.2) * (p.3 - q.3) >= 0.
        };
        let mut need: Vec<usize> = (0..pieces.len()).filter(|i| (0..pieces.len()).any(|j| *i != j && beside(&pieces[*i], &pieces[j]))).collect();
        // the ones heading right, the last to set out first, then the ones heading left: a piece then turns above those it would otherwise cross twice
        need.sort_by(|i, j| {
            let (p, q) = (&pieces[*i], &pieces[*j]);
            let (pr, qr) = (p.3 > p.2, q.3 > q.2);
            qr.cmp(&pr).then(if pr { q.2.total_cmp(&p.2) } else { p.2.total_cmp(&q.2) }).then(p.0.cmp(&q.0))
        });
        let mut placed: Vec<(usize, usize)> = Vec::new();
        for i in need {
            let p = &pieces[i];
            let over = |q: &(usize, usize, f32, f32)| p.2.min(p.3) < q.2.max(q.3) + 8. * u && q.2.min(q.3) < p.2.max(p.3) + 8. * u;
            let l = placed.iter().filter(|(j, _)| over(&pieces[*j])).map(|(_, l)| l + 1).max().unwrap_or(0);
            placed.push((i, l));
            level[p.0][p.1] = Some(l);
            levels[r] = levels[r].max(l + 1);
        }
    }

    // ---- places along the ranks ----
    let mut hr = vec![0f32; nr];
    let mut real = vec![false; nr];
    for v in &vs {
        hr[v.rank] = hr[v.rank].max(v.hh);
        real[v.rank] |= v.kind == VK::Real;
    }
    let sep = |r: usize| {
        let plain = if real[r] && real.get(r + 1).copied().unwrap_or(true) { gaps.rank } else { gaps.rank / 2. };
        // a gap grows to hold its levels: a margin either side and 12 between
        if levels[r] > 0 {
            plain.max(2. * level_margin + (levels[r] - 1) as f32 * 12. * u)
        } else {
            plain
        }
    };
    let pad_t = |c: usize| if !horiz && !flip { title_side(c) } else { gaps.pad };
    let pad_b = |c: usize| if !horiz && flip { title_side(c) } else { gaps.pad };
    let mut top_extra = vec![0f32; nc];
    let mut bottom_extra = vec![0f32; nc];
    for &c in &deep {
        let Some((lo, hi)) = span[c] else { continue };
        let kids = |c2: usize| g.clusters[c2].parent == Some(c) && span[c2].is_some();
        top_extra[c] = pad_t(c) + (0..nc).filter(|k| kids(*k) && span[*k].unwrap().0 == lo).map(|k| top_extra[k]).fold(0., f32::max);
        bottom_extra[c] = pad_b(c) + (0..nc).filter(|k| kids(*k) && span[*k].unwrap().1 == hi).map(|k| bottom_extra[k]).fold(0., f32::max);
        if horiz {
            // a title runs along the ranks here: the first rank grows to hold it
            let have: f32 = (lo..=hi).map(|r| hr[r]).sum::<f32>() + (lo..hi).map(sep).sum::<f32>() + top_extra[c] + bottom_extra[c];
            let want = g.clusters[c].title.0 + 2. * gaps.pad - 12. * u;
            if want > have {
                hr[lo] += want - have;
            }
        }
    }
    let mut before = vec![0f32; nr];
    let mut after = vec![0f32; nr];
    for c in 0..nc {
        if let Some((lo, hi)) = span[c] {
            before[lo] = before[lo].max(top_extra[c]);
            after[hi] = after[hi].max(bottom_extra[c]);
        }
    }
    let mut ytop = vec![0f32; nr];
    ytop[0] = before[0];
    for r in 1..nr {
        ytop[r] = ytop[r - 1] + hr[r - 1] + after[r - 1] + sep(r - 1) + before[r];
    }
    let along = ytop[nr - 1] + hr[nr - 1] + after[nr - 1];
    let yc = |r: usize| ytop[r] + hr[r] / 2.;

    // ---- back to the page ----
    let real_p = |p: P| -> P {
        let y = if flip { along - p.1 } else { p.1 };
        if horiz {
            (y, p.0)
        } else {
            (p.0, y)
        }
    };
    (out.w, out.h) = if horiz { (along, across) } else { (across, along) };
    for n in 0..nn {
        out.nodes[n] = real_p((x[n], yc(vs[n].rank)));
    }
    for c in 0..nc {
        if let Some((lo, hi)) = span[c] {
            let (a, b) = (real_p((x[lvar(c)], ytop[lo] - top_extra[c])), real_p((x[rvar(c)], ytop[hi] + hr[hi] + bottom_extra[c])));
            out.clusters[c] = (a.0.min(b.0), a.1.min(b.1), (a.0 - b.0).abs(), (a.1 - b.1).abs());
        }
    }

    // ---- edges ----
    let flow: P = match g.dir {
        Dir::TB => (0., 1.),
        Dir::BT => (0., -1.),
        Dir::LR => (1., 0.),
        Dir::RL => (-1., 0.),
    };
    for (k, e) in es.iter().enumerate() {
        let (a, b) = (e.a, e.b);
        let (ha, hb) = (ab(g.nodes[a].w, g.nodes[a].h).1 / 2., ab(g.nodes[b].w, g.nodes[b].h).1 / 2.);
        let mut pts: Vec<P> = Vec::new();
        let mut label = None;
        let last = e.chain.len() - 1;
        for (i, &d) in e.chain.iter().enumerate() {
            let r = vs[d].rank;
            if i == 0 {
                pts.push((x[a] + port[k][0], yc(r) + ha));
            } else if i == last {
                pts.push((x[b] + port[k][1], yc(r) - hb));
            } else {
                if vs[d].kind == VK::Label {
                    label = Some(real_p((x[d], yc(r))));
                }
                // straight past the rank, and past what the clusters there keep around themselves
                let (from, to) = (ytop[r] - before[r], ytop[r] + hr[r] + after[r]);
                if to - from > 1. {
                    pts.push((x[d], from));
                    pts.push((x[d], to));
                } else {
                    pts.push((x[d], yc(r)));
                }
            }
            if i < last {
                if let Some(l) = level[k][i] {
                    let y = ytop[r] + hr[r] + after[r] + level_margin + l as f32 * 12. * u;
                    pts.push((piece_x(k, i), y));
                    pts.push((piece_x(k, i + 1), y));
                }
            }
        }
        let mut pts: Vec<P> = pts.into_iter().map(real_p).collect();
        // onto the outlines: from each side's line in to the shape
        let n = pts.len();
        pts[0] = enter(&g.nodes[a], out.nodes[a], pts[0], (-flow.0, -flow.1));
        pts[n - 1] = enter(&g.nodes[b], out.nodes[b], pts[n - 1], flow);
        let edge = &g.edges[e.idx];
        if e.rev {
            pts.reverse();
        }
        // an end at a cluster stops at the cluster's box
        if let End::Cluster(c) = edge.from {
            leave_box(&mut pts, out.clusters[c]);
        }
        if let End::Cluster(c) = edge.to {
            pts.reverse();
            leave_box(&mut pts, out.clusters[c]);
            pts.reverse();
        }
        let (from, to) = (pts[0], pts[pts.len() - 1]);
        out.edges[e.idx] = Route { points: smooth(&pts, horiz, edge.trim.0, edge.trim.1, u), label, from, to };
    }

    // ---- self-loops: out of the side across the flow and back, their labels beyond ----
    for n in 0..nn {
        if loops[n].is_empty() {
            continue;
        }
        let (cx, cy) = (x[n], yc(vs[n].rank));
        let (a, b) = ab(g.nodes[n].w, g.nodes[n].h);
        let count = loops[n].len();
        let total: f32 = loops[n].iter().map(|i| loop_slot(*i)).sum();
        let far = gaps.reach + (count - 1) as f32 * 8. * u;
        let mut y = cy - total / 2.;
        for (k, &i) in loops[n].iter().enumerate() {
            let spread = (b / 2. - 4. * u).min(8. * u + k as f32 * 6. * u).max(2. * u);
            let reach = gaps.reach + k as f32 * 8. * u;
            let edge_x = cx + a / 2.;
            // the Bézier Pele draws, in steps
            let piece = [(edge_x, cy - spread), (edge_x + reach, cy - 2. * spread), (edge_x + reach, cy + 2. * spread), (edge_x, cy + spread)];
            let mut pts: Vec<P> = (0..=12).map(|s| real_p(crate::curve::bezier_at(&piece, s as f32 / 12.))).collect();
            let inward = real_p((cx - 1., 0.));
            let origin = real_p((cx, 0.));
            let dir = (inward.0 - origin.0, inward.1 - origin.1);
            pts[0] = enter(&g.nodes[n], out.nodes[n], pts[0], dir);
            let last = pts.len() - 1;
            pts[last] = enter(&g.nodes[n], out.nodes[n], pts[last], dir);
            let slot = loop_slot(i);
            let label = g.edges[i].label.map(|l| real_p((edge_x + far + 4. * u + 4. * u + ab(l.0, l.1).0 / 2., y + slot / 2.)));
            y += slot;
            let (from, to) = (pts[0], pts[last]);
            out.edges[i] = Route { points: pts, label, from, to };
        }
    }
    out
}

/// Where a line from `p` along `d` first meets a node's outline: `p` is
/// on the side of the node's box, and outlines that fall away from the
/// box there (a circle, a diamond) are further in.
fn enter(node: &Node, c: P, p: P, d: P) -> P {
    let (hw, hh) = (node.w / 2., node.h / 2.);
    // along the side from its middle, and the box's depth that way
    let (t, half, depth) = if d.0.abs() > d.1.abs() { (p.1 - c.1, hh, hw) } else { (p.0 - c.0, hw, hh) };
    let inset = match &node.shape {
        Shape::Rect(r) => {
            let r = r.min(half).min(depth);
            let over = t.abs() - (half - r);
            if over > 0. {
                r - (r * r - over.min(r).powi(2)).max(0.).sqrt()
            } else {
                0.
            }
        }
        Shape::Ellipse => {
            let k = (t.abs() / half.max(0.01)).min(1.);
            depth * (1. - (1. - k * k).sqrt())
        }
        Shape::Poly(points) => {
            // the first crossing of the outline, going in
            let mut best = f32::MAX;
            for i in 0..points.len() {
                let (a, b) = (points[i], points[(i + 1) % points.len()]);
                let (a, b) = ((a.0 + c.0, a.1 + c.1), (b.0 + c.0, b.1 + c.1));
                let (ex, ey) = (b.0 - a.0, b.1 - a.1);
                let den = d.0 * ey - d.1 * ex;
                if den.abs() < 1e-6 {
                    continue;
                }
                let s = ((a.0 - p.0) * ey - (a.1 - p.1) * ex) / den;
                let w = ((a.0 - p.0) * d.1 - (a.1 - p.1) * d.0) / den;
                if s >= -0.01 && (-0.001..=1.001).contains(&w) {
                    best = best.min(s.max(0.));
                }
            }
            if best == f32::MAX {
                0.
            } else {
                best.min(2. * depth)
            }
        }
    };
    (p.0 + d.0 * inset, p.1 + d.1 * inset)
}

/// Cut the start of a line that begins inside `r` back to where it
/// leaves it.
fn leave_box(pts: &mut Vec<P>, r: R) {
    let inside = |p: P| p.0 > r.0 && p.0 < r.0 + r.2 && p.1 > r.1 && p.1 < r.1 + r.3;
    let Some(first_out) = pts.iter().position(|p| !inside(*p)) else { return };
    if first_out == 0 {
        return;
    }
    let (a, b) = (pts[first_out - 1], pts[first_out]);
    // the last point of the piece from a to b that is still inside
    let (mut lo, mut hi) = (0f32, 1f32);
    for _ in 0..24 {
        let mid = (lo + hi) / 2.;
        if inside((a.0 + (b.0 - a.0) * mid, a.1 + (b.1 - a.1) * mid)) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let at = (a.0 + (b.0 - a.0) * hi, a.1 + (b.1 - a.1) * hi);
    pts.drain(..first_out);
    pts.insert(0, at);
}

/// How far along the flow the handles of an S reach, as a share of the
/// way it travels along it (Pele's `ease`): half for an even S, less for
/// one that runs much further across than along.
fn ease(across: f32, along: f32) -> f32 {
    (4. * along.abs() / across.abs().max(1.)).clamp(0.25, 0.5)
}

/// A route as the line that is drawn: straight between points in line,
/// one S that leaves and arrives along the flow between points that are
/// not, its ends cut back for their markers with a short straight run
/// into each. The curve is given in steps short enough that the smooth
/// line through them is the curve.
fn smooth(route: &[P], horiz: bool, trim_from: f32, trim_to: f32, u: f32) -> Vec<P> {
    let mut pts: Vec<P> = Vec::new();
    for p in route {
        if pts.last().is_none_or(|q: &P| (q.0 - p.0).abs() > 0.01 || (q.1 - p.1).abs() > 0.01) {
            pts.push(*p);
        }
    }
    if pts.len() < 2 {
        return pts;
    }
    let aligned = |a: P, b: P| (a.0 - b.0).abs() < 0.01 || (a.1 - b.1).abs() < 0.01;
    // the way the line heads from a to b: along the flow where an S joins them
    let unit = |a: P, b: P| -> P {
        if aligned(a, b) {
            let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt().max(0.01);
            ((b.0 - a.0) / len, (b.1 - a.1) / len)
        } else if horiz {
            ((b.0 - a.0).signum(), 0.)
        } else {
            (0., (b.1 - a.1).signum())
        }
    };
    let n = pts.len();
    let (su, eu) = (unit(pts[0], pts[1]), unit(pts[n - 2], pts[n - 1]));
    let run = |a: P, b: P, d: P| (b.0 - a.0).abs() * d.0.abs() + (b.1 - a.1).abs() * d.1.abs();
    let (srun, erun) = (run(pts[0], pts[1], su), run(pts[n - 2], pts[n - 1], eu));
    // never cut back more than the end's own piece can give
    let (trim_from, trim_to) = (trim_from.min(srun * 0.6), trim_to.min(erun * 0.6));
    pts[0] = (pts[0].0 + su.0 * trim_from, pts[0].1 + su.1 * trim_from);
    pts[n - 1] = (pts[n - 1].0 - eu.0 * trim_to, pts[n - 1].1 - eu.1 * trim_to);
    // a curve into a marker runs straight a little way first
    if trim_to > 0. && !aligned(pts[n - 2], pts[n - 1]) {
        let lead = (6. * u).min((erun - trim_to) / 4.);
        if lead >= 1. {
            let e = pts[n - 1];
            pts.insert(n - 1, (e.0 - eu.0 * lead, e.1 - eu.1 * lead));
        }
    }
    if trim_from > 0. && !aligned(pts[0], pts[1]) {
        let lead = (6. * u).min((srun - trim_from) / 4.);
        if lead >= 1. {
            let s = pts[0];
            pts.insert(1, (s.0 + su.0 * lead, s.1 + su.1 * lead));
        }
    }
    let n = pts.len();
    let len = |i: usize| (pts[i].0 - pts[i - 1].0).abs() + (pts[i].1 - pts[i - 1].1).abs();
    let upright = |i: usize| (pts[i].0 - pts[i - 1].0).abs() < 0.01;
    // whether the line turns a corner at point i, from running one way to running the other
    let turns = |i: usize| i > 0 && i + 1 < n && aligned(pts[i - 1], pts[i]) && aligned(pts[i], pts[i + 1]) && len(i) >= 0.01 && len(i + 1) >= 0.01 && upright(i) != upright(i + 1);
    let mut out = vec![pts[0]];
    let mut at = pts[0];
    let line_to = |out: &mut Vec<P>, at: &mut P, b: P| {
        let a = *at;
        let l = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        if l < 0.01 {
            return;
        }
        // pinned near each end, so the smooth line through the steps stays straight here
        if l > 8. {
            let d = ((b.0 - a.0) / l, (b.1 - a.1) / l);
            out.push((a.0 + d.0 * 2., a.1 + d.1 * 2.));
            out.push((b.0 - d.0 * 2., b.1 - d.1 * 2.));
        }
        out.push(b);
        *at = b;
    };
    let curve_to = |out: &mut Vec<P>, at: &mut P, c1: P, c2: P, b: P| {
        let piece = [*at, c1, c2, b];
        for s in 1..=10 {
            out.push(crate::curve::bezier_at(&piece, s as f32 / 10.));
        }
        *at = b;
    };
    for i in 1..n {
        let (a, b) = (pts[i - 1], pts[i]);
        if !aligned(a, b) {
            let (along, across) = if horiz { (b.0 - at.0, b.1 - at.1) } else { (b.1 - at.1, b.0 - at.0) };
            let k = along.abs() * ease(across, along) * along.signum();
            let h = if horiz { (k, 0.) } else { (0., k) };
            let from = at;
            curve_to(&mut out, &mut at, (from.0 + h.0, from.1 + h.1), (b.0 - h.0, b.1 - h.1), b);
            continue;
        }
        if !turns(i) {
            line_to(&mut out, &mut at, b);
            continue;
        }
        // a wide turn: it takes half of a leg it shares with the next turn, and of a leg that ends at a node all but a short straight run
        let whole = |l: f32| l - (6. * u).min(l / 4.);
        let before = if turns(i - 1) { len(i) / 2. } else { whole(len(i)) };
        let after = if turns(i + 1) { len(i + 1) / 2. } else { whole(len(i + 1)) };
        let (p, q) = (unit(a, b), unit(b, pts[i + 1]));
        line_to(&mut out, &mut at, (b.0 - p.0 * before, b.1 - p.1 * before));
        let end = (b.0 + q.0 * after, b.1 + q.1 * after);
        curve_to(&mut out, &mut at, (b.0 - p.0 * before * 0.38, b.1 - p.1 * before * 0.38), (b.0 + q.0 * after * 0.38, b.1 + q.1 * after * 0.38), end);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gaps() -> Gaps {
        Gaps { node: 40., edge: 16., rank: 48., pad: 20., title: 16., reach: 26., u: 1. }
    }

    fn node(w: f32, h: f32, cluster: Option<usize>) -> Node {
        Node { w, h, shape: Shape::Rect(4.), cluster }
    }

    fn edge(a: usize, b: usize) -> Edge {
        Edge { from: End::Node(a), to: End::Node(b), label: None, minlen: 1, trim: (0., 0.) }
    }

    fn graph(dir: Dir, n: usize, edges: &[(usize, usize)]) -> Graph {
        Graph { dir, nodes: (0..n).map(|_| node(60., 30., None)).collect(), edges: edges.iter().map(|(a, b)| edge(*a, *b)).collect(), clusters: Vec::new(), gaps: gaps() }
    }

    #[test]
    fn a_chain_runs_straight_down() {
        let l = lay(&graph(Dir::TB, 3, &[(0, 1), (1, 2)]));
        assert!(l.nodes[0].1 < l.nodes[1].1 && l.nodes[1].1 < l.nodes[2].1);
        assert!((l.nodes[0].0 - l.nodes[1].0).abs() < 0.01 && (l.nodes[1].0 - l.nodes[2].0).abs() < 0.01);
        assert_eq!(l.nodes[1].1 - l.nodes[0].1, 30. + 48.);
    }

    #[test]
    fn the_direction_turns_the_layout() {
        let lr = lay(&graph(Dir::LR, 2, &[(0, 1)]));
        assert!(lr.nodes[0].0 < lr.nodes[1].0 && (lr.nodes[0].1 - lr.nodes[1].1).abs() < 0.01);
        let bt = lay(&graph(Dir::BT, 2, &[(0, 1)]));
        assert!(bt.nodes[0].1 > bt.nodes[1].1);
        let rl = lay(&graph(Dir::RL, 2, &[(0, 1)]));
        assert!(rl.nodes[0].0 > rl.nodes[1].0);
    }

    #[test]
    fn an_edge_ends_on_the_sides_of_its_nodes() {
        let l = lay(&graph(Dir::TB, 2, &[(0, 1)]));
        let p = &l.edges[0].points;
        assert!((p[0].1 - (l.nodes[0].1 + 15.)).abs() < 0.01, "{p:?}");
        assert!((p[p.len() - 1].1 - (l.nodes[1].1 - 15.)).abs() < 0.01, "{p:?}");
    }

    #[test]
    fn a_cycle_is_laid_out_with_one_edge_backwards() {
        let l = lay(&graph(Dir::TB, 3, &[(0, 1), (1, 2), (2, 0)]));
        assert!(l.nodes[0].1 < l.nodes[1].1 && l.nodes[1].1 < l.nodes[2].1);
        // the edge back still runs from its own start to its own end
        let p = &l.edges[2].points;
        assert!(p[0].1 > p[p.len() - 1].1);
    }

    #[test]
    fn siblings_in_a_rank_do_not_overlap() {
        let l = lay(&graph(Dir::TB, 4, &[(0, 1), (0, 2), (0, 3)]));
        let mut xs: Vec<f32> = (1..4).map(|n| l.nodes[n].0).collect();
        xs.sort_by(|a, b| a.total_cmp(b));
        assert!(xs[1] - xs[0] >= 100. - 0.01 && xs[2] - xs[1] >= 100. - 0.01, "{xs:?}");
        // and their parent is over the middle one
        assert!((l.nodes[0].0 - xs[1]).abs() < 0.5, "{} {xs:?}", l.nodes[0].0);
    }

    #[test]
    fn a_labelled_edge_has_room_for_its_label() {
        let mut g = graph(Dir::TB, 2, &[(0, 1)]);
        g.edges[0].label = Some((50., 20.));
        let l = lay(&g);
        let at = l.edges[0].label.unwrap();
        assert!(at.1 - 10. > l.nodes[0].1 + 15. && at.1 + 10. < l.nodes[1].1 - 15.);
    }

    #[test]
    fn a_cluster_holds_its_nodes_and_no_others() {
        let mut g = graph(Dir::TB, 4, &[(0, 1), (0, 2), (2, 3), (1, 3)]);
        g.clusters.push(Cluster { parent: None, title: (40., 16.), dir: None });
        g.nodes[1].cluster = Some(0);
        let l = lay(&g);
        let c = l.clusters[0];
        let inside = |n: usize| l.nodes[n].0 - 30. >= c.0 && l.nodes[n].0 + 30. <= c.0 + c.2 && l.nodes[n].1 - 15. >= c.1 && l.nodes[n].1 + 15. <= c.1 + c.3;
        let apart = |n: usize| l.nodes[n].0 + 30. <= c.0 || l.nodes[n].0 - 30. >= c.0 + c.2 || l.nodes[n].1 + 15. <= c.1 || l.nodes[n].1 - 15. >= c.1 + c.3;
        assert!(inside(1));
        assert!(apart(0) && apart(2) && apart(3), "{l:?}");
    }

    #[test]
    fn a_sealed_cluster_is_laid_out_in_its_own_direction() {
        let mut g = graph(Dir::TB, 3, &[(0, 1)]);
        g.clusters.push(Cluster { parent: None, title: (40., 16.), dir: Some(Dir::LR) });
        g.nodes[0].cluster = Some(0);
        g.nodes[1].cluster = Some(0);
        g.edges.push(Edge { from: End::Cluster(0), to: End::Node(2), label: None, minlen: 1, trim: (0., 0.) });
        let l = lay(&g);
        assert!(l.nodes[0].0 < l.nodes[1].0 && (l.nodes[0].1 - l.nodes[1].1).abs() < 0.01);
        assert!(l.nodes[2].1 > l.clusters[0].1 + l.clusters[0].3);
        // the edge from the cluster starts on its box
        let p = l.edges[1].points[0];
        assert!((p.1 - (l.clusters[0].1 + l.clusters[0].3)).abs() < 0.01, "{p:?} {:?}", l.clusters[0]);
    }

    #[test]
    fn a_self_loop_has_a_route_beside_its_node() {
        let mut g = graph(Dir::TB, 2, &[(0, 1), (0, 0)]);
        g.edges[1].label = Some((40., 16.));
        let l = lay(&g);
        let p = &l.edges[1].points;
        assert!(p.len() > 2);
        assert!(p.iter().all(|q| q.0 >= l.nodes[0].0 + 30. - 0.01));
        assert!(l.edges[1].label.unwrap().0 > l.nodes[0].0 + 30. + 26.);
    }

    /// Where a route runs level, across a flow that runs down: (y, from, to).
    fn level_runs(points: &[P]) -> Vec<(f32, f32, f32)> {
        let mut out: Vec<(f32, f32, f32)> = Vec::new();
        for w in points.windows(2) {
            if (w[0].1 - w[1].1).abs() < 0.01 && (w[0].0 - w[1].0).abs() > 0.5 {
                match out.last_mut() {
                    Some(last) if (last.0 - w[0].1).abs() < 0.01 => (last.1, last.2) = (last.1.min(w[0].0.min(w[1].0)), last.2.max(w[0].0.max(w[1].0))),
                    _ => out.push((w[0].1, w[0].0.min(w[1].0), w[0].0.max(w[1].0))),
                }
            }
        }
        out
    }

    #[test]
    fn edges_that_would_run_side_by_side_turn_at_levels_of_their_own() {
        // four children: two of the edges head right, one beyond the other
        let l = lay(&graph(Dir::TB, 5, &[(0, 1), (0, 2), (0, 3), (0, 4)]));
        let mut order: Vec<usize> = (1..5).collect();
        order.sort_by(|a, b| l.nodes[*a].0.total_cmp(&l.nodes[*b].0));
        // where each is level: at the middle of its way across, between its two turns
        let level = |n: usize| {
            let p = &l.edges[n - 1].points;
            let mid = (p[0].0 + p[p.len() - 1].0) / 2.;
            p.iter().min_by(|a, b| (a.0 - mid).abs().total_cmp(&(b.0 - mid).abs())).unwrap().1
        };
        let (near, far) = (level(order[2]), level(order[3]));
        assert!((far - near).abs() >= 12. - 0.01 && far < near, "{near} {far}");
        // and the gap between the ranks grew to hold them
        assert!(l.nodes[1].1 - l.nodes[0].1 >= 30. + 56. + 12. - 0.01);
    }

    #[test]
    fn a_lone_curve_has_no_level() {
        let l = lay(&graph(Dir::TB, 3, &[(0, 1), (0, 2)]));
        assert!(level_runs(&l.edges[0].points).is_empty() && level_runs(&l.edges[1].points).is_empty());
        assert_eq!(l.nodes[1].1 - l.nodes[0].1, 30. + 48.);
    }

    #[test]
    fn where_two_branches_join_the_chain_is_back_on_its_axis() {
        // 0 -> 1 -> (2 | 3) -> 4 -> 5, the branch through 3 one rank longer
        let mut g = graph(Dir::TB, 7, &[(0, 1), (1, 2), (1, 3), (3, 6), (2, 4), (6, 4), (4, 5)]);
        g.nodes[2].w = 200.;
        let l = lay(&g);
        for n in [1, 4, 5] {
            assert!((l.nodes[n].0 - l.nodes[0].0).abs() < 0.01, "node {n}: {:?}", l.nodes);
        }
    }

    #[test]
    fn a_cluster_an_edge_leads_into_is_ranked_after_the_whole_of_the_one_it_leaves() {
        // cluster 0 holds 0 -> 1 and 2; cluster 1 holds 3 and 4; 0 -> 3
        let mut g = graph(Dir::LR, 5, &[(0, 1), (0, 3)]);
        g.clusters.push(Cluster { parent: None, title: (0., 0.), dir: None });
        g.clusters.push(Cluster { parent: None, title: (0., 0.), dir: None });
        for (n, c) in [(0, 0), (1, 0), (2, 0), (3, 1), (4, 1)] {
            g.nodes[n].cluster = Some(c);
        }
        let l = lay(&g);
        let (a, b) = (l.clusters[0], l.clusters[1]);
        assert!(a.0 + a.2 <= b.0, "{a:?} {b:?}");
    }
}
