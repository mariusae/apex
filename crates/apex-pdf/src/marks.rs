//! A PDF's marks: its highlights and its notes, read from it and
//! written into it. A mark is a page, the words it is on (none: a note
//! on the page itself) and what is noted of them.
//!
//! Read, a highlight's words are the page's text under its
//! quadrilaterals, and a note is what it says. Written, a mark's words
//! are found on its page and a highlight laid on them, line by line,
//! its note said on it; words not found, or none, are a note at the
//! page's top left.
//!
//! Writing appends to the file and changes nothing in it (an
//! incremental update, ISO 32000-1 7.5.6): the new annotations, the
//! pages they are on with their lists of annotations changed, and a
//! cross-reference section that says where those are and points back
//! at the one before. What was in the file is byte for byte what it
//! was. Each annotation has its appearance with it, so every viewer
//! draws it alike -- and so does this crate, which draws an
//! annotation only by its appearance.

use std::collections::BTreeMap;
use std::sync::Arc;

use hayro::hayro_interpret::util::{RectExt, TransformExt};
use hayro::hayro_syntax::object::{Array, Dict, MaybeRef, Name, Object, ObjectIdentifier};
use hayro::kurbo::{Affine, Point};

use crate::text::Box4;
use crate::Document;

type Str<'a> = hayro::hayro_syntax::object::String<'a>;

/// A mark.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mark {
    /// The page, from 1.
    pub page: u32,
    /// The words it is on, as one line; none for a note on the page.
    pub quote: String,
    pub note: String,
}

/// A change to a document's marks.
pub enum Change<'a> {
    /// One more.
    Add(&'a Mark),
    /// These, in place of all it has.
    Set(&'a [Mark]),
}

/// Words as one line: every run of blanks one space.
pub fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Is annotation `a` a mark, and which: Some(true) a highlight,
/// Some(false) a note.
fn kind(a: &Dict<'_>) -> Option<bool> {
    match a.get::<Name<'_>>("Subtype")?.as_str() {
        "Highlight" => Some(true),
        "Text" => Some(false),
        _ => None,
    }
}

/// `doc`'s marks, page by page, in the order each page lists them.
pub fn read(doc: &Document) -> Vec<Mark> {
    let mut out = Vec::new();
    for (i, page) in doc.pdf.pages().iter().enumerate() {
        let Some(annots) = page.raw().get::<Array<'_>>("Annots") else { continue };
        for a in annots.iter::<Dict<'_>>() {
            let Some(highlight) = kind(&a) else { continue };
            let note = a.get::<Str<'_>>("Contents").map(|s| crate::outline::string(s.as_bytes())).unwrap_or_default().trim().to_string();
            if !highlight {
                out.push(Mark { page: i as u32 + 1, quote: String::new(), note });
                continue;
            }
            // its quadrilaterals (eight numbers each), or its rectangle,
            // as boxes on the page as it is read
            let to = page.initial_transform(true).to_kurbo();
            let nums = a.get::<Vec<f32>>("QuadPoints").filter(|q| q.len() >= 8).or_else(|| a.get::<Vec<f32>>("Rect").filter(|r| r.len() == 4).map(|r| vec![r[0], r[1], r[2], r[1], r[0], r[3], r[2], r[3]])).unwrap_or_default();
            let boxes: Vec<Box4> = nums
                .chunks_exact(8)
                .map(|q| {
                    q.chunks_exact(2).map(|p| to * Point::new(p[0] as f64, p[1] as f64)).fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, p| [b[0].min(p.x as f32), b[1].min(p.y as f32), b[2].max(p.x as f32), b[3].max(p.y as f32)])
                })
                .collect();
            out.push(Mark { page: i as u32 + 1, quote: under(doc, i, &boxes), note });
        }
    }
    out
}

