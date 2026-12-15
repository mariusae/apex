//! A PDF drawn by apex itself (DESIGN.md "Files shown as themselves"):
//! `apex_pdf`'s view of it for each body showing one, painted where the
//! body is as anything of gpui's is. B1 selects in its text; B2 and B3
//! are answered for the word under the pointer. What a window's state
//! says of it -- the page to go to (`Pane::scroll`, `Scroll::Line`) --
//! it follows; what is shown is its own to say back (`page`, `thumb`).
//!
//! A PDF that cannot be read (`Pdfs::document`) is said to be so where
//! it would be shown; there is no other reader to fall back on.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::{Bounds, Pixels, Window};

use apex_core::FaceRef;
use apex_pdf::view::PdfView;
use apex_pdf::Document;

/// One body's view.
struct Host {
    view: PdfView,
    /// The bytes it shows (their `Arc`'s address and length): others,
    /// and the view is made again where it was.
    doc: (usize, usize),
    bounds: Option<Bounds<Pixels>>,
    shown: bool,
    /// The window's scrolls followed (`Pane::scrolls`).
    scrolls: u64,
    /// Its table of contents, read when the document is made, not yet
    /// said to the session (`take_outlines`).
    outline: Option<Vec<apex_core::OutlineItem>>,
}

/// Bytes read as a document, or why they could not be.
type Read = Result<Arc<Document>, String>;

#[derive(Default)]
pub struct Pdfs {
    hosts: HashMap<FaceRef, Host>,
    /// The threads that draw pages, made with the first PDF.
    pool: Option<apex_pdf::Pool>,
    /// The documents read, by their bytes (held, so that an address
    /// is no other bytes'); those no view shows are let go (`settle`).
    docs: RefCell<HashMap<(usize, usize), (Arc<Vec<u8>>, Read)>>,
    /// Views done with, their textures still gpui's to free (`paint`).
    gone: Vec<PdfView>,
    /// The body a press began a selection in, while the button is down,
    /// and where: a release where it was pressed is a click (`released`).
    pressed: Option<(FaceRef, gpui::Point<Pixels>)>,
    /// What the pointer is over in a PDF, as its shape says.
    over: Option<(FaceRef, Over)>,
}

/// What of a PDF the pointer is over.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Over {
    Text,
    Link,
}

fn key(bytes: &Arc<Vec<u8>>) -> (usize, usize) {
    (Arc::as_ptr(bytes) as usize, bytes.len())
}

impl Pdfs {
    /// `bytes` as a document: read once, however often they are shown.
    /// An error says why they are none: locked with a password, or not
    /// a PDF that can be read.
    pub fn document(&self, bytes: &Arc<Vec<u8>>) -> Read {
        let mut docs = self.docs.borrow_mut();
        let (_, read) = docs.entry(key(bytes)).or_insert_with(|| {
            let read = Document::open(bytes.clone()).map_err(|e| match e {
                apex_pdf::Error::Locked => "it is locked with a password".to_string(),
                apex_pdf::Error::Empty => "it has no pages".to_string(),
                apex_pdf::Error::Unreadable(why) => format!("it cannot be read ({why})"),
            });
            if let Ok(doc) = &read {
                // (a Look finds at once what is read already)
                doc.read_ahead();
            }
            (bytes.clone(), read)
        });
        read.clone()
    }

