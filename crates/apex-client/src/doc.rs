//! A document (DESIGN.md "Documents"): a body's markdown read into the
//! lines it is drawn as. A source line is a line of the document: what
//! it is (a paragraph's, a heading, a row of a table), what of it is
//! drawn and in what style, and what of it is markup and is not. Every
//! range is in runes of the source, as the buffer is addressed, so what
//! is drawn knows which rune it is. Nothing here draws: `text_element`
//! does, from this.
//!
//! CommonMark is `pulldown-cmark`'s to read, with the extensions said
//! where Preview reads them too (`apex_html::markdown`: what a document
//! is read with, and what makes a file a page, are one decision). The
//! three containers a
//! conversation has that markdown has not -- `:::prompt`, `:::aside`,
//! `:::fold SUMMARY`, each to a line of `:::` -- are read here, line by
//! line, first: their fences cut the text into pieces, each read as
//! markdown by itself, so a fence is never a paragraph's text and no
//! block runs across one.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use pulldown_cmark::{CodeBlockKind, Event, LinkType, Parser, Tag, TagEnd};

/// How some runes are set. Any of them together: strong in emphasis in
/// a link.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub strong: bool,
    pub emph: bool,
    pub strike: bool,
    pub code: bool,
    /// Drawn as a space, whatever it is: the `<` of a `<br>` with words
    /// after it on its line.
    pub space: bool,
    /// In a link: which of `Doc::links`.
    pub link: Option<u32>,
}

/// Runes of a line that are drawn, in one style. A line's are in order
/// and apart; what is between them is markup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub style: Style,
}

/// What stands for a list item's marker, in its indent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Marker {
    Bullet,
    Number(u64),
    /// A task: its box, checked or not.
    Task(bool),
    /// The first line of a footnote's definition, `Doc::notes[i]`: its
    /// label.
    Note(u32),
}

/// What a line is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    /// Running text: a paragraph's line, a list item's, a quote's, raw
    /// HTML's.
    Paragraph,
    Heading(u8),
    /// A line of code block `Doc::codes[i]`.
    Code(u32),
    /// Figure `Doc::figures[i]`: a diagram, all of it on the line of its
    /// opening fence (its other lines are not drawn); or an image alone
    /// on its line, which until it is read is drawn as the text the line
    /// has, its description.
    Figure(u32),
    /// A row of table `Doc::tables[table]`: each cell's runes.
    Row { table: u32, head: bool, cells: Vec<(usize, usize)> },
    /// A thematic break.
    Rule,
    Blank,
    /// An entry of a list (`Container::List`), as written: how deep it
    /// is (four spaces or a tab a level), its title's runes, and those
    /// of what is said of it, after a tab.
    Entry { depth: u8, title: (usize, usize), detail: Option<(usize, usize)> },
    /// The first line of fold `Doc::folds[i]`: its summary.
    Summary(u32),
    /// A line of the front matter at a file's top
    /// (`apex_html::markdown::front_matter_len`), as written: it is for
    /// the tools that read it, and is no markdown.
    Matter,
    /// Not drawn at all: a code block's fence, a table's delimiter row,
    /// a container's fence, a setext heading's underline, the lines
    /// front matter is between.
    Hidden,
}

/// The container a line is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Container {
    None,
    /// `Doc::prompts[i]`.
    Prompt(u32),
    Aside,
    /// `Doc::lists[i]`: its lines entries to choose from, not markdown.
    List(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// Its runes, `end` before its newline: `Text::line_range`'s.
    pub start: usize,
    pub end: usize,
    pub block: Block,
    /// How deep in block quotes, and in lists.
    pub quote: u8,
    pub list: u8,
    /// An item's first line: what its marker is drawn as.
    pub marker: Option<Marker>,
    pub container: Container,
    /// In the body of this fold: not drawn while it is closed.
    pub fold: Option<u32>,
    /// In the definition of footnote `Doc::notes[i]`: set in under its
    /// label.
    pub note: Option<u32>,
    /// In a paragraph or a division that says `align="center"`.
    pub center: bool,
    pub spans: Vec<Span>,
    /// The logical line it is of: source lines a paragraph is broken
    /// over, each newline between them a soft break, are one line of the
    /// document, flowed. `owner` is the first of them (itself, of a line
    /// that is no continuation), and on that one `last` the last.
    pub owner: usize,
    pub last: usize,
}

