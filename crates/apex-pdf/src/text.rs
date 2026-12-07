//! A page's text, and where each character of it is: what a selection
//! is made in, what a Look looks through, what is copied.
//!
//! The page is interpreted with nothing drawn (about a millisecond),
//! each glyph giving the characters it stands for and its place. The
//! glyphs are taken in the order the page sets them, which is nearly
//! always the order they are read in -- a column whole before the next
//! -- and are broken into lines where the baseline moves or the text
//! goes back; a space is put where glyphs stand apart. Nothing is
//! sorted: sorting by place is what runs two columns together.

use std::ops::Range;

use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::hayro_syntax::object::Dict;
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_interpret::{interpret_page, BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps, InterpreterCache, InterpreterSettings, SoftMask};
use hayro::kurbo::{Affine, BezPath, Point, Rect};

use crate::Document;

/// A box on a page, in points from its top left: left, top, right, bottom.
pub type Box4 = [f32; 4];

/// A page's text.
#[derive(Default, Debug)]
pub struct PageText {
    /// Its characters as they are read: a space between words, a
    /// newline between lines.
    pub chars: Vec<char>,
    /// Where each is. (A space or a newline that was put in: the gap it
    /// stands for, of no width at a line's end.)
    pub boxes: Vec<Box4>,
    /// Each line: its characters, the newline after them not among them.
    pub lines: Vec<Range<usize>>,
}

struct Collect {
    out: PageText,
    page: Rect,
    /// The line being made: where it began among the characters, its
    /// baseline and em, and where its last glyph ended.
    line: Option<(usize, f32, f32, f32)>,
}

impl Collect {
    fn glyph(&mut self, s: &str, b: Box4, base: f32, em: f32) {
        if s.is_empty() || em <= 0. || !b.iter().all(|v| v.is_finite()) {
            return;
        }
        // (text off the page is not read)
        if b[2] < self.page.x0 as f32 || b[0] > self.page.x1 as f32 || b[3] < self.page.y0 as f32 || b[1] > self.page.y1 as f32 {
            return;
        }
        let blank = s.chars().all(char::is_whitespace);
        match self.line {
            Some((_, lbase, lem, end)) if (base - lbase).abs() < 0.6 * em.max(lem) && b[0] > end - 0.6 * em.max(lem) => {
                // apart: a space between them, unless one is there
                if b[0] - end > 0.18 * em.min(lem) && !blank && self.out.chars.last().is_some_and(|c| !c.is_whitespace()) {
                    self.out.chars.push(' ');
                    self.out.boxes.push([end, b[1], b[0], b[3]]);
                }
            }
            Some((start, ..)) => {
                self.end_line(start);
                self.line = None;
            }
            None => {}
        }
        // a line does not begin with a blank
        if self.line.is_none() && blank {
            return;
        }
        let (start, lbase, lem) = self.line.map_or((self.out.chars.len(), base, em), |l| (l.0, l.1, l.2));
        self.line = Some((start, lbase, lem.max(em), b[2].max(b[0])));
        // a glyph that is several characters (a ligature): its box
        // shared out among them
        let n = s.chars().count() as f32;
        for (i, c) in s.chars().enumerate() {
            let c = if c.is_whitespace() { ' ' } else { c };
            self.out.chars.push(c);
            let (x0, x1) = (b[0] + (b[2] - b[0]) * i as f32 / n, b[0] + (b[2] - b[0]) * (i + 1) as f32 / n);
            self.out.boxes.push([x0, b[1], x1, b[3]]);
        }
    }

    fn end_line(&mut self, start: usize) {
        // (blanks at a line's end are not of it)
        while self.out.chars.len() > start && self.out.chars.last() == Some(&' ') {
            self.out.chars.pop();
            self.out.boxes.pop();
        }
        if self.out.chars.len() == start {
            return;
        }
        self.out.lines.push(start..self.out.chars.len());
        let last = *self.out.boxes.last().unwrap();
        self.out.chars.push('\n');
        self.out.boxes.push([last[2], last[1], last[2], last[3]]);
    }
}

