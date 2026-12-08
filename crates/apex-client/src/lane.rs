//! A body's scrollbar: what is drawn in acme's lane down its left, under
//! the window's handle. A line and a bar: a hairline down the middle of
//! the lane for the body's whole height (the track), and on it a slim
//! square-ended bar from where the text showing starts to where it ends,
//! as acme's scrollbar says it. Both are always there -- the lane is a
//! tool the mouse aims at, so nothing in it comes and goes -- and the
//! bar is in the full secondary ink while it is in use (the pointer in
//! the lane, a button held there, the text moving) and a little under
//! it at rest. A text, a document, a terminal and a page draw the same.
//!
//! Over them, the marks: the places a Look's word is, ticks -- short
//! lines across the track, in B3's ink, the one the selection is on as
//! wide as the lane -- and the window's outline (`marks`). The outline
//! at rest is its structure, not its items: a stop of its top level is
//! a circle; stops standing close together are a run, the track made
//! wide for as far as they go, and the deeper ones in it are not drawn
//! one by one; a command that failed is a diamond wherever it stands,
//! and the stop the view is at a circle in the accent. A tick is a
//! line, a stop a circle, a failure a diamond: they differ in shape as
//! well as in ink, since the reader may not have the hue to tell them
//! by. The stop nearest the pointer in the lane (`nearest`) has its
//! mark too, ringed, though it was in a run.
//!
//! What is here is pure but for `paint_lane`: where each thing is, on
//! whole pixels, and which ink the bar has.

use std::rc::Rc;
use std::time::Duration;

use gpui::{fill, point, px, size, Bounds, Pixels, Window};

use crate::text_element::{rgb, SPINE};

/// How wide the track is: a hairline.
pub const TRACK: f32 = 1.;
/// How wide the bar is. An odd number of points, as the track's and the
/// ticks' are: the lane's axis (`SPINE`) is half a point off a whole
/// one, so what is centred on it and an odd number wide has both its
/// edges on whole points -- whole pixels at 1x and at 2x alike.
pub const BAR: f32 = 3.;
/// How far the track and the bar stay from the lane's ends: short of
/// the card's rounded corner at the foot.
const INSET: f32 = 3.;
/// The shortest the bar is, however little of a long text shows: a
/// thing to see and to aim at.
const SHORTEST: f32 = 14.;
/// How wide a tick is, and how tall (a pixel and a half is two at 1x
/// and three at 2x: `ticks` puts them on whole ones).
pub const TICK: f32 = 7.;
const TICK_HIGH: f32 = 1.5;
/// The tick the selection is on: the lane's inner width.
pub const HERE: f32 = 13.;

/// How long the bar stays in the full ink after its text last moved: the
/// wheel's events come apart, and between two of them it would flicker.
pub const MOVING: Duration = Duration::from_millis(400);

/// `v` on the pixel grid at `scale`.
fn whole(v: f32, scale: f32) -> f32 {
    (v * scale).round() / scale
}

/// Where something `wide` centred on the lane's axis is across, in a
/// lane whose left is `left`: its left edge, on a whole pixel, and its
/// width, a whole number of them.
pub fn across(left: f32, wide: f32, scale: f32) -> (f32, f32) {
    (whole(left + SPINE - wide / 2., scale), whole(wide, scale).max(1. / scale))
}

/// The track down a lane `height` high: its top from the lane's, and how
/// long it is. All the way, but for the inset at each end.
pub fn track(height: f32, scale: f32) -> (f32, f32) {
    let top = whole(INSET, scale);
    (top, (whole(height - INSET, scale) - top).max(0.))
}

/// Where a place `at` of the way through a text (0 to 1) is down a lane
/// `height` high, from the lane's top: where the bar's top is when that
/// place is at the top of the view, and where a stop or a tick for it is.
pub fn place(height: f32, at: f32) -> f32 {
    INSET + (height - 2. * INSET).max(0.) * at.clamp(0., 1.)
}

/// Where the bar is down a lane `height` high, the text showing `s0` to
/// `s1` of the way through: its top from the lane's, and how long it is.
/// None when all of the text shows (an empty one too): there is nothing
/// to scroll, and the track stands alone.
pub fn thumb_span(height: f32, s0: f32, s1: f32) -> Option<(f32, f32)> {
    if s0 <= 0. && s1 >= 1. {
        return None;
    }
    let room = (height - 2. * INSET).max(0.);
    let (t0, t1) = (place(height, s0), place(height, s1));
    let len = (t1 - t0).max(SHORTEST).min(room);
    Some((t0.min(height - INSET - len), len))
}

/// `thumb_span`, its ends on whole pixels.
pub fn bar(height: f32, s0: f32, s1: f32, scale: f32) -> Option<(f32, f32)> {
    let (top, len) = thumb_span(height, s0, s1)?;
    let y = whole(top, scale);
    Some((y, (whole(top + len, scale) - y).max(1. / scale)))
}

/// Whether the bar is in use, and how long until that is to be asked
/// again, if it is: in use while `held` (the pointer in its lane, or a
/// button scrolling there) and for `MOVING` after its text last moved
/// (`moved` ago). Only a bar that is in use for having moved asks to be
/// drawn again, once, when that is over; at rest and held it asks for
/// nothing -- there is no fade to draw.
pub fn in_use(held: bool, moved: Option<Duration>) -> (bool, Option<Duration>) {
    match moved {
        _ if held => (true, None),
        Some(ago) if ago < MOVING => (true, Some(MOVING - ago)),
        _ => (false, None),
    }
}

/// How far through a text of `len` runes rune `q` is: the bar's own
/// reckoning (the runes shown, of all of them), a document's as well,
/// whose rows are placed by the runes they start at.
pub fn share(q: usize, len: usize) -> f32 {
    q as f32 / len.max(1) as f32
}

