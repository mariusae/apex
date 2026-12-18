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
//! lines across the track, in B3's ink -- and the window's outline
//! (`drawn`). A stop of the outline is beside the line it is on, a
//! circle on the scrollbar's line, and it is the pointer's: there
//! while the pointer is in the lane, to be pressed, and not at rest,
//! when a text with a stop every few lines would have a lane full of
//! them that said nothing -- but for a command that failed, which is
//! told unasked, in the failed tone. The stops whose lines are out of
//! view are held by the lane's ends, each a stack of slivers, to three
//! (one, two, many), and those are the scrollbar's own: in the bar's
//! ink, saying where the view is in the outline as the bar says where
//! it is in the text -- in the window the user is in, and a lane the
//! pointer is in; any other window's lane is its line and its bar (and
//! what failed).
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

/// How far out from a mark its pulse goes at its strongest, a side.
const PULSE: f32 = 4.;
/// The ring of the lane's ground round the chosen stop, which stands
/// it off the bar.
const RING: f32 = 1.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    /// A stop beside its line.
    Circle,
    /// A short line across the lane's end: one of a stack, which the
    /// scrollbar's line ends clear of and stops go into.
    Sliver,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ink {
    /// The accent: the stop the view is at.
    Here,
    /// The failed tone (`Theme::tone_failed`).
    Failed,
    /// The scrollbar's own, whatever that is now: a swelling of it.
    Bar,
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
    /// How high it is drawn: a circle as high as it is wide, a sliver
    /// as thick as it is.
    pub high: f32,
    /// How much of its ink it has, 0 to 1.
    pub fade: f32,
}

/// An outline in a lane: every stop's place down it (and whether it
/// failed), in the outline's order, and what is drawn of it.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Marks {
    pub places: Vec<(f32, bool)>,
    pub marks: Vec<Mark>,
    /// Some stop is not yet where it is going (`settle`): the lane is
    /// to be drawn again at the next frame.
    pub moving: bool,
    /// How many stops the lane's top holds, and its foot (`drawn`).
    pub ends: [f32; 2],
    /// A stop just taken by reference, and how strong its pulse is now,
    /// 0 to 1 (`shimmer::pulse`): its mark says so (`paint_lane`).
    pub pulsed: Option<(usize, f32)>,
}

/// A stop as its lane has it: where its line is down the lane, from the
/// lane's top, in the screen's points -- less than nothing for a line
/// above what shows, more than the lane is high for one below.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Beside {
    pub y: f32,
    pub level: u8,
    pub failed: bool,
}

/// How far from the lane's end a stack begins: its furthest stop.
const END: f32 = 5.;
/// How far apart a stack's two stops nearest the view are; and how much
/// of that each gap further in is of the one before it -- the stack's
/// first gaps wide and its last ones close, as an accordion's folds
/// are, so that it is never deeper than `GAP / (1 - FOLD)` however
/// many stops are in it.
///
/// (Nothing is drawn at those places now: `drawn`.)
pub const GAP: f32 = 6.;
pub const FOLD: f32 = 0.5;
/// A stop beside its line, by how deep it is in the outline: how big
/// a circle on the scrollbar, in its ink. (It was a bead drawn out
/// along the line; a circle sits on the bar as well, and is a mark.)
const BULGE: [f32; 4] = [6., 5., 4., 4.];
/// How much bigger the stop the pointer is on is, in the accent: lit,
/// as what a button there acts on.
const LIT: f32 = 2.5;
/// A stack: how wide and how high each sliver is -- a
/// plain line across the lane, three points short of its inner width
/// each side and thick enough to be no hairline -- how far
/// the first is from the lane's edge and one from the next, how many
/// there are at most, and how much the stack is stretched as it takes
/// a stop (`ripple`).
const SLIVER: (f32, f32) = (9., 2.);
const SLIVER_IN: f32 = 1.;
/// How much ink a stack's sliver has by how many are between it and
/// the view: the innermost all of it, the one against the lane's edge
/// the least.
const DEPTH: [f32; 3] = [1., 0.6, 0.3];
/// The ground between a stack's slivers, from the lane's edge in: less
/// between the two against the edge than between the two nearest the
/// view, as things are that are pressed up against something.
const SLIVER_GAPS: [f32; SLIVERS - 1] = [1.5, 2.];
/// How far short of a stack's innermost sliver the scrollbar's line
/// ends: the stack is in clear ground, not on the line.
const SLIVER_CLEAR: f32 = 2.;

/// Where a stack's sliver `i` has its middle, from its end of the
/// lane: the first against the edge, each next one further in.
fn sliver(i: usize) -> f32 {
    SLIVER_IN + SLIVER.1 / 2. + SLIVER_GAPS.iter().take(i).map(|g| SLIVER.1 + g).sum::<f32>()
}
const SLIVERS: usize = 3;
const BOUNCE: f32 = 0.2;
/// The shortest lane that has its outline's stops beside their lines.
/// Each end's mark is a dozen points of it, so in a lane of two or
/// three lines the two would be most of what is there, with a line's
/// own stop between them or on them: a lane shorter than this has the
/// scrollbar alone.
pub const SHORT: f32 = 48.;
/// How long the ripple of a stop going in takes: the stack stretched
/// and sprung back. One at a time: stops going in faster than this
/// are one ripple, not a flicker (`Kept`).
pub const RIPPLE: Duration = Duration::from_millis(220);

