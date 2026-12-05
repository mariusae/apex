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

/// The band over `rows`, `phase` of its way across them, in `ink`.
fn band(window: &mut Window, rows: &[Bounds<Pixels>], phase: f32, ink: Hsla) {
    let Some(first) = rows.first() else { return };
    let (mut l, mut r, mut t, mut b) = (first.left(), first.right(), first.top(), first.bottom());
    for x in rows {
        (l, r, t, b) = (l.min(x.left()), r.max(x.right()), t.min(x.top()), b.max(x.bottom()));
    }
    let half = px((f32::from(r - l) * 0.3).clamp(18., 110.));
    let lean = (b - t) * LEAN;
    band_at(window, rows, l - half + (r - l + half * 2. + lean) * phase, half, ink);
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

/// How long between one crossing of a name at work and the next, and
/// how much of that the band takes to cross: slow, and most of the
/// time at rest, so that several windows at work are not a room full
/// of motion.
const WORK_EVERY: Duration = Duration::from_millis(2400);
const WORK_CROSS: f32 = 0.55;
/// How strong the band over a name at work is, of a copy's.
const WORK_LIGHT: f32 = 0.6;

/// A window at work, said by its name (`rows`, where it is drawn): a
/// band of light crosses it, and again, for as long as the work lasts
/// -- the copy's band, slower and fainter. All names move together, by
/// the clock. Where the system asks for less motion nothing moves: the
/// name is lit, steadily, and that says it.
pub fn working(window: &mut Window, rows: &[Bounds<Pixels>]) {
    if rows.is_empty() {
        return;
    }
    let ink = light();
    let ink = ink.opacity(ink.a * WORK_LIGHT);
    if crate::activity::reduce_motion() {
        for row in rows {
            window.paint_quad(fill(*row, ink.opacity(ink.a * 0.5)));
        }
        return;
    }
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0) % WORK_EVERY.as_millis();
    let t = ms as f32 / WORK_EVERY.as_millis() as f32 / WORK_CROSS;
    if t < 1. {
        // (evenly across: it is not arriving anywhere)
        band(window, rows, t, ink);
    }
    window.request_animation_frame();
}

#[cfg(test)]
mod tests {
    use super::*;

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
