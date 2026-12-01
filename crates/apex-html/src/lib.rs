//! The little HTML a document draws (DESIGN.md "Figures and a little
//! HTML"), and nothing more: an image, a centred paragraph, a line's
//! end, a fold, a key, smaller text, markdown's own emphasis and links,
//! a comment. Whether a piece of HTML is of that table is asked here,
//! by what draws a document (`apex-client`) and by what chooses between
//! a document and a page (`apex-tool-preview`), so that the two never
//! disagree.
//!
//! Nothing is fetched, run or styled here, and nothing guessed: a tag
//! that is not in the table makes the whole block "not of the table",
//! which is then drawn as the text it is. This is no HTML parser -- no
//! tree is built, and an element need not be closed where it was opened
//! (markdown cuts HTML into blocks at every blank line: `<details>` and
//! its `</details>` are two) -- only its tags are told from its text.

use std::ops::Range;

pub mod markdown;

/// The tags of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tag {
    Img,
    P,
    Div,
    Br,
    Details,
    Summary,
    Kbd,
    Sub,
    Sup,
    B,
    Strong,
    I,
    Em,
    Code,
    A,
}

impl Tag {
    /// The tag of this name, in any case, if it is of the table.
    pub fn named(name: &str) -> Option<Tag> {
        Some(match name.to_ascii_lowercase().as_str() {
            "img" => Tag::Img,
            "p" => Tag::P,
            "div" => Tag::Div,
            "br" => Tag::Br,
            "details" => Tag::Details,
            "summary" => Tag::Summary,
            "kbd" => Tag::Kbd,
            "sub" => Tag::Sub,
            "sup" => Tag::Sup,
            "b" => Tag::B,
            "strong" => Tag::Strong,
            "i" => Tag::I,
            "em" => Tag::Em,
            "code" => Tag::Code,
            "a" => Tag::A,
            _ => return None,
        })
    }
}

/// The attributes of the table, each where its value is in the source
/// (without its quotes): an image's `src`, `alt`, `width` and `height`;
/// `href` of a link; whether `align` says `center`. Any other is not
/// read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Attrs {
    pub src: Option<Range<usize>>,
    pub alt: Option<Range<usize>>,
    pub href: Option<Range<usize>>,
    /// In pixels: a whole number, `px` after it or not. (A share of the
    /// width, `50%`, is a browser's to reckon: not read.)
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub center: bool,
}

/// A piece of HTML, `at` its bytes in what was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece {
    /// `<tag …>`, or `<tag … />`.
    Open { tag: Tag, at: Range<usize>, attrs: Attrs },
    /// `</tag>`.
    Close { tag: Tag, at: Range<usize> },
    /// `<!-- … -->`: nothing.
    Comment { at: Range<usize> },
    /// What is between tags, as written (an entity is not read).
    Text { at: Range<usize> },
}

impl Piece {
    pub fn at(&self) -> Range<usize> {
        match self {
            Piece::Open { at, .. } | Piece::Close { at, .. } | Piece::Comment { at } | Piece::Text { at } => at.clone(),
        }
    }
}

/// `src` -- a block of HTML, or HTML in a line -- as its pieces, in
/// order and covering all of it; or none where it is not of the table:
/// a tag that is not in it (wherever it is, in an allowed one or not),
/// a declaration or an instruction (`<!DOCTYPE`, `<?`), a tag or a
/// comment that does not end.
pub fn pieces(src: &str) -> Option<Vec<Piece>> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let (mut at, mut text) = (0, 0);
    while at < b.len() {
        if b[at] != b'<' {
            at += 1;
            continue;
        }
        // a `<` that opens nothing (`a < b`, `<3`) is text, as a browser
        // has it
        let next = b.get(at + 1).copied().unwrap_or(b' ');
        if !(next.is_ascii_alphabetic() || next == b'/' || next == b'!' || next == b'?') {
            at += 1;
            continue;
        }
        if text < at {
            out.push(Piece::Text { at: text..at });
        }
        let end = if src[at..].starts_with("<!--") {
            let end = at + 4 + src[at + 4..].find("-->")? + 3;
            out.push(Piece::Comment { at: at..end });
            end
        } else if next == b'!' || next == b'?' {
            return None;
        } else {
            let (piece, end) = tag(src, at)?;
            out.push(piece);
            end
        };
        (at, text) = (end, end);
    }
    if text < b.len() {
        out.push(Piece::Text { at: text..b.len() });
    }
    Some(out)
}