/// How deep a stack of `n` stops is, from its first to its last.
fn deep(n: f32) -> f32 {
    GAP * (1. - FOLD.powf(n.max(0.))) / (1. - FOLD)
}

/// How far from the lane's end the stop at place `rank` is, of a stack
/// of `count`, and how squeezed it is there (1: not at all).
///
/// A stack is gathered at the lane's end: its furthest stop there, and
/// each nearer one a gap further in, so a stack of two is two dashes
/// at the very end and one of a hundred reaches `GAP / (1 - FOLD)` in
/// and no further. A rank is a count -- the stop nearest the view is
/// at 1 once it is wholly in, the furthest at `count` -- and it is not
/// whole while a stop is joining (`aims`): under 1, the stop is ahead
/// of the stack's front, by as much.
pub fn slot(rank: f32, count: f32) -> (f32, f32) {
    let rank = rank.max(0.);
    let k = if rank < 1. { 1. - 0.5 * rank } else { 0.5 * FOLD.powf(rank - 1.) };
    (END + deep(count) - deep(rank), k)
}

/// An outline's stops in a lane `height` high, each beside the line it
/// is on, the view at stop `current`.
///
/// A stop is where its line is, moving exactly as the line does, for
/// as long as its line is in view: to the lane's very end. It is a
/// circle on the scrollbar, as big as its level has it. The stops
/// whose lines are out of view above are held by the lane's top, and
/// those below by its foot: the end has a stack of slivers for them
/// (`SLIVERS`), which the scrollbar's line ends clear of. Where each
/// such stop is, is reckoned still (`slot`: a stack at the end, the
/// nearest the view first), for the pointer and for the going in.
///
/// Scrolling is the whole of the motion: a stop joins a stack as its
/// line goes out at the end, counting for part of a stop meanwhile.
#[cfg(test)]
pub fn beside(stops: &[Beside], current: Option<usize>, height: f32, scale: f32) -> Marks {
    let _ = scale;
    drawn(stops, &aims(stops, height), current, height, 1., 1., true)
}

/// Where each of `stops` is to be in a lane `height` high, and how
/// squeezed there: where it is going, which is where it is drawn once
/// it has got there (`settle`).
pub fn aims(stops: &[Beside], height: f32) -> Vec<(f32, f32)> {
    // each stop: where it is drawn, and how squeezed
    let mut at: Vec<(f32, f32)> = stops.iter().map(|s| (s.y, 1.)).collect();
    // (an end's stack: `from_end` is how far a line is from that end,
    // less than nothing out of view; `place` where so far from it is)
    let mut stack = |from_end: &dyn Fn(f32) -> f32, place: &dyn Fn(f32) -> f32| {
        // in the stack: the stops whose lines have reached the lane's
        // end, the last of them in part while its line goes out
        let mut order: Vec<(usize, f32)> = stops.iter().enumerate().map(|(i, s)| (i, from_end(s.y))).filter(|(_, d)| *d < height / 2.).collect();
        order.sort_by(|a, b| a.1.total_cmp(&b.1));
        let part = |d: f32| ((END - d) / GAP).clamp(0., 1.);
        let count: f32 = order.iter().map(|(_, d)| part(*d)).sum();
        // how much of its depth the stack has: all of it, but that a
        // stop on a line still in view is not to be stacked over -- the
        // stack is drawn in towards the end as a line comes up to it,
        // and let out again as that line's stop joins it
        let depth = deep(count).max(1e-3);
        let room = order.iter().map(|&(_, d)| (part(d), d)).filter(|(p, _)| *p < 1.).map(|(p, d)| p + (1. - p) * ((d - END - GAP) / depth).clamp(0., 1.)).fold(1f32, f32::min);
        // its place: how many are between it and the view, itself too
        let mut rank = 0.;
        for &(i, d) in order.iter().rev() {
            let p = part(d);
            if p <= 0. {
                continue;
            }
            rank += p;
            let (at_rest, k) = slot(rank, count);
            at[i] = (place(END + (at_rest - END) * room), k);
        }
    };
    stack(&|y| y, &|d| d);
    stack(&|y| height - y, &|d| height - d);
    at
}

/// How long a lane's marks take to come up when the pointer comes
/// into it, and to go when it leaves (`shown`).
pub const REVEAL: Duration = Duration::from_millis(80);

/// How much of themselves a lane's marks show a little later (`dt`),
/// having shown `was` of it and going to `to` (`REVEAL`).
pub fn shown(was: f32, to: f32, dt: Duration) -> f32 {
    let step = dt.min(FRAME).as_secs_f32() / REVEAL.as_secs_f32();
    if to > was { (was + step).min(to) } else { (was - step).max(to) }
}