/// The text of page `page` under `boxes`: the characters whose middles
/// are in one, in the order they are read, as one line.
fn under(doc: &Document, page: usize, boxes: &[Box4]) -> String {
    let t = doc.text(page);
    let mut out = String::new();
    let mut last = None;
    for (i, b) in t.boxes.iter().enumerate() {
        let (x, y) = ((b[0] + b[2]) / 2., (b[1] + b[3]) / 2.);
        // (a blank put in between words has no width at a line's end:
        // it is among what is under when its neighbours are)
        if !boxes.iter().any(|q| x >= q[0] - 0.5 && x <= q[2] + 0.5 && y >= q[1] - 0.5 && y <= q[3] + 0.5) {
            continue;
        }
        if last.is_some_and(|l| l + 1 != i) {
            out.push(' ');
        }
        out.push(t.chars[i]);
        last = Some(i);
    }
    one_line(&out)
}

/// The colour a mark is drawn in: a pale yellow, seen by its lightness
/// over the page whatever one's eyes make of its hue.
const INK: &str = "1 0.88 0.35";

/// `bytes` with `changes` made on its marks, each in its turn: the
/// same bytes, with what says so after them. None for bytes that are
/// no PDF this can write to (one it cannot read, one that is
/// encrypted, one whose cross-reference table is broken).
pub fn write(bytes: &[u8], changes: &[Change<'_>]) -> Option<Vec<u8>> {
    let mut out = bytes.to_vec();
    for c in changes {
        out = write_one(&out, c)?;
    }
    Some(out)
}

fn write_one(bytes: &[u8], change: &Change<'_>) -> Option<Vec<u8>> {
    let doc = Document::open(Arc::new(bytes.to_vec())).ok()?;
    let tail = Tail::read(bytes)?;
    let (marks, all): (&[Mark], bool) = match change {
        Change::Add(m) => (std::slice::from_ref(*m), false),
        Change::Set(m) => (m, true),
    };
    let pages = doc.pdf.pages();
    // each page that changes: the annotations it keeps (as they are
    // written in its list), and the marks put on it
    let mut changed: BTreeMap<usize, (Vec<Vec<u8>>, Vec<&Mark>)> = BTreeMap::new();
    let kept = |i: usize| -> Vec<Vec<u8>> {
        let Some(annots) = pages[i].raw().get::<Array<'_>>("Annots") else { return Vec::new() };
        annots
            .raw_iter()
            .filter_map(|a| match a {
                MaybeRef::Ref(r) => {
                    let d = doc.pdf.xref().get::<Dict<'_>>(ObjectIdentifier::new(r.obj_number, r.gen_number));
                    (!(all && d.as_ref().and_then(kind).is_some())).then(|| format!("{} {} R", r.obj_number, r.gen_number).into_bytes())
                }
                MaybeRef::NotRef(Object::Dict(d)) => (!(all && kind(&d).is_some())).then(|| d.data().to_vec()),
                MaybeRef::NotRef(_) => None,
            })
            .collect()
    };
    if all {
        for (i, page) in pages.iter().enumerate() {
            let has = page.raw().get::<Array<'_>>("Annots").is_some_and(|a| a.iter::<Dict<'_>>().any(|d| kind(&d).is_some()));
            if has {
                changed.insert(i, (kept(i), Vec::new()));
            }
        }
    }
    for m in marks {
        if m.page == 0 || m.page as usize > doc.pages() || (m.quote.is_empty() && m.note.is_empty()) {
            continue;
        }
        let i = m.page as usize - 1;
        changed.entry(i).or_insert_with(|| (kept(i), Vec::new())).1.push(m);
    }
    if changed.is_empty() {
        return Some(bytes.to_vec());
    }
    let mut w = Update { out: bytes.to_vec(), at: Vec::new(), next: tail.size };
    if !w.out.ends_with(b"\n") {
        w.out.push(b'\n');
    }
    for (i, (mut list, new)) in changed {
        let page = &pages[i];
        let id = page.raw().obj_id()?;
        let from = page.initial_transform(true).to_kurbo().inverse();
        for m in new {
            let t = doc.text(i);
            let lines = if m.quote.is_empty() { Vec::new() } else { t.find(&m.quote, 0, false).map(|r| t.rects(r)).unwrap_or_default() };
            let n = if lines.is_empty() { w.note(m, page.intersected_crop_box().to_kurbo(), from) } else { w.highlight(m, &lines, from) };
            list.push(format!("{n} 0 R").into_bytes());
        }
        // the page again, its list of annotations this one
        let mut annots = b"[".to_vec();
        for a in &list {
            annots.extend_from_slice(a);
            annots.push(b' ');
        }
        annots.push(b']');
        let dict = with_key(page.raw().data(), "Annots", &annots)?;
        w.object(id.obj_number, id.gen_number.max(0) as u16, &dict);
    }
    Some(w.finish(&tail))
}