/// The ticks for places `at` (each 0 to 1 of the way through the text,
/// in order) down a lane `height` high: each one's top from the lane's
/// and how tall it is, on whole pixels. Places nearer each other than a
/// tick is tall are one tick, as tall as they reach; so there are never
/// more ticks than the lane has rows of pixels, however many places.
pub fn ticks(at: impl IntoIterator<Item = f32>, height: f32, scale: f32) -> Vec<(f32, f32)> {
    let high = (TICK_HIGH * scale).round().max(1.);
    let foot = ((height * scale).floor() - high).max(0.);
    // in pixels: each tick's top and its foot
    let mut out: Vec<(f32, f32)> = Vec::new();
    for a in at {
        let top = (place(height, a) * scale - high / 2.).round().clamp(0., foot);
        match out.last_mut() {
            Some(last) if top <= last.1 => last.1 = last.1.max(top + high),
            _ => out.push((top, top + high)),
        }
    }
    out.into_iter().map(|(a, b)| (a / scale, (b - a) / scale)).collect()
}

/// What a window's ticks were made from: its Look's word, its buffer's
/// version, and its lane (how many pixels high, at what scale -- which
/// places fall on one row of them depends on it).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TickKey {
    pub word: String,
    pub version: u64,
    pub rows: u32,
    pub scale: u32,
}

impl TickKey {
    pub fn new(word: &str, version: u64, height: f32, scale: f32) -> TickKey {
        TickKey { word: word.to_string(), version, rows: (height * scale).round() as u32, scale: (scale * 100.).round() as u32 }
    }
}

/// A window's ticks, kept: made when what they were made from changes
/// (`TickKey`), and handed out as they are at every frame between.
#[derive(Default)]
pub struct Ticks {
    key: Option<TickKey>,
    ticks: Rc<Vec<(f32, f32)>>,
}

impl Ticks {
    pub fn of(&mut self, key: TickKey, make: impl FnOnce() -> Vec<(f32, f32)>) -> Rc<Vec<(f32, f32)>> {
        if self.key.as_ref() != Some(&key) {
            self.ticks = Rc::new(make());
            self.key = Some(key);
        }
        self.ticks.clone()
    }
}

/// One of an outline's stops, as its lane has it: how far through the
/// text it is (0 to 1), how deep in the outline (1 the top), and
/// whether it went wrong (a command that failed).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Stop {
    pub at: f32,
    pub level: u8,
    pub failed: bool,
}

/// Stops nearer each other than this down the lane are a crowd: their
/// circles would touch or all but, and read as a smear, not as stops.
pub const CROWD: f32 = 9.;
/// How wide a run is: wider than the bar (3), which lies over it and
/// stays the darker, narrower thing.
pub const RUN: f32 = 5.;
/// How big a stop's circle is across, by how far under the outline's
/// top level it is: the top a little wider than the bar it sits on.
const CIRCLE: [f32; 4] = [4., 3., 2., 2.];
/// A failed command's diamond, corner to corner: wider than any circle,
/// and a shape no circle is.
pub const DIAMOND: f32 = 7.;
/// The chosen stop's circle, and the ring of the lane's ground round
/// it (and round a diamond chosen), which stands it off a run or the bar.
const CHOSEN: f32 = 5.;
const RING: f32 = 1.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    Circle,
    /// A square on its corner: what failed.
    Diamond,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ink {
    /// A stop's own: darker than the bar at its darkest.
    Stop,
    /// The accent: the stop the view is at.
    Here,
    /// The failed tone (`Theme::tone_failed`).
    Failed,
}

/// A stop that has a mark of its own: which stop, where down the lane
/// its middle is (from the lane's top), how wide, and its shape and ink.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Mark {
    pub stop: usize,
    pub y: f32,
    pub wide: f32,
    pub shape: Shape,
    pub ink: Ink,
    /// How high it is drawn: as high as it is wide, but for a stop
    /// squeezed into a lane's end (`beside`), which is flattened.
    pub high: f32,
    /// How much of its ink it has, 0 to 1: less, squeezed and deep.
    pub fade: f32,
}

/// An outline in a lane: every stop's place down it (and whether it
/// failed), in the outline's order; the stops drawn one by one; and
/// the runs, each its top and how long it is, on whole pixels.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Marks {
    pub places: Vec<(f32, bool)>,
    pub marks: Vec<Mark>,
    pub runs: Vec<(f32, f32)>,
    /// The stops are where their lines are, not where they are in the
    /// whole (`beside`): the bar keeps to the lane's left and the
    /// marks to its right, since the two are measured differently.
    pub beside: bool,
}