impl Line {
    /// The runes of it that are markup and so not drawn: what is not in
    /// a span.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn hidden(&self) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut at = self.start;
        for s in &self.spans {
            if s.start > at {
                out.push((at, s.start));
            }
            at = s.end;
        }
        if at < self.end {
            out.push((at, self.end));
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fold {
    /// The line of its opening fence, drawn as its summary.
    pub line: usize,
    pub summary: (usize, usize),
    /// Its lines, from the first to before its closing fence (or the
    /// text's end, with none).
    pub body: (usize, usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heading {
    pub line: usize,
    /// (0: no heading but a footnote's definition, which its references
    /// go to as a link to `#name` goes to a heading. Its name is `^` and
    /// its label, which no heading's can be.)
    pub level: u8,
    pub title: (usize, usize),
    /// The name it gives itself (`# Title {#name}`), which a link to
    /// `#name` goes to in place of its words' (`Doc::slugs`).
    pub name: Option<String>,
}

/// A footnote's definition (`[^label]: …`), drawn where it is written:
/// the line it starts on, and its label as written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub line: usize,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    /// Its lines, the delimiter row among them.
    pub lines: (usize, usize),
    pub cols: usize,
    /// How each column's cells are set in it, as its delimiter row says
    /// (`:--`, `:--:`, `--:`; one that says nothing is at the left).
    pub align: Vec<Align>,
}

/// Where in its column a table's cell is set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Code {
    /// Its lines, without its fences.
    pub lines: (usize, usize),
    /// How many columns its widest line is (a tab four).
    pub cols: usize,
    /// And its first: what its copy handle is drawn clear of.
    pub first: usize,
    /// Its fence's info word, as written: the language it is in (`sh`,
    /// `rust`, `diff`). Empty where it says none, and of a block that
    /// has no fence.
    pub lang: String,
}

/// What is drawn in a line's place and is not text, on the one line it
/// is written on (a diagram's: its opening fence's).
#[derive(Clone, Debug, PartialEq)]
pub struct Figure {
    pub line: usize,
    /// Its lines: a diagram's block, its fences among them; an image's
    /// one.
    pub lines: (usize, usize),
    pub what: What,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// A fenced block of `mermaid` that reads as a diagram (one that
    /// does not is the code block it is written as: its source). As
    /// read, once, with the document; none only where a test says what
    /// reads (`Doc::parse_by`).
    Diagram(Option<apex_mermaid::Diagram>),
    /// An image alone on its line, written as markdown has it or as an
    /// `<img>`: a file of the session's host, `path` as written (never
    /// an address: `apex_html::host_path`), no larger than an `<img>`'s
    /// `width` and `height` say.
    Image { path: String, width: Option<u32>, height: Option<u32> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct List {
    /// Its lines, without its fences.
    pub lines: (usize, usize),
    /// Its entries are of more depths than one: the top ones heavier.
    pub levels: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    /// All of it, markup and all.
    pub whole: (usize, usize),
    /// What of it is drawn.
    pub label: (usize, usize),
    /// Where it goes, as the source has it: what B3 on the label takes.
    /// A reference's is elsewhere, and is its label.
    pub dest: (usize, usize),
    /// Where it goes, as markdown reads it: a reference's definition
    /// looked up, an escape taken off, an address of mail its `mailto:`.
    /// What B3 on it follows (`dest`); empty where it says nothing.
    pub to: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Doc {
    pub lines: Vec<Line>,
    pub folds: Vec<Fold>,
    pub headings: Vec<Heading>,
    pub tables: Vec<Table>,
    pub codes: Vec<Code>,
    /// Its diagrams and the images that are figures.
    pub figures: Vec<Figure>,
    /// Each prompt's lines, without its fences.
    pub prompts: Vec<(usize, usize)>,
    pub lists: Vec<List>,
    /// In the order they start.
    pub links: Vec<Link>,
    /// The footnotes' definitions, in the order they are written.
    pub notes: Vec<Note>,
}

const ZWSP: char = '\u{200b}';

/// A line of the source in bytes and runes, `b1`/`r1` before its break.
#[derive(Clone, Copy)]
struct Raw {
    b0: usize,
    b1: usize,
    r0: usize,
    r1: usize,
}

/// The source's lines as the buffer's rope counts them (`Text`): broken
/// after a newline -- a CR before it is the line's last rune -- and after
/// the other breaks Unicode has, a lone CR among them.
fn split(src: &str) -> Vec<Raw> {
    let mut out = Vec::new();
    let (mut b0, mut r0, mut r) = (0, 0, 0);
    let mut it = src.char_indices().peekable();
    while let Some((b, c)) = it.next() {
        r += 1;
        let brk = match c {
            '\n' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}' => true,
            '\r' => it.peek().map(|x| x.1) != Some('\n'),
            _ => false,
        };
        if brk {
            out.push(Raw { b0, b1: b, r0, r1: r - 1 });
            b0 = b + c.len_utf8();
            r0 = r;
        }
    }
    out.push(Raw { b0, b1: src.len(), r0, r1: r });
    out
}

/// A markdown code fence a line opens, if it does: its character and
/// how many.
fn code_fence(line: &str) -> Option<(char, usize)> {
    let t = line.trim_start_matches([' ', '\t', '>']);
    let c = t.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let n = t.chars().take_while(|x| *x == c).count();
    (n >= 3).then_some((c, n))
}

/// Does `line` close the code fence `(c, n)`: as many of it or more, and
/// nothing after.
fn closes(line: &str, (c, n): (char, usize)) -> bool {
    let t = line.trim_start_matches([' ', '\t', '>']).trim_end();
    t.chars().all(|x| x == c) && t.chars().count() >= n
}

/// A part of a block of HTML as the markdown gives it (`at`, `len`
/// bytes of the block), and where that is in the source.
struct Seg {
    at: usize,
    src: usize,
    len: usize,
}

/// An image met in a paragraph or a block of HTML: the line it is on,
/// where it is from as written, and the size its `<img>` says.
struct Img {
    line: usize,
    path: String,
    width: Option<u32>,
    height: Option<u32>,
}

/// What the HTML read so far has open, a piece of markdown through.
#[derive(Default)]
struct Html {
    /// In `<b>`, `<i>`, `<code>` or `<kbd>`, this deep; and the `<a>`s.
    /// A line's or a block's: gone at its end (`inline`).
    strong: u32,
    emph: u32,
    code: u32,
    links: Vec<u32>,
    /// The `<p>`s and `<div>`s open, each centred or not; and the
    /// outermost centred one: the line it was said on, and how deep.
    /// These, and a fold, run over the blank lines markdown cuts HTML at.
    blocks: Vec<bool>,
    center: Option<(usize, usize)>,
    /// The `<details>` open: each the fold it is, or none where it could
    /// not be one. And the fold whose `<summary>` is being read.
    details: Vec<Option<u32>>,
    summary: Option<u32>,
    /// In a markdown image, this deep; and, of the paragraph or block
    /// being read, its images and the lines with words on them.
    images: u32,
    imgs: Vec<Img>,
    texty: Vec<usize>,
    /// And the lines its tags are on.
    tagged: Vec<usize>,
}

impl Html {
    /// A paragraph or a block starts, or its figures are found: no image
    /// of it is known yet.
    fn alone(&mut self) {
        self.imgs.clear();
        self.texty.clear();
        self.tagged.clear();
    }

    /// A paragraph or a block ends: so does what its tags said of its
    /// words.
    fn inline(&mut self) {
        (self.strong, self.emph, self.code, self.summary) = (0, 0, 0, None);
        self.links.clear();
    }
}

struct Build<'a> {
    src: &'a str,
    ascii: bool,
    raw: Vec<Raw>,
    /// A block of the markdown has the line.
    touched: Vec<bool>,
    /// The line ends in a soft break: the next is the same line, flowed.
    soft: Vec<bool>,
    /// The line ends in a `<br>`: the next is a line of its own.
    hard: Vec<bool>,
    /// Does a `mermaid` block's source read as a diagram: asked once of
    /// each, in order.
    reads: &'a dyn Fn(&str) -> bool,
    doc: Doc,
}

impl Build<'_> {
    fn text(&self, n: usize) -> &str {
        let l = self.raw[n];
        self.src[l.b0..l.b1].trim_end_matches('\r')
    }

    /// Where line `n`'s drawn bytes end: before a CR that ends it.
    fn drawn_end(&self, n: usize) -> usize {
        self.raw[n].b0 + self.text(n).len()
    }

    fn line_of(&self, b: usize) -> usize {
        self.raw.partition_point(|l| l.b0 <= b).saturating_sub(1)
    }

    /// Byte `b` of line `n` as a rune of the source.
    fn rune(&self, n: usize, b: usize) -> usize {
        let l = self.raw[n];
        let b = b.clamp(l.b0, l.b1);
        if self.ascii {
            return b;
        }
        l.r0 + self.src[l.b0..b].chars().count()
    }

    fn rune_at(&self, b: usize) -> usize {
        self.rune(self.line_of(b), b)
    }

    /// The lines a byte range is on, first and last.
    fn lines_of(&self, r: &Range<usize>) -> (usize, usize) {
        let a = self.line_of(r.start);
        (a, self.line_of(r.end.max(r.start + 1) - 1).max(a))
    }

    fn touch(&mut self, r: &Range<usize>) {
        let (a, z) = self.lines_of(r);
        self.touched[a..=z].fill(true);
    }

    /// Bytes `r` are drawn, in `style`: a span on each line they are on.
    fn content(&mut self, r: &Range<usize>, style: Style) {
        let (a, z) = self.lines_of(r);
        for n in a..=z {
            let (s, e) = (r.start.max(self.raw[n].b0), r.end.min(self.drawn_end(n)));
            if s >= e {
                continue;
            }
            // a zero-width space is drawn as nothing: not drawn (it guards
            // a line that would look like a fence, and no face need have it)
            let mut at = s;
            for part in self.src[s..e].split(ZWSP) {
                if !part.is_empty() {
                    self.span(n, self.rune(n, at), self.rune(n, at + part.len()), style);
                }
                at += part.len() + ZWSP.len_utf8();
            }
        }
    }

    fn span(&mut self, n: usize, mut s: usize, e: usize, style: Style) {
        let spans = &mut self.doc.lines[n].spans;
        // in order and apart, whatever the parser says
        if let Some(last) = spans.last_mut() {
            s = s.max(last.end);
            if s < e && last.end == s && last.style == style {
                last.end = e;
                return;
            }
        }
        if s < e {
            spans.push(Span { start: s, end: e, style });
        }
    }

    /// Line `n` of a list: an entry, taken as written. Nothing of it is
    /// markup but its indent, which is its depth, and the tab before
    /// what is said of it. A blank one is no row.
    fn entry(&mut self, n: usize) {
        let (src, raw) = (self.src, self.raw[n]);
        let t = src[raw.b0..raw.b1].trim_end_matches('\r');
        if t.trim().is_empty() {
            self.doc.lines[n].block = Block::Hidden;
            return;
        }
        let body = t.trim_start_matches([' ', '\t']);
        let indent = &t[..t.len() - body.len()];
        let depth = indent.matches('\t').count() + indent.matches(' ').count() / 4;
        let (a, end) = (raw.b0 + indent.len(), raw.b0 + t.len());
        let (title, detail) = match body.find('\t') {
            Some(i) => (a..a + i, Some(a + i + 1..end)),
            None => (a..end, None),
        };
        self.content(&title, Style::default());
        if let Some(d) = &detail {
            self.content(d, Style::default());
        }
        let runes = |r: &Range<usize>| (self.rune(n, r.start), self.rune(n, r.end));
        self.doc.lines[n].block = Block::Entry { depth: depth.min(255) as u8, title: runes(&title), detail: detail.as_ref().map(runes) };
    }

    /// Mathematics, bytes `r` with its dollars, which are markup: what
    /// is between them is drawn as it is written, as code is (`style`)
    /// -- nothing here sets TeX. One displayed (`$$`) that has its lines
    /// to itself, where a block `may` be, is a block of code, a line of
    /// dollars alone not drawn as a fence is not: said so by `true`.
    /// Any other is in its line, and a line's end in it a space.
    fn math(&mut self, r: &Range<usize>, display: bool, may: bool, quote: u8, style: Style) -> bool {
        let src = self.src;
        let k = if display { 2 } else { 1 };
        if r.len() < 2 * k {
            self.content(r, Style { code: false, ..style });
            return false;
        }
        let (a, z) = self.lines_of(r);
        let before = &src[self.raw[a].b0..r.start];
        let alone = may && before.chars().all(|c| matches!(c, ' ' | '\t' | '>')) && src[r.end..self.drawn_end(z).max(r.end)].trim().is_empty();
        if !alone {
            self.content(&(r.start + k..r.end - k), style);
            for n in a..z {
                self.soft[n] = !self.hard[n];
            }
            return false;
        }
        // (what a list or a quote it is in puts before each line is not
        // its: as far in as its dollars are, and no further)
        let col = before.len();
        let i = self.doc.codes.len() as u32;
        let mut lines = (a, z + 1);
        for n in a..=z {
            let from = if n == a { r.start + k } else { self.inset(n, col, quote) };
            let to = if n == z { r.end - k } else { self.drawn_end(n) };
            let ends = (n == a || n == z) && src[from.min(to)..to].trim().is_empty();
            let l = &mut self.doc.lines[n];
            l.spans.clear();
            l.block = if ends { Block::Hidden } else { Block::Code(i) };
            match (ends, n == a) {
                (true, true) => lines.0 = a + 1,
                (true, false) => lines.1 = z,
                _ => self.content(&(from.min(to)..to), Style::default()),
            }
        }
        let lines = (lines.0, lines.1.max(lines.0));
        let wide = |n: usize| self.text(n).chars().map(|c| if c == '\t' { 4 } else { 1 }).sum::<usize>();
        let cols = (lines.0..lines.1).map(wide).max().unwrap_or(0);
        let first = if lines.0 < lines.1 { wide(lines.0) } else { 0 };
        self.doc.codes.push(Code { lines, cols, first, lang: String::new() });
        true
    }

    /// Where line `n`'s own text starts, in a block set in to column
    /// `col` and `quote` quotes deep: after each quote's `>` and the
    /// space after it, and the indent up to that column.
    fn inset(&self, n: usize, col: usize, quote: u8) -> usize {
        let t = self.text(n).as_bytes();
        let mut i = 0;
        for _ in 0..quote {
            let j = i + t[i..].iter().take_while(|c| **c == b' ').count();
            if t.get(j) != Some(&b'>') {
                break;
            }
            i = j + 1 + usize::from(t.get(j + 1) == Some(&b' '));
        }
        while i < col && matches!(t.get(i), Some(b' ' | b'\t')) {
            i += 1;
        }
        self.raw[n].b0 + i
    }

    /// Where an inline link's destination is in its source `r`:
    /// `[label](dest "title")`, `dest` perhaps in angle brackets.
    fn dest(&self, r: &Range<usize>) -> Option<(usize, usize)> {
        let s = &self.src[r.clone()];
        if !s.ends_with(')') {
            return None;
        }
        let mut a = s.rfind("](")? + 2;
        let z = s.len() - 1;
        a += s[a..z].len() - s[a..z].trim_start().len();
        let inner = &s[a..z];
        let (a, z) = if inner.starts_with('<') {
            (a + 1, a + inner.find('>')?)
        } else {
            (a, a + inner.find(char::is_whitespace).unwrap_or(inner.len()))
        };
        (a < z).then(|| (self.rune_at(r.start + a), self.rune_at(r.start + z)))
    }

    /// Lines `a..b`, between two fences, read as markdown.
    fn markdown(&mut self, a: usize, b: usize) {
        let base = self.raw[a].b0;
        let src = self.src;
        let text = &src[base..self.raw[b - 1].b1];
        if text.trim().is_empty() {
            return;
        }
        let opts = apex_html::markdown::options();
        let (mut strong, mut emph, mut strike) = (0u32, 0u32, 0u32);
        let mut links: Vec<u32> = Vec::new();
        let mut quote = 0u8;
        let mut lists: Vec<Option<u64>> = Vec::new();
        // the code block being read: which, its first and last lines,
        // and its fence
        let mut code: Option<(u32, usize, usize, Option<(char, usize)>)> = None;
        // its source, when it is a fenced block of `mermaid`: as the
        // markdown has it, a list's indent and a quote's `>` taken off
        let mut diagram: Option<String> = None;
        // the block of HTML being read: all of it as the markdown has
        // it, where each part of that is in the source, its lines, and
        // whether it is the source's own text (it always is)
        let mut block: Option<(String, Vec<Seg>, (usize, usize), bool)> = None;
        let mut h = Html::default();
        let mut heading: Option<(usize, usize, u8, Option<String>)> = None;
        // the cell being read: its line, the spans the line had before
        // it, and where it starts
        let mut cell: Option<(usize, usize, usize)> = None;
        for (ev, r) in Parser::new_ext(text, opts).into_offset_iter() {
            let r = r.start + base..r.end + base;
            let style = |code: bool| Style { strong: strong + h.strong > 0, emph: emph + h.emph > 0, strike: strike > 0, code: code || h.code > 0, space: false, link: links.first().or(h.links.first()).copied() };
            if let (Event::Text(t), Some(d)) = (&ev, diagram.as_mut()) {
                d.push_str(t);
            }
            match ev {
                Event::Start(tag) => match tag {
                    Tag::Heading { level, id, .. } => {
                        self.touch(&r);
                        let (a, z) = self.lines_of(&r);
                        let level = level as u8;
                        for l in &mut self.doc.lines[a..=z] {
                            l.block = Block::Heading(level);
                        }
                        heading = Some((a, z, level, id.map(|i| i.to_string())));
                    }
                    Tag::BlockQuote(_) => {
                        self.touch(&r);
                        quote = quote.saturating_add(1);
                        let (a, z) = self.lines_of(&r);
                        for l in &mut self.doc.lines[a..=z] {
                            l.quote = l.quote.max(quote);
                        }
                    }
                    Tag::CodeBlock(kind) => {
                        self.touch(&r);
                        let (a, z) = self.lines_of(&r);
                        let i = self.doc.codes.len() as u32;
                        self.doc.codes.push(Code { lines: (a, z + 1), cols: 0, first: 0, lang: String::new() });
                        for l in &mut self.doc.lines[a..=z] {
                            l.block = Block::Code(i);
                        }
                        let fence = match kind {
                            CodeBlockKind::Fenced(info) => {
                                // (what the user wrote is shown as written:
                                // a prompt's is code)
                                let word = info.split_whitespace().next().unwrap_or("");
                                if word == "mermaid" && !matches!(self.doc.lines[a].container, Container::Prompt(_)) {
                                    diagram = Some(String::new());
                                }
                                self.doc.codes[i as usize].lang = word.to_string();
                                self.doc.lines[a].block = Block::Hidden;
                                let c = src[r.start..].chars().next().unwrap_or('`');
                                Some((c, src[r.start..].chars().take_while(|x| *x == c).count()))
                            }
                            CodeBlockKind::Indented => None,
                        };
                        code = Some((i, a, z, fence));
                    }
                    Tag::List(first) => lists.push(first),
                    Tag::Item => {
                        self.touch(&r);
                        let (a, z) = self.lines_of(&r);
                        let depth = lists.len().min(255) as u8;
                        for l in &mut self.doc.lines[a..=z] {
                            l.list = l.list.max(depth);
                        }
                        self.doc.lines[a].marker = Some(match lists.last_mut() {
                            Some(Some(k)) => {
                                *k += 1;
                                Marker::Number(*k - 1)
                            }
                            _ => Marker::Bullet,
                        });
                    }
                    Tag::Table(align) => {
                        self.touch(&r);
                        let (a, z) = self.lines_of(&r);
                        let table = self.doc.tables.len() as u32;
                        let align = align.iter().map(|a| match a {
                            pulldown_cmark::Alignment::Center => Align::Center,
                            pulldown_cmark::Alignment::Right => Align::Right,
                            _ => Align::Left,
                        });
                        self.doc.tables.push(Table { lines: (a, z + 1), cols: 0, align: align.collect() });
                        for (i, l) in self.doc.lines[a..=z].iter_mut().enumerate() {
                            l.block = if i == 1 { Block::Hidden } else { Block::Row { table, head: i == 0, cells: Vec::new() } };
                        }
                    }
                    Tag::TableCell => {
                        let n = self.line_of(r.start);
                        cell = Some((n, self.doc.lines[n].spans.len(), self.rune(n, r.start)));
                    }
                    Tag::Emphasis => emph += 1,
                    Tag::Strong => strong += 1,
                    Tag::Strikethrough => strike += 1,
                    Tag::Link { link_type, ref dest_url, .. } | Tag::Image { link_type, ref dest_url, .. } => {
                        // an image: alone on its line it is a figure
                        if matches!(tag, Tag::Image { .. }) {
                            h.images += 1;
                            h.imgs.push(Img { line: self.line_of(r.start), path: dest_url.to_string(), width: None, height: None });
                        }
                        let whole = (self.rune_at(r.start), self.rune_at(r.end));
                        let dest = match link_type {
                            LinkType::Inline => self.dest(&r),
                            LinkType::Autolink | LinkType::Email => Some((whole.0 + 1, whole.1.saturating_sub(1).max(whole.0 + 1))),
                            _ => None,
                        };
                        // (mail's address is written without its scheme)
                        let to = if link_type == LinkType::Email && !dest_url.contains(':') { format!("mailto:{dest_url}") } else { dest_url.to_string() };
                        links.push(self.doc.links.len() as u32);
                        // (no label yet: an empty one, at its start)
                        self.doc.links.push(Link { whole, label: (whole.1, whole.0), dest: dest.unwrap_or((0, 0)), to });
                    }
                    Tag::Paragraph => {
                        self.touch(&r);
                        h.alone();
                    }
                    Tag::HtmlBlock => {
                        self.touch(&r);
                        h.alone();
                        block = Some((String::new(), Vec::new(), self.lines_of(&r), true));
                    }
                    // a footnote's definition: its lines under its label,
                    // `[^label]:` markup; and a place to go to by name
                    Tag::FootnoteDefinition(label) => {
                        self.touch(&r);
                        let (a, z) = self.lines_of(&r);
                        let i = self.doc.notes.len() as u32;
                        self.doc.notes.push(Note { line: a, label: label.to_string() });
                        for l in &mut self.doc.lines[a..=z] {
                            l.note = Some(i);
                        }
                        self.doc.lines[a].marker = Some(Marker::Note(i));
                        let at = self.doc.lines[a].start;
                        self.doc.headings.push(Heading { line: a, level: 0, title: (at, at), name: Some(note_name(&label)) });
                    }
                    Tag::MetadataBlock(_) => self.touch(&r),
                    _ => {}
                },
                Event::End(tag) => match tag {
                    TagEnd::Heading(_) => {
                        if let Some((a, z, level, mut name)) = heading.take() {
                            // braces at its end that the reading took for
                            // its attributes and that name nothing
                            // (`/users/{id}`, `main() {}`): its text
                            let braces = apex_html::markdown::heading_braces(&src[r.clone()]).map(|b| r.start + b.start..r.start + b.end);
                            if let Some(b) = braces.filter(|b| !apex_html::markdown::names(&src[b.clone()])) {
                                let n = self.line_of(b.start);
                                let from = self.rune(n, b.start);
                                if self.doc.lines[n].spans.last().is_none_or(|s| s.end <= from) {
                                    self.content(&b, Style::default());
                                    name = None;
                                }
                            }
                            // a setext heading's underline
                            for l in &mut self.doc.lines[a + 1..=z] {
                                if l.spans.is_empty() {
                                    l.block = Block::Hidden;
                                }
                            }
                            let spans = self.doc.lines[a..=z].iter().flat_map(|l| l.spans.iter());
                            let title = spans.fold(None, |t: Option<(usize, usize)>, s| Some(t.map_or((s.start, s.end), |t| (t.0, s.end)))).unwrap_or((self.doc.lines[a].start, self.doc.lines[a].start));
                            self.doc.headings.push(Heading { line: a, level, title, name });
                        }
                    }
                    TagEnd::BlockQuote(_) => quote = quote.saturating_sub(1),
                    TagEnd::CodeBlock => {
                        if let Some((i, a, z, fence)) = code.take() {
                            let mut lines = (a, z + 1);
                            if let Some(f) = fence {
                                lines.0 = a + 1;
                                if z > a && closes(self.text(z), f) && self.doc.lines[z].spans.is_empty() {
                                    self.doc.lines[z].block = Block::Hidden;
                                    lines.1 = z;
                                }
                            }
                            // a diagram, if it reads as one: its opening fence's line
                            // is the diagram, and nothing else of it is drawn.
                            // (No block is in a code block: it is the last.)
                            let last = i as usize + 1 == self.doc.codes.len();
                            if diagram.take().filter(|_| last).is_some_and(|d| (self.reads)(&d.replace('\r', ""))) {
                                self.doc.codes.pop();
                                for l in &mut self.doc.lines[a..=z] {
                                    l.block = Block::Hidden;
                                    l.spans.clear();
                                }
                                self.doc.lines[a].block = Block::Figure(self.doc.figures.len() as u32);
                                self.doc.figures.push(Figure { line: a, lines: (a, z + 1), what: What::Diagram(None) });
                                continue;
                            }
                            let wide = |n: usize| self.text(n).chars().map(|c| if c == '\t' { 4 } else { 1 }).sum::<usize>();
                            let cols = (lines.0..lines.1).map(wide).max().unwrap_or(0);
                            let first = if lines.0 < lines.1 { wide(lines.0) } else { 0 };
                            let lang = std::mem::take(&mut self.doc.codes[i as usize].lang);
                            self.doc.codes[i as usize] = Code { lines: (lines.0, lines.1.max(lines.0)), cols, first, lang };
                        }
                    }
                    TagEnd::List(_) => {
                        lists.pop();
                    }
                    TagEnd::TableCell => {
                        if let Some((n, k, at)) = cell.take() {
                            let l = &mut self.doc.lines[n];
                            let range = match (l.spans.get(k), l.spans.last()) {
                                (Some(a), Some(z)) => (a.start, z.end),
                                _ => (at, at),
                            };
                            if let Block::Row { table, cells, .. } = &mut l.block {
                                // (in order and apart, as its spans are)
                                let from = cells.last().map_or(l.start, |c: &(usize, usize)| c.1);
                                cells.push((range.0.max(from), range.1.max(from)));
                                let t = &mut self.doc.tables[*table as usize];
                                t.cols = t.cols.max(cells.len());
                            }
                        }
                    }
                    TagEnd::Emphasis => emph = emph.saturating_sub(1),
                    TagEnd::Strong => strong = strong.saturating_sub(1),
                    TagEnd::Strikethrough => strike = strike.saturating_sub(1),
                    TagEnd::Paragraph => {
                        self.figures(&mut h);
                        h.inline();
                    }
                    // a block of HTML: what it says, where it is of the
                    // table (`apex_html`), and the text it is where not
                    TagEnd::HtmlBlock => {
                        if let Some((text, segs, (a, z), own)) = block.take() {
                            match apex_html::pieces(&text).filter(|_| own) {
                                Some(pieces) => {
                                    self.html(&pieces, &segs, &mut h);
                                    self.figures(&mut h);
                                    // a line of it with nothing but tags
                                    for l in &mut self.doc.lines[a..=z] {
                                        if l.block == Block::Paragraph && l.spans.is_empty() {
                                            l.block = Block::Hidden;
                                        }
                                    }
                                }
                                None => {
                                    for s in &segs {
                                        self.content(&(s.src..s.src + s.len), Style::default());
                                    }
                                }
                            }
                        }
                        h.inline();
                    }
                    TagEnd::Link | TagEnd::Image => {
                        if matches!(tag, TagEnd::Image) {
                            h.images = h.images.saturating_sub(1);
                        }
                        if let Some(i) = links.pop() {
                            self.close_link(i);
                        }
                    }
                    _ => {}
                },
                // a block of HTML: kept, to be read whole when it ends (a
                // tag may run over its lines)
                Event::Html(ref t) | Event::InlineHtml(ref t) | Event::Text(ref t) if block.is_some() => {
                    if let Some((text, segs, _, own)) = block.as_mut() {
                        *own &= src.get(r.clone()) == Some(&**t);
                        segs.push(Seg { at: text.len(), src: r.start, len: t.len() });
                        text.push_str(t);
                    }
                }
                // HTML in a line: a tag of the table is what it says, and
                // any other the text it is
                Event::InlineHtml(ref t) if src.get(r.clone()) == Some(&**t) && apex_html::drawn(t) => {
                    let pieces = apex_html::pieces(t).unwrap_or_default();
                    self.html(&pieces, &[Seg { at: 0, src: r.start, len: t.len() }], &mut h);
                }
                // mathematics: its TeX, as code is drawn; a displayed
                // one with its lines to itself a block of it
                Event::InlineMath(_) | Event::DisplayMath(_) => {
                    let display = src[r.clone()].starts_with("$$");
                    let may = display && code.is_none() && cell.is_none() && heading.is_none();
                    if !self.math(&r, display, may, quote, style(true)) {
                        let k = if display { 2 } else { 1 };
                        let inner = (r.start + k).min(r.end)..r.end.saturating_sub(k).max(r.start);
                        self.label(&links, &inner);
                        self.label(&h.links, &inner);
                        h.texty.push(self.line_of(r.start));
                    }
                }
                // a footnote's reference, `[^label]`: its label in its
                // brackets, a link to its definition (`note_name`); the
                // `^` is markup
                Event::FootnoteReference(ref label) if src[r.clone()].starts_with("[^") && src[r.clone()].ends_with(']') && r.len() > 3 => {
                    let whole = (self.rune_at(r.start), self.rune_at(r.end));
                    let inner = (whole.0 + 2, whole.1 - 1);
                    let i = self.doc.links.len() as u32;
                    self.doc.links.push(Link { whole, label: inner, dest: inner, to: format!("#{}", note_name(label)) });
                    let st = Style { link: Some(i), ..style(false) };
                    self.content(&(r.start..r.start + 1), st);
                    self.content(&(r.start + 2..r.end), st);
                    h.texty.push(self.line_of(r.start));
                }
                Event::Text(_) | Event::Html(_) | Event::InlineHtml(_) | Event::FootnoteReference(_) => {
                    let st = if code.is_some() { Style::default() } else { style(false) };
                    self.content(&r, st);
                    self.label(&links, &r);
                    self.label(&h.links, &r);
                    // (an image's description is the image, not words by it)
                    if h.images == 0 && !src[r.clone()].trim().is_empty() {
                        h.texty.push(self.line_of(r.start));
                    }
                }
                Event::Code(_) => {
                    h.texty.push(self.line_of(r.start));
                    // its backticks are markup
                    let s = &src[r.clone()];
                    let n = s.len() - s.trim_start_matches('`').len();
                    let inner = if 2 * n < s.len() { r.start + n..r.end - n } else { r.clone() };
                    self.content(&inner, style(true));
                    self.label(&links, &inner);
                    self.label(&h.links, &inner);
                }
                Event::TaskListMarker(done) => {
                    let n = self.line_of(r.start);
                    self.doc.lines[n].marker = Some(Marker::Task(done));
                }
                Event::Rule => {
                    self.touch(&r);
                    let n = self.line_of(r.start);
                    self.doc.lines[n].block = Block::Rule;
                }
                // a newline in a paragraph is a space: its line runs on
                // into the next (a heading is not flowed)
                // (but after a `<br>`, which ends its line)
                Event::SoftBreak => {
                    let n = self.line_of(r.start);
                    if heading.is_none() && !self.hard[n] {
                        self.soft[n] = true;
                    }
                }
                // a hard break ends the line; its spaces or backslash
                // are markup, in no text
                Event::HardBreak => {}
            }
        }
        // what was opened and never closed runs to the end
        let end = self.raw[b - 1].b1;
        while !h.details.is_empty() || !h.blocks.is_empty() {
            self.html(&[apex_html::Piece::Close { tag: if h.details.is_empty() { apex_html::Tag::P } else { apex_html::Tag::Details }, at: 0..0 }], &[Seg { at: 0, src: end, len: 0 }], &mut h);
        }
    }

    /// Pieces of HTML of the table (`apex_html::pieces`), `segs` saying
    /// where they are in the source: their text drawn, in the styles the
    /// tags round it say; the tags themselves markup, and what each
    /// says done -- a link, an image, a line's end, what is centred, a
    /// fold.
    fn html(&mut self, pieces: &[apex_html::Piece], segs: &[Seg], h: &mut Html) {
        use apex_html::{Piece, Tag};
        // a range of what was read, as the source's: a part a line
        let parts = |at: &Range<usize>| -> Vec<Range<usize>> { segs.iter().filter(|s| s.at < at.end && at.start < s.at + s.len).map(|s| s.src + at.start.max(s.at) - s.at..s.src + at.end.min(s.at + s.len) - s.at).collect() };
        let one = |at: &Range<usize>| -> Range<usize> {
            let p = parts(at);
            match (p.first(), p.last()) {
                (Some(a), Some(z)) => a.start..z.end,
                _ => segs.last().map_or(0..0, |s| s.src + s.len..s.src + s.len),
            }
        };
        let src = self.src;
        for p in pieces {
            let at = one(&p.at());
            let n = self.line_of(at.start);
            if !matches!(p, Piece::Text { .. }) && !at.is_empty() {
                let (a, z) = self.lines_of(&at);
                h.tagged.extend(a..=z);
            }
            match p {
                Piece::Comment { .. } => {}
                // its words, a line's without the room round them
                Piece::Text { at } => {
                    for r in parts(at) {
                        let (a, z) = self.lines_of(&r);
                        for k in a..=z {
                            let (s, e) = (r.start.max(self.raw[k].b0), r.end.min(self.drawn_end(k)));
                            if s >= e {
                                continue;
                            }
                            // (the room before a line's first words and
                            // after its last is how it was written, not it)
                            let t = &src[s..e];
                            let s = if self.doc.lines[k].spans.is_empty() { s + t.len() - t.trim_start().len() } else { s };
                            let e = if src[e..self.drawn_end(k)].trim().is_empty() { s + src[s..e].trim_end().len() } else { e };
                            let r = s..e;
                            if r.is_empty() || (src[r.clone()].trim().is_empty() && self.doc.lines[k].spans.is_empty()) {
                                continue;
                            }
                            let link = h.links.first().copied();
                            self.content(&r, Style { strong: h.strong > 0, emph: h.emph > 0, code: h.code > 0, link, ..Style::default() });
                            self.label(&h.links, &r);
                            if !src[r.clone()].trim().is_empty() {
                                h.texty.push(k);
                            }
                            if let Some(f) = h.summary {
                                let (a, z) = (self.rune(k, r.start), self.rune(k, r.end));
                                let fold = &mut self.doc.folds[f as usize];
                                if fold.line == k {
                                    fold.summary = if fold.summary.0 < fold.summary.1 { (fold.summary.0.min(a), fold.summary.1.max(z)) } else { (a, z) };
                                }
                            }
                        }
                    }
                }
                Piece::Open { tag, attrs, .. } => match tag {
                    Tag::B | Tag::Strong => h.strong += 1,
                    Tag::I | Tag::Em => h.emph += 1,
                    Tag::Code | Tag::Kbd => h.code += 1,
                    // (smaller: a line is shaped at one size, and these
                    // are the text's)
                    Tag::Sub | Tag::Sup => {}
                    Tag::A => {
                        let whole = (self.rune_at(at.start), self.rune_at(at.end));
                        let href = attrs.href.as_ref().map(one);
                        let to = href.as_ref().map_or(String::new(), |d| src[d.clone()].trim().to_string());
                        let dest = href.map_or((0, 0), |d| (self.rune_at(d.start), self.rune_at(d.end)));
                        h.links.push(self.doc.links.len() as u32);
                        self.doc.links.push(Link { whole, label: (whole.1, whole.0), dest, to });
                    }
                    // an image: its description, a link to it (its source
                    // where it has none) -- and alone on its line, a figure
                    Tag::Img => {
                        let Some(from) = attrs.src.as_ref().map(one).filter(|r| !r.is_empty()) else { continue };
                        let said = attrs.alt.as_ref().map(one).filter(|r| !src[r.clone()].trim().is_empty()).unwrap_or(from.clone());
                        let runes = |b: &mut Self, r: &Range<usize>| (b.rune_at(r.start), b.rune_at(r.end));
                        let (whole, label, dest) = (runes(self, &at), runes(self, &said), runes(self, &from));
                        let i = self.doc.links.len() as u32;
                        self.doc.links.push(Link { whole, label, dest, to: src[from.clone()].trim().to_string() });
                        self.content(&said, Style { link: Some(i), ..Style::default() });
                        // (in a link, it is that link's label too)
                        self.label(&h.links, &said);
                        h.imgs.push(Img { line: self.line_of(said.start), path: src[from].to_string(), width: attrs.width, height: attrs.height });
                    }
                    // a line's end: the line's own, or -- words after it
                    // on its line, which is one line whatever is in it --
                    // a space
                    Tag::Br => {
                        if src[at.end..self.drawn_end(n).max(at.end)].trim().is_empty() {
                            self.hard[n] = true;
                        } else {
                            self.content(&(at.start..at.start + 1), Style { space: true, ..Style::default() });
                        }
                    }
                    Tag::P | Tag::Div => {
                        h.blocks.push(attrs.center);
                        if attrs.center && h.center.is_none() {
                            h.center = Some((n, h.blocks.len()));
                        }
                    }
                    // a fold, where one may be: not in a fold, nor in a
                    // prompt (containers do not nest)
                    Tag::Details => {
                        let l = &self.doc.lines[n];
                        let may = l.fold.is_none() && !matches!(l.container, Container::Prompt(_) | Container::List(_)) && l.block == Block::Paragraph && h.details.iter().all(Option::is_none);
                        h.details.push(may.then(|| {
                            let f = self.doc.folds.len() as u32;
                            self.doc.folds.push(Fold { line: n, summary: (self.doc.lines[n].end, self.doc.lines[n].end), body: (n + 1, self.raw.len()) });
                            self.doc.lines[n].block = Block::Summary(f);
                            f
                        }));
                    }
                    // its summary: the line it is on is the fold's, when
                    // nothing of the fold has come before it
                    Tag::Summary => {
                        let Some(&Some(f)) = h.details.last() else { continue };
                        let fold = &mut self.doc.folds[f as usize];
                        let first = fold.summary.0 >= fold.summary.1 && (fold.line..n).all(|k| self.doc.lines[k].spans.is_empty());
                        if first && self.doc.lines[n].block == Block::Paragraph && self.doc.lines[n].spans.is_empty() {
                            self.doc.lines[fold.line].block = Block::Hidden;
                            (fold.line, fold.body.0) = (n, n + 1);
                            fold.summary = (self.doc.lines[n].end, self.doc.lines[n].end);
                            self.doc.lines[n].block = Block::Summary(f);
                        }
                        if fold.line == n {
                            h.summary = Some(f);
                        }
                    }
                },
                Piece::Close { tag, .. } => match tag {
                    Tag::B | Tag::Strong => h.strong = h.strong.saturating_sub(1),
                    Tag::I | Tag::Em => h.emph = h.emph.saturating_sub(1),
                    Tag::Code | Tag::Kbd => h.code = h.code.saturating_sub(1),
                    // (all of it is the link, to its end)
                    Tag::A => {
                        if let Some(i) = h.links.pop() {
                            if !at.is_empty() {
                                self.doc.links[i as usize].whole.1 = self.rune_at(at.end);
                            }
                            self.close_link(i);
                        }
                    }
                    // what was centred: every line from where it was said
                    Tag::P | Tag::Div => {
                        h.blocks.pop();
                        if let Some((from, _)) = h.center.filter(|c| h.blocks.len() < c.1) {
                            let to = n.min(self.raw.len() - 1);
                            for l in &mut self.doc.lines[from.min(to)..=to] {
                                l.center = true;
                            }
                            h.center = None;
                        }
                    }
                    // the fold's end: its lines are those up to here
                    Tag::Details => {
                        if let Some(Some(f)) = h.details.pop() {
                            let fold = &mut self.doc.folds[f as usize];
                            fold.body.1 = if at.is_empty() { self.raw.len().min(n + 1) } else { n }.max(fold.body.0);
                            let (a, z) = fold.body;
                            for l in &mut self.doc.lines[a..z] {
                                if l.fold.is_none() {
                                    l.fold = Some(f);
                                }
                            }
                        }
                    }
                    Tag::Summary => h.summary = None,
                    _ => {}
                },
            }
        }
    }

    /// A link's end: with no label, an empty one at its start; with no
    /// destination, its label.
    fn close_link(&mut self, i: u32) {
        let l = &mut self.doc.links[i as usize];
        if l.label.0 > l.label.1 {
            l.label = (l.whole.0, l.whole.0);
        }
        if l.dest == (0, 0) {
            l.dest = l.label;
        }
    }

    /// The images of what was just read (a paragraph, a block of HTML)
    /// that are figures: each alone on its line, with no words by it and
    /// no other image, and a file of the host (`apex_html::host_path`:
    /// one anywhere else is never read, and stays its description).
    fn figures(&mut self, h: &mut Html) {
        for (k, i) in h.imgs.iter().enumerate() {
            let alone = !h.texty.contains(&i.line) && !h.imgs.iter().enumerate().any(|(j, o)| j != k && o.line == i.line);
            let l = &self.doc.lines[i.line];
            if !alone || l.block != Block::Paragraph || matches!(l.container, Container::Prompt(_) | Container::List(_)) {
                continue;
            }
            let Some(path) = apex_html::host_path(&i.path) else { continue };
            self.doc.lines[i.line].block = Block::Figure(self.doc.figures.len() as u32);
            self.doc.figures.push(Figure { line: i.line, lines: (i.line, i.line + 1), what: What::Image { path: path.to_string(), width: i.width, height: i.height } });
        }
        // a line with nothing on it but tags is not drawn
        for &n in &h.tagged {
            let l = &mut self.doc.lines[n];
            if l.block == Block::Paragraph && l.spans.is_empty() {
                l.block = Block::Hidden;
            }
        }
        h.alone();
    }

    /// Bytes `r`, drawn, are in the links being read: their labels reach
    /// over them.
    fn label(&mut self, links: &[u32], r: &Range<usize>) {
        if links.is_empty() || r.start >= r.end {
            return;
        }
        let (a, z) = (self.rune_at(r.start), self.rune_at(r.end));
        for &i in links {
            let l = &mut self.doc.links[i as usize];
            l.label = (l.label.0.min(a), l.label.1.max(z));
        }
    }
}

impl Doc {
    /// The document `src` is, its diagrams read (`apex_mermaid::parse`).
    pub fn parse(src: &str) -> Doc {
        let read = RefCell::new(Vec::new());
        let mut doc = Doc::parse_by(src, &|d| apex_mermaid::parse(d).map(|d| read.borrow_mut().push(d)).is_ok());
        // (those that read, in the order they were asked: the diagrams')
        let diagrams = doc.figures.iter_mut().filter_map(|f| match &mut f.what {
            What::Diagram(d) => Some(d),
            What::Image { .. } => None,
        });
        for (d, r) in diagrams.zip(read.into_inner()) {
            *d = Some(r);
        }
        doc
    }

    /// The document `src` is, `reads` saying of a `mermaid` block's source
    /// whether it reads as a diagram -- which is then a diagram, and
    /// otherwise the code block it is written as.
    pub fn parse_by(src: &str, reads: &dyn Fn(&str) -> bool) -> Doc {
        let raw = split(src);
        let lines: Vec<Line> = raw.iter().enumerate().map(|(n, l)| Line { start: l.r0, end: l.r1, block: Block::Paragraph, quote: 0, list: 0, marker: None, container: Container::None, fold: None, note: None, center: false, spans: Vec::new(), owner: n, last: n }).collect();
        let mut b = Build { src, ascii: src.is_ascii(), touched: vec![false; raw.len()], soft: vec![false; raw.len()], hard: vec![false; raw.len()], raw, reads, doc: Doc { lines, ..Doc::default() } };
        // front matter: the file's first lines, between a line of `---`
        // or `+++` and its like. Never markdown's to read -- it would
        // make a rule of the first and a heading of what is over the
        // last -- and drawn as the text it is, the two lines not
        let matter = b.raw.partition_point(|l| l.b0 < apex_html::markdown::front_matter_len(src));
        for n in 0..matter {
            b.touched[n] = true;
            if n == 0 || n + 1 == matter {
                b.doc.lines[n].block = Block::Hidden;
            } else if b.text(n).trim().is_empty() {
                b.doc.lines[n].block = Block::Blank;
            } else {
                b.doc.lines[n].block = Block::Matter;
                let r = b.raw[n].b0..b.drawn_end(n);
                b.content(&r, Style::default());
            }
        }
        // the containers' fences, and the pieces between them
        let mut pieces: Vec<(usize, usize)> = Vec::new();
        let mut from = matter;
        let mut container = Container::None;
        let mut fold: Option<u32> = None;
        // (a line of colons in a code block is code)
        let mut fenced: Option<(char, usize)> = None;
        for n in matter..b.raw.len() {
            // a fence: the colons themselves after any indent (a line of
            // text that would look like one has a zero-width space before
            // its colons, and is text)
            let full: &str = src[b.raw[n].b0..b.raw[n].b1].trim_end_matches('\r');
            let t = full.trim_start_matches([' ', '\t']);
            let word = t.strip_prefix(":::").map(|w| w.trim_end());
            let name = word.map(|w| w.split_whitespace().next().unwrap_or(""));
            let in_list = matches!(container, Container::List(_));
            let opens = match (fenced, name) {
                (Some(_), _) | (None, None) => None,
                (None, Some("")) if word == Some("") && (fold.is_some() || container != Container::None) => Some(0),
                // (a list's lines are its entries, whatever they say)
                _ if in_list => None,
                (None, Some("list")) if fold.is_none() && container == Container::None && word == Some("list") => Some(4),
                (None, Some("fold")) if fold.is_none() && !matches!(container, Container::Prompt(_)) => Some(1),
                (None, Some("prompt")) if fold.is_none() && container == Container::None && word == Some("prompt") => Some(2),
                (None, Some("aside")) if fold.is_none() && container == Container::None && word == Some("aside") => Some(3),
                _ => None,
            };
            let Some(what) = opens else {
                b.doc.lines[n].container = container;
                if in_list {
                    b.entry(n);
                    continue;
                }
                match fenced {
                    Some(f) if closes(t, f) => fenced = None,
                    Some(_) => {}
                    None => fenced = code_fence(t),
                }
                b.doc.lines[n].container = container;
                b.doc.lines[n].fold = fold;
                continue;
            };
            // (a list's lines are not markdown's to read)
            if from < n && !in_list {
                pieces.push((from, n));
            }
            from = n + 1;
            b.doc.lines[n].block = Block::Hidden;
            b.doc.lines[n].container = container;
            match what {
                0 => match fold.take() {
                    Some(f) => b.doc.folds[f as usize].body.1 = n,
                    None => {
                        match container {
                            Container::Prompt(p) => b.doc.prompts[p as usize].1 = n,
                            Container::List(i) => b.doc.lists[i as usize].lines.1 = n,
                            _ => {}
                        }
                        container = Container::None;
                    }
                },
                1 => {
                    // its summary: the rest of the line
                    let rest = &t[3 + "fold".len()..];
                    let end = b.raw[n].b0 + full.trim_end().len();
                    let at = b.raw[n].b0 + full.len() - rest.trim_start().len();
                    let summary = (b.rune(n, at.min(end)), b.rune(n, end));
                    let f = b.doc.folds.len() as u32;
                    b.doc.folds.push(Fold { line: n, summary, body: (n + 1, b.raw.len()) });
                    let l = &mut b.doc.lines[n];
                    l.block = Block::Summary(f);
                    if summary.0 < summary.1 {
                        l.spans.push(Span { start: summary.0, end: summary.1, style: Style::default() });
                    }
                    fold = Some(f);
                }
                2 => {
                    container = Container::Prompt(b.doc.prompts.len() as u32);
                    b.doc.prompts.push((n + 1, b.raw.len()));
                }
                3 => container = Container::Aside,
                _ => {
                    container = Container::List(b.doc.lists.len() as u32);
                    b.doc.lists.push(List { lines: (n + 1, b.raw.len()), levels: false });
                }
            }
        }
        if from < b.raw.len() && !matches!(container, Container::List(_)) {
            pieces.push((from, b.raw.len()));
        }
        for i in 0..b.doc.lists.len() {
            let (a, z) = b.doc.lists[i].lines;
            let mut depths = b.doc.lines[a..z].iter().filter_map(|l| match l.block {
                Block::Entry { depth, .. } => Some(depth),
                _ => None,
            });
            let first = depths.next();
            b.doc.lists[i].levels = depths.any(|d| Some(d) != first);
        }
        for (a, z) in pieces {
            b.markdown(a, z);
        }
        // what no block has: a blank line, or text the markdown made
        // nothing of (a link's definition), drawn as it is
        for n in 0..b.raw.len() {
            let l = &b.doc.lines[n];
            if l.block != Block::Paragraph || !l.spans.is_empty() {
                continue;
            }
            let blank = b.text(n).trim().is_empty();
            if blank || (b.touched[n] && l.marker.is_none()) {
                b.doc.lines[n].block = Block::Blank;
            } else if !b.touched[n] {
                let r = b.raw[n].b0..b.drawn_end(n);
                b.content(&r, Style::default());
            }
        }
        // the logical lines: a line that ends in a soft break and the one
        // after it, both running text of one piece
        for n in 1..b.raw.len() {
            let (p, l) = (&b.doc.lines[n - 1], &b.doc.lines[n]);
            if b.soft[n - 1] && p.block == Block::Paragraph && l.block == Block::Paragraph && l.marker.is_none() && (p.container, p.fold) == (l.container, l.fold) {
                let o = p.owner;
                b.doc.lines[n].owner = o;
                b.doc.lines[o].last = n;
            }
        }
        b.doc
    }

    /// The first source line of the logical line source line `n` is of:
    /// the line that is drawn, its continuations flowed into it.
    pub fn owner(&self, n: usize) -> usize {
        self.lines.get(n).map_or(n, |l| l.owner)
    }

    /// Is line `n` a continuation: drawn in the line before it.
    pub fn flowed(&self, n: usize) -> bool {
        self.owner(n) != n
    }

    /// The line rune `off` is on.
    pub fn line_at(&self, off: usize) -> usize {
        self.lines.partition_point(|l| l.start <= off).saturating_sub(1)
    }

    /// Where the link at `off` goes: its destination's runes in the
    /// source. The outermost, of an image in a link.
    pub fn link_at(&self, off: usize) -> Option<(usize, usize)> {
        let i = self.links.partition_point(|l| l.whole.0 <= off);
        self.links[i.saturating_sub(4)..i].iter().find(|l| off < l.whole.1).map(|l| l.dest)
    }

    /// What is drawn for a range taken at a click: a link's destination
    /// is not, and its label is -- the pill under ⌘, B3's sweep.
    pub fn shown(&self, r: (usize, usize)) -> (usize, usize) {
        let i = self.links.partition_point(|l| l.whole.0 <= r.0);
        self.links[i.saturating_sub(4)..i].iter().find(|l| l.dest == r && l.label.0 < l.label.1).map_or(r, |l| l.label)
    }

    /// The runes drawn together about `off`, with no markup among them:
    /// what a click's word is kept to. None where nothing is drawn.
    pub fn drawn_about(&self, off: usize) -> Option<(usize, usize)> {
        let l = self.lines.get(self.line_at(off))?;
        let i = l.spans.iter().position(|s| s.start <= off && off <= s.end)?;
        let (mut a, mut z) = (i, i);
        while a > 0 && l.spans[a - 1].end == l.spans[a].start {
            a -= 1;
        }
        while z + 1 < l.spans.len() && l.spans[z + 1].start == l.spans[z].end {
            z += 1;
        }
        Some((l.spans[a].start, l.spans[z].end))
    }

    /// Is a backslash an escape on the line `off` is on: not where the
    /// line is drawn as it is written.
    pub fn escapes_at(&self, off: usize) -> bool {
        self.lines.get(self.line_at(off)).is_some_and(|l| !matches!(l.block, Block::Code(_) | Block::Matter | Block::Entry { .. }))
    }

    /// The fold whose summary `off` is on.
    pub fn summary_at(&self, off: usize) -> Option<usize> {
        match self.lines.get(self.line_at(off))?.block {
            Block::Summary(f) => Some(f as usize),
            _ => None,
        }
    }

    /// The figure `off` is on: one of `figures`. A diagram's line has no
    /// text, and a click there takes none; an image's has its
    /// description, which is drawn only until the image is.
    pub fn figure_at(&self, off: usize) -> Option<usize> {
        match self.lines.get(self.line_at(off))?.block {
            Block::Figure(i) => Some(i as usize),
            _ => None,
        }
    }

    /// Where the image `off` is on is from: its source's runes, what B3
    /// on it takes -- wherever on its line, the image being all of it.
    pub fn image_at(&self, off: usize) -> Option<(usize, usize)> {
        let f = self.figures.get(self.figure_at(off)?)?;
        let l = self.lines.get(f.line).filter(|_| matches!(f.what, What::Image { .. }))?;
        let link = l.spans.iter().find_map(|s| s.style.link)?;
        self.links.get(link as usize).map(|l| l.dest)
    }

    /// The fold `off` is in the body of.
    pub fn fold_of(&self, off: usize) -> Option<usize> {
        self.lines.get(self.line_at(off))?.fold.map(|f| f as usize)
    }

    /// The link `off` is in: the outermost, of an image in a link; an
    /// image that is all of its line, wherever on it.
    pub fn link_of(&self, off: usize) -> Option<&Link> {
        if let Some(f) = self.figure_at(off) {
            let f = self.figures.get(f)?;
            let l = self.lines.get(f.line).filter(|_| matches!(f.what, What::Image { .. }))?;
            return self.links.get(l.spans.iter().find_map(|s| s.style.link)? as usize);
        }
        let i = self.links.partition_point(|l| l.whole.0 <= off);
        self.links[i.saturating_sub(4)..i].iter().find(|l| off < l.whole.1)
    }

    /// Where B3 let go at `off` goes, the document's directory `dir`:
    /// where the link there goes (`dest`). None where B3 takes text as it
    /// does of any body -- off a link, on one that says nothing of where
    /// it goes, and whenever it was `swept` (a sweep, or a click in what
    /// is selected: that text is what was asked for, link or not).
    pub fn follows(&self, off: usize, swept: bool, dir: &str) -> Option<Dest> {
        let l = self.link_of(off).filter(|l| !swept && !l.to.trim().is_empty())?;
        Some(dest(&l.to, dir))
    }

    /// Code block `i` as it is drawn, `src` the document's text: its
    /// lines without its fences and without what a list or a quote it is
    /// in puts before each -- the runes its spans have, and a newline
    /// between each two lines. What its copy handle copies. (No newline
    /// after the last: what is pasted at a prompt is not run by it.)
    pub fn code(&self, src: &str, i: usize) -> Option<String> {
        let c = self.codes.get(i)?;
        let lines = self.lines.get(c.lines.0..c.lines.1.min(self.lines.len()))?;
        let (Some(a), Some(z)) = (lines.first(), lines.last()) else { return Some(String::new()) };
        let runes: Vec<char> = src.chars().skip(a.start).take(z.end.saturating_sub(a.start)).collect();
        let mut out = String::new();
        for (k, l) in lines.iter().enumerate() {
            if k > 0 {
                out.push('\n');
            }
            for s in &l.spans {
                out.extend(runes.get(s.start - a.start..(s.end - a.start).min(runes.len())).into_iter().flatten());
            }
        }
        Some(out)
    }

    /// Heading `h`'s words as they are drawn, `src` the document's text.
    fn title(&self, src: &str, h: &Heading) -> String {
        let (a, z) = h.title;
        let runes: Vec<char> = src.chars().skip(a).take(z.saturating_sub(a)).collect();
        let mut out = String::new();
        let lines = self.lines[h.line.min(self.lines.len())..].iter().take_while(|l| l.start < z);
        for s in lines.flat_map(|l| l.spans.iter()) {
            if s.start >= a && s.end <= z {
                out.extend(runes.get(s.start - a..s.end - a).into_iter().flatten());
            }
        }
        out
    }

    /// The name each heading is linked to by (`#name`), in their order:
    /// the one it gives itself (`{#name}`), as written but in lower
    /// case; else its slug (`slug`), the second of a name with `-1`
    /// after it, the third `-2`, as GitHub has them.
    pub fn slugs(&self, src: &str) -> Vec<String> {
        // (one rule for it, the session's: a heading's slug is its id as
        // a section too)
        let titles: Vec<String> = self.headings.iter().map(|h| self.title(src, h)).collect();
        apex_core::names::slugs(self.headings.iter().zip(&titles).map(|(h, t)| (h.name.as_deref(), t.as_str())))
    }

    /// The heading a link's fragment names: one of `headings`. Whatever
    /// case it is written in; none where no heading has the name.
    pub fn heading_named(&self, src: &str, fragment: &str) -> Option<usize> {
        let want = fragment.trim().to_lowercase();
        self.slugs(src).iter().position(|s| *s == want)
    }
}

/// The name a footnote's definition is gone to by, of its label: what
/// its references say after `#` (`Link::to`), and `Doc::slugs` has for
/// it. No heading's name has a `^` (`slug`).
pub fn note_name(label: &str) -> String {
    format!("^{}", label.to_lowercase())
}

/// Where a link goes, for B3 to follow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dest {
    /// A heading of the document the link is in, by the name after `#`.
    Heading(String),
    /// A file or a directory of the session's host: its path -- from the
    /// document's directory, where it is not written from the root --
    /// the address after it (`:LINE`, or `#L12` as GitHub writes a
    /// line), and the heading in it a fragment names.
    File { path: String, addr: Option<String>, heading: Option<String> },
    /// Anything else, plumbed as it is written: a URL of any scheme, an
    /// address of mail, a place (`apex://`).
    Plumbed(String),
}

impl Dest {
    /// What is plumbed for it: a file's path and its address, as B3 on
    /// `path:LINE` would send them; nothing for a heading of the document
    /// itself, which no rule is asked about.
    pub fn text(&self) -> Option<String> {
        match self {
            Dest::Heading(_) => None,
            Dest::File { path, addr: Some(a), .. } => Some(format!("{path}:{a}")),
            Dest::File { path, .. } => Some(path.clone()),
            Dest::Plumbed(t) => Some(t.clone()),
        }
    }