/// Is `src` of the table (`pieces`)?
pub fn drawn(src: &str) -> bool {
    pieces(src).is_some()
}

/// The tag that starts at `at` (a `<`), and where it ends; none where
/// it is not of the table, or does not end.
fn tag(src: &str, at: usize) -> Option<(Piece, usize)> {
    let b = src.as_bytes();
    let close = b.get(at + 1) == Some(&b'/');
    let name_at = at + 1 + usize::from(close);
    let mut i = name_at;
    while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'-' || b[i] == b':') {
        i += 1;
    }
    let tag = Tag::named(&src[name_at..i])?;
    let mut attrs = Attrs::default();
    loop {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            i += 1;
        }
        match b.get(i)? {
            b'>' => break,
            // (no tag starts in a tag: it never ended)
            b'<' => return None,
            _ => {}
        }
        let name = i;
        while i < b.len() && !(b[i].is_ascii_whitespace() || matches!(b[i], b'=' | b'>' | b'/' | b'<')) {
            i += 1;
        }
        let name = src[name..i].to_ascii_lowercase();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = i..i;
        if b.get(i) == Some(&b'=') {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            match *b.get(i)? {
                q @ (b'"' | b'\'') => {
                    let end = i + 1 + src[i + 1..].find(q as char)?;
                    value = i + 1..end;
                    i = end + 1;
                }
                _ => {
                    let from = i;
                    while i < b.len() && !(b[i].is_ascii_whitespace() || b[i] == b'>') {
                        i += 1;
                    }
                    value = from..i;
                }
            }
        }
        let said = src[value.clone()].trim();
        match name.as_str() {
            "src" => attrs.src = Some(value),
            "alt" => attrs.alt = Some(value),
            "href" => attrs.href = Some(value),
            "width" => attrs.width = pixels(said),
            "height" => attrs.height = pixels(said),
            "align" => attrs.center = said.eq_ignore_ascii_case("center"),
            _ => {}
        }
    }
    let at = at..i + 1;
    Some((if close { Piece::Close { tag, at } } else { Piece::Open { tag, at, attrs } }, i + 1))
}

fn pixels(said: &str) -> Option<u32> {
    let n = said.strip_suffix("px").unwrap_or(said);
    (!n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())).then(|| n.parse().ok()).flatten().filter(|&n| n > 0)
}

/// An image's source as a path on the session's host, if that is what
/// it is: a path, absolute or from the document's directory. Anything
/// with a scheme (`http:`, `https:`, `data:`, `file:` and every other),
/// or a host and no scheme (`//cdn/x.png`), is somewhere else, and is
/// never read: `None`. What follows a `?` or a `#` is no part of a
/// path's name.
pub fn host_path(src: &str) -> Option<&str> {
    let s = src.trim();
    let s = &s[..s.find(['?', '#']).unwrap_or(s.len())];
    if s.is_empty() || s.starts_with("//") || s.starts_with('\\') || s.contains('\0') {
        return None;
    }
    // a scheme: letters (and digits, `+`, `-`, `.` after the first)
    // before a colon that comes before any slash
    if let Some(colon) = s.find(':') {
        let head = &s[..colon];
        let scheme = head.starts_with(|c: char| c.is_ascii_alphabetic()) && head.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
        if scheme {
            return None;
        }
    }
    Some(s)
}

