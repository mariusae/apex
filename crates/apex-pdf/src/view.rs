//! A document shown with gpui: its pages one under another, scrolled
//! and zoomed. `PdfView` is the state of one showing -- where it is
//! scrolled to, how big, the bitmaps it has -- and `paint` draws it
//! where it is told; whoever owns it gives it the wheel and the keys
//! (`scroll_by`, `zoom_by`, `go_to`). It is no element and no entity
//! of gpui's, so that it sits in whatever draws round it.
//!
//! Nothing is drawn on the thread that paints. `paint` puts on the
//! screen what bitmaps it has and tells the pool what it lacks; a page
//! with none yet is paper, then a small bitmap of it stretched (drawn
//! in a millisecond or two), then the sharp one. Pages ahead of the
//! scroll are drawn before they come into view. After a zoom the old
//! bitmaps stand, stretched, until the new ones land.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{fill, point, px, size, App, Bounds, ContentMask, Corners, Pixels, RenderImage, Window};

use crate::pool::{Client, Done, Key, Pool};
use crate::raster::{Part, Raster};
use crate::Document;

/// The room between pages and round them, in points.
const GAP: f32 = 8.;
/// How wide a page's stand-in is drawn, in pixels.
const SMALL: f32 = 360.;
/// The most pixels a page is drawn whole at; past it (zoomed far in),
/// only the part in view and some round it.
const WHOLE: u64 = 24 << 20;
/// What a part is snapped out to, so a scroll within it asks nothing new.
const GRID: u32 = 512;

/// How big the pages are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zoom {
    /// The widest page as wide as the view.
    Width,
    /// So many pixels (the window's, not the screen's) to the point.
    By(f32),
}

struct Tile {
    image: Arc<RenderImage>,
    /// Of the page as it was before the document changed (`carry`):
    /// shown until it is drawn as it is.
    old: bool,
    /// Device pixels to the point, as it was drawn.
    scale: f32,
    /// The part of the page it is, in pixels at that scale.
    part: Part,
}

/// A place in a document's text: a page (from 0) and a place between
/// its characters (`PageText`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub page: usize,
    pub at: usize,
}

/// What the view has been doing: for whoever wants to say how fast it is.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    /// Bitmaps taken in.
    pub drawn: u64,
    /// The last one's drawing, and how long from asking to having it.
    pub took: Duration,
    pub waited: Duration,
    /// The longest wait for a sharp page yet.
    pub worst: Duration,
    /// Bytes of bitmap held.
    pub held: usize,
}

pub struct PdfView {
    doc: Arc<Document>,
    client: Client,
    inbox: Arc<Mutex<Vec<Done>>>,
    /// Each page's top, in points down the whole.
    tops: Vec<f32>,
    /// The widest page, and the whole's height, in points.
    wide: f32,
    high: f32,
    pub zoom: Zoom,
    /// Where the view's top left is on the whole, in points.
    top: f32,
    left: f32,
    /// Which way it last went: what is ahead is drawn first.
    down: bool,
    sharp: HashMap<usize, Tile>,
    small: HashMap<usize, Tile>,
    /// Images let go, their textures still to be (`paint` does).
    dropped: Vec<Arc<RenderImage>>,
    /// The view's size and pixels to the point when last painted, and
    /// where it was.
    seen: Option<(gpui::Size<Pixels>, f32)>,
    origin: gpui::Point<Pixels>,
    /// What is selected: where it was begun and where it has got to.
    sel: Option<(Place, Place)>,
    /// A press that took a word or a line: what it took, which a drag
    /// after it grows from.
    held: Option<(Place, Place)>,
    /// The selection's colour (0xRRGGBB): what white paper under it
    /// is to look (`wash`).
    pub selection: u32,
    pub stats: Stats,
    /// The paper's colour, and the ground's between pages (0xRRGGBB).
    pub paper: u32,
    pub ground: u32,
}

