//! Class diagrams: classes with their members, and the relations
//! between them.

use std::collections::BTreeMap;

use super::{err, label, passed_over, word};
use crate::model::{Class, ClassNote, Classes, Dir, Marker, Member, Relation};
use crate::Error;

struct Reader {
    out: Classes,
    ids: BTreeMap<String, usize>,
}

pub(super) fn parse(lines: &[&str]) -> Result<Classes, Error> {
    let mut r = Reader { out: Classes { dir: Dir::TB, classes: Vec::new(), relations: Vec::new(), notes: Vec::new() }, ids: BTreeMap::new() };
    // the class whose `{` is open, and how many namespaces are
    let mut body: Option<usize> = None;
    let mut spaces = 0;
    for line in &lines[1..] {
        let line = line.trim_end_matches(';').trim();
        if let Some(c) = body {
            if line == "}" {
                body = None;
            } else {
                r.member(c, line);
            }
            continue;
        }
        let (first, rest) = word(line);
        match first {
            "direction" => match Dir::read(rest) {
                Some(d) => r.out.dir = d,
                None => return err(format!("a class diagram cannot run {rest}")),
            },
            "class" => {
                let (decl, opens) = match rest.find('{') {
                    Some(i) => (rest[..i].trim(), Some(rest[i + 1..].trim())),
                    None => (rest, None),
                };
                let decl = decl.split(":::").next().unwrap_or(decl).trim();
                let (id, shown) = match decl.find('[') {
                    Some(i) if decl.ends_with(']') => (decl[..i].trim(), Some(label(&decl[i + 1..decl.len() - 1]))),
                    _ => (decl, None),
                };
                if id.is_empty() {
                    return err("a class with no name");
                }
                let c = r.class(id);
                if let Some(shown) = shown {
                    r.out.classes[c].label = shown;
                }
                match opens {
                    // `class A { }` and `class A { +x }` on one line
                    Some(inner) if inner.ends_with('}') => {
                        for m in inner[..inner.len() - 1].split(';') {
                            r.member(c, m.trim());
                        }
                    }
                    Some(inner) => {
                        r.member(c, inner);
                        body = Some(c);
                    }
                    None => {}
                }
            }
            "namespace" => spaces += 1,
            "}" if spaces > 0 => spaces -= 1,
            "note" => {
                let (of, text) = match rest.strip_prefix("for ") {
                    Some(after) => {
                        let (id, text) = word(after.trim());
                        (Some(r.class(id)), text)
                    }
                    None => (None, rest),
                };
                r.out.notes.push(ClassNote { of, text: label(text) });
            }
            // `<<interface>> Name`
            f if f.starts_with("<<") && f.ends_with(">>") && !rest.is_empty() => {
                let c = r.class(rest);
                r.out.classes[c].stereotype = Some(f[2..f.len() - 2].trim().to_string());
            }
            f if passed_over(f) => {}
            _ => r.statement(line)?,
        }
    }
    Ok(r.out)
}

/// `Option~String~` as `Option<String>`: a tilde opens where a name
/// follows it and closes otherwise.
fn generics(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut depth = 0;
    for (i, c) in chars.iter().enumerate() {
        if *c != '~' {
            out.push(*c);
        } else if i > 0 && chars.get(i + 1).is_some_and(|n| n.is_alphanumeric() || matches!(n, '_' | '(' | '[' | '&' | '*')) && (chars[i - 1].is_alphanumeric() || chars[i - 1] == '_') {
            depth += 1;
            out.push('<');
        } else if depth > 0 {
            depth -= 1;
            out.push('>');
        } else {
            out.push('~');
        }
    }
    out
}

impl Reader {
    fn class(&mut self, id: &str) -> usize {
        let id = id.split(":::").next().unwrap_or(id).trim().trim_matches('`');
        if let Some(c) = self.ids.get(id) {
            return *c;
        }
        self.out.classes.push(Class { id: id.to_string(), label: generics(id), stereotype: None, attributes: Vec::new(), methods: Vec::new() });
        self.ids.insert(id.to_string(), self.out.classes.len() - 1);
        self.out.classes.len() - 1
    }