    /// Is it a markdown file: one `View` draws as a document.
    pub fn markdown(&self) -> bool {
        match self {
            Dest::File { path, .. } => {
                let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
                matches!(name.rsplit_once('.'), Some((_, "md" | "markdown")))
            }
            _ => false,
        }
    }
}

/// A path and the address after it: `a.md:12` and `a.md:12:3` are `a.md`
/// at `12` and at `12:3`. Only numbers are an address here; any other
/// colon is the name's.
fn addressed(s: &str) -> (&str, Option<&str>) {
    let mut cut = s.len();
    for _ in 0..2 {
        match s[..cut].rfind(':') {
            Some(i) if i > 0 && i + 1 < cut && s[i + 1..cut].bytes().all(|c| c.is_ascii_digit()) => cut = i,
            _ => break,
        }
    }
    if cut < s.len() { (&s[..cut], Some(&s[cut + 1..])) } else { (s, None) }
}

/// Where a link that says `to` goes, written in a document whose
/// directory is `dir` (its file's, or the one a conversation is called
/// by: the one its images are read from). A path is of the host
/// (`apex_html::host_path`) and reckoned from `dir`, its `%20`s read
/// (`apex_html::resolve`); with no directory to reckon from it is left
/// as written, for the plumbing to find from where the window is.
/// `~/` is the home directory, which the host knows.
pub fn dest(to: &str, dir: &str) -> Dest {
    let t = to.trim();
    if let Some(name) = t.strip_prefix('#') {
        return Dest::Heading(apex_html::unescaped(name));
    }
    let (before, fragment) = match t.split_once('#') {
        Some((a, f)) => (a, Some(f)),
        None => (t, None),
    };
    let (p, addr) = addressed(before.split('?').next().unwrap_or(before));
    let Some(p) = apex_html::host_path(p).filter(|p| !p.is_empty()) else { return Dest::Plumbed(t.to_string()) };
    let path = match apex_html::resolve(dir, p).filter(|_| !p.starts_with("~/")) {
        Some(path) => path,
        None => apex_html::unescaped(p),
    };
    // `#L12`: a line, as GitHub's links to one are written
    let line = fragment.and_then(|f| f.strip_prefix(['L', 'l'])).filter(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()));
    let heading = fragment.filter(|f| line.is_none() && !f.is_empty()).map(apex_html::unescaped);
    Dest::File { path, addr: addr.or(line).map(String::from), heading }
}

/// A line as it is shaped: the runes of it that are drawn, a tab a
/// space; which rune each byte is (and, last, where it ends: `LineInfo`'s
/// map); the styles, over bytes; where its tabs were.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Display {
    pub text: String,
    pub map: Vec<usize>,
    pub runs: Vec<(usize, usize, Style)>,
    pub tabs: Vec<usize>,
    /// A table's row: each cell's bytes.
    pub cells: Vec<(usize, usize)>,
}

impl Display {
    /// Cell `k` of a table's row alone: its text, and the runes, styles
    /// and tabs of it. One the row has not is nothing, at `end`.
    pub fn cell(&self, k: usize, end: usize) -> Display {
        let Some(&(a, z)) = self.cells.get(k) else {
            return Display { map: vec![self.map.last().copied().unwrap_or(end)], ..Display::default() };
        };
        Display {
            text: self.text[a..z].to_string(),
            map: self.map[a..=z.min(self.map.len() - 1)].to_vec(),
            runs: self.runs.iter().filter(|r| r.0 < z && r.1 > a).map(|r| (r.0.max(a) - a, r.1.min(z) - a, r.2)).collect(),
            tabs: self.tabs.iter().filter(|t| (a..z).contains(*t)).map(|t| t - a).collect(),
            cells: Vec::new(),
        }
    }

