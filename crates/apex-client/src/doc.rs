//! A document (DESIGN.md "Documents"): a body's markdown read into the
//! lines it is drawn as. A source line is a line of the document: what
//! it is (a paragraph's, a heading, a row of a table), what of it is
//! drawn and in what style, and what of it is markup and is not. Every
//! range is in runes of the source, as the buffer is addressed, so what
//! is drawn knows which rune it is. Nothing here draws: `text_element`
//! does, from this.
//!
//! CommonMark is `pulldown-cmark`'s to read. The three containers a
//! conversation has that markdown has not -- `:::prompt`, `:::aside`,
//! `:::fold SUMMARY`, each to a line of `:::` -- are read here, line by
//! line, first: their fences cut the text into pieces, each read as
//! markdown by itself, so a fence is never a paragraph's text and no
//! block runs across one.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use pulldown_cmark::{CodeBlockKind, Event, LinkType, Options, Parser, Tag, TagEnd};

/// How some runes are set. Any of them together: strong in emphasis in
/// a link.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub strong: bool,
    pub emph: bool,
    pub strike: bool,
    pub code: bool,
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
    /// A row of table `Doc::tables[table]`: each cell's runes.
    Row { table: u32, head: bool, cells: Vec<(usize, usize)> },
    /// A thematic break.
    Rule,
    Blank,
    /// The first line of fold `Doc::folds[i]`: its summary.
    Summary(u32),
    /// Not drawn at all: a code block's fence, a table's delimiter row,
    /// a container's fence, a setext heading's underline.
    Hidden,
}