impl PdfView {
    /// `doc` shown from its top, drawn by `pool`; `wake` is called (on
    /// some thread) when there is something new to paint.
    pub fn new(doc: Arc<Document>, pool: &Pool, wake: impl Fn() + Send + Sync + 'static) -> PdfView {
        let inbox: Arc<Mutex<Vec<Done>>> = Default::default();
        let to = inbox.clone();
        let client = pool.client(doc.clone(), move |d| {
            to.lock().unwrap().push(d);
            wake();
        });
        let mut tops = Vec::with_capacity(doc.pages());
        let (mut y, mut wide) = (GAP, 0f32);
        for i in 0..doc.pages() {
            tops.push(y);
            let (w, h) = doc.size(i);
            y += h + GAP;
            wide = wide.max(w);
        }
        PdfView { doc, client, inbox, tops, wide: wide + GAP * 2., high: y, zoom: Zoom::Width, top: 0., left: 0., down: true, sharp: HashMap::new(), small: HashMap::new(), dropped: Vec::new(), seen: None, origin: gpui::Point::default(), sel: None, held: None, selection: 0x3A7BD5, stats: Stats::default(), paper: 0xFFFFFF, ground: 0xE9E9E9 }
    }

    /// Where `was` was, this is: its place in the document, its zoom
    /// and its size -- for a view of the same document changed (a mark
    /// put on it, the file written anew), which is to stand where the
    /// old one did: as far down the same page, whatever came after it or
    /// went. The pages `was` had drawn are shown until this has drawn
    /// them, so nothing blinks; what was selected still is, where the
    /// words are the same.
    pub fn carry(&mut self, was: &mut PdfView) {
        (self.zoom, self.left, self.down, self.seen, self.origin) = (was.zoom, was.left, was.down, was.seen, was.origin);
        let page = was.page().0;
        // (how far from the page's top, in points: the gap above it too)
        let into = was.top - was.tops[page];
        self.top = match self.tops.get(page) {
            Some(top) if was.doc.size(page).1 == self.doc.size(page).1 => top + into,
            Some(top) => top + into / was.doc.size(page).1 * self.doc.size(page).1,
            // (fewer pages than it was down: their end)
            None => self.high,
        };
        self.clamp();
        for (from, to) in [(&mut was.sharp, &mut self.sharp), (&mut was.small, &mut self.small)] {
            for (page, tile) in from.drain() {
                // (a page of another shape is not this one's)
                if page < self.doc.pages() && self.doc.size(page) == was.doc.size(page) {
                    to.insert(page, Tile { old: true, ..tile });
                } else {
                    was.dropped.push(tile.image);
                }
            }
        }
        let same = |a: &Place, b: &Place| b.page < self.doc.pages() && (a.page..=b.page).all(|p| self.doc.text(p).chars == was.doc.text(p).chars);
        if was.sel.is_some_and(|(a, b)| same(&a.min(b), &a.max(b))) {
            (self.sel, self.held) = (was.sel, was.held);
        }
    }

    pub fn document(&self) -> &Arc<Document> {
        &self.doc
    }

    /// Pixels to the point in a view `wide` across.
    fn scale_in(&self, wide: Pixels) -> f32 {
        match self.zoom {
            Zoom::Width => (f32::from(wide) / self.wide).max(0.05),
            Zoom::By(s) => s,
        }
    }

    fn scale(&self) -> f32 {
        self.seen.map_or(1., |(_, s)| s)
    }

    fn clamp(&mut self) {
        let (vw, vh) = self.seen.map_or((0., 0.), |(sz, s)| (f32::from(sz.width) / s, f32::from(sz.height) / s));
        self.top = self.top.clamp(0., (self.high - vh).max(0.));
        self.left = self.left.clamp(0., (self.wide - vw).max(0.));
    }

    /// Scrolled by so many of the window's pixels.
    pub fn scroll_by(&mut self, dx: f32, dy: f32) {
        let s = self.scale();
        if dy != 0. {
            self.down = dy > 0.;
        }
        self.top += dy / s;
        self.left += dx / s;
        self.clamp();
    }

    /// The page at the view's top (from 0), and how far down it the
    /// view's top is, 0 to 1.
    pub fn page(&self) -> (usize, f32) {
        let i = self.tops.partition_point(|t| *t <= self.top + GAP).saturating_sub(1);
        (i, ((self.top - self.tops[i]) / self.doc.size(i).1).clamp(0., 1.))
    }

    /// Page `page`'s top to the view's.
    pub fn go_to(&mut self, page: usize) {
        let page = page.min(self.tops.len() - 1);
        let to = self.tops[page] - GAP;
        self.down = to >= self.top;
        self.top = to;
        self.clamp();
    }