impl<'a> Device<'a> for Collect {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
    fn begin_marked_content(&mut self, _: &[u8], _: Option<&Dict<'_>>) {}

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        for g in run.glyphs() {
            let s = match g.as_unicode() {
                Some(BfString::Char(c)) => c.to_string(),
                Some(BfString::String(s)) => s,
                None => continue,
            };
            // a glyph's own space is a thousand to the em
            let advance = match &**g {
                Glyph::Outline(o) => o.advance_width(),
                Glyph::Type3(t) => t.advance_width(),
            }
            .unwrap_or(500.) as f64;
            let to: Affine = props.transform * g.transform();
            let (p0, p1) = (to * Point::new(0., 0.), to * Point::new(advance, 0.));
            let up = to * Point::new(0., 1000.) - p0;
            let em = up.hypot() as f32;
            // its box: from under the baseline to over it, as a line of
            // its font is high (the glyph's own outline is not asked for)
            let corners = [p0 + up * 0.8, p1 + up * 0.8, p0 - up * 0.22, p1 - up * 0.22];
            let b = corners.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, p| [b[0].min(p.x as f32), b[1].min(p.y as f32), b[2].max(p.x as f32), b[3].max(p.y as f32)]);
            self.glyph(&s, b, p0.y as f32, em);
        }
    }
}

impl PageText {
    /// Page `page` of `doc` (from 0), read.
    pub fn read(doc: &Document, page: usize) -> PageText {
        let p = &doc.pdf.pages()[page];
        let (w, h) = doc.size(page);
        let rect = Rect::new(0., 0., w as f64, h as f64);
        let cache = InterpreterCache::new();
        let mut ctx = Context::new(p.initial_transform(true).to_kurbo(), rect, &cache, p.xref(), InterpreterSettings::default());
        let mut c = Collect { out: PageText::default(), page: rect, line: None };
        interpret_page(p, &mut ctx, &mut c);
        if let Some((start, ..)) = c.line {
            c.end_line(start);
        }
        c.out
    }

    /// Characters `range` as text.
    pub fn text(&self, range: Range<usize>) -> String {
        self.chars[range.start.min(self.chars.len())..range.end.min(self.chars.len())].iter().collect()
    }

    /// The line character `i` is in (the one before it, for a newline).
    fn line_of(&self, i: usize) -> usize {
        self.lines.partition_point(|l| l.end < i).min(self.lines.len().saturating_sub(1))
    }

    /// A line's box: all its characters'.
    fn line_box(&self, l: usize) -> Box4 {
        self.boxes[self.lines[l].clone()].iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
    }

    /// The character at (`x`, `y`), or nearest it: the place a click
    /// there is, between characters -- before the one whose left half
    /// it is in, after the one whose right. None on a page with no text.
    pub fn at(&self, x: f32, y: f32) -> Option<usize> {
        // the line nearest: by how far up or down first, then across
        let far = |b: Box4| {
            let dy = if y < b[1] { b[1] - y } else if y > b[3] { y - b[3] } else { 0. };
            let dx = if x < b[0] { b[0] - x } else if x > b[2] { x - b[2] } else { 0. };
            dy * 4. + dx
        };
        let l = (0..self.lines.len()).min_by(|a, b| far(self.line_box(*a)).total_cmp(&far(self.line_box(*b))))?;
        let r = self.lines[l].clone();
        for i in r.clone() {
            let b = self.boxes[i];
            if x < (b[0] + b[2]) / 2. {
                return Some(i);
            }
        }
        Some(r.end)
    }

    /// The word round place `i`: the letters and digits (and what joins
    /// them in a name or a path: `_ . / - : ~ @ #`) each side of it.
    pub fn word(&self, i: usize) -> Range<usize> {
        let of = |c: char| c.is_alphanumeric() || "_./-:~@#".contains(c);
        let i = i.min(self.chars.len());
        let (mut a, mut b) = (i, i);
        while a > 0 && of(self.chars[a - 1]) {
            a -= 1;
        }
        while b < self.chars.len() && of(self.chars[b]) {
            b += 1;
        }
        a..b
    }

