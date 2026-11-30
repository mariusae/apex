//! Sequence diagrams: participants, the messages between them in order,
//! notes, activations, and the blocks (`alt`, `loop`, ...) around them.

use std::collections::BTreeMap;

use super::{err, label, passed_over, word};
use crate::model::{Block, Head, Participant, Place, Sequence, Step};
use crate::Error;

/// The arrows, longest first: what is written, whether its line is
/// dashed, its head, and whether it has one at both ends.
const ARROWS: [(&str, bool, Head, bool); 10] = [
    ("<<-->>", true, Head::Filled, true),
    ("<<->>", false, Head::Filled, true),
    ("-->>", true, Head::Filled, false),
    ("--x", true, Head::Cross, false),
    ("--)", true, Head::Open, false),
    ("-->", true, Head::None, false),
    ("->>", false, Head::Filled, false),
    ("-x", false, Head::Cross, false),
    ("-)", false, Head::Open, false),
    ("->", false, Head::None, false),
];

struct Reader {
    seq: Sequence,
    ids: BTreeMap<String, usize>,
    /// What is open, innermost last: a block, or a `box` of participants
    /// (which draws nothing, but has an `end`).
    open: Vec<Option<Block>>,
}

pub(super) fn parse(lines: &[&str]) -> Result<Sequence, Error> {
    let mut r = Reader { seq: Sequence { participants: Vec::new(), steps: Vec::new(), autonumber: false }, ids: BTreeMap::new(), open: Vec::new() };
    for line in &lines[1..] {
        let line = line.trim_end_matches(';').trim();
        let (first, rest) = word(line);
        let lower = first.to_ascii_lowercase();
        match lower.as_str() {
            "participant" | "actor" => r.declare(rest, lower == "actor"),
            "create" => {
                let (kind, rest) = word(rest);
                r.declare(rest, kind == "actor");
            }
            "destroy" => {}
            "autonumber" => r.seq.autonumber = !rest.starts_with("off"),
            "activate" => {
                let p = r.participant(rest);
                r.seq.steps.push(Step::Activate(p));
            }
            "deactivate" => {
                let p = r.participant(rest);
                r.seq.steps.push(Step::Deactivate(p));
            }
            "note" => r.note(rest)?,
            "box" => r.open.push(None),
            "alt" | "opt" | "loop" | "par" | "critical" | "break" | "rect" | "par_over" => {
                let block = match lower.as_str() {
                    "alt" => Block::Alt,
                    "opt" => Block::Opt,
                    "loop" => Block::Loop,
                    "critical" => Block::Critical,
                    "break" => Block::Break,
                    "rect" => Block::Rect,
                    _ => Block::Par,
                };
                // a rect's words are its colour: not ours to honour
                let text = if block == Block::Rect { String::new() } else { label(rest) };
                r.open.push(Some(block));
                r.seq.steps.push(Step::Open { block, label: text });
            }
            "else" | "and" | "option" if !line.contains("->") && !line.contains("-x") && !line.contains("-)") => {
                if !matches!(r.open.last(), Some(Some(_))) {
                    return err(format!("{first} outside a block"));
                }
                r.seq.steps.push(Step::Divide { label: label(rest) });
            }
            "end" if rest.is_empty() => match r.open.pop() {
                Some(Some(_)) => r.seq.steps.push(Step::Close),
                Some(None) => {}
                None => return err("an end with no block to end"),
            },
            _ if r.message(line)? => {}
            f if passed_over(f) => {}
            _ => return err(format!("not a sequence diagram statement: {line}")),
        }
    }
    // blocks left open are closed where the diagram ends
    while let Some(open) = r.open.pop() {
        if open.is_some() {
            r.seq.steps.push(Step::Close);
        }
    }
    Ok(r.seq)
}

