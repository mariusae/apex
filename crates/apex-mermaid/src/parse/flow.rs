//! Flowcharts: `flowchart LR` (or `graph`), then nodes, links between
//! them and subgraphs around them.

use std::collections::BTreeMap;

use super::{err, label, passed_over, word};
use crate::model::{Dir, Flow, FlowEdge, FlowEnd, FlowGroup, FlowNode, NodeShape, Stroke, Tip};
use crate::Error;

struct Reader {
    flow: Flow,
    ids: BTreeMap<String, usize>,
    /// The subgraphs now open, innermost last.
    open: Vec<usize>,
}

/// A link as written: `-->`, `-.->`, `<==>`, `--- `, with its label.
struct Link {
    stroke: Stroke,
    tail: Tip,
    head: Tip,
    len: usize,
    label: String,
}

pub(super) fn parse(lines: &[&str]) -> Result<Flow, Error> {
    let mut r = Reader { flow: Flow { dir: Dir::TB, nodes: Vec::new(), edges: Vec::new(), groups: Vec::new() }, ids: BTreeMap::new(), open: Vec::new() };
    let head: Vec<char> = lines[0].chars().collect();
    // the header: the kind, a direction, and perhaps statements after a `;`
    let mut i = 0;
    let mut words = Vec::new();
    while i < head.len() && head[i] != ';' {
        let start = i;
        while i < head.len() && !head[i].is_whitespace() && head[i] != ';' {
            i += 1;
        }
        if i > start {
            words.push(head[start..i].iter().collect::<String>());
        }
        while i < head.len() && head[i].is_whitespace() {
            i += 1;
        }
    }
    match words.get(1).map(String::as_str) {
        None => {}
        Some(w) => match Dir::read(w).or(match w {
            ">" => Some(Dir::LR),
            "<" => Some(Dir::RL),
            "^" => Some(Dir::BT),
            "v" => Some(Dir::TB),
            _ => None,
        }) {
            Some(d) => r.flow.dir = d,
            None => return err(format!("a flowchart cannot run {w}")),
        },
    }
    if i < head.len() {
        r.chain(&head[i + 1..])?;
    }
    let mut skipping = false;
    for line in &lines[1..] {
        // `accDescr { ... }` runs over lines
        if skipping {
            skipping = !line.contains('}');
            continue;
        }
        let (first, rest) = word(line);
        match first {
            "subgraph" => r.subgraph(rest),
            "end" if rest.is_empty() || rest == ";" => {
                if r.open.pop().is_none() {
                    return err("an end with no subgraph to end");
                }
            }
            "direction" => match Dir::read(rest.trim_end_matches(';').trim()) {
                Some(d) => match r.open.last() {
                    Some(g) => r.flow.groups[*g].dir = Some(d),
                    None => r.flow.dir = d,
                },
                None => return err(format!("a flowchart cannot run {rest}")),
            },
            "accDescr" if rest.starts_with('{') => skipping = !rest.contains('}'),
            // `class a,b name` styles nodes; a node called `class` would be odd
            "class" => {}
            f if passed_over(f) => {}
            _ => r.chain(&line.chars().collect::<Vec<_>>())?,
        }
    }
    r.finish()
}

impl Reader {
    fn subgraph(&mut self, rest: &str) {
        let rest = rest.trim_end_matches(';').trim();
        let (id, title) = match rest.find('[') {
            Some(i) if rest.ends_with(']') => (rest[..i].trim().to_string(), label(&rest[i + 1..rest.len() - 1])),
            _ => {
                let t = label(rest);
                (t.clone(), t)
            }
        };
        let id = if id.is_empty() { format!("\u{0}subgraph{}", self.flow.groups.len()) } else { id };
        self.flow.groups.push(FlowGroup { id, title, parent: self.open.last().copied(), dir: None });
        self.open.push(self.flow.groups.len() - 1);
    }

