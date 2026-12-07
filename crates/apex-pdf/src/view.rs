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
    /// Device pixels to the point, as it was drawn.
    scale: f32,
    /// The part of the page it is, in pixels at that scale.
    part: Part,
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
    /// The view's size and pixels to the point when last painted.
    seen: Option<(gpui::Size<Pixels>, f32)>,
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
        PdfView { doc, client, inbox, tops, wide: wide + GAP * 2., high: y, zoom: Zoom::Width, top: 0., left: 0., down: true, sharp: HashMap::new(), small: HashMap::new(), dropped: Vec::new(), seen: None, stats: Stats::default(), paper: 0xFFFFFF, ground: 0xE9E9E9 }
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
            let small = d.key.part.is_none() && d.key.scale == SMALL / self.doc.size(page).0;
            if !small {
                self.stats.worst = self.stats.worst.max(d.waited);
            }
            // (one for a page since scrolled far from is not kept)
            if !small && !near.contains(&page) {
                continue;
            }
            let (w, h) = (d.bitmap.width, d.bitmap.height);
            let Some(buf) = image::RgbaImage::from_raw(w, h, d.bitmap.data) else { continue };
            let tile = Tile { image: Arc::new(RenderImage::new(vec![image::Frame::new(buf)])), scale: d.key.scale, part: d.key.part.unwrap_or([0, 0, w, h]) };
            let into = if small { &mut self.small } else { &mut self.sharp };
            // (one at an older scale does not take the place of one at this)
            if !small && into.get(&page).is_some_and(|t| t.scale == device && d.key.scale != device) {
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

        // the whole's left edge in the window: centred when narrower
        // than the view
        let x0 = f32::from(bounds.left()) + if self.wide <= vw { (vw - self.wide) / 2. * s } else { -self.left * s };
        let snap = |v: f32| (v * sf).round() / sf;
        let mut wants: Vec<Key> = Vec::new();
        let mut sharp_wants: Vec<Key> = Vec::new();
        window.paint_quad(fill(bounds, gpui::rgb(self.ground)));
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for i in visible.clone() {
                let (w, h) = self.doc.size(i);
                let (dw, dh) = Raster::pixels(&self.doc, i, device);
                let ox = snap(x0 + (self.wide - w) / 2. * s);
                let oy = snap(f32::from(bounds.top()) + (self.tops[i] - self.top) * s);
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
                let good = have.is_some_and(|t| t.scale == device && covers(t));
                if !good {
                    sharp_wants.push(Key { page: i, scale: device, part });
                }
                // under a sharp one that is not all of what shows, the
                // stand-in
                if !have.is_some_and(covers) {
                    match self.small.get(&i) {
                        Some(t) => put(window, page, t, sf, device),
                        None if have.is_none() => wants.push(Key { page: i, scale: SMALL / w, part: None }),
                        None => {}
                    }
                }
                if let Some(t) = have {
                    put(window, page, t, sf, device);
                }
            }
        });
        wants.extend(sharp_wants);
        // then what is coming: the pages ahead, sharp; one behind; and
        // stand-ins further each way
        let ahead: Vec<usize> = if self.down { (visible.end..near.end).chain((near.start..visible.start).rev().take(1)).collect() } else { (near.start..visible.start).rev().chain((visible.end..near.end).take(1)).collect() };
        for i in ahead {
            if !self.sharp.get(&i).is_some_and(|t| t.scale == device) {
                let (w, h) = self.doc.size(i);
                wants.push(Key { page: i, scale: device, part: self.part(i, device, [0., 0., w.min(vw), h.min(vh)]) });
            }
        }
        let around = (visible.end..(visible.end + 12).min(self.tops.len())).chain((visible.start.saturating_sub(6)..visible.start).rev());
        for i in around {
            if !self.small.contains_key(&i) && !self.sharp.contains_key(&i) {
                wants.push(Key { page: i, scale: SMALL / self.doc.size(i).0, part: None });
            }
        }
        self.client.want(&wants);
        self.stats.held = self.sharp.values().chain(self.small.values()).map(|t| (t.part[2] * t.part[3] * 4) as usize).sum();
    }

    /// Everything held let go (before the view is dropped: its textures
    /// are gpui's to free).
    pub fn release(&mut self, window: &mut Window, cx: &mut App) {
        for (_, t) in self.sharp.drain().chain(self.small.drain()) {
            cx.drop_image(t.image, Some(window));
        }
    }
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