    /// `src` (a line's text, its first rune `start`): what of it is in
    /// `spans` and in `within`.
    fn push(&mut self, src: &str, start: usize, spans: &[Span], within: (usize, usize)) {
        let mut k = 0;
        for (i, c) in src.chars().enumerate() {
            let r = start + i;
            if r >= within.1 {
                break;
            }
            while k < spans.len() && spans[k].end <= r {
                k += 1;
            }
            let Some(s) = spans.get(k).filter(|s| s.start <= r && r >= within.0) else { continue };
            self.put(if c == '\t' || s.style.space { ' ' } else { c }, r, s.style);
            if c == '\t' {
                self.tabs.push(self.text.len() - 1);
            }
        }
    }

    fn put(&mut self, c: char, r: usize, style: Style) {
        let at = self.text.len();
        self.text.push(c);
        self.map.extend(std::iter::repeat_n(r, c.len_utf8()));
        match self.runs.last_mut() {
            Some(last) if last.2 == style => last.1 = self.text.len(),
            _ => self.runs.push((at, self.text.len(), style)),
        }
    }
}

/// Line `n` of `doc` as it is shaped (`src` its text: from its start to
/// the end of the last source line flowed into it): its markup left out.
/// A soft break's newline is one space, which is that newline's rune --
/// so what is swept across it has the newline, as the source does -- and
/// what follows it before the next line's text (its indent, a quote's
/// `>`) is markup. A table's row is its cells with a space between each
/// two, which stands where the cell before it ends; a click past the
/// last rune drawn is after that rune.
pub fn display(src: &str, doc: &Doc, n: usize) -> Display {
    let mut d = Display::default();
    let Some(l) = doc.lines.get(n) else {
        d.map.push(0);
        return d;
    };
    // a row's cells; an entry's title and what is said of it, as two
    let cells: Option<Vec<(usize, usize)>> = match &l.block {
        Block::Row { cells, .. } => Some(cells.clone()),
        Block::Entry { title, detail, .. } => Some(std::iter::once(*title).chain(*detail).collect()),
        _ => None,
    };
    let end = match &cells {
        Some(cells) => {
            for (i, &c) in cells.iter().enumerate() {
                if i > 0 {
                    d.put(' ', cells[i - 1].1, Style::default());
                }
                let at = d.text.len();
                d.push(src, l.start, &l.spans, c);
                d.cells.push((at, d.text.len()));
            }
            cells.last().map_or(l.start, |c| c.1)
        }
        None => {
            let last = l.last.clamp(n, doc.lines.len() - 1);
            // the source line the rune is on, and the span of it next
            let (mut k, mut si) = (n, 0);
            let mut end = l.start;
            for (i, c) in src.chars().enumerate() {
                let r = l.start + i;
                while k < last && r > doc.lines[k].end {
                    (k, si) = (k + 1, 0);
                }
                let line = &doc.lines[k];
                if r == line.end && k < last {
                    // in the style both sides of it have, if they have one
                    let style = match (d.runs.last(), doc.lines[k + 1].spans.first()) {
                        (Some(a), Some(b)) if a.2 == b.style => b.style,
                        _ => Style::default(),
                    };
                    d.put(' ', r, style);
                    continue;
                }
                while si < line.spans.len() && line.spans[si].end <= r {
                    si += 1;
                }
                let Some(s) = line.spans.get(si).filter(|s| s.start <= r) else { continue };
                d.put(if c == '\t' || s.style.space { ' ' } else { c }, r, s.style);
                if c == '\t' {
                    d.tabs.push(d.text.len() - 1);
                }
                end = r + 1;
            }
            end
        }
    };
    d.map.push(end);
    d
}

/// The measure: how wide running text is set at most, in ems of the
/// prose face at the text's size -- 36, which is about 75 characters of
/// it, a line an eye comes back from without losing its place. A
/// window wider than that leaves the room at the right empty; what is
/// no running text (code, a table, a figure, a rule) has it. It is a
/// conversation's, which is read as it comes.
pub const MEASURE: f32 = 36.;

/// The measure of a document that is no conversation -- a file's
/// preview, a page written to be read: 48 ems, about a hundred
/// characters, since its window was made as wide as it is for it.
pub const MEASURE_PAGE: f32 = 48.;

/// How wide running text is set in `room`, the prose face `em` in
/// size: the room, and `ems` of it at most.
pub fn measure(room: f32, em: f32, ems: f32) -> f32 {
    room.min(em * ems)
}

/// A line as it is written (`src` its text, its first rune `start`):
/// every rune of it drawn and none of it markup, a tab a space, a CR
/// that ends it left out. What a row of a table too wide for its room
/// is shaped as: its source.
pub fn display_source(src: &str, start: usize) -> Display {
    let mut d = Display::default();
    let text = src.trim_end_matches(['\n', '\r']);
    for (i, c) in text.chars().enumerate() {
        d.put(if c == '\t' { ' ' } else { c }, start + i, Style::default());
        if c == '\t' {
            d.tabs.push(d.text.len() - 1);
        }
    }
    d.map.push(start + text.chars().count());
    d
}

/// How wide a table is whose columns are `widths` wide with `gap`
/// between each two.
pub fn columns_wide(widths: &[f32], gap: f32) -> f32 {
    widths.iter().sum::<f32>() + gap * widths.len().saturating_sub(1) as f32
}

/// A table's columns, each as wide as its widest cell: `rows`, each its
/// cells' widths.
pub fn column_widths(rows: &[Vec<f32>]) -> Vec<f32> {
    let n = rows.iter().map(Vec::len).max().unwrap_or(0);
    (0..n).map(|k| rows.iter().filter_map(|r| r.get(k)).fold(0f32, |a, b| a.max(*b))).collect()
}

/// Where a cell `wide` starts in its column, which starts at `x` and is
/// `col` wide: at its left, in its middle, or its end at the column's.
pub fn cell_start(x: f32, col: f32, wide: f32, align: Align) -> f32 {
    let spare = (col - wide).max(0.);
    x + match align {
        Align::Left => 0.,
        Align::Center => spare / 2.,
        Align::Right => spare,
    }
}

/// What a line of a diff says of itself by its first rune.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Added,
    Removed,
}

/// Is a block in this language a diff: `diff` or `patch`, in any case.
pub fn is_diff(lang: &str) -> bool {
    lang.eq_ignore_ascii_case("diff") || lang.eq_ignore_ascii_case("patch")
}

/// What `line` of a diff is: added where it begins with `+`, removed
/// with `-`; neither for the lines that name the two files (`+++ b/x`,
/// `--- a/x`), for context, and for a hunk's head.
pub fn change(line: &str) -> Option<Change> {
    let names = |mark: &str| line == mark || line.strip_prefix(mark).is_some_and(|rest| rest.starts_with([' ', '\t']));
    match line.chars().next()? {
        '+' if !names("+++") => Some(Change::Added),
        '-' if !names("---") => Some(Change::Removed),
        _ => None,
    }
}

/// Where a code block's info word, `wide`, starts on its wash's first
/// row: its end `gap` left of the copy handle, which has `handle` of the
/// wash's right (`x1`) -- or none where that is not `gap` clear of the
/// block's first line, which ends at `first`: the word is said only
/// where it is over no code.
pub fn lang_start(x1: f32, first: f32, wide: f32, handle: f32, gap: f32) -> Option<f32> {
    let at = x1 - handle - gap - wide;
    (wide > 0. && at >= first + gap).then_some(at)
}

/// Where what is said of a list's entry starts, from the entry's left:
/// at the row's right (`room` wide, the detail `detail` wide), or, the
/// title reaching there, after it and a gap.
pub fn detail_start(title: f32, detail: f32, room: f32, gap: f32) -> f32 {
    (title + gap).max(room - detail)
}

/// A table's columns, `natural` wide at their widest cells, made to fit
/// `room` (what there is for them, the gaps between them taken out):
/// the narrow ones as wide as they are, and what is left shared alike
/// among the rest, whose cells wrap. None where that share would be
/// under `least`: there is not the room for the table at all.
pub fn fit(natural: &[f32], room: f32, least: f32) -> Option<Vec<f32>> {
    let mut order: Vec<usize> = (0..natural.len()).collect();
    order.sort_by(|a, b| natural[*a].total_cmp(&natural[*b]));
    let mut widths = natural.to_vec();
    let mut left = room;
    for (i, &k) in order.iter().enumerate() {
        let share = left / (order.len() - i) as f32;
        if natural[k] > share {
            if share < least {
                return None;
            }
            for &k in &order[i..] {
                widths[k] = share.floor();
            }
            break;
        }
        left -= natural[k];
    }
    Some(widths)
}

/// Where each column starts, `gap` between each two.
pub fn column_starts(widths: &[f32], gap: f32) -> Vec<f32> {
    let mut x = 0.;
    widths
        .iter()
        .map(|w| {
            let at = x;
            x += w + gap;
            at
        })
        .collect()
}

/// How a figure `wide` by `high` is drawn in `room`: at what scale, and
/// how high it then is. As it is where it fits, never larger; made
/// smaller to fit where it does not, but never under `least` of its size
/// (a diagram's half: what is still too wide then is cut at the edge, as
/// a table is).
pub fn figure_fit(wide: f32, high: f32, room: f32, least: f32) -> (f32, f32) {
    let scale = if wide <= room.max(0.) || wide <= 0. { 1. } else { (room.max(0.) / wide).max(least) };
    (scale, (high * scale).max(0.))
}

/// How large an image `natural` in size is before its room is asked: its
/// own size, and no more than its `<img>`'s `width` and `height` say --
/// made smaller to them, never larger, and never out of its shape.
pub fn image_size(natural: (f32, f32), width: Option<u32>, height: Option<u32>) -> (f32, f32) {
    let (w, h) = natural;
    if w <= 0. || h <= 0. {
        return (0., 0.);
    }
    let k = [width.map(|x| x as f32 / w), height.map(|x| x as f32 / h)].into_iter().flatten().fold(1f32, f32::min);
    (w * k, h * k)
}

/// The least an image is scaled to: as small as its room, whatever that
/// is (a picture cut at the edge shows nobody what it is of).
pub const IMAGE_LEAST: f32 = 0.01;

/// The least a diagram is scaled to.
pub const FIGURE_LEAST: f32 = 0.5;

/// How many rows a diagram `high` is scrolled across as: bands of it no
/// higher than `FIGURE_ROW`, so that one taller than its window is
/// stepped through, not over -- but no more than `most` (each starts at a
/// rune of its own of the diagram's line), and one at least.
pub fn figure_rows(high: f32, most: usize) -> usize {
    ((high / FIGURE_ROW).ceil() as usize).clamp(1, most.max(1))
}

/// The most a row of a diagram is high, where it has the runes for it.
pub const FIGURE_ROW: f32 = 120.;

/// A fold opened if it was closed, closed if open. Which fold is its
/// place among its document's folds: a document grows at its end, and a
/// fold's summary changes as its steps come, so neither its line (which
/// what is trimmed above it moves) nor its words say which it is as
/// well.
pub fn toggle<W: Copy + Eq + std::hash::Hash>(open: &mut std::collections::HashSet<(W, usize)>, w: W, fold: usize) -> bool {
    if !open.remove(&(w, fold)) {
        open.insert((w, fold));
        return true;
    }
    false
}

/// A document as a window's body keeps it (`Acme::doc_cache`), for one
/// version of its buffer; and what was measured of it for drawing (a
/// table's columns, a prompt's width), which costs shaping every line of
/// the thing measured and is asked each frame.
pub struct Cached {
    pub doc: Doc,
    memo: RefCell<HashMap<(u8, u32, u64), Rc<Vec<f32>>>>,
    /// Its diagrams laid out, each for the faces it was measured in: the
    /// same in every theme, and gone with this version of the text.
    scenes: RefCell<HashMap<(u32, u64), Rc<apex_mermaid::Scene>>>,
}

impl Cached {
    pub fn new(doc: Doc) -> Cached {
        Cached { doc, memo: RefCell::new(HashMap::new()), scenes: RefCell::new(HashMap::new()) }
    }

    /// Diagram `key.0` laid out for the faces `key.1`, laid out once.
    pub fn scene(&self, key: (u32, u64), lay: impl FnOnce() -> apex_mermaid::Scene) -> Rc<apex_mermaid::Scene> {
        if let Some(s) = self.scenes.borrow().get(&key) {
            return s.clone();
        }
        let s = Rc::new(lay());
        self.scenes.borrow_mut().insert(key, s.clone());
        s
    }