/// The container a line is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Container {
    None,
    /// `Doc::prompts[i]`.
    Prompt(u32),
    Aside,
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
    pub spans: Vec<Span>,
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
    pub level: u8,
    pub title: (usize, usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    /// Its lines, the delimiter row among them.
    pub lines: (usize, usize),
    pub cols: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Code {
    /// Its lines, without its fences.
    pub lines: (usize, usize),
    /// How many columns its widest line is (a tab four).
    pub cols: usize,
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
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Doc {
    pub lines: Vec<Line>,
    pub folds: Vec<Fold>,
    pub headings: Vec<Heading>,
    pub tables: Vec<Table>,
    pub codes: Vec<Code>,
    /// Each prompt's lines, without its fences.
    pub prompts: Vec<(usize, usize)>,
    /// In the order they start.
    pub links: Vec<Link>,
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

struct Build<'a> {
    src: &'a str,
    ascii: bool,
    raw: Vec<Raw>,
    /// A block of the markdown has the line.
    touched: Vec<bool>,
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
        let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
        let (mut strong, mut emph, mut strike) = (0u32, 0u32, 0u32);
        let mut links: Vec<u32> = Vec::new();
        let mut quote = 0u8;
        let mut lists: Vec<Option<u64>> = Vec::new();
        // the code block being read: which, its first and last lines,
        // and its fence
        let mut code: Option<(u32, usize, usize, Option<(char, usize)>)> = None;
        let mut heading: Option<(usize, usize, u8)> = None;
        // the cell being read: its line, the spans the line had before
        // it, and where it starts
        let mut cell: Option<(usize, usize, usize)> = None;
        for (ev, r) in Parser::new_ext(text, opts).into_offset_iter() {
            let r = r.start + base..r.end + base;
            let style = |code: bool| Style { strong: strong > 0, emph: emph > 0, strike: strike > 0, code, link: links.first().copied() };
            match ev {
                Event::Start(tag) => match tag {
                    Tag::Heading { level, .. } => {
                        self.touch(&r);
                        let (a, z) = self.lines_of(&r);
                        let level = level as u8;
                        for l in &mut self.doc.lines[a..=z] {
                            l.block = Block::Heading(level);
                        }
                        heading = Some((a, z, level));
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
                        self.doc.codes.push(Code { lines: (a, z + 1), cols: 0 });
                        for l in &mut self.doc.lines[a..=z] {
                            l.block = Block::Code(i);
                        }
                        let fence = match kind {
                            CodeBlockKind::Fenced(_) => {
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
                    Tag::Table(_) => {
                        self.touch(&r);
                        let (a, z) = self.lines_of(&r);
                        let table = self.doc.tables.len() as u32;
                        self.doc.tables.push(Table { lines: (a, z + 1), cols: 0 });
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
                    Tag::Link { link_type, .. } | Tag::Image { link_type, .. } => {
                        let whole = (self.rune_at(r.start), self.rune_at(r.end));
                        let dest = match link_type {
                            LinkType::Inline => self.dest(&r),
                            LinkType::Autolink | LinkType::Email => Some((whole.0 + 1, whole.1.saturating_sub(1).max(whole.0 + 1))),
                            _ => None,
                        };
                        links.push(self.doc.links.len() as u32);
                        // (no label yet: an empty one, at its start)
                        self.doc.links.push(Link { whole, label: (whole.1, whole.0), dest: dest.unwrap_or((0, 0)) });
                    }
                    Tag::Paragraph | Tag::HtmlBlock | Tag::FootnoteDefinition(_) | Tag::MetadataBlock(_) => self.touch(&r),
                    _ => {}
                },
                Event::End(tag) => match tag {
                    TagEnd::Heading(_) => {
                        if let Some((a, z, level)) = heading.take() {
                            // a setext heading's underline
                            for l in &mut self.doc.lines[a + 1..=z] {
                                if l.spans.is_empty() {
                                    l.block = Block::Hidden;
                                }
                            }
                            let spans = self.doc.lines[a..=z].iter().flat_map(|l| l.spans.iter());
                            let title = spans.fold(None, |t: Option<(usize, usize)>, s| Some(t.map_or((s.start, s.end), |t| (t.0, s.end)))).unwrap_or((self.doc.lines[a].start, self.doc.lines[a].start));
                            self.doc.headings.push(Heading { line: a, level, title });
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
                            let cols = (lines.0..lines.1).map(|n| self.text(n).chars().map(|c| if c == '\t' { 4 } else { 1 }).sum::<usize>()).max().unwrap_or(0);
                            self.doc.codes[i as usize] = Code { lines: (lines.0, lines.1.max(lines.0)), cols };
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
                    TagEnd::Link | TagEnd::Image => {
                        if let Some(i) = links.pop() {
                            let l = &mut self.doc.links[i as usize];
                            if l.label.0 > l.label.1 {
                                l.label = (l.whole.0, l.whole.0);
                            }
                            if l.dest == (0, 0) {
                                l.dest = l.label;
                            }
                        }
                    }
                    _ => {}
                },
                Event::Text(_) | Event::Html(_) | Event::InlineHtml(_) | Event::FootnoteReference(_) | Event::InlineMath(_) | Event::DisplayMath(_) => {
                    let st = if code.is_some() { Style::default() } else { style(false) };
                    self.content(&r, st);
                    self.label(&links, &r);
                }
                Event::Code(_) => {
                    // its backticks are markup
                    let s = &src[r.clone()];
                    let n = s.len() - s.trim_start_matches('`').len();
                    let inner = if 2 * n < s.len() { r.start + n..r.end - n } else { r.clone() };
                    self.content(&inner, style(true));
                    self.label(&links, &inner);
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
                Event::SoftBreak | Event::HardBreak => {}
            }
        }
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
    /// The document `src` is.
    pub fn parse(src: &str) -> Doc {
        let raw = split(src);
        let lines: Vec<Line> = raw.iter().map(|l| Line { start: l.r0, end: l.r1, block: Block::Paragraph, quote: 0, list: 0, marker: None, container: Container::None, fold: None, spans: Vec::new() }).collect();
        let mut b = Build { src, ascii: src.is_ascii(), touched: vec![false; raw.len()], raw, doc: Doc { lines, ..Doc::default() } };
        // the containers' fences, and the pieces between them
        let mut pieces: Vec<(usize, usize)> = Vec::new();
        let mut from = 0;
        let mut container = Container::None;
        let mut fold: Option<u32> = None;
        // (a line of colons in a code block is code)
        let mut fenced: Option<(char, usize)> = None;
        for n in 0..b.raw.len() {
            // a fence: the colons themselves after any indent (a line of
            // text that would look like one has a zero-width space before
            // its colons, and is text)
            let full: &str = src[b.raw[n].b0..b.raw[n].b1].trim_end_matches('\r');
            let t = full.trim_start_matches([' ', '\t']);
            let word = t.strip_prefix(":::").map(|w| w.trim_end());
            let name = word.map(|w| w.split_whitespace().next().unwrap_or(""));
            let opens = match (fenced, name) {
                (Some(_), _) | (None, None) => None,
                (None, Some("")) if word == Some("") && (fold.is_some() || container != Container::None) => Some(0),
                (None, Some("fold")) if fold.is_none() && !matches!(container, Container::Prompt(_)) => Some(1),
                (None, Some("prompt")) if fold.is_none() && container == Container::None && word == Some("prompt") => Some(2),
                (None, Some("aside")) if fold.is_none() && container == Container::None && word == Some("aside") => Some(3),
                _ => None,
            };
            let Some(what) = opens else {
                match fenced {
                    Some(f) if closes(t, f) => fenced = None,
                    Some(_) => {}
                    None => fenced = code_fence(t),
                }
                b.doc.lines[n].container = container;
                b.doc.lines[n].fold = fold;
                continue;
            };
            if from < n {
                pieces.push((from, n));
            }
            from = n + 1;
            b.doc.lines[n].block = Block::Hidden;
            b.doc.lines[n].container = container;
            match what {
                0 => match fold.take() {
                    Some(f) => b.doc.folds[f as usize].body.1 = n,
                    None => {
                        if let Container::Prompt(p) = container {
                            b.doc.prompts[p as usize].1 = n;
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
                _ => container = Container::Aside,
            }
        }
        if from < b.raw.len() {
            pieces.push((from, b.raw.len()));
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
        b.doc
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

    /// The fold whose summary `off` is on.
    pub fn summary_at(&self, off: usize) -> Option<usize> {
        match self.lines.get(self.line_at(off))?.block {
            Block::Summary(f) => Some(f as usize),
            _ => None,
        }
    }

    /// The fold `off` is in the body of.
    pub fn fold_of(&self, off: usize) -> Option<usize> {
        self.lines.get(self.line_at(off))?.fold.map(|f| f as usize)
    }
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
            self.put(if c == '\t' { ' ' } else { c }, r, s.style);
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

/// Line `l` (its text `src`) as it is shaped: its markup left out. A
/// table's row is its cells with a space between each two, which stands
/// where the cell before it ends; a click past the last rune drawn is
/// after that rune.
pub fn display(src: &str, l: &Line) -> Display {
    let mut d = Display::default();
    let end = match &l.block {
        Block::Row { cells, .. } => {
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
        _ => {
            d.push(src, l.start, &l.spans, (l.start, l.end));
            l.spans.last().map_or(l.start, |s| s.end)
        }
    };
    d.map.push(end);
    d
}

/// A table's columns, each as wide as its widest cell: `rows`, each its
/// cells' widths.
pub fn column_widths(rows: &[Vec<f32>]) -> Vec<f32> {
    let n = rows.iter().map(Vec::len).max().unwrap_or(0);
    (0..n).map(|k| rows.iter().filter_map(|r| r.get(k)).fold(0f32, |a, b| a.max(*b))).collect()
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
}

impl Cached {
    pub fn new(doc: Doc) -> Cached {
        Cached { doc, memo: RefCell::new(HashMap::new()) }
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

    fn runes(src: &str, a: usize, z: usize) -> String {
        src.chars().skip(a).take(z - a).collect()
    }

    /// What is drawn of line `n`.
    fn drawn(src: &str, d: &Doc, n: usize) -> String {
        d.lines[n].spans.iter().map(|s| runes(src, s.start, s.end)).collect::<Vec<_>>().join("|")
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
        assert_eq!(d.codes[0], Code { lines: (1, 4), cols: 9 });
        assert_eq!(drawn(src, &d, 7), "indented");
        assert_eq!(d.codes[1].lines, (7, 8));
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
        assert_eq!(d.tables, vec![Table { lines: (0, 4), cols: 2 }]);
        assert_eq!(d.lines[5].block, Block::Paragraph);
        // as it is shaped: the cells, a space between, pipes and marks out
        let line = |n: usize| runes(src, d.lines[n].start, d.lines[n].end);
        let row = display(&line(2), &d.lines[2]);
        assert_eq!(row.text, "one two x");
        assert_eq!(row.cells, vec![(0, 3), (4, 9)]);
        // the space is where the first cell ends; a byte, the rune it is
        let l = d.lines[2].start;
        assert_eq!(row.map[3], l + 5);
        assert_eq!(row.map[4], l + 8);
        assert_eq!(runes(src, row.map[8], row.map[8] + 1), "x");
        assert!(row.map.windows(2).all(|w| w[0] <= w[1]), "{:?}", row.map);
        let head = display(&line(0), &d.lines[0]);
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
        let disp = display("héllo **wörld** → `ça`", &d.lines[0]);
        assert_eq!(disp.text, "héllo wörld → ça");
        assert_eq!(&disp.map[..4], &[0, 1, 1, 2]);
        assert_eq!(*disp.map.last().unwrap(), 21, "its end: after the last rune drawn");
    }

    #[test]
    fn a_lines_display_leaves_its_markup_out_and_maps_back() {
        let src = "a **b** c\td";
        let d = Doc::parse(src);
        let disp = display(src, &d.lines[0]);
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
        assert_eq!(display("", &d.lines[0]).map, vec![0]);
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
    fn raw_html_is_drawn_as_the_text_it_is() {
        let src = "<div>\nhello\n</div>\n\na <b>c</b>";
        let d = Doc::parse(src);
        assert_eq!((drawn(src, &d, 0), drawn(src, &d, 1), drawn(src, &d, 2)), ("<div>".into(), "hello".into(), "</div>".into()));
        assert_eq!(drawn(src, &d, 4).replace('|', ""), "a <b>c</b>");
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
    fn a_tables_columns_are_as_wide_as_their_widest_cells() {
        let w = column_widths(&[vec![10., 40.], vec![30., 5., 7.], vec![]]);
        assert_eq!(w, vec![30., 40., 7.]);
        assert_eq!(column_starts(&w, 12.), vec![0., 42., 94.]);
        assert!(column_widths(&[]).is_empty());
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
}
