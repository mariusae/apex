//! `apex md`: Markdown as the page Preview shows (WEB.md §3), the
//! default converter for `.md` files: GitHub's flavour (tables,
//! footnotes, task lists), a marker before every block with the source
//! line it starts on (`data-line`, which the preview follows the caret
//! by), front matter left out, mermaid fences drawn, headings with
//! GitHub's ids, and the editor's own stylesheet.

/// The length of a front matter block at the top of `text`: a line of
/// `---` (YAML) or `+++` (TOML), the block, and the same line closing
/// it, newline included; 0 when there is none (an unclosed one is text).
pub fn front_matter_len(text: &str) -> usize {
    let fence = if text.starts_with("---") { "---" } else if text.starts_with("+++") { "+++" } else { return 0 };
    let Some(first_nl) = text.find('\n') else { return 0 };
    if text[fence.len()..first_nl].trim().is_empty() == false {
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
/// (DESIGN.md "Documents") and the page does -- a mermaid fence the
/// document cannot draw itself (`apex_mermaid::supported`: a kind it does
/// not read, or one that does not read; the page's script draws them
/// all), a block of HTML with anything in it but the little a document
/// draws (`apex_html::drawn`: an image, a centred paragraph, a fold, a
/// comment are a document's; a table, a script, a style, a frame, any
/// other tag are a page's), display mathematics. Read as the page reads
/// it, not looked for: the word mermaid, `$$` in code are none of them.
/// HTML in a line never wants a page: a tag there that a document does
/// not draw is shown as the text it is, as it always was.
pub fn needs_page(text: &str) -> bool {
    needs_page_by(text, &apex_mermaid::supported)
}

/// `needs_page`, `drawn` saying of a mermaid fence's source whether a
/// document draws it: one that it does not is what wants the page.
fn needs_page_by(text: &str, drawn: &dyn Fn(&str) -> bool) -> bool {
    use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_FOOTNOTES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);
    opts.insert(Options::ENABLE_HEADING_ATTRIBUTES);
    // only to find `$$`: the page's own reading has no mathematics
    opts.insert(Options::ENABLE_MATH);
    // the mermaid fence being read: its source so far, as the markdown
    // has it (a list's indent, a quote's `>` taken off)
    let mut diagram: Option<String> = None;
    // the block of HTML being read: all of it, as the markdown has it
    let mut html: Option<String> = None;
    Parser::new_ext(&text[front_matter_len(text)..], opts).any(|ev| match ev {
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
        Event::End(TagEnd::HtmlBlock) => html.take().is_some_and(|h| !apex_html::drawn(&h)),
        Event::DisplayMath(_) => true,
        _ => false,
    })
}

/// Markdown as a whole page, with the stylesheet Preview pages get.
pub fn markdown_page(text: &str) -> String {
    use pulldown_cmark::{html, Options, Parser};
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_FOOTNOTES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);
    opts.insert(Options::ENABLE_HEADING_ATTRIBUTES);
    // a marker before every block with the source line it starts on, so
    // a preview can follow dot (WEB.md §3.3)
    let line_starts: Vec<usize> = std::iter::once(0).chain(text.match_indices('\n').map(|(i, _)| i + 1)).collect();
    let line_at = |offset: usize| line_starts.partition_point(|&s| s <= offset);
    // front matter (a --- or +++ block at the top) is for the tools that
    // read it, not the reader; the line numbers still count it
    let skip = front_matter_len(text);
    let mut events: Vec<pulldown_cmark::Event> = Vec::new();
    // inside a ```mermaid block: its text is a diagram's source, which the
    // client draws (WEB.md §3), not code to show
    let mut mermaid = false;
    for (ev, range) in Parser::new_ext(&text[skip..], opts).into_offset_iter() {
        use pulldown_cmark::{CodeBlockKind, CowStr, Event, Tag, TagEnd};
        if let Event::Start(Tag::Paragraph | Tag::Heading { .. } | Tag::BlockQuote(_) | Tag::CodeBlock(_) | Tag::Item | Tag::Table(_) | Tag::HtmlBlock) = &ev {
            events.push(Event::Html(CowStr::from(format!("<span class=\"apex-line\" data-line=\"{}\"></span>", line_at(range.start + skip)))));
        }
        match &ev {
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) if info.split_whitespace().next() == Some("mermaid") => {
                mermaid = true;
                events.push(Event::Html(CowStr::from("<pre class=\"mermaid\">")));
                continue;
            }
            Event::End(TagEnd::CodeBlock) if mermaid => {
                mermaid = false;
                events.push(Event::Html(CowStr::from("</pre>\n")));
                continue;
            }
            _ => {}
        }
        events.push(ev);
    }
    heading_ids(&mut events);
    let mut body = String::new();
    html::push_html(&mut body, events.into_iter());
    format!("<!doctype html>\n<html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><style>{MD_STYLE}\n{MD_PAGE}</style></head><body><article class=\"markdown-body\">\n{body}</article></body></html>\n")
}

