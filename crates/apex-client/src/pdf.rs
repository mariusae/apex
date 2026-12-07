//! A PDF drawn by PDFKit (DESIGN.md "Files shown as themselves"): a
//! `PDFView` of its own for each body showing one, a native view laid
//! over gpui's where the body is, as a page's WKWebView is (`web.rs`).
//! Its B1 is PDFKit's -- a selection in its text -- and its wheel; B2 and
//! B3 are apex's, taken from it before AppKit sends them on
//! (`web::hit::own`) and answered for the word under the pointer. What a
//! window's state says of it -- the page to go to (`Pane::scroll`,
//! `Scroll::Line`) -- it follows; what is shown is its own to say back
//! (`page`, `thumb`).
//!
//! What is drawn over it (a menu, the outline, the finder) is cut out of
//! it, as out of a page (`set_holes`).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::{Bounds, Pixels, Window};

use apex_core::FaceRef;

#[cfg(target_os = "macos")]
use objc::runtime::Object;
#[cfg(target_os = "macos")]
use objc::{class, msg_send, sel, sel_impl};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct P {
    pub x: f64,
    pub y: f64,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct R {
    pub origin: P,
    pub size: P,
}

#[cfg(target_os = "macos")]
#[link(name = "PDFKit", kind = "framework")]
extern "C" {}

/// One body's view.
struct Host {
    #[cfg(target_os = "macos")]
    view: *mut Object,
    /// The bytes it shows (their `Arc`'s address and length): others,
    /// and the document is made again.
    doc: (usize, usize),
    bounds: Option<Bounds<Pixels>>,
    shown: bool,
    /// The window's scrolls followed (`Pane::scrolls`).
    scrolls: u64,
    holes: Vec<(f64, f64, f64, f64)>,
    /// The last Look: what, and where in its finds it is.
    look: Option<(String, usize)>,
    /// How many pages the document has.
    pages: usize,
    /// Its table of contents, read when the document is made, not yet
    /// said to the session (`take_outlines`).
    outline: Option<Vec<apex_core::OutlineItem>>,
}

#[derive(Default)]
pub struct Pdfs {
    hosts: HashMap<FaceRef, Host>,
}

#[cfg(target_os = "macos")]
fn ns(s: &str) -> *mut Object {
    let c = std::ffi::CString::new(s.replace('\0', "")).unwrap_or_default();
    // SAFETY: a plain NSString from a C string, autoreleased
    unsafe { msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()] }
}

#[cfg(target_os = "macos")]
fn string_of(s: *mut Object) -> Option<String> {
    if s.is_null() {
        return None;
    }
    // SAFETY: an NSString's UTF-8, copied out at once
    unsafe {
        let p: *const std::os::raw::c_char = msg_send![s, UTF8String];
        (!p.is_null()).then(|| std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned())
    }
}

/// gpui's own NSView in `window`, which the views go in.
#[cfg(target_os = "macos")]
fn gpui_view(window: &Window) -> Option<*mut Object> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let h = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(h) = h.as_raw() else { return None };
    Some(h.ns_view.as_ptr() as *mut Object)
}

impl Pdfs {
    /// Body `at`'s view where `bounds` are, showing `bytes`, made now if
    /// it is not there; going to the page its window says when it says
    /// so anew (`scroll`: its count of scrolls and the last).
    #[cfg(target_os = "macos")]
    pub fn place(&mut self, at: FaceRef, bounds: Bounds<Pixels>, window: &Window, bytes: &Arc<Vec<u8>>, scroll: (u64, Option<apex_core::Scroll>), paper: u32) {
        let Some(parent) = gpui_view(window) else { return };
        let doc = (Arc::as_ptr(bytes) as usize, bytes.len());
        // SAFETY: AppKit on the main thread; the view is retained while
        // its host is here, and released when it goes (`settle`)
        unsafe {
            if !self.hosts.contains_key(&at) {
                let view: *mut Object = msg_send![class!(PDFView), alloc];
                let zero = R::default();
                let view: *mut Object = msg_send![view, initWithFrame: zero];
                if view.is_null() {
                    return;
                }
                let _: () = msg_send![view, setWantsLayer: true];
                let _: () = msg_send![view, setAutoScales: true];
                // one page after another, scrolled through
                let _: () = msg_send![view, setDisplayMode: 1i64];
                let _: () = msg_send![view, setDisplaysPageBreaks: true];
                let _: () = msg_send![view, setBackgroundColor: color(paper)];
                let _: () = msg_send![parent, addSubview: view];
                crate::web::hit::own(view, true);
                self.hosts.insert(at, Host { view, doc: (0, 0), bounds: None, shown: true, scrolls: 0, holes: Vec::new(), look: None, pages: 0, outline: None });
            }
            let h = self.hosts.get_mut(&at).expect("made");
            if h.doc != doc {
                let data: *mut Object = msg_send![class!(NSData), dataWithBytes: bytes.as_ptr() length: bytes.len()];
                let d: *mut Object = msg_send![class!(PDFDocument), alloc];
                let d: *mut Object = msg_send![d, initWithData: data];
                // (a change on disk keeps the page it was at)
                let page = if h.doc.1 > 0 { current_page(h.view) } else { None };
                let _: () = msg_send![h.view, setDocument: d];
                if !d.is_null() {
                    let _: () = msg_send![d, release];
                }
                h.doc = doc;
                h.pages = if d.is_null() { 0 } else { msg_send![d, pageCount] };
                h.outline = Some(if d.is_null() { Vec::new() } else { contents(d) });
                if let Some(n) = page {
                    go_to_page(h.view, n);
                }
            }
            if h.bounds != Some(bounds) {
                let pb: R = msg_send![parent, bounds];
                let flipped: bool = msg_send![parent, isFlipped];
                let (x, y, w, hh) = (f64::from(f32::from(bounds.origin.x)), f64::from(f32::from(bounds.origin.y)), f64::from(f32::from(bounds.size.width)), f64::from(f32::from(bounds.size.height)));
                let y = if flipped { y } else { pb.size.y - y - hh };
                let frame = R { origin: P { x, y }, size: P { x: w, y: hh } };
                let _: () = msg_send![h.view, setFrame: frame];
                h.bounds = Some(bounds);
            }
            if !h.shown {
                let _: () = msg_send![h.view, setHidden: false];
                h.shown = true;
            }
            if scroll.0 != h.scrolls {
                h.scrolls = scroll.0;
                if let Some(apex_core::Scroll::Line(n)) = scroll.1 {
                    go_to_page(h.view, n);
                }
            }
        }
    }