    /// The node called `id`, made if it is new; a subgraph that mentions
    /// it first has it.
    fn node(&mut self, id: &str) -> usize {
        let n = match self.ids.get(id) {
            Some(n) => *n,
            None => {
                self.flow.nodes.push(FlowNode { id: id.to_string(), label: id.to_string(), shape: NodeShape::Rect, group: None });
                self.ids.insert(id.to_string(), self.flow.nodes.len() - 1);
                self.flow.nodes.len() - 1
            }
        };
        if self.flow.nodes[n].group.is_none() {
            self.flow.nodes[n].group = self.open.last().copied();
        }
        n
    }

    /// A statement: nodes, and links from each group of them to the next
    /// (`a & b --> c --> d`); several, between `;`.
    fn chain(&mut self, s: &[char]) -> Result<(), Error> {
        let mut i = 0;
        loop {
            let mut from: Option<(Vec<usize>, Link)> = None;
            loop {
                skip(s, &mut i);
                if i >= s.len() || s[i] == ';' {
                    if from.is_some() {
                        return err(format!("a link to nothing: {}", s.iter().collect::<String>()));
                    }
                    break;
                }
                let mut group = vec![self.one(s, &mut i)?];
                loop {
                    skip(s, &mut i);
                    if i < s.len() && s[i] == '&' {
                        i += 1;
                        skip(s, &mut i);
                        group.push(self.one(s, &mut i)?);
                    } else {
                        break;
                    }
                }
                if let Some((prev, link)) = from.take() {
                    for a in &prev {
                        for b in &group {
                            self.flow.edges.push(FlowEdge { from: FlowEnd::Node(*a), to: FlowEnd::Node(*b), label: link.label.clone(), stroke: link.stroke, tail: link.tail, head: link.head, len: link.len });
                        }
                    }
                }
                skip(s, &mut i);
                if i >= s.len() || s[i] == ';' {
                    break;
                }
                match link(s, &mut i) {
                    Some(l) => from = Some((group, l)),
                    None => return err(format!("not a flowchart statement: {}", s.iter().collect::<String>())),
                }
            }
            if i >= s.len() {
                return Ok(());
            }
            i += 1;
        }
    }

    /// One node: its id, and perhaps its shape and words.
    fn one(&mut self, s: &[char], i: &mut usize) -> Result<usize, Error> {
        let start = *i;
        while *i < s.len() {
            let c = s[*i];
            let next = s.get(*i + 1).copied().unwrap_or(' ');
            let inside = *i > start && (next.is_alphanumeric() || next == '_');
            if c.is_whitespace() || matches!(c, '[' | '(' | '{' | '>' | '&' | ';' | ':' | '<' | '=' | '~' | '@' | '|' | '"') || (matches!(c, '-' | '.') && !inside) {
                break;
            }
            *i += 1;
        }
        if *i == start {
            return err(format!("not a flowchart statement: {}", s.iter().collect::<String>()));
        }
        let id: String = s[start..*i].iter().collect();
        let n = self.node(&id);
        if let Some((shape, text)) = shape(s, i)? {
            self.flow.nodes[n].shape = shape;
            self.flow.nodes[n].label = label(&text);
        }
        // `@{ shape: ..., label: "..." }`
        if s[*i..].starts_with(&['@', '{']) {
            let end = s[*i..].iter().position(|c| *c == '}').map(|e| *i + e).ok_or_else(|| Error("apex-mermaid: an unclosed @{".into()))?;
            let body: String = s[*i + 2..end].iter().collect();
            *i = end + 1;
            for part in body.split(',') {
                if let Some((k, v)) = part.split_once(':') {
                    match k.trim() {
                        "label" => self.flow.nodes[n].label = label(v),
                        "shape" => self.flow.nodes[n].shape = named(v.trim()),
                        _ => {}
                    }
                }
            }
        }
        // `:::name` styles it
        if s[*i..].starts_with(&[':', ':', ':']) {
            *i += 3;
            while *i < s.len() && (s[*i].is_alphanumeric() || matches!(s[*i], '_' | '-')) {
                *i += 1;
            }
        }
        Ok(n)
    }

