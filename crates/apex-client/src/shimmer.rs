//! What was just copied, said by the text itself: a band of light
//! passes through it once, from its left to its right, and is gone.
//! Nothing else about it changes -- no ring, no tint, the selection as
//! it was -- so the eye is told which text was taken and no more.
//!
//! One effect wherever something is copied: a text's selection (⌘C, the
//! 1-2-3 chord, ⌘⇧C), a terminal's, a window's path in its tag, a row of
//! an outline's lists. Each surface says where its copied text is drawn
//! (`paint`, given its rows) and the band is the same on all of them. A
//! cut has none: its text is gone. Nor has the chord's copy, 1-2-3, in
//! text that can be changed: the text is seen to go and come back, and
//! that says it. Where the chord copies and nothing shows it -- text
//! only read, a terminal, a window's path -- the band does.
//!
//! The band is laid over the glyphs, in white at a strength the theme's
//! ground sets, and not made by setting the text again in another ink:
//! a few quads a frame, the same over a text's runs, a terminal's cells
//! and a list's row. It leans, so that the rows of a region of several
//! lines are crossed one after another, the whole in one pass.
//!
//! What is taken by a reference to it -- `Addr` (⌘⇧C) on a selection or
//! a window, a row of an outline -- is not its text but its place, and
//! is said another way, by its motion and not by colour: all of it is
//! lit at once, in the band's own light, and let go (`pulsed`). Text is
//! crossed; a place pulses.

use std::time::{Duration, Instant};

use gpui::{fill, linear_color_stop, linear_gradient, point, px, size, Bounds, ContentMask, Hsla, Pixels, Window};

use apex_core::{FaceRef, ViewId, WindowId};

/// How long the band takes to cross.
pub const LAST: Duration = Duration::from_millis(480);
/// How far the band leans: to the left, by this much of a row's
/// distance down from the region's top.
const LEAN: f32 = 0.9;

/// Where what was copied is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Where {
    /// Runes of a view's text.
    Text(ViewId, usize, usize),
    /// A terminal's cells, from one to another (column, history line).
    Term(WindowId, (usize, u64), (usize, u64)),
    /// A window's path, in its tag.
    Head(WindowId),
    /// A window, by a reference to it: its whole tag.
    Bar(WindowId),
    /// What is selected in a body's PDF.
    Pdf(FaceRef),
    /// A row of an outline's lists: the entry, of which body's.
    Row(FaceRef, usize),
}

/// What was copied, and when.
#[derive(Clone, Copy, Debug)]
pub struct Copied {
    pub at: Where,
    pub since: Instant,
}

/// How far across the band is, 0 to 1, `since` the copy; none when it
/// has crossed. It starts quickly and comes to rest.
pub fn phase(since: Duration) -> Option<f32> {
    let t = since.as_secs_f32() / LAST.as_secs_f32();
    (t < 1.).then(|| 1. - (1. - t).powi(3))
}