    /// The part of the whole in view: where it starts and ends, 0 to 1.
    pub fn thumb(&self) -> (f32, f32) {
        let vh = self.seen.map_or(0., |(sz, s)| f32::from(sz.height) / s);
        ((self.top / self.high).clamp(0., 1.), ((self.top + vh) / self.high).clamp(0., 1.))
    }

    /// The view's top to `frac` of the way down the whole.
    pub fn scroll_to_fraction(&mut self, frac: f32) {
        let to = self.high * frac.clamp(0., 1.);
        self.down = to >= self.top;
        self.top = to;
        self.clamp();
    }

    /// How high the view is, in the window's pixels.
    pub fn high(&self) -> f32 {
        self.seen.map_or(0., |(sz, _)| f32::from(sz.height))
    }

    /// A step bigger (`by` > 0) or smaller, or the width again (0); what
    /// is `at` (in the view, from its top left) stays where it is.
    pub fn zoom_by(&mut self, by: i8, at: Option<gpui::Point<Pixels>>) {
        let Some((sz, s)) = self.seen else { return };
        let at = at.unwrap_or(point(sz.width / 2., px(0.)));
        let (ax, ay) = (f32::from(at.x), f32::from(at.y));
        let fit = f32::from(sz.width) / self.wide;
        let next = match by {
            0 => fit,
            b if b > 0 => (s * 1.25).min(fit * 16.),
            _ => (s / 1.25).max(fit / 8.),
        };
        // (near enough the width is the width: it follows the view again)
        self.zoom = if (next / fit - 1.).abs() < 0.02 { Zoom::Width } else { Zoom::By(next) };
        let next = if self.zoom == Zoom::Width { fit } else { next };
        self.top += ay / s - ay / next;
        self.left += ax / s - ax / next;
        self.seen = Some((sz, next));
        self.clamp();
    }

    /// Where page `i`'s top left is in the window, when the view is at
    /// `origin`, `wide` across, at `s` pixels to the point on a screen
    /// of `sf` to the pixel: on a whole pixel of the screen's.
    fn page_at(&self, i: usize, origin: gpui::Point<Pixels>, wide: Pixels, s: f32, sf: f32) -> (f32, f32) {
        let vw = f32::from(wide) / s;
        let x0 = f32::from(origin.x) + if self.wide <= vw { (vw - self.wide) / 2. * s } else { -self.left * s };
        let snap = |v: f32| (v * sf).round() / sf;
        (snap(x0 + (self.wide - self.doc.size(i).0) / 2. * s), snap(f32::from(origin.y) + (self.tops[i] - self.top) * s))
    }

    /// The page under `p` (the window's), or nearest it up or down, and
    /// `p` in that page's points.
    fn on_page(&self, p: gpui::Point<Pixels>) -> Option<(usize, f32, f32)> {
        let (sz, s) = self.seen?;
        let y = self.top + f32::from(p.y - self.origin.y) / s;
        let i = self.tops.partition_point(|t| *t <= y).saturating_sub(1);
        // (in the gap under a page, nearer the next: the next)
        let i = if i + 1 < self.tops.len() && y > self.tops[i] + self.doc.size(i).1 + GAP / 2. { i + 1 } else { i };
        let (ox, oy) = self.page_at(i, self.origin, sz.width, s, 1.);
        Some((i, (f32::from(p.x) - ox) / s, (f32::from(p.y) - oy) / s))
    }

    /// The place in the text nearest `p` (the window's). None where the
    /// page there has no text.
    pub fn place_at(&self, p: gpui::Point<Pixels>) -> Option<Place> {
        let (page, x, y) = self.on_page(p)?;
        Some(Place { page, at: self.doc.text(page).at(x, y)? })
    }

    /// Is `p` on a page's text: within a character's box (and a little
    /// round it)? Where the pointer is an I-beam, and a press selects.
    pub fn on_text(&self, p: gpui::Point<Pixels>) -> bool {
        let Some((page, x, y)) = self.on_page(p) else { return false };
        let t = self.doc.text(page);
        t.at(x, y).is_some_and(|i| {
            let line = t.line(i);
            t.rects(line).iter().any(|b| x >= b[0] - 4. && x <= b[2] + 4. && y >= b[1] - 2. && y <= b[3] + 2.)
        })
    }

