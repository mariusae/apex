//! A document's table of contents, as the PDF has it (its outline, or
//! "bookmarks"): each entry's title, how deep it is, and the page and
//! place it goes to. hayro reads none of this, so the objects are
//! walked here: the catalog's `/Outlines`, each entry's `/Dest` or its
//! `/A` action's `/D`, a name looked up in the catalog's `/Dests` or
//! the `/Names` tree.

use std::collections::{HashMap, HashSet};

use hayro::hayro_syntax::object::{Array, Dict, MaybeRef, Name, Object, ObjectIdentifier};
use hayro::hayro_syntax::Pdf;

use crate::Document;

/// One entry.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// How deep: 0 for the top.
    pub level: u8,
    pub title: String,
    /// The page it goes to (from 0), and how far down it in points
    /// where the PDF says.
    pub page: usize,
    pub y: Option<f32>,
}

/// The most entries read: a document with more is taken to be broken
/// (or its entries linked in a ring).
const MOST: usize = 50_000;

type Str<'a> = hayro::hayro_syntax::object::String<'a>;

/// Where a document's destinations are: what an entry of its table of
/// contents, or a link on a page, goes to.
pub(crate) struct Dests<'a> {
    doc: &'a Document,
    pages: HashMap<ObjectIdentifier, usize>,
    names: Option<HashMap<Vec<u8>, Object<'a>>>,
    catalog: Dict<'a>,
}

struct Walk<'a> {
    dests: Dests<'a>,
    seen: HashSet<ObjectIdentifier>,
    out: Vec<Entry>,
}

/// `doc`'s table of contents, in order; empty when it has none.
pub fn read(doc: &Document) -> Vec<Entry> {
    let Some(dests) = Dests::new(doc) else { return Vec::new() };
    let Some(first) = dests.catalog.get::<Dict<'_>>("Outlines").and_then(|o| o.get::<Dict<'_>>("First")) else { return Vec::new() };
    let mut w = Walk { dests, seen: HashSet::new(), out: Vec::new() };
    w.level(first, 0);
    w.out
}

impl<'a> Walk<'a> {
    fn level(&mut self, first: Dict<'a>, level: u8) {
        let mut item = Some(first);
        while let Some(d) = item {
            if self.out.len() >= MOST || d.obj_id().is_some_and(|id| !self.seen.insert(id)) {
                return;
            }
            let title = d.get::<Str<'_>>("Title").map(|s| string(s.as_bytes())).unwrap_or_default();
            let dest = d.get::<Object<'_>>("Dest").or_else(|| d.get::<Dict<'_>>("A").and_then(|a| a.get::<Object<'_>>("D")));
            // (an entry that goes nowhere -- a web link, a heading with
            // only entries under it -- is kept where one under it goes
            // somewhere: it is given that one's place)
            let at = self.out.len();
            let place = dest.and_then(|o| self.dests.dest(o, 0));
            let title: String = title.split_whitespace().collect::<Vec<_>>().join(" ");
            if !title.is_empty() {
                self.out.push(Entry { level, title, page: place.map_or(usize::MAX, |p| p.0), y: place.and_then(|p| p.1) });
            }
            if let Some(kid) = d.get::<Dict<'_>>("First").filter(|_| level < 32) {
                self.level(kid, level + 1);
            }
            if self.out.get(at).is_some_and(|e| e.page == usize::MAX) {
                match self.out.get(at + 1).filter(|n| n.level > level && n.page != usize::MAX).map(|n| (n.page, n.y)) {
                    Some((page, y)) => (self.out[at].page, self.out[at].y) = (page, y),
                    None => {
                        self.out.remove(at);
                    }
                }
            }
            item = d.get::<Dict<'_>>("Next");
        }
    }

}

impl<'a> Dests<'a> {
    pub(crate) fn new(doc: &'a Document) -> Option<Dests<'a>> {
        let pdf: &'a Pdf = &doc.pdf;
        let catalog = pdf.xref().get::<Dict<'_>>(pdf.xref().root_id())?;
        let pages = pdf.pages().iter().enumerate().filter_map(|(i, p)| Some((p.raw().obj_id()?, i))).collect();
        Some(Dests { doc, pages, names: None, catalog })
    }

    /// Where destination `o` is: an array `[page /XYZ left top zoom]`
    /// (or another fit), a dictionary with one as its `/D`, or a name
    /// for one.
    pub(crate) fn dest(&mut self, o: Object<'a>, depth: u8) -> Option<(usize, Option<f32>)> {
        if depth > 4 {
            return None;
        }
        match o {
            Object::Array(a) => self.explicit(&a),
            Object::Dict(d) => {
                let inner = d.get::<Object<'_>>("D")?;
                self.dest(inner, depth + 1)
            }
            Object::Name(n) => {
                let named = self.catalog.get::<Dict<'_>>("Dests").and_then(|d| d.get::<Object<'_>>(n.as_str().as_bytes())).or_else(|| self.named(n.as_str().as_bytes()))?;
                self.dest(named, depth + 1)
            }
            Object::String(s) => {
                let named = self.named(s.as_bytes())?;
                self.dest(named, depth + 1)
            }
            _ => None,
        }
    }