/// An outline's `stops` in a lane `height` high, the view at stop
/// `current`: what is drawn for it at rest.
///
/// - The top level is the shallowest there is in this outline (a
///   document whose headings start at the second has those for its
///   top). A stop of it keeps its circle -- unless another of the top
///   level stands within `CROWD` of it: an outline all of one level and
///   crowded (a long terminal's commands) is a run, not a smear of dots.
/// - Stops of any level nearer each other than `CROWD`, one after
///   another, are a run from the first to the last. A deeper stop in
///   one is not drawn; one standing alone is a small circle.
/// - What failed is a diamond and the stop the view is at a circle in
///   the accent, whatever their level and however crowded (one that is
///   both, a diamond in the accent).
pub fn marks(stops: &[Stop], current: Option<usize>, height: f32, scale: f32) -> Marks {
    let places: Vec<(f32, bool)> = stops.iter().map(|s| (place(height, s.at), s.failed)).collect();
    let Some(top) = stops.iter().map(|s| s.level).min() else { return Marks::default() };
    // down the lane, whatever order the outline says them in
    let mut order: Vec<usize> = (0..stops.len()).collect();
    order.sort_by(|&a, &b| places[a].0.total_cmp(&places[b].0));
    let near = |a: usize, b: usize| (places[a].0 - places[b].0).abs() < CROWD;
    // crowded: by any stop, and by one of the top level
    let mut crowded = vec![false; stops.len()];
    let mut among_tops = vec![false; stops.len()];
    let mut runs: Vec<(f32, f32)> = Vec::new();
    let mut last_top: Option<usize> = None;
    let mut open = false;
    for (k, &i) in order.iter().enumerate() {
        if k > 0 && near(order[k - 1], i) {
            (crowded[order[k - 1]], crowded[i]) = (true, true);
            match runs.last_mut() {
                Some(run) if open => run.1 = places[i].0,
                _ => runs.push((places[order[k - 1]].0, places[i].0)),
            }
            open = true;
        } else {
            open = false;
        }
        if stops[i].level == top {
            if let Some(j) = last_top.filter(|&j| near(j, i)) {
                (among_tops[j], among_tops[i]) = (true, true);
            }
            last_top = Some(i);
        }
    }
    // a run's round ends reach half its width past its first and last
    // stops -- out to the next whole pixel, so it covers them -- kept
    // in the lane
    let runs = runs
        .into_iter()
        .map(|(a, b)| {
            let y = ((a - RUN / 2.).max(0.) * scale).floor() / scale;
            (y, (((b + RUN / 2.).min(height) * scale).ceil() / scale - y).max(0.))
        })
        .collect();
    let marks = (0..stops.len())
        .filter_map(|i| {
            let s = stops[i];
            let wide = CIRCLE[((s.level - top) as usize).min(CIRCLE.len() - 1)];
            let here = current == Some(i);
            let (shape, ink, wide) = match (s.failed, here) {
                (true, _) => (Shape::Diamond, if here { Ink::Here } else { Ink::Failed }, DIAMOND),
                (false, true) => (Shape::Circle, Ink::Here, wide),
                (false, false) if s.level == top && !among_tops[i] => (Shape::Circle, Ink::Stop, wide),
                (false, false) if s.level != top && !crowded[i] => (Shape::Circle, Ink::Stop, wide),
                _ => return None,
            };
            Some(Mark { stop: i, y: places[i].0, wide, shape, ink, high: wide, fade: 1. })
        })
        .collect();
    Marks { places, marks, runs, beside: false }
}

/// A stop as `beside` has it: where its line is down the lane, from the
/// lane's top, in the screen's points -- less than nothing for a line
/// above what shows, more than the lane is high for one below.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Beside {
    pub y: f32,
    pub level: u8,
    pub failed: bool,
}

/// How much of each end of the lane the stops out of view are squeezed
/// into (`squeeze`). To be tuned by eye.
pub const BAND: f32 = 34.;
/// How slowly a stop goes into an end as its line goes further off:
/// the further stops of a long text still stand apart from each other
/// there. More is slower.
pub const SLOW: f32 = 1.6;
/// The least of a stop that is drawn, however squeezed: a hair.
const HAIR: f32 = 1.;
/// How far the bar is moved left of the lane's axis, and the marks
/// right of it, where the marks are beside their lines.
const BAR_LEFT: f32 = 4.;
const MARKS_RIGHT: f32 = 3.;

/// Where a line `y` down a lane `height` high is drawn in it, and how
/// squeezed it is there (1: not at all; towards 0, flat).
///
/// Between the two bands a line is where it is: the mark is beside it
/// and moves as it does. In a band, and past the lane's end, it is
/// brought in towards the end: by nothing at the band's edge, where it
/// moves as its line does still, and by more the further off its line
/// is -- by the logarithm of how far, so that it never arrives, and a
/// stop a hundred screens off is still a little further in than one a
/// thousand off. Scrolling is the whole of its motion: a stop goes
/// into an end, and comes out of it, as its line leaves and comes.
pub fn squeeze(y: f32, height: f32) -> (f32, f32) {
    let band = BAND.min(height / 3.).max(1.);
    // how far past the band's inner edge, in bands
    let part = |d: f32| {
        let l = 1. + SLOW * (1. + d / SLOW).ln();
        (band / l, 1. / (l * l * (1. + d / SLOW)))
    };
    if y < band {
        part((band - y) / band)
    } else if y > height - band {
        let (at, k) = part((y - (height - band)) / band);
        (height - at, k)
    } else {
        (y, 1.)
    }
}

/// An outline's stops in a lane `height` high, each beside the line it
/// is on (`squeeze`), the view at stop `current`. Every stop is drawn
/// -- there are no runs: one in view is its circle, as big as its
/// level has it; one squeezed is flattened as it is squeezed, to a
/// dash and then a hair, and paler the deeper it is, so that an end's
/// stack is its outline's top level before it is anything else.
pub fn beside(stops: &[Beside], current: Option<usize>, height: f32, scale: f32) -> Marks {
    let Some(top) = stops.iter().map(|s| s.level).min() else { return Marks { beside: true, ..Default::default() } };
    let mut places = Vec::with_capacity(stops.len());
    let mut marks = Vec::with_capacity(stops.len());
    for (i, s) in stops.iter().enumerate() {
        let (y, k) = squeeze(s.y, height);
        places.push((y, s.failed));
        let deep = (s.level - top) as usize;
        let wide = CIRCLE[deep.min(CIRCLE.len() - 1)];
        let here = current == Some(i);
        let (shape, ink, wide) = match (s.failed, here) {
            (true, _) => (Shape::Diamond, if here { Ink::Here } else { Ink::Failed }, DIAMOND),
            (false, true) => (Shape::Circle, Ink::Here, wide),
            (false, false) => (Shape::Circle, Ink::Stop, wide),
        };
        // (the stop the view is in, and what failed, keep their ink)
        let fade = if here || s.failed { 1. } else { (1. - (1. - k) * [0.35, 0.7, 0.85, 0.85][deep.min(3)]).clamp(0.1, 1.) };
        let high = whole((wide * k).max(HAIR), scale).max(1. / scale);
        marks.push(Mark { stop: i, y, wide, shape, ink, high, fade });
    }
    // the stop the view is in last, over those squeezed about it
    if let Some(i) = current.filter(|i| *i < marks.len()) {
        let m = marks.remove(i);
        marks.push(m);
    }
    Marks { places, marks, runs: Vec::new(), beside: true }
}