    /// Where the link under `p` (the window's) goes, if one is there.
    pub fn link_at(&self, p: gpui::Point<Pixels>) -> Option<crate::links::To> {
        let (page, x, y) = self.on_page(p)?;
        self.doc.link_at(page, x, y)
    }

    /// Page `page` to the view's top, `y` points down it (its top, with
    /// none): where a link or an entry of the contents goes.
    pub fn go_to_place(&mut self, page: usize, y: Option<f32>) {
        self.go_to(page);
        if let Some(y) = y.filter(|y| *y > GAP) {
            // (a little above it, so that it is not at the very edge)
            self.top = self.tops[page.min(self.tops.len() - 1)] + y - GAP * 2.;
            self.clamp();
        }
    }

    /// A press at `p`, the `clicks`th there: a selection begun -- at
    /// the place, or (the second) with the word there, or (the third)
    /// the line.
    pub fn press(&mut self, p: gpui::Point<Pixels>, clicks: usize) {
        self.held = None;
        let Some(at) = self.place_at(p) else {
            self.sel = None;
            return;
        };
        let t = self.doc.text(at.page);
        let r = match clicks {
            0 | 1 => at.at..at.at,
            2 => t.word(at.at),
            _ => t.line(at.at),
        };
        let ends = (Place { page: at.page, at: r.start }, Place { page: at.page, at: r.end });
        self.sel = Some(ends);
        if clicks > 1 {
            self.held = Some(ends);
        }
    }

    /// The pointer dragged to `p` with the button down: the selection
    /// to there (by whole words, or lines, after a press that took one).
    pub fn drag(&mut self, p: gpui::Point<Pixels>) {
        let (Some(to), Some((anchor, _))) = (self.place_at(p), self.sel) else { return };
        self.sel = Some(match self.held {
            None => (anchor, to),
            Some((a, b)) => {
                let lines = {
                    let t = self.doc.text(a.page);
                    let l = t.line(a.at);
                    l.start == a.at && l.end == b.at && t.word(a.at) != l
                };
                let t = self.doc.text(to.page);
                let unit = if lines { t.line(to.at) } else { t.word(to.at) };
                if to < a {
                    (b, Place { page: to.page, at: unit.start })
                } else if to > b {
                    (a, Place { page: to.page, at: unit.end })
                } else {
                    (a, b)
                }
            }
        });
    }

    /// The selection's ends, the earlier first; None when nothing is
    /// selected (a place alone is nothing).
    pub fn selected(&self) -> Option<(Place, Place)> {
        let (a, b) = self.sel?;
        (a != b).then(|| (a.min(b), a.max(b)))
    }

    /// Where what is selected is drawn, a box a line of it, in the
    /// window (on a screen of `sf` pixels to the point): the lines in
    /// view, as last painted.
    pub fn selection_rows(&self, sf: f32) -> Vec<Bounds<Pixels>> {
        let (Some((a, b)), Some((sz, s))) = (self.selected(), self.seen) else { return Vec::new() };
        let visible = self.between(self.top, self.top + f32::from(sz.height) / s);
        let mut out = Vec::new();
        for i in visible.start.max(a.page)..visible.end.min(b.page + 1) {
            let t = self.doc.text(i);
            let (ox, oy) = self.page_at(i, self.origin, sz.width, s, sf);
            let from = if i == a.page { a.at } else { 0 };
            let to = if i == b.page { b.at } else { t.chars.len() };
            out.extend(t.rects(from..to).iter().map(|r| Bounds::from_corners(point(px(ox + r[0] * s), px(oy + r[1] * s)), point(px(ox + r[2] * s), px(oy + r[3] * s)))));
        }
        out
    }

    pub fn clear_selection(&mut self) {
        self.sel = None;
        self.held = None;
    }

    /// Characters `from` to `to` selected, and brought into view if
    /// they are not in it.
    pub fn select(&mut self, from: Place, to: Place) {
        self.sel = Some((from, to));
        self.held = None;
        self.reveal(from.min(to));
    }

    /// The text selected: each page's part, a line's end between pages.
    pub fn selection_text(&self) -> Option<String> {
        let (a, b) = self.selected()?;
        let mut out = String::new();
        for page in a.page..=b.page {
            let t = self.doc.text(page);
            let from = if page == a.page { a.at } else { 0 };
            let to = if page == b.page { b.at } else { t.chars.len() };
            out.push_str(&t.text(from..to));
            if page < b.page && !out.ends_with('\n') {
                out.push('\n');
            }
        }
        (!out.is_empty()).then_some(out)
    }

