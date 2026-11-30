//! State diagrams: states, the transitions between them, composite
//! states around them, and notes.

use std::collections::BTreeMap;

use super::{err, label, passed_over, word};
use crate::model::{Dir, State, StateKind, StateNote, States, Transition};
use crate::Error;

struct Reader {
    out: States,
    ids: BTreeMap<String, usize>,
    /// The composite states now open, innermost last.
    open: Vec<usize>,
}

pub(super) fn parse(lines: &[&str]) -> Result<States, Error> {
    let mut r = Reader { out: States { dir: Dir::TB, states: Vec::new(), edges: Vec::new(), notes: Vec::new() }, ids: BTreeMap::new(), open: Vec::new() };
    // a note begun on one line and ended by `end note` on a later one
    let mut noting: Option<(usize, bool, Vec<String>)> = None;
    for line in &lines[1..] {
        let line = line.trim_end_matches(';').trim();
        if let Some((of, left, mut text)) = noting.take() {
            if line.eq_ignore_ascii_case("end note") {
                r.out.notes.push(StateNote { of, left, text: label(&text.join("\n")) });
            } else {
                text.push(line.to_string());
                noting = Some((of, left, text));
            }
            continue;
        }
        let (first, rest) = word(line);
        match first {
            "direction" => match Dir::read(rest) {
                Some(d) => match r.open.last() {
                    Some(c) => r.out.states[*c].dir = Some(d),
                    None => r.out.dir = d,
                },
                None => return err(format!("a state diagram cannot run {rest}")),
            },
            "state" => r.declare(rest)?,
            "}" => {
                if r.open.pop().is_none() {
                    return err("a } with no composite state to close");
                }
            }
            // regions side by side: drawn as one
            "--" => {}
            "note" | "Note" => {
                let lower = rest.to_ascii_lowercase();
                let (left, after) = if lower.starts_with("left of") {
                    (true, &rest[7..])
                } else if lower.starts_with("right of") {
                    (false, &rest[8..])
                } else {
                    return err(format!("a note must be left of or right of: {rest}"));
                };
                match after.split_once(':') {
                    Some((who, text)) => {
                        let of = r.state(who.trim(), false);
                        r.out.notes.push(StateNote { of, left, text: label(text) });
                    }
                    None => noting = Some((r.state(after.trim(), false), left, Vec::new())),
                }
            }
            "class" => {}
            f if passed_over(f) => {}
            _ => r.statement(line)?,
        }
    }
    if !r.open.is_empty() {
        return err("a composite state is not closed");
    }
    Ok(r.out)
}

impl Reader {
    /// The state called `id`, made if it is new. `[*]` is a start where
    /// a transition leaves it and an end where one arrives, and each
    /// composite state has its own.
    fn state(&mut self, id: &str, arriving: bool) -> usize {
        let id = id.split(":::").next().unwrap_or(id).trim();
        let scope = self.open.last().copied();
        let (key, kind) = if id == "[*]" {
            (format!("[*]{}{}", if arriving { "end" } else { "start" }, scope.map_or(String::new(), |s| s.to_string())), if arriving { StateKind::End } else { StateKind::Start })
        } else {
            (id.to_string(), StateKind::Plain)
        };
        if let Some(s) = self.ids.get(&key) {
            return *s;
        }
        self.out.states.push(State { id: key.clone(), label: if id == "[*]" { String::new() } else { id.to_string() }, kind, parent: scope, dir: None });
        self.ids.insert(key, self.out.states.len() - 1);
        self.out.states.len() - 1
    }

    /// `state "Words" as id`, `state id <<choice>>`, `state id {`.
    fn declare(&mut self, rest: &str) -> Result<(), Error> {
        let (rest, opens) = match rest.strip_suffix('{') {
            Some(r) => (r.trim(), true),
            None => (rest, false),
        };
        let (id, shown, kind) = if let Some(q) = rest.strip_prefix('"') {
            let Some((shown, after)) = q.split_once('"') else {
                return err(format!("a state's words are not closed: {rest}"));
            };
            let Some(id) = after.trim().strip_prefix("as ") else {
                return err(format!("a state with words needs an id: {rest}"));
            };
            (id.trim(), Some(label(shown)), None)
        } else if let Some((id, mark)) = rest.split_once("<<") {
            let kind = match mark.trim_end_matches('>').trim() {
                "choice" => StateKind::Choice,
                "fork" => StateKind::Fork,
                "join" => StateKind::Join,
                other => return err(format!("a state cannot be <<{other}>>")),
            };
            (id.trim(), None, Some(kind))
        } else if let Some((id, shown)) = rest.split_once(" as ") {
            (id.trim(), Some(label(shown)), None)
        } else {
            (rest, None, None)
        };
        if id.is_empty() {
            return err("a state with no id");
        }
        let s = self.state(id, false);
        if let Some(shown) = shown {
            self.out.states[s].label = shown;
        }
        if let Some(kind) = kind {
            self.out.states[s].kind = kind;
            self.out.states[s].label.clear();
        }
        if opens {
            self.out.states[s].kind = StateKind::Composite;
            self.open.push(s);
        }
        Ok(())
    }