    /// Body `at`'s view where `bounds` are, showing `bytes`, made now if
    /// it is not there; going to the page its window says when it says
    /// so anew (`scroll`: its count of scrolls and the last). `wake`
    /// makes what is called, on any thread, when a page has been drawn.
    pub fn place<W: Fn() + Send + Sync + 'static>(&mut self, at: FaceRef, bounds: Bounds<Pixels>, bytes: &Arc<Vec<u8>>, scroll: (u64, Option<apex_core::Scroll>), wake: impl FnOnce() -> W) {
        let k = key(bytes);
        if self.hosts.get(&at).is_none_or(|h| h.doc != k) {
            let Ok(doc) = self.document(bytes) else { return };
            let pool = self.pool.get_or_insert_with(|| apex_pdf::Pool::new(0));
            let mut view = PdfView::new(doc.clone(), pool, wake());
            let t = crate::theme::theme();
            (view.ground, view.selection) = (t.column, t.body_sel);
            let outline = Some(contents(&doc));
            match self.hosts.get_mut(&at) {
                // (a change on disk, or a mark made, keeps where it was)
                Some(h) => {
                    view.carry(&mut h.view);
                    self.gone.push(std::mem::replace(&mut h.view, view));
                    (h.doc, h.outline) = (k, outline);
                }
                None => {
                    self.hosts.insert(at, Host { view, doc: k, bounds: None, shown: true, scrolls: 0, outline });
                }
            }
        }
        let h = self.hosts.get_mut(&at).expect("made");
        h.bounds = Some(bounds);
        h.shown = true;
        if scroll.0 != h.scrolls {
            h.scrolls = scroll.0;
            if let Some(apex_core::Scroll::Line(n)) = scroll.1 {
                h.view.go_to(n.max(1) as usize - 1);
            }
        }
    }

    /// Body `at`'s view painted where it was placed; `lit` is how far
    /// across what is selected the band of a copy is (`shimmer`).
    pub fn paint(&mut self, at: FaceRef, lit: Option<f32>, window: &mut Window, cx: &mut gpui::App) {
        for mut v in self.gone.drain(..) {
            v.release(window, cx);
        }
        if let Some((h, bounds)) = self.hosts.get_mut(&at).and_then(|h| h.bounds.map(|b| (h, b))) {
            let t = crate::theme::theme();
            // (its selection is a text's, as any lens's is)
            (h.view.ground, h.view.selection) = (t.column, t.body_sel);
            h.view.paint(bounds, window, cx);
            if let Some(phase) = lit {
                let rows = h.view.selection_rows(window.scale_factor());
                window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| crate::shimmer::paint(window, &rows, phase));
                window.request_animation_frame();
            }
        }
    }

    /// The views not drawn this frame not shown, those of bodies gone
    /// dropped, and the documents no view shows with them.
    pub fn settle(&mut self, shown: &HashSet<FaceRef>, alive: impl Fn(FaceRef) -> bool) {
        let gone: Vec<FaceRef> = self.hosts.keys().copied().filter(|at| !alive(*at)).collect();
        for at in gone {
            self.gone.extend(self.hosts.remove(&at).map(|h| h.view));
        }
        for (at, h) in self.hosts.iter_mut() {
            h.shown = shown.contains(at);
        }
        if self.pressed.is_some_and(|(at, _)| !self.hosts.contains_key(&at)) {
            self.pressed = None;
        }
        let used: HashSet<(usize, usize)> = self.hosts.values().map(|h| h.doc).collect();
        self.docs.get_mut().retain(|k, _| used.contains(k));
    }

    /// The page body `at` shows the top of, 1-based.
    pub fn page(&self, at: FaceRef) -> Option<u32> {
        self.hosts.get(&at).map(|h| h.view.page().0 as u32 + 1)
    }

    /// The text selected in body `at`'s PDF, if any.
    pub fn selection(&self, at: FaceRef) -> Option<String> {
        self.hosts.get(&at)?.view.selection_text().filter(|s| !s.is_empty())
    }

    /// The word under `point` (the window's, from its top left) in body
    /// `at`'s PDF, or the selection when the point is in it; for B2 and
    /// B3.
    pub fn word_at(&self, at: FaceRef, point: gpui::Point<Pixels>) -> Option<String> {
        let h = self.hosts.get(&at)?;
        if !h.view.on_text(point) {
            return None;
        }
        h.view.word_at(point).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    }

    /// B1 down at `point` in body `at`, the `clicks`th there: a
    /// selection begun (a word with the second, a line with the third).
    pub fn press(&mut self, at: FaceRef, point: gpui::Point<Pixels>, clicks: usize) {
        if let Some(h) = self.hosts.get_mut(&at) {
            h.view.press(point, clicks);
            self.pressed = Some((at, point));
        }
    }

    /// The pointer moved to `point` in body `over`, with B1 down
    /// (`down`) or not: the selection begun in a body grown to there,
    /// and what the pointer is over known. Whether anything changed
    /// that is to be drawn.
    pub fn moved(&mut self, over: FaceRef, point: gpui::Point<Pixels>, down: bool) -> bool {
        let now = self.hosts.get(&over).and_then(|h| if h.view.link_at(point).is_some() { Some(Over::Link) } else if h.view.on_text(point) { Some(Over::Text) } else { None }).map(|o| (over, o));
        let changed = now != self.over;
        self.over = now;
        if !down {
            self.pressed = None;
            return changed;
        }
        let Some(h) = self.pressed.and_then(|(at, _)| self.hosts.get_mut(&at)) else { return changed };
        let was = h.view.selected();
        h.view.drag(point);
        h.view.selected() != was || changed
    }

    /// B1 let go at `point` in body `at`: where the link there goes,
    /// when it was pressed there too and nothing was selected by it (a
    /// click on a link). A place in the document is gone to here; an
    /// address is given back, to be opened.
    pub fn released(&mut self, at: FaceRef, point: gpui::Point<Pixels>) -> Option<String> {
        let (on, from) = self.pressed.take()?;
        let h = self.hosts.get_mut(&at).filter(|_| on == at)?;
        let near = f32::from(point.x - from.x).abs() < 3. && f32::from(point.y - from.y).abs() < 3.;
        if !near || h.view.selected().is_some() {
            return None;
        }
        match h.view.link_at(point)? {
            apex_pdf::links::To::Place(page, y) => {
                h.view.go_to_place(page, y);
                None
            }
            apex_pdf::links::To::Uri(u) => Some(u),
        }
    }

    /// What the pointer is over in body `at`'s PDF: text (an I-beam) or
    /// a link (a hand).
    pub fn over(&self, at: FaceRef) -> Option<Over> {
        self.over.filter(|(o, _)| *o == at).map(|(_, o)| o)
    }

    /// Look for `text` in body `at`'s PDF, from what is selected,
    /// forwards or back, round from the end: the next found selected
    /// and shown. Whether it was there at all.
    pub fn find(&mut self, at: FaceRef, text: &str, back: bool) -> bool {
        let text = if text.is_empty() { self.selection(at).unwrap_or_default() } else { text.to_string() };
        let Some(h) = self.hosts.get_mut(&at).filter(|_| !text.trim().is_empty()) else { return false };
        h.view.find(&text, back)
    }

    /// A Look as it is typed: `text` as it stands now looked for from
    /// where the last was found (or the view's top), round from the end
    /// -- so a word typed further stays on what it found while that
    /// still is one. Nothing typed: nothing selected. Whether it was
    /// there at all.
    pub fn find_typed(&mut self, at: FaceRef, text: &str) -> bool {
        self.hosts.get_mut(&at).is_some_and(|h| h.view.find_typed(text))
    }

    /// How high body `at`'s view is, in the screen's points.
    pub fn high(&self, at: FaceRef) -> Option<f64> {
        self.hosts.get(&at).and_then(|h| h.bounds).map(|b| f64::from(f32::from(b.size.height)))
    }

    /// ⌘+ ⌘− ⌘0 over body `at`'s PDF: a step bigger or smaller about
    /// `point` (the window's), or its width again.
    pub fn zoom(&mut self, at: FaceRef, by: i8, point: gpui::Point<Pixels>) -> bool {
        let Some((h, b)) = self.hosts.get_mut(&at).and_then(|h| h.bounds.map(|b| (h, b))) else { return false };
        h.view.zoom_by(by, Some(gpui::point(point.x - b.origin.x, point.y - b.origin.y)));
        true
    }

    /// Whether body `at` has a PDF's view.
    pub fn has(&self, at: FaceRef) -> bool {
        self.hosts.contains_key(&at)
    }

    /// Body `at`'s view scrolled by so many of the screen's points down
    /// (and across, where it is wider than its window).
    pub fn scroll_by(&mut self, at: FaceRef, dy: f64) {
        self.scroll_by2(at, 0., dy);
    }

    pub fn scroll_by2(&mut self, at: FaceRef, dx: f64, dy: f64) {
        if let Some(h) = self.hosts.get_mut(&at) {
            h.view.scroll_by(dx as f32, dy as f32);
        }
    }

    /// Body `at`'s view with its top `frac` of the way down the whole.
    pub fn scroll_to_fraction(&mut self, at: FaceRef, frac: f64) {
        if let Some(h) = self.hosts.get_mut(&at) {
            h.view.scroll_to_fraction(frac as f32);
        }
    }

    /// The part of the whole body `at`'s view shows: where it starts and
    /// ends, 0 to 1.
    pub fn thumb(&self, at: FaceRef) -> (f32, f32) {
        self.hosts.get(&at).map_or((0., 1.), |h| h.view.thumb())
    }

    /// The tables of contents read since last asked, each with its body.
    pub fn take_outlines(&mut self) -> Vec<(FaceRef, Vec<apex_core::OutlineItem>)> {
        self.hosts.iter_mut().filter_map(|(at, h)| h.outline.take().map(|o| (*at, o))).collect()
    }

    /// Is there a table of contents not yet taken?
    pub fn news(&self) -> bool {
        self.hosts.values().any(|h| h.outline.is_some())
    }

    /// What is selected in body `at`'s PDF, to mark: the page it begins
    /// on (from 1) and its words as one line.
    pub fn selected(&self, at: FaceRef) -> Option<(u32, String)> {
        let h = self.hosts.get(&at)?;
        let (from, _) = h.view.selected()?;
        let words = one_line(&h.view.selection_text()?);
        (!words.is_empty()).then_some((from.page as u32 + 1, words))
    }

    /// Where body `at`'s view is, in pages: the page at its top (and
    /// how far into it), how many there are, how many show -- as its
    /// outline reckons it, every page taken as high as the rest.
    pub fn scroll(&self, at: FaceRef) -> Option<(f64, f64, f64)> {
        let h = self.hosts.get(&at)?;
        let (t0, t1) = h.view.thumb();
        let n = h.view.document().pages() as f64;
        Some((f64::from(t0) * n, n, f64::from(t1 - t0) * n))
    }

    /// The body whose PDF is under `point` (the window's).
    pub fn at_point(&self, point: gpui::Point<Pixels>) -> Option<FaceRef> {
        self.hosts.iter().find(|(_, h)| h.shown && h.bounds.is_some_and(|b| b.contains(&point))).map(|(at, _)| *at)
    }
}