    /// What `measure` found for `key`, measured once. (Not held while it
    /// measures: a prompt's lines may have a table among them.)
    pub fn measured(&self, key: (u8, u32, u64), measure: impl FnOnce() -> Vec<f32>) -> Rc<Vec<f32>> {
        if let Some(m) = self.memo.borrow().get(&key) {
            return m.clone();
        }
        let m = Rc::new(measure());
        self.memo.borrow_mut().insert(key, m.clone());
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_core::names::slug;

    fn runes(src: &str, a: usize, z: usize) -> String {
        src.chars().skip(a).take(z - a).collect()
    }

    /// What is drawn of line `n`.
    fn drawn(src: &str, d: &Doc, n: usize) -> String {
        d.lines[n].spans.iter().map(|s| runes(src, s.start, s.end)).collect::<Vec<_>>().join("|")
    }

    /// Line `n` as it is shaped, its text the flowed lines' of `src`.
    fn shaped(src: &str, d: &Doc, n: usize) -> Display {
        display(&runes(src, d.lines[n].start, d.lines[d.lines[n].last].end), d, n)
    }

    fn owners(d: &Doc) -> Vec<usize> {
        (0..d.lines.len()).map(|n| d.owner(n)).collect()
    }

    fn blocks(d: &Doc) -> Vec<Block> {
        d.lines.iter().map(|l| l.block.clone()).collect()
    }

    #[test]
    fn a_paragraphs_lines_are_drawn_whole_and_a_blank_line_is_blank() {
        let src = "one two\nthree\n\nfour";
        let d = Doc::parse(src);
        assert_eq!(blocks(&d), vec![Block::Paragraph, Block::Paragraph, Block::Blank, Block::Paragraph]);
        assert_eq!((drawn(src, &d, 0), drawn(src, &d, 1), drawn(src, &d, 3)), ("one two".into(), "three".into(), "four".into()));
        assert_eq!((d.lines[1].start, d.lines[1].end), (8, 13));
        assert!(d.lines[0].hidden().is_empty());
    }

    #[test]
    fn a_heading_has_its_level_and_its_hashes_are_not_drawn() {
        let src = "# One\n### Three ###\nTitle\n=====\n";
        let d = Doc::parse(src);
        assert_eq!(blocks(&d), vec![Block::Heading(1), Block::Heading(3), Block::Heading(1), Block::Hidden, Block::Blank]);
        assert_eq!((drawn(src, &d, 0), drawn(src, &d, 1), drawn(src, &d, 2)), ("One".into(), "Three".into(), "Title".into()));
        assert_eq!(d.lines[0].hidden(), vec![(0, 2)]);
        assert_eq!(d.headings.iter().map(|h| (h.line, h.level, runes(src, h.title.0, h.title.1))).collect::<Vec<_>>(), vec![(0, 1, "One".into()), (1, 3, "Three".into()), (2, 1, "Title".into())]);
    }

    #[test]
    fn emphasis_nests_and_its_marks_are_hidden() {
        let src = "a **b *c* d** ~~e~~ `f`";
        let d = Doc::parse(src);
        let l = &d.lines[0];
        let got: Vec<(String, Style)> = l.spans.iter().map(|s| (runes(src, s.start, s.end), s.style)).collect();
        let st = Style::default();
        assert_eq!(
            got,
            vec![
                ("a ".into(), st),
                ("b ".into(), Style { strong: true, ..st }),
                ("c".into(), Style { strong: true, emph: true, ..st }),
                (" d".into(), Style { strong: true, ..st }),
                (" ".into(), st),
                ("e".into(), Style { strike: true, ..st }),
                (" ".into(), st),
                ("f".into(), Style { code: true, ..st }),
            ]
        );
        let hidden: Vec<String> = l.hidden().iter().map(|&(a, z)| runes(src, a, z)).collect();
        assert_eq!(hidden, vec!["**", "*", "*", "**", "~~", "~~", "`", "`"]);
    }

    #[test]
    fn a_link_is_its_label_and_knows_where_it_goes() {
        let src = "see [the *docs*](https://x.org/a \"t\") and <https://y.org> or [ref]\n\n[ref]: /z";
        let d = Doc::parse(src);
        assert_eq!(drawn(src, &d, 0), "see |the |docs| and |https://y.org| or |ref");
        let at = |s: &str| src.find(s).unwrap();
        // on its label, in its markup, on its destination: where it goes
        for off in [at("the"), at("docs") + 1, at("](")] {
            let (a, z) = d.link_at(off).unwrap();
            assert_eq!(runes(src, a, z), "https://x.org/a");
        }
        assert_eq!(d.link_at(at("see")), None);
        assert_eq!(d.link_at(at(" and")), None);
        let (a, z) = d.link_at(at("y.org")).unwrap();
        assert_eq!(runes(src, a, z), "https://y.org");
        // a reference's destination is elsewhere: its label stands for it
        let (a, z) = d.link_at(at("ref")).unwrap();
        assert_eq!(runes(src, a, z), "ref");
        // what is drawn for the destination is the label
        let l = &d.links[0];
        assert_eq!(runes(src, l.label.0, l.label.1), "the *docs");
        assert_eq!(d.shown(l.dest), l.label);
        assert_eq!(d.shown((0, 3)), (0, 3));
        assert_eq!(d.lines[0].spans[1].style.link, Some(0));
        // the definition: text the markdown made nothing of, as it is
        assert_eq!(drawn(src, &d, 2), "[ref]: /z");
    }

    #[test]
    fn an_image_is_its_description_a_link_to_it() {
        let src = "![a cat](cat.png)";
        let d = Doc::parse(src);
        assert_eq!(drawn(src, &d, 0), "a cat");
        let (a, z) = d.link_at(3).unwrap();
        assert_eq!(runes(src, a, z), "cat.png");
    }

    #[test]
    fn a_lists_items_have_their_depth_and_their_markers() {
        let src = "- one\n  wrapped\n- two\n  1. first\n  2. second\n- [x] done\n- [ ] todo\n\n7. seven\n8. eight";
        let d = Doc::parse(src);
        let got: Vec<(u8, Option<Marker>, String)> = d.lines.iter().enumerate().map(|(n, l)| (l.list, l.marker, drawn(src, &d, n))).collect();
        assert_eq!(
            got,
            vec![
                (1, Some(Marker::Bullet), "one".into()),
                (1, None, "wrapped".into()),
                (1, Some(Marker::Bullet), "two".into()),
                (2, Some(Marker::Number(1)), "first".into()),
                (2, Some(Marker::Number(2)), "second".into()),
                (1, Some(Marker::Task(true)), "done".into()),
                (1, Some(Marker::Task(false)), "todo".into()),
                (1, None, "".into()),
                (1, Some(Marker::Number(7)), "seven".into()),
                (1, Some(Marker::Number(8)), "eight".into()),
            ]
        );
        assert_eq!(d.lines[7].block, Block::Blank);
        assert_eq!(d.lines[0].hidden(), vec![(0, 2)]);
    }

    #[test]
    fn a_quote_has_its_depth_and_its_marks_are_hidden() {
        let src = "> one\n> > two\n> > \n> > three";
        let d = Doc::parse(src);
        assert_eq!(d.lines.iter().map(|l| l.quote).collect::<Vec<_>>(), vec![1, 2, 2, 2]);
        assert_eq!((drawn(src, &d, 0), drawn(src, &d, 1)), ("one".into(), "two".into()));
        assert_eq!(d.lines[2].block, Block::Blank);
    }

    #[test]
    fn a_code_blocks_lines_are_code_and_its_fences_are_not_drawn() {
        let src = "```rust\nfn a() {}\n\n  **b**\n```\nafter\n\n    indented";
        let d = Doc::parse(src);
        assert_eq!(blocks(&d), vec![Block::Hidden, Block::Code(0), Block::Code(0), Block::Code(0), Block::Hidden, Block::Paragraph, Block::Blank, Block::Code(1)]);
        assert_eq!((drawn(src, &d, 1), drawn(src, &d, 3)), ("fn a() {}".into(), "  **b**".into()));
        assert_eq!(d.lines[3].spans[0].style, Style::default());
        assert_eq!(d.codes[0], Code { lines: (1, 4), cols: 9, first: 9, lang: "rust".into() });
        assert_eq!(drawn(src, &d, 7), "indented");
        assert_eq!(d.codes[1].lines, (7, 8));
    }

    #[test]
    fn displayed_mathematics_is_a_block_of_its_tex_and_its_dollars_are_not_drawn() {
        let src = "so:\n\n$$\nx = \\frac{a}{b}\n  \\cdot c\n$$\n\nafter";
        let d = Doc::parse(src);
        assert_eq!(blocks(&d), vec![Block::Paragraph, Block::Blank, Block::Hidden, Block::Code(0), Block::Code(0), Block::Hidden, Block::Blank, Block::Paragraph]);
        assert_eq!((drawn(src, &d, 3), drawn(src, &d, 4)), ("x = \\frac{a}{b}".into(), "  \\cdot c".into()));
        assert_eq!(d.lines[3].spans[0].style, Style::default(), "a block's line, as code's is");
        assert_eq!(d.codes[0], Code { lines: (3, 5), cols: 15, first: 15, lang: String::new() });
        // what its handle copies is the TeX
        assert_eq!(d.code(src, 0).unwrap(), "x = \\frac{a}{b}\n  \\cdot c");
        // on one line, and with its dollars on its lines' ends
        let src = "$$e = mc^2$$\n\n$$ a\nb $$";
        let d = Doc::parse(src);
        assert_eq!(blocks(&d), vec![Block::Code(0), Block::Blank, Block::Code(1), Block::Code(1)]);
        assert_eq!((drawn(src, &d, 0), drawn(src, &d, 2), drawn(src, &d, 3)), ("e = mc^2".into(), " a".into(), "b ".into()));
        assert_eq!(d.lines[0].hidden(), vec![(0, 2), (10, 12)]);
        // between a paragraph's lines it is a block all the same, and the
        // lines round it lines of their own
        let src = "where\n$$\na\n$$\nholds";
        let d = Doc::parse(src);
        assert_eq!(blocks(&d), vec![Block::Paragraph, Block::Hidden, Block::Code(0), Block::Hidden, Block::Paragraph]);
        assert_eq!(owners(&d), vec![0, 1, 2, 3, 4]);
    }

    #[test]
    fn mathematics_in_a_line_is_drawn_as_code_without_its_dollars() {
        let src = "and $x + y$ or $$e = mc^2$$ in a line; it costs $5, or $10";
        let d = Doc::parse(src);
        assert_eq!(blocks(&d), vec![Block::Paragraph]);
        assert_eq!(shaped(src, &d, 0).text, "and x + y or e = mc^2 in a line; it costs $5, or $10");
        let code: Vec<String> = d.lines[0].spans.iter().filter(|s| s.style.code).map(|s| runes(src, s.start, s.end)).collect();
        assert_eq!(code, vec!["x + y", "e = mc^2"]);
        assert!(d.codes.is_empty());
        // in a heading, a cell and an item's first line it is in the line
        let src = "# On $$a$$\n\n| $$b$$ |\n|---|\n\n- $$c$$";
        let d = Doc::parse(src);
        assert!(d.codes.is_empty());
        assert_eq!((drawn(src, &d, 0), drawn(src, &d, 2), drawn(src, &d, 5)), ("On |a".into(), "b".into(), "c".into()));
        // and dollars in code are code
        let src = "the shell's `$$` is its pid\n\n```sh\necho $$\n```";
        let d = Doc::parse(src);
        assert_eq!((shaped(src, &d, 0).text, drawn(src, &d, 3)), ("the shell's $$ is its pid".into(), "echo $$".into()));
    }

    #[test]
    fn displayed_mathematics_in_a_quote_or_an_item_is_without_what_they_put_before_its_lines() {
        let src = "> $$\n> a\n>   b\n> $$\n\n- item\n\n  $$\n  c\n   d\n  $$";
        let d = Doc::parse(src);
        assert_eq!(d.code(src, 0).unwrap(), "a\n  b");
        assert_eq!(d.code(src, 1).unwrap(), "c\n d");
        assert_eq!((d.lines[1].quote, d.lines[8].list), (1, 1));
        assert_eq!(d.lines[1].block, Block::Code(0));
    }

    #[test]
    fn front_matter_is_its_lines_as_written_and_never_a_rule_and_a_heading() {
        let src = "---\ntitle: *x*\n\ntags: [a, b]\n---\n# Head\n\nbody";
        let d = Doc::parse(src);
        assert_eq!(blocks(&d), vec![Block::Hidden, Block::Matter, Block::Blank, Block::Matter, Block::Hidden, Block::Heading(1), Block::Blank, Block::Paragraph]);
        // nothing of it is markup: every rune of a line is drawn, and is its own
        assert_eq!((drawn(src, &d, 1), drawn(src, &d, 3)), ("title: *x*".into(), "tags: [a, b]".into()));
        assert_eq!(shaped(src, &d, 1).map, (4..=14).collect::<Vec<_>>());
        assert!(d.lines[1].hidden().is_empty());
        assert_eq!(d.headings.len(), 1, "the heading is the file's, not what is over the closing line");
        assert_eq!(d.headings[0].line, 5);
        assert_eq!(owners(&d), (0..8).collect::<Vec<_>>(), "and its lines are lines, not a paragraph flowed");
        // TOML's, and lines that end in CR LF
        let src = "+++\r\na = 1\r\n+++\r\ntext";
        let d = Doc::parse(src);
        assert_eq!(blocks(&d), vec![Block::Hidden, Block::Matter, Block::Hidden, Block::Paragraph]);
        assert_eq!(drawn(src, &d, 1), "a = 1");
        // a colon fence in it is its text
        let d = Doc::parse("---\n:::prompt\n---\nafter");
        assert_eq!(blocks(&d), vec![Block::Hidden, Block::Matter, Block::Hidden, Block::Paragraph]);
        assert!(d.prompts.is_empty());
    }

    #[test]
    fn dashes_that_are_not_front_matter_are_read_as_markdown() {
        // not at the top: a rule, and a setext heading
        let d = Doc::parse("text\n\n---\ntitle: x\n---\n");
        assert_eq!(blocks(&d)[2..5], [Block::Rule, Block::Heading(2), Block::Hidden]);
        // never closed: a rule and a paragraph
        let d = Doc::parse("---\ntitle: x\n\nbody");
        assert_eq!(blocks(&d), vec![Block::Rule, Block::Paragraph, Block::Blank, Block::Paragraph]);
    }

    #[test]
    fn a_footnotes_reference_is_its_label_in_brackets_a_link_to_its_definition() {
        let src = "see this[^1] and that[^Why].\n\n[^1]: one\n[^Why]: because";
        let d = Doc::parse(src);
        assert_eq!(shaped(src, &d, 0).text, "see this[1] and that[Why].");
        let at = |word: &str| src.find(word).unwrap();
        // the caret is not drawn; the brackets and the label are the link
        assert_eq!(d.lines[0].hidden(), vec![(at("^1"), at("^1") + 1), (at("^Why"), at("^Why") + 1)]);
        let l = d.link_of(at("1]")).unwrap();
        assert_eq!((runes(src, l.whole.0, l.whole.1), runes(src, l.label.0, l.label.1), l.to.as_str()), ("[^1]".into(), "1".into(), "#^1"));
        assert!(d.lines[0].spans.iter().filter(|s| s.style.link.is_some()).count() == 4);
        // B3 on it goes to its definition, as a link to a heading goes
        // to the heading: by the name `heading_named` finds its line by
        let goes = |word: &str| match d.follows(at(word), false, "/w/") {
            Some(Dest::Heading(name)) => d.heading_named(src, &name).map(|h| d.headings[h].line),
            _ => None,
        };
        assert_eq!((goes("1]"), goes("Why]"), goes("[^Why]")), (Some(2), Some(3), Some(3)));
        assert_eq!(d.follows(at("this"), false, "/w/"), None);
    }

    #[test]
    fn a_footnotes_definition_is_its_lines_under_its_label_where_it_is_written() {
        let src = "text[^n]\n\n[^n]: one\n    more of it\n\n    second *para*\n\nafter";
        let d = Doc::parse(src);
        assert_eq!(d.notes, vec![Note { line: 2, label: "n".into() }]);
        assert_eq!(d.lines.iter().map(|l| l.note).collect::<Vec<_>>(), vec![None, None, Some(0), Some(0), Some(0), Some(0), Some(0), None]);
        assert_eq!(d.lines[2].marker, Some(Marker::Note(0)));
        assert_eq!(d.lines[5].marker, None);
        // `[^n]: ` is markup, and its paragraph flows as any does
        assert_eq!((shaped(src, &d, 2).text, drawn(src, &d, 5)), ("one more of it".into(), "second |para".into()));
        assert_eq!(owners(&d)[2..6], [2, 2, 4, 5]);
        assert_eq!(blocks(&d)[2..8], [Block::Paragraph, Block::Paragraph, Block::Blank, Block::Paragraph, Block::Blank, Block::Paragraph]);
        // it is no heading of the document's by any name but its own
        assert_eq!(d.slugs(src), vec!["^n"]);
        assert_eq!(d.headings[0].level, 0);
    }

    #[test]
    fn a_reference_to_no_definition_is_the_text_it_is_and_a_heading_keeps_its_name() {
        let src = "# 1\n\nnone[^none] and one[^1]\n\n[^1]: one";
        let d = Doc::parse(src);
        assert_eq!(shaped(src, &d, 2).text, "none[^none] and one[1]");
        assert_eq!(d.links.len(), 1);
        let line = |f: &str| d.heading_named(src, f).map(|h| d.headings[h].line);
        assert_eq!((line("1"), line("^1"), line("^none")), (Some(0), Some(4), None));
    }

    #[test]
    fn a_footnote_in_a_conversations_turn_is_read_there() {
        let src = ":::prompt\nwhy?\n:::\nbecause[^1] of it\n\n[^1]: the *reason*\n";
        let d = Doc::parse(src);
        assert_eq!(shaped(src, &d, 3).text, "because[1] of it");
        assert_eq!((d.notes.len(), d.lines[5].note, d.lines[5].marker), (1, Some(0), Some(Marker::Note(0))));
        assert_eq!(d.heading_named(src, "^1").map(|h| d.headings[h].line), Some(5));
    }

    #[test]
    fn an_unterminated_fence_is_code_to_the_end() {
        let src = "~~~\ncode\n:::prompt\nmore";
        let d = Doc::parse(src);
        assert_eq!(blocks(&d), vec![Block::Hidden, Block::Code(0), Block::Code(0), Block::Code(0)]);
        assert_eq!(drawn(src, &d, 2), ":::prompt");
        assert!(d.prompts.is_empty());
        assert_eq!(d.codes[0].lines, (1, 4));
    }

    #[test]
    fn a_table_is_rows_of_cells_and_its_delimiter_row_is_not_drawn() {
        let src = "| a | **b** |\n|---|---|\n| one | two `x` |\n|  | z |\n\nafter";
        let d = Doc::parse(src);
        let cells = |n: usize| match &d.lines[n].block {
            Block::Row { table: 0, head, cells } => (*head, cells.iter().map(|&(a, z)| runes(src, a, z)).collect::<Vec<_>>()),
            b => panic!("{b:?}"),
        };
        assert_eq!(cells(0), (true, vec!["a".to_string(), "b".to_string()]));
        assert_eq!(d.lines[1].block, Block::Hidden);
        assert_eq!(cells(2), (false, vec!["one".to_string(), "two `x".to_string()]));
        assert_eq!(cells(3), (false, vec!["".to_string(), "z".to_string()]));
        assert_eq!(d.tables, vec![Table { lines: (0, 4), cols: 2, align: vec![Align::Left, Align::Left] }]);
        assert_eq!(d.lines[5].block, Block::Paragraph);
        // as it is shaped: the cells, a space between, pipes and marks out
        let row = shaped(src, &d, 2);
        assert_eq!(row.text, "one two x");
        assert_eq!(row.cells, vec![(0, 3), (4, 9)]);
        // the space is where the first cell ends; a byte, the rune it is
        let l = d.lines[2].start;
        assert_eq!(row.map[3], l + 5);
        assert_eq!(row.map[4], l + 8);
        assert_eq!(runes(src, row.map[8], row.map[8] + 1), "x");
        assert!(row.map.windows(2).all(|w| w[0] <= w[1]), "{:?}", row.map);
        let head = shaped(src, &d, 0);
        assert_eq!(head.text, "a b");
        assert!(head.runs.iter().any(|r| r.2.strong));
    }

    #[test]
    fn a_thematic_break_is_a_rule() {
        let src = "a\n\n---\n\nb";
        let d = Doc::parse(src);
        assert_eq!(d.lines[2].block, Block::Rule);
        assert!(d.lines[2].spans.is_empty());
    }

    #[test]
    fn text_that_is_not_ascii_is_addressed_in_runes() {
        let src = "héllo **wörld** → `ça`\n- naïve [café](/é)";
        let d = Doc::parse(src);
        assert_eq!(drawn(src, &d, 0), "héllo |wörld| → |ça");
        assert_eq!((d.lines[0].start, d.lines[0].end), (0, 22));
        assert_eq!(d.lines[1].start, 23);
        assert_eq!(drawn(src, &d, 1), "naïve |café");
        let at = src.chars().position(|c| c == 'f').unwrap();
        let (a, z) = d.link_at(at).unwrap();
        assert_eq!(runes(src, a, z), "/é");
        // the display's map: a byte of a two-byte rune is that rune
        let disp = shaped(src, &d, 0);
        assert_eq!(disp.text, "héllo wörld → ça");
        assert_eq!(&disp.map[..4], &[0, 1, 1, 2]);
        assert_eq!(*disp.map.last().unwrap(), 21, "its end: after the last rune drawn");
    }

    #[test]
    fn a_lines_display_leaves_its_markup_out_and_maps_back() {
        let src = "a **b** c\td";
        let d = Doc::parse(src);
        let disp = shaped(src, &d, 0);
        assert_eq!(disp.text, "a b c d");
        assert_eq!(disp.map, vec![0, 1, 4, 7, 8, 9, 10, 11]);
        assert_eq!(disp.tabs, vec![5]);
        assert_eq!(disp.runs.iter().map(|r| (r.0, r.1, r.2.strong)).collect::<Vec<_>>(), vec![(0, 2, false), (2, 3, true), (3, 7, false)]);
        // a rune that is markup is where the next drawn one is
        let to_disp = |q: usize| disp.map.partition_point(|&s| s < q).min(disp.text.len());
        assert_eq!((to_disp(2), to_disp(3), to_disp(4), to_disp(5), to_disp(6), to_disp(7)), (2, 2, 2, 3, 3, 3));
    }

    #[test]
    fn a_prompt_and_an_aside_are_containers_and_their_fences_are_hidden() {
        let src = "before\n:::prompt\nwhat I *asked*\n:::\n\n:::aside\nby the way\n:::\nafter";
        let d = Doc::parse(src);
        assert_eq!(blocks(&d), vec![Block::Paragraph, Block::Hidden, Block::Paragraph, Block::Hidden, Block::Blank, Block::Hidden, Block::Paragraph, Block::Hidden, Block::Paragraph]);
        assert_eq!(d.lines.iter().map(|l| l.container).collect::<Vec<_>>()[..], [Container::None, Container::None, Container::Prompt(0), Container::Prompt(0), Container::None, Container::None, Container::Aside, Container::Aside, Container::None]);
        assert_eq!(d.prompts, vec![(2, 3)]);
        assert_eq!(drawn(src, &d, 2), "what I |asked");
        // (a fence is no paragraph's text: "before" is not run on into it)
        assert_eq!(drawn(src, &d, 0), "before");
    }

    #[test]
    fn a_fold_has_its_summary_and_its_body() {
        let src = ":::fold Read 2 files · Ran tests\n- Read `main.rs`\n- Ran `cargo test`\n:::\nanswer";
        let d = Doc::parse(src);
        assert_eq!(blocks(&d), vec![Block::Summary(0), Block::Paragraph, Block::Paragraph, Block::Hidden, Block::Paragraph]);
        let f = &d.folds[0];
        assert_eq!((f.line, f.body), (0, (1, 3)));
        assert_eq!(runes(src, f.summary.0, f.summary.1), "Read 2 files · Ran tests");
        assert_eq!(drawn(src, &d, 0), "Read 2 files · Ran tests");
        assert_eq!(d.lines.iter().map(|l| l.fold).collect::<Vec<_>>(), vec![None, Some(0), Some(0), None, None]);
        assert_eq!(d.lines[1].marker, Some(Marker::Bullet));
        assert_eq!((d.summary_at(3), d.summary_at(40)), (Some(0), None));
        assert_eq!((d.fold_of(40), d.fold_of(3), d.fold_of(src.chars().count())), (Some(0), None, None));
        // no summary: none drawn
        let d = Doc::parse(":::fold\nx\n:::");
        assert_eq!((d.lines[0].block.clone(), d.lines[0].spans.len()), (Block::Summary(0), 0));
    }

    #[test]
    fn a_fold_may_be_in_an_aside_and_nothing_else_nests() {
        let src = ":::aside\nsaid\n:::fold steps\n:::prompt\n:::\nmore\n:::\nout";
        let d = Doc::parse(src);
        assert_eq!(blocks(&d), vec![Block::Hidden, Block::Paragraph, Block::Summary(0), Block::Paragraph, Block::Hidden, Block::Paragraph, Block::Hidden, Block::Paragraph]);
        // a prompt in a fold is its text
        assert_eq!(drawn(src, &d, 3), ":::prompt");
        assert_eq!(d.lines[3].fold, Some(0));
        assert_eq!(d.folds[0].body, (3, 4));
        assert_eq!(d.lines.iter().map(|l| l.container == Container::Aside).collect::<Vec<_>>(), vec![false, true, true, true, true, true, true, false]);
        // a fold in a prompt, and a name that is none: text
        let src = ":::prompt\n:::fold x\n:::\n:::what\n:::";
        let d = Doc::parse(src);
        assert_eq!(blocks(&d), vec![Block::Hidden, Block::Paragraph, Block::Hidden, Block::Paragraph, Block::Paragraph]);
        assert!(d.folds.is_empty());
    }

    #[test]
    fn a_turn_as_the_agent_tool_writes_it_is_read() {
        let src = ":::prompt\nfix \\*the\\* build\n\\# not a heading\n\u{200b}:::\n  \u{200b}:::fold x\n:::\n\n:::aside\nLet me look.\n:::\n\n:::fold Read a file · ran a command\n- Read: Makefile\n- ~~Bash: make \\*.o~~\n:::\n\nFixed: `make` passes.\n";
        let d = Doc::parse(src);
        use Block::*;
        assert_eq!(blocks(&d), vec![Hidden, Paragraph, Paragraph, Paragraph, Paragraph, Hidden, Blank, Hidden, Paragraph, Hidden, Blank, Summary(0), Paragraph, Paragraph, Hidden, Blank, Paragraph, Blank]);
        // an escape's backslash is markup; what it escapes is text
        assert_eq!(drawn(src, &d, 1).replace('|', ""), "fix *the* build");
        assert!(d.lines[1].spans.iter().all(|s| s.style == Style::default()));
        assert_eq!(drawn(src, &d, 2).replace('|', ""), "# not a heading");
        let hidden: Vec<String> = d.lines[1].hidden().iter().map(|&(a, z)| runes(src, a, z)).collect();
        assert_eq!(hidden, vec!["\\", "\\"]);
        // a guarded line is text, its guard not drawn; the prompt goes on
        assert_eq!(drawn(src, &d, 3), ":::");
        assert_eq!(drawn(src, &d, 4), ":::fold x");
        assert!(d.lines[1..5].iter().all(|l| l.container == Container::Prompt(0)));
        assert_eq!(d.prompts, vec![(1, 5)]);
        assert_eq!(d.lines[8].container, Container::Aside);
        // the fold: a list, a failed call struck through
        assert_eq!(d.folds.len(), 1);
        assert_eq!(d.folds[0].body, (12, 14));
        assert_eq!((d.lines[12].marker, d.lines[13].marker), (Some(Marker::Bullet), Some(Marker::Bullet)));
        assert_eq!(drawn(src, &d, 13).replace('|', ""), "Bash: make *.o");
        assert!(d.lines[13].spans.iter().all(|s| s.style.strike));
        assert_eq!(drawn(src, &d, 16), "Fixed: |make| passes.");
    }

    #[test]
    fn a_fence_may_be_indented() {
        let d = Doc::parse("  :::aside\n x\n  :::\ny");
        assert_eq!(blocks(&d), vec![Block::Hidden, Block::Paragraph, Block::Hidden, Block::Paragraph]);
        let d = Doc::parse(" :::fold  two words \nx");
        assert_eq!(d.folds[0].summary, (10, 19));
    }

    #[test]
    fn an_unterminated_container_runs_to_the_end() {
        let src = ":::prompt\nasked\nand";
        let d = Doc::parse(src);
        assert_eq!(d.prompts, vec![(1, 3)]);
        assert_eq!(d.lines[2].container, Container::Prompt(0));
        let d = Doc::parse("a\n:::fold s\nb\nc");
        assert_eq!(d.folds[0].body, (2, 4));
        assert_eq!(d.lines[3].fold, Some(0));
    }

    #[test]
    fn lines_ending_in_crlf_keep_their_cr_out_of_what_is_drawn() {
        let src = "# T\r\none **two**\r\n:::fold s\r\nx\r\n:::\r\n";
        let d = Doc::parse(src);
        assert_eq!(blocks(&d), vec![Block::Heading(1), Block::Paragraph, Block::Summary(0), Block::Paragraph, Block::Hidden, Block::Blank]);
        // a line's end is before its newline, its CR in it: as the buffer's
        assert_eq!((d.lines[0].start, d.lines[0].end), (0, 4));
        assert_eq!(d.lines[1].start, 5);
        assert_eq!((drawn(src, &d, 0), drawn(src, &d, 1), drawn(src, &d, 2), drawn(src, &d, 3)), ("T".into(), "one |two".into(), "s".into(), "x".into()));
    }

    #[test]
    fn an_empty_document_is_one_blank_line() {
        let d = Doc::parse("");
        assert_eq!(d.lines.len(), 1);
        assert_eq!((d.lines[0].start, d.lines[0].end, d.lines[0].block.clone()), (0, 0, Block::Blank));
        assert_eq!(d.link_at(0), None);
        assert_eq!(shaped("", &d, 0).map, vec![0]);
        // and one that ends in a newline has the empty line after it
        assert_eq!(Doc::parse("a\n").lines.len(), 2);
    }

    #[test]
    fn the_lines_are_the_buffers_lines() {
        for src in ["", "a", "a\n", "a\r\nb", "a\rb", "x\u{2028}y\n\nz", "- a\n\n```\nb"] {
            let t = apex_core::text::Text::new(src);
            let d = Doc::parse(src);
            assert_eq!(d.lines.len(), t.line_count(), "{src:?}");
            for (n, l) in d.lines.iter().enumerate() {
                assert_eq!(Some((l.start, l.end)), t.line_range(n), "{src:?} line {n}");
            }
        }
    }

    #[test]
    fn html_that_is_not_of_the_table_is_drawn_as_the_text_it_is() {
        let src = "<section>\nhello\n</section>\n\na <span>c</span>";
        let d = Doc::parse(src);
        assert_eq!((drawn(src, &d, 0), drawn(src, &d, 1), drawn(src, &d, 2)), ("<section>".into(), "hello".into(), "</section>".into()));
        assert_eq!(drawn(src, &d, 4).replace('|', ""), "a <span>c</span>");
        // one tag not of the table, and the whole block is its text:
        // nothing of it is guessed
        let src = "<div align=\"center\">\n<img src=\"a.png\" alt=\"A\">\n<table><tr><td>x</td></tr></table>\n</div>";
        let d = Doc::parse(src);
        assert_eq!((0..4).map(|n| drawn(src, &d, n)).collect::<Vec<_>>(), src.lines().collect::<Vec<_>>());
        assert!(d.figures.is_empty() && d.links.is_empty() && d.lines.iter().all(|l| !l.center && l.block == Block::Paragraph));
        // and a tag that never ends
        let src = "<p align=\"center\"\nhello";
        let d = Doc::parse(src);
        assert_eq!((drawn(src, &d, 0), drawn(src, &d, 1)), ("<p align=\"center\"".into(), "hello".into()));
    }

    #[test]
    fn a_clicks_word_is_kept_to_what_is_drawn_together() {
        let src = "see **main.rs** now";
        let d = Doc::parse(src);
        assert_eq!(d.drawn_about(8), Some((6, 13)));
        // in the markup: nothing drawn there
        assert_eq!(d.drawn_about(5), None);
        assert_eq!(d.drawn_about(4).map(|(a, z)| runes(src, a, z)), Some("see ".into()));
        assert_eq!(Doc::parse("```\nx\n```").drawn_about(0), None);
    }

    #[test]
    fn a_hard_wrapped_paragraph_is_one_line_with_a_space_where_each_newline_was() {
        let src = "one two\nthree **four\nfive** six\n\nnext";
        let d = Doc::parse(src);
        assert_eq!(owners(&d), vec![0, 0, 0, 3, 4]);
        assert_eq!((d.lines[0].last, d.lines[1].last, d.lines[4].last), (2, 1, 4));
        assert_eq!((d.flowed(0), d.flowed(1), d.flowed(2), d.flowed(3)), (false, true, true, false));
        // its source lines are still the source's, each with its own spans
        assert_eq!((d.lines[1].start, d.lines[1].end, drawn(src, &d, 1)), (8, 20, "three |four".into()));
        let disp = shaped(src, &d, 0);
        assert_eq!(disp.text, "one two three four five six");
        // every byte the rune it is: the spaces the newlines
        let at = |s: &str| disp.text.find(s).unwrap();
        assert_eq!((disp.map[7], disp.map[at(" five")]), (7, 20));
        assert_eq!(src.chars().nth(disp.map[7]), Some('\n'));
        assert_eq!((disp.map[at("three")], disp.map[at("four")], disp.map[at("five")], disp.map[at("six")]), (8, 16, 21, 28));
        assert!(disp.map.windows(2).all(|w| w[0] <= w[1]));
        assert_eq!(*disp.map.last().unwrap(), 31);
        // strong across the break: the space in it too
        let strong: Vec<&str> = disp.runs.iter().filter(|r| r.2.strong).map(|r| &disp.text[r.0..r.1]).collect();
        assert_eq!(strong, vec!["four five"]);
        // the blank line is the gap between blocks, as ever
        assert_eq!(d.lines[3].block, Block::Blank);
        assert_eq!(shaped(src, &d, 4).text, "next");
    }

    #[test]
    fn a_hard_break_starts_a_new_line_and_its_marks_are_not_drawn() {
        let src = "one  \ntwo\\\nthree\nfour";
        let d = Doc::parse(src);
        assert_eq!(owners(&d), vec![0, 1, 2, 2]);
        assert_eq!((drawn(src, &d, 0), drawn(src, &d, 1)), ("one".into(), "two".into()));
        assert_eq!(shaped(src, &d, 0).text, "one");
        assert_eq!(shaped(src, &d, 2).text, "three four");
        assert!(blocks(&d).iter().all(|b| *b == Block::Paragraph), "no gap between them");
    }

    #[test]
    fn a_list_items_continuation_lines_flow_into_it_indented_or_lazy() {
        let src = "- one\n  two\nlazy\n- next\n  1. deep\n     er";
        let d = Doc::parse(src);
        assert_eq!(owners(&d), vec![0, 0, 0, 3, 4, 4]);
        let disp = shaped(src, &d, 0);
        assert_eq!(disp.text, "one two lazy");
        // the indent after the newline is markup: one space, the newline
        assert_eq!((disp.map[3], disp.map[4]), (5, 8));
        assert_eq!(shaped(src, &d, 4).text, "deep er");
        assert_eq!((d.lines[0].marker, d.lines[0].list, d.lines[4].list), (Some(Marker::Bullet), 1, 2));
    }

    #[test]
    fn a_quotes_paragraph_flows_and_each_continuations_mark_is_not_drawn() {
        let src = "> one\n> two\nlazy\n\nout";
        let d = Doc::parse(src);
        assert_eq!(owners(&d), vec![0, 0, 0, 3, 4]);
        let disp = shaped(src, &d, 0);
        assert_eq!(disp.text, "one two lazy");
        assert_eq!((disp.map[3], disp.map[4]), (5, 8));
        assert_eq!(d.lines[0].quote, 1);
    }

    #[test]
    fn a_paragraph_flows_in_each_container_and_never_across_a_fence() {
        let src = ":::prompt\nask\nme\n:::\n:::aside\nby\nthe way\n:::fold s\n- a\n  b\n:::\n:::\nout\nside";
        let d = Doc::parse(src);
        assert_eq!(owners(&d), vec![0, 1, 1, 3, 4, 5, 5, 7, 8, 8, 10, 11, 12, 12]);
        assert_eq!((shaped(src, &d, 1).text, shaped(src, &d, 5).text, shaped(src, &d, 8).text, shaped(src, &d, 12).text), ("ask me".into(), "by the way".into(), "a b".into(), "out side".into()));
        assert_eq!((d.lines[9].fold, d.lines[8].fold), (Some(0), Some(0)));
    }

    #[test]
    fn a_flowed_lines_crlf_is_one_space_and_its_cr_is_not_drawn() {
        let src = "one\r\ntwo\r\n";
        let d = Doc::parse(src);
        assert_eq!(owners(&d), vec![0, 0, 2]);
        let disp = shaped(src, &d, 0);
        assert_eq!(disp.text, "one two");
        // the space is the newline; the CR before it is no byte of it
        assert_eq!(disp.map, vec![0, 1, 2, 4, 5, 6, 7, 8]);
        assert_eq!(src.chars().nth(4), Some('\n'));
    }

    #[test]
    fn a_paragraph_ends_where_markdown_ends_it_with_no_blank_line() {
        let src = "para\n- item\nmore\n```\ncode\n```\ntail\n# head\nlast";
        let d = Doc::parse(src);
        assert_eq!(owners(&d), vec![0, 1, 1, 3, 4, 5, 6, 7, 8]);
        assert_eq!(shaped(src, &d, 1).text, "item more");
        assert_eq!(blocks(&d)[3..8], [Block::Hidden, Block::Code(0), Block::Hidden, Block::Paragraph, Block::Heading(1)]);
        // a heading's lines are not flowed
        let src = "Title\ngoes on\n===";
        let d = Doc::parse(src);
        assert_eq!(owners(&d), vec![0, 1, 2]);
    }

    #[test]
    fn a_flowed_line_that_is_not_ascii_is_addressed_in_runes() {
        let src = "naïve *café\n→ thé* fin";
        let d = Doc::parse(src);
        assert_eq!(owners(&d), vec![0, 0]);
        let disp = shaped(src, &d, 0);
        assert_eq!(disp.text, "naïve café → thé fin");
        let at = |s: &str| disp.text.find(s).unwrap();
        assert_eq!(disp.map[at(" →")], 11);
        assert_eq!(src.chars().nth(disp.map[at("→")]), Some('→'));
        assert_eq!(src.chars().nth(disp.map[at("fin")]), Some('f'));
        assert_eq!(*disp.map.last().unwrap(), src.chars().count());
        // a link's label across the break is still one link
        let src = "see [the\ndocs](/d) now";
        let d = Doc::parse(src);
        assert_eq!(shaped(src, &d, 0).text, "see the docs now");
        assert_eq!(d.link_at(10).map(|(a, z)| runes(src, a, z)), Some("/d".into()));
        assert_eq!(runes(src, d.links[0].label.0, d.links[0].label.1), "the\ndocs");
    }

    #[test]
    fn a_lines_owner_is_the_first_line_of_the_line_it_is_flowed_into() {
        let d = Doc::parse("a\nb\nc\n\nd");
        assert_eq!((d.owner(0), d.owner(1), d.owner(2), d.owner(3), d.owner(4)), (0, 0, 0, 3, 4));
        assert_eq!(d.owner(99), 99, "no such line: itself");
        assert_eq!(d.owner(d.line_at(4)), 0);
    }

    #[test]
    fn a_lists_entries_are_taken_as_written_with_nothing_of_them_markup() {
        let src = "intro\n:::list\n*mod* `a` <T>\n# not a heading\n- > _x_\n```\n\u{200b}:::\n:::fold x\n:::\nafter";
        let d = Doc::parse(src);
        let entry = |n: usize| match &d.lines[n].block {
            Block::Entry { depth, title, detail } => (*depth, runes(src, title.0, title.1), detail.map(|(a, z)| runes(src, a, z))),
            b => panic!("line {n}: {b:?}"),
        };
        assert_eq!(entry(2), (0, "*mod* `a` <T>".into(), None));
        assert_eq!(entry(3).1, "# not a heading");
        assert_eq!(entry(4).1, "- > _x_");
        assert_eq!(entry(5).1, "```");
        assert_eq!(entry(7).1, ":::fold x");
        for n in 2..8 {
            let l = &d.lines[n];
            assert!(l.spans.iter().all(|s| s.style == Style::default()), "line {n}");
            assert_eq!(l.container, Container::List(0));
            assert_eq!((d.owner(n), l.fold), (n, None));
        }
        assert!(d.lines[2].hidden().is_empty() && d.lines[3].hidden().is_empty());
        assert_eq!(shaped(src, &d, 2).text, "*mod* `a` <T>");
        // a guarded line of colons is an entry, its guard not drawn
        assert_eq!((drawn(src, &d, 6), shaped(src, &d, 6).text), (":::".into(), ":::".into()));
        assert_eq!((d.lines[1].block.clone(), d.lines[8].block.clone(), d.lines[9].block.clone()), (Block::Hidden, Block::Hidden, Block::Paragraph));
        assert_eq!(d.lists, vec![List { lines: (2, 8), levels: false }]);
        assert!(d.folds.is_empty() && d.headings.is_empty() && d.codes.is_empty() && d.links.is_empty());
        assert_eq!(drawn(src, &d, 0), "intro");
    }

    #[test]
    fn an_entrys_depth_is_its_indent_four_spaces_or_a_tab_a_level() {
        let src = ":::list\nmod a\n    fn b\n\t\tfn c\n      fn d\n\n:::";
        let d = Doc::parse(src);
        let depth = |n: usize| match d.lines[n].block {
            Block::Entry { depth, .. } => depth,
            _ => 99,
        };
        assert_eq!((depth(1), depth(2), depth(3), depth(4)), (0, 1, 2, 1));
        assert_eq!((drawn(src, &d, 2), drawn(src, &d, 3)), ("fn b".into(), "fn c".into()));
        assert_eq!(d.lines[2].hidden(), vec![(d.lines[2].start, d.lines[2].start + 4)]);
        assert!(d.lists[0].levels);
        // a blank line in it is no row
        assert_eq!(d.lines[5].block, Block::Hidden);
    }

    #[test]
    fn what_follows_a_tab_in_an_entry_is_said_of_it() {
        let src = ":::list\n✗ cargo test\t2m ago › failed\tafter 3.0s\n:::";
        let d = Doc::parse(src);
        let Block::Entry { title, detail: Some(detail), .. } = d.lines[1].block.clone() else { panic!() };
        assert_eq!((runes(src, title.0, title.1), runes(src, detail.0, detail.1)), ("✗ cargo test".into(), "2m ago › failed\tafter 3.0s".into()));
        assert_eq!((title, detail.0), ((8, 20), 21));
        // only the first tab is not drawn
        assert_eq!(d.lines[1].hidden(), vec![(20, 21)]);
        let disp = shaped(src, &d, 1);
        assert_eq!(disp.text, "✗ cargo test 2m ago › failed after 3.0s");
        assert_eq!(disp.cells.len(), 2);
        assert_eq!(&disp.text[disp.cells[1].0..disp.cells[1].1], "2m ago › failed after 3.0s");
        // the space between them is the tab; each byte its rune
        assert_eq!(disp.map[disp.cells[0].1], 20);
        assert_eq!(disp.map[disp.cells[1].0], 21);
        assert!(disp.map.windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn a_lists_lines_are_never_flowed_into_one_another() {
        let src = ":::list\none\ntwo\n  three\n:::\npara\ngoes on";
        let d = Doc::parse(src);
        assert_eq!(owners(&d), vec![0, 1, 2, 3, 4, 5, 5]);
        assert_eq!((shaped(src, &d, 1).text, shaped(src, &d, 2).text), ("one".into(), "two".into()));
    }

    #[test]
    fn an_empty_list_has_no_entries_and_an_unterminated_one_runs_to_the_end() {
        let d = Doc::parse(":::list\n:::\nx");
        assert_eq!(d.lists, vec![List { lines: (1, 1), levels: false }]);
        assert_eq!(blocks(&d), vec![Block::Hidden, Block::Hidden, Block::Paragraph]);
        let src = "a\n:::list\nb *c*\n:::prompt\nd";
        let d = Doc::parse(src);
        assert_eq!(d.lists[0].lines, (2, 5));
        assert!(d.lines[2..].iter().all(|l| matches!(l.block, Block::Entry { .. }) && l.container == Container::List(0)));
        assert_eq!(drawn(src, &d, 3), ":::prompt");
        assert!(d.prompts.is_empty());
        // a list in a prompt is the prompt's text
        assert!(Doc::parse(":::prompt\n:::list\n:::").lists.is_empty());
    }

    #[test]
    fn what_is_said_of_an_entry_is_at_the_rows_right_or_after_its_title() {
        assert_eq!(detail_start(100., 60., 400., 16.), 340.);
        assert_eq!(detail_start(360., 60., 400., 16.), 376., "they would collide: after it and a gap");
        assert_eq!(detail_start(0., 0., 400., 16.), 400.);
    }

    #[test]
    fn running_text_is_as_wide_as_the_measure_at_most_and_a_narrow_room_is_as_it_was() {
        // a wide column: 36 ems of the text's size, whatever the room
        assert_eq!(measure(1600., 13., MEASURE), 468.);
        assert_eq!(measure(2400., 13., MEASURE), 468.);
        assert_eq!(measure(1600., 16., MEASURE), 576.);
        // a room under the measure is all the text's, as it always was
        assert_eq!(measure(400., 13., MEASURE), 400.);
        assert_eq!(measure(468., 13., MEASURE), 468.);
        assert_eq!(measure(0., 13., MEASURE), 0.);
    }

    #[test]
    fn a_tables_columns_are_as_wide_as_their_widest_cells() {
        let w = column_widths(&[vec![10., 40.], vec![30., 5., 7.], vec![]]);
        assert_eq!(w, vec![30., 40., 7.]);
        assert_eq!(column_starts(&w, 12.), vec![0., 42., 94.]);
        assert!(column_widths(&[]).is_empty());
    }

    #[test]
    fn a_table_is_as_wide_as_its_columns_and_the_gaps_between_them() {
        assert_eq!(columns_wide(&[30., 40., 7.], 12.), 101.);
        assert_eq!(columns_wide(&[30.], 12.), 30.);
        assert_eq!(columns_wide(&[], 12.), 0.);
        // where its last column ends, as its rows are set
        let w = [30., 40., 7.];
        assert_eq!(columns_wide(&w, 12.), column_starts(&w, 12.)[2] + w[2]);
    }

    #[test]
    fn a_row_drawn_as_its_source_is_every_rune_of_it_each_its_own() {
        let src = "| a | b |\n|---|--:|\n| `one`\t| **żółw** |\r\nafter";
        let d = Doc::parse(src);
        let l = &d.lines[2];
        let row = display_source(&runes(src, l.start, l.end), l.start);
        // its pipes and its marks with it, a tab a space, its CR not
        assert_eq!(row.text, "| `one` | **żółw** |");
        assert_eq!(row.tabs, vec![7]);
        assert_eq!(row.runs, vec![(0, row.text.len(), Style::default())]);
        // each byte the rune it is of, and last where the line's text ends
        let at = |word: &str| l.start + runes(src, l.start, l.end).chars().position(|c| word.starts_with(c)).unwrap();
        assert_eq!(row.map[0], l.start);
        assert_eq!(row.map[row.text.find('ż').unwrap()], at("ż"));
        assert_eq!(row.map[row.text.find("ół").unwrap()], at("ż") + 1);
        assert_eq!(*row.map.last().unwrap(), l.end - 1, "before its CR");
        assert_eq!(row.map.len(), row.text.len() + 1);
        assert!(row.map.windows(2).all(|w| w[0] <= w[1]));
        assert!(row.cells.is_empty(), "no cell is set at a column");
    }

    #[test]
    fn a_tables_columns_are_set_as_its_delimiter_row_says() {
        let src = "| name | n | mid | plain |\n|:--|--:|:-:|---|\n| a | 1 | x | y |";
        let d = Doc::parse(src);
        assert_eq!(d.tables[0].align, vec![Align::Left, Align::Right, Align::Center, Align::Left]);
        // a cell in a column from 100, 60 wide
        assert_eq!(cell_start(100., 60., 20., Align::Left), 100.);
        assert_eq!(cell_start(100., 60., 20., Align::Right), 140.);
        assert_eq!(cell_start(100., 60., 20., Align::Center), 120.);
        // the column's widest cell is where it is, however it is set
        for a in [Align::Left, Align::Center, Align::Right] {
            assert_eq!(cell_start(100., 60., 60., a), 100.);
        }
    }

    #[test]
    fn a_fold_toggled_opens_and_toggled_again_closes() {
        let mut open = std::collections::HashSet::new();
        assert!(toggle(&mut open, 7u32, 2));
        assert!(open.contains(&(7, 2)));
        assert!(toggle(&mut open, 7u32, 0));
        assert!(!toggle(&mut open, 7u32, 2));
        assert_eq!(open.into_iter().collect::<Vec<_>>(), vec![(7, 0)]);
    }

    #[test]
    fn what_is_measured_is_measured_once() {
        let c = Cached::new(Doc::parse("a"));
        let mut n = 0;
        for _ in 0..3 {
            let m = c.measured((0, 0, 0), || {
                n += 1;
                vec![1.]
            });
            assert_eq!(*m, vec![1.]);
        }
        assert_eq!(n, 1);
    }

    /// `src` read with every `mermaid` block reading as a diagram, or
    /// none: whatever `apex_mermaid` reads.
    fn read(src: &str, reads: bool) -> Doc {
        Doc::parse_by(src, &|_| reads)
    }

    /// What was asked of `src`'s `mermaid` blocks: each one's source.
    fn asked(src: &str) -> Vec<String> {
        let seen = RefCell::new(Vec::new());
        Doc::parse_by(src, &|d| {
            seen.borrow_mut().push(d.to_string());
            true
        });
        seen.into_inner()
    }

    #[test]
    fn a_mermaid_block_that_reads_is_one_line_the_diagram_and_the_rest_of_it_is_not_drawn() {
        let src = "before\n\n```mermaid\ngraph TD\n  A-->B\n```\nafter";
        let d = read(src, true);
        assert_eq!(blocks(&d), vec![Block::Paragraph, Block::Blank, Block::Figure(0), Block::Hidden, Block::Hidden, Block::Hidden, Block::Paragraph]);
        assert_eq!(d.figures, vec![Figure { line: 2, lines: (2, 6), what: What::Diagram(None) }]);
        assert!(d.codes.is_empty(), "no code block is left of it");
        // nothing of it is text, and none of its lines is flowed
        assert!(d.lines[2..6].iter().all(|l| l.spans.is_empty()));
        assert_eq!(owners(&d), (0..7).collect::<Vec<_>>());
        assert_eq!(drawn(src, &d, 6), "after");
        // which diagram a rune is on: its fence's line's, and no other's
        let at = |n: usize| d.lines[n].start;
        assert_eq!((d.figure_at(at(2)), d.figure_at(at(2) + 5), d.figure_at(d.lines[2].end)), (Some(0), Some(0), Some(0)));
        assert_eq!((d.figure_at(0), d.figure_at(at(3)), d.figure_at(at(5)), d.figure_at(at(6))), (None, None, None, None));
        assert_eq!(d.drawn_about(at(2)), None);
    }

    #[test]
    fn a_mermaid_block_that_does_not_read_is_the_code_block_it_is_written_as() {
        let src = "before\n\n```mermaid\ngraph TD\n  A-->B\n```\nafter";
        let d = read(src, false);
        assert_eq!(blocks(&d), vec![Block::Paragraph, Block::Blank, Block::Hidden, Block::Code(0), Block::Code(0), Block::Hidden, Block::Paragraph]);
        assert_eq!(d.codes, vec![Code { lines: (3, 5), cols: 8, first: 8, lang: "mermaid".into() }]);
        assert!(d.figures.is_empty());
        assert_eq!((drawn(src, &d, 3), drawn(src, &d, 4)), ("graph TD".into(), "  A-->B".into()));
        assert_eq!(d.figure_at(d.lines[2].start), None);
        // as any other language's is
        let other = src.replace("mermaid", "haskell");
        assert_eq!(blocks(&read(&other, true)), blocks(&d));
    }

    #[test]
    fn what_is_asked_of_a_mermaid_block_is_its_source_without_its_fences() {
        assert_eq!(asked("```mermaid\ngraph TD\n  A-->B\n```\n"), vec!["graph TD\n  A-->B\n"]);
        assert_eq!(asked("~~~~mermaid title=x\nsequenceDiagram\n~~~~"), vec!["sequenceDiagram\n"]);
        // a list's indent and a quote's marks are not its source
        assert_eq!(asked("- item\n\n  ```mermaid\n  graph TD\n    A-->B\n  ```\n"), vec!["graph TD\n  A-->B\n"]);
        assert_eq!(asked("> ```mermaid\n> graph TD\n> ```\n"), vec!["graph TD\n"]);
        assert_eq!(asked("```mermaid\n```\n"), vec![""], "an empty one is asked too");
    }

    #[test]
    fn only_a_fenced_block_whose_first_word_is_mermaid_is_asked() {
        for src in ["```text mermaid\ngraph TD\n```", "```rust\nlet mermaid = 1;\n```", "```\nmermaid\n```", "    ```mermaid\n    graph TD\n", "a `mermaid` diagram\n\nmermaid\n", "```mermaidjs\ngraph TD\n```"] {
            assert!(asked(src).is_empty(), "{src}");
            let d = read(src, true);
            assert!(d.figures.is_empty() && !d.lines.iter().any(|l| matches!(l.block, Block::Figure(_))), "{src}");
            assert_eq!(d, read(src, false), "{src}");
        }
        assert_eq!(read("```text mermaid\ngraph TD\n```", true).codes.len(), 1);
    }

    #[test]
    fn an_unterminated_mermaid_block_is_a_diagram_to_the_end() {
        let src = "text\n```mermaid\ngraph TD\n  A-->B";
        let d = read(src, true);
        assert_eq!(blocks(&d), vec![Block::Paragraph, Block::Figure(0), Block::Hidden, Block::Hidden]);
        assert_eq!(d.figures[0].lines, (1, 4));
        assert_eq!(asked(src), vec!["graph TD\n  A-->B"]);
        // and, not reading, code to the end
        let d = read(src, false);
        assert_eq!(blocks(&d), vec![Block::Paragraph, Block::Hidden, Block::Code(0), Block::Code(0)]);
        assert_eq!(d.codes[0].lines, (2, 4));
    }

    #[test]
    fn a_diagram_in_a_list_item_or_a_quote_is_as_deep_as_a_code_block_there() {
        let list = "- item\n\n  ```mermaid\n  graph TD\n  ```\n- next";
        let quote = "> said\n>\n> ```mermaid\n> graph TD\n> ```\n> more";
        for src in [list, quote] {
            let (d, code) = (read(src, true), read(src, false));
            assert_eq!(blocks(&d)[2..5], [Block::Figure(0), Block::Hidden, Block::Hidden], "{src}");
            assert_eq!(blocks(&code)[2..5], [Block::Hidden, Block::Code(0), Block::Hidden], "{src}");
            // set in as the code block is, which is how far its line is
            let depth = |d: &Doc| d.lines.iter().map(|l| (l.quote, l.list)).collect::<Vec<_>>();
            assert_eq!(depth(&d), depth(&code), "{src}");
            assert_eq!(d.figures[0].lines, (2, 5), "{src}");
        }
        assert_eq!((read(list, true).lines[2].list, read(quote, true).lines[2].quote), (1, 1));
        assert_eq!(drawn(list, &read(list, true), 5), "next");
        assert_eq!(drawn(quote, &read(quote, true), 5), "more");
        // an item that starts with one: the marker's line is the diagram's
        let d = read("1. ```mermaid\n   graph TD\n   ```\n2. two", true);
        assert_eq!(blocks(&d), vec![Block::Figure(0), Block::Hidden, Block::Hidden, Block::Paragraph]);
        assert_eq!(d.lines[0].list, 1);
    }

    #[test]
    fn a_diagram_in_an_aside_or_a_fold_is_in_it_and_a_prompts_is_code() {
        let d = read(":::aside\n```mermaid\ngraph TD\n```\n:::\nafter", true);
        assert_eq!(blocks(&d), vec![Block::Hidden, Block::Figure(0), Block::Hidden, Block::Hidden, Block::Hidden, Block::Paragraph]);
        assert_eq!((d.lines[1].container, d.lines[5].container), (Container::Aside, Container::None));
        // a fold's: one of its body's lines, not drawn while it is closed
        let d = read(":::fold Drew it\n```mermaid\ngraph TD\n```\n:::", true);
        assert_eq!(blocks(&d), vec![Block::Summary(0), Block::Figure(0), Block::Hidden, Block::Hidden, Block::Hidden]);
        assert_eq!((d.lines[1].fold, d.folds[0].body), (Some(0), (1, 4)));
        // a container's fence in a diagram is the diagram's source
        let src = ":::aside\n```mermaid\ngraph TD\n:::\n```\n:::";
        assert_eq!(asked(src), vec!["graph TD\n:::\n"]);
        assert_eq!(read(src, true).figures[0].lines, (1, 5));
        // what the user wrote is shown as written
        let src = ":::prompt\n```mermaid\ngraph TD\n```\n:::";
        assert!(asked(src).is_empty());
        assert_eq!(blocks(&read(src, true)), vec![Block::Hidden, Block::Hidden, Block::Code(0), Block::Hidden, Block::Hidden]);
    }

    #[test]
    fn two_diagrams_and_the_code_between_them_are_each_numbered_among_their_own() {
        let src = "```mermaid\ngraph TD\n```\n\n```rust\nx\n```\n\n```mermaid\npie\n```\n\n~~~mermaid\ngraph LR\n~~~";
        // (the flowcharts read, the pie does not)
        let d = Doc::parse_by(src, &|d| d.starts_with("graph"));
        use Block::{Blank, Hidden};
        assert_eq!(blocks(&d), vec![Block::Figure(0), Hidden, Hidden, Blank, Hidden, Block::Code(0), Hidden, Blank, Hidden, Block::Code(1), Hidden, Blank, Block::Figure(1), Hidden, Hidden]);
        assert_eq!(d.figures.iter().map(|g| (g.line, g.lines)).collect::<Vec<_>>(), vec![(0, (0, 3)), (12, (12, 15))]);
        assert_eq!(d.codes, vec![Code { lines: (5, 6), cols: 1, first: 1, lang: "rust".into() }, Code { lines: (9, 10), cols: 3, first: 3, lang: "mermaid".into() }]);
        assert_eq!((d.figure_at(d.lines[12].start), d.figure_at(d.lines[9].start)), (Some(1), None));
        assert_eq!(asked(src), vec!["graph TD\n", "pie\n", "graph LR\n"]);
    }

    #[test]
    fn a_diagram_whose_lines_end_in_crlf_is_read_without_them() {
        let src = "a\r\n\r\n```mermaid\r\ngraph TD\r\n  A-->B\r\n```\r\nb";
        assert_eq!(asked(src), vec!["graph TD\n  A-->B\n"]);
        let d = read(src, true);
        assert_eq!(blocks(&d), vec![Block::Paragraph, Block::Blank, Block::Figure(0), Block::Hidden, Block::Hidden, Block::Hidden, Block::Paragraph]);
        assert_eq!(d.figures[0].lines, (2, 6));
        assert_eq!((drawn(src, &d, 0), drawn(src, &d, 6)), ("a".into(), "b".into()));
        let d = read(src, false);
        assert_eq!((blocks(&d)[2..6].to_vec(), drawn(src, &d, 3)), (vec![Block::Hidden, Block::Code(0), Block::Code(0), Block::Hidden], "graph TD".into()));
    }

    #[test]
    fn a_document_keeps_each_diagram_it_draws_as_it_was_read() {
        // (whatever `apex_mermaid` reads today: a diagram is kept if and
        // only if it does, and what does not read is code)
        let (flow, gantt) = ("graph TD\n  A-->B\n", "gantt\n  title A plan\n");
        let src = format!("```mermaid\n{flow}```\n\n```mermaid\n{gantt}```\n");
        let d = Doc::parse(&src);
        let reads: Vec<bool> = [flow, gantt].iter().map(|s| apex_mermaid::parse(s).is_ok()).collect();
        assert_eq!(d.figures.len(), reads.iter().filter(|r| **r).count());
        assert_eq!(d.codes.len(), reads.iter().filter(|r| !**r).count());
        assert!(d.figures.iter().all(|g| matches!(g.what, What::Diagram(Some(_)))));
        assert_eq!(d, {
            let mut by = Doc::parse_by(&src, &|s| apex_mermaid::parse(s).is_ok());
            by.figures.iter_mut().for_each(|g| g.what = What::Diagram(apex_mermaid::parse(if g.line == 0 { flow } else { gantt }).ok()));
            by
        });
        // with none in it, nothing is asked and nothing kept
        assert!(Doc::parse("# t\n\n```rust\nfn a() {}\n```\n").figures.is_empty());
    }

    #[test]
    fn a_diagram_is_drawn_as_it_is_where_it_fits_and_smaller_where_it_does_not_but_never_under_half() {
        assert_eq!(figure_fit(300., 200., 600., FIGURE_LEAST), (1., 200.), "it fits: not made larger");
        assert_eq!(figure_fit(600., 200., 600., FIGURE_LEAST), (1., 200.));
        assert_eq!(figure_fit(800., 200., 600., FIGURE_LEAST), (0.75, 150.), "to the room's width");
        assert_eq!(figure_fit(1200., 200., 600., FIGURE_LEAST), (0.5, 100.));
        assert_eq!(figure_fit(4000., 200., 600., FIGURE_LEAST), (0.5, 100.), "half, and cut at the edge");
        // no room, nothing to draw: no nonsense
        assert_eq!(figure_fit(400., 200., 0., FIGURE_LEAST), (0.5, 100.));
        assert_eq!(figure_fit(400., 200., -8., FIGURE_LEAST), (0.5, 100.));
        assert_eq!(figure_fit(0., 0., 600., FIGURE_LEAST), (1., 0.));
    }

    #[test]
    fn a_tall_diagram_is_scrolled_across_in_rows_as_many_as_its_line_has_runes_for() {
        assert_eq!(figure_rows(0., 10), 1);
        assert_eq!(figure_rows(90., 10), 1);
        assert_eq!(figure_rows(FIGURE_ROW, 10), 1);
        assert_eq!(figure_rows(FIGURE_ROW + 1., 10), 2);
        assert_eq!(figure_rows(700., 10), 6);
        assert_eq!(figure_rows(5000., 10), 10, "no more than it has runes: each row taller");
        assert_eq!(figure_rows(5000., 0), 1);
    }

    #[test]
    fn a_diagram_is_laid_out_once_for_its_faces() {
        let c = Cached::new(Doc::parse("a"));
        let mut n = 0;
        let mut lay = |key| {
            c.scene(key, || {
                n += 1;
                apex_mermaid::Scene { width: 10. * n as f32, height: 5., items: Vec::new() }
            })
            .width
        };
        assert_eq!((lay((0, 1)), lay((0, 1)), lay((0, 1))), (10., 10., 10.));
        // another diagram, and the same in other faces, are laid out anew
        assert_eq!((lay((1, 1)), lay((0, 2)), lay((1, 1)), lay((0, 1))), (20., 30., 20., 10.));
        assert_eq!(n, 3);
    }

    fn centred(d: &Doc) -> Vec<bool> {
        d.lines.iter().map(|l| l.center).collect()
    }

    #[test]
    fn a_centred_paragraph_is_what_is_in_it_centred_and_its_tags_are_not_drawn() {
        let src = "<p align=\"center\">\n  <b>Apex</b><br>\n  an editor\n</p>\n\nafter";
        let d = Doc::parse(src);
        assert_eq!(blocks(&d), vec![Block::Hidden, Block::Paragraph, Block::Paragraph, Block::Hidden, Block::Blank, Block::Paragraph]);
        assert_eq!((drawn(src, &d, 1), drawn(src, &d, 2)), ("Apex".into(), "an editor".into()), "without the room round them");
        assert!(d.lines[1].spans[0].style.strong && !d.lines[2].spans[0].style.strong);
        assert_eq!(centred(&d), vec![true, true, true, true, false, false]);
        // its lines are each a line: none flowed into another
        assert_eq!(owners(&d), (0..6).collect::<Vec<_>>());
        // one that is not centred is its words all the same
        let d = Doc::parse("<div>\nhello\n</div>");
        assert_eq!(blocks(&d), vec![Block::Hidden, Block::Paragraph, Block::Hidden]);
        assert_eq!(centred(&d), vec![false; 3]);
        assert_eq!(centred(&Doc::parse("<p align=\"right\">\nx\n</p>")), vec![false; 3]);
    }

    #[test]
    fn what_is_centred_is_centred_across_the_blank_lines_markdown_cuts_html_at() {
        let src = "<div align=\"center\">\n\n# Title\n\nsome *text*\n\n</div>\n\nafter";
        let d = Doc::parse(src);
        assert_eq!(blocks(&d), vec![Block::Hidden, Block::Blank, Block::Heading(1), Block::Blank, Block::Paragraph, Block::Blank, Block::Hidden, Block::Blank, Block::Paragraph]);
        assert_eq!(centred(&d), vec![true, true, true, true, true, true, true, false, false]);
        assert_eq!(drawn(src, &d, 4), "some |text");
        // a paragraph in a centred division ends with itself
        let d = Doc::parse("<div align=\"center\">\n<p>\none\n</p>\ntwo\n</div>\nthree");
        assert_eq!(centred(&d)[..6], [true; 6]);
        // never closed: to the end
        let d = Doc::parse("text\n\n<p align=\"center\">\n\nmore\n\nand more");
        assert_eq!(centred(&d), vec![false, false, true, true, true, true, true]);
    }

    #[test]
    fn a_br_ends_its_line_and_among_words_is_a_space_that_is_its_own_rune() {
        let src = "one<br>two\nthree<br>\nfour<br/>\nfive";
        let d = Doc::parse(src);
        // the first two source lines are one line; a `<br>` at a line's
        // end ends it
        assert_eq!(owners(&d), vec![0, 0, 2, 3]);
        let row = shaped(src, &d, 0);
        assert_eq!(row.text, "one two three");
        // the space is the `<` of its `<br>`, and the rest of that is markup
        assert_eq!((row.map[3], runes(src, row.map[3], row.map[3] + 4)), (3, "<br>".into()));
        assert_eq!(runes(src, row.map[4], row.map[4] + 3), "two");
        assert_eq!((shaped(src, &d, 2).text, shaped(src, &d, 3).text), ("four".into(), "five".into()));
        // in a table's cell, where there is one line
        let src = "| a |\n|---|\n| 1<br>2 |";
        assert_eq!(shaped(src, &Doc::parse(src), 2).text, "1 2");
    }

    #[test]
    fn details_are_a_fold_whose_summary_is_the_summarys() {
        let src = "<details>\n<summary>More <b>here</b></summary>\n\nbody *text*\n\n</details>\n\nafter";
        let d = Doc::parse(src);
        assert_eq!(blocks(&d), vec![Block::Hidden, Block::Summary(0), Block::Blank, Block::Paragraph, Block::Blank, Block::Hidden, Block::Blank, Block::Paragraph]);
        assert_eq!(drawn(src, &d, 1), "More |here");
        let f = &d.folds[0];
        assert_eq!((f.line, f.body, runes(src, f.summary.0, f.summary.1)), (1, (2, 5), "More <b>here".into()));
        assert_eq!(d.lines.iter().map(|l| l.fold).collect::<Vec<_>>(), vec![None, None, Some(0), Some(0), Some(0), None, None, None]);
        assert_eq!((d.summary_at(d.lines[1].start + 12), d.fold_of(d.lines[3].start), d.fold_of(d.lines[7].start)), (Some(0), Some(0), None));
        assert_eq!(drawn(src, &d, 3), "body |text", "its body is markdown, between blank lines");
        // on one line; with no summary, a fold with nothing said of it
        let d = Doc::parse("<details><summary>Steps</summary>\n\nbody\n\n</details>");
        assert_eq!(blocks(&d), vec![Block::Summary(0), Block::Blank, Block::Paragraph, Block::Blank, Block::Hidden]);
        assert_eq!(d.folds[0].body, (1, 4));
        let d = Doc::parse("<details>\n\nbody\n\n</details>");
        assert_eq!((blocks(&d)[0].clone(), d.folds[0].summary.0 >= d.folds[0].summary.1, d.folds[0].body), (Block::Summary(0), true, (1, 4)));
        // all of it one block, with no blank line in it
        let src = "<details>\n<summary>S</summary>\nplain <i>text</i>\n</details>\nafter";
        let d = Doc::parse(src);
        assert_eq!(blocks(&d)[..4], [Block::Hidden, Block::Summary(0), Block::Paragraph, Block::Hidden]);
        assert_eq!((d.folds[0].body, d.lines[2].fold, drawn(src, &d, 2)), ((2, 3), Some(0), "plain |text".into()));
    }

    #[test]
    fn details_never_closed_run_to_the_end_and_none_is_a_fold_in_a_fold() {
        let d = Doc::parse("<details><summary>S</summary>\n\none\n\ntwo");
        assert_eq!((d.folds.len(), d.folds[0].body), (1, (1, 5)));
        assert!(d.lines[1..].iter().all(|l| l.fold == Some(0)));
        // in a fold's body: its summary is a line of that fold
        let src = ":::fold Steps\n<details><summary>inner</summary>\n\nbody\n\n</details>\n:::";
        let d = Doc::parse(src);
        assert_eq!(d.folds.len(), 1);
        assert_eq!((d.lines[1].block.clone(), d.lines[1].fold, drawn(src, &d, 1)), (Block::Paragraph, Some(0), "inner".into()));
        // and in details: the outer is the fold
        let src = "<details><summary>outer</summary>\n\n<details><summary>inner</summary>\n\nbody\n\n</details>\n\nrest\n\n</details>\n\nafter";
        let d = Doc::parse(src);
        assert_eq!((d.folds.len(), d.folds[0].body), (1, (1, 10)));
        assert_eq!((drawn(src, &d, 2), d.lines[8].fold, d.lines[12].fold), ("inner".into(), Some(0), None));
    }

    #[test]
    fn the_tables_tags_in_a_line_are_what_they_say_and_any_other_is_its_text() {
        let src = "press <kbd>cmd</kbd>, H<sub>2</sub>O, <b>b</b> <i>i</i> <em>e</em> <strong>s</strong> <code>c</code> <a href=\"x.md\">go <b>now</b></a> <span>no</span>";
        let d = Doc::parse(src);
        let st = Style::default();
        let got: Vec<(String, Style)> = d.lines[0].spans.iter().map(|s| (runes(src, s.start, s.end), s.style)).collect();
        let has = |t: &str, style: Style| assert!(got.contains(&(t.to_string(), style)), "{t}: {got:?}");
        has("cmd", Style { code: true, ..st });
        has("2", st);
        has("b", Style { strong: true, ..st });
        has("i", Style { emph: true, ..st });
        has("e", Style { emph: true, ..st });
        has("s", Style { strong: true, ..st });
        has("c", Style { code: true, ..st });
        has("go ", Style { link: Some(0), ..st });
        has("now", Style { link: Some(0), strong: true, ..st });
        assert_eq!(shaped(src, &d, 0).text, "press cmd, H2O, b i e s c go now <span>no</span>");
        // the link: where it goes, and its words
        let l = &d.links[0];
        assert_eq!((runes(src, l.dest.0, l.dest.1), runes(src, l.label.0, l.label.1)), ("x.md".into(), "go <b>now".into()));
        let at = src.find("go ").unwrap();
        assert_eq!(d.link_at(at).map(|(a, z)| runes(src, a, z)), Some("x.md".into()));
        // every rune drawn is the source's own
        let row = shaped(src, &d, 0);
        for (i, c) in row.text.char_indices() {
            assert_eq!(runes(src, row.map[i], row.map[i] + 1), c.to_string());
        }
        // what a tag says of its words ends with its paragraph
        let d = Doc::parse("<b>never closed\n\nnext");
        assert!(d.lines[0].spans[0].style.strong && !d.lines[2].spans[0].style.strong);
    }

    #[test]
    fn a_comment_is_nothing() {
        let src = "text <!-- a note --> more\n\n<!-- a block\nof comment, with <table> in it -->\n\nafter";
        let d = Doc::parse(src);
        assert_eq!(shaped(src, &d, 0).text, "text  more");
        assert_eq!(blocks(&d), vec![Block::Paragraph, Block::Blank, Block::Hidden, Block::Hidden, Block::Blank, Block::Paragraph]);
        assert!(d.lines[2].spans.is_empty() && d.lines[3].spans.is_empty());
    }

    fn image(d: &Doc, i: usize) -> (usize, String, Option<u32>, Option<u32>) {
        match &d.figures[i] {
            Figure { line, what: What::Image { path, width, height }, .. } => (*line, path.clone(), *width, *height),
            f => panic!("{f:?}"),
        }
    }

    #[test]
    fn an_image_alone_on_its_line_is_a_figure_and_among_words_its_description() {
        let src = "![A cat](img/cat.png \"title\")\n\nsee ![inline](a.png) here\n\ntext\n![b](b.png)\nmore";
        let d = Doc::parse(src);
        assert_eq!(blocks(&d), vec![Block::Figure(0), Block::Blank, Block::Paragraph, Block::Blank, Block::Paragraph, Block::Figure(1), Block::Paragraph]);
        assert_eq!((image(&d, 0), image(&d, 1)), ((0, "img/cat.png".into(), None, None), (5, "b.png".into(), None, None)));
        assert_eq!(d.figures[0].lines, (0, 1));
        // its description is still its line's text: what is drawn until
        // it is read, a link to it
        assert_eq!((drawn(src, &d, 0), d.lines[0].spans[0].style.link), ("A cat".into(), Some(0)));
        assert_eq!(drawn(src, &d, 2), "see |inline| here");
        // a line of words is not flowed across it
        assert_eq!(owners(&d), (0..7).collect::<Vec<_>>());
        // B3 anywhere on its line takes where it is from
        let from = |off: usize| d.image_at(off).map(|(a, z)| runes(src, a, z));
        assert_eq!((from(0), from(4), from(d.lines[5].start)), (Some("img/cat.png".into()), Some("img/cat.png".into()), Some("b.png".into())));
        assert_eq!((d.image_at(d.lines[2].start), d.figure_at(d.lines[2].start)), (None, None));
        // in a link, alone: a figure all the same
        let d = Doc::parse("[![logo](logo.png)](https://x.org)");
        assert_eq!((blocks(&d), image(&d, 0).1), (vec![Block::Figure(0)], "logo.png".into()));
        // two on a line, or one with words: descriptions
        for src in ["![a](a.png) ![b](b.png)", "![a](a.png) and words", "- ![a](a.png)", "# ![a](a.png)"] {
            assert!(Doc::parse(src).figures.is_empty(), "{src}");
        }
    }

    #[test]
    fn an_image_that_is_not_a_file_of_the_host_is_never_a_figure() {
        for at in ["http://x.org/a.png", "https://x.org/a.png", "data:image/png;base64,iVBORw0KGgo=", "//cdn.x.org/a.png", "file:///etc/passwd", "ftp://x/a.png"] {
            for src in [format!("![far]({at})"), format!("<img src=\"{at}\" alt=\"far\">"), format!("<p align=\"center\"><img src=\"{at}\" alt=\"far\" width=\"20\"></p>")] {
                let d = Doc::parse(&src);
                assert!(d.figures.is_empty(), "{src}");
                // its description, a link to where it is
                assert_eq!(drawn(&src, &d, 0), "far", "{src}");
                assert_eq!(d.link_at(d.lines[0].spans[0].start).map(|(a, z)| runes(&src, a, z)).as_deref(), Some(at), "{src}");
            }
        }
    }

    #[test]
    fn an_img_is_an_image_with_the_size_it_says_centred_where_its_paragraph_is() {
        let src = "<p align=\"center\"><img src=\"docs/space-bunny.png\" alt=\"The Apex space bunny\" width=\"200\"></p>\n\n# Apex";
        let d = Doc::parse(src);
        assert_eq!(blocks(&d), vec![Block::Figure(0), Block::Blank, Block::Heading(1)]);
        assert_eq!(image(&d, 0), (0, "docs/space-bunny.png".into(), Some(200), None));
        assert_eq!(centred(&d), vec![true, false, false]);
        assert_eq!(drawn(src, &d, 0), "The Apex space bunny");
        assert_eq!(d.image_at(0).map(|(a, z)| runes(src, a, z)), Some("docs/space-bunny.png".into()));
        // over lines, one of two, and one with nothing said of it
        let src = "<div align=\"center\">\n  <img src=\"a.png\" height=\"40\">\n  <img src=\"https://x.org/b.png\" alt=\"b\">\n</div>";
        let d = Doc::parse(src);
        assert_eq!(blocks(&d), vec![Block::Hidden, Block::Figure(0), Block::Paragraph, Block::Hidden]);
        assert_eq!(image(&d, 0), (1, "a.png".into(), None, Some(40)));
        assert_eq!((drawn(src, &d, 1), drawn(src, &d, 2)), ("a.png".into(), "b".into()), "with no description, where it is from");
        // a tag over lines: on the line its description is on
        let src = "<img\n  alt=\"A\"\n  src=\"a.png\"\n  width=\"40\">\n\nafter";
        let d = Doc::parse(src);
        assert_eq!(blocks(&d), vec![Block::Hidden, Block::Figure(0), Block::Hidden, Block::Hidden, Block::Blank, Block::Paragraph]);
        assert_eq!(image(&d, 0), (1, "a.png".into(), Some(40), None));
        // in a link, in a line of its own; and two on a line, which are
        // their descriptions
        let d = Doc::parse("<a href=\"https://x.org\"><img src=\"a.png\" alt=\"A\"></a>");
        assert_eq!((blocks(&d), image(&d, 0).1), (vec![Block::Figure(0)], "a.png".into()));
        let src = "<p align=\"center\"><img src=\"a.png\" alt=\"A\"> <img src=\"b.png\" alt=\"B\"></p>";
        let d = Doc::parse(src);
        assert_eq!((d.figures.len(), drawn(src, &d, 0), d.lines[0].center), (0, "A| |B".into(), true));
    }

    #[test]
    fn the_readme_starts_with_its_picture_and_has_its_screenshot() {
        let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../README.md")).unwrap();
        let d = Doc::parse(&src);
        assert_eq!(image(&d, 0), (0, "docs/space-bunny.png".into(), Some(200), None));
        assert!(d.lines[0].center);
        assert!(d.figures.iter().any(|f| matches!(&f.what, What::Image { path, .. } if path == "docs/screenshot.png")));
        // nothing of it is HTML shown as text
        assert!(!(0..d.lines.len()).any(|n| drawn(&src, &d, n).contains("<p") || drawn(&src, &d, n).contains("<img")));
    }

    #[test]
    fn an_image_is_its_own_size_or_what_its_img_says_at_most_and_as_small_as_its_room() {
        assert_eq!(image_size((400., 300.), None, None), (400., 300.));
        assert_eq!(image_size((400., 300.), Some(200), None), (200., 150.));
        assert_eq!(image_size((400., 300.), None, Some(30)), (40., 30.));
        assert_eq!(image_size((400., 300.), Some(200), Some(30)), (40., 30.), "the smaller, in its shape");
        assert_eq!(image_size((400., 300.), Some(800), Some(900)), (400., 300.), "never larger");
        assert_eq!(image_size((0., 300.), Some(10), None), (0., 0.));
        // in its room: all of it, however narrow that is
        assert_eq!(figure_fit(200., 150., 600., IMAGE_LEAST), (1., 150.), "never larger");
        assert_eq!(figure_fit(1200., 900., 600., IMAGE_LEAST), (0.5, 450.));
        assert_eq!(figure_fit(3000., 1500., 300., IMAGE_LEAST), (0.1, 150.), "under a diagram's half");
        assert_eq!(figure_fit(3000., 1500., 300., FIGURE_LEAST), (0.5, 750.));
    }

    fn code(src: &str, i: usize) -> String {
        Doc::parse(src).code(src, i).unwrap()
    }

    #[test]
    fn what_is_copied_of_a_code_block_is_its_lines_without_its_fences() {
        assert_eq!(code("```rust\nfn a() {}\n\n\tb\n```\nafter", 0), "fn a() {}\n\n\tb");
        // whatever it is called, and with tildes
        assert_eq!(code("~~~\nx\n~~~", 0), "x");
        // one indented: without its indent, and what is further in kept
        assert_eq!(code("para\n\n    one\n      two\n\nafter", 0), "one\n  two");
        // a block with a fence in it, in a longer one
        assert_eq!(code("````md\n```sh\nls\n```\n````\n", 0), "```sh\nls\n```");
        // never closed: to the end
        assert_eq!(code("```\na\nb", 0), "a\nb");
        // the second of two
        assert_eq!(code("```\na\n```\n\n```\nb\n```", 1), "b");
        assert_eq!(Doc::parse("no code").code("no code", 0), None);
    }

    #[test]
    fn what_is_copied_of_a_block_in_a_list_or_a_quote_has_none_of_their_indent() {
        assert_eq!(code("- item\n\n  ```sh\n  ls -l\n    deeper\n  ```\n", 0), "ls -l\n  deeper");
        assert_eq!(code("1. item\n   ```\n   a\n\n   b\n   ```", 0), "a\n\nb");
        assert_eq!(code("> ```\n> a\n>\n>   b\n> ```", 0), "a\n\n  b");
        assert_eq!(code("> - x\n>   ```\n>   y\n>   ```", 0), "y");
    }

    #[test]
    fn what_is_copied_has_no_cr_and_an_empty_block_is_nothing() {
        assert_eq!(code("```\r\na\r\n\r\nb\r\n```\r\n", 0), "a\n\nb");
        assert_eq!(code("```\n```", 0), "");
        assert_eq!(code("```sh\n```\nafter", 0), "");
        // a line that is not ascii: its runes
        assert_eq!(code("é\n\n```\nλ = «x»\n```", 0), "λ = «x»");
    }

    #[test]
    fn what_is_copied_is_the_runes_the_block_draws_and_a_diagram_has_none() {
        let src = "- a\n\n  ```\n  one\n  \ttwo\n  ```\n";
        let d = Doc::parse(src);
        let c = &d.codes[0];
        // each line as it is shaped, a tab there a space
        let shown: Vec<String> = (c.lines.0..c.lines.1).map(|n| display(runes(src, d.lines[n].start, d.lines[n].end).as_str(), &d, n).text).collect();
        assert_eq!(shown.join("\n"), d.code(src, 0).unwrap().replace('\t', " "));
        // a handle is nothing of the document: its lines are the text's
        assert_eq!(d.lines.len(), src.split('\n').count());
        // a diagram is no code block, and has nothing to copy
        let src = "```mermaid\ngraph TD\n```";
        let d = Doc::parse_by(src, &|_| true);
        assert_eq!((d.codes.len(), d.code(src, 0)), (0, None));
    }

    #[test]
    fn a_fenced_block_keeps_its_info_word_and_one_without_has_none() {
        let langs = |src: &str| Doc::parse(src).codes.iter().map(|c| c.lang.clone()).collect::<Vec<_>>();
        assert_eq!(langs("```sh\nls\n```\n\n~~~rust title=x\nfn a() {}\n~~~\n\n```\nplain\n```\n\n    indented\n"), vec!["sh", "rust", "", ""]);
        assert_eq!(langs("- item\n\n  ```diff\n  +a\n  ```\n\n> ```Python\n> x\n> ```\n"), vec!["diff", "Python"], "as written, wherever the block is");
        assert_eq!(langs("```c\nnever closed"), vec!["c"]);
        assert_eq!(langs("$$\nx\n$$\n"), vec![""], "mathematics says none");
        // it is no line of the block and no text of it
        let src = "```sh\nls\n```";
        let d = Doc::parse(src);
        assert_eq!((d.lines[0].block.clone(), d.code(src, 0).unwrap()), (Block::Hidden, "ls".to_string()));
    }

    #[test]
    fn a_blocks_info_word_is_left_of_its_handle_and_only_clear_of_its_first_line() {
        // a wash to 300, the handle's 23 of its right, 6 between things
        assert_eq!(lang_start(300., 100., 24., 23., 6.), Some(247.));
        // the first line reaching under where it would be: not said
        assert_eq!(lang_start(300., 241., 24., 23., 6.), Some(247.));
        assert_eq!(lang_start(300., 242., 24., 23., 6.), None);
        assert_eq!(lang_start(60., 10., 24., 23., 6.), None, "nor in a wash too narrow");
        assert_eq!(lang_start(300., 100., 0., 23., 6.), None, "and no word is none");
    }

    #[test]
    fn a_diffs_lines_are_added_or_removed_by_their_first_rune_and_its_files_names_are_neither() {
        assert_eq!((change("+let x = 1;"), change("-let x = 0;")), (Some(Change::Added), Some(Change::Removed)));
        assert_eq!((change("+"), change("-")), (Some(Change::Added), Some(Change::Removed)), "a blank line added, and one removed");
        assert_eq!((change("+++ b/src/main.rs"), change("--- a/src/main.rs"), change("+++"), change("---")), (None, None, None, None));
        assert_eq!((change("+++\tb/x\t2026"), change("--- /dev/null")), (None, None));
        assert_eq!((change(" context"), change("@@ -1,3 +1,4 @@"), change(""), change("diff --git a/x b/x")), (None, None, None, None));
        // a line added that itself begins with pluses, or removed with dashes
        assert_eq!((change("+++i;"), change("--x;"), change("---x")), (Some(Change::Added), Some(Change::Removed), Some(Change::Removed)));
        assert!(is_diff("diff") && is_diff("Diff") && is_diff("patch"));
        assert!(!is_diff("") && !is_diff("rust") && !is_diff("differ"));
    }

    #[test]
    fn a_code_block_knows_how_wide_its_first_line_is() {
        let d = Doc::parse("```\nab\nabcdef\n```\n\n```\n\tx\n```\n\n```\n```");
        assert_eq!(d.codes.iter().map(|c| (c.first, c.cols)).collect::<Vec<_>>(), vec![(2, 6), (5, 5), (0, 0)]);
    }

    /// Where the link whose label has `word` goes, from `dir`.
    fn goes(src: &str, word: &str, dir: &str) -> Option<Dest> {
        Doc::parse(src).follows(src.find(word).unwrap(), false, dir)
    }

    fn file(path: &str) -> Option<Dest> {
        Some(Dest::File { path: path.into(), addr: None, heading: None })
    }

    #[test]
    fn a_link_to_a_file_goes_to_it_from_the_documents_directory() {
        let dir = "/home/u/proj/docs/";
        assert_eq!(goes("see [the plan](plan.md).", "plan", dir), file("/home/u/proj/docs/plan.md"));
        assert_eq!(goes("[up](../README.md)", "up", dir), file("/home/u/proj/README.md"));
        assert_eq!(goes("[here](./a/./b.rs)", "here", dir), file("/home/u/proj/docs/a/b.rs"));
        assert_eq!(goes("[abs](/etc/hosts)", "abs", dir), file("/etc/hosts"));
        // a directory
        assert_eq!(goes("[src](../src/)", "src", dir), file("/home/u/proj/src"));
        // a name with a space in it, as an address writes it, or in angles
        assert_eq!(goes("[n](my%20notes/to%20do.md)", "n", dir), file("/home/u/proj/docs/my notes/to do.md"));
        assert_eq!(goes("[n](<my notes.md>)", "n", dir), file("/home/u/proj/docs/my notes.md"));
        // a title is no part of where it goes
        assert_eq!(goes("[t](a.md \"the title\")", "t", dir), file("/home/u/proj/docs/a.md"));
        // the home directory is the host's to know
        assert_eq!(goes("[h](~/notes.md)", "h", dir), file("~/notes.md"));
    }

    #[test]
    fn a_links_line_and_its_fragment_are_kept_apart_from_its_path() {
        let dir = "/w/";
        let f = |path: &str, addr: Option<&str>, heading: Option<&str>| Some(Dest::File { path: path.into(), addr: addr.map(String::from), heading: heading.map(String::from) });
        assert_eq!(goes("[a](src/main.rs:12)", "a", dir), f("/w/src/main.rs", Some("12"), None));
        assert_eq!(goes("[a](main.rs:12:3)", "a", dir), f("/w/main.rs", Some("12:3"), None));
        assert_eq!(goes("[a](guide.md#getting-started)", "a", dir), f("/w/guide.md", None, Some("getting-started")));
        assert_eq!(goes("[a](guide.md#caf%C3%A9)", "a", dir), f("/w/guide.md", None, Some("café")));
        assert_eq!(goes("[a](main.rs#L40)", "a", dir), f("/w/main.rs", Some("40"), None));
        assert_eq!(goes("[a](a.md?raw=1#x)", "a", dir), f("/w/a.md", None, Some("x")));
        assert_eq!(goes("[a](a.md#)", "a", dir), f("/w/a.md", None, None));
        // what is plumbed: the path, and its line as B3 on `path:LINE` sends it
        assert_eq!(goes("[a](src/main.rs:12)", "a", dir).unwrap().text().unwrap(), "/w/src/main.rs:12");
        assert_eq!(goes("[a](guide.md#top)", "a", dir).unwrap().text().unwrap(), "/w/guide.md");
        // a fragment alone is a heading here, and nothing is plumbed for it
        assert_eq!(goes("[a](#the-end)", "a", dir), Some(Dest::Heading("the-end".into())));
        assert_eq!(Dest::Heading("x".into()).text(), None);
    }

    #[test]
    fn a_link_by_reference_and_an_autolink_go_where_markdown_says() {
        let dir = "/w/";
        let src = "see [the docs][d], [short], <notes/a.md> and <me@x.org>\n\n[d]: ../docs/a%20b.md#usage \"t\"\n[short]: <s.md>";
        assert_eq!(goes(src, "the docs", dir), Some(Dest::File { path: "/docs/a b.md".into(), addr: None, heading: Some("usage".into()) }));
        assert_eq!(goes(src, "short", dir), file("/w/s.md"));
        assert_eq!(goes(src, "me@", dir), Some(Dest::Plumbed("mailto:me@x.org".into())));
        // (markdown's autolink is an address with a scheme)
        assert_eq!(goes("<https://x.org/a>", "x.org", dir), Some(Dest::Plumbed("https://x.org/a".into())));
        // an `<a>` and an image's description, as markdown's own
        assert_eq!(goes("<a href=\"b/c.md\">there</a>", "there", dir), file("/w/b/c.md"));
        assert_eq!(goes("an ![a cat](pics/cat.png) here", "a cat", dir), file("/w/pics/cat.png"));
        // an image that is all of its line: wherever on it
        assert_eq!(goes("![a cat](pics/cat.png)", "cat", dir), file("/w/pics/cat.png"));
        // a reference with no definition is no link, and its words are words
        assert_eq!(goes("see [nothing][x]", "nothing", dir), None);
    }

    #[test]
    fn a_link_elsewhere_is_plumbed_as_it_is_written() {
        let dir = "/w/";
        for to in ["https://x.org/a?b=1#c", "http://localhost:8080/x", "mailto:me@x.org", "apex://host/session/src/main.rs:12", "file:///etc/hosts", "//cdn.x.org/a.js", "x-custom:thing"] {
            assert_eq!(goes(&format!("[go]({to})"), "go", dir), Some(Dest::Plumbed(to.into())), "{to}");
            assert_eq!(dest(to, dir).text().as_deref(), Some(to));
        }
    }

    #[test]
    fn a_conversations_links_go_from_the_directory_it_is_called_by() {
        // (a conversation's window is named by its directory: `base_of`)
        assert_eq!(goes("I changed [main.rs](src/main.rs:7).", "main", "/home/u/proj/"), Some(Dest::File { path: "/home/u/proj/src/main.rs".into(), addr: Some("7".into()), heading: None }));
        assert_eq!(goes("[the notes](NOTES.md#todo)", "notes", "/home/u/proj/"), Some(Dest::File { path: "/home/u/proj/NOTES.md".into(), addr: None, heading: Some("todo".into()) }));
        // with no directory to go from, a path is left as it is written
        assert_eq!(goes("[a](b/c%20d.md)", "a", ""), file("b/c d.md"));
        assert_eq!(goes("[a](/abs/x)", "a", ""), file("/abs/x"));
    }

    #[test]
    fn a_markdown_file_is_told_by_its_name() {
        let md = |to: &str| dest(to, "/w/").markdown();
        assert!(md("a.md") && md("docs/B.MD#x") && md("c.markdown:3"));
        assert!(!md("a.rs") && !md("md") && !md("https://x.org/a.md") && !md("#a.md") && !md("a.md/b"));
    }

    #[test]
    fn b3_on_a_link_follows_it_and_on_words_or_a_sweep_takes_text() {
        let src = "read [the plan](plan.md) and src/main.rs";
        let d = Doc::parse(src);
        let at = |s: &str| src.find(s).unwrap();
        // a click on the link's words, either of them
        assert_eq!(d.follows(at("the"), false, "/w/"), file("/w/plan.md"));
        assert_eq!(d.follows(at("plan"), false, "/w/"), file("/w/plan.md"));
        // on plain words: nothing to follow, B3 takes them as of any text
        assert_eq!(d.follows(at("read"), false, "/w/"), None);
        assert_eq!(d.follows(at("src/main.rs"), false, "/w/"), None);
        // swept, or clicked in what is selected: the text, link or not
        assert_eq!(d.follows(at("plan"), true, "/w/"), None);
    }

    #[test]
    fn a_headings_name_is_its_words_in_lower_case_hyphened_with_no_punctuation() {
        assert_eq!(slug("Getting Started"), "getting-started");
        assert_eq!(slug("What's new in v2.0?"), "whats-new-in-v20");
        assert_eq!(slug("  B3: the `plumb` & Look  "), "b3-the-plumb--look");
        assert_eq!(slug("snake_case and kebab-case"), "snake_case-and-kebab-case");
        assert_eq!(slug("Café Über"), "café-über");
        assert_eq!(slug("!!!"), "");
    }

    #[test]
    fn headings_of_one_name_are_numbered_after_the_first() {
        let src = "# Notes\n## Usage\ntext\n## Usage\n### *Usage* `now`\n## Usage\n\nUsage 1\n=======\n# usage-1";
        let d = Doc::parse(src);
        assert_eq!(d.slugs(src), vec!["notes", "usage", "usage-1", "usage-now", "usage-2", "usage-1-1", "usage-1-2"]);
    }

    #[test]
    fn a_fragment_is_the_heading_of_its_name_or_none() {
        let src = "intro\n\n# The Plan\n\n## Step one\n\n## Step one\n";
        let d = Doc::parse(src);
        let line = |f: &str| d.heading_named(src, f).map(|h| d.headings[h].line);
        assert_eq!(line("the-plan"), Some(2));
        assert_eq!(line("step-one"), Some(4));
        assert_eq!(line("step-one-1"), Some(6));
        assert_eq!(line("The-Plan"), Some(2), "in whatever case");
        assert_eq!(line("nothing-here"), None);
        assert_eq!(line(""), None);
    }

    #[test]
    fn braces_at_a_headings_end_that_name_nothing_are_its_words() {
        let src = "### POST /users/{id}\n\n## fn main() {}\n\n## The set {a, b}\n\n## Use `{x}`\n\nSetext {x}\n===";
        let d = Doc::parse(src);
        let words = |n: usize| shaped(src, &d, n).text;
        assert_eq!((words(0), words(2), words(4), words(6), words(8)), ("POST /users/{id}".into(), "fn main() {}".into(), "The set {a, b}".into(), "Use {x}".into(), "Setext {x}".into()));
        assert_eq!(d.slugs(src), vec!["post-usersid", "fn-main-", "the-set-a-b", "use-x", "setext-x"]);
        assert!(d.headings.iter().all(|h| h.name.is_none()));
    }

    #[test]
    fn a_heading_that_names_itself_is_gone_to_by_that_name_and_the_name_is_not_drawn() {
        let src = "# The Plan {#plan}

## Step One {#S1 .wide}

## The Plan
";
        let d = Doc::parse(src);
        assert_eq!((drawn(src, &d, 0), drawn(src, &d, 2)), ("The Plan".to_string(), "Step One".to_string()));
        assert_eq!(d.slugs(src), vec!["plan", "s1", "the-plan"]);
        let line = |f: &str| d.heading_named(src, f).map(|h| d.headings[h].line);
        assert_eq!((line("plan"), line("s1"), line("the-plan"), line("step-one")), (Some(0), Some(2), Some(4), None));
    }

    #[test]
    fn a_table_too_wide_has_its_wide_columns_narrowed_alike_and_its_narrow_ones_left() {
        // room for all: as they are
        assert_eq!(fit(&[50., 100.], 200., 40.), Some(vec![50., 100.]));
        // the narrow one as it is, the two wide ones sharing the rest
        assert_eq!(fit(&[60., 900., 400.], 360., 40.), Some(vec![60., 150., 150.]));
        // one wide column takes what the others leave
        assert_eq!(fit(&[60., 900., 100.], 360., 40.), Some(vec![60., 200., 100.]));
        // no room for even that
        assert_eq!(fit(&[60., 900., 400.], 100., 40.), None);
    }

    #[test]
    fn a_cell_of_a_row_is_its_own_text_and_runes() {
        let src = "| ab | `c` d |\n|---|---|\n";
        let d = Doc::parse(src);
        let row = display("| ab | `c` d |", &d, 0);
        let (a, b) = (row.cell(0, 14), row.cell(1, 14));
        assert_eq!((a.text.as_str(), &a.map[..]), ("ab", &[2, 3, 4][..]));
        assert_eq!(b.text, "c d");
        assert_eq!((b.map[0], *b.map.last().unwrap()), (8, 12));
        assert_eq!(b.runs.iter().map(|r| (r.0, r.1)).collect::<Vec<_>>(), vec![(0, 1), (1, 3)]);
        assert!(row.cell(2, 14).text.is_empty());
    }
}