    /// `A --> B: words`, `A: words`, or a state named alone.
    fn statement(&mut self, line: &str) -> Result<(), Error> {
        if let Some((from, after)) = line.split_once("-->") {
            // `B:::name: words`: the style is not the words
            let after = match after.find(":::") {
                Some(i) => {
                    let end = after[i + 3..].find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-')).map_or(after.len(), |e| i + 3 + e);
                    format!("{}{}", &after[..i], &after[end..])
                }
                None => after.to_string(),
            };
            let (to, text) = match after.split_once(':') {
                Some((to, text)) => (to, label(text)),
                None => (after.as_str(), String::new()),
            };
            if from.trim().is_empty() || to.trim().is_empty() {
                return err(format!("a transition needs two ends: {line}"));
            }
            let (from, to) = (self.state(from, false), self.state(to, true));
            self.out.edges.push(Transition { from, to, label: text });
            return Ok(());
        }
        if let Some((id, text)) = line.split_once(':') {
            if !id.trim().is_empty() && !id.trim().contains(char::is_whitespace) {
                let s = self.state(id, false);
                let text = label(text);
                let state = &mut self.out.states[s];
                // the first description stands for the id; more are more lines
                if state.label == state.id {
                    state.label = text;
                } else {
                    state.label = format!("{}\n{}", state.label, text);
                }
                return Ok(());
            }
        }
        if !line.contains(char::is_whitespace) {
            self.state(line, false);
            return Ok(());
        }
        err(format!("not a state diagram statement: {line}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(src: &str) -> States {
        match crate::parse(src).unwrap_or_else(|e| panic!("{e}")).0 {
            crate::Kind::State(s) => s,
            other => panic!("not a state diagram: {other:?}"),
        }
    }

    #[test]
    fn a_transition_joins_two_states_and_may_say_why() {
        let s = read("stateDiagram-v2\n Idle --> Working: UserPromptSubmit / PreToolUse\n Working --> Idle : \"Stop: or interrupt\"\n Idle --> Ended");
        assert_eq!(s.states.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(), vec!["Idle", "Working", "Ended"]);
        assert_eq!(s.edges, vec![Transition { from: 0, to: 1, label: "UserPromptSubmit / PreToolUse".into() }, Transition { from: 1, to: 0, label: "Stop: or interrupt".into() }, Transition { from: 0, to: 2, label: String::new() }]);
    }

    #[test]
    fn the_star_is_a_start_where_left_and_an_end_where_reached() {
        let s = read("stateDiagram\n [*] --> A\n [*] --> B: \"how\"\n A --> [*]\n B --> [*]: done");
        let kinds: Vec<_> = s.states.iter().map(|s| s.kind).collect();
        assert_eq!(kinds, vec![StateKind::Start, StateKind::Plain, StateKind::Plain, StateKind::End]);
        assert_eq!(s.edges[1].label, "how");
        assert_eq!(s.edges[3], Transition { from: 2, to: 3, label: "done".into() });
    }

    #[test]
    fn a_state_may_be_given_words() {
        let s = read("stateDiagram-v2\n state \"A long name\" as a\n b : Described here\n a --> b");
        assert_eq!(s.states.iter().map(|s| (s.id.as_str(), s.label.as_str())).collect::<Vec<_>>(), vec![("a", "A long name"), ("b", "Described here")]);
    }

    #[test]
    fn a_composite_state_holds_its_own_states_and_its_own_star() {
        let s = read("stateDiagram-v2\n [*] --> Outer\n state Outer {\n  direction LR\n  [*] --> In\n  In --> [*]\n }\n Outer --> [*]");
        let outer = s.states.iter().position(|s| s.id == "Outer").unwrap();
        assert_eq!(s.states[outer].kind, StateKind::Composite);
        assert_eq!(s.states[outer].dir, Some(Dir::LR));
        let inside: Vec<_> = s.states.iter().filter(|s| s.parent == Some(outer)).map(|s| s.kind).collect();
        assert_eq!(inside, vec![StateKind::Start, StateKind::Plain, StateKind::End]);
        assert_eq!(s.states.iter().filter(|s| s.kind == StateKind::Start).count(), 2);
    }

    #[test]
    fn choices_forks_and_joins_are_kinds_of_state() {
        let s = read("stateDiagram-v2\n state c <<choice>>\n state f <<fork>>\n state j <<join>>\n c --> f");
        assert_eq!(s.states.iter().map(|s| s.kind).collect::<Vec<_>>(), vec![StateKind::Choice, StateKind::Fork, StateKind::Join]);
    }

    #[test]
    fn a_note_is_beside_a_state_on_one_line_or_several() {
        let s = read("stateDiagram-v2\n A --> B\n note right of A: short\n note left of B\n  two\n  lines\n end note");
        assert_eq!(s.notes, vec![StateNote { of: 0, left: false, text: "short".into() }, StateNote { of: 1, left: true, text: "two\nlines".into() }]);
    }

    #[test]
    fn direction_and_styling_are_read_or_passed_over() {
        let s = read("stateDiagram-v2\n direction LR\n classDef hot fill:#f00\n A:::hot --> B\n class A hot\n hide empty description");
        assert_eq!(s.dir, Dir::LR);
        assert_eq!(s.states.len(), 2);
    }

    #[test]
    fn what_is_not_a_statement_is_an_error() {
        assert!(crate::parse("stateDiagram-v2\n this is not one").is_err());
        assert!(crate::parse("stateDiagram-v2\n }").is_err());
        assert!(crate::parse("stateDiagram-v2\n state A {\n B --> C").is_err());
    }
}