    /// A line of a class's body: a stereotype, a method (it has
    /// parentheses) or an attribute.
    fn member(&mut self, c: usize, line: &str) {
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        let class = &mut self.out.classes[c];
        if line.starts_with("<<") && line.ends_with(">>") {
            class.stereotype = Some(line[2..line.len() - 2].trim().to_string());
            return;
        }
        let method = line.contains('(');
        // `*` after a member says abstract, `$` static
        let (mut text, mut abstract_) = (line, false);
        loop {
            if let Some(t) = text.strip_suffix('*') {
                (text, abstract_) = (t.trim_end(), true);
            } else if let Some(t) = text.strip_suffix('$') {
                text = t.trim_end();
            } else {
                break;
            }
        }
        let member = Member { text: generics(text), abstract_ };
        if method {
            class.methods.push(member);
        } else {
            class.attributes.push(member);
        }
    }

    /// `A <|-- B : words`, `A "1" --> "*" B`, or `A : member`.
    fn statement(&mut self, line: &str) -> Result<(), Error> {
        if let Some(r) = self.relation(line) {
            self.out.relations.push(r);
            return Ok(());
        }
        if let Some((id, member)) = line.split_once(':') {
            let id = id.trim();
            if !id.is_empty() && !id.contains(char::is_whitespace) {
                let c = self.class(id);
                self.member(c, member);
                return Ok(());
            }
        }
        err(format!("not a class diagram statement: {line}"))
    }