impl Reader {
    fn participant(&mut self, id: &str) -> usize {
        let id = id.trim();
        if let Some(p) = self.ids.get(id) {
            return *p;
        }
        self.seq.participants.push(Participant { id: id.to_string(), label: label(id), actor: false });
        self.ids.insert(id.to_string(), self.seq.participants.len() - 1);
        self.seq.participants.len() - 1
    }

    /// `participant A as Words`: A, shown as Words.
    fn declare(&mut self, rest: &str, actor: bool) {
        let rest = match rest.find("@{") {
            Some(i) => rest[..i].trim(),
            None => rest,
        };
        let (id, shown) = match rest.split_once(" as ") {
            Some((id, shown)) => (id.trim(), Some(label(shown))),
            None => (rest, None),
        };
        let p = self.participant(id);
        self.seq.participants[p].actor = actor;
        if let Some(shown) = shown {
            self.seq.participants[p].label = shown;
        }
    }

    /// `left of A: words`, `right of A: words`, `over A,B: words`.
    fn note(&mut self, rest: &str) -> Result<(), Error> {
        let lower = rest.to_ascii_lowercase();
        let (place, after) = if lower.starts_with("left of") {
            (Place::LeftOf, &rest[7..])
        } else if lower.starts_with("right of") {
            (Place::RightOf, &rest[8..])
        } else if lower.starts_with("over") {
            (Place::Over, &rest[4..])
        } else {
            return err(format!("a note must be left of, right of or over: {rest}"));
        };
        let Some((who, text)) = after.split_once(':') else {
            return err(format!("a note with no words: {rest}"));
        };
        let mut who = who.split(',');
        let a = self.participant(who.next().unwrap_or(""));
        let b = who.next().map(|b| self.participant(b)).unwrap_or(a);
        self.seq.steps.push(Step::Note { place, a, b, text: label(text) });
        Ok(())
    }