/// The marks of `stops` drawn at `at` (each one's place and how
/// squeezed it is: `aims`, or on the way there).
///
/// `shown` is how much of themselves the marks show, 0 to 1: all of
/// it while the pointer is in the lane and none at rest, coming up
/// and going between (`shown`): they are the pointer's. A stop that matters whether
/// or not it is looked for -- a command that failed -- is shown
/// whatever that is. The ends are not the pointer's: they are the
/// scrollbar's, saying what is out of view as its bar says where the
/// view is, in the bar's ink -- quiet at rest, full while it is in
/// use (`paint_lane`). They are the window's the user is in (`ends`,
/// how much of themselves they show: all of it there, and elsewhere
/// what the marks show): a stack at each end of every lane on the
/// screen said the same thing a dozen times over. A stack's sliver
/// for a command that failed is in the failed tone, and is there
/// whatever window it is in, as its stop is: each sliver is for one
/// stop, the nearest the view innermost, and the outermost for all
/// the rest. Unless what failed is not to be `loud`: a quiet window's
/// (`theme::quiet_windows`), where its mark and its sliver come and
/// go with the rest.
pub fn drawn(stops: &[Beside], at: &[(f32, f32)], current: Option<usize>, height: f32, shown: f32, ends: f32, loud: bool) -> Marks {
    let shown = shown.clamp(0., 1.);
    let held = ends.clamp(0., 1.);
    let show = |s: &Beside| if s.failed && loud { 1. } else { shown };
    let Some(top) = stops.iter().map(|s| s.level).min() else { return Marks::default() };
    let mut places = Vec::with_capacity(stops.len());
    let mut marks = Vec::with_capacity(stops.len() + 2);
    // how many stops each end has swallowed, one going in a part of one
    let gone = |k: f32| ((1. - k) / 0.5).clamp(0., 1.);
    let mut ends = [0f32; 2];
    // (and which of them failed, the nearest the view first)
    let mut failed: [Vec<bool>; 2] = Default::default();
    for (&(y, k), s) in at.iter().zip(stops) {
        let side = (y >= height / 2.) as usize;
        ends[side] += gone(k);
        if gone(k) >= 0.5 {
            failed[side].push(s.failed);
        }
    }
    // (above, the last is the nearest the view)
    failed[0].reverse();
    for (i, s) in stops.iter().enumerate() {
        let (y, k) = at[i];
        places.push((y, s.failed));
        let wide = BULGE[((s.level - top) as usize).min(BULGE.len() - 1)];
        let ink = match (s.failed, current == Some(i)) {
            (_, true) => Ink::Here,
            (true, _) => Ink::Failed,
            _ => Ink::Bar,
        };
        // how much of it its end has: none beside its line, all of it
        // once it is in the stack (`slot`)
        let gone = gone(k);
        if gone < 1. && show(s) > 0.01 {
            // going in: at the end, where the sliver it is becoming
            // is (or the last of them), and smaller as it is taken
            let into = sliver((ends[(y >= height / 2.) as usize].floor() as usize).min(SLIVERS - 1));
            let y = if gone > 0. { if y < height / 2. { into } else { height - into } } else { y };
            marks.push(Mark { stop: i, y, wide: wide * (1. - gone), shape: Shape::Circle, ink, high: wide * (1. - gone), fade: show(s) });
        }
    }
    // the stop the view is in last, over its neighbours
    if let Some(at) = current.and_then(|i| marks.iter().position(|m| m.stop == i)) {
        let m = marks.remove(at);
        marks.push(m);
    }
    for (side, n) in ends.into_iter().enumerate() {
        if n <= 0.01 {
            continue;
        }
        // (`at`: so far in from this end)
        let at = |d: f32| if side == 0 { d } else { height - d };
        // (from the end in, which is how the track is cut to them)
        for i in (0..SLIVERS).rev() {
            // (the nearest the view in the full ink, each one
            // behind it fainter: they go back, towards the edge)
            let back = (n.min(SLIVERS as f32) - 1. - i as f32).clamp(0., (DEPTH.len() - 1) as f32);
            let (a, b) = (DEPTH[back.floor() as usize], DEPTH[back.ceil() as usize]);
            let there = (n - i as f32).clamp(0., 1.);
            // (whose it is: the outermost, all that are left)
            let shown = (n.min(SLIVERS as f32).ceil() as usize).max(1);
            let rank = shown.saturating_sub(1 + i);
            let bad = if i == 0 { failed[side].iter().skip(rank).any(|f| *f) } else { failed[side].get(rank).copied().unwrap_or(false) };
            // (what failed is not faint for being far back)
            let (ink, fade) = match bad {
                true if loud => (Ink::Failed, there),
                true => (Ink::Failed, there * held),
                false => (Ink::Bar, there * (a + (b - a) * back.fract()) * held),
            };
            if fade > 0.01 {
                marks.insert(0, Mark { stop: usize::MAX, y: at(sliver(i)), wide: SLIVER.0, shape: Shape::Sliver, ink, high: SLIVER.1, fade });
            }
        }
    }
    Marks { places, marks, moving: false, ends, pulsed: None }
}

/// The ripple of a stop going into a lane's end (the top one?), `phase`
/// of the way through (0 to 1): the stack there is stretched from the
/// end, the furthest in the most, and springs back.
pub fn ripple(marks: &mut Marks, top: bool, height: f32, phase: f32) {
    let by = 1. + BOUNCE * (phase.clamp(0., 1.) * std::f32::consts::PI).sin();
    for m in marks.marks.iter_mut().filter(|m| m.shape == Shape::Sliver && (m.y < height / 2.) == top) {
        m.y = if top { m.y * by } else { height - (height - m.y) * by };
    }
}