/// The file's last cross-reference section, as an update must go on
/// from it.
struct Tail {
    /// Where it is, and whether it is a stream (PDF 1.5) or a table.
    prev: usize,
    stream: bool,
    /// One more than the highest object's number.
    size: u32,
    /// The trailer's `/Root`, `/Info` and `/ID`, as written.
    root: Vec<u8>,
    info: Option<Vec<u8>>,
    id: Option<Vec<u8>>,
}

impl Tail {
    fn read(bytes: &[u8]) -> Option<Tail> {
        let from = bytes.len().saturating_sub(2048);
        let at = from + find_last(&bytes[from..], b"startxref")? + 9;
        let prev: usize = number(&bytes[at..])?.0 as usize;
        let rest = bytes.get(prev..)?;
        let (stream, dict) = if rest.starts_with(b"xref") {
            let t = find(rest, b"trailer")? + 7;
            (false, &rest[t..])
        } else {
            // `N G obj << ... >> stream`
            (true, &rest[find(&rest[..rest.len().min(64)], b"obj")? + 3..])
        };
        let start = find(dict, b"<<")?;
        let end = start + skip(&dict[start..], 0)?;
        let dict = &dict[start..end];
        if get(dict, "Encrypt").is_some() {
            return None;
        }
        let size = number(get(dict, "Size")?)?.0 as u32;
        Some(Tail { prev, stream, size, root: get(dict, "Root")?.to_vec(), info: get(dict, "Info").map(<[u8]>::to_vec), id: get(dict, "ID").map(<[u8]>::to_vec) })
    }
}

/// What is appended: the objects, and where each begins.
struct Update {
    out: Vec<u8>,
    at: Vec<(u32, u16, usize)>,
    next: u32,
}

impl Update {
    fn object(&mut self, n: u32, gen: u16, body: &[u8]) {
        self.at.push((n, gen, self.out.len()));
        self.out.extend(format!("{n} {gen} obj\n").bytes());
        self.out.extend_from_slice(body);
        self.out.extend_from_slice(b"\nendobj\n");
    }

    fn new_object(&mut self, body: &[u8]) -> u32 {
        let n = self.next;
        self.next += 1;
        self.object(n, 0, body);
        n
    }

    /// An appearance: a form of `content`, the size of `rect` and laid
    /// on it, drawn through `state` (a graphics state's dictionary).
    fn appearance(&mut self, rect: [f64; 4], state: &str, content: &str) -> u32 {
        let body = format!(
            "<< /Type /XObject /Subtype /Form /FormType 1 /BBox [{}] /Resources << /ExtGState << /G {state} >> >> /Length {} >>\nstream\n{content}\nendstream",
            nums(&rect),
            content.len() + 1
        );
        self.new_object(body.as_bytes())
    }