    /// What is at `p` to act on: the selection when `p` is in it, else
    /// the word there.
    pub fn word_at(&self, p: gpui::Point<Pixels>) -> Option<String> {
        let at = self.place_at(p)?;
        if let Some((a, b)) = self.selected() {
            if a <= at && at <= b {
                return self.selection_text();
            }
        }
        let t = self.doc.text(at.page);
        let w = t.word(at.at);
        (!w.is_empty()).then(|| t.text(w))
    }

    /// Place `at` into view, a third of the way down it, if it is not.
    fn reveal(&mut self, at: Place) {
        let Some((sz, s)) = self.seen else { return };
        let t = self.doc.text(at.page);
        let Some(b) = t.boxes.get(at.at.min(t.boxes.len().saturating_sub(1))) else { return };
        let (y0, y1) = (self.tops[at.page] + b[1], self.tops[at.page] + b[3]);
        let vh = f32::from(sz.height) / s;
        if y0 < self.top || y1 > self.top + vh {
            self.down = y0 >= self.top;
            self.top = y0 - vh / 3.;
            self.clamp();
        }
    }

    /// `what` looked for from the selection on (`back`: before it), or
    /// from the view's top with nothing selected, round the document's
    /// end: selected and shown where it is. False where it is nowhere.
    pub fn find(&mut self, what: &str, back: bool) -> bool {
        let from = match self.selected() {
            Some((a, b)) => {
                if back {
                    (a.page, a.at)
                } else {
                    (b.page, b.at)
                }
            }
            None => (self.page().0, 0),
        };
        self.find_from(what, from, back)
    }

    /// `what` as it is being typed: looked for from where the selection
    /// begins (so a longer word that still matches stays where it is),
    /// or from the view's top. Nothing typed: nothing selected.
    pub fn find_typed(&mut self, what: &str) -> bool {
        if what.trim().is_empty() {
            self.clear_selection();
            return true;
        }
        let from = self.selected().map_or((self.page().0, 0), |(a, _)| (a.page, a.at));
        self.find_from(what, from, false)
    }

    fn find_from(&mut self, what: &str, from: (usize, usize), back: bool) -> bool {
        match self.doc.find(what, from, back) {
            Some((page, r)) => {
                self.select(Place { page, at: r.start }, Place { page, at: r.end });
                true
            }
            None => false,
        }
    }

    /// The pages any of which is between `y0` and `y1` points down.
    fn between(&self, y0: f32, y1: f32) -> std::ops::Range<usize> {
        let a = self.tops.partition_point(|t| *t <= y0).saturating_sub(1);
        let b = self.tops.partition_point(|t| *t < y1).max(a + 1);
        a..b.min(self.tops.len())
    }

    fn take(&mut self, cx: &mut App, window: &mut Window, device: f32, near: &std::ops::Range<usize>) {
        let done = std::mem::take(&mut *self.inbox.lock().unwrap());
        for d in done {
            self.stats.drawn += 1;
            self.stats.took = d.took;
            self.stats.waited = d.waited;
            let page = d.key.page;
            let small = d.key.quick;
            if !small {
                self.stats.worst = self.stats.worst.max(d.waited);
            }
            // (one for a page since scrolled far from is not kept)
            if !small && !near.contains(&page) {
                continue;
            }
            let (w, h) = (d.bitmap.width, d.bitmap.height);
            let Some(buf) = image::RgbaImage::from_raw(w, h, d.bitmap.data) else { continue };
            let tile = Tile { image: Arc::new(RenderImage::new(vec![image::Frame::new(buf)])), old: false, scale: d.key.scale, part: d.key.part.unwrap_or([0, 0, w, h]) };
            let into = if small { &mut self.small } else { &mut self.sharp };
            // (one at an older scale does not take the place of one at this)
            if !small && into.get(&page).is_some_and(|t| !t.old && t.scale == device && d.key.scale != device) {
                continue;
            }
            if let Some(old) = into.insert(page, tile) {
                self.dropped.push(old.image);
            }
        }
        for image in self.dropped.drain(..) {
            cx.drop_image(image, Some(window));
        }
    }