/// Has a lane's end taken a stop whole since it had `was` of them: is
/// there a ripple to make. (One coming out makes none.)
pub fn swallowed(was: f32, now: f32) -> bool {
    now.floor() > was.floor() && now >= 1.

}

/// How long a stop takes to get most of the way (all but a third) to
/// where it is going, when it glides there (`settle`).
pub const GLIDE: Duration = Duration::from_millis(70);
/// The longest a frame is taken to have been: the first move after a
/// rest is one frame's, not the rest's.
const FRAME: Duration = Duration::from_millis(34);
/// How far a stop's place must jump between two frames for it to glide
/// there and not simply be there: more than a line of text, or a row
/// of a terminal, moves by when one more is written.
pub const JUMP: f32 = 30.;

/// Stops as they are drawn now: where each is and how squeezed, and
/// whether it is gliding to its place.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Glide {
    pub at: Vec<(f32, f32)>,
    gliding: Vec<bool>,
}

/// `was` a little later (`dt`), the stops going to `aims`; and whether
/// any is gliding still.
///
/// A stop is where it belongs: on its line, or at its place in a
/// stack, and it moves as the text is scrolled because that place
/// does. Nothing is eased then -- a stop that trailed its line, or
/// swung past it, would say something of the text that is not so.
/// Only a place that jumps -- by more than `JUMP` in one frame, the
/// text scrolled a screen at once, where a stop leaves a stack for a
/// line far from it or a line for a stack -- is glided to, over a few
/// frames: what shows a stop coming on and going off. A stop that was
/// on its line and is on it still does not glide, however far the
/// line went. A new outline (other stops than `was` has) is where it
/// is at once.
pub fn settle(was: &Glide, aims: &[(f32, f32)], dt: Duration) -> (Glide, bool) {
    if was.at.len() != aims.len() {
        return (Glide { at: aims.to_vec(), gliding: vec![false; aims.len()] }, false);
    }
    let part = 1. - (-dt.min(FRAME).as_secs_f32() / GLIDE.as_secs_f32()).exp();
    let mut moving = false;
    let mut now = Glide { at: Vec::with_capacity(aims.len()), gliding: Vec::with_capacity(aims.len()) };
    for (i, &(y, k)) in aims.iter().enumerate() {
        let (wy, wk) = was.at[i];
        let on_line = k == 1. && wk == 1.;
        if !was.gliding[i] && (on_line || (y - wy).abs() <= JUMP) {
            now.at.push((y, k));
            now.gliding.push(false);
            continue;
        }
        let (ny, nk) = (wy + (y - wy) * part, wk + (k - wk) * part);
        if (ny - y).abs() < 0.5 {
            now.at.push((y, k));
            now.gliding.push(false);
        } else {
            moving = true;
            // (not quite 1 while it glides: it is not on its line yet)
            now.at.push((ny, nk.min(0.999)));
            now.gliding.push(true);
        }
    }
    (now, moving)
}

/// What of a lane whose marks are beside their lines the pointer is on:
/// a stop beside its line, a stack at an end, or neither.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Over {
    Dot(usize),
    Stack { top: bool },
    Nothing,
}

/// How near a mark the pointer is on it.
pub const REACH: f32 = 7.;

/// Is a stop squeezed `k` one of a stack, not one beside its line.
pub fn stacked(k: f32) -> bool {
    k < 0.75
}

/// What the pointer `y` down a lane `height` high is on, its stops at
/// `at` (`aims`): the nearest stop beside its line within `REACH`;
/// else a stack, anywhere from the lane's end to its front.
pub fn over(at: &[(f32, f32)], y: f32, height: f32) -> Over {
    let dot = at.iter().enumerate().filter(|(_, a)| !stacked(a.1) && a.0 >= 0. && a.0 <= height).map(|(i, a)| (i, (a.0 - y).abs())).filter(|(_, d)| *d <= REACH).min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((i, _)) = dot {
        return Over::Dot(i);
    }
    let ends = |top: bool| at.iter().filter(move |a| stacked(a.1) && (a.0 < height / 2.) == top).map(|a| a.0);
    if ends(true).fold(None, |m: Option<f32>, v| Some(m.map_or(v, |m| m.max(v)))).is_some_and(|front| y <= front + REACH) {
        return Over::Stack { top: true };
    }
    if ends(false).fold(None, |m: Option<f32>, v| Some(m.map_or(v, |m| m.min(v)))).is_some_and(|front| y >= front - REACH) {
        return Over::Stack { top: false };
    }
    Over::Nothing
}

/// The stop at the front of a stack, the one nearest the view: the
/// last of those above, the first of those below.
pub fn front(at: &[(f32, f32)], top: bool, height: f32) -> Option<usize> {
    let mut of = at.iter().enumerate().filter(|(_, a)| stacked(a.1) && (a.0 < height / 2.) == top).map(|(i, _)| i);
    if top { of.last() } else { of.next() }
}

impl Marks {
    /// The chosen stop's mark, the one the pointer is on: its own, in
    /// the accent and a little bigger. (One an end holds has no mark
    /// to be chosen.)
    pub fn chosen(&self, stop: usize) -> Option<Mark> {
        self.marks.iter().find(|m| m.stop == stop).map(|m| Mark { ink: Ink::Here, fade: 1., wide: m.wide + LIT, high: m.high + LIT, ..*m })
    }
}