/// A mark on a PDF, as the window's text writes it (DESIGN.md "Files
/// shown as themselves"): a line of its page and the words it is on,
/// `12 the words highlighted`, and under it, each line indented by a
/// tab, what is noted of them. No words is a note on the page. The
/// buffer's own (`apex_core::buffer::Annot`): one made here is a change
/// in the log, not bytes.
pub use apex_core::buffer::Annot as Mark;

/// The marks the window's text says: each line that starts with a page
/// number, and the lines indented under it its note. Any other line is
/// no mark, and nothing is under it.
pub fn parse(text: &str) -> Vec<Mark> {
    let mut out: Vec<Mark> = Vec::new();
    let mut open = false;
    for line in text.lines() {
        if let Some(note) = line.strip_prefix('\t').filter(|_| open) {
            let m = out.last_mut().expect("open");
            if !m.note.is_empty() {
                m.note.push('\n');
            }
            m.note.push_str(note.trim_end());
            continue;
        }
        let digits = line.chars().take_while(|c| c.is_ascii_digit()).count();
        let rest = &line[digits..];
        match line[..digits].parse::<u32>() {
            Ok(page) if page > 0 && (rest.is_empty() || rest.starts_with(char::is_whitespace)) => {
                out.push(Mark { page, quote: one_line(rest), note: String::new() });
                open = true;
            }
            _ => open = false,
        }
    }
    out
}