    /// The part of page `page` to draw at `device` pixels to the point,
    /// `seen` of it (in points of the page) being in view: all of it,
    /// unless that is too many pixels.
    fn part(&self, page: usize, device: f32, seen: [f32; 4]) -> Option<Part> {
        let (pw, ph) = Raster::pixels(&self.doc, page, device);
        if pw as u64 * ph as u64 * 4 <= WHOLE {
            return None;
        }
        let lo = |v: f32| ((v * device) as u32 / GRID).saturating_sub(1) * GRID;
        let hi = |v: f32, most: u32| ((((v * device) as u32 / GRID) + 2) * GRID).min(most);
        let (x0, y0, x1, y1) = (lo(seen[0]), lo(seen[1]), hi(seen[2], pw), hi(seen[3], ph));
        Some([x0, y0, x1.saturating_sub(x0).max(1), y1.saturating_sub(y0).max(1)])
    }

    /// The view drawn in `bounds`, and the pool told what it wants next.
    pub fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let s = self.scale_in(bounds.size.width);
        self.seen = Some((bounds.size, s));
        self.origin = bounds.origin;
        self.clamp();
        let sf = window.scale_factor();
        let device = s * sf;
        let (vw, vh) = (f32::from(bounds.size.width) / s, f32::from(bounds.size.height) / s);
        let visible = self.between(self.top, self.top + vh);
        // what is kept sharp: what shows, and some each side
        let near = visible.start.saturating_sub(2)..(visible.end + 3).min(self.tops.len());
        self.take(cx, window, device, &near);
        let far: Vec<usize> = self.sharp.keys().copied().filter(|p| !near.contains(p)).collect();
        for p in far {
            self.dropped.extend(self.sharp.remove(&p).map(|t| t.image));
        }
        let wide = visible.start.saturating_sub(24)..(visible.end + 24).min(self.tops.len());
        let far: Vec<usize> = self.small.keys().copied().filter(|p| !wide.contains(p)).collect();
        for p in far {
            self.dropped.extend(self.small.remove(&p).map(|t| t.image));
        }

        let mut wants: Vec<Key> = Vec::new();
        let mut sharp_wants: Vec<Key> = Vec::new();
        window.paint_quad(fill(bounds, gpui::rgb(self.ground)));
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for i in visible.clone() {
                let (w, h) = self.doc.size(i);
                let (dw, dh) = Raster::pixels(&self.doc, i, device);
                let (ox, oy) = self.page_at(i, bounds.origin, bounds.size.width, s, sf);
                let page = Bounds::new(point(px(ox), px(oy)), size(px(dw as f32 / sf), px(dh as f32 / sf)));
                window.paint_quad(fill(page, gpui::rgb(self.paper)));
                // the part of the page in view, in its points
                let seen = [((f32::from(bounds.left()) - ox) / s).clamp(0., w), ((f32::from(bounds.top()) - oy) / s).clamp(0., h), ((f32::from(bounds.right()) - ox) / s).clamp(0., w), ((f32::from(bounds.bottom()) - oy) / s).clamp(0., h)];
                let part = self.part(i, device, seen);
                let covers = |t: &Tile| {
                    let k = t.scale;
                    t.part[0] as f32 / k <= seen[0] + 0.5 && t.part[1] as f32 / k <= seen[1] + 0.5 && (t.part[0] + t.part[2]) as f32 / k >= seen[2] - 0.5 && (t.part[1] + t.part[3]) as f32 / k >= seen[3] - 0.5
                };
                let have = self.sharp.get(&i);
                let good = have.is_some_and(|t| !t.old && t.scale == device && covers(t));
                if !good {
                    sharp_wants.push(Key { page: i, scale: device, part, quick: false });
                }
                // under a sharp one that is not all of what shows, the
                // stand-in
                if !have.is_some_and(covers) {
                    match self.small.get(&i) {
                        Some(t) => {
                            put(window, page, t, sf, device);
                            if t.old {
                                wants.push(Key { page: i, scale: SMALL / w, part: None, quick: true });
                            }
                        }
                        None if have.is_none() => wants.push(Key { page: i, scale: SMALL / w, part: None, quick: true }),
                        None => {}
                    }
                }
                if let Some(t) = have {
                    put(window, page, t, sf, device);
                }
                // what is selected on it, washed over
                if let Some((a, b)) = self.selected().filter(|(a, b)| a.page <= i && i <= b.page) {
                    let t = self.doc.text(i);
                    let from = if i == a.page { a.at } else { 0 };
                    let to = if i == b.page { b.at } else { t.chars.len() };
                    let ink = wash(self.selection);
                    for r in t.rects(from..to) {
                        let at = Bounds::from_corners(point(px(ox + r[0] * s), px(oy + r[1] * s)), point(px(ox + r[2] * s), px(oy + r[3] * s)));
                        window.paint_quad(fill(at, ink));
                    }
                }
            }
        });
        wants.extend(sharp_wants);
        // then what is coming: the pages ahead, sharp; one behind; and
        // stand-ins further each way
        let ahead: Vec<usize> = if self.down { (visible.end..near.end).chain((near.start..visible.start).rev().take(1)).collect() } else { (near.start..visible.start).rev().chain((visible.end..near.end).take(1)).collect() };
        for i in ahead {
            if !self.sharp.get(&i).is_some_and(|t| !t.old && t.scale == device) {
                let (w, h) = self.doc.size(i);
                wants.push(Key { page: i, scale: device, part: self.part(i, device, [0., 0., w.min(vw), h.min(vh)]), quick: false });
            }
        }
        let around = (visible.end..(visible.end + 12).min(self.tops.len())).chain((visible.start.saturating_sub(6)..visible.start).rev());
        for i in around {
            if self.small.get(&i).is_none_or(|t| t.old) && self.sharp.get(&i).is_none_or(|t| t.old) {
                wants.push(Key { page: i, scale: SMALL / self.doc.size(i).0, part: None, quick: true });
            }
        }
        self.client.want(&wants);
        self.stats.held = self.sharp.values().chain(self.small.values()).map(|t| (t.part[2] * t.part[3] * 4) as usize).sum();
    }

    /// Everything held let go (before the view is dropped: its textures
    /// are gpui's to free).
    pub fn release(&mut self, window: &mut Window, cx: &mut App) {
        for image in self.sharp.drain().chain(self.small.drain()).map(|(_, t)| t.image).chain(self.dropped.drain(..)) {
            cx.drop_image(image, Some(window));
        }
    }
}

