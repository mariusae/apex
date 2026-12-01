//! Markdown as a document reads it (DESIGN.md "Documents"), said once:
//! the extensions it is read with, what at a file's top is front matter,
//! and what in it a document cannot draw and a page can. What draws a
//! document (`apex-client`) and what chooses between a document and a
//! page and makes the page (`apex-tool-preview`, and `apex md` through
//! it) all ask here, so that no two of them read a file differently.

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

/// What markdown is read with besides CommonMark: tables, strikethrough,
/// task lists, a heading's own name (`# Title {#name}`), footnotes as
/// GitHub has them (`[^label]`, and `[^label]: …` wherever it is
/// written; a reference to none is text), and mathematics between
/// dollars -- `$x$` in a line, `$$…$$` displayed -- which is read to be
/// shown as the TeX it is written in, not set.
pub fn options() -> Options {
    Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_HEADING_ATTRIBUTES | Options::ENABLE_FOOTNOTES | Options::ENABLE_MATH
}

/// What a heading ends in between braces, with the room before it:
/// its bytes in `src`, the heading's own source (its `#`s with it, or a
/// setext one's underline). That is what the reading takes for the
/// heading's attributes, whatever is in it -- so `### POST /users/{id}`
/// and `## fn main() {}` lose their last words to it. `names` says
/// whether it is one: where it is not, it is the heading's text, and
/// both the document and the page put it back.
pub fn heading_braces(src: &str) -> Option<std::ops::Range<usize>> {
    let t = src.trim_end();
    // (the line its words end on: not a setext heading's underline)
    let end = match t.rfind('\n') {
        Some(i) if !t.starts_with('#') => t[..i].trim_end().len(),
        _ => t.len(),
    };
    let line = &t[..end];
    let open = line.rfind('{').filter(|_| line.ends_with('}'))?;
    if line[open..].contains('\n') {
        return None;
    }
    Some(line[..open].trim_end_matches([' ', '\t']).len()..end)
}

/// Is `block` -- braces and what is in them -- a heading naming itself:
/// nothing in it but a `#name` and `.class`es.
pub fn names(block: &str) -> bool {
    let inner = block.trim().trim_start_matches('{').trim_end_matches('}');
    let mut words = inner.split_whitespace().peekable();
    words.peek().is_some() && words.all(|w| w.len() > 1 && w.starts_with(['#', '.']))
}

/// The length of a front matter block at the top of `text`: a line of
/// `---` (YAML) or `+++` (TOML), the block, and the same line closing
/// it, newline included; 0 when there is none (an unclosed one is text).
pub fn front_matter_len(text: &str) -> usize {
    let fence = if text.starts_with("---") {
        "---"
    } else if text.starts_with("+++") {
        "+++"
    } else {
        return 0;
    };
    let Some(first_nl) = text.find('\n') else { return 0 };
    if !text[fence.len()..first_nl].trim().is_empty() {
        return 0;
    }
    let mut at = first_nl + 1;
    while at <= text.len() {
        let end = text[at..].find('\n').map(|i| at + i).unwrap_or(text.len());
        let line = text[at..end].trim_end_matches('\r');
        if line.trim_end() == fence {
            return (end + 1).min(text.len());
        }
        if end >= text.len() {
            break;
        }
        at = end + 1;
    }
    0
}

