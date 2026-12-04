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

/// The band over `rows` -- where the copied text is drawn, a box a row
/// of it -- at `phase` of its crossing.
pub fn paint(window: &mut Window, rows: &[Bounds<Pixels>], phase: f32) {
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