/// The window's text of `marks` (`parse`'s inverse).
pub fn write(marks: &[Mark]) -> String {
    let mut out = String::new();
    for m in marks {
        out.push_str(&m.page.to_string());
        if !m.quote.is_empty() {
            out.push(' ');
            out.push_str(&m.quote);
        }
        out.push('\n');
        for line in m.note.lines() {
            out.push('\t');
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Words as one line: every run of blanks and line ends one space.
pub fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The highlights and notes PDF `bytes` has, as marks (`%notes`
/// writes them). None for bytes that are no PDF that can be read.
pub fn marks(bytes: &[u8]) -> Option<Vec<Mark>> {
    let doc = Document::open(Arc::new(bytes.to_vec())).ok()?;
    Some(apex_pdf::marks::read(&doc).into_iter().map(|m| Mark { page: m.page, quote: m.quote, note: m.note }).collect())
}

/// The marks of a PDF changed both here and on disk, made one: the
/// disk's (`theirs`), less those taken away here and with those put on
/// here -- each against `base`, the marks of the version both were made
/// from. A mark is what it says, its page, words and note; a note
/// changed is a mark taken away and one put on, so a mark both sides
/// changed is there as each has it, and nothing either side wrote is
/// lost. Marks are counted, not only compared: the same words marked
/// twice are two.
pub fn merge(base: &[Mark], ours: &[Mark], theirs: &[Mark]) -> Vec<Mark> {
    // what is left of `of` once each in `less` takes one like it away
    let less = |of: &[Mark], less: &[Mark]| {
        let mut left: Vec<Mark> = of.to_vec();
        for m in less {
            if let Some(i) = left.iter().position(|x| x == m) {
                left.remove(i);
            }
        }
        left
    };
    let gone = less(base, ours);
    let new = less(ours, base);
    let mut out = less(theirs, &gone);
    // (one put on both sides is there once)
    let already = less(theirs, base);
    out.extend(less(&new, &already));
    out
}

/// The PDF `bytes` are with the changes `made` on it, each in its
/// turn (`Buffer::made`): what is shown of a PDF changed here, and
/// what is put. The bytes as they were, with the changes after them
/// (`apex_pdf::marks`). None for a PDF that cannot be written to: one
/// that cannot be read, or is encrypted.
pub fn with_made(bytes: &[u8], made: &[apex_core::buffer::Made]) -> Option<Vec<u8>> {
    use apex_core::buffer::Made;
    use apex_pdf::marks::{Change, Mark as M};
    let own = |m: &Mark| M { page: m.page, quote: m.quote.clone(), note: m.note.clone() };
    let mut out = bytes.to_vec();
    for m in made {
        out = match m {
            Made::Add(mark) => apex_pdf::marks::write(&out, &[Change::Add(&own(mark))])?,
            Made::Set(marks) => {
                let marks: Vec<M> = marks.iter().map(own).collect();
                apex_pdf::marks::write(&out, &[Change::Set(&marks)])?
            }
        };
    }
    Some(out)
}

/// The text of the PDF `bytes` are: each page's, with a form feed
/// between pages (acme's page break). None for bytes that are no PDF
/// that can be read.
pub fn text(bytes: &Arc<Vec<u8>>) -> Option<String> {
    let doc = Document::open(bytes.clone()).ok()?;
    let pages: Vec<String> = (0..doc.pages())
        .map(|i| {
            let t = doc.text(i);
            t.text(0..t.chars.len()).trim_end().to_string()
        })
        .collect();
    Some(pages.join("\n\u{c}\n") + "\n")
}

/// A document's table of contents as an outline: each entry at the
/// page it goes to (from 1), as deep as it is (from 1), with its title
/// for its id (`names::slugs`: `@introduction`, the second of a title
/// `@results-1`).
fn contents(doc: &Document) -> Vec<apex_core::OutlineItem> {
    let out = doc.outline();
    let ids = apex_core::names::slugs(out.iter().map(|e| (None, e.title.as_str())));
    out.into_iter()
        .zip(ids)
        .map(|(e, id)| apex_core::OutlineItem { level: (e.level + 1).clamp(1, 4), title: e.title, at: e.page + 1, id: Some(id).filter(|id| apex_core::names::is_section_id(id)), ..Default::default() })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_are_a_page_and_words_a_line_and_their_note_indented_under_it() {
        let text = "12 the words  highlighted\n\ta note on them\n\tand more\n3\n\ta note on the page\nnot a mark\n\tnor under one\n0 no page\n7x nor this\n";
        let marks = parse(text);
        assert_eq!(
            marks,
            vec![
                Mark { page: 12, quote: "the words highlighted".into(), note: "a note on them\nand more".into() },
                Mark { page: 3, quote: String::new(), note: "a note on the page".into() },
            ]
        );
        assert_eq!(write(&marks), "12 the words highlighted\n\ta note on them\n\tand more\n3\n\ta note on the page\n");
        assert_eq!(parse(&write(&marks)), marks);
        assert!(parse("4 a  b\n") != parse("4 a\nb\n"), "a line of its own is no part of the words");
        assert_eq!(parse("4 a  b\n"), parse("4 a b\n"));
    }

    #[test]
    fn marks_made_here_and_on_disk_are_merged_nothing_written_lost() {
        let m = |page: u32, quote: &str, note: &str| Mark { page, quote: quote.into(), note: note.into() };
        let (a, b, c) = (m(1, "a", ""), m(2, "b", "on b"), m(3, "c", ""));
        let base = vec![a.clone(), b.clone()];
        // here: c put on, a taken away; there: d put on
        let d = m(4, "d", "");
        let ours = vec![b.clone(), c.clone()];
        let theirs = vec![a.clone(), b.clone(), d.clone()];
        assert_eq!(merge(&base, &ours, &theirs), vec![b.clone(), d.clone(), c.clone()]);
        // a note changed on both sides: there as each has it
        let (b1, b2) = (m(2, "b", "mine"), m(2, "b", "theirs"));
        assert_eq!(merge(&base, &[a.clone(), b1.clone()], &[a.clone(), b2.clone()]), vec![a.clone(), b2.clone(), b1.clone()]);
        // the same put on both sides: once; taken away on both: gone
        assert_eq!(merge(&base, &[b.clone(), c.clone()], &[b.clone(), c.clone()]), vec![b.clone(), c.clone()]);
        // the same words marked twice here: two
        assert_eq!(merge(&[], &[c.clone(), c.clone()], &[c.clone()]), vec![c.clone(), c.clone()]);
        // no base known: all of ours that the disk has not, nothing taken away
        assert_eq!(merge(&[], &[a.clone(), c.clone()], &[a.clone(), d.clone()]), vec![a, d, c]);
    }

    /// A PDF of one page that says `text`, made by hand.
    fn one_page(text: &str) -> Vec<u8> {
        let stream = format!("BT /F1 18 Tf 72 700 Td ({text}) Tj ET");
        let objs = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
            format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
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

    /// Marked here and on disk from one version, merged: both sides'
    /// marks on the disk's PDF, as `Put` over a change on disk makes it.
    #[test]
    fn a_pdf_marked_here_and_on_disk_is_merged_with_both_marks() {
        use apex_core::buffer::Made;
        let base = one_page("the quick brown fox jumps over the lazy dog");
        let m0 = marks(&base).expect("read");
        assert!(m0.is_empty());
        let mark = |quote: &str, note: &str| Mark { page: 1, quote: quote.into(), note: note.into() };
        let ours = with_made(&base, &[Made::Add(mark("quick brown", "mine"))]).expect("marked here");
        let theirs = with_made(&base, &[Made::Add(mark("lazy dog", "theirs"))]).expect("marked there");
        let (o, t) = (marks(&ours).unwrap(), marks(&theirs).unwrap());
        assert_eq!(o.len(), 1, "{o:?}");
        let merged = with_made(&theirs, &[Made::Set(merge(&m0, &o, &t))]).expect("merged");
        let got = marks(&merged).unwrap();
        assert_eq!(got.len(), 2, "{got:?}");
        assert!(got.iter().any(|m| m.quote.contains("quick") && m.note == "mine") && got.iter().any(|m| m.quote.contains("lazy") && m.note == "theirs"), "{got:?}");
    }

    /// The changes made on a PDF and kept in its buffer, made on its
    /// bytes in their turn, as it is shown and put: a mark more, then
    /// another, then these and no others.
    #[test]
    fn changes_made_on_a_pdf_are_made_on_its_bytes_in_their_turn() {
        use apex_core::buffer::Made;
        let base = one_page("the quick brown fox jumps over the lazy dog");
        let mark = |quote: &str, note: &str| Mark { page: 1, quote: quote.into(), note: note.into() };
        let two = [Made::Add(mark("quick brown", "one")), Made::Add(mark("lazy dog", "two"))];
        let got = marks(&with_made(&base, &two).expect("made")).unwrap();
        assert_eq!(got.len(), 2, "{got:?}");
        assert!(got.iter().any(|m| m.note == "one") && got.iter().any(|m| m.note == "two"), "{got:?}");
        // none made: as it is
        assert!(marks(&with_made(&base, &[]).expect("made")).unwrap().is_empty());
        // a set after: those and no others; one more after that, besides
        let set = [two[0].clone(), two[1].clone(), Made::Set(vec![mark("fox jumps", "only")]), Made::Add(mark("lazy dog", "more"))];
        let got = marks(&with_made(&base, &set).expect("made")).unwrap();
        assert_eq!(got.len(), 2, "{got:?}");
        assert!(got.iter().any(|m| m.note == "only") && got.iter().any(|m| m.note == "more") && !got.iter().any(|m| m.note == "one"), "{got:?}");
    }
}