    /// Ends that name subgraphs become ends at them, and a subgraph with
    /// nothing in it is a node after all.
    fn finish(mut self) -> Result<Flow, Error> {
        let flow = &mut self.flow;
        let mut full = vec![false; flow.groups.len()];
        for n in &flow.nodes {
            let named_as_group = flow.groups.iter().any(|g| g.id == n.id);
            let mut g = n.group.filter(|_| !named_as_group);
            while let Some(x) = g {
                full[x] = true;
                g = flow.groups[x].parent;
            }
        }
        // a node is dropped when a subgraph that holds something has its name
        let mut to: Vec<Option<FlowEnd>> = Vec::new();
        let mut kept = Vec::new();
        for n in flow.nodes.drain(..) {
            match (0..flow.groups.len()).find(|g| flow.groups[*g].id == n.id && full[*g]) {
                Some(g) => to.push(Some(FlowEnd::Group(g))),
                None => {
                    to.push(Some(FlowEnd::Node(kept.len())));
                    kept.push(n);
                }
            }
        }
        flow.nodes = kept;
        // an empty subgraph: a node with its title, where it stood
        let mut group_to: Vec<Option<usize>> = vec![None; full.len()];
        let mut groups = Vec::new();
        for (g, group) in flow.groups.iter().enumerate() {
            if full[g] {
                group_to[g] = Some(groups.len());
                groups.push(group.clone());
            } else {
                match flow.nodes.iter_mut().find(|n| n.id == group.id) {
                    Some(n) if n.label == n.id => n.label = group.title.clone(),
                    Some(_) => {}
                    None => flow.nodes.push(FlowNode { id: group.id.clone(), label: group.title.clone(), shape: NodeShape::Rect, group: group.parent }),
                }
            }
        }
        let nearest = |mut g: Option<usize>| loop {
            match g {
                Some(x) if group_to[x].is_none() => g = flow.groups[x].parent,
                Some(x) => return group_to[x],
                None => return None,
            }
        };
        for g in &mut groups {
            g.parent = nearest(g.parent);
        }
        for n in &mut flow.nodes {
            n.group = nearest(n.group);
        }
        for e in &mut flow.edges {
            for end in [&mut e.from, &mut e.to] {
                if let FlowEnd::Node(n) = *end {
                    *end = match to[n] {
                        Some(FlowEnd::Group(g)) => FlowEnd::Group(group_to[g].unwrap_or(0)),
                        Some(other) => other,
                        None => *end,
                    };
                }
            }
        }
        flow.groups = groups;
        Ok(self.flow)
    }
}

fn skip(s: &[char], i: &mut usize) {
    while *i < s.len() && s[*i].is_whitespace() {
        *i += 1;
    }
}

/// A shape named in `@{ shape: ... }`: the ones there are drawings for.
fn named(name: &str) -> NodeShape {
    match name {
        "rounded" | "event" => NodeShape::Round,
        "stadium" | "pill" | "terminal" => NodeShape::Stadium,
        "subproc" | "subroutine" | "fr-rect" | "framed-rectangle" => NodeShape::Subroutine,
        "cyl" | "cylinder" | "database" | "db" => NodeShape::Cylinder,
        "circle" | "circ" | "sm-circ" => NodeShape::Circle,
        "dbl-circ" | "double-circle" => NodeShape::DoubleCircle,
        "diam" | "diamond" | "decision" | "question" => NodeShape::Diamond,
        "hex" | "hexagon" | "prepare" => NodeShape::Hexagon,
        "lean-r" | "lean-right" | "in-out" => NodeShape::Lean,
        "lean-l" | "lean-left" | "out-in" => NodeShape::LeanBack,
        "trap-b" | "trapezoid" | "priority" => NodeShape::Trapezoid,
        "trap-t" | "inv-trapezoid" | "manual" => NodeShape::TrapezoidInv,
        "odd" => NodeShape::Flag,
        _ => NodeShape::Rect,
    }
}