/// The ink that, laid over a page, makes its white paper `colour` and
/// leaves its black ink as near black as that allows -- a selection's
/// ground put under text that is already drawn, as nearly as laying
/// something over it can: white comes out the colour exactly, and ink
/// keeps its darkness but for the colour's own tint. A colour too dark
/// to read black ink on (a dark theme's selection, on paper that is
/// white whatever the theme) is taken lighter first.
pub fn wash(colour: u32) -> gpui::Rgba {
    let mut c = [(colour >> 16 & 0xff) as f32 / 255., (colour >> 8 & 0xff) as f32 / 255., (colour & 0xff) as f32 / 255.];
    let luma = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    if luma < 0.6 {
        // towards white, to the lightness a light theme's has
        let k = ((0.8 - luma) / (1. - luma)).clamp(0., 1.);
        c = c.map(|v| v + (1. - v) * k);
    }
    let least = c[0].min(c[1]).min(c[2]).min(0.98);
    let a = 1. - least;
    let c = c.map(|v| ((v - least) / a).clamp(0., 1.));
    gpui::Rgba { r: c[0], g: c[1], b: c[2], a }
}

/// Tile `t` where it belongs on its page, which is at `page` in the
/// window: pixel for pixel when it was drawn at this scale, stretched
/// when not.
fn put(window: &mut Window, page: Bounds<Pixels>, t: &Tile, sf: f32, device: f32) {
    let k = device / t.scale / sf;
    let at = Bounds::new(point(page.left() + px(t.part[0] as f32 * k), page.top() + px(t.part[1] as f32 * k)), size(px(t.part[2] as f32 * k), px(t.part[3] as f32 * k)));
    let _ = window.paint_image(at, at, Corners::default(), t.image.clone(), 0, false);
}