    /// The line place `i` is in, whole.
    pub fn line(&self, i: usize) -> Range<usize> {
        if self.lines.is_empty() {
            return 0..0;
        }
        self.lines[self.line_of(i)].clone()
    }

    /// The boxes that cover characters `range`: one a line.
    pub fn rects(&self, range: Range<usize>) -> Vec<Box4> {
        let mut out = Vec::new();
        if range.start >= range.end || self.lines.is_empty() {
            return out;
        }
        for l in self.line_of(range.start)..self.lines.len() {
            let line = self.lines[l].clone();
            if line.start >= range.end {
                break;
            }
            let (a, b) = (range.start.max(line.start), range.end.min(line.end));
            if a >= b {
                continue;
            }
            let whole = self.line_box(l);
            out.push([self.boxes[a][0], whole[1], self.boxes[b - 1][2], whole[3]]);
        }
        out
    }

    /// Where `what` is next from place `from` on (or, `back`, the last
    /// that ends at or before it): letters whatever their case, and any
    /// blanks in `what` any blanks here -- a line's end among them, so
    /// words are found across lines.
    pub fn find(&self, what: &str, from: usize, back: bool) -> Option<Range<usize>> {
        let want: Vec<char> = fold(what);
        if want.is_empty() {
            return None;
        }
        let hit = |at: usize| -> Option<usize> {
            let mut i = at;
            for &w in &want {
                if w == ' ' {
                    if i >= self.chars.len() || !self.chars[i].is_whitespace() {
                        return None;
                    }
                    while i < self.chars.len() && self.chars[i].is_whitespace() {
                        i += 1;
                    }
                } else {
                    if i >= self.chars.len() || !same(self.chars[i], w) {
                        return None;
                    }
                    i += 1;
                }
            }
            Some(i)
        };
        if back {
            (0..from.min(self.chars.len())).rev().find_map(|at| hit(at).filter(|end| *end <= from).map(|end| at..end))
        } else {
            (from..self.chars.len()).find_map(|at| hit(at).map(|end| at..end))
        }
    }
}

/// `what` as it is looked for: lower case, each run of blanks one space,
/// none at its ends.
fn fold(what: &str) -> Vec<char> {
    what.split_whitespace().collect::<Vec<_>>().join(" ").chars().flat_map(char::to_lowercase).collect()
}