/// The shape and words after a node's id, if it has them: `[words]`,
/// `("words")`, `{{words}}`, ...
fn shape(s: &[char], i: &mut usize) -> Result<Option<(NodeShape, String)>, Error> {
    const SHAPES: [(&str, &[&str], NodeShape); 14] = [
        ("(((", &[")))"], NodeShape::DoubleCircle),
        ("((", &["))"], NodeShape::Circle),
        ("([", &["])"], NodeShape::Stadium),
        ("[[", &["]]"], NodeShape::Subroutine),
        ("[(", &[")]"], NodeShape::Cylinder),
        ("[/", &["/]", "\\]"], NodeShape::Lean),
        ("[\\", &["\\]", "/]"], NodeShape::LeanBack),
        ("{{", &["}}"], NodeShape::Hexagon),
        ("(-", &["-)"], NodeShape::Stadium),
        ("(", &[")"], NodeShape::Round),
        ("[", &["]"], NodeShape::Rect),
        ("{", &["}"], NodeShape::Diamond),
        (">", &["]"], NodeShape::Flag),
        ("\u{0}", &[], NodeShape::Rect),
    ];
    let at = |i: usize, t: &str| s[i.min(s.len())..].iter().zip(t.chars()).filter(|(a, b)| **a == *b).count() == t.chars().count() && s.len() >= i + t.chars().count();
    let Some((open, closes, mut shape)) = SHAPES.iter().find(|(open, ..)| at(*i, open)).copied() else {
        return Ok(None);
    };
    let mut j = *i + open.chars().count();
    while j < s.len() && s[j].is_whitespace() {
        j += 1;
    }
    let start = j;
    if j < s.len() && s[j] == '"' {
        // quoted: anything up to the closing quote
        j += 1;
        while j < s.len() && s[j] != '"' {
            j += 1;
        }
        j += 1;
        while j < s.len() && s[j].is_whitespace() {
            j += 1;
        }
        let text: String = s[start..j.min(s.len())].iter().collect();
        for (k, close) in closes.iter().enumerate() {
            if at(j, close) {
                if k == 1 {
                    shape = if shape == NodeShape::Lean { NodeShape::Trapezoid } else { NodeShape::TrapezoidInv };
                }
                *i = j + close.chars().count();
                return Ok(Some((shape, text)));
            }
        }
        return err(format!("a node's words are not closed: {}", s.iter().collect::<String>()));
    }
    while j < s.len() {
        for (k, close) in closes.iter().enumerate() {
            if at(j, close) {
                if k == 1 {
                    shape = if shape == NodeShape::Lean { NodeShape::Trapezoid } else { NodeShape::TrapezoidInv };
                }
                *i = j + close.chars().count();
                return Ok(Some((shape, s[start..j].iter().collect())));
            }
        }
        j += 1;
    }
    err(format!("a node's words are not closed: {}", s.iter().collect::<String>()))
}