/// Something to hand `PdfView::new` as its `wake`: `on_wake` is run on
/// the main thread, with the entity, soon after the pool has something
/// (once for however many arrive together).
pub fn waker<T: 'static>(cx: &mut gpui::Context<T>, on_wake: impl Fn(&mut T, &mut gpui::Context<T>) + 'static) -> impl Fn() + Send + Sync + 'static {
    let (tx, mut rx) = futures::channel::mpsc::unbounded::<()>();
    cx.spawn(async move |this, cx| {
        use futures::StreamExt;
        while rx.next().await.is_some() {
            while rx.try_recv().is_ok() {}
            if this.update(cx, |t, cx| on_wake(t, cx)).is_err() {
                break;
            }
        }
    })
    .detach();
    move || {
        let _ = tx.unbounded_send(());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(pdf: Vec<u8>, pool: &Pool) -> PdfView {
        let mut v = PdfView::new(Document::open(Arc::new(pdf)).unwrap(), pool, || {});
        // (a window 216 by 200: a page's 200 points and the room about them)
        v.seen = Some((size(px(216.), px(200.)), 1.));
        v
    }

    fn tile() -> Tile {
        Tile { image: Arc::new(RenderImage::new(vec![image::Frame::new(image::RgbaImage::new(2, 2))])), old: false, scale: 1., part: [0, 0, 2, 2] }
    }

    #[test]
    fn a_document_changed_is_shown_where_it_was_and_as_it_was_until_it_is_drawn() {
        use crate::pool::tests::blank;
        let pool = Pool::new(1);
        let mut was = view(blank(5), &pool);
        was.go_to(3);
        was.scroll_by(0., 120.);
        let (at, page) = (was.top, was.page());
        assert_eq!(page.0, 3);
        for i in 2..5 {
            was.sharp.insert(i, tile());
            was.small.insert(i, tile());
        }
        // pages more after it: no further down, and what was drawn there
        // still, to be drawn again
        let mut now = view(blank(40), &pool);
        now.carry(&mut was);
        assert_eq!((now.top, now.page()), (at, page));
        assert!((2..5).all(|i| now.sharp[&i].old && now.small[&i].old) && now.sharp.len() == 3);
        assert!(was.sharp.is_empty() && was.small.is_empty() && was.dropped.is_empty());
        // in the room above a page: there
        now.go_to(3);
        let at = now.top;
        let mut again = view(blank(41), &pool);
        again.carry(&mut now);
        assert_eq!(again.top, at);
        // fewer than it was down: the end of them, and the images of
        // those gone let go
        let mut few = view(blank(3), &pool);
        few.carry(&mut again);
        assert_eq!(few.top, few.high - 200.);
        assert_eq!((few.sharp.len(), again.dropped.len()), (1, 4));
    }

    #[test]
    fn what_is_selected_stays_so_where_the_words_are_the_same() {
        use crate::text::tests::page;
        let words = |w: &str| page(&format!("BT /F1 12 Tf 20 100 Td ({w}) Tj ET"));
        let pool = Pool::new(1);
        let mut was = view(words("some words here"), &pool);
        was.sel = Some((Place { page: 0, at: 10 }, Place { page: 0, at: 5 }));
        assert_eq!(was.selection_text().as_deref(), Some("words"));
        let mut same = view([words("some words here"), b"\n".to_vec()].concat(), &pool);
        same.carry(&mut was);
        assert_eq!(same.selection_text().as_deref(), Some("words"));
        let mut other = view(words("quite other words here"), &pool);
        other.carry(&mut same);
        assert_eq!(other.selection_text(), None);
    }

    /// `ink` laid over a ground of `under` (0 to 1, each channel).
    fn over(ink: gpui::Rgba, under: f32) -> [u8; 3] {
        [ink.r, ink.g, ink.b].map(|c| ((c * ink.a + under * (1. - ink.a)) * 255.).round() as u8)
    }

    #[test]
    fn a_selection_makes_white_paper_its_colour_and_leaves_ink_dark() {
        // a light theme's selection, and acme's: the paper is exactly it
        for c in [0xC7DBF4u32, 0xEEEE9E] {
            let got = over(wash(c), 1.);
            assert_eq!(got, [(c >> 16) as u8, (c >> 8) as u8, c as u8], "{c:06X}");
            let ink = over(wash(c), 0.);
            assert!(ink.iter().all(|v| *v < 90), "{c:06X}: ink under it is {ink:?}");
        }
        // a dark theme's is taken light, so that black ink reads on it
        let got = over(wash(0x2C3E56), 1.);
        assert!(got.iter().all(|v| *v > 150), "{got:?}");
        assert!(got[2] > got[0], "still its hue: {got:?}");
    }
}