fn same(c: char, lower: char) -> bool {
    c == lower || c.to_lowercase().eq(std::iter::once(lower))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Arc;

    /// A PDF of one page, 300 by 200, with `content` as its marks and
    /// Helvetica as /F1.
    pub(crate) fn page(content: &str) -> Vec<u8> {
        let objs = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
            format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len() + 1),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_string(),
        ];
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut at = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            at.push(out.len());
            out.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).bytes());
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).bytes());
        for a in at {
            out.extend(format!("{a:010} 00000 n \n").bytes());
        }
        out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).bytes());
        out
    }

    fn read(content: &str) -> PageText {
        let doc = Document::open(Arc::new(page(content))).unwrap();
        PageText::read(&doc, 0)
    }

    #[test]
    fn a_pages_text_is_its_lines_with_spaces_where_words_stand_apart() {
        // two lines; the second's words set one by one, moved apart
        let t = read("BT /F1 12 Tf 20 150 Td (Hello brave) Tj 0 -14 Td (new) Tj 30 0 Td (World) Tj ET");
        assert_eq!(t.text(0..t.chars.len()), "Hello brave\nnew World\n");
        assert_eq!(t.lines, [0..11, 12..21]);
        // each character has its box, left to right along its line, the
        // second line under the first (y is down from the top: 200 - 150)
        let b = &t.boxes;
        assert!(b[0][0] >= 19.9 && b[0][0] < b[1][0] && b[1][0] < b[4][0], "{:?}", &b[..5]);
        assert!(b[0][1] < 50. && b[0][3] > 50., "the baseline is in the box: {:?}", b[0]);
        assert!(b[12][1] > b[0][1] + 10., "{:?} under {:?}", b[12], b[0]);
    }

    #[test]
    fn a_click_is_a_place_and_a_place_a_word_and_a_line() {
        let t = read("BT /F1 12 Tf 20 150 Td (Hello brave) Tj 0 -14 Td (new World) Tj ET");
        let at = |i: usize| ((t.boxes[i][0] + t.boxes[i][2]) / 2., (t.boxes[i][1] + t.boxes[i][3]) / 2.);
        // the left half of a character is the place before it, the
        // right the place after
        let (x, y) = at(7);
        assert_eq!((t.at(x - 0.5, y), t.at(x + 0.5, y)), (Some(7), Some(8)));
        // off the text's end, or under it: the nearest line's
        assert_eq!(t.at(290., y), Some(11));
        assert_eq!(t.at(21., 199.), Some(12));
        assert_eq!(t.text(t.word(7)), "brave");
        assert_eq!(t.text(t.word(11)), "brave");
        assert_eq!(t.text(t.line(14)), "new World");
        // a selection over both lines is a box a line
        let r = t.rects(6..15);
        assert_eq!(r.len(), 2);
        assert!(r[0][0] > 40. && r[1][0] < 21. && r[1][1] >= r[0][3] - 4., "{r:?}");
    }

    #[test]
    fn a_look_goes_through_the_pages_and_round_from_the_last_to_the_first() {
        // three pages: the word on the first and the third
        let pages = ["(alpha beta)", "(gamma)", "(beta delta)"];
        let n = pages.len();
        let kids: String = (0..n).map(|i| format!("{} 0 R ", 4 + i * 2)).collect();
        let mut objs = vec!["<< /Type /Catalog /Pages 2 0 R >>".to_string(), format!("<< /Type /Pages /Kids [{kids}] /Count {n} >>"), "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_string()];
        for (i, text) in pages.iter().enumerate() {
            let content = format!("BT /F1 12 Tf 20 150 Td {text} Tj ET");
            objs.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents {} 0 R /Resources << /Font << /F1 3 0 R >> >> >>", 5 + i * 2));
            objs.push(format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len() + 1));
        }
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut at = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            at.push(out.len());
            out.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).bytes());
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).bytes());
        for a in at {
            out.extend(format!("{a:010} 00000 n \n").bytes());
        }
        out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).bytes());
        let doc = Document::open(Arc::new(out)).unwrap();
        assert_eq!(doc.pages(), 3);
        assert_eq!(doc.find("BETA", (0, 0), false), Some((0, 6..10)));
        // from past it: the next page that has it, then round to the first
        assert_eq!(doc.find("beta", (0, 10), false), Some((2, 0..4)));
        assert_eq!(doc.find("beta", (2, 4), false), Some((0, 6..10)));
        // and back the other way
        assert_eq!(doc.find("beta", (2, 0), true), Some((0, 6..10)));
        assert_eq!(doc.find("beta", (0, 6), true), Some((2, 0..4)));
        assert_eq!(doc.find("gamma", (1, 5), false), Some((1, 0..5)), "the only one is found again");
        assert_eq!(doc.find("epsilon", (1, 0), false), None);
    }

    #[test]
    fn words_are_found_whatever_their_case_and_across_a_lines_end() {
        let t = read("BT /F1 12 Tf 20 150 Td (Hello brave) Tj 0 -14 Td (new World, hello) Tj ET");
        assert_eq!(t.find("HELLO", 0, false), Some(0..5));
        assert_eq!(t.find("hello", 1, false), Some(23..28));
        assert_eq!(t.find("brave  new", 0, false), Some(6..15));
        assert_eq!(t.find("hello", 28, true), Some(23..28));
        assert_eq!(t.find("hello", 27, true), Some(0..5));
        assert_eq!(t.find("absent", 0, false), None);
        assert_eq!(t.find("  ", 0, false), None);
    }
}