/// A link at `i`, if there is one: an optional tail (`<`, `x`, `o`), a
/// line (`--`, `==`, `-.-`, `~~~`), words inside it (`-- words -->`) or
/// after it between bars (`-->|words|`), and an optional head.
fn link(s: &[char], i: &mut usize) -> Option<Link> {
    let get = |j: usize| s.get(j).copied().unwrap_or('\0');
    let mut j = *i;
    let mut tail = Tip::None;
    if get(j) == '<' {
        tail = Tip::Arrow;
        j += 1;
    } else if matches!(get(j), 'x' | 'o') && matches!(get(j + 1), '-' | '=') {
        tail = if get(j) == 'x' { Tip::Cross } else { Tip::Circle };
        j += 1;
    }
    let run = |j: &mut usize, c: char| {
        let start = *j;
        while get(*j) == c {
            *j += 1;
        }
        *j - start
    };
    // a head right after the line
    let head_at = |j: &mut usize, loose: bool| -> Tip {
        match get(*j) {
            '>' => {
                *j += 1;
                Tip::Arrow
            }
            c @ ('x' | 'o') if loose || get(*j + 1).is_whitespace() || matches!(get(*j + 1), '\0' | '|') => {
                *j += 1;
                if c == 'x' {
                    Tip::Cross
                } else {
                    Tip::Circle
                }
            }
            _ => Tip::None,
        }
    };
    // words inside the line: up to where a line of this kind takes up again
    let inner = |from: usize, closer: &[&str]| -> Option<(String, usize)> {
        let mut k = from;
        let mut quoted = false;
        while k < s.len() {
            if s[k] == '"' {
                quoted = !quoted;
            } else if !quoted && closer.iter().any(|c| c.chars().enumerate().all(|(n, ch)| get(k + n) == ch)) {
                let text: String = s[from..k].iter().collect();
                return if text.trim().is_empty() { None } else { Some((text, k)) };
            }
            k += 1;
        }
        None
    };
    let (stroke, mut len, head, mut words);
    words = String::new();
    match get(j) {
        '~' => {
            let n = run(&mut j, '~');
            if n < 3 {
                return None;
            }
            (stroke, len, head) = (Stroke::Invisible, n - 2, Tip::None);
        }
        '-' if get(j + 1) == '.' => {
            j += 1;
            let mut dots = run(&mut j, '.');
            if get(j) == '-' {
                run(&mut j, '-');
            } else {
                let (text, at) = inner(j, &[".-", "-."])?;
                words = text;
                j = at;
                run(&mut j, '-');
                dots = run(&mut j, '.').max(1);
                run(&mut j, '-');
            }
            (stroke, len, head) = (Stroke::Dotted, dots, head_at(&mut j, true));
        }
        c @ ('-' | '=') => {
            let closer: &[&str] = if c == '-' { &["--"] } else { &["=="] };
            let mut n = run(&mut j, c);
            if n < 2 {
                return None;
            }
            let mut h = head_at(&mut j, false);
            if h == Tip::None && n == 2 {
                if let Some((text, at)) = inner(j, closer) {
                    words = text;
                    j = at;
                    n = run(&mut j, c);
                    h = head_at(&mut j, true);
                    if h == Tip::None {
                        n = n.saturating_sub(1);
                    }
                }
            }
            if h == Tip::None && words.is_empty() {
                h = head_at(&mut j, true);
            }
            let len = match h {
                Tip::None => n.saturating_sub(2).max(1),
                _ => n - 1,
            };
            (stroke, head) = (if c == '-' { Stroke::Solid } else { Stroke::Thick }, h);
            let _ = len;
            return finish(s, i, j, Link { stroke, tail, head, len, label: label(&words) });
        }
        _ => return None,
    }
    len = len.max(1);
    finish(s, i, j, Link { stroke, tail, head, len, label: label(&words) })
}