/// Where the image at host path `path` (`host_path`) is, written in a
/// document whose directory is `dir`: as it is when it is absolute, and
/// from `dir` otherwise, its `.` and `..` reckoned (a path is a name,
/// not something to walk). None with no directory to reckon from.
pub fn resolve(dir: &str, path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    if !path.starts_with('/') {
        if !dir.starts_with('/') {
            return None;
        }
        parts.extend(dir.split('/').filter(|p| !p.is_empty()));
    }
    for p in path.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    Some(unescaped(&format!("/{}", parts.join("/"))))
}

/// A path with its `%XX`s read as the bytes they say, as an address
/// writes a name with a space in it (`a%20b.png`) -- where they say
/// text, and no `/` and no NUL: otherwise as it is written.
pub fn unescaped(path: &str) -> String {
    let b = path.as_bytes();
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match (b[i], b.get(i + 1).copied().and_then(hex), b.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(h), Some(l)) if !matches!(h * 16 + l, 0 | b'/') => {
                out.push(h * 16 + l);
                i += 3;
            }
            (c, _, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| path.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pieces of `src`, each as its kind and its text.
    fn read(src: &str) -> Option<Vec<(&'static str, &str)>> {
        Some(
            pieces(src)?
                .iter()
                .map(|p| {
                    let kind = match p {
                        Piece::Open { .. } => "open",
                        Piece::Close { .. } => "close",
                        Piece::Comment { .. } => "comment",
                        Piece::Text { .. } => "text",
                    };
                    (kind, &src[p.at()])
                })
                .collect(),
        )
    }

    fn open(src: &str) -> (Tag, Attrs) {
        match pieces(src).expect(src).remove(0) {
            Piece::Open { tag, attrs, .. } => (tag, attrs),
            p => panic!("{p:?}"),
        }
    }

    #[test]
    fn an_image_is_of_the_table_with_its_source_its_description_and_its_size() {
        let src = r#"<img src="docs/a b.png" alt='A "bunny"' width="200" height=80px>"#;
        let (tag, a) = open(src);
        assert_eq!(tag, Tag::Img);
        assert_eq!((&src[a.src.unwrap()], &src[a.alt.unwrap()]), ("docs/a b.png", "A \"bunny\""));
        assert_eq!((a.width, a.height), (Some(200), Some(80)));
        // closed as XML closes it, in capitals, over several lines
        assert_eq!(open("<IMG SRC=x.png />").0, Tag::Img);
        let src = "<img\n  src=\"x.png\"\n  width=\"40\"\n/>";
        let (_, a) = open(src);
        assert_eq!((&src[a.src.unwrap()], a.width), ("x.png", Some(40)));
        // a size that is no number of pixels is not read
        let (_, a) = open(r#"<img src=x width="50%" height="auto">"#);
        assert_eq!((a.width, a.height), (None, None));
        assert_eq!(open(r#"<img src=x width="0">"#).1.width, None);
    }

    #[test]
    fn a_paragraph_and_a_division_are_of_the_table_centred_or_not() {
        assert!(open(r#"<p align="center">"#).1.center);
        assert!(open("<div align=CENTER>").1.center);
        assert_eq!(open("<p>"), (Tag::P, Attrs::default()));
        assert!(!open(r#"<div align="right">"#).1.center);
        assert_eq!(read("<p align=\"center\">\n  hello\n</p>\n"), Some(vec![("open", "<p align=\"center\">"), ("text", "\n  hello\n"), ("close", "</p>"), ("text", "\n")]));
    }

    #[test]
    fn a_lines_end_a_fold_a_key_and_smaller_text_are_of_the_table() {
        assert_eq!(read("one<br>two<br/>three<BR />"), Some(vec![("text", "one"), ("open", "<br>"), ("text", "two"), ("open", "<br/>"), ("text", "three"), ("open", "<BR />")]));
        assert_eq!(read("<details open>\n<summary>More</summary>\n"), Some(vec![("open", "<details open>"), ("text", "\n"), ("open", "<summary>"), ("text", "More"), ("close", "</summary>"), ("text", "\n")]));
        assert_eq!(read("</details>"), Some(vec![("close", "</details>")]));
        assert_eq!(read("<kbd>cmd</kbd> H<sub>2</sub>O x<sup>2</sup>").map(|p| p.len()), Some(11));
        assert_eq!(open("<kbd>").0, Tag::Kbd);
        assert_eq!((open("<sub>").0, open("<sup>").0), (Tag::Sub, Tag::Sup));
    }

    #[test]
    fn markdowns_own_emphasis_code_and_links_are_of_the_table() {
        for (src, tag) in [("<b>", Tag::B), ("<strong>", Tag::Strong), ("<i>", Tag::I), ("<em>", Tag::Em), ("<code>", Tag::Code), ("<a>", Tag::A)] {
            assert_eq!(open(src).0, tag);
        }
        let src = r#"<a href="https://x.org/a?b=1&c">the <b>docs</b></a>"#;
        let (tag, a) = open(src);
        assert_eq!((tag, &src[a.href.unwrap()]), (Tag::A, "https://x.org/a?b=1&c"));
        assert_eq!(read(src).map(|p| p.len()), Some(6));
    }

    #[test]
    fn a_comment_is_of_the_table_and_is_nothing() {
        assert_eq!(read("<!-- a note -->"), Some(vec![("comment", "<!-- a note -->")]));
        assert_eq!(read("a<!--\n<script>x</script>\n-->b"), Some(vec![("text", "a"), ("comment", "<!--\n<script>x</script>\n-->"), ("text", "b")]), "what is in it is not read");
        assert_eq!(read("<!---->"), Some(vec![("comment", "<!---->")]));
    }

    #[test]
    fn an_attribute_not_in_the_table_is_not_read_and_changes_nothing() {
        let src = r#"<img class="logo" style="width:9000px" onerror="x()" src="a.png" loading=lazy data-x='>' >"#;
        let (tag, a) = open(src);
        assert_eq!((tag, &src[a.src.clone().unwrap()]), (Tag::Img, "a.png"));
        assert_eq!(a, Attrs { src: a.src.clone(), ..Attrs::default() });
        assert_eq!(pieces(src).unwrap().len(), 1, "a `>` in a value does not end the tag");
        assert_eq!(open(r#"<p id="top" align="center" hidden>"#).1, Attrs { center: true, ..Attrs::default() });
    }

    #[test]
    fn a_tag_not_in_the_table_makes_the_whole_block_not_of_it() {
        for src in [
            "<script>alert(1)</script>",
            "<style>p { color: red }</style>",
            "<table><tr><td>a</td></tr></table>",
            "<iframe src=\"https://x.org\"></iframe>",
            "<span>x</span>",
            "<h1>Title</h1>",
            "<video src=a.mp4>",
            "<picture><img src=a.png></picture>",
            "<svg><circle r=1 /></svg>",
            "<input type=text>",
            "<font color=red>x</font>",
            "<center>x</center>",
            "<ul><li>a</li></ul>",
            "</span>",
            "<imgx src=a>",
        ] {
            assert_eq!(pieces(src), None, "{src}");
            assert!(!drawn(src));
        }
    }

    #[test]
    fn an_unknown_tag_in_an_allowed_one_makes_the_block_not_of_the_table() {
        assert_eq!(pieces("<p align=\"center\">\n<img src=a.png>\n<span>x</span>\n</p>"), None);
        assert_eq!(pieces("<details><summary>s</summary><table></table></details>"), None);
        assert_eq!(pieces("<b>bold <blink>no</blink></b>"), None);
        assert_eq!(pieces("<a href=x><script>y</script></a>"), None);
        // and after one, however far
        assert_eq!(pieces("<p>fine</p>\n<br>\n<iframe>"), None);
    }

    #[test]
    fn a_tag_or_a_comment_that_does_not_end_and_a_declaration_are_not_of_the_table() {
        for src in ["<img src=\"a.png\"", "<img src=\"a.png>", "<p align=center", "text <b", "<!-- never closed", "<!DOCTYPE html>", "<?php echo 1 ?>", "<![CDATA[x]]>", "<p <b>>", "<a href='x>y</a>"] {
            assert_eq!(pieces(src), None, "{src}");
        }
    }

    #[test]
    fn an_element_need_not_be_closed_where_it_was_opened() {
        // (markdown cuts HTML at a blank line: these are blocks)
        assert!(drawn("<details>\n<summary>More</summary>\n"));
        assert!(drawn("</details>\n"));
        assert!(drawn("<p align=\"center\">\n"));
        assert!(drawn("</p></div>"));
        assert!(drawn("<b>never closed"));
    }

    #[test]
    fn text_is_text_and_a_less_than_that_opens_no_tag_is_too() {
        assert_eq!(read("a < b > c, 1<2, <3 & x<=y"), Some(vec![("text", "a < b > c, 1<2, <3 & x<=y")]));
        assert_eq!(read(""), Some(vec![]));
        assert_eq!(read("é <b>ü</b> ✓"), Some(vec![("text", "é "), ("open", "<b>"), ("text", "ü"), ("close", "</b>"), ("text", " ✓")]));
        assert_eq!(read("x &amp; y"), Some(vec![("text", "x &amp; y")]), "an entity is the text it is");
    }

    #[test]
    fn only_a_path_is_an_image_on_the_host_and_an_address_never_is() {
        for path in ["a.png", "docs/space-bunny.png", "./a.png", "../img/a b.png", "/abs/a.png"] {
            assert_eq!(host_path(path), Some(path), "{path}");
        }
        assert_eq!(host_path(" a.png "), Some("a.png"));
        assert_eq!(host_path("a.png?raw=true#top"), Some("a.png"));
        assert_eq!(host_path("dir/a:b.png"), Some("dir/a:b.png"), "a colon after a slash is a name's");
        for src in [
            "http://x.org/a.png",
            "https://x.org/a.png",
            "HTTPS://X.ORG/A.PNG",
            "data:image/png;base64,iVBORw0KGgo=",
            "//cdn.x.org/a.png",
            "file:///etc/passwd",
            "file:a.png",
            "ftp://x/a.png",
            "javascript:alert(1)",
            "apexfile://localhost/a.png",
            "blob:x",
            "a:b/c.png",
            "\\\\server\\share\\a.png",
            "",
            "  ",
            "#frag",
            "?q",
        ] {
            assert_eq!(host_path(src), None, "{src}");
        }
    }

    #[test]
    fn a_path_is_reckoned_from_the_documents_directory_unless_it_is_absolute() {
        assert_eq!(resolve("/home/u/proj/", "docs/a.png").as_deref(), Some("/home/u/proj/docs/a.png"));
        assert_eq!(resolve("/home/u/proj", "./a.png").as_deref(), Some("/home/u/proj/a.png"));
        assert_eq!(resolve("/home/u/proj/docs/", "../img/a.png").as_deref(), Some("/home/u/proj/img/a.png"));
        assert_eq!(resolve("/home/u/", "/abs/a.png").as_deref(), Some("/abs/a.png"));
        assert_eq!(resolve("", "/abs/./b/../a.png").as_deref(), Some("/abs/a.png"));
        assert_eq!(resolve("/a/", "../../../x.png").as_deref(), Some("/x.png"), "no higher than the root");
        // a name written as an address writes it
        assert_eq!(resolve("/a/", "my%20pic%C3%A9.png").as_deref(), Some("/a/my picé.png"));
        assert_eq!(resolve("/a/", "100%.png").as_deref(), Some("/a/100%.png"));
        assert_eq!(resolve("/a/", "x%2Fy%00.png").as_deref(), Some("/a/x%2Fy%00.png"), "no slash and no NUL comes of one");
        assert_eq!(resolve("/a/", "%ff.png").as_deref(), Some("/a/%ff.png"), "nor what is no text");
        // nowhere to reckon from: not read
        assert_eq!(resolve("", "a.png"), None);
        assert_eq!(resolve("https://x.org/", "a.png"), None);
    }
}
