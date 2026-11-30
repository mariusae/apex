//! Reading: a diagram's source into what it is (`model`).
//!
//! The first word says the kind; each kind then reads its own lines.
//! What Mermaid accepts inside a kind and a drawing has no use for
//! (styling, `click`, accessibility titles, init directives) is passed
//! over; what is not understood at all is an error, so that the caller
//! leaves the diagram to something that does understand it.

mod class;
mod flow;
mod sequence;
mod state;

use crate::{Error, Kind};

pub(crate) fn err<T>(why: impl AsRef<str>) -> Result<T, Error> {
    Err(Error(format!("apex-mermaid: {}", why.as_ref())))
}

pub(crate) fn parse(src: &str) -> Result<Kind, Error> {
    let lines = lines(src);
    let Some(first) = lines.first() else {
        return err("an empty diagram");
    };
    let word = first.split(|c: char| c.is_whitespace() || c == ';').next().unwrap_or("");
    match word {
        "flowchart" | "graph" | "flowchart-elk" => flow::parse(&lines).map(Kind::Flow),
        "sequenceDiagram" => sequence::parse(&lines).map(Kind::Sequence),
        "stateDiagram" | "stateDiagram-v2" => state::parse(&lines).map(Kind::State),
        "classDiagram" | "classDiagram-v2" => class::parse(&lines).map(Kind::Class),
        _ => err(format!("a {word} diagram is not one of the kinds read (flowchart, sequenceDiagram, stateDiagram, classDiagram)")),
    }
}

/// The lines that say something: without the fences of a markdown
/// block, front matter, `%%` comments and `%%{init}%%` directives, and
/// trimmed.
fn lines(src: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut matter = false;
    for line in src.lines() {
        let t = line.trim();
        if out.is_empty() && t == "---" {
            matter = !matter;
            continue;
        }
        if matter || t.is_empty() || t.starts_with("%%") || t.starts_with("```") || t.starts_with("~~~") {
            continue;
        }
        out.push(t);
    }
    out
}

/// A label as it is to be shown: its quotes off, `<br>` and `\n` as line
/// breaks, entities as their characters, the few inline tags dropped.
pub(crate) fn label(raw: &str) -> String {
    let mut s = raw.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = s[1..s.len() - 1].trim();
    }
    if s.len() >= 2 && s.starts_with('`') && s.ends_with('`') {
        s = s[1..s.len() - 1].trim();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        if c == '<' && rest[1..].starts_with(|n: char| n.is_ascii_alphabetic() || n == '/') {
            if let Some(end) = rest.find('>') {
                let tag = rest[1..end].trim().trim_start_matches('/').trim_end_matches('/').trim().to_ascii_lowercase();
                let name = tag.split_whitespace().next().unwrap_or("");
                if name == "br" {
                    out.push('\n');
                    rest = &rest[end + 1..];
                    continue;
                }
                if matches!(name, "b" | "i" | "em" | "strong" | "u" | "s" | "code" | "sub" | "sup" | "small" | "span" | "div" | "p" | "center") {
                    rest = &rest[end + 1..];
                    continue;
                }
            }
        }
        if c == '\\' && rest[1..].starts_with('n') {
            out.push('\n');
            rest = &rest[2..];
            continue;
        }
        if c == '#' || c == '&' {
            if let Some(end) = rest[1..].find(';').filter(|e| *e > 0 && *e <= 8) {
                if let Some(ch) = entity(&rest[1..1 + end]) {
                    out.push(ch);
                    rest = &rest[end + 2..];
                    continue;
                }
            }
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out.split('\n').map(str::trim).collect::<Vec<_>>().join("\n").trim_matches('\n').to_string()
}

fn entity(name: &str) -> Option<char> {
    Some(match name {
        "quot" => '"',
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "nbsp" => ' ',
        "apos" => '\'',
        _ => {
            let digits = name.strip_prefix('#').unwrap_or(name);
            return digits.parse::<u32>().ok().and_then(char::from_u32);
        }
    })
}

/// A line's first word and what follows it.
pub(crate) fn word(line: &str) -> (&str, &str) {
    match line.find(char::is_whitespace) {
        Some(i) => (&line[..i], line[i..].trim()),
        None => (line, ""),
    }
}

/// Lines that say nothing a drawing can use, in any kind.
pub(crate) fn passed_over(first: &str) -> bool {
    matches!(first, "classDef" | "style" | "linkStyle" | "click" | "accTitle" | "accTitle:" | "accDescr" | "accDescr:" | "cssClass" | "callback" | "link" | "links" | "properties" | "details" | "title" | "title:" | "hide" | "scale")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_loses_its_quotes_and_breaks_at_br() {
        assert_eq!(label("\"gpui UI<br/>input, drawing\""), "gpui UI\ninput, drawing");
        assert_eq!(label("a<br>b<BR />c\\nd"), "a\nb\nc\nd");
    }

    #[test]
    fn a_label_keeps_angle_brackets_that_are_not_tags() {
        assert_eq!(label("\"intents (u w r < | >)\""), "intents (u w r < | >)");
        assert_eq!(label("a <b>bold</b> word"), "a bold word");
    }

    #[test]
    fn entities_are_their_characters() {
        assert_eq!(label("say #quot;hi#quot; &amp; go #35;1"), "say \"hi\" & go #1");
    }

    #[test]
    fn fences_comments_and_front_matter_are_not_lines() {
        let src = "```mermaid\n---\ntitle: x\n---\n%%{init: {}}%%\n%% a comment\nflowchart LR\n  A --> B\n```\n";
        assert_eq!(lines(src), vec!["flowchart LR", "A --> B"]);
    }

    #[test]
    fn a_kind_not_read_is_an_error_that_names_it() {
        let e = crate::parse("gantt\n  title A plan\n").unwrap_err();
        assert!(e.0.contains("gantt"), "{e}");
        assert!(crate::parse("pie\n \"a\": 1").is_err());
        assert!(crate::parse("erDiagram\n A ||--o{ B : has").is_err());
        assert!(crate::parse("").is_err());
    }
}