/// Every heading an id as GitHub gives it, for a link to `#its-id` to go
/// to: its text in lower case, letters, digits, `-` and `_` kept, spaces
/// made `-`, the rest dropped; a second of the same name `-1`, a third
/// `-2`. One the Markdown names itself (`{#id}`) is kept.
fn heading_ids(events: &mut [pulldown_cmark::Event]) {
    use pulldown_cmark::{CowStr, Event, Tag, TagEnd};
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut i = 0;
    while i < events.len() {
        if let Event::Start(Tag::Heading { id: None, .. }) = &events[i] {
            let mut text = String::new();
            let mut j = i + 1;
            while j < events.len() && !matches!(events[j], Event::End(TagEnd::Heading(_))) {
                if let Event::Text(t) | Event::Code(t) = &events[j] {
                    text.push_str(t);
                }
                j += 1;
            }
            let base = slug(&text);
            let n = seen.entry(base.clone()).or_insert(0);
            let id = if *n == 0 { base.clone() } else { format!("{base}-{n}") };
            *n += 1;
            if let Event::Start(Tag::Heading { id: slot, .. }) = &mut events[i] {
                *slot = Some(CowStr::from(id));
            }
        }
        i += 1;
    }
}

/// A heading's text as GitHub makes it an anchor.
fn slug(text: &str) -> String {
    text.trim()
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .collect()
}

/// The editor's own look for Markdown: acme's papers and inks as
/// `--apex-*` variables the client sets to its theme's (light acme's
/// when nothing does), Lucida Grande for text and Menlo for code.
const MD_STYLE: &str = include_str!("apex-markdown.css");
const MD_PAGE: &str = "";

#[cfg(test)]
mod front_matter_tests {
    use super::{front_matter_len, markdown_page, needs_page, needs_page_by};

    #[test]
    fn a_mermaid_fence_is_a_diagram_to_draw_and_other_fences_stay_code() {
        let page = markdown_page("```mermaid\ngraph TD\n  A-->B & C<D\n```\n\n```mermaid title=x\nsequenceDiagram\n```\n\n```rust\nfn main() {}\n```\n");
        // the source, escaped, in a block the client draws
        assert!(page.contains("<pre class=\"mermaid\">graph TD\n  A--&gt;B &amp; C&lt;D\n</pre>"), "{page}");
        assert!(page.contains("<pre class=\"mermaid\">sequenceDiagram\n</pre>"), "{page}");
        assert_eq!(page.matches("<pre class=\"mermaid\">").count(), 2);
        // code stays code, and a mermaid block is no code block
        assert!(page.contains("<pre><code class=\"language-rust\">fn main() {}"), "{page}");
        assert!(!page.contains("language-mermaid"), "{page}");
        // the line marker still comes before it, for following dot
        assert!(page.contains("data-line=\"1\"></span><pre class=\"mermaid\">"), "{page}");
    }

    #[test]
    fn front_matter_is_left_out_and_lines_still_count() {
        let text = "---\ntitle: x\ntags: [a]\n---\n# Head\n\nbody\n";
        assert_eq!(front_matter_len(text), "---\ntitle: x\ntags: [a]\n---\n".len());
        let page = markdown_page(text);
        assert!(!page.contains("title: x"), "{page}");
        assert!(page.contains("<h1 id=\"head\">"), "{page}");
        // the heading is on line 5 of the file: the markers count from 1
        assert!(page.contains("data-line=\"5\""), "{page}");
        assert_eq!(front_matter_len("+++\na = 1\n+++\nrest"), 14);
        assert_eq!(front_matter_len("--- not front matter\n---\n"), 0);
        assert_eq!(front_matter_len("---\nunclosed\n"), 0);
        assert_eq!(front_matter_len("# plain\n"), 0);
    }