    fn relation(&mut self, line: &str) -> Option<Relation> {
        // the line of the relation: `--` or `..`, outside any quotes
        let chars: Vec<(usize, char)> = line.char_indices().collect();
        let mut quoted = false;
        let mut at = None;
        for w in chars.windows(2) {
            if w[0].1 == '"' {
                quoted = !quoted;
            } else if !quoted && w[0].1 == w[1].1 && matches!(w[0].1, '-' | '.') {
                at = Some(w[0].0);
                break;
            }
        }
        let at = at?;
        let dashed = line[at..].starts_with('.');
        let (left, right) = (&line[..at], &line[at + 2..]);
        // the marker at each end, hard against the line
        let (left, from_end) = [("<|", Marker::Triangle), ("<", Marker::Arrow), ("*", Marker::Diamond), ("o", Marker::DiamondHollow), ("()", Marker::None)].iter().find_map(|(m, k)| left.strip_suffix(m).filter(|l| l.ends_with(char::is_whitespace) || l.ends_with('"')).map(|l| (l, *k))).unwrap_or((left, Marker::None));
        let (right, to_end) = [("|>", Marker::Triangle), (">", Marker::Arrow), ("*", Marker::Diamond), ("o", Marker::DiamondHollow), ("()", Marker::None)].iter().find_map(|(m, k)| right.strip_prefix(m).filter(|r| r.starts_with(char::is_whitespace) || r.starts_with('"')).map(|r| (r, *k))).unwrap_or((right, Marker::None));
        let (right, text) = match right.split_once(':') {
            Some((r, t)) => (r, label(t)),
            None => (right, String::new()),
        };
        // a cardinality in quotes, between the class and the line
        let (left, from_card) = match left.trim().strip_suffix('"').and_then(|l| l.rsplit_once('"')) {
            Some((l, card)) => (l, card.to_string()),
            None => (left, String::new()),
        };
        let (right, to_card) = match right.trim().strip_prefix('"').and_then(|r| r.split_once('"')) {
            Some((card, r)) => (r, card.to_string()),
            None => (right, String::new()),
        };
        let (left, right) = (left.trim(), right.trim());
        if left.is_empty() || right.is_empty() || left.contains(char::is_whitespace) || right.contains(char::is_whitespace) {
            return None;
        }
        let (from, to) = (self.class(left), self.class(right));
        Some(Relation { from, to, from_end, to_end, dashed, label: text, from_card, to_card })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(src: &str) -> Classes {
        match crate::parse(src).unwrap_or_else(|e| panic!("{e}")).0 {
            crate::Kind::Class(c) => c,
            other => panic!("not a class diagram: {other:?}"),
        }
    }

    fn texts(m: &[Member]) -> Vec<&str> {
        m.iter().map(|m| m.text.as_str()).collect()
    }

    #[test]
    fn a_class_body_is_attributes_and_methods() {
        let c = read("classDiagram\n class Buffer {\n  BufferId id\n  +String name\n  dirty() bool\n  -edit(q0, nd, text, group)\n  draw()*\n }");
        assert_eq!(texts(&c.classes[0].attributes), vec!["BufferId id", "+String name"]);
        assert_eq!(texts(&c.classes[0].methods), vec!["dirty() bool", "-edit(q0, nd, text, group)", "draw()"]);
        assert!(c.classes[0].methods[2].abstract_);
    }

    #[test]
    fn tildes_around_a_type_are_angle_brackets() {
        assert_eq!(generics("Option~String~ disk_hash"), "Option<String> disk_hash");
        assert_eq!(generics("buffers: BTreeMap~BufferId, Buffer~"), "buffers: BTreeMap<BufferId, Buffer>");
        assert_eq!(generics("List~List~int~~ rows"), "List<List<int>> rows");
        assert_eq!(generics("~destroy()"), "~destroy()");
    }

    #[test]
    fn members_may_be_given_a_line_at_a_time() {
        let c = read("classDiagram\n class Animal\n Animal : +int age\n Animal : +run()\n class Square~Shape~");
        assert_eq!(texts(&c.classes[0].attributes), vec!["+int age"]);
        assert_eq!(texts(&c.classes[0].methods), vec!["+run()"]);
        assert_eq!(c.classes[1].label, "Square<Shape>");
    }

    #[test]
    fn a_stereotype_is_above_the_name() {
        let c = read("classDiagram\n class Shape {\n  <<interface>>\n  area()\n }\n class Color\n <<enumeration>> Color");
        assert_eq!(c.classes[0].stereotype.as_deref(), Some("interface"));
        assert_eq!(c.classes[1].stereotype.as_deref(), Some("enumeration"));
    }

    #[test]
    fn a_relation_says_what_is_at_each_end() {
        let c = read("classDiagram\n A <|-- B\n A *-- C\n A o-- D\n A --> E\n A -- F\n A ..> G\n A ..|> H\n A .. I\n A --* J\n A <--> K");
        let got: Vec<_> = c.relations.iter().map(|r| (r.from_end, r.to_end, r.dashed)).collect();
        use Marker::*;
        assert_eq!(got, vec![(Triangle, None, false), (Diamond, None, false), (DiamondHollow, None, false), (None, Arrow, false), (None, None, false), (None, Arrow, true), (None, Triangle, true), (None, None, true), (None, Diamond, false), (Arrow, Arrow, false)]);
        assert_eq!(c.classes.len(), 11);
    }

    #[test]
    fn a_relation_may_have_words_and_cardinalities() {
        let c = read("classDiagram\n Buffer \"1\" --> \"*\" View : views\n Hunk ..> Row : \"rows()\"\n Group \"1\" --> \"*\" Rec");
        assert_eq!((c.relations[0].from_card.as_str(), c.relations[0].to_card.as_str(), c.relations[0].label.as_str()), ("1", "*", "views"));
        assert_eq!(c.relations[1].label, "rows()");
        assert_eq!(c.relations[2].to_card, "*");
        assert_eq!(c.classes.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), vec!["Buffer", "View", "Hunk", "Row", "Group", "Rec"]);
    }

    #[test]
    fn notes_namespaces_and_direction_are_read() {
        let c = read("classDiagram\n direction LR\n namespace Shapes {\n class A\n class B\n }\n note for A \"a note\"\n note \"loose\"");
        assert_eq!(c.dir, Dir::LR);
        assert_eq!(c.classes.len(), 2);
        assert_eq!(c.notes, vec![ClassNote { of: Some(0), text: "a note".into() }, ClassNote { of: None, text: "loose".into() }]);
    }

    #[test]
    fn what_is_not_a_statement_is_an_error() {
        assert!(crate::parse("classDiagram\n this is not one").is_err());
    }
}