    fn explicit(&self, a: &Array<'a>) -> Option<(usize, Option<f32>)> {
        let mut raw = a.raw_iter();
        let page = match raw.next()? {
            MaybeRef::Ref(r) => *self.pages.get(&ObjectIdentifier::new(r.obj_number, r.gen_number))?,
            // (a page's number, as a link to another document has it;
            // some writers have it here too)
            MaybeRef::NotRef(o) => o.into_i32().filter(|n| *n >= 0).map(|n| n as usize).filter(|n| *n < self.doc.pages())?,
        };
        let rest: Vec<Object<'_>> = a.iter::<Object<'_>>().skip(1).collect();
        let kind = rest.first().cloned().and_then(Object::into_name);
        let num = |i: usize| rest.get(i).cloned().and_then(Object::into_f32);
        // how far up the page its top is to be, where it says
        let top = match kind.as_ref().map(Name::as_str) {
            Some("XYZ") => num(2),
            Some("FitH" | "FitBH") => num(1),
            Some("FitR") => num(4),
            _ => None,
        };
        let high = self.doc.size(page).1;
        Some((page, top.filter(|t| t.is_finite()).map(|t| (high - t).clamp(0., high))))
    }

    /// The destination named `name` in the catalog's `/Names` tree, all
    /// of which is read the first time one is asked for.
    fn named(&mut self, name: &[u8]) -> Option<Object<'a>> {
        if self.names.is_none() {
            let mut all = HashMap::new();
            if let Some(root) = self.catalog.get::<Dict<'_>>("Names").and_then(|n| n.get::<Dict<'_>>("Dests")) {
                tree(root, &mut all, 0);
            }
            self.names = Some(all);
        }
        self.names.as_ref()?.get(name).cloned()
    }
}

/// A name tree's names and what each is for.
fn tree<'a>(node: Dict<'a>, out: &mut HashMap<Vec<u8>, Object<'a>>, depth: u8) {
    if depth > 24 || out.len() > 500_000 {
        return;
    }
    if let Some(names) = node.get::<Array<'_>>("Names") {
        let mut it = names.iter::<Object<'_>>();
        while let (Some(k), Some(v)) = (it.next(), it.next()) {
            if let Some(k) = k.into_string() {
                out.insert(k.as_bytes().to_vec(), v);
            }
        }
    }
    if let Some(kids) = node.get::<Array<'_>>("Kids") {
        for kid in kids.iter::<Dict<'_>>() {
            tree(kid, out, depth + 1);
        }
    }
}

/// A PDF text string as text: UTF-16 after its mark, UTF-8 after its
/// own, else PDFDocEncoding (taken as Latin-1, which it is but for a
/// few marks).
pub(crate) fn string(b: &[u8]) -> String {
    if let Some(rest) = b.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = rest.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&units);
    }
    if let Some(rest) = b.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&units);
    }
    if let Some(rest) = b.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    b.iter().map(|&c| c as char).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Arc;

    pub(crate) fn pdf(objs: &[String]) -> Vec<u8> {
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

    #[test]
    fn a_table_of_contents_is_its_entries_their_depth_and_where_they_go() {
        // three pages (3, 4, 5); the outline (6) has "One" (7) with
        // "Inner" (8) under it, then "Two" (9), by a name, and "Web"
        // (10), which goes to no page
        let objs = [
            "<< /Type /Catalog /Pages 2 0 R /Outlines 6 0 R /Dests << /sec2 [5 0 R /Fit] >> >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 300] >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 300] >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 300] >>",
            "<< /Type /Outlines /First 7 0 R /Last 10 0 R >>",
            "<< /Title (One) /Parent 6 0 R /Next 9 0 R /First 8 0 R /Last 8 0 R /Dest [3 0 R /XYZ 0 250 0] >>",
            "<< /Title <FEFF0049006E006E0065007200A00E9> /Parent 7 0 R /A << /S /GoTo /D [4 0 R /FitH 100] >> >>",
            "<< /Title (Two) /Parent 6 0 R /Prev 7 0 R /Next 10 0 R /Dest /sec2 >>",
            "<< /Title (Web) /Parent 6 0 R /Prev 9 0 R /A << /S /URI /URI (http://example.com) >> >>",
        ]
        .map(String::from);
        let doc = Document::open(Arc::new(pdf(&objs))).unwrap();
        let got = read(&doc);
        let e = |level, title: &str, page, y| Entry { level, title: title.into(), page, y };
        assert_eq!(got.len(), 3, "{got:?}");
        assert_eq!(got[0], e(0, "One", 0, Some(50.)));
        assert_eq!((got[1].level, got[1].page, got[1].y), (1, 1, Some(200.)));
        assert!(got[1].title.starts_with("Inner"), "{:?}", got[1].title);
        assert_eq!(got[2], e(0, "Two", 2, None));
    }

    #[test]
    fn a_document_with_no_table_of_contents_has_none_and_a_ring_of_entries_ends() {
        let doc = Document::open(Arc::new(crate::pool::tests::blank(2))).unwrap();
        assert_eq!(read(&doc), []);
        let objs = [
            "<< /Type /Catalog /Pages 2 0 R /Outlines 4 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 300] >>",
            "<< /First 5 0 R >>",
            "<< /Title (A) /Next 6 0 R /Dest [3 0 R /Fit] >>",
            "<< /Title (B) /Next 5 0 R /Dest [3 0 R /Fit] >>",
        ]
        .map(String::from);
        let doc = Document::open(Arc::new(pdf(&objs))).unwrap();
        assert_eq!(read(&doc).iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["A", "B"]);
    }
}