    /// A highlight over `lines` (boxes on the page as it is read; `from`
    /// takes them to the page's own space), saying `m`'s note.
    fn highlight(&mut self, m: &Mark, lines: &[Box4], from: Affine) -> u32 {
        let mut quads = Vec::new();
        let mut paint = format!("/G gs {INK} rg\n");
        let mut rect = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        for b in lines {
            // its top left, top right, bottom left, bottom right
            let ps = [(b[0], b[1]), (b[2], b[1]), (b[0], b[3]), (b[2], b[3])].map(|(x, y)| from * Point::new(x as f64, y as f64));
            for p in ps {
                quads.extend([p.x, p.y]);
                rect = [rect[0].min(p.x), rect[1].min(p.y), rect[2].max(p.x), rect[3].max(p.y)];
            }
            paint.push_str(&format!("{} m {} l {} l {} l f\n", nums(&[ps[0].x, ps[0].y]), nums(&[ps[1].x, ps[1].y]), nums(&[ps[3].x, ps[3].y]), nums(&[ps[2].x, ps[2].y])));
        }
        let ap = self.appearance(rect, "<< /Type /ExtGState /BM /Multiply >>", paint.trim_end());
        let note = if m.note.is_empty() { String::new() } else { format!(" /Contents {}", text_string(&m.note)) };
        let body = format!("<< /Type /Annot /Subtype /Highlight /Rect [{}] /QuadPoints [{}] /C [{INK}] /F 4{note} /AP << /N {ap} 0 R >> >>", nums(&rect), nums(&quads));
        self.new_object(body.as_bytes())
    }

    /// A note at the top left of the page (whose box is `page`): what
    /// `m` notes, its words with it when they were not found.
    fn note(&mut self, m: &Mark, page: hayro::kurbo::Rect, from: Affine) -> u32 {
        let said = match (m.quote.is_empty(), m.note.is_empty()) {
            (true, _) => m.note.clone(),
            (false, true) => m.quote.clone(),
            (false, false) => format!("{}\n{}", m.quote, m.note),
        };
        // (twelve points in from the corner the page is read from)
        let _ = page;
        let (a, b) = (from * Point::new(12., 12.), from * Point::new(32., 32.));
        let rect = [a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y)];
        let (x, y, s) = (rect[0], rect[1], 20.);
        // a small sheet: its ground, its edge, three lines of writing
        let mut paint = format!("/G gs {INK} rg 0.55 0.45 0.1 RG 1 w\n{} re B\n", nums(&[x + 1., y + 1., s - 2., s - 2.]));
        for k in 0..3 {
            let ly = y + 6. + 4. * k as f64;
            paint.push_str(&format!("{} m {} l S\n", nums(&[x + 5., ly]), nums(&[x + s - 5., ly])));
        }
        let ap = self.appearance(rect, "<< /Type /ExtGState /CA 1 /ca 0.9 >>", paint.trim_end());
        let body = format!("<< /Type /Annot /Subtype /Text /Rect [{}] /Contents {} /Name /Note /C [{INK}] /F 28 /AP << /N {ap} 0 R >> >>", nums(&rect), text_string(&said));
        self.new_object(body.as_bytes())
    }

    /// The cross-reference section and the trailer: the file, whole.
    fn finish(mut self, tail: &Tail) -> Vec<u8> {
        let start = self.out.len();
        let mut rest = format!("/Root {}", String::from_utf8_lossy(&tail.root));
        if let Some(info) = &tail.info {
            rest.push_str(&format!(" /Info {}", String::from_utf8_lossy(info)));
        }
        if let Some(id) = &tail.id {
            rest.push_str(&format!(" /ID {}", String::from_utf8_lossy(id)));
        }
        rest.push_str(&format!(" /Prev {}", tail.prev));
        if tail.stream {
            // a cross-reference stream, itself an object: each entry a
            // kind (1: in the file), where, and its generation
            let me = self.next;
            self.at.push((me, 0, start));
            self.at.sort();
            let mut index = String::new();
            let mut data = Vec::new();
            for run in runs(&self.at) {
                index.push_str(&format!("{} {} ", run[0].0, run.len()));
                for (_, gen, at) in run {
                    data.push(1u8);
                    data.extend((*at as u32).to_be_bytes());
                    data.extend(gen.to_be_bytes());
                }
            }
            self.out.extend(format!("{me} 0 obj\n<< /Type /XRef /Size {} /W [1 4 2] /Index [{}] {rest} /Length {} >>\nstream\n", me + 1, index.trim_end(), data.len()).bytes());
            self.out.extend(data);
            self.out.extend_from_slice(b"\nendstream\nendobj\n");
        } else {
            self.at.sort();
            self.out.extend_from_slice(b"xref\n");
            for run in runs(&self.at) {
                self.out.extend(format!("{} {}\n", run[0].0, run.len()).bytes());
                for (_, gen, at) in run {
                    self.out.extend(format!("{at:010} {gen:05} n \n").bytes());
                }
            }
            self.out.extend(format!("trailer\n<< /Size {} {rest} >>\n", self.next).bytes());
        }
        self.out.extend(format!("startxref\n{start}\n%%EOF\n").bytes());
        self.out
    }
}