/// The stop nearest `y` down the lane (from its top), of stops at
/// `places`: the chosen one while the pointer is in the lane, wherever
/// in it -- there is no dot to hit. Two as near: the one above. None of
/// an empty outline.
pub fn nearest(places: &[(f32, bool)], y: f32) -> Option<usize> {
    let mut best: Option<(usize, f32, f32)> = None;
    for (i, &(at, _)) in places.iter().enumerate() {
        let d = (at - y).abs();
        if best.is_none_or(|(_, bd, bat)| d < bd || (d == bd && at < bat)) {
            best = Some((i, d, at));
        }
    }
    best.map(|b| b.0)
}

impl Marks {
    /// The chosen stop's mark, the one nearest the pointer: in the
    /// accent, a circle a little bigger than any at rest (a diamond if
    /// it failed), wherever it was folded into a run.
    pub fn chosen(&self, stop: usize) -> Option<Mark> {
        let &(y, failed) = self.places.get(stop)?;
        let (shape, wide) = if failed { (Shape::Diamond, DIAMOND) } else { (Shape::Circle, CHOSEN) };
        // (beside its line it is its own mark, in the accent: no bigger,
        // or it would cover its neighbours in an end)
        if let Some(m) = self.marks.iter().find(|m| m.stop == stop).filter(|_| self.beside) {
            return Some(Mark { ink: Ink::Here, fade: 1., high: m.high.max(2.), ..*m });
        }
        Some(Mark { stop, y, wide, shape, ink: Ink::Here, high: wide, fade: 1. })
    }
}

/// What a window's marks were made from: its outline (`what`, a hash of
/// the stops as their source says them and of the text's length they
/// are placed by), the stop the view is at, and its lane (as `TickKey`).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct MarkKey {
    pub what: u64,
    pub current: Option<usize>,
    pub rows: u32,
    pub scale: u32,
}

impl MarkKey {
    pub fn new(what: u64, current: Option<usize>, height: f32, scale: f32) -> MarkKey {
        MarkKey { what, current, rows: (height * scale).round() as u32, scale: (scale * 100.).round() as u32 }
    }
}

/// A window's marks, kept as its ticks are (`Ticks`): made when what
/// they were made from changes, handed out as they are between.
#[derive(Default)]
pub struct KeptMarks {
    key: Option<MarkKey>,
    marks: Rc<Marks>,
}

impl KeptMarks {
    pub fn of(&mut self, key: MarkKey, make: impl FnOnce() -> Marks) -> Rc<Marks> {
        if self.key.as_ref() != Some(&key) {
            self.marks = Rc::new(make());
            self.key = Some(key);
        }
        self.marks.clone()
    }
}

/// What a lane shows: its ground, the part of the text in view (`s0` to
/// `s1` of the way through), whether it is in use, and the marks down
/// it -- a Look's ticks (`ticks`) and the place of the one the
/// selection is on, the outline's marks and runs (`marks`), and the
/// stop chosen from it, if one is.
pub struct Lane<'a> {
    pub ground: u32,
    pub s0: f32,
    pub s1: f32,
    pub used: bool,
    /// The pointer is in the lane (or its outline is out): a press here
    /// scrolls, and the track says so, darker.
    pub aimed: bool,
    pub ticks: &'a [(f32, f32)],
    pub here: Option<f32>,
    pub marks: Option<&'a Marks>,
    pub chosen: Option<usize>,
}

