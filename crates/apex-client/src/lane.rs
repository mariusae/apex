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
//! Over them, the marks: an outline's stops, circles (`outline::stops`),
//! and the places a Look's word is, ticks -- short lines across the
//! track, in B3's ink. The two differ in shape as well as in ink, since
//! the reader may not have the hue to tell them by. The one the
//! selection is on is as wide as the lane.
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

/// What a lane shows: its ground, the part of the text in view (`s0` to
/// `s1` of the way through), whether it is in use, and the marks down
/// it -- an outline's stops (`outline::stops`), a Look's ticks (`ticks`)
/// and the place of the one the selection is on.
pub struct Lane<'a> {
    pub ground: u32,
    pub s0: f32,
    pub s1: f32,
    pub used: bool,
    /// The pointer is in the lane (or its outline is out): a press here
    /// scrolls, and the track says so, darker.
    pub aimed: bool,
    pub stops: &'a [(f32, f32, u32, f32)],
    pub ticks: &'a [(f32, f32)],
    pub here: Option<f32>,
}

/// A body's scrollbar, in its lane down its left (`bounds`, the body's):
/// the track, the bar over it, and the marks over both -- a stop or a
/// tick in the part that shows is on the bar, and is still seen there.
/// The ticks first and the stops last: a stop is what the pointer goes
/// to. The lane is acme's whatever is drawn in it: B1, B2 and B3
/// anywhere down it.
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
    let (y, len) = track(height, scale);
    quad(window, TRACK, y, len, track_ink);
    // a text that all fits has no bar: the track alone
    if let Some((y, len)) = bar(height, l.s0, l.s1, scale) {
        quad(window, BAR, y, len, if l.used { full } else { rest });
    }
    let tick = th.look_tick();
    for &(y, high) in l.ticks {
        quad(window, TICK, y, high, tick);
    }
    if let Some((y, high)) = l.here.and_then(|at| ticks([at], height, scale).pop()) {
        quad(window, HERE, y, high, tick);
    }
    for &(at, d, hue, alpha) in l.stops {
        let y = bounds.top() + px(place(height, at));
        let dot = Bounds::new(point(bounds.left() + px(SPINE - d / 2.), y - px(d / 2.)), size(px(d), px(d)));
        window.paint_quad(fill(dot, rgb(hue).opacity(alpha)).corner_radii(px(d / 2.)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
