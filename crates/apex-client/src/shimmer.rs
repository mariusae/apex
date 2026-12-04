//! What was just copied, said by the text itself: a band of light
//! passes through it once, from its left to its right, and is gone.
//! Nothing else about it changes -- no ring, no tint, the selection as
//! it was -- so the eye is told which text was taken and no more.
//!
//! One effect wherever something is copied: a text's selection (⌘C, the
//! 1-2-3 chord, ⌘⇧C), a terminal's, a window's path in its tag, a row of
//! an outline's lists. Each surface says where its copied text is drawn
//! (`paint`, given its rows) and the band is the same on all of them. A
//! cut has none: its text is gone.
//!
//! The band is laid over the glyphs, in white at a strength the theme's
//! ground sets, and not made by setting the text again in another ink:
//! a few quads a frame, the same over a text's runs, a terminal's cells
//! and a list's row. It leans, so that the rows of a region of several
//! lines are crossed one after another, the whole in one pass.
//!
//! What is taken by a reference to it -- `Addr` (⌘⇧C) on a selection or
//! a window, a row of an outline -- is not its text but its place, and
//! is said another way, by shape and not by colour: a line is drawn
//! round it, from its left to its right in the same time, and fades
//! (`trace`). Text is crossed; a place is traced.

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

/// Is what was copied last a reference: traced, not crossed. (One
/// thing is copied at a time, and said for half a second.)
static TRACED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_traced(on: bool) {
    TRACED.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// The pieces of the line round `rows` (boxes one under another, a
/// region of text's): each box's four sides `pen` thick, less what of
/// its top and bottom lies along the box above and below it.
pub fn outline(rows: &[(f32, f32, f32, f32)], pen: f32) -> Vec<(f32, f32, f32, f32)> {
    let mut out = Vec::new();
    for (i, &(l, t, r, b)) in rows.iter().enumerate() {
        out.push((l, t, l + pen, b));
        out.push((r - pen, t, r, b));
        // a side along the next box is drawn where that box is not
        let mut side = |y0: f32, other: Option<&(f32, f32, f32, f32)>| {
            let (ol, or) = other.filter(|o| o.0 < r && o.2 > l).map_or((r, r), |o| (o.0.max(l), o.2.min(r)));
            if ol > l {
                out.push((l, y0, ol + if ol < r { pen } else { 0. }, y0 + pen));
            }
            if or < r {
                out.push((or - pen, y0, r, y0 + pen));
            }
        };
        side(t, i.checked_sub(1).and_then(|k| rows.get(k)));
        side(b - pen, rows.get(i + 1));
    }
    out
}

/// The line round `rows` at `phase`: drawn as far as the band would
/// have crossed, then fading where it is.
fn trace(window: &mut Window, rows: &[Bounds<Pixels>], phase: f32) {
    let Some(first) = rows.first() else { return };
    let (mut l, mut r, mut t, mut b) = (first.left(), first.right(), first.top(), first.bottom());
    for x in rows {
        (l, r, t, b) = (l.min(x.left()), r.max(x.right()), t.min(x.top()), b.max(x.bottom()));
    }
    let lean = (b - t) * LEAN;
    // drawn in the first part of the time, faded in the rest
    let drawn = (phase / 0.8).min(1.);
    let fade = ((1. - phase) / 0.2).clamp(0., 1.);
    let head = l + (r - l + lean) * drawn;
    let ink = gpui::rgb(crate::theme::theme().text);
    let ink = Hsla::from(ink).opacity(0.6 * fade);
    let boxes: Vec<(f32, f32, f32, f32)> = rows.iter().map(|x| (x.left().into(), x.top().into(), x.right().into(), x.bottom().into())).collect();
    for (x0, y0, x1, y1) in outline(&boxes, 1.5) {
        // (leaning as the band does: the rows under are reached later)
        let reach = head - (px((y0 + y1) / 2.) - t) * LEAN;
        let x1 = px(x1).min(reach);
        if x1 > px(x0) {
            window.paint_quad(fill(Bounds::from_corners(point(px(x0), px(y0)), point(x1, px(y1))), ink));
        }
    }
}

/// The band over `rows` -- where the copied text is drawn, a box a row
/// of it -- at `phase` of its crossing; or, of what was taken by
/// reference, the line round them.
pub fn paint(window: &mut Window, rows: &[Bounds<Pixels>], phase: f32) {
    if TRACED.load(std::sync::atomic::Ordering::Relaxed) {
        return trace(window, rows, phase);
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
    let (ink, clear) = (light(), light().opacity(0.));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_round_a_region_goes_round_all_of_it_and_not_between_its_rows() {
        // one box: its four sides
        assert_eq!(outline(&[(0., 0., 100., 20.)], 1.).len(), 4);
        // a selection of three rows: from mid-row, a whole row, to mid-row
        let o = outline(&[(40., 0., 100., 20.), (0., 20., 100., 40.), (0., 40., 60., 60.)], 1.);
        // nothing is drawn across where two rows meet and both are
        assert!(!o.iter().any(|&(x0, y0, x1, y1)| y1 - y0 <= 1. && (19. ..=21.).contains(&y0) && x0 < 70. && x1 > 70.), "{o:?}");
        // the step at the first row's start, and at the last row's end
        assert!(o.iter().any(|&(x0, y0, x1, _)| y0 == 20. && x0 == 0. && (40. ..=41.).contains(&x1)), "{o:?}");
        assert!(o.iter().any(|&(x0, y0, x1, _)| y0 == 39. && (59. ..=60.).contains(&x0) && x1 == 100.), "{o:?}");
        // the top of the first and the bottom of the last, whole
        assert!(o.contains(&(40., 0., 100., 1.)) && o.contains(&(0., 59., 60., 60.)));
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
