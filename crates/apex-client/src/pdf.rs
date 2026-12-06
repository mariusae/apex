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