    #[cfg(not(target_os = "macos"))]
    pub fn place(&mut self, _at: FaceRef, _bounds: Bounds<Pixels>, _window: &Window, _bytes: &Arc<Vec<u8>>, _scroll: (u64, Option<apex_core::Scroll>), _paper: u32) {}

    /// The views not drawn this frame hidden, those of bodies gone
    /// dropped.
    pub fn settle(&mut self, shown: &HashSet<FaceRef>, alive: impl Fn(FaceRef) -> bool) {
        #[cfg(target_os = "macos")]
        self.hosts.retain(|at, h| {
            // SAFETY: AppKit on the main thread; released once, as it goes
            unsafe {
                if !alive(*at) {
                    crate::web::hit::own(h.view, false);
                    crate::web::hit::forget(h.view);
                    let _: () = msg_send![h.view, removeFromSuperview];
                    let _: () = msg_send![h.view, release];
                    return false;
                }
                if !shown.contains(at) && h.shown {
                    let _: () = msg_send![h.view, setHidden: true];
                    h.shown = false;
                }
            }
            true
        });
        #[cfg(not(target_os = "macos"))]
        let _ = (shown, alive);
    }

    /// The page body `at` shows the top of, 1-based.
    pub fn page(&self, at: FaceRef) -> Option<u32> {
        #[cfg(target_os = "macos")]
        return self.hosts.get(&at).and_then(|h| current_page(h.view));
        #[cfg(not(target_os = "macos"))]
        None
    }

    /// The text selected in body `at`'s PDF, if any.
    pub fn selection(&self, at: FaceRef) -> Option<String> {
        #[cfg(target_os = "macos")]
        {
            let h = self.hosts.get(&at)?;
            // SAFETY: plain PDFKit queries, main thread
            unsafe {
                let sel: *mut Object = msg_send![h.view, currentSelection];
                if sel.is_null() {
                    return None;
                }
                string_of(msg_send![sel, string]).filter(|s| !s.is_empty())
            }
        }
        #[cfg(not(target_os = "macos"))]
        None
    }

    /// The word under `point` (the window's, from its top left) in body
    /// `at`'s PDF, or the selection when the point is in it; for B2 and
    /// B3.
    pub fn word_at(&self, at: FaceRef, point: gpui::Point<Pixels>) -> Option<String> {
        #[cfg(target_os = "macos")]
        {
            let h = self.hosts.get(&at)?;
            let b = h.bounds?;
            // SAFETY: plain PDFKit queries, main thread
            unsafe {
                let flipped: bool = msg_send![h.view, isFlipped];
                let vb: R = msg_send![h.view, bounds];
                let (x, y) = (f64::from(f32::from(point.x - b.origin.x)), f64::from(f32::from(point.y - b.origin.y)));
                let local = P { x, y: if flipped { y } else { vb.size.y - y } };
                let page: *mut Object = msg_send![h.view, pageForPoint: local nearest: false];
                if page.is_null() {
                    return None;
                }
                let on: P = msg_send![h.view, convertPoint: local toPage: page];
                // within what is selected: that
                let sel: *mut Object = msg_send![h.view, currentSelection];
                if !sel.is_null() {
                    let r: R = msg_send![sel, boundsForPage: page];
                    if on.x >= r.origin.x && on.x <= r.origin.x + r.size.x && on.y >= r.origin.y && on.y <= r.origin.y + r.size.y {
                        if let Some(s) = string_of(msg_send![sel, string]).filter(|s| !s.trim().is_empty()) {
                            return Some(s);
                        }
                    }
                }
                let word: *mut Object = msg_send![page, selectionForWordAtPoint: on];
                if word.is_null() {
                    return None;
                }
                string_of(msg_send![word, string]).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
            }
        }
        #[cfg(not(target_os = "macos"))]
        None
    }