/// The words between bars after a link, and the link is read.
fn finish(s: &[char], i: &mut usize, mut j: usize, mut link: Link) -> Option<Link> {
    skip(s, &mut j);
    if j < s.len() && s[j] == '|' {
        let end = s[j + 1..].iter().position(|c| *c == '|')? + j + 1;
        link.label = label(&s[j + 1..end].iter().collect::<String>());
        j = end + 1;
    }
    *i = j;
    Some(link)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(src: &str) -> Flow {
        match crate::parse(src).unwrap_or_else(|e| panic!("{e}")).0 {
            crate::Kind::Flow(f) => f,
            other => panic!("not a flowchart: {other:?}"),
        }
    }

    fn labels(f: &Flow) -> Vec<&str> {
        f.nodes.iter().map(|n| n.label.as_str()).collect()
    }

    #[test]
    fn the_header_says_which_way_it_runs() {
        assert_eq!(read("flowchart LR\n A-->B").dir, Dir::LR);
        assert_eq!(read("graph TD;\n A-->B;").dir, Dir::TB);
        assert_eq!(read("graph BT\n A-->B").dir, Dir::BT);
        assert_eq!(read("flowchart\n A-->B").dir, Dir::TB);
        assert!(crate::parse("flowchart sideways\n A-->B").is_err());
    }

    #[test]
    fn a_node_has_the_shape_its_brackets_give_it() {
        let f = read("flowchart TD\n a[one]\n b(two)\n c([three])\n d[[four]]\n e[(five)]\n f((six))\n g{seven}\n h{{eight}}\n i[/nine/]\n j[\\ten\\]\n k[/eleven\\]\n l[\\twelve/]\n m>thirteen]\n n(((fourteen)))");
        use NodeShape::*;
        assert_eq!(f.nodes.iter().map(|n| n.shape).collect::<Vec<_>>(), vec![Rect, Round, Stadium, Subroutine, Cylinder, Circle, Diamond, Hexagon, Lean, LeanBack, Trapezoid, TrapezoidInv, Flag, DoubleCircle]);
        assert_eq!(labels(&f)[..3], ["one", "two", "three"]);
    }

    #[test]
    fn a_quoted_label_keeps_its_punctuation() {
        let f = read("flowchart TD\n F{\"-ensure-server?\"} --> G[\"parse(GLOBAL): -socket [x] (y)\"]\n H[(\"host<br/>files\")]");
        assert_eq!(labels(&f), vec!["-ensure-server?", "parse(GLOBAL): -socket [x] (y)", "host\nfiles"]);
        assert_eq!(f.nodes[2].shape, NodeShape::Cylinder);
    }

    #[test]
    fn a_node_without_words_is_labelled_by_its_id() {
        let f = read("flowchart TD\n A --> B\n A[alpha]");
        assert_eq!(labels(&f), vec!["alpha", "B"]);
    }

    #[test]
    fn an_edge_label_between_bars_is_the_edges() {
        let f = read("flowchart LR\n A -->|\"event JSON on stdin\"| H\n O -->|frames| D");
        assert_eq!(f.edges[0].label, "event JSON on stdin");
        assert_eq!(f.edges[1].label, "frames");
        assert_eq!((f.edges[0].head, f.edges[0].tail), (Tip::Arrow, Tip::None));
    }

    #[test]
    fn an_edge_label_inside_the_line_is_the_edges() {
        let f = read("flowchart TD\n F -- yes --> G\n K -- \"usage\" --> L\n A -- \"one-shot, twice\" --> B\n C == big ==> D\n E -. maybe .-> G");
        assert_eq!(f.edges.iter().map(|e| e.label.as_str()).collect::<Vec<_>>(), vec!["yes", "usage", "one-shot, twice", "big", "maybe"]);
        assert_eq!(f.edges.iter().map(|e| e.stroke).collect::<Vec<_>>(), vec![Stroke::Solid, Stroke::Solid, Stroke::Solid, Stroke::Thick, Stroke::Dotted]);
        assert!(f.edges.iter().all(|e| e.head == Tip::Arrow && e.len == 1));
    }

    #[test]
    fn a_line_says_how_it_is_drawn_and_what_is_at_its_ends() {
        let f = read("flowchart LR\n a --- b\n a <--> c\n a -.-> d\n a ==> e\n a -.- f\n a --x g\n a o--o h\n a ~~~ i\n a<-->|both|j\n H1 -. \"must be equal\" .- H2");
        let got: Vec<_> = f.edges.iter().map(|e| (e.stroke, e.tail, e.head)).collect();
        use Stroke::*;
        assert_eq!(got, vec![(Solid, Tip::None, Tip::None), (Solid, Tip::Arrow, Tip::Arrow), (Dotted, Tip::None, Tip::Arrow), (Thick, Tip::None, Tip::Arrow), (Dotted, Tip::None, Tip::None), (Solid, Tip::None, Tip::Cross), (Solid, Tip::Circle, Tip::Circle), (Invisible, Tip::None, Tip::None), (Solid, Tip::Arrow, Tip::Arrow), (Dotted, Tip::None, Tip::None)]);
        assert_eq!(f.edges[8].label, "both");
        assert_eq!(f.edges[9].label, "must be equal");
    }

    #[test]
    fn extra_dashes_ask_for_a_longer_edge() {
        let f = read("flowchart TD\n a --> b\n a ---> c\n a ----> d\n a ---- e\n a -..-> f\n a ===> g");
        assert_eq!(f.edges.iter().map(|e| e.len).collect::<Vec<_>>(), vec![1, 2, 3, 2, 2, 2]);
    }

    #[test]
    fn a_chain_links_each_to_the_next_and_an_ampersand_fans_out() {
        let f = read("flowchart LR\n RL --> PP --> P\n a & b --> c & d");
        let ends: Vec<_> = f.edges.iter().map(|e| (e.from, e.to)).collect();
        let n = |i| FlowEnd::Node(i);
        assert_eq!(ends, vec![(n(0), n(1)), (n(1), n(2)), (n(3), n(5)), (n(3), n(6)), (n(4), n(5)), (n(4), n(6))]);
    }

    #[test]
    fn links_need_no_spaces_and_ids_may_hold_dashes() {
        let f = read("flowchart LR\n A-->B\n my-node-->other.one\n C--xD");
        assert_eq!(f.nodes.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), vec!["A", "B", "my-node", "other.one", "C", "D"]);
        assert_eq!(f.edges[2].head, Tip::Cross);
    }

    #[test]
    fn a_subgraph_holds_the_nodes_it_mentions_first() {
        let f = read("flowchart LR\n Call --> Br[\"bridge\"]\n subgraph GoProcess[\"Go tool process\"]\n  Prog --> Call\n end\n subgraph B2[\"bridge process\"]\n  direction TB\n  Br --> AT\n  Prog\n end");
        assert_eq!(f.groups.iter().map(|g| (g.id.as_str(), g.title.as_str(), g.dir)).collect::<Vec<_>>(), vec![("GoProcess", "Go tool process", None), ("B2", "bridge process", Some(Dir::TB))]);
        let group = |id: &str| f.nodes.iter().find(|n| n.id == id).unwrap().group;
        assert_eq!((group("Call"), group("Br"), group("Prog"), group("AT")), (Some(0), Some(1), Some(0), Some(1)));
        assert_eq!(f.dir, Dir::LR);
    }

    #[test]
    fn subgraphs_nest_and_may_be_titled_without_an_id() {
        let f = read("flowchart TB\n subgraph Outer one\n  subgraph inner\n   a\n  end\n  b\n end");
        assert_eq!(f.groups[0].title, "Outer one");
        assert_eq!(f.groups[1].parent, Some(0));
        assert_eq!((f.nodes[0].group, f.nodes[1].group), (Some(1), Some(0)));
    }

    #[test]
    fn an_edge_to_a_subgraphs_id_ends_at_the_subgraph() {
        let f = read("flowchart TB\n subgraph server[\"server\"]\n  logs\n end\n ui\n server <-->|\"attach\"| ui");
        assert_eq!(f.nodes.len(), 2);
        assert_eq!((f.edges[0].from, f.edges[0].to), (FlowEnd::Group(0), FlowEnd::Node(1)));
    }

    #[test]
    fn an_empty_subgraph_is_a_node() {
        let f = read("flowchart TB\n subgraph box[\"A box\"]\n end\n a --> box");
        assert!(f.groups.is_empty());
        assert_eq!(labels(&f), vec!["a", "A box"]);
        assert_eq!(f.edges[0].to, FlowEnd::Node(1));
    }

    #[test]
    fn styling_and_other_directives_are_passed_over() {
        let f = read("flowchart TD\n classDef hot fill:#f00,stroke:#333;\n A:::hot --> B\n class A,B hot\n style A fill:#bbf\n linkStyle 0 stroke:red\n click A href \"http://x\"\n accTitle: a title\n accDescr {\n  two lines\n }\n B --> C");
        assert_eq!(labels(&f), vec!["A", "B", "C"]);
        assert_eq!(f.edges.len(), 2);
    }

    #[test]
    fn statements_may_share_a_line_between_semicolons() {
        let f = read("graph LR; A-->B; B-->C;");
        assert_eq!(f.edges.len(), 2);
    }

    #[test]
    fn what_is_not_a_statement_is_an_error() {
        assert!(crate::parse("flowchart TD\n A --> \n").is_err());
        assert!(crate::parse("flowchart TD\n A[unclosed --> B").is_err());
        assert!(crate::parse("flowchart TD\n A ?? B").is_err());
        assert!(crate::parse("flowchart TD\n end").is_err());
    }
}