    #[test]
    fn a_mermaid_fence_a_document_cannot_draw_wants_a_page_and_the_word_in_prose_or_another_fence_does_not() {
        // (whatever is read of mermaid, here none of it is drawn)
        let needs = |text: &str| needs_page_by(text, &|_| false);
        assert!(needs("# t\n\n```mermaid\ngraph TD\n  A-->B\n```\n"));
        assert!(needs("~~~mermaid title=x\nsequenceDiagram\n~~~\n"));
        assert!(needs("- item\n\n  ```mermaid\n  graph TD\n  ```\n"), "in a list");
        assert!(needs("```mermaid\ngraph TD\n"), "not closed: a diagram to the end");
        assert!(!needs("a mermaid diagram would go here, were there one\n"));
        assert!(!needs("```rust\nlet mermaid = 1;\n```\n"));
        assert!(!needs("```text mermaid\ngraph TD\n```\n"), "not its language");
        assert!(!needs("    ```mermaid\n    indented: code, no fence\n"));
        assert!(!needs("`mermaid` in a line\n"));
    }

    #[test]
    fn a_mermaid_fence_a_document_draws_wants_no_page_and_one_it_does_not_among_them_does() {
        // drawn: what says so, by the diagram's first word
        let flow = |src: &str| src.trim_start().starts_with("graph");
        let needs = |text: &str| needs_page_by(text, &flow);
        assert!(!needs("# t\n\n```mermaid\ngraph TD\n  A-->B\n```\n"));
        assert!(!needs("# t\n\n```mermaid\ngraph TD\n```\n\ntext\n\n~~~mermaid\ngraph LR\n~~~\n"), "both drawn");
        assert!(needs("```mermaid\ngantt\n  title x\n```\n"));
        assert!(needs("```mermaid\ngraph TD\n```\n\n```mermaid\npie\n```\n"), "one drawn and one not: the page draws both");
        assert!(needs("```mermaid\npie\n```\n\n```mermaid\ngraph TD\n```\n"));
        // what else wants a page still does, its diagrams drawn or not
        assert!(needs("```mermaid\ngraph TD\n```\n\n<table><tr><td>x</td></tr></table>\n"));
        assert!(needs("```mermaid\ngraph TD\n```\n\n$$\nx\n$$\n"));
    }

    #[test]
    fn what_is_asked_of_a_mermaid_fence_is_its_source_without_its_fences_or_its_indent() {
        let seen = std::cell::RefCell::new(Vec::new());
        let keep = |src: &str| {
            seen.borrow_mut().push(src.to_string());
            true
        };
        assert!(!needs_page_by("- item\n\n  ```mermaid\n  graph TD\n    A-->B\n  ```\n\n> ~~~mermaid\n> pie\n> ~~~\n\n```rust\nfn a() {}\n```\n", &keep));
        assert_eq!(*seen.borrow(), vec!["graph TD\n  A-->B\n".to_string(), "pie\n".to_string()]);
    }

    #[test]
    fn kinds_of_diagram_nothing_here_reads_want_a_page() {
        // (through what is really asked: a gantt chart and a pie are no
        // kind `apex_mermaid` reads)
        assert!(needs_page("```mermaid\ngantt\n  title A plan\n  section One\n  a :a1, 2024-01-01, 30d\n```\n"));
        assert!(needs_page("# t\n\n```mermaid\npie title Pets\n  \"Dogs\" : 386\n```\n"));
        assert!(!needs_page("```rust\nlet mermaid = 1;\n```\n"));
    }