    /// Look for `text` in body `at`'s PDF, from the last found, forwards
    /// or back, round from the end: the next found selected and shown.
    /// Whether it was there at all.
    pub fn find(&mut self, at: FaceRef, text: &str, back: bool) -> bool {
        #[cfg(target_os = "macos")]
        {
            let text = if text.is_empty() { self.selection(at).unwrap_or_default() } else { text.to_string() };
            let Some(h) = self.hosts.get_mut(&at).filter(|_| !text.is_empty()) else { return false };
            // SAFETY: plain PDFKit calls, main thread
            unsafe {
                let doc: *mut Object = msg_send![h.view, document];
                if doc.is_null() {
                    return false;
                }
                // case aside (NSCaseInsensitiveSearch)
                let found: *mut Object = msg_send![doc, findString: ns(&text) withOptions: 1u64];
                let n: usize = if found.is_null() { 0 } else { msg_send![found, count] };
                if n == 0 {
                    return false;
                }
                let i = match &h.look {
                    Some((was, i)) if *was == text => {
                        if back {
                            (i + n - 1) % n
                        } else {
                            (i + 1) % n
                        }
                    }
                    _ if back => n - 1,
                    _ => 0,
                };
                h.look = Some((text, i));
                let sel: *mut Object = msg_send![found, objectAtIndex: i];
                let _: () = msg_send![h.view, setCurrentSelection: sel];
                let _: () = msg_send![h.view, goToSelection: sel];
                true
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (at, text, back);
            false
        }
    }

    /// A Look as it is typed: `text` as it stands now looked for from
    /// page `from` (1-based, where the view was when the typing began)
    /// on, round from the end -- the first found there selected and
    /// shown, so a word typed further stays on what it found while that
    /// still is one. Nothing typed: nothing selected. Whether it was
    /// there at all.
    pub fn find_typed(&mut self, at: FaceRef, text: &str, from: u32) -> bool {
        #[cfg(target_os = "macos")]
        {
            let Some(h) = self.hosts.get_mut(&at) else { return false };
            // SAFETY: plain PDFKit calls, main thread
            unsafe {
                let doc: *mut Object = msg_send![h.view, document];
                if doc.is_null() {
                    return false;
                }
                if text.is_empty() {
                    h.look = None;
                    let _: () = msg_send![h.view, clearSelection];
                    return true;
                }
                let found: *mut Object = msg_send![doc, findString: ns(text) withOptions: 1u64];
                let n: usize = if found.is_null() { 0 } else { msg_send![found, count] };
                if n == 0 {
                    return false;
                }
                // (the finds come in the document's order)
                let page_of = |i: usize| -> usize {
                    let sel: *mut Object = msg_send![found, objectAtIndex: i];
                    let pages: *mut Object = msg_send![sel, pages];
                    let first: *mut Object = if pages.is_null() { std::ptr::null_mut() } else { msg_send![pages, firstObject] };
                    if first.is_null() {
                        return 0;
                    }
                    msg_send![doc, indexForPage: first]
                };
                let want = from.saturating_sub(1) as usize;
                let i = (0..n).find(|&i| page_of(i) >= want).unwrap_or(0);
                h.look = Some((text.to_string(), i));
                let sel: *mut Object = msg_send![found, objectAtIndex: i];
                let _: () = msg_send![h.view, setCurrentSelection: sel];
                let _: () = msg_send![h.view, goToSelection: sel];
                true
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (at, text, from);
            false
        }
    }

    /// How high body `at`'s view is, in the screen's points.
    pub fn high(&self, at: FaceRef) -> Option<f64> {
        self.hosts.get(&at).and_then(|h| h.bounds).map(|b| f64::from(f32::from(b.size.height)))
    }

    /// Body `at`'s PDF a step bigger (`by` > 0), smaller, or fitted to
    /// its window again (0). False when it is no PDF here.
    pub fn zoom(&mut self, at: FaceRef, by: i8) -> bool {
        #[cfg(target_os = "macos")]
        {
            let Some(h) = self.hosts.get(&at) else { return false };
            // SAFETY: plain PDFKit calls, main thread
            unsafe {
                match by {
                    0 => {
                        let _: () = msg_send![h.view, setAutoScales: true];
                    }
                    b if b > 0 => {
                        let _: () = msg_send![h.view, zoomIn: std::ptr::null_mut::<Object>()];
                    }
                    _ => {
                        let _: () = msg_send![h.view, zoomOut: std::ptr::null_mut::<Object>()];
                    }
                }
            }
            true
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (at, by);
            false
        }
    }

    /// Whether body `at` is a PDF shown here.
    pub fn has(&self, at: FaceRef) -> bool {
        self.hosts.contains_key(&at)
    }

    /// Body `at`'s view scrolled by `dy` (the screen's points; up for
    /// less than 0), or so that `frac` of the way down is at its top:
    /// acme's B1 and B3, and B2, in its lane.
    pub fn scroll_by(&self, at: FaceRef, dy: f64) {
        self.scroll_with(at, |top, _, scale| top + dy * scale);
    }

    pub fn scroll_to_fraction(&self, at: FaceRef, frac: f64) {
        self.scroll_with(at, |_, total, _| frac.clamp(0., 1.) * total);
    }

    /// The view's top put where `to` says, from where it is, how long
    /// the whole is, and how many of the document's units a point of
    /// the screen is (its zoom): kept within the whole.
    fn scroll_with(&self, at: FaceRef, to: impl FnOnce(f64, f64, f64) -> f64) {
        #[cfg(target_os = "macos")]
        {
            let Some(h) = self.hosts.get(&at) else { return };
            // SAFETY: plain AppKit geometry and scrolling, main thread
            unsafe {
                let doc: *mut Object = msg_send![h.view, documentView];
                if doc.is_null() {
                    return;
                }
                let scroll: *mut Object = msg_send![doc, enclosingScrollView];
                if scroll.is_null() {
                    return;
                }
                let clip: *mut Object = msg_send![scroll, contentView];
                let seen: R = msg_send![clip, bounds];
                let frame: R = msg_send![clip, frame];
                let whole: R = msg_send![doc, frame];
                let flipped: bool = msg_send![doc, isFlipped];
                let total = whole.size.y.max(1.);
                let scale = seen.size.y / frame.size.y.max(1.);
                let top = if flipped { seen.origin.y } else { total - seen.origin.y - seen.size.y };
                let top = to(top, total, scale).clamp(0., (total - seen.size.y).max(0.));
                let y = if flipped { top } else { total - top - seen.size.y };
                let _: () = msg_send![clip, scrollToPoint: P { x: seen.origin.x, y }];
                let _: () = msg_send![scroll, reflectScrolledClipView: clip];
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (at, to);
    }

    /// Where body `at`'s view is scrolled to, as the fractions of its
    /// whole the top and bottom of what shows are at (the lane's thumb).
    pub fn thumb(&self, at: FaceRef) -> (f32, f32) {
        #[cfg(target_os = "macos")]
        {
            let Some(h) = self.hosts.get(&at) else { return (0., 1.) };
            // SAFETY: plain AppKit geometry, main thread
            unsafe {
                let doc: *mut Object = msg_send![h.view, documentView];
                if doc.is_null() {
                    return (0., 1.);
                }
                let scroll: *mut Object = msg_send![doc, enclosingScrollView];
                if scroll.is_null() {
                    return (0., 1.);
                }
                let clip: *mut Object = msg_send![scroll, contentView];
                let seen: R = msg_send![clip, bounds];
                let whole: R = msg_send![doc, frame];
                let flipped: bool = msg_send![doc, isFlipped];
                let total = whole.size.y.max(1.);
                let top = if flipped { seen.origin.y } else { total - seen.origin.y - seen.size.y };
                (((top / total) as f32).clamp(0., 1.), (((top + seen.size.y) / total) as f32).clamp(0., 1.))
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = at;
            (0., 1.)
        }
    }

    /// The tables of contents read since this was last asked, each the
    /// outline of the body whose PDF it is: none, an empty one.
    pub fn take_outlines(&mut self) -> Vec<(FaceRef, Vec<apex_core::OutlineItem>)> {
        self.hosts.iter_mut().filter_map(|(at, h)| h.outline.take().map(|o| (*at, o))).collect()
    }

    /// Whether a PDF has been read with something for the session not
    /// yet taken (`take_outlines`): another frame to take it.
    pub fn news(&self) -> bool {
        self.hosts.values().any(|h| h.outline.is_some())
    }

    /// What is selected in body `at`'s PDF, and the page it starts on:
    /// for a mark (`Highlight`, `Note`), its words as one line.
    pub fn selected(&self, at: FaceRef) -> Option<(u32, String)> {
        #[cfg(target_os = "macos")]
        {
            let h = self.hosts.get(&at)?;
            // SAFETY: plain PDFKit queries, main thread
            unsafe {
                let sel: *mut Object = msg_send![h.view, currentSelection];
                let doc: *mut Object = msg_send![h.view, document];
                if sel.is_null() || doc.is_null() {
                    return None;
                }
                let pages: *mut Object = msg_send![sel, pages];
                let page: *mut Object = if pages.is_null() { std::ptr::null_mut() } else { msg_send![pages, firstObject] };
                if page.is_null() {
                    return None;
                }
                let i: usize = msg_send![doc, indexForPage: page];
                let words = one_line(&string_of(msg_send![sel, string])?);
                (!words.is_empty()).then_some((i as u32 + 1, words))
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = at;
            None
        }
    }

    /// Where body `at`'s view is, in pages: the page at its top (and
    /// how far into it), how many there are, how many show -- as its
    /// outline reckons it, every page taken as high as the rest.
    pub fn scroll(&self, at: FaceRef) -> Option<(f64, f64, f64)> {
        let h = self.hosts.get(&at).filter(|h| h.pages > 0)?;
        let (t0, t1) = self.thumb(at);
        let n = h.pages as f64;
        Some((f64::from(t0) * n, n, f64::from(t1 - t0) * n))
    }

    /// The keyboard back to gpui's view when a PDF's view took it (a
    /// press in it makes it the window's first responder): keys are
    /// apex's, the window under the pointer's, as everywhere else.
    pub fn release_keys(&self, window: &Window) {
        #[cfg(target_os = "macos")]
        {
            let Some(gpui) = gpui_view(window) else { return };
            // SAFETY: plain AppKit queries, main thread
            let theirs = unsafe {
                let win: *mut Object = msg_send![gpui, window];
                if win.is_null() {
                    return;
                }
                let first: *mut Object = msg_send![win, firstResponder];
                let is_view: bool = !first.is_null() && msg_send![first, isKindOfClass: class!(NSView)];
                is_view && self.hosts.values().any(|h| {
                    let under: bool = msg_send![first, isDescendantOf: h.view];
                    under
                })
            };
            if theirs {
                crate::web::focus_ui(window);
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = window;
    }

    /// The body whose PDF is under `point` (the window's).
    pub fn at_point(&self, point: gpui::Point<Pixels>) -> Option<FaceRef> {
        self.hosts.iter().find(|(_, h)| h.shown && h.bounds.is_some_and(|b| b.contains(&point))).map(|(at, _)| *at)
    }

    /// What is drawn over the views cut out of them: their clicks the
    /// overlay's, and the overlay seen through them (`web::Webs::set_holes`).
    pub fn set_holes(&mut self, holes: &[(Bounds<Pixels>, Pixels)]) {
        #[cfg(target_os = "macos")]
        for h in self.hosts.values_mut() {
            let Some(vb) = h.bounds.filter(|_| h.shown) else { continue };
            let within = |o: Bounds<Pixels>, margin: Pixels| {
                let x0 = (o.origin.x - margin).max(vb.origin.x);
                let y0 = (o.origin.y - margin).max(vb.origin.y);
                let x1 = (o.origin.x + o.size.width + margin).min(vb.origin.x + vb.size.width);
                let y1 = (o.origin.y + o.size.height + margin).min(vb.origin.y + vb.size.height);
                (x1 > x0 && y1 > y0).then(|| (f64::from(f32::from(x0 - vb.origin.x)), f64::from(f32::from(y0 - vb.origin.y)), f64::from(f32::from(x1 - x0)), f64::from(f32::from(y1 - y0))))
            };
            crate::web::hit::set(h.view, holes.iter().filter_map(|&(o, _)| within(o, gpui::px(0.))).map(|(x, y, w, hh)| [x, y, w, hh]).collect());
            let local: Vec<_> = holes.iter().filter_map(|&(o, m)| within(o, m)).collect();
            if local == h.holes {
                continue;
            }
            h.holes = local.clone();
            crate::web::mask(h.view, &local);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = holes;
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
/// writes them). None for bytes that are no PDF PDFKit reads.
pub fn marks(bytes: &[u8]) -> Option<Vec<Mark>> {
    #[cfg(target_os = "macos")]
    // SAFETY: a document of its own, made and released here
    unsafe {
        let data: *mut Object = msg_send![class!(NSData), dataWithBytes: bytes.as_ptr() length: bytes.len()];
        let d: *mut Object = msg_send![class!(PDFDocument), alloc];
        let d: *mut Object = msg_send![d, initWithData: data];
        if d.is_null() {
            return None;
        }
        let out = strip(d, false);
        let _: () = msg_send![d, release];
        Some(out)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = bytes;
        None
    }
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
/// what is put. One reading and one writing of it, however many.
pub fn with_made(bytes: &[u8], made: &[apex_core::buffer::Made]) -> Option<Vec<u8>> {
    #[cfg(target_os = "macos")]
    // SAFETY: a document of its own, made and released here; PDFKit on
    // the main thread
    unsafe {
        use apex_core::buffer::Made;
        let data: *mut Object = msg_send![class!(NSData), dataWithBytes: bytes.as_ptr() length: bytes.len()];
        let d: *mut Object = msg_send![class!(PDFDocument), alloc];
        let d: *mut Object = msg_send![d, initWithData: data];
        if d.is_null() {
            return None;
        }
        for m in made {
            match m {
                Made::Add(mark) => {
                    draw(d, std::slice::from_ref(mark));
                }
                Made::Set(marks) => {
                    strip(d, true);
                    draw(d, marks);
                }
            }
        }
        let out: *mut Object = msg_send![d, dataRepresentation];
        let r = (!out.is_null()).then(|| {
            let n: usize = msg_send![out, length];
            let p: *const u8 = msg_send![out, bytes];
            std::slice::from_raw_parts(p, n).to_vec()
        });
        let _: () = msg_send![d, release];
        r
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (bytes, made);
        None
    }
}

#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Clone, Copy)]
struct NsRange {
    location: usize,
    length: usize,
}

/// The highlights and notes on document `d`, as marks, and taken off
/// it when `take`: a highlight's words those under it, line by line
/// (its quadrilaterals, else its bounds); a note's what it says.
#[cfg(target_os = "macos")]
unsafe fn strip(d: *mut Object, take: bool) -> Vec<Mark> {
    let mut out = Vec::new();
    let n: usize = msg_send![d, pageCount];
    for i in 0..n {
        let page: *mut Object = msg_send![d, pageAtIndex: i];
        if page.is_null() {
            continue;
        }
        let all: *mut Object = msg_send![page, annotations];
        let count: usize = if all.is_null() { 0 } else { msg_send![all, count] };
        let mut gone = Vec::new();
        for j in 0..count {
            let a: *mut Object = msg_send![all, objectAtIndex: j];
            let ty = string_of(msg_send![a, type]).unwrap_or_default();
            let note = string_of(msg_send![a, contents]).unwrap_or_default().trim().to_string();
            match ty.as_str() {
                "Highlight" => {
                    let b: R = msg_send![a, bounds];
                    let quads: *mut Object = msg_send![a, quadrilateralPoints];
                    let qn: usize = if quads.is_null() { 0 } else { msg_send![quads, count] };
                    let mut rects = Vec::new();
                    for k in (0..qn / 4 * 4).step_by(4) {
                        let ps: Vec<P> = (k..k + 4)
                            .map(|q| {
                                let v: *mut Object = msg_send![quads, objectAtIndex: q];
                                let p: P = msg_send![v, pointValue];
                                P { x: p.x + b.origin.x, y: p.y + b.origin.y }
                            })
                            .collect();
                        let (x0, x1) = ps.iter().fold((f64::MAX, f64::MIN), |(a, z), p| (a.min(p.x), z.max(p.x)));
                        let (y0, y1) = ps.iter().fold((f64::MAX, f64::MIN), |(a, z), p| (a.min(p.y), z.max(p.y)));
                        rects.push(R { origin: P { x: x0, y: y0 }, size: P { x: x1 - x0, y: y1 - y0 } });
                    }
                    if rects.is_empty() {
                        rects.push(b);
                    }
                    let words: Vec<String> = rects
                        .iter()
                        .filter_map(|r| {
                            let sel: *mut Object = msg_send![page, selectionForRect: *r];
                            if sel.is_null() { None } else { string_of(msg_send![sel, string]) }
                        })
                        .collect();
                    out.push(Mark { page: i as u32 + 1, quote: one_line(&words.join(" ")), note });
                    gone.push(a);
                }
                "Text" => {
                    out.push(Mark { page: i as u32 + 1, quote: String::new(), note });
                    gone.push(a);
                }
                _ => {}
            }
        }
        for a in gone.into_iter().filter(|_| take) {
            let _: () = msg_send![page, removeAnnotation: a];
        }
    }
    out
}

/// `marks` drawn on document `d`: each one's words highlighted where
/// they are first found on its page, its note said on the highlight;
/// a note with no words (or words not found), a note at the page's top
/// left. The annotations added, each with its page.
#[cfg(target_os = "macos")]
unsafe fn draw(d: *mut Object, marks: &[Mark]) -> Vec<(*mut Object, *mut Object)> {
    let mut added = Vec::new();
    let count: usize = msg_send![d, pageCount];
    let nil: *mut Object = std::ptr::null_mut();
    for m in marks {
        if m.page == 0 || m.page as usize > count {
            continue;
        }
        let page: *mut Object = msg_send![d, pageAtIndex: m.page as usize - 1];
        if page.is_null() {
            continue;
        }
        let lines = if m.quote.is_empty() { Vec::new() } else { found(page, &m.quote) };
        if !lines.is_empty() {
            let x0 = lines.iter().map(|r| r.origin.x).fold(f64::MAX, f64::min);
            let y0 = lines.iter().map(|r| r.origin.y).fold(f64::MAX, f64::min);
            let x1 = lines.iter().map(|r| r.origin.x + r.size.x).fold(f64::MIN, f64::max);
            let y1 = lines.iter().map(|r| r.origin.y + r.size.y).fold(f64::MIN, f64::max);
            let whole = R { origin: P { x: x0, y: y0 }, size: P { x: x1 - x0, y: y1 - y0 } };
            let a: *mut Object = msg_send![class!(PDFAnnotation), alloc];
            let a: *mut Object = msg_send![a, initWithBounds: whole forType: ns("Highlight") withProperties: nil];
            if a.is_null() {
                continue;
            }
            // each line's quadrilateral, from the whole's origin: its top
            // left, top right, bottom left, bottom right
            let quads: *mut Object = msg_send![class!(NSMutableArray), array];
            for r in &lines {
                let (l, b, rr, t) = (r.origin.x - x0, r.origin.y - y0, r.origin.x + r.size.x - x0, r.origin.y + r.size.y - y0);
                for p in [P { x: l, y: t }, P { x: rr, y: t }, P { x: l, y: b }, P { x: rr, y: b }] {
                    let v: *mut Object = msg_send![class!(NSValue), valueWithPoint: p];
                    let _: () = msg_send![quads, addObject: v];
                }
            }
            let _: () = msg_send![a, setQuadrilateralPoints: quads];
            let _: () = msg_send![a, setColor: highlight()];
            if !m.note.is_empty() {
                let _: () = msg_send![a, setContents: ns(&m.note)];
            }
            let _: () = msg_send![page, addAnnotation: a];
            added.push((page, a));
            let _: () = msg_send![a, release];
            continue;
        }
        // a note on the page, at its top left; words not found go with it
        let said = match (m.quote.is_empty(), m.note.is_empty()) {
            (true, _) => m.note.clone(),
            (false, true) => m.quote.clone(),
            (false, false) => format!("{}\n{}", m.quote, m.note),
        };
        if said.is_empty() {
            continue;
        }
        let pb: R = msg_send![page, boundsForBox: 0i64];
        let at = R { origin: P { x: pb.origin.x + 12., y: pb.origin.y + pb.size.y - 32. }, size: P { x: 20., y: 20. } };
        let a: *mut Object = msg_send![class!(PDFAnnotation), alloc];
        let a: *mut Object = msg_send![a, initWithBounds: at forType: ns("Text") withProperties: nil];
        if a.is_null() {
            continue;
        }
        let _: () = msg_send![a, setContents: ns(&said)];
        let _: () = msg_send![a, setColor: highlight()];
        let _: () = msg_send![page, addAnnotation: a];
        added.push((page, a));
        let _: () = msg_send![a, release];
    }
    added
}

/// Where `quote` first is on `page`, line by line (page space): its
/// words matched as one line each, whatever breaks the page's text has
/// between them.
#[cfg(target_os = "macos")]
unsafe fn found(page: *mut Object, quote: &str) -> Vec<R> {
    let Some(text) = string_of(msg_send![page, string]) else { return Vec::new() };
    let Some((at, len)) = locate(&text, quote) else { return Vec::new() };
    let sel: *mut Object = msg_send![page, selectionForRange: NsRange { location: at, length: len }];
    if sel.is_null() {
        return Vec::new();
    }
    let lines: *mut Object = msg_send![sel, selectionsByLine];
    let n: usize = if lines.is_null() { 0 } else { msg_send![lines, count] };
    (0..n)
        .filter_map(|i| {
            let l: *mut Object = msg_send![lines, objectAtIndex: i];
            let r: R = msg_send![l, boundsForPage: page];
            (r.size.x > 0. && r.size.y > 0.).then_some(r)
        })
        .collect()
}

/// Where `quote` is in `text`, in UTF-16 units (an NSRange's): its
/// start and length, each run of blanks in either one space.
pub fn locate(text: &str, quote: &str) -> Option<(usize, usize)> {
    let quote = one_line(quote);
    if quote.is_empty() {
        return None;
    }
    // the text as one line, each of its chars with where it was
    let mut flat = String::new();
    let mut at: Vec<(usize, usize)> = Vec::new();
    let mut u = 0;
    let mut blank = true;
    for c in text.chars() {
        let n = c.len_utf16();
        if c.is_whitespace() {
            if !blank {
                flat.push(' ');
                at.push((u, n));
                blank = true;
            }
        } else {
            flat.push(c);
            at.push((u, n));
            blank = false;
        }
        u += n;
    }
    let byte = flat.find(&quote)?;
    let first = flat[..byte].chars().count();
    let last = first + quote.chars().count() - 1;
    let (start, _) = at[first];
    let (end, n) = at[last];
    Some((start, end + n - start))
}

/// The colour a mark is drawn in: a pale yellow, seen by its lightness
/// over the page whatever one's eyes make of its hue.
#[cfg(target_os = "macos")]
fn highlight() -> *mut Object {
    // SAFETY: a plain NSColor, autoreleased
    unsafe { msg_send![class!(NSColor), colorWithSRGBRed: 1.0f64 green: 0.88f64 blue: 0.35f64 alpha: 0.55f64] }
}

/// The text of the PDF `bytes` are, as PDFKit reads it: each page's,
/// with a form feed between pages (acme's page break). None for bytes
/// that are no PDF it can read.
pub fn text(bytes: &[u8]) -> Option<String> {
    #[cfg(target_os = "macos")]
    // SAFETY: a document of its own, made and released here; PDFKit
    // queries on the main thread
    unsafe {
        let data: *mut Object = msg_send![class!(NSData), dataWithBytes: bytes.as_ptr() length: bytes.len()];
        let d: *mut Object = msg_send![class!(PDFDocument), alloc];
        let d: *mut Object = msg_send![d, initWithData: data];
        if d.is_null() {
            return None;
        }
        let n: usize = msg_send![d, pageCount];
        let mut pages = Vec::with_capacity(n);
        for i in 0..n {
            let page: *mut Object = msg_send![d, pageAtIndex: i];
            let t = if page.is_null() { None } else { string_of(msg_send![page, string]) };
            pages.push(t.unwrap_or_default().replace('\r', "\n").trim_end().to_string());
        }
        let _: () = msg_send![d, release];
        Some(pages.join("\n\u{c}\n") + "\n")
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = bytes;
        None
    }
}

/// Document `d`'s table of contents as an outline: each entry at the
/// page it goes to (from 1), as deep as it is (from 1), with its title
/// for its id (`names::slugs`: `@introduction`, the second of a title
/// `@results-1`). An entry that goes nowhere in it (a link out) is left
/// out, and what is under it with it.
#[cfg(target_os = "macos")]
fn contents(d: *mut Object) -> Vec<apex_core::OutlineItem> {
    // SAFETY: plain PDFKit queries on a live document, main thread
    unsafe fn walk(d: *mut Object, node: *mut Object, level: u8, out: &mut Vec<(u8, String, usize)>) {
        let n: usize = msg_send![node, numberOfChildren];
        for i in 0..n {
            let c: *mut Object = msg_send![node, childAtIndex: i];
            if c.is_null() {
                continue;
            }
            let mut dest: *mut Object = msg_send![c, destination];
            if dest.is_null() {
                let action: *mut Object = msg_send![c, action];
                let goto: bool = !action.is_null() && msg_send![action, isKindOfClass: class!(PDFActionGoTo)];
                if goto {
                    dest = msg_send![action, destination];
                }
            }
            let page: *mut Object = if dest.is_null() { std::ptr::null_mut() } else { msg_send![dest, page] };
            if page.is_null() {
                continue;
            }
            let at: usize = msg_send![d, indexForPage: page];
            let title = string_of(msg_send![c, label]).unwrap_or_default();
            let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
            out.push((level, title, at + 1));
            walk(d, c, level.saturating_add(1), out);
        }
    }
    let mut out = Vec::new();
    // SAFETY: as above
    unsafe {
        let root: *mut Object = msg_send![d, outlineRoot];
        if root.is_null() {
            return Vec::new();
        }
        walk(d, root, 1, &mut out);
    }
    let ids = apex_core::names::slugs(out.iter().map(|(_, t, _)| (None, t.as_str())));
    out.into_iter()
        .zip(ids)
        .map(|((level, title, at), id)| apex_core::OutlineItem { level: level.clamp(1, 4), title, at, id: Some(id).filter(|id| apex_core::names::is_section_id(id)), ..Default::default() })
        .collect()
}

/// The page the view shows the top of, 1-based.
#[cfg(target_os = "macos")]
fn current_page(view: *mut Object) -> Option<u32> {
    // SAFETY: plain PDFKit queries, main thread
    unsafe {
        let doc: *mut Object = msg_send![view, document];
        let page: *mut Object = msg_send![view, currentPage];
        if doc.is_null() || page.is_null() {
            return None;
        }
        let i: usize = msg_send![doc, indexForPage: page];
        Some(i as u32 + 1)
    }
}

/// The view at page `n` (1-based; the last, past the end).
#[cfg(target_os = "macos")]
fn go_to_page(view: *mut Object, n: u32) {
    // SAFETY: plain PDFKit calls, main thread
    unsafe {
        let doc: *mut Object = msg_send![view, document];
        if doc.is_null() {
            return;
        }
        let count: usize = msg_send![doc, pageCount];
        if count == 0 {
            return;
        }
        let i = (n.max(1) as usize - 1).min(count - 1);
        let page: *mut Object = msg_send![doc, pageAtIndex: i];
        if !page.is_null() {
            let _: () = msg_send![view, goToPage: page];
        }
    }
}

/// An NSColor of `rgb` (0xRRGGBB).
#[cfg(target_os = "macos")]
fn color(rgb: u32) -> *mut Object {
    let c = |s: u32| f64::from((rgb >> s) & 0xff) / 255.;
    // SAFETY: a plain NSColor, autoreleased
    unsafe { msg_send![class!(NSColor), colorWithSRGBRed: c(16) green: c(8) blue: c(0) alpha: 1.0f64] }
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
    fn words_are_found_however_the_page_breaks_them_in_utf16() {
        let page = "Theorem 3. Every\nbounded sequence has\r\na convergent subsequence.";
        assert_eq!(locate(page, "Every bounded"), Some((11, 13)));
        assert_eq!(locate(page, "has a  convergent"), Some((34, 17)));
        assert_eq!(locate(page, "nowhere"), None);
        // (a character of two UTF-16 units before them moves them by two)
        assert_eq!(locate("𝔸 x y", "x y"), Some((3, 3)));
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
    #[cfg(target_os = "macos")]
    #[test]
    fn a_pdf_marked_here_and_on_disk_is_merged_with_both_marks() {
        use apex_core::buffer::Made;
        let base = one_page("the quick brown fox jumps over the lazy dog");
        let Some(m0) = marks(&base) else { return eprintln!("PDFKit did not read it here") };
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
    #[cfg(target_os = "macos")]
    #[test]
    fn changes_made_on_a_pdf_are_made_on_its_bytes_in_their_turn() {
        use apex_core::buffer::Made;
        let base = one_page("the quick brown fox jumps over the lazy dog");
        if marks(&base).is_none() {
            return eprintln!("PDFKit did not read it here");
        }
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