/// `at` (sorted) as runs of objects numbered one after another.
fn runs(at: &[(u32, u16, usize)]) -> Vec<&[(u32, u16, usize)]> {
    let mut out = Vec::new();
    let mut from = 0;
    for i in 1..=at.len() {
        if i == at.len() || at[i].0 != at[i - 1].0 + 1 {
            out.push(&at[from..i]);
            from = i;
        }
    }
    out
}

/// Numbers as a PDF has them, a space between: no more places than say
/// something.
fn nums(v: &[f64]) -> String {
    v.iter()
        .map(|n| {
            let s = format!("{n:.3}");
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        })
        .map(|s| if s.is_empty() || s == "-" { "0".to_string() } else { s })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Text as a PDF's text string: in parentheses when it is plain, else
/// as UTF-16 in hexadecimal after its mark.
fn text_string(s: &str) -> String {
    if s.chars().all(|c| (' '..='~').contains(&c) || c == '\n') {
        let mut out = String::from("(");
        for c in s.chars() {
            match c {
                '(' | ')' | '\\' => {
                    out.push('\\');
                    out.push(c);
                }
                '\n' => out.push_str("\\n"),
                c => out.push(c),
            }
        }
        out.push(')');
        return out;
    }
    let mut out = String::from("<FEFF");
    for u in s.encode_utf16() {
        out.push_str(&format!("{u:04X}"));
    }
    out.push('>');
    out
}

// What follows reads a PDF's objects as they are written, only so far
// as to find a dictionary's entries: where each thing ends.

fn find(b: &[u8], what: &[u8]) -> Option<usize> {
    b.windows(what.len()).position(|w| w == what)
}

fn find_last(b: &[u8], what: &[u8]) -> Option<usize> {
    b.windows(what.len()).rposition(|w| w == what)
}

fn blank(c: u8) -> bool {
    matches!(c, 0 | 9 | 10 | 12 | 13 | 32)
}

fn delimiter(c: u8) -> bool {
    matches!(c, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

/// Past the blanks and comments at `i`.
fn space(b: &[u8], mut i: usize) -> usize {
    while i < b.len() {
        if blank(b[i]) {
            i += 1;
        } else if b[i] == b'%' {
            while i < b.len() && b[i] != b'\n' && b[i] != b'\r' {
                i += 1;
            }
        } else {
            break;
        }
    }
    i
}

/// The whole number at the start of `b` (after blanks), and where it ends.
fn number(b: &[u8]) -> Option<(u64, usize)> {
    let i = space(b, 0);
    let n = b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
    (n > 0).then(|| std::str::from_utf8(&b[i..i + n]).ok()?.parse().ok().map(|v| (v, i + n))).flatten()
}

/// Where the object that begins at `i` (after blanks) ends: a
/// dictionary, an array, a string, a name, a number, a word -- and a
/// reference, `12 0 R`, which is three.
fn skip(b: &[u8], i: usize) -> Option<usize> {
    let i = space(b, i);
    match *b.get(i)? {
        b'<' if b.get(i + 1) == Some(&b'<') => {
            let mut j = i + 2;
            loop {
                j = space(b, j);
                if b.get(j..j + 2)? == b">>" {
                    return Some(j + 2);
                }
                j = skip(b, j)?;
            }
        }
        b'<' => Some(i + b[i..].iter().position(|c| *c == b'>')? + 1),
        b'[' => {
            let mut j = i + 1;
            loop {
                j = space(b, j);
                if *b.get(j)? == b']' {
                    return Some(j + 1);
                }
                j = skip(b, j)?;
            }
        }
        b'(' => {
            let (mut j, mut deep) = (i + 1, 1);
            while deep > 0 {
                match *b.get(j)? {
                    b'\\' => j += 1,
                    b'(' => deep += 1,
                    b')' => deep -= 1,
                    _ => {}
                }
                j += 1;
            }
            Some(j)
        }
        b'/' => Some(i + 1 + b[i + 1..].iter().take_while(|c| !blank(**c) && !delimiter(**c)).count()),
        c if delimiter(c) => None,
        _ => {
            let end = i + b[i..].iter().take_while(|c| !blank(**c) && !delimiter(**c)).count();
            // a reference: two whole numbers and an R
            if b[i..end].iter().all(u8::is_ascii_digit) {
                if let Some((_, g)) = number(&b[end..]) {
                    let r = space(b, end + g);
                    if b.get(r) == Some(&b'R') && b.get(r + 1).is_none_or(|c| blank(*c) || delimiter(*c)) {
                        return Some(r + 1);
                    }
                }
            }
            Some(end)
        }
    }
}

/// Each entry of dictionary `d` (written `<< ... >>`): its key, and
/// where its value begins and ends in `d`.
fn entries(d: &[u8]) -> Option<Vec<(&[u8], usize, usize)>> {
    let mut i = find(d, b"<<")? + 2;
    let mut out = Vec::new();
    loop {
        i = space(d, i);
        if d.get(i..i + 2)? == b">>" {
            return Some(out);
        }
        if d[i] != b'/' {
            return None;
        }
        let k = skip(d, i)?;
        let v0 = space(d, k);
        let v1 = skip(d, v0)?;
        out.push((&d[i + 1..k], v0, v1));
        i = v1;
    }
}

/// Entry `key`'s value in dictionary `d`, as written.
fn get<'a>(d: &'a [u8], key: &str) -> Option<&'a [u8]> {
    entries(d)?.into_iter().find(|(k, ..)| *k == key.as_bytes()).map(|(_, a, b)| &d[a..b])
}

/// Dictionary `d` with entry `key` now `value`: in place of the one it
/// had, or put in before its end.
fn with_key(d: &[u8], key: &str, value: &[u8]) -> Option<Vec<u8>> {
    let start = find(d, b"<<")?;
    let end = start + skip(&d[start..], 0)?;
    let d = &d[start..end];
    let mut out = Vec::with_capacity(d.len() + value.len() + key.len() + 4);
    match entries(d)?.into_iter().find(|(k, ..)| *k == key.as_bytes()) {
        Some((_, a, b)) => {
            out.extend_from_slice(&d[..a]);
            out.extend_from_slice(value);
            out.extend_from_slice(&d[b..]);
        }
        None => {
            out.extend_from_slice(&d[..d.len() - 2]);
            out.extend(format!(" /{key} ").bytes());
            out.extend_from_slice(value);
            out.extend_from_slice(b" >>");
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_page() -> Vec<u8> {
        crate::text::tests::page("BT /F1 12 Tf 20 150 Td (Hello brave) Tj 0 -14 Td (new World, hello) Tj ET")
    }

    fn marks(bytes: &[u8]) -> Vec<Mark> {
        read(&Document::open(Arc::new(bytes.to_vec())).expect("still a PDF"))
    }

    fn mark(quote: &str, note: &str) -> Mark {
        Mark { page: 1, quote: quote.into(), note: note.into() }
    }

    #[test]
    fn a_dictionary_as_written_is_its_entries() {
        let d = b"<< /Type /Page /Parent 2 0 R /Kids [1 0 R << /A (a\\)>>) >>] /S (x(y)z) /H <AB> /N 12 /Annots 7 0 R>>";
        assert_eq!(get(d, "Parent"), Some(&b"2 0 R"[..]));
        assert_eq!(get(d, "Kids"), Some(&b"[1 0 R << /A (a\\)>>) >>]"[..]));
        assert_eq!(get(d, "S"), Some(&b"(x(y)z)"[..]));
        assert_eq!(get(d, "N"), Some(&b"12"[..]));
        assert_eq!(get(d, "Annots"), Some(&b"7 0 R"[..]));
        assert_eq!(get(d, "Absent"), None);
        let with = with_key(d, "Annots", b"[8 0 R]").unwrap();
        assert_eq!(get(&with, "Annots"), Some(&b"[8 0 R]"[..]));
        assert_eq!(get(&with, "N"), Some(&b"12"[..]));
        let with = with_key(b"<</A 1>>", "B", b"[2]").unwrap();
        assert_eq!((get(&with, "A"), get(&with, "B")), (Some(&b"1"[..]), Some(&b"[2]"[..])));
    }

    #[test]
    fn a_mark_written_is_read_back_and_the_file_before_it_is_untouched() {
        let bytes = text_page();
        assert_eq!(marks(&bytes), []);
        let (a, b) = (mark("brave new", "two lines"), mark("", "of the page"));
        let one = write(&bytes, &[Change::Add(&a)]).unwrap();
        assert!(one.starts_with(&bytes), "what was there is there, byte for byte");
        assert_eq!(marks(&one), [mark("brave new", "two lines")]);
        // another on top of it, and words that are nowhere: a note of them
        let c = mark("absent words", "said");
        let three = write(&one, &[Change::Add(&b), Change::Add(&c)]).unwrap();
        assert!(three.starts_with(&one));
        assert_eq!(marks(&three), [a.clone(), b.clone(), mark("", "absent words\nsaid")]);
        // the page still reads and draws as it did
        let doc = Document::open(Arc::new(three.clone())).unwrap();
        assert_eq!(doc.text(0).text(0..11), "Hello brave");
        // all of them replaced: only the new ones are there
        let d = mark("World", "");
        let set = write(&three, &[Change::Set(std::slice::from_ref(&d))]).unwrap();
        assert_eq!(marks(&set), [d]);
        let none = write(&set, &[Change::Set(&[])]).unwrap();
        assert_eq!(marks(&none), []);
        // nothing to do is nothing done
        assert_eq!(write(&none, &[Change::Set(&[])]).unwrap(), none);
    }

    #[test]
    fn a_highlight_is_drawn_over_its_words() {
        let bytes = write(&text_page(), &[Change::Add(&mark("Hello", "é: not plain"))]).unwrap();
        assert_eq!(marks(&bytes), [mark("Hello", "é: not plain")]);
        let doc = Document::open(Arc::new(bytes)).unwrap();
        let mut r = crate::Raster::with_threads(&doc, 0);
        r.rgba = true;
        let b = r.draw(0, 2., None, false);
        // under "Hello" (its first box) the page is yellow, not white;
        // beside the text it is white still
        let t = doc.text(0);
        let at = |x: f32, y: f32| {
            let i = ((y * 2.) as usize * b.width as usize + (x * 2.) as usize) * 4;
            [b.data[i], b.data[i + 1], b.data[i + 2]]
        };
        let h = t.boxes[0];
        let on = at(h[0] + 0.5, h[1] + 1.);
        assert!(on[0] > 200 && on[1] > 180 && on[2] < 160, "yellow: {on:?}");
        assert_eq!(at(280., 190.), [255, 255, 255]);
    }
}