/// Does `text` want a page: something in it a document does not draw
/// and the page does -- a mermaid fence the document cannot draw itself
/// (`drawn` says of a fence's source whether it can: a kind it does not
/// read, or one that does not read, is the page's, whose script draws
/// them all), a block of HTML with anything in it but the little a
/// document draws (`crate::drawn`: an image, a centred paragraph, a
/// fold, a comment are a document's; a table, a script, a style, a
/// frame, any other tag are a page's). Read as the document reads it,
/// not looked for: the word mermaid in prose, a tag in code are neither.
/// HTML in a line never wants a page: a tag there that a document does
/// not draw is shown as the text it is, as it always was. Nor does
/// mathematics: the page has nothing to set it with either, and a
/// document shows its TeX.
pub fn needs_page(text: &str, drawn: &dyn Fn(&str) -> bool) -> bool {
    // the mermaid fence being read: its source so far, as the markdown
    // has it (a list's indent, a quote's `>` taken off)
    let mut diagram: Option<String> = None;
    // the block of HTML being read: all of it, as the markdown has it
    let mut html: Option<String> = None;
    Parser::new_ext(&text[front_matter_len(text)..], options()).any(|ev| match ev {
        Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) => {
            if info.split_whitespace().next() == Some("mermaid") {
                diagram = Some(String::new());
            }
            false
        }
        Event::Text(t) => {
            if let Some(d) = diagram.as_mut() {
                d.push_str(&t);
            }
            if let Some(h) = html.as_mut() {
                h.push_str(&t);
            }
            false
        }
        // (asked as the document asks: `apex-client`'s `doc`)
        Event::End(TagEnd::CodeBlock) => diagram.take().is_some_and(|d| !drawn(&d.replace('\r', ""))),
        // (asked of the block whole, as the document asks: a tag may
        // run over its lines)
        Event::Start(Tag::HtmlBlock) => {
            html = Some(String::new());
            false
        }
        Event::Html(t) | Event::InlineHtml(t) => {
            if let Some(h) = html.as_mut() {
                h.push_str(&t);
            }
            false
        }
        Event::End(TagEnd::HtmlBlock) => html.take().is_some_and(|h| !crate::drawn(&h)),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn front_matter_is_a_fenced_block_at_the_very_top_and_nothing_else_is() {
        let text = "---\ntitle: x\ntags: [a]\n---\n# Head\n\nbody\n";
        assert_eq!(front_matter_len(text), "---\ntitle: x\ntags: [a]\n---\n".len());
        assert_eq!(front_matter_len("+++\na = 1\n+++\nrest"), 14);
        assert_eq!(front_matter_len("---\r\na: 1\r\n---\r\nrest"), 16, "its lines may end in CR LF");
        assert_eq!(front_matter_len("---\na: 1\n---"), 12, "and its closing line be the text's last");
        assert_eq!(front_matter_len("--- not front matter\n---\n"), 0);
        assert_eq!(front_matter_len("---\nunclosed\n"), 0);
        assert_eq!(front_matter_len("---\na: 1\n+++\n"), 0, "closed by the line it was opened by");
        assert_eq!(front_matter_len("\n---\na: 1\n---\n"), 0, "not after anything");
        assert_eq!(front_matter_len("# plain\n"), 0);
        assert_eq!(front_matter_len(""), 0);
    }

    #[test]
    fn a_heading_may_say_its_own_name() {
        let named = Parser::new_ext("# Title {#top}\n", options()).any(|e| matches!(e, Event::Start(Tag::Heading { id: Some(id), .. }) if &*id == "top"));
        assert!(named);
    }

    #[test]
    fn braces_at_a_headings_end_are_its_name_only_where_they_say_one() {
        let braces = |src: &'static str| heading_braces(src).map(|r| &src[r]);
        assert_eq!(braces("# Title {#top}\n"), Some(" {#top}"));
        assert_eq!(braces("### POST /users/{id}\n"), Some("{id}"));
        assert_eq!(braces("## fn main() {}"), Some(" {}"));
        assert_eq!(braces("Title {#t .wide}\n=====\n"), Some(" {#t .wide}"), "a setext heading's, over its underline");
        assert_eq!(braces("## Use `{x}`\n"), None, "not at its end");
        assert_eq!(braces("## Plain\n"), None);
        assert!(names("{#top}") && names(" {#t .wide}") && names("{.wide}"));
        assert!(!names("{id}") && !names("{}") && !names("{a, b}") && !names("{#a b}") && !names("{#}"));
    }

    #[test]
    fn what_wants_a_page_is_asked_of_a_fence_by_whoever_draws_diagrams() {
        let none = |_: &str| false;
        let all = |_: &str| true;
        assert!(needs_page("```mermaid\ngraph TD\n```\n", &none));
        assert!(!needs_page("```mermaid\ngraph TD\n```\n", &all));
        assert!(needs_page("<table><tr><td>x</td></tr></table>\n", &all), "HTML is asked here, of the table");
        assert!(!needs_page("<p align=\"center\">x</p>\n", &none));
        assert!(!needs_page("---\ntitle: <table>\n---\n# T\n", &none), "front matter is not read for it");
    }

    #[test]
    fn footnotes_are_read_and_want_no_page() {
        let src = "see[^1] and [^none]\n\n[^1]: one\n";
        assert!(!needs_page(src, &|_| false));
        let events: Vec<Event> = Parser::new_ext(src, options()).collect();
        assert_eq!(events.iter().filter(|e| matches!(e, Event::FootnoteReference(_))).count(), 1, "one with no definition is text");
        assert_eq!(events.iter().filter(|e| matches!(e, Event::Start(Tag::FootnoteDefinition(_)))).count(), 1);
    }

    #[test]
    fn mathematics_is_read_and_wants_no_page() {
        let none = |_: &str| false;
        assert!(!needs_page("so:\n\n$$\nx = \\frac{a}{b}\n$$\n", &none));
        assert!(!needs_page("and $$e = mc^2$$ in a line, $x + y$ too\n", &none));
        let read = |src: &str| Parser::new_ext(src, options()).filter(|e| matches!(e, Event::InlineMath(_) | Event::DisplayMath(_))).count();
        assert_eq!(read("$$\na\n$$\n\nand $x$\n"), 2);
        assert_eq!(read("it costs $5, or $10 for two\n"), 0, "dollars that are money");
        assert_eq!(read("the shell's `$$` is its pid\n\n```sh\necho $$\n```\n"), 0, "and dollars in code");
    }
}