/// A body's scrollbar, in its lane down its left (`bounds`, the body's):
/// the track, the outline's runs on it (the track made wide), the bar
/// over them, and the marks over all -- a stop or a tick in the part
/// that shows is on the bar, and is still seen there. The ticks first
/// and the stops last, the chosen one last of all. The lane is acme's
/// whatever is drawn in it: B1, B2 and B3 anywhere down it.
pub fn paint_lane(window: &mut Window, bounds: Bounds<Pixels>, l: Lane) {
    let th = crate::theme::theme();
    let scale = window.scale_factor();
    let (left, top, height) = (f32::from(bounds.left()), whole(f32::from(bounds.top()), scale), f32::from(bounds.size.height));
    let (track_ink, rest, full) = th.lane_inks(l.ground);
    // the pointer in the lane: the track comes up to the bar's resting
    // ink -- darker, not wider, so it stays a hairline on its pixels --
    // which says the whole lane takes a press, not the bar alone
    let track_ink = if l.aimed { rest } else { track_ink };
    // (marks beside their lines: the bar, its track and the ticks keep
    // to the lane's left, the marks to its right)
    let beside = l.marks.is_some_and(|m| m.beside);
    let left = if beside { left - BAR_LEFT } else { left };
    let quad = |window: &mut Window, wide: f32, y: f32, high: f32, ink: u32| {
        let (x, w) = across(left, wide, scale);
        window.paint_quad(fill(Bounds::new(point(px(x), px(top + y)), size(px(w), px(high))), rgb(ink)));
    };
    let (y, len) = track(height, scale);
    quad(window, TRACK, y, len, track_ink);
    // the runs: under the bar, round-ended
    if let Some(m) = l.marks {
        let ink = th.run_ink(l.ground);
        for &(y, len) in &m.runs {
            let (x, w) = across(left, RUN, scale);
            window.paint_quad(fill(Bounds::new(point(px(x), px(top + y)), size(px(w), px(len))), rgb(ink)).corner_radii(px(w / 2.)));
        }
    }
    // a text that all fits has no bar: the track alone
    if let Some((y, len)) = bar(height, l.s0, l.s1, scale) {
        quad(window, BAR, y, len, if l.used { full } else { rest });
    }
    let tick = th.look_tick();
    for &(y, high) in l.ticks {
        quad(window, TICK, y, high, tick);
    }
    if let Some((y, high)) = l.here.and_then(|at| ticks([at], height, scale).pop()) {
        quad(window, if beside { TICK } else { HERE }, y, high, tick);
    }
    let Some(m) = l.marks else { return };
    let axis = f32::from(bounds.left()) + SPINE + if beside { MARKS_RIGHT } else { 0. };
    let shape = |window: &mut Window, shape: Shape, y: f32, wide: f32, high: f32, ink: gpui::Hsla| {
        let (y, r, h) = (f32::from(bounds.top()) + y, wide / 2., high / 2.);
        match shape {
            Shape::Circle => {
                let dot = Bounds::new(point(px(axis - r), px(y - h)), size(px(wide), px(high)));
                window.paint_quad(fill(dot, ink).corner_radii(px(h.min(r))));
            }
            Shape::Diamond => crate::miniature::quad(window, [(axis, y - h), (axis + r, y), (axis, y + h), (axis - r, y)], ink),
        }
    };
    let ink = |ink: Ink| match ink {
        Ink::Stop => th.stop_ink(),
        Ink::Here => th.accent,
        Ink::Failed => th.tone_failed,
    };
    let inked = |m: &Mark| {
        let c: gpui::Hsla = rgb(ink(m.ink)).into();
        c.opacity(m.fade)
    };
    for mark in &m.marks {
        shape(window, mark.shape, mark.y, mark.wide, mark.high, inked(mark));
    }
    if let Some(mark) = l.chosen.and_then(|i| m.chosen(i)) {
        let ground: gpui::Hsla = rgb(l.ground).into();
        shape(window, mark.shape, mark.y, mark.wide + 2. * RING, mark.high + 2. * RING, ground);
        shape(window, mark.shape, mark.y, mark.wide, mark.high, inked(&mark));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_in_view_is_beside_its_line_and_one_out_of_view_squeezed_into_an_end() {
        let h = 600.;
        // between the bands: where it is, not squeezed
        for y in [BAND, 200., 333.5, h - BAND] {
            assert_eq!(squeeze(y, h), (y, 1.));
        }
        // it goes into an end without a jump, and at first as fast as
        // its line goes
        let (a, ka) = squeeze(BAND - 0.01, h);
        assert!((a - (BAND - 0.01)).abs() < 0.001 && ka > 0.99, "{a} {ka}");
        let (b, _) = squeeze(h - BAND + 0.01, h);
        assert!((b - (h - BAND + 0.01)).abs() < 0.001);
        // further off is further in and flatter, in the order of the
        // lines, and never out of the lane: a thousand screens away too
        let mut last = (BAND, 1.);
        for off in [10., 100., 1_000., 10_000., 600_000.] {
            let (y, k) = squeeze(BAND - off, h);
            assert!(y < last.0 && y > 0. && k < last.1 && k > 0., "{off}: {y} {k}");
            let (below, kb) = squeeze(h - BAND + off, h);
            assert!((below - (h - y)).abs() < 1e-3 && (kb - k).abs() < 1e-6, "the foot is the head's mirror");
            last = (y, k);
        }
        // stops a screen and ten screens off still stand a pixel apart
        assert!(squeeze(BAND - 600., h).0 - squeeze(BAND - 6_000., h).0 >= 1.);
    }

    #[test]
    fn every_stop_beside_its_line_is_drawn_and_the_squeezed_are_flat_and_pale() {
        let stop = |y: f32, level: u8| Beside { y, level, failed: false };
        let m = beside(&[stop(-4000., 1), stop(-300., 2), stop(120., 1), stop(300., 2), stop(5000., 1)], Some(2), 600., 2.);
        assert!(m.beside && m.runs.is_empty() && m.marks.len() == 5 && m.places.len() == 5);
        // the one the view is in is drawn last, in the accent, whole
        let here = m.marks.last().unwrap();
        assert_eq!((here.stop, here.y, here.ink, here.high, here.fade), (2, 120., Ink::Here, 4., 1.));
        let of = |i: usize| *m.marks.iter().find(|m| m.stop == i).unwrap();
        // in view: a circle of its level's size
        assert_eq!((of(3).y, of(3).high, of(3).wide, of(3).fade), (300., 3., 3., 1.));
        // out of view: in the ends, in order, flat, the deeper paler
        assert!(of(0).y < of(1).y && of(1).y < BAND && of(4).y > 600. - BAND);
        assert!(of(0).high < 4. && of(0).high >= 0.5 && of(1).fade < of(0).fade);
        // and the places the pointer finds them at are where they are drawn
        assert_eq!(nearest(&m.places, 2.), Some(0));
        assert_eq!(nearest(&m.places, 599.), Some(4));
    }

    /// Is `v` on a whole pixel at `scale`?
    fn crisp(v: f32, scale: f32) -> bool {
        ((v * scale).round() - v * scale).abs() < 1e-3
    }

    #[test]
    fn the_track_and_the_bar_are_on_whole_pixels_at_1x_and_2x() {
        for scale in [1., 2.] {
            // a lane at a whole point, and one a window's glide left
            // between two
            for left in [0., 240., 240.3, 240.5] {
                for wide in [TRACK, BAR, TICK, HERE] {
                    let (x, w) = across(left, wide, scale);
                    assert!(crisp(x, scale) && crisp(x + w, scale), "{wide} wide at {left}, {scale}x: {x}..{}", x + w);
                    assert_eq!(w, wide, "as wide as it is said to be");
                    // and centred on the axis, to the pixel
                    assert!((x + w / 2. - (left + SPINE)).abs() <= 0.5 / scale + 1e-3, "{wide} wide at {left}, {scale}x");
                }
            }
            for height in [300., 301.5, 87.25] {
                let (y, len) = track(height, scale);
                assert!(crisp(y, scale) && crisp(y + len, scale), "the track in {height} at {scale}x");
                let (y, len) = bar(height, 0.31, 0.47, scale).unwrap();
                assert!(crisp(y, scale) && crisp(y + len, scale), "the bar in {height} at {scale}x");
            }
        }
        // in a lane at a whole point the track is the pixel (or the two)
        // down its middle, and the bar a point more each side of it
        assert_eq!((across(0., TRACK, 1.), across(0., BAR, 1.)), ((7., 1.), (6., 3.)));
        assert_eq!((across(0., TRACK, 2.), across(0., BAR, 2.)), ((7., 1.), (6., 3.)));
    }

    #[test]
    fn the_track_runs_the_bodys_height_short_of_its_ends() {
        assert_eq!(track(300., 1.), (3., 294.));
        assert_eq!(track(300., 2.), (3., 294.));
        // a body with no height to speak of has none, and nothing wrong
        assert_eq!(track(4., 1.), (3., 0.));
    }

    #[test]
    fn the_bar_is_what_shows_and_never_shorter_than_can_be_seen() {
        // a quarter of the text, from a half of the way down it
        assert_eq!(thumb_span(306., 0.5, 0.75), Some((153., 75.)));
        // a screen of a very long text: the shortest bar, where it is
        assert_eq!(thumb_span(306., 0.5, 0.501), Some((153., SHORTEST)));
        // and at the end, kept in the lane
        assert_eq!(thumb_span(306., 0.999, 1.), Some((306. - 3. - SHORTEST, SHORTEST)));
        // no longer than the lane has room for
        assert_eq!(thumb_span(16., 0., 0.5), Some((3., 10.)));
    }

    #[test]
    fn a_text_that_all_fits_has_the_track_alone() {
        assert_eq!(thumb_span(300., 0., 1.), None);
        assert_eq!(bar(300., 0., 1., 2.), None);
        // an empty window says the same: all of nothing shows
        assert_eq!(bar(300., -0.1, 1.2, 1.), None);
        // one line off the top is something to scroll
        assert!(bar(300., 0.01, 1., 1.).is_some());
        // and the track is there whatever shows
        assert!(track(300., 1.).1 > 0.);
    }

    #[test]
    fn the_bar_is_in_the_full_ink_while_it_is_in_use_and_asks_for_no_frames_at_rest() {
        let ms = Duration::from_millis;
        // at rest: not in use, and nothing asked for
        assert_eq!(in_use(false, None), (false, None));
        assert_eq!(in_use(false, Some(ms(5000))), (false, None));
        assert_eq!(in_use(false, Some(MOVING)), (false, None));
        // the pointer in the lane or a button held there: in use, and
        // nothing to wait for -- what ends it is an event
        assert_eq!(in_use(true, None), (true, None));
        assert_eq!(in_use(true, Some(ms(10))), (true, None));
        // the text moving: in use, and drawn once more when it has
        // stopped for long enough, not at every frame until then
        assert_eq!(in_use(false, Some(ms(0))), (true, Some(MOVING)));
        assert_eq!(in_use(false, Some(ms(150))), (true, Some(MOVING - ms(150))));
    }

    #[test]
    fn a_tick_is_where_the_bar_is_when_its_place_shows() {
        let height = 406.;
        for scale in [1., 2.] {
            for at in [0., 0.1, 0.37, 0.5, 0.93, 1.] {
                let t = ticks([at], height, scale);
                let [(y, high)] = t[..] else { panic!("one place, one tick") };
                assert!(crisp(y, scale) && crisp(y + high, scale), "a tick at {at}, {scale}x");
                // its middle where a bar starting at that place starts
                // (`thumb_span`'s reckoning), to the pixel; at the very
                // ends it is kept in the lane
                let want = place(height, at);
                assert!((y + high / 2. - want).abs() <= 1. / scale + 1e-3, "{at} at {scale}x: {y} for {want}");
                if at > 0. && at < 0.9 {
                    let (top, len) = thumb_span(height, at, at + 0.1).unwrap();
                    assert!(y + high >= top && y <= top + len, "the tick at {at} is on the bar that shows it");
                }
            }
            // a pixel and a half: two at 1x, three at 2x
            assert_eq!(ticks([0.5], height, scale)[0].1, if scale == 1. { 2. } else { 1.5 });
        }
        assert_eq!(share(50, 200), 0.25);
        assert_eq!(share(0, 0), 0., "an empty text has a place for nothing");
    }

    #[test]
    fn places_closer_than_a_tick_is_tall_are_one_tick() {
        // 1000 points of lane for the text: a thousandth of it a point
        let height = 1006.;
        // far apart: a tick each
        assert_eq!(ticks([0.1, 0.2, 0.3], height, 1.).len(), 3);
        // two a point apart, where a tick is two: one, as tall as both
        let t = ticks([0.100, 0.101, 0.3], height, 1.);
        assert_eq!(t.len(), 2);
        assert_eq!(t[0], (102., 3.));
        // the same place many times is the one tick, no taller
        assert_eq!(ticks([0.5; 40], height, 1.), ticks([0.5], height, 1.));
        // a run of them is one long tick
        let run = ticks((0..200).map(|i| 0.4 + i as f32 / 1000.), height, 1.);
        assert_eq!(run.len(), 1);
        assert!((run[0].1 - 201.).abs() <= 1.);
    }

    #[test]
    fn there_are_never_more_ticks_than_the_lane_has_pixels() {
        for (height, scale) in [(300., 1.), (300., 2.), (41.5, 2.)] {
            // a word on every line of a very long file
            let n = 1_000_000;
            let t = ticks((0..n).map(|i| i as f32 / n as f32), height, scale);
            assert!(t.len() as f32 <= height * scale, "{} ticks in {height} at {scale}x", t.len());
            // (they are all one, in fact: every row has a place on it)
            assert_eq!(t.len(), 1);
            // and each is in the lane
            for (y, high) in t {
                assert!(y >= 0. && y + high <= height);
            }
            // every other row of ticks: as many as fit with a gap, no more
            let rows = (height * scale) as usize;
            let t = ticks((0..rows).map(|i| i as f32 / rows as f32), height, scale);
            assert!(t.len() <= rows);
        }
    }

    #[test]
    fn a_documents_ticks_are_placed_as_its_bar_is_by_the_runes_its_rows_start_at() {
        // a document of 1000 runes whose rows are no line's height (a
        // heading, a figure, a fold gone): the bar is the runes showing
        // of all of them, whatever the rows are high, and a match's tick
        // the same share of the way
        let (len, height) = (1000, 506.);
        let shown = (400, 520);
        let (top, long) = thumb_span(height, share(shown.0, len), share(shown.1, len)).unwrap();
        for (q, showing) in [(400, true), (450, true), (519, true), (100, false), (900, false)] {
            let (y, high) = ticks([share(q, len)], height, 1.)[0];
            let mid = y + high / 2.;
            assert_eq!(mid >= top - 1. && mid <= top + long + 1., showing, "the match at {q}");
        }
    }

    #[test]
    fn the_ticks_are_made_again_for_a_new_word_or_version_and_not_otherwise() {
        let mut kept = Ticks::default();
        let made = std::cell::Cell::new(0);
        let mut get = |word: &str, version: u64, height: f32, scale: f32| {
            kept.of(TickKey::new(word, version, height, scale), || {
                made.set(made.get() + 1);
                ticks([0.5], height, scale)
            })
        };
        let first = get("word", 7, 300., 2.);
        assert_eq!(made.get(), 1);
        // frame after frame of the same: the ticks kept, none made
        for _ in 0..100 {
            assert!(Rc::ptr_eq(&first, &get("word", 7, 300., 2.)));
        }
        assert_eq!(made.get(), 1);
        // a letter more of the word
        get("words", 7, 300., 2.);
        assert_eq!(made.get(), 2);
        // the buffer changed
        get("words", 8, 300., 2.);
        assert_eq!(made.get(), 3);
        // the window made taller, or moved to another screen: the same
        // places fall on other pixels
        get("words", 8, 320., 2.);
        get("words", 8, 320., 1.);
        assert_eq!(made.get(), 5);
        get("words", 8, 320., 1.);
        assert_eq!(made.get(), 5);
    }

    /// Stops at these points down a lane 1006 high (a thousandth of the
    /// text a point, the first at 3), each with its level.
    fn at(points: &[(f32, u8)]) -> Vec<Stop> {
        points.iter().map(|&(y, level)| Stop { at: (y - INSET) / 1000., level, failed: false }).collect()
    }

    const HIGH: f32 = 1006.;

    #[test]
    fn a_stop_of_the_top_level_keeps_its_circle_and_a_crowd_is_a_run() {
        // two prompts, 200 apart, and five tool calls close under the
        // first: the prompts are circles, the calls a run and not drawn
        let stops = at(&[(100., 1), (106., 2), (112., 2), (118., 2), (124., 2), (130., 2), (300., 1)]);
        let m = marks(&stops, None, HIGH, 1.);
        assert_eq!(m.marks.iter().map(|k| (k.stop, k.shape, k.ink, k.wide)).collect::<Vec<_>>(), vec![(0, Shape::Circle, Ink::Stop, 4.), (6, Shape::Circle, Ink::Stop, 4.)]);
        // the run from the first of the crowd to the last, the prompt
        // that heads it in it, its round ends half its width past them
        assert_eq!(m.runs, vec![(97., 36.)]);
        // every stop has its place, drawn or not: what the pointer chooses by
        assert_eq!(m.places.len(), 7);
        assert_eq!(m.places[3], (118., false));
    }

    #[test]
    fn a_deep_stop_standing_alone_is_a_small_circle() {
        let stops = at(&[(100., 1), (150., 2), (200., 3), (260., 4), (300., 1)]);
        let m = marks(&stops, None, HIGH, 1.);
        assert!(m.runs.is_empty());
        // smaller the deeper, down to two points
        assert_eq!(m.marks.iter().map(|k| k.wide).collect::<Vec<_>>(), vec![4., 3., 2., 2., 4.]);
        // just out of each other's reach: two stops, no run; just in: a run
        assert!(marks(&at(&[(100., 2), (109., 2)]), None, HIGH, 1.).runs.is_empty());
        assert_eq!(marks(&at(&[(100., 2), (108.5, 2)]), None, HIGH, 1.).runs.len(), 1);
    }

    #[test]
    fn the_top_level_is_the_shallowest_the_outline_has() {
        // a document whose headings start at the second: those are its
        // top, as big as a first would be, and the thirds fold under them
        let stops = at(&[(100., 2), (105., 3), (110., 3), (400., 2)]);
        let m = marks(&stops, None, HIGH, 1.);
        assert_eq!(m.marks.iter().map(|k| (k.stop, k.wide)).collect::<Vec<_>>(), vec![(0, 4.), (3, 4.)]);
        assert_eq!(m.runs.len(), 1);
    }

    #[test]
    fn an_outline_all_of_one_level_and_crowded_is_a_run_not_a_smear_of_dots() {
        // a long terminal's commands, 3 points apart: a run, no circles
        let crowd: Vec<(f32, u8)> = (0..100).map(|i| (100. + 3. * i as f32, 1)).collect();
        let m = marks(&at(&crowd), None, HIGH, 1.);
        assert!(m.marks.is_empty());
        assert_eq!(m.runs, vec![(97., 303.)]);
        // the same commands with room between them: each its circle
        let apart: Vec<(f32, u8)> = (0..20).map(|i| (100. + 12. * i as f32, 1)).collect();
        let m = marks(&at(&apart), None, HIGH, 1.);
        assert_eq!((m.marks.len(), m.runs.len()), (20, 0));
        // two crowds with air between: two runs
        let two = at(&[(100., 1), (104., 1), (108., 1), (300., 1), (304., 1)]);
        assert_eq!(marks(&two, None, HIGH, 1.).runs, vec![(97., 14.), (297., 10.)]);
    }

    #[test]
    fn what_failed_keeps_its_diamond_inside_a_run() {
        let mut stops = at(&[(100., 1), (106., 2), (112., 2), (118., 2), (300., 1)]);
        stops[2].failed = true;
        let m = marks(&stops, None, HIGH, 1.);
        let k = m.marks.iter().find(|k| k.stop == 2).expect("drawn, though deep and in a crowd");
        assert_eq!((k.shape, k.ink, k.wide, k.y), (Shape::Diamond, Ink::Failed, DIAMOND, 112.));
        // its neighbours are still folded away
        assert!(m.marks.iter().all(|k| k.stop != 1 && k.stop != 3));
        assert_eq!(m.places[2], (112., true));
        // and in a crowd all of one level
        let mut crowd = at(&(0..50).map(|i| (100. + 3. * i as f32, 1)).collect::<Vec<_>>());
        crowd[20].failed = true;
        let m = marks(&crowd, None, HIGH, 1.);
        assert_eq!(m.marks.iter().map(|k| (k.stop, k.shape)).collect::<Vec<_>>(), vec![(20, Shape::Diamond)]);
    }

    #[test]
    fn the_stop_the_view_is_at_keeps_its_mark_in_the_accent() {
        let mut stops = at(&[(100., 1), (106., 2), (112., 2), (118., 2), (300., 1)]);
        // deep in a run: a circle of its own size, in the accent
        let m = marks(&stops, Some(2), HIGH, 1.);
        let k = m.marks.iter().find(|k| k.stop == 2).unwrap();
        assert_eq!((k.shape, k.ink, k.wide), (Shape::Circle, Ink::Here, 3.));
        // a top one: its circle, in the accent
        let m = marks(&stops, Some(4), HIGH, 1.);
        assert_eq!(m.marks.iter().find(|k| k.stop == 4).map(|k| (k.ink, k.wide)), Some((Ink::Here, 4.)));
        // one that failed: its shape still says so
        stops[2].failed = true;
        let m = marks(&stops, Some(2), HIGH, 1.);
        assert_eq!(m.marks.iter().find(|k| k.stop == 2).map(|k| (k.shape, k.ink)), Some((Shape::Diamond, Ink::Here)));
    }

    #[test]
    fn a_runs_ends_are_on_whole_pixels_and_in_the_lane() {
        for scale in [1., 2.] {
            let stops = [0., 0.004, 0.31, 0.3137, 0.3171, 0.996, 1.].map(|at| Stop { at, level: 2, failed: false });
            let m = marks(&stops, None, 301.5, scale);
            assert_eq!(m.runs.len(), 3);
            for &(y, len) in &m.runs {
                assert!(crisp(y, scale) && crisp(y + len, scale), "a run at {y} for {len}, {scale}x");
                assert!(y >= 0. && y + len <= 301.5);
            }
            // as wide as it is said to be, an odd number of points on the axis
            assert_eq!(across(240., RUN, scale).1, RUN);
        }
        // no outline, nothing
        assert_eq!(marks(&[], None, 300., 1.), Marks::default());
    }

    #[test]
    fn the_nearest_stop_to_the_pointer_is_the_chosen_one() {
        let m = marks(&at(&[(100., 1), (106., 2), (112., 2), (300., 1)]), None, HIGH, 1.);
        // on one, by one, between two
        assert_eq!(nearest(&m.places, 100.), Some(0));
        assert_eq!(nearest(&m.places, 107.5), Some(1));
        assert_eq!(nearest(&m.places, 111.), Some(2));
        assert_eq!(nearest(&m.places, 250.), Some(3));
        // as near to two: the one above
        assert_eq!(nearest(&m.places, 103.), Some(0));
        assert_eq!(nearest(&m.places, 206.), Some(2));
        // past the lane's ends: the first and the last
        assert_eq!(nearest(&m.places, -40.), Some(0));
        assert_eq!(nearest(&m.places, 5000.), Some(3));
        // two at one place: the first
        assert_eq!(nearest(&[(50., false), (50., false)], 60.), Some(0));
        // an empty outline has none
        assert_eq!(nearest(&[], 100.), None);
    }

    #[test]
    fn the_chosen_stop_has_a_mark_though_it_was_folded_into_a_run() {
        let mut stops = at(&[(100., 1), (106., 2), (112., 2), (118., 2)]);
        stops[3].failed = true;
        let m = marks(&stops, None, HIGH, 1.);
        assert!(m.marks.iter().all(|k| k.stop != 2), "not drawn at rest");
        // bigger than any circle at rest, in the accent, where it is
        let k = m.chosen(2).unwrap();
        assert_eq!((k.y, k.shape, k.ink), (112., Shape::Circle, Ink::Here));
        assert!(k.wide > 4.);
        // one that failed is still a diamond
        assert_eq!(m.chosen(3).map(|k| k.shape), Some(Shape::Diamond));
        // an outline that has changed under the pointer: none
        assert_eq!(m.chosen(9), None);
    }

    #[test]
    fn the_marks_are_made_again_for_a_new_outline_view_or_lane_and_not_otherwise() {
        let mut kept = KeptMarks::default();
        let made = std::cell::Cell::new(0);
        let stops = at(&[(100., 1), (106., 2), (300., 1)]);
        let mut get = |what: u64, current: Option<usize>, height: f32, scale: f32| {
            kept.of(MarkKey::new(what, current, height, scale), || {
                made.set(made.get() + 1);
                marks(&stops, current, height, scale)
            })
        };
        let first = get(7, Some(0), 300., 2.);
        // frame after frame of the same: the marks kept, none made
        for _ in 0..100 {
            assert!(Rc::ptr_eq(&first, &get(7, Some(0), 300., 2.)));
        }
        assert_eq!(made.get(), 1);
        // the outline changed (a command more, a heading moved)
        get(8, Some(0), 300., 2.);
        assert_eq!(made.get(), 2);
        // the view came to another stop: the accent's mark moves
        get(8, Some(1), 300., 2.);
        assert_eq!(made.get(), 3);
        // the window made taller, or moved to another screen
        get(8, Some(1), 320., 2.);
        get(8, Some(1), 320., 1.);
        assert_eq!(made.get(), 5);
        get(8, Some(1), 320., 1.);
        assert_eq!(made.get(), 5);
    }
}
