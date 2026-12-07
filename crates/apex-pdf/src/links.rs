//! The links on a page: each one's rectangle and where it goes -- a
//! place in the document, or an address out of it.

use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_syntax::object::{Array, Dict, Name, Object};
use hayro::kurbo::Point;

use crate::outline::Dests;
use crate::text::Box4;
use crate::Document;

type Str<'a> = hayro::hayro_syntax::object::String<'a>;

/// Where a link goes.
#[derive(Clone, Debug, PartialEq)]
pub enum To {
    /// A page (from 0), and how far down it in points where it says.
    Place(usize, Option<f32>),
    /// An address: a URL.
    Uri(String),
}

/// A link: where it is on its page (as the page is read: points from
/// its top left) and where it goes.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub at: Box4,
    pub to: To,
}

/// Page `page`'s links, in the order it lists them.
pub fn read(doc: &Document, page: usize) -> Vec<Link> {
    let Some(p) = doc.pdf.pages().get(page) else { return Vec::new() };
    let Some(annots) = p.raw().get::<Array<'_>>("Annots") else { return Vec::new() };
    let Some(mut dests) = Dests::new(doc) else { return Vec::new() };
    let to_page = p.initial_transform(true).to_kurbo();
    let mut out = Vec::new();
    for a in annots.iter::<Dict<'_>>() {
        if a.get::<Name<'_>>("Subtype").is_none_or(|n| n.as_str() != "Link") {
            continue;
        }
        let Some(r) = a.get::<Vec<f32>>("Rect").filter(|r| r.len() == 4) else { continue };
        let (c0, c1) = (to_page * Point::new(r[0] as f64, r[1] as f64), to_page * Point::new(r[2] as f64, r[3] as f64));
        let at = [c0.x.min(c1.x) as f32, c0.y.min(c1.y) as f32, c0.x.max(c1.x) as f32, c0.y.max(c1.y) as f32];
        let action = a.get::<Dict<'_>>("A");
        let uri = action.as_ref().filter(|d| d.get::<Name<'_>>("S").is_some_and(|s| s.as_str() == "URI")).and_then(|d| d.get::<Str<'_>>("URI")).map(|s| crate::outline::string(s.as_bytes()));
        let to = match uri {
            Some(u) if !u.trim().is_empty() => Some(To::Uri(u.trim().to_string())),
            _ => a.get::<Object<'_>>("Dest").or_else(|| action.as_ref().filter(|d| d.get::<Name<'_>>("S").is_none_or(|s| s.as_str() == "GoTo")).and_then(|d| d.get::<Object<'_>>("D"))).and_then(|o| dests.dest(o, 0)).map(|(page, y)| To::Place(page, y)),
        };
        if let Some(to) = to {
            out.push(Link { at, to });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn a_pages_links_are_where_they_are_and_where_they_go() {
        let objs = [
            "<< /Type /Catalog /Pages 2 0 R /Dests << /there [4 0 R /XYZ 0 100 0] >> >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 300] /Annots [5 0 R 6 0 R 7 0 R] >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 300] >>",
            "<< /Type /Annot /Subtype /Link /Rect [10 280 60 290] /Dest /there >>",
            "<< /Type /Annot /Subtype /Link /Rect [10 200 60 210] /A << /S /URI /URI (https://example.com/a) >> >>",
            "<< /Type /Annot /Subtype /Text /Rect [10 100 30 120] /Contents (no link) >>",
        ]
        .map(String::from);
        let doc = Document::open(Arc::new(crate::outline::tests::pdf(&objs))).unwrap();
        assert_eq!(read(&doc, 0), [Link { at: [10., 10., 60., 20.], to: To::Place(1, Some(200.)) }, Link { at: [10., 90., 60., 100.], to: To::Uri("https://example.com/a".into()) }]);
        assert_eq!(read(&doc, 1), []);
        assert_eq!(doc.link_at(0, 30., 15.), Some(To::Place(1, Some(200.))));
        assert_eq!(doc.link_at(0, 100., 15.), None);
    }
}