/// What a lane shows: its ground, the part of the text in view (`s0` to
/// `s1` of the way through), whether it is in use, and the marks down
/// it -- a Look's ticks (`ticks`) and the place of the one the
/// selection is on, the outline's marks (`drawn`), and the stop chosen
/// from it, if one is.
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
/// the track, the bar over it, and the marks over both -- a stop or a
/// tick in the part that shows is on the bar, and is still seen there.
/// The ticks first and the stops last, the chosen one last of all. The
/// lane is acme's whatever is drawn in it: B1, B2 and B3 anywhere down
/// it.
pub fn paint_lane(window: &mut Window, bounds: Bounds<Pixels>, l: Lane) {
    let th = crate::theme::theme();
    let scale = window.scale_factor();
    let (left, top, height) = (f32::from(bounds.left()), whole(f32::from(bounds.top()), scale), f32::from(bounds.size.height));
    let (track_ink, rest, full) = th.lane_inks(l.ground);
    // the pointer in the lane: the track comes up to the bar's resting
    // ink -- darker, not wider, so it stays a hairline on its pixels --
    // which says the whole lane takes a press, not the bar alone
    let track_ink = if l.aimed { rest } else { track_ink };
    let quad = |window: &mut Window, wide: f32, y: f32, high: f32, ink: u32| {
        let (x, w) = across(left, wide, scale);
        window.paint_quad(fill(Bounds::new(point(px(x), px(top + y)), size(px(w), px(high))), rgb(ink)));
    };
    // a text that all fits has no bar: the track alone
    let span = bar(height, l.s0, l.s1, scale);
    // a stack's slivers give way to the bar: one the bar has come over
    // is not drawn, the bar being what is there, and the stack is the
    // fewer for it
    let under = |m: &Mark| m.shape == Shape::Sliver && span.is_some_and(|(y, len)| m.y + m.high / 2. > y && m.y - m.high / 2. < y + len);
    let (mut y, mut len) = track(height, scale);
    // an end that holds stops: the track ends clear of its stack, and
    // does so as soon as a sliver is there to be seen -- its ink says
    // how far back it is, not how much of it there is, and a line
    // through a faint sliver is a line through a sliver
    for m in l.marks.iter().flat_map(|m| &m.marks).filter(|m| m.shape == Shape::Sliver && !under(m)) {
        let much = (m.fade * 4.).min(1.);
        if m.y < height / 2. {
            let to = (y + (m.y + m.high / 2. + SLIVER_CLEAR - y) * much).clamp(y, y + len);
            (y, len) = (to, y + len - to);
        } else {
            let to = (y + len + (m.y - m.high / 2. - SLIVER_CLEAR - y - len) * much).clamp(y, y + len);
            len = to - y;
        }
    }
    quad(window, TRACK, y, len, track_ink);
    if let Some((y, len)) = span {
        // (round-ended, as the stops are that are its swellings)
        let (x, w) = across(left, BAR, scale);
        window.paint_quad(fill(Bounds::new(point(px(x), px(top + y)), size(px(w), px(len))), rgb(if l.used { full } else { rest })).corner_radii(px(w / 2.)));
    }
    let tick = th.look_tick();
    for &(y, high) in l.ticks {
        quad(window, TICK, y, high, tick);
    }
    if let Some((y, high)) = l.here.and_then(|at| ticks([at], height, scale).pop()) {
        quad(window, TICK, y, high, tick);
    }
    let Some(m) = l.marks else { return };
    // (stops on their way: drawn again as they go)
    if m.moving {
        window.request_animation_frame();
    }
    let axis = f32::from(bounds.left()) + SPINE;
    let shape = |window: &mut Window, shape: Shape, y: f32, wide: f32, high: f32, ink: gpui::Hsla| {
        let (y, r, h) = (f32::from(bounds.top()) + y, wide / 2., high / 2.);
        let at = Bounds::new(point(px(axis - r), px(y - h)), size(px(wide), px(high)));
        let round = match shape {
            Shape::Circle => h.min(r),
            Shape::Sliver => h.min(1.),
        };
        window.paint_quad(fill(at, ink).corner_radii(px(round)));
    };
    let ink = |ink: Ink| match ink {
        Ink::Bar => if l.used { full } else { rest },
        Ink::Here => th.accent,
        Ink::Failed => th.tone_failed,
    };
    let inked = |m: &Mark| {
        let c: gpui::Hsla = rgb(ink(m.ink)).into();
        c.opacity(m.fade)
    };
    let ground: gpui::Hsla = rgb(l.ground).into();
    for mark in m.marks.iter().filter(|m| !under(m)) {
        shape(window, mark.shape, mark.y, mark.wide, mark.high, inked(mark));
    }
    if let Some(mark) = l.chosen.and_then(|i| m.chosen(i)) {
        shape(window, mark.shape, mark.y, mark.wide + 2. * RING, mark.high + 2. * RING, ground);
        shape(window, mark.shape, mark.y, mark.wide, mark.high, inked(&mark));
    }
    // taken by reference: its mark in the accent, and a round of the
    // accent's light out from it and gone, as a row's pulse is
    if let Some((mark, v)) = m.pulsed.and_then(|(i, v)| m.chosen(i).map(|m| (m, v))) {
        let accent: gpui::Hsla = rgb(th.accent).into();
        shape(window, mark.shape, mark.y, mark.wide + 2. * PULSE * v, mark.high + 2. * PULSE * v, accent.opacity(0.45 * v));
        shape(window, mark.shape, mark.y, mark.wide, mark.high, accent);
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pointer_is_on_a_stop_beside_its_line_or_on_a_stack_or_on_neither() {
        // two above, stacked; two beside their lines; one below, stacked
        let at = [(4., 0.4), (10., 0.5), (60., 1.), (120., 1.), (196., 0.5)];
        assert_eq!(over(&at, 62., 200.), Over::Dot(2));
        assert_eq!(over(&at, 115., 200.), Over::Dot(3));
        assert_eq!(over(&at, 90., 200.), Over::Nothing);
        assert_eq!(over(&at, 0., 200.), Over::Stack { top: true });
        assert_eq!(over(&at, 15., 200.), Over::Stack { top: true });
        assert_eq!(over(&at, 30., 200.), Over::Nothing);
        assert_eq!(over(&at, 199., 200.), Over::Stack { top: false });
        // a stack's front is its stop nearest the view
        assert_eq!(front(&at, true, 200.), Some(1));
        assert_eq!(front(&at, false, 200.), Some(4));
        // no stack, nothing to be on at the lane's end
        assert_eq!(over(&at[2..4], 2., 200.), Over::Nothing);
        assert_eq!(front(&at[2..4], true, 200.), None);
    }

    #[test]
    fn marks_that_are_the_pointers_are_not_shown_at_rest_but_for_those_that_failed() {
        let stop = |y: f32, failed: bool| Beside { y, level: 1, failed };
        let h = 600.;
        // two above the view, one of them failed; two in view, one of
        // them failed; three below, none failed
        let stops = [stop(-900., false), stop(-400., true), stop(100., false), stop(300., true), stop(900., false), stop(1500., false), stop(2500., false)];
        let of = |shown: f32| drawn(&stops, &aims(&stops, h), Some(2), h, shown, 1., true);
        // at rest: the failed one in view, and no other beside a line
        let rest = of(0.);
        assert_eq!(rest.marks.iter().filter(|m| m.stop != usize::MAX).map(|m| (m.stop, m.fade)).collect::<Vec<_>>(), vec![(3, 1.)]);
        // the ends are the scrollbar's: all that is out of view, at rest
        // as with the pointer there
        let all = of(1.);
        assert_eq!((rest.ends, all.ends), ([2., 3.], [2., 3.]));
        let ends = |m: &Marks| m.marks.iter().filter(|m| m.stop == usize::MAX).map(|m| (m.y, m.ink, m.fade)).collect::<Vec<_>>();
        assert_eq!(ends(&rest), ends(&all));
        // a sliver is one stop's, the nearest the view innermost: above,
        // the failed one is the nearer, and in the failed tone, in full;
        // below, none failed
        assert_eq!(ends(&rest), vec![(h - sliver(0), Ink::Bar, DEPTH[2]), (h - sliver(1), Ink::Bar, DEPTH[1]), (h - sliver(2), Ink::Bar, 1.), (sliver(0), Ink::Bar, DEPTH[1]), (sliver(1), Ink::Failed, 1.)]);
        // the outermost sliver is for all the rest: one failed far back
        // is told by it
        let far: Vec<Beside> = (0..6).map(|i| stop(-3000. + i as f32 * 100., i == 0)).collect();
        assert_eq!(ends(&drawn(&far, &aims(&far, h), None, h, 0., 1., true)), vec![(sliver(0), Ink::Failed, 1.), (sliver(1), Ink::Bar, DEPTH[1]), (sliver(2), Ink::Bar, 1.)]);
        // in a window the user is not in, at rest: no stacks, but for
        // what failed -- and as many held as ever
        let away = drawn(&stops, &aims(&stops, h), Some(2), h, 0., 0., true);
        assert_eq!(ends(&away), vec![(sliver(1), Ink::Failed, 1.)]);
        assert_eq!(away.ends, rest.ends);
        // a quiet window's: nor what failed, at an end or beside its
        // line, until the pointer is in the lane -- then all of it
        let hush = |shown: f32| drawn(&stops, &aims(&stops, h), Some(2), h, shown, shown, false);
        assert_eq!((hush(0.).marks.len(), hush(0.).ends), (0, rest.ends));
        assert_eq!(hush(1.).marks.iter().map(|m| (m.stop, m.ink, m.fade)).collect::<Vec<_>>(), all.marks.iter().map(|m| (m.stop, m.ink, m.fade)).collect::<Vec<_>>());
        // the places are the pointer's whatever is shown
        assert_eq!(rest.places.len(), 7);
        // the pointer in the lane: the marks beside their lines too
        assert_eq!(all.marks.iter().filter(|m| m.stop != usize::MAX).map(|m| m.stop).collect::<Vec<_>>(), vec![3, 2]);
        // coming up: in part, the failed one in full
        let half = of(0.5);
        assert_eq!(half.marks.iter().filter(|m| m.stop != usize::MAX).map(|m| (m.stop, m.fade)).collect::<Vec<_>>(), vec![(3, 1.), (2, 0.5)]);
        // and it comes up over `REVEAL`, a frame at a time at the most
        assert_eq!(shown(0., 1., Duration::from_secs(5)), FRAME.as_secs_f32() / REVEAL.as_secs_f32());
        assert_eq!((shown(0.9, 1., FRAME), shown(0.1, 0., FRAME), shown(1., 1., FRAME)), (1., 0., 1.));
    }

    #[test]
    fn a_stop_in_view_is_beside_its_line_and_those_out_of_view_are_a_stack_at_each_end() {
        let stop = |y: f32, level: u8| Beside { y, level, failed: false };
        let h = 600.;
        // a hundred stops above the view, a line apart, far off; three
        // in view, one of them a line from the foot; three below
        let mut stops: Vec<Beside> = (0..100).map(|i| stop(-40_000. + i as f32 * 20., 1)).collect();
        stops.extend([stop(120., 1), stop(300., 2), stop(570., 1), stop(900., 1), stop(2000., 2), stop(9000., 1)]);
        let m = beside(&stops, Some(100), h, 2.);
        assert_eq!(m.places.len(), 106);
        let of = |i: usize| *m.marks.iter().find(|m| m.stop == i).unwrap();
        // in view: where its line is, the scrollbar's line swollen there
        // by as much as its level has it -- near the lane's end too
        assert_eq!((of(101).y, of(101).shape, of(101).wide, of(101).ink), (300., Shape::Circle, BULGE[1], Ink::Bar));
        assert_eq!((of(102).y, of(102).wide, of(102).high), (570., BULGE[0], BULGE[0]));
        // the one the view is in, in the accent
        assert_eq!((of(100).y, of(100).ink), (120., Ink::Here));
        // those out of view have no marks of their own: the three in
        // view, and each end swollen with what it has swallowed
        let stops_drawn: Vec<usize> = m.marks.iter().map(|m| m.stop).filter(|i| *i != usize::MAX).collect();
        assert_eq!(stops_drawn, [101, 102, 100]);
        let ends: Vec<Mark> = m.marks.iter().filter(|m| m.stop == usize::MAX).copied().collect();
        // a hundred above and three below: a stack of three at each
        // end, the one no bigger than the other, the foot's first
        let sl = |i: usize, top: bool| (Shape::Sliver, if top { sliver(i) } else { h - sliver(i) }, SLIVER.0, SLIVER.1);
        assert_eq!(ends.iter().map(|e| (e.shape, e.y, e.wide, e.high)).collect::<Vec<_>>(), [sl(0, false), sl(1, false), sl(2, false), sl(0, true), sl(1, true), sl(2, true)]);
        assert_eq!(m.ends, [100., 3.]);
        // where they are is still known, for the pointer: gathered at
        // the end in the lines' order
        let y = |i: usize| m.places[i].0;
        for i in 1..100 {
            assert!(y(i - 1) <= y(i));
        }
        assert!((y(0) - END).abs() < 1e-3 && y(99) < END + GAP / (1. - FOLD));
        assert!((y(105) - (h - END)).abs() < 1e-3 && y(103) < y(104) && y(103) > h - END - 2. * GAP);
        // a stop going out at the end is taken by the stack as it goes:
        // where its sliver is, smaller, and the sliver there by as much
        let going = beside(&[stop(END - GAP * 0.5, 1), stop(300., 1)], None, h, 2.);
        let (g, e) = (going.marks.iter().find(|m| m.stop == 0).unwrap(), going.marks.iter().find(|m| m.stop == usize::MAX).unwrap());
        assert!(g.y == sliver(0) && g.wide < BULGE[0] && g.wide > 0.5 && e.fade < 1. && e.fade > 0.2 && e.shape == Shape::Sliver, "{g:?} {e:?}");
        // one more taken whole is a ripple; one coming out, or going in
        // still, none
        assert!(swallowed(2.9, 3.) && swallowed(0.4, 1.2) && !swallowed(3.2, 3.9) && !swallowed(3., 2.5) && !swallowed(0., 0.5));
        // a stack: a sliver a stop, to three, from the end in
        let ends = |m: &Marks| m.marks.iter().filter(|m| m.stop == usize::MAX).map(|m| (m.shape, m.y, m.wide, m.high)).collect::<Vec<_>>();
        let above = |n: usize| (0..n).map(|i| stop(-(i as f32) * 20. - 20., 1)).chain([stop(300., 1)]).collect::<Vec<Beside>>();
        let stack = |n: usize| ends(&drawn(&above(n), &aims(&above(n), h), None, h, 1., 1., true));
        let sl = |i: usize| sl(i, true);
        assert_eq!((stack(0), stack(1), stack(2), stack(3), stack(100)), (vec![], vec![sl(0)], vec![sl(0), sl(1)], vec![sl(0), sl(1), sl(2)], vec![sl(0), sl(1), sl(2)]));
        // (closer together against the edge than nearer the view)
        assert_eq!([sliver(0), sliver(1), sliver(2)], [2., 5.5, 9.5]);
        // (and fainter the further back)
        let inks = |n: usize| drawn(&above(n), &aims(&above(n), h), None, h, 1., 1., true).marks.iter().filter(|m| m.stop == usize::MAX).map(|m| m.fade).collect::<Vec<_>>();
        assert_eq!((inks(1), inks(2), inks(3), inks(50)), (vec![1.], vec![0.6, 1.], vec![0.3, 0.6, 1.], vec![0.3, 0.6, 1.]));
        // a stop going in stretches the stack from its end, and it
        // springs back; the other end's is as it was
        let mut st = drawn(&above(100), &aims(&above(100), h), None, h, 1., 1., true);
        ripple(&mut st, true, h, 0.5);
        assert_eq!(ends(&st)[2].1, sliver(2) * (1. + BOUNCE));
        ripple(&mut st, false, h, 0.5);
        assert_eq!(ends(&st)[2].1, sliver(2) * (1. + BOUNCE));
        // a window with nothing out of view: every mark on its line,
        // the first and the last too
        let m = beside(&[stop(9., 1), stop(40., 1), stop(591., 1)], None, h, 2.);
        assert_eq!(m.places.iter().map(|p| p.0).collect::<Vec<_>>(), [9., 40., 591.]);
        assert!(m.marks.iter().all(|m| m.shape == Shape::Circle && m.wide == BULGE[0] && m.fade == 1.));
    }

    #[test]
    fn a_stop_whose_place_jumps_glides_to_it_and_one_that_moves_with_the_text_does_not() {
        let stop = |y: f32| Beside { y, level: 1, failed: false };
        let (h, frame) = (600., Duration::from_millis(16));
        // at rest: two in view, one far below
        let before = [stop(200.), stop(400.), stop(3000.)];
        let (mut g, moving) = settle(&Glide::default(), &aims(&before, h), frame);
        assert!(!moving && g.at[0].0 == 200.);
        // scrolled a little, and a line written at the foot: each is
        // where it belongs at once, on its line or in its stack
        let nudged = aims(&[stop(180.), stop(380.), stop(2980.)], h);
        let (g1, moving) = settle(&g, &nudged, frame);
        assert!(!moving && g1.at == nudged);
        // a stop goes off the top a point at a time: never behind
        let mut slow = g.clone();
        for step in 0..260 {
            let to = aims(&[stop(200. - step as f32), stop(400. - step as f32), stop(3000.)], h);
            let (next, moving) = settle(&slow, &to, frame);
            assert!(!moving && next.at == to, "step {step}");
            slow = next;
        }
        // scrolled two screens in one frame: the first two are far above
        // now and the third is in view
        let to = aims(&[stop(-1000.), stop(-800.), stop(300.)], h);
        let mut frames = 0;
        let mut last = g.at.clone();
        loop {
            let (next, moving) = settle(&g, &to, frame);
            g = next;
            frames += 1;
            if !moving {
                break;
            }
            // each on its way, between where it was and where it goes
            for i in 0..3 {
                let (a, b) = (last[i].0.min(to[i].0), last[i].0.max(to[i].0));
                assert!(g.at[i].0 >= a - 1e-3 && g.at[i].0 <= b + 1e-3, "frame {frames}, stop {i}");
            }
            last = g.at.clone();
            assert!(frames < 60, "it arrives");
        }
        assert!((6..40).contains(&frames), "seen, and soon over: {frames} frames");
        assert_eq!(g.at, to);
        // arrived, it is on its line: a screen further in one frame and
        // it is there, not after it
        let (g2, _) = settle(&g, &aims(&[stop(-1300.), stop(-1100.), stop(40.)], h), frame);
        assert_eq!(g2.at[2], (40., 1.));
        // the first move after a long rest is a frame's, not the rest's
        let (g3, moving) = settle(&g, &aims(&before, h), Duration::from_secs(60));
        assert!(moving && g3.at[0].0 < 150., "{:?}", g3.at[0]);
        // another outline is where it is at once
        assert!(!settle(&g, &aims(&before[..2], h), frame).1);
    }

    #[test]
    fn a_stop_keeps_to_its_line_until_it_meets_the_stack_and_joins_it_without_a_jump() {
        let stop = |y: f32| Beside { y, level: 1, failed: false };
        let h = 600.;
        // three stops 150 apart, scrolled up a point at a time
        let mut last: Option<Vec<f32>> = None;
        for step in 0..900 {
            let ys = [200. - step as f32, 350. - step as f32, 500. - step as f32];
            let m = beside(&ys.map(stop), None, h, 2.);
            let now: Vec<f32> = m.places.iter().map(|p| p.0).collect();
            for i in 0..3 {
                // on its line for as long as the line is in view
                if ys[i] >= END {
                    assert_eq!(now[i], ys[i], "step {step}, stop {i}");
                }
                assert!(now[i] >= END - 1e-3, "step {step}: in the lane");
            }
            // none ever jumps (a stack let out as a stop joins it moves a
            // little faster than the line for a moment), nor passes another
            if let Some(was) = &last {
                for i in 0..3 {
                    assert!((now[i] - was[i]).abs() <= 2., "step {step}, stop {i}: {} to {}", was[i], now[i]);
                }
            }
            assert!(now[0] <= now[1] && now[1] <= now[2], "step {step}: {now:?}");
            last = Some(now);
        }
        // all three off the top: a stack of three at the end
        let l = last.unwrap();
        assert!((l[0] - END).abs() < 1e-3 && l[2] < END + 2. * GAP && l[1] > l[0] + 1.4);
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
                for wide in [TRACK, BAR, TICK] {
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
}