    #[test]
    fn a_block_of_html_a_document_does_not_draw_wants_a_page_and_html_in_a_line_does_not() {
        assert!(needs_page("para\n\n<table>\n<tr><td>a</td></tr>\n</table>\n\nmore\n"), "a table of HTML is a page's");
        assert!(needs_page("<script>alert(1)</script>\n"));
        assert!(needs_page("<style>\np { color: red }\n</style>\n\ntext\n"));
        assert!(needs_page("<iframe src=\"https://x.org\"></iframe>\n"));
        assert!(needs_page("<div align=\"center\">\n<img src=\"x.png\">\n<span>and a span</span>\n</div>\n"), "one tag not of the table, in a block that else is");
        assert!(needs_page("<details><summary>s</summary>\n\nbody\n\n</details>\n\n<section>\nx\n</section>\n"));
        assert!(needs_page("<p align=\"center\"\n\ntext\n"), "a tag that never ends");
        assert!(needs_page("- item\n\n  <table><tr><td>x</td></tr></table>\n"), "in a list");
        // in a line: shown as the text it is, where it is not drawn
        assert!(!needs_page("one<br>two, press <kbd>cmd</kbd> and <span>so on</span>\n"));
        assert!(!needs_page("- [x] done <sub>small</sub>\n\n| a | b |\n|---|---|\n| 1<br>2 | 3 |\n"));
        assert!(!needs_page("```html\n<table>shown as code</table>\n```\n"));
        assert!(!needs_page("write `<div>` for a block, and a < b > c\n"));
    }

    #[test]
    fn a_block_of_the_little_html_a_document_draws_wants_no_page() {
        assert!(!needs_page("<p align=\"center\"><img src=\"docs/space-bunny.png\" alt=\"The Apex space bunny\" width=\"200\"></p>\n\n# Apex\n"));
        assert!(!needs_page("para\n\n<div align=\"center\">\n<img src=\"x.png\">\n</div>\n\nmore\n"));
        assert!(!needs_page("<img\n  src=\"a.png\"\n  width=\"40\">\n"), "a tag over several lines");
        assert!(!needs_page("<details><summary>s</summary>\n\nbody with *markdown*\n\n</details>\n"));
        assert!(!needs_page("<details>\n<summary>More</summary>\ntext, <b>bold</b>, <a href=\"x.md\">a link</a><br>\n<kbd>cmd</kbd> H<sub>2</sub>O x<sup>2</sup> <i>i</i> <em>e</em> <strong>s</strong> <code>c</code>\n</details>\n"));
        assert!(!needs_page("> <p align=\"center\">\n> quoted\n> </p>\n"));
        assert!(!needs_page("<p class=\"lead\" style=\"color: red\" onclick=\"x()\">attributes not of the table are not read</p>\n"));
    }

    #[test]
    fn a_comment_wants_no_page() {
        assert!(!needs_page("<!-- a comment of its own -->\n\ntext\n"));
        assert!(!needs_page("# t\n\n<!--\nover\nlines, with <table> in it\n-->\n\ntext\n"));
        assert!(!needs_page("text <!-- in a line --> more\n"));
        assert!(needs_page("<!-- never closed\n\ntext\n"), "all that follows is in it: a page's to say");
    }

    #[test]
    fn the_readme_is_a_document() {
        let readme = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../README.md")).unwrap();
        assert!(readme.contains("<p align=\"center\"><img"), "(it still starts with its picture)");
        assert!(!needs_page(&readme));
    }

    #[test]
    fn display_mathematics_wants_a_page_and_dollars_do_not() {
        assert!(needs_page("so:\n\n$$\nx = \\frac{a}{b}\n$$\n"));
        assert!(needs_page("and $$e = mc^2$$ in a line\n"));
        assert!(!needs_page("it costs $5, or $10 for two\n"));
        assert!(!needs_page("the shell's `$$` is its pid\n\n```sh\necho $$\n```\n"));
        assert!(!needs_page("inline $x + y$ is drawn as it is written\n"));
    }

    #[test]
    fn plain_markdown_wants_no_page_and_front_matter_is_not_read_for_it() {
        assert!(!needs_page(""));
        assert!(!needs_page("# Title\n\ntext *em* **strong** [link](x.md)\n\n1. one\n2. two\n\n> quote\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n![img](a.png)\n"));
        assert!(!needs_page("---\ntitle: <b>x</b>\nmath: $$\n---\n# Title\n"));
        assert!(needs_page("---\ntitle: x\n---\n\n<table><tr><td>y</td></tr></table>\n"));
    }
}