    /// `A->>B: words`, with `+` or `-` before B to activate it or
    /// deactivate A. False if the line is not a message.
    fn message(&mut self, line: &str) -> Result<bool, Error> {
        let head = line.split_once(':').map_or(line, |(h, _)| h);
        let Some((at, arrow)) = (1..head.len()).filter(|i| head.is_char_boundary(*i)).find_map(|i| ARROWS.iter().find(|a| head[i..].starts_with(a.0)).map(|a| (i, a))) else {
            return Ok(false);
        };
        let from = head[..at].trim();
        let mut to = head[at + arrow.0.len()..].trim();
        let (mut activate, mut deactivate) = (false, false);
        if let Some(t) = to.strip_prefix('+') {
            (activate, to) = (true, t.trim());
        } else if let Some(t) = to.strip_prefix('-') {
            (deactivate, to) = (true, t.trim());
        }
        if from.is_empty() || to.is_empty() {
            return err(format!("a message needs two ends: {line}"));
        }
        let text = line.split_once(':').map_or(String::new(), |(_, t)| label(t));
        let (from, to) = (self.participant(from), self.participant(to));
        self.seq.steps.push(Step::Message { from, to, text, dashed: arrow.1, head: arrow.2, both: arrow.3, activate, deactivate });
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(src: &str) -> Sequence {
        match crate::parse(src).unwrap_or_else(|e| panic!("{e}")).0 {
            crate::Kind::Sequence(s) => s,
            other => panic!("not a sequence diagram: {other:?}"),
        }
    }

    #[test]
    fn participants_stand_in_the_order_they_are_first_named() {
        let s = read("sequenceDiagram\n participant B as \"bridge\"\n actor U as User input\n participant UI\n A->>B: hi\n B->>C: ho");
        assert_eq!(s.participants.iter().map(|p| (p.id.as_str(), p.label.as_str(), p.actor)).collect::<Vec<_>>(), vec![("B", "bridge", false), ("U", "User input", true), ("UI", "UI", false), ("A", "A", false), ("C", "C", false)]);
    }

    #[test]
    fn an_arrow_says_its_line_and_its_head() {
        let s = read("sequenceDiagram\n A->>B: a\n A-->>B: b\n A->B: c\n A-->B: d\n A-xB: e\n A--xB: f\n A-)B: g\n A--)B: h\n A<<->>B: i");
        let got: Vec<_> = s.steps.iter().map(|m| match m { Step::Message { dashed, head, both, .. } => (*dashed, *head, *both), _ => panic!() }).collect();
        assert_eq!(got, vec![(false, Head::Filled, false), (true, Head::Filled, false), (false, Head::None, false), (true, Head::None, false), (false, Head::Cross, false), (true, Head::Cross, false), (false, Head::Open, false), (true, Head::Open, false), (false, Head::Filled, true)]);
    }

    #[test]
    fn a_messages_words_are_what_follows_the_first_colon() {
        let s = read("sequenceDiagram\n Prog->>Loop: ESC ] 7501 ; state=working:progress=40 ESC \\\n P-->>UI: \"Parked\"\n A->>A: a -> b");
        let texts: Vec<_> = s.steps.iter().map(|m| match m { Step::Message { text, from, to, .. } => (text.as_str(), *from, *to), _ => panic!() }).collect();
        assert_eq!(texts, vec![("ESC ] 7501 ; state=working:progress=40 ESC \\", 0, 1), ("Parked", 2, 3), ("a -> b", 4, 4)]);
    }

    #[test]
    fn a_plus_or_minus_before_the_target_activates_or_deactivates() {
        let s = read("sequenceDiagram\n A->>+B: ask\n B-->>-A: answer\n activate A\n deactivate A");
        assert!(matches!(s.steps[0], Step::Message { activate: true, deactivate: false, to: 1, .. }));
        assert!(matches!(s.steps[1], Step::Message { activate: false, deactivate: true, to: 0, .. }));
        assert_eq!(s.steps[2..], [Step::Activate(0), Step::Deactivate(0)]);
    }

    #[test]
    fn a_note_is_beside_one_or_over_several() {
        let s = read("sequenceDiagram\n participant C\n participant D\n Note over C,D: steady state: Append/Ack\n note right of D: gone\n Note left of C: \"quoted\"");
        assert_eq!(s.steps, vec![Step::Note { place: Place::Over, a: 0, b: 1, text: "steady state: Append/Ack".into() }, Step::Note { place: Place::RightOf, a: 1, b: 1, text: "gone".into() }, Step::Note { place: Place::LeftOf, a: 0, b: 0, text: "quoted".into() }]);
    }

    #[test]
    fn blocks_open_divide_and_close() {
        let s = read("sequenceDiagram\n alt a UI leads\n  A->>B: x\n else headless\n  loop \"every 40 ms\"\n   B->>A: y\n  end\n end\n rect rgb(0, 0, 0)\n  A->>B: z\n end");
        let shape: Vec<_> = s.steps.iter().map(|s| match s { Step::Open { block, label } => format!("{block:?} {label}"), Step::Divide { label } => format!("/ {label}"), Step::Close => "end".into(), _ => ".".into() }).collect();
        assert_eq!(shape, vec!["Alt a UI leads", ".", "/ headless", "Loop every 40 ms", ".", "end", "end", "Rect ", ".", "end"]);
    }

    #[test]
    fn a_box_of_participants_has_an_end_and_draws_nothing() {
        let s = read("sequenceDiagram\n box Purple Team\n participant A\n participant B\n end\n A->>B: x");
        assert_eq!(s.participants.len(), 2);
        assert_eq!(s.steps.len(), 1);
    }

    #[test]
    fn autonumber_is_noted() {
        assert!(read("sequenceDiagram\n autonumber\n A->>B: x").autonumber);
        assert!(!read("sequenceDiagram\n A->>B: x").autonumber);
    }

    #[test]
    fn what_is_not_a_statement_is_an_error() {
        assert!(crate::parse("sequenceDiagram\n end").is_err());
        assert!(crate::parse("sequenceDiagram\n else what").is_err());
        assert!(crate::parse("sequenceDiagram\n nonsense here").is_err());
    }
}