/// The band's ink: white, as strong as the ground is light (on a dark
/// ground a little goes far, and more would be a flash).
fn light() -> Hsla {
    let bg = crate::theme::theme().body_bg;
    let (r, g, b) = ((bg >> 16 & 0xff) as f32, (bg >> 8 & 0xff) as f32, (bg & 0xff) as f32);
    let luma = (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.;
    gpui::white().opacity(if luma > 0.5 { 0.78 } else { 0.24 })
}

/// Is what was copied last a reference: pulsed, not crossed. (One
/// thing is copied at a time, and said for half a second.)
static PULSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_pulsed(on: bool) {
    PULSED.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// How strong the pulse is at `phase` (the band's, eased): up quickly
/// to its most, then down through the rest of the time.
pub fn pulse(phase: f32) -> f32 {
    // (the time itself, of which `phase` is the eased)
    let t = 1. - (1. - phase.clamp(0., 1.)).cbrt();
    let v = if t < 0.2 { t / 0.2 } else { (1. - t) / 0.8 };
    v * v * (3. - 2. * v)
}

/// What was taken by reference, at `phase`: all of `rows` lit at once
/// in the band's own light, and let go.
fn pulsed(window: &mut Window, rows: &[Bounds<Pixels>], phase: f32) {
    let ink = light();
    let ink = ink.opacity(ink.a * 0.7 * pulse(phase));
    for row in rows {
        window.paint_quad(fill(*row, ink));
    }
}

/// The band over `rows` -- where the copied text is drawn, a box a row
/// of it -- at `phase` of its crossing; or, of what was taken by
/// reference, its pulse.
pub fn paint(window: &mut Window, rows: &[Bounds<Pixels>], phase: f32) {
    if PULSED.load(std::sync::atomic::Ordering::Relaxed) {
        return pulsed(window, rows, phase);
    }
    let Some(first) = rows.first() else { return };
    let (mut l, mut r, mut t, mut b) = (first.left(), first.right(), first.top(), first.bottom());
    for x in rows {
        (l, r, t, b) = (l.min(x.left()), r.max(x.right()), t.min(x.top()), b.max(x.bottom()));
    }
    // half the band's width: of the region's, within what reads as a
    // band on a word and on a page
    let half = px((f32::from(r - l) * 0.3).clamp(18., 110.));
    let lean = (b - t) * LEAN;
    // its middle at the region's top, from before its left edge to past
    // its right, the rows under it reached later by how far it leans
    let top_x = l - half + (r - l + half * 2. + lean) * phase;
    band_at(window, rows, top_x, half, light());
}

fn band_at(window: &mut Window, rows: &[Bounds<Pixels>], top_x: Pixels, half: Pixels, ink: Hsla) {
    let Some(t) = rows.iter().map(|r| r.top()).reduce(|a, b| a.min(b)) else { return };
    let clear = ink.opacity(0.);
    for row in rows {
        let mid = top_x - (row.center().y - t) * LEAN;
        if mid + half <= row.left() || mid - half >= row.right() {
            continue;
        }
        window.with_content_mask(Some(ContentMask { bounds: *row }), |window| {
            let left = Bounds::new(point(mid - half, row.top()), size(half, row.size.height));
            let right = Bounds::new(point(mid, row.top()), size(half, row.size.height));
            window.paint_quad(fill(left, linear_gradient(90., linear_color_stop(clear, 0.), linear_color_stop(ink, 1.))));
            window.paint_quad(fill(right, linear_gradient(90., linear_color_stop(ink, 0.), linear_color_stop(clear, 1.))));
        });
    }
}

/// Words at work (a window's status, "Running"), said by their letters:
/// a band of light crosses them, again and again while the work lasts,
/// lifting their ink toward the ground they are on and letting it fall
/// -- the letters alone, not the ground. Measured from the Claude app's
/// "Running" (a screen recording at 60 frames a second, the ink of each
/// column of the word, frame by frame):
///
/// - **Every three seconds**, without stopping: the band's middle moves
///   from 0.6 of the words' width before them to 0.55 of it past them,
///   eased hard in and out (`cubic-bezier(0.78, 0, 0.22, 1)`), so it
///   waits off the words at either end, most of the time, and its
///   middle crosses them in under 0.4 s.
/// - **The band** rises in a straight line from nothing at its edges to
///   its most at its middle: a little less than half as wide as the
///   words, each side.
/// - **At its most** the ink is two thirds of the way to the ground.
///
/// All words at work move together, by the clock. Where the system asks
/// for less motion nothing moves: the words are a little lifted,
/// steadily, and that says it.
pub const WORK_EVERY: Duration = Duration::from_millis(3000);
/// Where the band's middle goes from and to, in widths of the words
/// from their left.
const WORK_FROM: f32 = -0.6;
const WORK_TO: f32 = 1.55;
/// The easing's first control point (the second its mirror).
const WORK_EASE: f32 = 0.78;
/// Half the band, in widths of the words.
const WORK_HALF: f32 = 0.47;
/// How far the ink goes toward the ground at the band's middle.
pub const WORK_LIFT: f32 = 0.66;
/// How strong the band is, steadily, where nothing may move.
const WORK_STILL: f32 = 0.35;

/// `cubic-bezier(x1, 0, 1 - x1, 1)` at `u` (0 to 1).
fn ease_in_out(x1: f32, u: f32) -> f32 {
    let x2 = 1. - x1;
    let (mut lo, mut hi) = (0f32, 1f32);
    for _ in 0..24 {
        let s = (lo + hi) / 2.;
        let x = 3. * (1. - s) * (1. - s) * s * x1 + 3. * (1. - s) * s * s * x2 + s * s * s;
        if x < u {
            lo = s;
        } else {
            hi = s;
        }
    }
    let s = (lo + hi) / 2.;
    3. * (1. - s) * s * s + s * s * s
}

/// The band over words at work `width` wide, `since` the clock's last
/// three seconds began: how strong it is (0 to 1) at `x` from their
/// left.
pub fn work_band(since: Duration, width: f32) -> impl Fn(f32) -> f32 {
    let still = crate::activity::reduce_motion();
    let u = since.as_secs_f32() % WORK_EVERY.as_secs_f32() / WORK_EVERY.as_secs_f32();
    let mid = width * (WORK_FROM + (WORK_TO - WORK_FROM) * ease_in_out(WORK_EASE, u));
    let half = (width * WORK_HALF).max(1.);
    move |x| if still { WORK_STILL } else { (1. - (x - mid).abs() / half).max(0.) }
}

/// When in the clock's three seconds the band is on words at all, from
/// and to: before and after, none of it shows, whatever their width.
fn work_shown() -> (Duration, Duration) {
    static SHOWN: std::sync::OnceLock<(Duration, Duration)> = std::sync::OnceLock::new();
    *SHOWN.get_or_init(|| {
        let every = WORK_EVERY.as_millis() as u64;
        let mid = |ms: u64| WORK_FROM + (WORK_TO - WORK_FROM) * ease_in_out(WORK_EASE, ms as f32 / every as f32);
        let on = (0..every).find(|&ms| mid(ms) > -WORK_HALF).unwrap_or(0);
        let off = (on..every).find(|&ms| mid(ms) >= 1. + WORK_HALF).unwrap_or(every);
        // (a frame's worth to spare at each end)
        (Duration::from_millis(on.saturating_sub(20)), Duration::from_millis((off + 20).min(every)))
    })
}

/// How long the band is off words at work, `since` the clock's three
/// seconds began: until it is next on them. None while it is on them.
/// It is off them nearly half the time, and nothing need be drawn for
/// it then.
pub fn work_rest(since: Duration) -> Option<Duration> {
    let (on, off) = work_shown();
    if since < on {
        Some(on - since)
    } else if since >= off {
        Some(WORK_EVERY.saturating_sub(since) + on)
    } else {
        None
    }
}

/// How many steps the band over words at work lifts their ink by.
pub const WORK_STEPS: usize = 16;

/// The ink of words at work at step `k` of the band (1 to
/// `WORK_STEPS`): `quiet`, their own, that far toward the `ground`
/// they are on.
pub fn work_ink(quiet: u32, ground: u32, k: usize) -> u32 {
    crate::text_element::mix(quiet, ground, WORK_LIFT * k as f32 / WORK_STEPS as f32)
}

/// The band crossing words at work, painted over them as they stand
/// at `at` in a row `lh` high: their ink lifted a slice at a time, each
/// slice the words drawn again in its step's ink (`lit`, a line for
/// each step: `work_ink`) and cut to the slice, between `top` and
/// `top + high`. Words on a ground filled as far as `filled` (work
/// that says how far along it is) are lifted toward the fill there
/// (`lit_in`; none, and `lit` is all of it). One painter wherever
/// words are at work -- a tag's status and a window's row in the
/// sidebar -- so the two are the one motion, by the one clock. It asks
/// for its next frame, where anything may move, while the band is on
/// words; and off them, for the frame it is next on them (`work_rest`),
/// so words at work alone do not have the window drawn at every refresh.
#[allow(clippy::too_many_arguments)]
pub fn paint_work(window: &mut Window, cx: &mut gpui::App, at: gpui::Point<Pixels>, lh: Pixels, (top, high): (Pixels, Pixels), wide: f32, lit: &[gpui::ShapedLine], lit_in: &[gpui::ShapedLine], filled: Pixels) {
    if lit.len() < WORK_STEPS {
        return;
    }
    let clock = work_clock();
    let band = work_band(clock, wide);
    const SLICE: f32 = 2.;
    let mut sx = 0.;
    while sx < wide {
        let k = (band(sx + SLICE / 2.) * WORK_STEPS as f32).round() as usize;
        if k > 0 {
            let slice = Bounds::new(point(at.x + px(sx), top), size(px(SLICE), high));
            let lit = if lit_in.len() >= WORK_STEPS && slice.center().x < filled { lit_in } else { lit };
            window.with_content_mask(Some(ContentMask { bounds: slice }), |window| {
                let _ = lit[k.min(WORK_STEPS) - 1].paint(at, lh, gpui::TextAlign::Left, None, window, cx);
            });
        }
        sx += SLICE;
    }
    if !crate::activity::reduce_motion() {
        match work_rest(clock) {
            None => window.request_animation_frame(),
            Some(rest) => crate::text_element::draw_again_at(window, std::time::Instant::now() + rest),
        }
    }
}

/// Where the clock is in its three seconds, for every word at work.
pub fn work_clock() -> Duration {
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0) % WORK_EVERY.as_millis();
    Duration::from_millis(ms as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As the Claude app's "Running" was measured: where in its three
    /// seconds the band's middle crosses the words, how long its light
    /// is on them, and how it comes to a letter at their start.
    #[test]
    fn the_band_over_words_at_work_crosses_them_as_measured() {
        let mid = |ms: u64| {
            let u = ms as f32 / WORK_EVERY.as_millis() as f32;
            WORK_FROM + (WORK_TO - WORK_FROM) * ease_in_out(WORK_EASE, u)
        };
        let over: Vec<u64> = (0..3000).filter(|&ms| (0. ..=1.).contains(&mid(ms))).collect();
        let (a, b) = (over[0], *over.last().unwrap());
        // (measured: from 1.30 s to 1.68 s)
        assert!((1250..1360).contains(&a) && (1640..1740).contains(&b) && (340..420).contains(&(b - a)), "{a}..{b}");
        // off the words for more than half the time
        let on = (0..3000).filter(|&ms| (-WORK_HALF..1. + WORK_HALF).contains(&mid(ms))).count();
        assert!(on < 1600, "{on} ms on the words");
        // the first letter: a quarter lit 0.3 s before its most, half 0.15 s
        let first = |ms: u64| (1. - mid(ms).abs() / WORK_HALF).max(0.);
        let top = (0..3000).max_by(|&x, &y| first(x).total_cmp(&first(y))).unwrap();
        let since = |level: f32| top - (0..top).find(|&ms| first(ms) > level).unwrap();
        assert!((250..360).contains(&since(0.25)) && (125..190).contains(&since(0.5)), "{} {}", since(0.25), since(0.5));
        // a band of straight sides, at its most in its middle
        let band = work_band(Duration::from_millis(1500), 100.);
        let m = mid(1500) * 100.;
        assert!((band(m) - 1.).abs() < 1e-3 && (band(m + 23.5) - 0.5).abs() < 0.02 && band(m + 48.) == 0.);
    }

    /// Nothing is drawn for the band while it is off the words: it is
    /// off them wherever it is said to rest, however wide they are, and
    /// it rests nearly half of the time.
    #[test]
    fn the_band_rests_only_where_none_of_it_shows() {
        let mut rested = 0;
        for ms in 0..3000u64 {
            let since = Duration::from_millis(ms);
            let Some(rest) = work_rest(since) else { continue };
            rested += 1;
            for wide in [3f32, 40., 400.] {
                let band = work_band(since, wide);
                assert!((0..=wide as usize).all(|x| band(x as f32) == 0.), "lit at {ms} ms, {wide} wide");
            }
            // and what it waits for is the band come back
            let then = (since + rest).as_millis() as u64 % 3000;
            assert!(work_rest(Duration::from_millis(then)).is_none(), "{ms} ms waits until {then}");
        }
        assert!(rested > 1350, "{rested} ms of rest");
    }

    #[test]
    fn a_pulse_comes_up_quickly_and_goes_down_slowly() {
        let at = |ms: u64| phase(Duration::from_millis(ms)).map(pulse).unwrap();
        assert_eq!(at(0), 0.);
        assert!(at(96) > 0.99, "at its most a fifth of the way: {}", at(96));
        assert!(at(48) > 0.3 && at(250) < at(96) && at(400) < at(250) && at(470) < 0.01);
    }

    #[test]
    fn the_band_crosses_once_quickly_at_first_and_is_gone() {
        let at = |ms: u64| phase(Duration::from_millis(ms));
        assert_eq!(at(0), Some(0.));
        let (a, b, c) = (at(120).unwrap(), at(240).unwrap(), at(470).unwrap());
        assert!(0. < a && a < b && b < c && c < 1.);
        assert!(a > 0.25 * 1.5, "quick at first: {a}");
        assert!(c > 0.99, "at rest by the end: {c}");
        assert_eq!(at(480), None);
        assert_eq!(at(5000), None);
    }
}
