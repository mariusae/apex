//! A gpui element that paints one acme text (a tag or a body) straight from
//! the core's state: only the visible lines are shaped, and the geometry
//! is recorded on the app so mouse events map to rune offsets.

use std::cell::RefCell;
use std::sync::Arc;

use gpui::{
    fill, font, point, px, relative, size, App, AvailableSpace, Bounds, ContentMask, Element, ElementId,
    Entity, Font, FontId, GlobalElementId, GlyphId, Hsla, InspectorElementId, IntoElement, LayoutId,
    LineLayout, Pixels, Point, Rgba, SharedString, Size, Style, TextRun, Window, WrapBoundary, WrappedLine,
    WrappedLineLayout,
};

use apex_core::{Text, ViewId};

use crate::app::{Acme, HlKind, Kind};

pub(crate) mod diffs;
pub use diffs::{target as diff_target, DiffSrc, Expand as DiffExpand, Message as DiffMessage};

pub const SCROLLWID: f32 = 12.;
pub const MARGIN: f32 = 16.; // Scrollwid + Scrollgap
/// How far in from a card's left its handle's dot is, and down its body
/// the scrollbar's track and bar: one axis, the handle over the bar, as
/// acme has its box over its scrollbar.
pub const SPINE: f32 = 7.5;
/// A body's scrollbar's lane, down its left under the handle: the room
/// before its text, short of it (`MARGIN`). B1 B2 B3 in it are acme's
/// scrollbar; what is drawn in it is `lane`'s.
pub const LANE: f32 = SPINE * 2.;

/// acme's `maxtab`: tab stops this many widths of '0' apart, unless a
/// window's `Tab` says otherwise (its body's; a tag's are always this).
pub const TABSTOP: usize = 4;

// acme's colours live in theme.rs (the light theme), with the dark
// theme beside them.
/// `a` towards `b` by `t` (0..1), per channel.
/// `a` taken `t` of the way to `b`.
pub fn blend(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let (a, b) = (gpui::Rgba::from(a), gpui::Rgba::from(b));
    let l = |x: f32, y: f32| x + (y - x) * t;
    gpui::Rgba { r: l(a.r, b.r), g: l(a.g, b.g), b: l(a.b, b.b), a: l(a.a, b.a) }.into()
}

pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |shift: u32| {
        let x = ((a >> shift) & 0xff) as f32;
        let y = ((b >> shift) & 0xff) as f32;
        ((x + (y - x) * t).round().clamp(0.0, 255.0) as u32) << shift
    };
    ch(16) | ch(8) | ch(0)
}

pub fn rgb(hex: u32) -> Hsla {
    Rgba::from(gpui::rgb(hex)).into()
}

pub struct Palette {
    pub bg: Hsla,
    pub sel: Hsla,
}

/// The ground the windows stand on: what shows between them (they are
/// cards on it), under the column tags and the top row. A step below the
/// tags in light, below the paper in dark.
/// A tag's line, a little taller than a body's: the text's ink centred
/// in it (`ink_lift`), as much air over the ascenders as under the
/// descenders, and enough of it that a folded window's card (the line
/// less the card's inset top and bottom) still has some round its text.
/// The tiling's font height (a tag's, a column tag's, the top row's) is
/// this.
pub const TAG_PAD: f32 = 6.;

pub fn tag_line_height() -> Pixels {
    font_for(false).line_height + px(TAG_PAD)
}

/// A tag's rows, one under the other: a body's line apart. The pad that
/// makes a tag's line taller is the card's, over and under its rows (the
/// paint centres them in the room it has), not between them -- a tag
/// wrapped to two rows is not two tags' worth of air. What is drawn the
/// height of a tag's line (its handle's box, a selection, a sweep, a
/// pill) still is, reaching half the pad past its row each way
/// (`TAG_PAD` even, so a whole number of pixels): a one-row tag is drawn
/// as it always was.
pub fn tag_row_height() -> Pixels {
    font_for(false).line_height
}

/// The radius of a card's corners (a window on the ground).
pub const CARD_RADIUS: f32 = 7.;
/// How far a folded window's tag is taken back toward the ground its
/// card is on, while it is quiet (`Source::calm`).
const FOLDED_BACK: f32 = 0.12;
/// How far before the head's end (the middle of its divider's cell)
/// the lighter ground the user's words are on begins: room in it
/// before the first of them, the corner it begins with turned by then.
const HEAD_LEAD: f32 = 3.;


/// The icons: apex's verbs in a window's tag (`Node::window_verbs`), each
/// on one em space with its icon painted over it (B1 or B2 on one runs
/// it), a status's state, the session's directory's mark. All of them
/// are `icons`'s, with every other icon the client draws.
pub use crate::icons::{index as icon_index, verb_command, COPIED, HERE, OPEN_OUT};

/// The icon a status in `state` is drawn with (none for idle), as an
/// index in `icons::ICONS`.
pub fn status_icon(state: apex_core::status::State, kind: Option<apex_core::status::Kind>) -> Option<usize> {
    use apex_core::status::{Kind, State};
    let name = match (state, kind) {
        (State::Idle, _) => return None,
        (State::Working, _) => "status:working",
        (State::Done, _) => "status:done",
        (State::Blocked, Some(Kind::Question)) => "status:question",
        (State::Blocked, Some(Kind::Auth)) => "status:lock",
        (State::Blocked, _) => "status:hand",
        (State::Error, _) => "status:error",
    };
    Some(icon_index(name))
}

/// A window's status as its tag draws it, on a pill at the right of its
/// first row: what it says, whether it wants the user (`activity::
/// Look::wants`), and before its words how its work stands, as every
/// other place says it -- the three dots while it works (`icon`, still
/// here: the handle's arc beside it is what moves), a dot in its tone
/// when it wants the user (`tone`), nothing once seen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StatusChip {
    pub text: String,
    pub asks: bool,
    pub icon: Option<usize>,
    pub tone: Option<crate::activity::Tone>,
}

impl StatusChip {
    /// The pill of a place whose status says `text` and whose work
    /// stands as `look`.
    pub fn of(text: String, look: Option<crate::activity::Look>) -> StatusChip {
        let working = matches!(look, Some(crate::activity::Look::Working(_)));
        StatusChip { text, asks: look.is_some_and(|l| l.wants()), icon: working.then(|| icon_index("status:working")), tone: look.and_then(|l| l.tone()) }
    }
}

/// A B2/B3 sweep's corners, and the pill's under what a click would take:
/// a chat app's link's, a little rounder than the selection's.
const SWEEP_RADIUS: f32 = 4.;

/// How much of the tag a label's chip leaves (the rest the secondary ink).
pub const LABEL_CHIP: f32 = 0.86;

/// The em space a verb's icon stands on.
const ICON_CELL: char = '\u{2003}';

/// The box of an icon beside a tag's text `text` high, in a row with
/// `room` for it from top to bottom: its drawing's own size where that is
/// near (`icons::fit` -- 16 beside text of 14 is a point past its em
/// each side, into the space that follows every icon), never taller than
/// the room when the row is squeezed.
fn icon_side(text: Pixels, room: Pixels) -> Pixels {
    px(crate::icons::fit(f32::from(text)).min(f32::from(room).floor().max(1.)))
}

pub fn ground(t: &crate::theme::Theme) -> u32 {
    t.ground_in(crate::theme::is_dark())
}

pub fn palette(kind: Kind) -> Palette {
    let t = crate::theme::theme();
    match kind {
        Kind::Body => Palette { bg: rgb(t.body_bg), sel: rgb(t.body_sel) },
        _ => Palette { bg: rgb(t.tag_bg), sel: rgb(t.tag_sel) },
    }
}

/// A window's handle, as a Mac app marks a document: a small circle,
/// hollow when nothing in the window is the user's and not yet where it
/// is to go, filled when something is -- edits a file has not had, a
/// prompt not sent (`Node::window_unsaved`) -- and gold when the file
/// has also changed on disk since. That is all a tag's handle says: its
/// shape, and its fill. How the window's work stands is said elsewhere
/// in the tag: its name shimmers while it works, and what wants the
/// user is on a pill at its right.
///
/// Where a handle stands alone, with no name beside it to move -- down
/// a column put away, on a sketch's tile -- it carries the work too:
/// an arc turning round it, a halo while a notification waits.
/// The handle is acme's layout box all the same: B1, B2 and B3 on it do
/// what they always have.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dot {
    /// Dirty or stale: the circle filled.
    pub fill: Option<u32>,
    /// The circle's ring: the secondary ink, of a clean one.
    pub ring: Option<u32>,
    /// Working: the arc turning -- or, the work saying how far along it
    /// is (`at`, in percent), the circle round the handle filled that far.
    pub spin: Option<u32>,
    pub at: Option<u8>,
    /// Notified, this long ago (seconds, as this client first saw it): a
    /// ring ripples out of the handle and leaves a pale halo round it,
    /// there while the notification waits (`paint_note`).
    pub note: Option<f32>,
}

impl Dot {
    /// How far along the work is, when it says (only while it works).
    pub fn at(self, at: Option<u8>) -> Dot {
        Dot { at: at.filter(|_| self.spin.is_some()), ..self }
    }
}

pub fn dot(th: &crate::theme::Theme, stale: bool, dirty: bool, working: bool, note: Option<f32>) -> Dot {
    let fill = if stale {
        Some(th.stale)
    } else if dirty {
        Some(th.dirty)
    } else {
        None
    };
    Dot {
        fill,
        ring: fill.is_none().then_some(th.text_dim),
        spin: working.then_some(th.accent),
        note,
        at: None,
    }
}

/// The circle's radius, and the ring's round a filled one, and the arc's.
const DOT_R: f32 = 3.75;
const RING_R: f32 = 5.;
const SPIN_R: f32 = 5.25;

/// A notification round a handle: as it comes, a disc grows out of the
/// handle with a ring at its edge, the ring fading as the disc reaches
/// its size, and a fainter ring ripples on past it; then the disc stays,
/// a pale halo, until the notification goes. `age` in seconds.
const HALO_R: f32 = 8.5;
const PING_IN: f32 = 0.55;
const PING_OUT: f32 = 0.9;

pub fn paint_note(window: &mut Window, age: f32, c: Point<Pixels>) {
    let th = crate::theme::theme();
    let ink = rgb(th.accent);
    let circle = |r: f32| Bounds::new(point(c.x - px(r), c.y - px(r)), size(px(2. * r), px(2. * r)));
    let ease = |t: f32| 1. - (1. - t.clamp(0., 1.)).powi(3);
    let (halo, rim) = th.halo(crate::theme::is_dark());
    let k = (age / PING_IN).clamp(0., 1.);
    let r = RING_R + (HALO_R - RING_R) * ease(k);
    window.paint_quad(fill(circle(r), ink.opacity(halo * ease(k))).corner_radii(px(r)));
    // the halo's rim, what is seen of so pale a disc: it comes as the
    // ping's ring goes
    if rim > 0. {
        window.paint_quad(gpui::quad(circle(r), px(r), gpui::transparent_black(), px(1.), ink.opacity(rim * ease(k)), gpui::BorderStyle::Solid));
    }
    let ring = |window: &mut Window, r: f32, a: f32| {
        window.paint_quad(gpui::quad(circle(r), px(r), gpui::transparent_black(), px(1.5), ink.opacity(a), gpui::BorderStyle::Solid));
    };
    if k < 1. {
        ring(window, r, 0.9 * (1. - k));
    }
    let k2 = (age - PING_IN) / PING_OUT;
    if (0. ..1.).contains(&k2) {
        ring(window, HALO_R + 6. * ease(k2), 0.5 * (1. - k2));
    }
    if age < PING_IN + PING_OUT {
        window.request_animation_frame();
    }
}

pub fn paint_dot(window: &mut Window, d: &Dot, c: Point<Pixels>) {
    if let Some(age) = d.note {
        paint_note(window, age, c);
    }
    let circle = |r: f32| Bounds::new(point(c.x - px(r), c.y - px(r)), size(px(2. * r), px(2. * r)));
    let round = |r: f32| px(r);
    if let Some(f) = d.fill {
        window.paint_quad(fill(circle(DOT_R), rgb(f)).corner_radii(round(DOT_R)));
    }
    if let Some(ring) = d.ring {
        window.paint_quad(gpui::quad(circle(DOT_R), round(DOT_R), gpui::transparent_black(), px(1.25), rgb(ring), gpui::BorderStyle::Solid));
    }
    if let Some(ink) = d.spin {
        // (turning wherever it is drawn, a folded column's handles
        // too: `paint_spinner` asks for its own next frame)
        paint_work(window, c, SPIN_R, 1.5, rgb(ink), d.at);
    }
}

/// Work round a handle: the arc turning (`paint_spinner`) while it does
/// not say how far along it is; when it does, the circle filled that far,
/// clockwise from the top, over a faint whole one -- as a download's ring.
pub fn paint_work(window: &mut Window, c: Point<Pixels>, r: f32, width: f32, ink: Hsla, at: Option<u8>) {
    let Some(at) = at else {
        paint_spinner(window, c, r, width, ink);
        return;
    };
    let ring = |window: &mut Window, color: Hsla| {
        let b = Bounds::new(point(c.x - px(r), c.y - px(r)), size(px(2. * r), px(2. * r)));
        window.paint_quad(gpui::quad(b, px(r), gpui::transparent_black(), px(width), color, gpui::BorderStyle::Solid));
    };
    ring(window, ink.opacity(0.25));
    let part = f32::from(at.min(100)) / 100.;
    if part >= 1. {
        ring(window, ink);
        return;
    }
    if part <= 0. {
        return;
    }
    // (the ring's stroke is inside its bounds; the arc's centred on its
    // radius: the same circle, the arc's drawn half a stroke in)
    let rr = r - width / 2.;
    let a0 = -std::f32::consts::FRAC_PI_2;
    let a1 = a0 + part * std::f32::consts::TAU;
    let at_ = |a: f32| point(c.x + px(rr * a.cos()), c.y + px(rr * a.sin()));
    let mut p = gpui::PathBuilder::stroke(px(width));
    p.move_to(at_(a0));
    p.arc_to(point(px(rr), px(rr)), px(0.), part > 0.5, true, at_(a1));
    if let Ok(path) = p.build() {
        window.paint_path(path, ink);
    }
}

/// A spinner's frames: a little under two refreshes of a 60 Hz display
/// apart, so every other one of those is its, and about thirty a second
/// of a faster display's.
const SPIN_FRAME: std::time::Duration = std::time::Duration::from_millis(25);

thread_local! {
    /// When each window is next to be drawn again by `draw_again_at`:
    /// the soonest of what was asked, one wait at a time.
    static DRAW_AGAIN: RefCell<std::collections::HashMap<gpui::WindowId, std::time::Instant>> = RefCell::new(Default::default());
}

/// The view being painted drawn again at `at`, or at the first refresh
/// after it -- for what changes by the clock but not at every refresh (a
/// spinner; a scrollbar's bar, back in its rest ink a moment after its
/// text stops). A time
/// already come is the next frame (`request_animation_frame`). Asked
/// again before it comes, the sooner time stands: the frame it brings
/// asks again for whatever is still to come.
pub fn draw_again_at(window: &Window, at: std::time::Instant) {
    if at <= std::time::Instant::now() {
        window.request_animation_frame();
        return;
    }
    let id = window.window_handle().window_id();
    let sooner = DRAW_AGAIN.with(|d| {
        let mut d = d.borrow_mut();
        let sooner = d.get(&id).is_none_or(|due| at < *due);
        if sooner {
            d.insert(id, at);
        }
        sooner
    });
    if sooner {
        await_frame(window, id, window.current_view(), at);
    }
}

/// Each refresh looked at until `at` has come (no frame drawn for the
/// looking), then `view` drawn again -- unless a sooner time has been
/// asked for since, whose wait this one gives way to.
fn await_frame(window: &Window, id: gpui::WindowId, view: gpui::EntityId, at: std::time::Instant) {
    window.on_next_frame(move |window, cx| {
        if DRAW_AGAIN.with(|d| d.borrow().get(&id) != Some(&at)) {
            return;
        }
        if std::time::Instant::now() < at {
            await_frame(window, id, view, at);
            return;
        }
        DRAW_AGAIN.with(|d| d.borrow_mut().remove(&id));
        cx.notify(view);
    });
}

/// Material's spinner (Google's): an arc of radius `r` round `c` whose
/// head races round ahead and whose tail then catches it up, the whole
/// turning the while. It asks for its next frame itself, so it turns
/// wherever it is drawn, not only when something else has the window
/// drawn again -- thirty times a second (`SPIN_FRAME`), not at every
/// refresh: each frame of it is the whole window's.
pub fn paint_spinner(window: &mut Window, c: Point<Pixels>, r: f32, width: f32, ink: Hsla) {
    draw_again_at(window, std::time::Instant::now() + SPIN_FRAME);
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|t| t.as_millis()).unwrap_or(0);
    let (tail, head) = hare(ms);
    // the whole of it turning once in two seconds, under the chase
    let turn = (ms % 2000) as f32 / 2000.;
    let angle = |f: f32| (turn + f) * std::f32::consts::TAU;
    let (a0, a1) = (angle(tail), angle(head));
    let at = |a: f32| point(c.x + px(r * a.cos()), c.y + px(r * a.sin()));
    let mut p = gpui::PathBuilder::stroke(px(width));
    p.move_to(at(a0));
    p.arc_to(point(px(r), px(r)), px(0.), a1 - a0 > std::f32::consts::PI, true, at(a1));
    if let Ok(path) = p.build() {
        window.paint_path(path, ink);
    }
    // round ends, as the spinner's are
    let w = width / 2.;
    for a in [a0, a1] {
        let e = at(a);
        window.paint_quad(fill(Bounds::new(point(e.x - px(w), e.y - px(w)), size(px(width), px(width))), ink).corner_radii(px(w)));
    }
}

/// Material's spinner's chase, `ms` into it: where its tail and head are,
/// as parts of the way round. Every 1.5 s the head runs ahead to three
/// quarters of the circle (the hare), then the tail catches up with it
/// (the tortoise), each eased in and out -- the dash of a circle 20 round
/// going `1,150` → `90,150` offset −35 → offset −124, as CSS draws it.
fn hare(ms: u128) -> (f32, f32) {
    const C: f32 = 125.66; // 2π·20
    let t = (ms % 1500) as f32 / 1500.;
    let (tail, len) = if t < 0.5 {
        let u = ease_in_out(t / 0.5);
        (35. * u, 1. + 89. * u)
    } else {
        let u = ease_in_out((t - 0.5) / 0.5);
        (35. + 89. * u, 90.)
    };
    (tail / C, (tail + len).min(C) / C)
}

/// CSS's `ease-in-out`, `cubic-bezier(.42, 0, .58, 1)`, at `x`.
fn ease_in_out(x: f32) -> f32 {
    let bez = |t: f32, p1: f32, p2: f32| 3. * (1. - t) * (1. - t) * t * p1 + 3. * (1. - t) * t * t * p2 + t * t * t;
    // the curve's t for x, by bisection: x rises with t
    let (mut lo, mut hi) = (0f32, 1f32);
    for _ in 0..20 {
        let mid = (lo + hi) / 2.;
        if bez(mid, 0.42, 0.58) < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    bez((lo + hi) / 2., 0., 1.)
}

/// A drag grip, two columns of three dots: a column's box, and the
/// session's.
/// Whose caret is gliding: a text's (its view) or a terminal's (its window).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CaretKey {
    View(ViewId),
    Term(apex_core::WindowId),
}

/// The keys' caret on its way (View ▸ Smooth Cursor): from where it was
/// drawn to where it is now, since `at`; `frame` is what the text stood
/// in -- the element's place and how far it was scrolled -- and when that
/// changes the caret goes with the text at once, not on its own.
pub struct CaretGlide {
    key: CaretKey,
    frame: [u32; 4],
    from: Point<Pixels>,
    to: Point<Pixels>,
    at: std::time::Instant,
}

/// How long the caret takes to glide where it moved.
const CARET_GLIDE: std::time::Duration = std::time::Duration::from_millis(90);

impl CaretGlide {
    /// Where it is drawn now, and whether it is still on its way.
    fn now(&self) -> (Point<Pixels>, bool) {
        let k = (self.at.elapsed().as_secs_f32() / CARET_GLIDE.as_secs_f32()).min(1.);
        let e = 1. - (1. - k).powi(3);
        (point(self.from.x + (self.to.x - self.from.x) * e, self.from.y + (self.to.y - self.from.y) * e), k < 1.)
    }
}

/// Where the keys' caret is drawn, `to` being where it is: with Smooth
/// Cursor on, on its way from where it was drawn last in the same text,
/// the text unmoved (a frame asked for until it lands); otherwise there.
pub fn glide_caret(acme: &Entity<Acme>, key: CaretKey, frame: [u32; 4], to: Point<Pixels>, window: &mut Window, cx: &mut App) -> Point<Pixels> {
    if !crate::theme::smooth_caret() {
        return to;
    }
    let (at, moving) = acme.update(cx, |a, _| {
        let fresh = |from| CaretGlide { key, frame, from, to, at: std::time::Instant::now() };
        match &a.caret_glide {
            Some(g) if g.key == key && g.frame == frame => {
                if g.to != to {
                    let from = g.now().0;
                    a.caret_glide = Some(fresh(from));
                }
            }
            // another text, or the text itself moved (scrolled, laid out
            // anew, gliding with its window): there at once
            _ => a.caret_glide = Some(fresh(to)),
        }
        a.caret_glide.as_ref().map(|g| g.now()).unwrap_or((to, false))
    });
    if moving {
        window.request_animation_frame();
    }
    at
}

/// A frame's place and scroll as `CaretGlide` keeps them.
pub fn caret_frame(bounds: Bounds<Pixels>, scroll: u64, shift: Pixels) -> [u32; 4] {
    [f32::from(bounds.origin.x).to_bits(), f32::from(bounds.origin.y).to_bits() ^ f32::from(shift).to_bits(), scroll as u32, (scroll >> 32) as u32]
}

pub fn paint_grip(window: &mut Window, b: Bounds<Pixels>, ink: Hsla) {
    paint_grip_as(window, b, ink, false);
}

/// The grip, and `hiding` (the column given the whole row, the others
/// hidden behind it, as a window's square handle says of its column):
/// its dots square, and a square round them.
pub fn paint_grip_as(window: &mut Window, b: Bounds<Pixels>, ink: Hsla, hiding: bool) {
    let cx = b.left() + b.size.width / 2.;
    let cy = b.top() + b.size.height / 2.;
    for (dx, dy) in [(-2., -4.), (2., -4.), (-2., 0.), (2., 0.), (-2., 4.), (2., 4.)] {
        let r = if hiding { 1. } else { 0.9 };
        window.paint_quad(fill(Bounds::new(point(cx + px(dx - r), cy + px(dy - r)), size(px(2. * r), px(2. * r))), ink).corner_radii(px(if hiding { 0. } else { r })));
    }
    if hiding {
        let frame = Bounds::new(point(cx - px(5.), cy - px(7.)), size(px(10.), px(14.)));
        window.paint_quad(gpui::quad(frame, px(1.5), gpui::transparent_black(), px(1.), ink, gpui::BorderStyle::Solid));
    }
}

pub struct FontSpec {
    pub font: Font,
    pub size: Pixels,
    pub line_height: Pixels,
    /// How many widths of '0' apart the tab stops are (`TABSTOP`, or a
    /// window's `Tab`).
    pub tabstop: usize,
}

/// The text faces, as View ▸ Font has them (`fonts::text` for text
/// windows and tags, `fonts::mono` for mono windows and terminals).
pub fn font_for(mono: bool) -> FontSpec {
    let spec = if mono { crate::fonts::mono() } else { crate::fonts::text() };
    let f = Font { weight: crate::fonts::weight(spec.weight), ..unjoined(with_symbols(font(spec.family)), spec.features) };
    FontSpec { font: f, size: spec.size, line_height: spec.line_height, tabstop: TABSTOP }
}

/// No ligatures from the font: every character its own glyph. Where a
/// character is -- for a click, the cursor, a selection's edge, a sweep --
/// is known only from where its glyph starts (gpui's `x_for_index` and
/// `closest_index_for_x`), and the letters a ligature joins have no glyph
/// of their own, so there was no putting the cursor between the f's of an
/// `ff`. Lucida Grande joins ff, fi, fl, ffi and ffl by default (`liga`);
/// `clig` and `calt` are the other ways a font joins letters. All three
/// are named: gpui's `disable_ligatures` turns off `calt` alone.
///
/// Then the set's own (`more`), which may turn one of those back on where
/// it substitutes glyph for glyph and joins nothing (Monaspace's `calt`;
/// the Apex faces', a colon raised between figures: `fonts::FIGURED`).
fn unjoined(f: Font, more: &[(&str, u32)]) -> Font {
    let mut features: Vec<(String, u32)> = UNJOINED.iter().map(|t| (t.to_string(), 0)).collect();
    // and a zero with a slash through it, where the face has one (SF
    // Pro and SF Mono do: `zero`), so it is not an O
    features.push(("zero".to_string(), 1));
    for (tag, v) in more {
        features.retain(|(t, _)| t != tag);
        features.push((tag.to_string(), *v));
    }
    Font { features: gpui::FontFeatures(std::sync::Arc::new(features)), ..f }
}

/// The features that join letters into one glyph, all off.
const UNJOINED: [&str; 3] = ["liga", "clig", "calt"];

/// The symbols font apex carries (`install_symbols`), behind whatever
/// font is asked for: the glyphs a program means when it prints one of
/// the private-use characters the Nerd Fonts agreed on -- `exa --icons`,
/// a shell prompt's powerline arrows -- which no font of the system's
/// has.
fn with_symbols(f: Font) -> Font {
    let behind = crate::fonts::behind(&f.family).into_iter().chain([SYMBOLS]).map(str::to_string).collect();
    Font { fallbacks: Some(gpui::FontFallbacks::from_fonts(behind)), ..f }
}

/// The family name of the font in `assets/`, as its `name` table has it.
pub const SYMBOLS: &str = "Symbols Nerd Font Mono";

/// Give the symbols font to CoreText, for this process alone: it is in
/// the binary, not on the machine, so nothing the user has installed (or
/// has not) decides whether a terminal can draw what a program prints.
///
/// It goes to CoreText rather than to gpui's own font source because a
/// fallback is named to CoreText, which resolves the cascade list, and
/// because gpui will not load a family with no `m` in it -- which a font
/// of symbols has no business having.
pub fn install_symbols() {
    const TTF: &[u8] = include_bytes!("../assets/SymbolsNerdFontMono-Regular.ttf");
    // SAFETY: the bytes are static, so the provider needs no release
    // callback and may outlive this call; the font and the provider are
    // CoreFoundation objects we own and hand to the font manager.
    unsafe {
        let provider = CGDataProviderCreateWithData(std::ptr::null_mut(), TTF.as_ptr() as *const _, TTF.len(), std::ptr::null());
        if provider.is_null() {
            eprintln!("apex-ui: the symbols font: no data provider");
            return;
        }
        let font = CGFontCreateWithDataProvider(provider);
        CFRelease(provider);
        if font.is_null() {
            eprintln!("apex-ui: the symbols font is not a font CoreGraphics knows");
            return;
        }
        let mut err: *const std::ffi::c_void = std::ptr::null();
        let ok = CTFontManagerRegisterGraphicsFont(font, &mut err);
        CFRelease(font);
        if !ok {
            eprintln!("apex-ui: the symbols font was not registered");
            if !err.is_null() {
                CFRelease(err);
            }
        }
    }
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGDataProviderCreateWithData(info: *mut std::ffi::c_void, data: *const std::ffi::c_void, size: usize, release: *const std::ffi::c_void) -> *const std::ffi::c_void;
    fn CGFontCreateWithDataProvider(provider: *const std::ffi::c_void) -> *const std::ffi::c_void;
}

#[link(name = "CoreText", kind = "framework")]
extern "C" {
    /// Registers a font with CoreText for this process, as a font in an
    /// app bundle's Resources would be. Not in the `core-text` crate.
    fn CTFontManagerRegisterGraphicsFont(font: *const std::ffi::c_void, error: *mut *const std::ffi::c_void) -> bool;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(v: *const std::ffi::c_void);
}


thread_local! {
    /// Each font's zero and slashed zero, by the font gpui draws with
    /// (none for most): looked for once per font.
    static ZEROS: RefCell<std::collections::HashMap<FontId, Option<(GlyphId, GlyphId)>>> = RefCell::new(std::collections::HashMap::new());
    static LIFT: RefCell<std::collections::HashMap<(String, u32), (f32, f32)>> = RefCell::new(std::collections::HashMap::new());
    static CAPS: RefCell<std::collections::HashMap<(String, u32), f32>> = RefCell::new(std::collections::HashMap::new());
    /// Each font's `'` and `` ` `` and the curved quotes drawn in their
    /// place (`quotes_for`): looked for once per font.
    static QUOTES: RefCell<std::collections::HashMap<FontId, Quotes>> = RefCell::new(std::collections::HashMap::new());
}

/// How far a line's glyphs are lifted so their ink sits in the middle of
/// the line. gpui centres a face's ascent and descent in the line, and a
/// face keeps more room over its ascenders (for accents) than under its
/// descenders, so text centred so sits low: System at 14 points, 1.4
/// pixels. Measured once per face and size, from the tallest ascender
/// and deepest descender among a few letters; to the device's pixel.
fn ink_lift(window: &Window, fs: &FontSpec) -> Pixels {
    ink(window, fs).0
}

/// `ink_lift`, and how tall the ink is, from the tallest ascender to the
/// deepest descender.
fn ink(window: &Window, fs: &FontSpec) -> (Pixels, Pixels) {
    ink_in(window.text_system(), fs, window.scale_factor())
}

/// How tall a label's chip is in a tag set in `fs`, and how wide the
/// space either side of its words: for what draws a chip as a tag does
/// and is not one (a web window's title).
pub fn label_chip(ts: &gpui::TextSystem, fs: &FontSpec, scale: f32) -> (Pixels, Pixels) {
    let space = ts.advance(ts.resolve_font(&fs.font), fs.size, ' ').map(|a| a.width).unwrap_or(fs.size * 0.3);
    (ink_in(ts, fs, scale).1 + px(4.), space)
}

fn ink_in(ts: &gpui::TextSystem, fs: &FontSpec, scale: f32) -> (Pixels, Pixels) {
    let key = (fs.font.family.to_string(), f32::from(fs.size).to_bits());
    let (lift, tall) = LIFT.with(|m| m.borrow().get(&key).copied()).unwrap_or_else(|| {
        let id = ts.resolve_font(&fs.font);
        let (asc, desc) = (f32::from(ts.ascent(id, fs.size)), f32::from(ts.descent(id, fs.size)).abs());
        // typographic bounds are y-up from the baseline
        let bounds = |cs: &str| cs.chars().filter_map(|c| ts.typographic_bounds(id, fs.size, c).ok()).collect::<Vec<_>>();
        let top = bounds("bdfhklI").iter().map(|b| f32::from(b.origin.y + b.size.height)).fold(0., f32::max);
        let bottom = bounds("gjpqy").iter().map(|b| -f32::from(b.origin.y)).fold(0., f32::max);
        let lift = if top > 0. && bottom > 0. { (((asc - top) - (desc - bottom)) / 2.).clamp(0., f32::from(fs.line_height) / 4.) } else { 0. };
        let tall = if top > 0. && bottom > 0. { top + bottom } else { asc + desc };
        LIFT.with(|m| m.borrow_mut().insert(key, (lift, tall)));
        (lift, tall)
    });
    let snap = |v: f32| px((v * scale).round() / scale);
    (snap(lift), snap(tall))
}

/// How a caret stands in a line set in a face: as tall as its row, its
/// middle the middle of the capitals. It is the row's and not the letters',
/// well past them each way, and as far under them as over.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stand {
    /// The face's own, by which gpui places a baseline: what there is to
    /// go by in a line with nothing in it.
    ascent: Pixels,
    descent: Pixels,
    cap: Pixels,
}

impl Stand {
    pub fn of(window: &Window, fs: &FontSpec) -> Stand {
        let ts = window.text_system();
        let id = ts.resolve_font(&fs.font);
        Stand { ascent: ts.ascent(id, fs.size), descent: px(f32::from(ts.descent(id, fs.size)).abs()), cap: cap_height(window, fs) }
    }

    /// Where the baseline is in a row `lh` high from `top`, its glyphs
    /// lifted by `lift`: `layout`'s, or an empty line's.
    pub fn baseline(&self, layout: &LineLayout, top: Pixels, lh: Pixels, lift: Pixels) -> Pixels {
        let (a, d) = if layout.runs.is_empty() { (self.ascent, self.descent) } else { (layout.ascent, layout.descent) };
        top + (lh - a - d) / 2. + a - lift
    }

    /// The caret's top and its height in a row `lh` high, the baseline at
    /// `base`; in a card (`card`, its top and bottom), a pixel in from its
    /// edges, as much off the one end as the other. The baseline is the
    /// glyphs', to the device's pixel as gpui takes it for them.
    pub fn span(&self, base: Pixels, lh: Pixels, card: Option<(Pixels, Pixels)>, scale: f32) -> (Pixels, Pixels) {
        let base = px((f32::from(base) * scale - 0.5).ceil() / scale);
        let mid = base - self.cap / 2.;
        let half = card.map_or(lh / 2., |(top, bottom)| (lh / 2.).min(mid - top - px(1.)).min(bottom - px(1.) - mid).max(px(0.)));
        let snap = |v: Pixels| px((f32::from(v) * scale).round() / scale);
        (snap(mid - half), snap(half * 2.))
    }
}

/// How wide a still caret is, in points: thinner than one that blinks,
/// and no wider than the gap between two letters -- its light is what
/// it is found by, and that is under the letters, where a wider line
/// was over their edges.
const GLOW_WIDE: f32 = 1.5;

/// The light about the keys' caret at `at`, `tall`, where it does not
/// blink (`theme::blink`): the accent, near the line and bright, and
/// further off and faint -- a light's fall-off, which one blur is not.
/// Painted before the line's glyphs, so that it is behind the letters
/// beside it and takes nothing from them: it is the caret's width, and
/// the line itself (`paint_caret`) as thin as a gap. On dark paper it
/// is a light, near and far. On light paper it can only be a shade --
/// nothing is lighter than the paper -- and the far one of it was a
/// smudge about the line: there it is the near one alone, a soft edge
/// to the line, which is then some three points of it -- and fainter
/// than on dark, where two fifths of the accent is a light: on paper
/// that much was a dark bar about the line, and a quarter is the edge.
pub fn paint_caret_glow(window: &mut Window, at: Point<Pixels>, tall: Pixels) {
    if crate::theme::blink() {
        return;
    }
    let th = crate::theme::theme();
    let b = Bounds::new(point(at.x - px(GLOW_WIDE / 2.), at.y), size(px(GLOW_WIDE), tall));
    let light = |a: f32, blur: f32, spread: f32| gpui::BoxShadow { color: Hsla::from(rgb(th.accent)).opacity(a), offset: point(px(0.), px(0.)), blur_radius: px(blur), spread_radius: px(spread), inset: false };
    let round = gpui::Corners::all(px(GLOW_WIDE / 2.));
    if crate::theme::is_dark() {
        window.paint_drop_shadows(b, round, &[light(0.16, 8., 1.), light(0.40, 3., 0.5)]);
    } else {
        window.paint_drop_shadows(b, round, &[light(0.24, 2.5, 0.5)]);
    }
}

/// How far a caret leans from the middle of the gap it is in, between
/// `before` and `after` (none at a line's ends): the gap between two
/// letters is less than the caret is wide, so beside a blank it goes half a
/// point that way, off the letter at its other side.
pub fn caret_lean(before: Option<char>, after: Option<char>) -> Pixels {
    let blank = |c: Option<char>| c.is_none_or(char::is_whitespace);
    match (blank(before), blank(after)) {
        (true, false) => px(-0.5),
        (false, true) => px(0.5),
        _ => px(0.),
    }
}

/// A caret drawn with its middle at `at.x`, from `at.y` and `tall`: the
/// keys' (`keys`), the accent's and a little wider, or a quiet one;
/// hollow where nothing typed would take (`hollow`). With blinking off
/// the keys' has no motion to be found by, and is found by its light:
/// a thin line, and the accent about it, soft (`paint_caret_glow`) --
/// the one thing in the window that glows. A quiet one is a plain line
/// either way: only one is looked for. (It was a line with a dot at its
/// head, over the ascenders, before it glowed.)
pub fn paint_caret(window: &mut Window, at: Point<Pixels>, tall: Pixels, keys: bool, hollow: bool) {
    let th = crate::theme::theme();
    if keys && !hollow && !crate::theme::blink() {
        let b = Bounds::new(point(at.x - px(GLOW_WIDE / 2.), at.y), size(px(GLOW_WIDE), tall));
        window.paint_quad(fill(b, rgb(th.accent)).corner_radii(px(GLOW_WIDE / 2.)));
        return;
    }
    let (wide, inset, ink) = match (keys, hollow) {
        (true, false) => (2., 0., th.accent),
        (true, true) => (3., 0., th.accent),
        (false, false) => (1.5, 0.5, th.caret_idle()),
        (false, true) => (2.5, 0.5, th.caret_idle()),
    };
    let b = Bounds::new(point(at.x - px(wide / 2.), at.y + px(inset)), size(px(wide), (tall - px(inset * 2.)).max(px(0.))));
    window.paint_quad(if hollow {
        gpui::quad(b, px(1.), gpui::transparent_black(), px(1.), rgb(ink), gpui::BorderStyle::Solid)
    } else {
        fill(b, rgb(ink)).corner_radii(px(wide / 2.))
    });
}

/// A caret that would begin over `top`, the first of what is in sight:
/// moved down into it.
pub fn caret_in_sight(y: Pixels, tall: Pixels, top: Pixels) -> (Pixels, Pixels) {
    (y.max(top), tall)
}

/// Font `id`'s zero, and the slashed zero to draw in its place, where the
/// face has one by name and no feature for it (Lucida Grande's
/// `zeroslash`): asked of the font gpui draws the run with, whatever it
/// is -- not of one font resolved once, which a font resolved anew (its
/// fallbacks, a setting come from the server) would no longer match.
fn zero_for(window: &Window, id: FontId) -> Option<(GlyphId, GlyphId)> {
    if let Some(z) = ZEROS.with(|m| m.borrow().get(&id).copied()) {
        return z;
    }
    let z = (|| {
        let font = window.text_system().get_font_for_id(id)?;
        // the system's faces have their slashed zero as a feature
        // (`zero`, set in `unjoined`), and CoreText will not open them by
        // name
        if font.family.starts_with('.') {
            return None;
        }
        let ct = core_text::font::new_from_name(&font.family, 12.).ok()?;
        let slashed = ct.get_glyph_with_name("zeroslash");
        if slashed == 0 {
            return None;
        }
        let mut zero: u16 = 0;
        let ch: u16 = '0' as u16;
        // SAFETY: one character in, one glyph out, both on the stack
        let found = unsafe { ct.get_glyphs_for_characters(&ch, &mut zero, 1) };
        if !found || zero == 0 {
            return None;
        }
        // SAFETY: gpui::GlyphId is `#[repr(C)] struct GlyphId(u32)` with a
        // crate-private field and no public constructor.
        let glyph = |g: u16| unsafe { std::mem::transmute::<u32, GlyphId>(g as u32) };
        Some((glyph(zero), glyph(slashed)))
    })();
    ZEROS.with(|m| m.borrow_mut().insert(id, z));
    z
}

/// A font's `'` and its `` ` ``, and what is drawn in the place of each
/// (’ and ‘): the glyph it is, the one drawn, and how far along that is
/// put so that its middle is where the other's was, in ems -- the line
/// is laid out with the straight one's width, and the two differ a
/// little in a face that is not a mono.
#[derive(Clone, Copy, Default)]
pub struct Quotes([Option<(GlyphId, GlyphId, f32)>; 2]);

impl Quotes {
    /// The glyph to draw for `id` at `size`, and how far along, where
    /// it is one of the two.
    pub fn swap(&self, id: GlyphId, size: Pixels) -> Option<(GlyphId, Pixels)> {
        self.0.iter().flatten().find(|q| q.0 == id).map(|q| (q.1, size * q.2))
    }
}

/// Font `id`'s quotes to swap as they are painted, those that are asked
/// for (`fonts::curly_quotes`, each of the two its own): acme's, whose fonts draw `'` and `` ` ``
/// as a closing and an opening quote. Asked of the font gpui draws the
/// run with, shaped as the text is: one that has not the curved one
/// (the system falls back to another font for it) keeps its own.
pub fn quotes_for(window: &Window, id: FontId) -> Option<Quotes> {
    let (apostrophe, grave) = crate::fonts::curly_quotes();
    if !apostrophe && !grave {
        return None;
    }
    // (both are looked for, and kept: which are swapped is the
    // settings' to say, now and when they change)
    let asked = |q: Quotes| Quotes([q.0[0].filter(|_| apostrophe), q.0[1].filter(|_| grave)]);
    if let Some(q) = QUOTES.with(|m| m.borrow().get(&id).copied()) {
        return Some(asked(q));
    }
    let ts = window.text_system();
    let one = |c: char| {
        let font = ts.get_font_for_id(id)?;
        let s = c.to_string();
        let run = TextRun { len: s.len(), font, color: gpui::black(), background_color: None, underline: None, strikethrough: None };
        let line = ts.shape_line(s.into(), px(100.), &[run], None);
        match line.runs.as_slice() {
            [r] if r.font_id == id && r.glyphs.len() == 1 => Some((r.glyphs[0].id, f32::from(line.width))),
            _ => None,
        }
    };
    let pair = |straight: char, curved: char| {
        let ((from, w0), (to, w1)) = (one(straight)?, one(curved)?);
        Some((from, to, (w0 - w1) / 2. / 100.))
    };
    let q = Quotes([pair('\'', '\u{2019}'), pair('`', '\u{2018}')]);
    QUOTES.with(|m| m.borrow_mut().insert(id, q));
    Some(asked(q))
}

/// Paint a shaped (possibly wrapped) line glyph by glyph, like gpui's own
/// line painter but with per-glyph colour from `colors` (display byte
/// ranges) and the zero and quote substitutions applied.
#[allow(clippy::too_many_arguments)]
fn paint_glyphs(
    window: &mut Window,
    layout: &LineLayout,
    subs: &[(usize, usize)],
    origin: Point<Pixels>,
    line_height: Pixels,
    colors: &[(usize, usize, Hsla)],
    lift: Pixels,
    // the display byte the line is drawn up to (a calm tag's: `kept`)
    upto: usize,
    // what of it glows, and in what ink (`name_glow`)
    glow: Option<(&[(usize, usize)], Hsla)>,
) {
    let padding_top = (line_height - layout.ascent - layout.descent) / 2.;
    let baseline = padding_top + layout.ascent - lift;
    let mut sub = 0usize;
    let mut sub_x = px(0.);
    let mut ci = 0usize;
    let scale = window.scale_factor();
    window.paint_layer(|window| {
        // the glow first, under every letter: the letters that glow
        // drawn round where they stand, each copy faint -- each
        // letter's own shape spread into a light about it, which no
        // shadow of its box is (`GLOW_DARK`)
        if let Some((spans, ink)) = glow {
            let (mut sub, mut sub_x) = (0usize, px(0.));
            let rings: &[(f32, usize, f32)] = if crate::theme::is_dark() { &GLOW_DARK } else { &GLOW_LIGHT };
            for run in &layout.runs {
                for glyph in run.glyphs.iter().filter(|g| g.index < upto && !g.is_emoji) {
                    while sub + 1 < subs.len() && glyph.index >= subs[sub + 1].0 {
                        sub += 1;
                        sub_x = layout.x_for_index(subs[sub].0);
                    }
                    if !spans.iter().any(|&(a, b)| glyph.index >= a && glyph.index < b) {
                        continue;
                    }
                    let at = point(origin.x + glyph.position.x - sub_x, origin.y + line_height * sub as f32 + baseline);
                    for &(r, n, a) in rings {
                        for i in 0..n {
                            let t = std::f32::consts::TAU * i as f32 / n as f32;
                            // (a glyph is drawn at a whole pixel down:
                            // a copy as many whole pixels off as is
                            // nearest, so the ring is round)
                            let down = (r * t.sin() * scale).round() / scale;
                            window.paint_glyph(point(at.x + px(r * t.cos()), at.y + px(down)), run.font_id, glyph.id, layout.font_size, ink.opacity(a)).ok();
                        }
                    }
                }
            }
        }
        for run in &layout.runs {
            // the run's face's slashed zero, where it has one to swap in
            let zero = zero_for(window, run.font_id);
            // and its curved quotes, where they are asked for
            let quotes = quotes_for(window, run.font_id);
            for glyph in &run.glyphs {
                if glyph.index >= upto {
                    continue;
                }
                while sub + 1 < subs.len() && glyph.index >= subs[sub + 1].0 {
                    sub += 1;
                    sub_x = layout.x_for_index(subs[sub].0);
                }
                while ci + 1 < colors.len() && glyph.index >= colors[ci].1 {
                    ci += 1;
                }
                let color = colors.get(ci).map(|c| c.2).unwrap_or_else(gpui::black);
                let at = point(origin.x + glyph.position.x - sub_x, origin.y + line_height * sub as f32 + baseline);
                let id = match zero {
                    Some((from, to)) if glyph.id == from => to,
                    _ => glyph.id,
                };
                let (id, at) = match quotes.and_then(|q| q.swap(id, layout.font_size)) {
                    Some((to, dx)) => (to, point(at.x + dx, at.y)),
                    None => (id, at),
                };
                if glyph.is_emoji {
                    window.paint_emoji(at, run.font_id, id, layout.font_size).ok();
                } else {
                    window.paint_glyph(at, run.font_id, id, layout.font_size, color).ok();
                }
            }
        }
    });
}

/// A glowing name's light (`paint_glyphs`' `glow`), as Panic's Nova
/// lights the strong words of a text: wide and soft, the letters
/// themselves left as they are. Rings of copies of each letter round
/// where it stands -- how far off in points, how many, and how much of
/// the light's ink each copy is drawn in. Beside a stem a third to a
/// half of a ring's copies lie over a place, one over another, so the
/// light is at its most hard by the letter and falls away to nothing
/// two and a half points off. Narrower and nearer it was a rim, or the
/// name out of focus.
///
/// What is drawn on is eight bits a channel, and each copy is rounded
/// as it lands: one that would add less than half a step adds none,
/// and more adds a whole one. So the light is the count of the copies
/// as much as their ink, and is turned down by drawing fewer -- their
/// ink scaled, some channels fall under the half and the light changes
/// its hue. And on a light tag, where white is fifteen to thirty steps
/// off the ground, many faint copies are no light at all (as it was:
/// a tenth of what was meant): few, each of enough ink to be a step.
/// Measured with each copy rounded so, on Terra's two grounds.
const GLOW_DARK: [(f32, usize, f32); 5] = [(0.5, 6, 0.013), (1.0, 6, 0.013), (1.5, 10, 0.007), (2.0, 10, 0.007), (2.5, 14, 0.016)];
const GLOW_LIGHT: [(f32, usize, f32); 3] = [(0.5, 4, 0.05), (1.5, 6, 0.04), (2.5, 6, 0.04)];

/// What a tag's line glows with, where a window's name is to glow
/// (`theme::name_glow`): the strong part of its head, and the light's
/// ink. Asked of the tag of the window with the keys alone
/// (`Source::keyed`). On a dark tag that is the accent, a light in the theme's own
/// hue about letters that are light already. On a light tag nothing
/// but white is lighter than the ground: the accent there is a shade,
/// and read as weight on the name.
fn name_glow(line: &LineInfo) -> Option<(&[(usize, usize)], Hsla)> {
    let ink = if crate::theme::is_dark() { Hsla::from(rgb(crate::theme::theme().accent)) } else { gpui::white() };
    (crate::theme::name_glow() && !line.strong.is_empty()).then(|| (&line.strong[..], ink))
}

/// One shaped source line. `start`/`end` are rune offsets; display offsets
/// are bytes of the tab-expanded display string, as gpui shapes them.
pub struct LineInfo {
    pub start: usize,
    pub end: usize,
    pub has_newline: bool,
    pub disp: SharedString,
    /// display byte -> rune offset, length disp.len()+1
    map: Vec<usize>,
    pub layout: WrappedLine,
    pub y: Pixels,
    pub subs: Vec<(usize, usize)>,
    pub colors: Vec<(usize, usize, Hsla)>,
    /// A window tag's: what of its head is set in the stronger face --
    /// what the window is called, its name or its label -- as display
    /// bytes. What glows, where that is asked for (`theme::name_glow`).
    pub strong: Vec<(usize, usize)>,
    /// A window's tag: where the divider before the user's words is,
    /// drawn as a hairline, and where its verbs' icons stand
    /// (`icons::ICONS`) -- display offsets, in its head.
    pub bar: Option<usize>,
    pub icons: Vec<(usize, usize)>,
    /// A window tag's first line: the head's bytes before the text (none
    /// of them the text's: each is at its start), and what they show.
    pub head: usize,
    pub atoms: Vec<(usize, usize, Atom)>,
    /// The path's picker's caret, in the head.
    pub caret: Option<usize>,
    /// How high each of its rows is: the text's line, but in a document
    /// (a heading's is taller, a blank line's half), whose lines are also
    /// each set in from the text's left by `indent`, with room `above`
    /// its first row (in `y` already) and `below` its last.
    pub lh: Pixels,
    pub indent: Pixels,
    pub above: Pixels,
    pub below: Pixels,
    /// A document's line that is not drawn (a fence, a closed fold's): no
    /// height and no glyphs, and in the layout all the same, so that
    /// every offset is on a line of it.
    pub gone: bool,
    /// What a document draws with the line besides its glyphs.
    pub deco: Option<Box<Deco>>,
}

impl LineInfo {
    pub fn to_disp(&self, src: usize) -> usize {
        (self.head + self.map[self.head..].partition_point(|&s| s < src)).min(self.disp.len())
    }
    pub fn to_src(&self, d: usize) -> usize {
        self.map[d.min(self.map.len() - 1)]
    }
    pub fn height(&self) -> Pixels {
        self.lh * self.subs.len() as f32 + self.below
    }
    /// The cells after the first of a table's row whose cells wrap.
    fn cells(&self) -> &[LineInfo] {
        self.deco.as_ref().map_or(&[][..], |d| &d.cells[..])
    }
    /// The lines drawn in this one's row with it: a diff's other side,
    /// a table's other cells.
    fn others(&self) -> impl Iterator<Item = &LineInfo> {
        self.beside().into_iter().chain(self.cells())
    }
    /// Every line of the row put at `y`.
    fn put(&mut self, y: Pixels) {
        self.y = y;
        if let Some(b) = self.beside_mut() {
            b.y = y;
        }
        if let Some(d) = self.deco.as_mut() {
            for c in &mut d.cells {
                c.y = y;
            }
        }
    }
    /// Is `q` in what this line itself draws: not, in a row of wrapped
    /// cells, past its first cell (which another cell draws).
    fn draws(&self, q: usize) -> bool {
        self.cells().is_empty() || q <= self.map.last().copied().unwrap_or(self.end)
    }
    /// A document's line that is not drawn.
    fn gone(start: usize, end: usize, has_newline: bool, y: Pixels) -> LineInfo {
        LineInfo { start, end, has_newline, disp: SharedString::default(), map: vec![start], layout: WrappedLine::default(), y, subs: vec![(0, 0)], colors: Vec::new(), strong: Vec::new(), bar: None, icons: Vec::new(), head: 0, atoms: Vec::new(), caret: None, lh: px(0.), indent: px(0.), above: px(0.), below: px(0.), gone: true, deco: None }
    }
    /// A document's diagram, which has no glyphs: its rows are bands of
    /// it (`doc::figure_rows`), each starting at a rune of its line.
    fn is_figure(&self) -> bool {
        self.deco.as_ref().is_some_and(|d| d.figure.is_some())
    }
    /// A diagram's line (`DocSet::figure`), `high` in all and set in by
    /// `indent`: nothing shaped, a row a band of it, the k-th the k-th
    /// rune of the line -- whatever asks which row a rune is on, or where
    /// a row starts, is answered as of any line.
    fn figure(start: usize, end: usize, has_newline: bool, indent: Pixels, high: f32, deco: Deco) -> LineInfo {
        let rows = crate::doc::figure_rows(high, end.saturating_sub(start));
        let map = (0..rows).chain([rows - 1]).map(|k| start + k).collect();
        let subs = (0..rows).map(|k| (k, k + 1)).collect();
        let air = px(CODE_PAD_V);
        LineInfo { start, end, has_newline, disp: " ".repeat(rows).into(), map, layout: WrappedLine::default(), y: px(0.), subs, colors: Vec::new(), strong: Vec::new(), bar: None, icons: Vec::new(), head: 0, atoms: Vec::new(), caret: None, lh: px(high / rows as f32), indent, above: air, below: air, gone: false, deco: Some(Box::new(deco)) }
    }
    /// Where each of the rows it wraps to starts, as rune offsets.
    pub fn row_starts(&self) -> Vec<usize> {
        self.subs.iter().map(|&(ds, _)| self.to_src(ds)).collect()
    }
    /// The row a rune is on: the last to start at or before it.
    pub fn row_of(&self, q: usize) -> usize {
        let d = self.to_disp(q);
        self.subs.iter().rposition(|&(ds, _)| ds <= d).unwrap_or(0)
    }
}

pub struct TextLayout {
    pub bounds: Bounds<Pixels>,
    pub text_origin: Point<Pixels>,
    pub line_height: Pixels,
    pub lines: Vec<LineInfo>,
    /// Where the rows start, in order: a screen of them above the top one,
    /// the top one, and those laid out below it -- the rows
    /// a scroll steps across, as acme's scrolling steps across the rows of
    /// its frame rather than the text's lines. The first is 0 when they
    /// reach back to the start of the text.
    pub rows: Vec<usize>,
    /// The last of `rows` is the text's last.
    pub rows_end: bool,
    pub text_len: usize,
    pub total_lines: usize,
    pub first_line: usize,
    pub scrollbar: Option<Bounds<Pixels>>,
    pub layout_box: Option<Bounds<Pixels>>,
    /// A tag's: its card's pad over its first row and under its last is
    /// those rows' to a click, not the text's start or end.
    pub padded: bool,
    /// A document's (`doc`): how high each of `rows` is, which of them is
    /// at the top, the room kept under its last line (its status, an
    /// input strip over its foot), and how many of the text's lines it
    /// is as high as from its first on (what the tiling is told).
    pub doc: bool,
    pub row_px: Vec<f32>,
    pub top_row: usize,
    pub foot: Pixels,
    pub span: Option<usize>,
}

impl TextLayout {
    /// Map a window position to a rune offset.
    pub fn offset_at(&self, pos: Point<Pixels>) -> usize {
        self.offset_in(pos, self.padded)
    }

    /// Where a sweep with the pointer at `pos` ends: as `offset_at`, but
    /// off a tag's card, above or below it, the pad no longer counts, so
    /// the sweep runs to the text's start or end -- as acme's frcharofpt
    /// gives the frame's end for any point below its last line.
    pub fn sweep_offset_at(&self, pos: Point<Pixels>) -> usize {
        self.offset_in(pos, self.padded && pos.y >= self.bounds.top() && pos.y <= self.bounds.bottom())
    }

    /// The rune offset at `pos`; with `pad`, a point over the first row or
    /// under the last is taken to be on it.
    fn offset_in(&self, pos: Point<Pixels>, pad: bool) -> usize {
        let Some(first) = self.lines.first() else { return self.text_len };
        let x = pos.x - self.text_origin.x;
        let mut y = pos.y - self.text_origin.y;
        if pad {
            let last = self.lines.last().unwrap();
            y = y.max(first.y).min(last.y + last.height() - px(0.5));
        }
        if y < first.y {
            // (a document's first rune may be markup: the first drawn)
            return if self.doc { first.to_src(0) } else { first.start };
        }
        for line in &self.lines {
            // (a line not drawn has no height, and is never under a point)
            if y < line.y + line.height() {
                // (a diff's row: the side the point is on)
                let line = line.side_at(x);
                let mut rel = point((x - line.indent).max(px(0.)), y - line.y);
                if line.deco.is_some() {
                    // the room over and under a document's line is its
                    rel.y = rel.y.max(px(0.)).min((line.lh * line.subs.len() as f32 - px(0.5)).max(px(0.)));
                }
                // a diagram: the band of it under the point, which is
                // in view (nothing of it is text to be nearer to)
                if line.is_figure() {
                    let row = if line.lh > px(0.) { (rel.y / line.lh) as usize } else { 0 };
                    return line.to_src(line.subs[row.min(line.subs.len() - 1)].0);
                }
                let d = match line.layout.closest_index_for_position(rel, line.lh) {
                    Ok(i) | Err(i) => i,
                };
                return line.to_src(d);
            }
        }
        // under a document's last line: after the last rune drawn
        if let Some(l) = self.lines.iter().rev().find(|l| !l.gone).filter(|_| self.doc) {
            return l.to_src(l.disp.len());
        }
        let last = self.lines.last().unwrap();
        if last.has_newline && self.first_line + self.lines.len() < self.total_lines {
            last.end
        } else {
            self.text_len
        }
    }

    /// Where a rune is drawn, if it is on screen: the top-left of its
    /// glyph, in window coordinates -- or, at a line's end (before its
    /// newline, where a caret sits after the last word), just past its
    /// last. (The first line's rows above the top one are laid out too,
    /// and are not on screen.)
    pub fn point_of(&self, off: usize) -> Option<Point<Pixels>> {
        // a diff's added line set beside the one it replaced: there,
        // not where its own place in the text is (a line of no height)
        // (and a cell of a table's row whose cells wrap: in its column)
        if let Some(b) = self.lines.iter().flat_map(|l| l.beside().filter(|_| !(l.start <= off && off <= l.end)).into_iter().chain(l.cells())).find(|b| b.start <= off && off <= b.end) {
            let p = b.layout.position_for_index(b.to_disp(off), b.lh)?;
            if b.y + p.y + b.lh <= px(0.) {
                return None;
            }
            return Some(point(self.text_origin.x + b.indent + p.x, self.text_origin.y + b.y + p.y));
        }
        let i = self.lines.iter().position(|l| l.start <= off && off <= l.end)?;
        // on a line not drawn: where the next that is starts
        let (line, off) = match &self.lines[i] {
            l if l.gone => self.lines[i..].iter().find(|l| !l.gone).map(|l| (l, l.start))?,
            l => (l, off),
        };
        let lh = line.lh;
        let d = line.to_disp(off);
        // (a diagram has no glyphs to be at: its band's left)
        let p = if line.is_figure() { point(px(0.), lh * line.row_of(off) as f32) } else { line.layout.position_for_index(d, lh)? };
        if line.y + p.y + lh <= px(0.) {
            return None;
        }
        Some(point(self.text_origin.x + line.indent + p.x, self.text_origin.y + line.y + p.y))
    }

    /// The row `n` rows below the one `origin` is on (above when `n` is
    /// negative), as far as the rows laid out reach: where the top of the
    /// view goes when scrolled by `n` rows.
    pub fn row_from(&self, origin: usize, n: i64) -> usize {
        if n == 0 || self.rows.is_empty() {
            return origin;
        }
        let at = self.rows.partition_point(|&s| s <= origin).saturating_sub(1);
        let to = (at as i64 + n).clamp(0, self.rows.len() as i64 - 1) as usize;
        self.rows[to]
    }

    /// Whether the end of the text is on screen: the rows reach it and
    /// the last of them is in view -- acme's `org+nchars == nc`. The
    /// empty line after a final newline need not show.
    pub fn end_shown(&self) -> bool {
        self.end_over(self.foot)
    }

    /// Is the text's last line in view with `room` clear under it? A
    /// conversation is at its end when its last line is over its input
    /// strip (`room`: the strip's), whether or not the status said under
    /// that line has room too: a status that comes, or goes, does not
    /// scroll it up from its end, and what comes next is followed.
    pub fn end_over(&self, room: Pixels) -> bool {
        if !self.rows_end {
            return false;
        }
        let mut lines = self.lines.iter().rev();
        let Some(mut last) = lines.next() else { return true };
        if last.start == self.text_len && self.text_len > 0 {
            last = lines.next().unwrap_or(last);
        }
        self.text_origin.y + last.y + last.height() + room <= self.bounds.bottom() + px(0.5)
    }

    /// The pill between a diff's hunks `pos` is on, and what a press
    /// there asks for (`diffs::pill_under`).
    pub fn pill_at(&self, pos: Point<Pixels>) -> Option<DiffExpand> {
        if !self.doc || !self.bounds.contains(&pos) {
            return None;
        }
        diffs::pill_under(&self.lines, self.text_origin, pos)
    }

    /// The diff's file header whose chevron `pos` is on: where it starts.
    pub fn chevron_at(&self, pos: Point<Pixels>) -> Option<usize> {
        if !self.doc || !self.bounds.contains(&pos) {
            return None;
        }
        diffs::chevron_under(&self.lines, self.text_origin, pos)
    }

    /// The diff's line whose number `pos` is on: where it starts.
    pub fn number_at(&self, pos: Point<Pixels>) -> Option<usize> {
        if !self.doc || !self.bounds.contains(&pos) {
            return None;
        }
        diffs::number_under(&self.lines, self.text_origin, pos)
    }

    /// The code block of a document `pos` is on, by its wash: which of
    /// `Doc::codes`, and whether `pos` is on its copy handle. Asked when
    /// the pointer moves or a button goes down, of what was last drawn.
    pub fn code_at(&self, pos: Point<Pixels>) -> Option<(u32, bool)> {
        if !self.doc || !self.bounds.contains(&pos) {
            return None;
        }
        code_under(&self.lines, self.text_origin, pos)
    }

    pub fn lines_that_fit(&self) -> usize {
        if self.doc {
            // a document's rows are of many heights: those from the top
            // one that fit (a page of them is a screen, whatever they are)
            let h = f32::from(self.bounds.size.height);
            let mut sum = 0.;
            return self.row_px.iter().skip(self.top_row).take_while(|&&r| {
                sum += r;
                sum <= h
            }).count().max(1);
        }
        ((self.bounds.size.height / self.line_height) as usize).max(1)
    }

    /// The part of a window tag's head under `pos`, if any.
    pub fn atom_at(&self, pos: Point<Pixels>) -> Option<Atom> {
        let line = self.lines.first()?;
        let (x, y) = (pos.x - self.text_origin.x, pos.y - self.text_origin.y - line.y);
        if y < px(0.) || y >= line.height() {
            return None;
        }
        let row = (y / self.line_height) as usize;
        let &(ds, de) = line.subs.get(row)?;
        let xs = |d: usize| line.layout.unwrapped_layout.x_for_index(d) - line.layout.unwrapped_layout.x_for_index(ds);
        // an atom wrapped onto two rows (a long label) is hit on its part
        // of each
        line.atoms.iter().find(|&&(a, b, _)| a.max(ds) < b.min(de) && x >= xs(a.max(ds)) - px(2.) && x < xs(b.min(de)) + px(2.)).map(|x| x.2)
    }

    /// Where an atom of the head is drawn, in window coordinates.
    pub fn atom_bounds(&self, atom: Atom) -> Option<Bounds<Pixels>> {
        let line = self.lines.first()?;
        let &(a, _, _) = line.atoms.iter().find(|x| x.2 == atom)?;
        self.atom_bounds_at(a)
    }

    /// The bounds of the head's part that starts at display byte `a`.
    fn atom_bounds_at(&self, a: usize) -> Option<Bounds<Pixels>> {
        let line = self.lines.first()?;
        let &(a, b, _) = line.atoms.iter().find(|x| x.0 == a)?;
        let row = line.subs.iter().position(|&(ds, de)| a >= ds && a < de)?;
        let ds = line.subs[row].0;
        let xs = |d: usize| line.layout.unwrapped_layout.x_for_index(d) - line.layout.unwrapped_layout.x_for_index(ds);
        let top = self.text_origin.y + line.y + self.line_height * row as f32;
        Some(Bounds::from_corners(point(self.text_origin.x + xs(a), top), point(self.text_origin.x + xs(b), top + self.line_height)))
    }

    /// Where the head's path is drawn, its folders and name together.
    pub fn path_bounds(&self) -> Option<Bounds<Pixels>> {
        self.parts_bounds(|_, _| true)
    }

    fn parts_bounds(&self, want: impl Fn(Atom, &str) -> bool) -> Option<Bounds<Pixels>> {
        let line = self.lines.first()?;
        let parts: Vec<Bounds<Pixels>> = line.atoms.iter().filter(|x| matches!(x.2, Atom::Dir(_) | Atom::Name | Atom::Untitled) && want(x.2, line.disp.get(x.0..x.1).unwrap_or(""))).filter_map(|x| self.atom_bounds_at(x.0)).collect();
        let first = parts.first()?;
        Some(parts.iter().fold(*first, |u, b| Bounds::from_corners(point(u.left().min(b.left()), u.top().min(b.top())), point(u.right().max(b.right()), u.bottom().max(b.bottom())))))
    }
}

/// A part of what a window's tag shows ahead of the user's words, none
/// of it the tag's text: the window's path (its folders and its name),
/// its label, apex's verbs as icons.
/// The session's directory at the head of a path drawn from it.
pub const HERE_TEXT: &str = "./";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Atom {
    /// A folder of the path: the path up to and with its `/`, this many
    /// bytes of it.
    Dir(usize),
    /// The path's last part.
    Name,
    /// A window with no path yet.
    Untitled,
    Label,
    /// A lens the window has (`Head::lenses`, by its place there),
    /// after its path: its icon, or its name where it has none -- lit
    /// while the lens is on, quiet while it is not, and pressed to
    /// change that.
    Lens(usize),
    /// A verb, by its icon in `icons::ICONS`.
    Verb(usize),
    /// A tool's word for the window (`Head::words`), drawn as the word.
    Word(usize),
    /// What is typed after a folder while the path's picker is down: the
    /// path being chosen, in the tag itself.
    Typed,
    /// A running process, in the session's tag (by its id): its name, on
    /// a pill.
    Proc(apex_core::Seq),
    /// ... and the × on its pill that ends it.
    ProcKill(apex_core::Seq),
    /// Between what the window is called and where it is: a cell left
    /// clear, a small `›` drawn in it, at the middle of the row.
    Sep,
}

/// Where `path` goes on past `base` (a directory, with its slash) when it
/// is inside it or is it: `base`'s length. None when it is elsewhere, or
/// there is no base.
fn inside(path: &str, base: &str) -> Option<usize> {
    (!base.is_empty() && base.ends_with('/') && path.starts_with(base)).then_some(base.len())
}

/// A lens a window has, as its tag draws it: its name, its icon where
/// it has one, whether it is on, and whether a press changes that (not
/// a window that is a preview and nothing else).
#[derive(Clone, Debug, PartialEq)]
pub struct LensChip {
    pub name: String,
    pub mark: Option<crate::icons::Mark>,
    /// The drawing is a filled one, of a lens that is on: it says so
    /// itself, and no chip under it need.
    pub filled: bool,
    pub on: bool,
    pub toggles: bool,
}

/// The head of a window's tag, laid out before its text on its first
/// line: its label when it has one, a gap, its path as a path is
/// written, the verbs, the divider (and, apart from them at the row's
/// right, the status, the one thing on a pill).
#[derive(Clone, Default, Debug)]
pub struct Head {
    pub text: String,
    pub atoms: Vec<(usize, usize, Atom)>,
    /// The gap after the path, set in the mono face's wider space.
    pub gap: Option<usize>,
    /// The path of a window that has a label, which is what it is
    /// called: the display bytes of the path, drawn quiet whatever
    /// parts it is made of, its name too.
    pub place: Option<(usize, usize)>,
    /// The divider's cell, a hairline drawn in it.
    pub bar: Option<usize>,
    /// Where the path's picker's caret is, in what is typed.
    pub caret: Option<usize>,
    /// Icons drawn in the head that are not a verb's: where each one's
    /// cell is, and which (the session's directory's mark at the head of
    /// a path, the chevrons of the session's tag).
    pub glyphs: Vec<(usize, usize)>,
    /// The window's status: not in the head's text, but on a pill of its
    /// own at the right of the tag's first row, the text wrapping short
    /// of it.
    pub status: Option<StatusChip>,
    /// The lenses the window has, on it or not (`Atom::Lens` indexes
    /// them).
    pub lenses: Vec<LensChip>,
    /// The words the window always has from the tools (`tag` rules), in
    /// the head after apex's verbs: `Atom::Word` indexes them.
    pub words: Vec<String>,
}

impl Head {
    /// `split`: the path's folders each a part of their own (a file's
    /// or a directory's path, not a URL); `untitled`: no path is shown
    /// as Untitled (a window that could have one), else as nothing.
    #[cfg(test)]
    pub fn build(path: &str, label: Option<&str>, verbs: &[&str], split: bool, untitled: bool) -> Head {
        Head::build_in(path, label, None, verbs, split, untitled, "")
    }

    /// `build`, a path inside `base` (the session's directory, with its
    /// slash) drawn from there on, after the directory's mark and a slash
    /// (`here`): `src/main.rs` in it as the mark, `/src/main.rs`; a file
    /// in the directory itself as the mark, `/README.md`, so that every
    /// path has its directory as a part to press; `base` itself as the
    /// mark and its slash alone. Only drawn so: the parts are still the
    /// whole path's (`Atom::Dir`'s length is the whole path's, the mark's
    /// `base`'s), so a click on one lists where it really is and B3
    /// plumbs the path to there.
    #[allow(clippy::too_many_arguments)]
    pub fn build_in(path: &str, label: Option<&str>, status: Option<StatusChip>, verbs: &[&str], split: bool, untitled: bool, base: &str) -> Head {
        let mut h = Head::default();
        h.says(status);
        h.path(path, label, split, untitled, base);
        h.rest(verbs);
        h
    }

    /// The head while the path's picker is down: the folder listed, then
    /// what is typed after it (`cursor` characters in, the caret there
    /// when `caret`), then the rest as ever.
    #[cfg(test)]
    pub fn picking(dir: &str, typed: &str, cursor: usize, caret: bool, label: Option<&str>, verbs: &[&str]) -> Head {
        Head::picking_in(dir, typed, cursor, caret, label, None, verbs, "")
    }

    /// `picking`, the folder drawn relative to `base` when it is in it or
    /// is it (as `build_in` draws a path): after the directory's mark.
    #[allow(clippy::too_many_arguments)]
    pub fn picking_in(dir: &str, typed: &str, cursor: usize, caret: bool, label: Option<&str>, status: Option<StatusChip>, verbs: &[&str], base: &str) -> Head {
        let mut h = Head::default();
        h.says(status);
        h.label(label);
        // every part a folder: the name is being typed
        let start = inside(dir, base);
        if let Some(k) = start {
            h.here(Atom::Dir(k));
        }
        let mut from = start.unwrap_or(0);
        let skip = from;
        for (i, c) in dir.char_indices().skip_while(|(i, _)| *i < skip) {
            if c == '/' {
                h.push(&dir[from..=i], Some(Atom::Dir(i + 1)));
                from = i + 1;
            }
        }
        let a = h.text.len();
        h.text.push_str(typed);
        h.atoms.push((a, h.text.len(), Atom::Typed));
        if caret {
            h.caret = Some(a + typed.char_indices().nth(cursor).map_or(typed.len(), |(i, _)| i));
        }
        h.rest(verbs);
        h
    }

    /// The session's tag's head: its running processes, each a pill of
    /// its name and a × (`Atom::Proc`, `Atom::ProcKill`); with `after`
    /// (the session's directory drawn before it) a chevron first, and
    /// one between the pills and the text: directory › pills › text.
    pub fn procs(procs: &[(apex_core::Seq, String)], after: bool) -> Head {
        let mut h = Head::default();
        if after {
            h.chevron();
        }
        for (i, (id, name)) in procs.iter().enumerate() {
            if i > 0 {
                h.push(" ", None);
            }
            // the pill's room inside it, as a label's
            h.push(&format!(" {name}\u{2009}"), Some(Atom::Proc(*id)));
            let mut cell = [0u8; 4];
            h.push(ICON_CELL.encode_utf8(&mut cell), Some(Atom::ProcKill(*id)));
            h.push(" ", None);
        }
        if !procs.is_empty() {
            h.chevron();
        }
        h
    }

    /// A chevron, faint, and a space: what comes next is in what came
    /// before (the title bar's directory › its processes › its text).
    fn chevron(&mut self) {
        // (the same small `›` a window's tag has between its parts)
        self.sep();
    }

    /// The session's directory as a part of a path: `./`, as a shell
    /// writes it -- `./README.md`, `./src/main.rs`, `./` for the
    /// directory. `atom` is what it is in this path: the folder a path
    /// inside it starts from (`Atom::Dir`, of the directory's length), or
    /// the name, the path being the directory itself. Only drawn so: what
    /// is copied or plumbed from it is the path.
    fn here(&mut self, atom: Atom) {
        self.push(HERE_TEXT, Some(atom));
    }

    /// Whether the directory starts from the session's (`./`), as a
    /// folder of it.
    pub fn from_here(&self) -> bool {
        self.atoms.iter().find(|a| matches!(a.2, Atom::Dir(_))).is_some_and(|a| &self.text[a.0..a.1] == HERE_TEXT)
    }

    fn push(&mut self, t: &str, atom: Option<Atom>) {
        let a = self.text.len();
        self.text.push_str(t);
        if let Some(atom) = atom {
            self.atoms.push((a, self.text.len(), atom));
        }
    }

    /// The path's folders as drawn, in order: those before its name (not
    /// while its picker is down, whose folders are where the typing is).
    pub fn path_dirs(&self) -> Vec<(usize, usize, Atom)> {
        if self.atoms.iter().any(|a| a.2 == Atom::Typed) {
            return Vec::new();
        }
        self.atoms.iter().filter(|a| matches!(a.2, Atom::Dir(_))).copied().collect()
    }

    /// The path shortened to a suffix: its first `n` folders put away
    /// behind `⋯/` -- a folder itself, the last of those put away, which
    /// B1 lists and B3 plumbs as it would have -- the rest as they were,
    /// the name always. Unchanged when there are not `n` to put away.
    pub fn elided(&self, n: usize) -> Head {
        let dirs = self.path_dirs();
        if n == 0 || n > dirs.len() {
            return self.clone();
        }
        let (start, end) = (dirs[0].0, dirs[n - 1].1);
        let hidden = dirs[n - 1].2;
        // the midline ellipsis: centred on the line, as the text's ink is
        const ELLIPSIS: &str = "⋯/";
        let at = |p: usize| if p >= end { p + start + ELLIPSIS.len() - end } else { p };
        let mut h = Head { text: format!("{}{ELLIPSIS}{}", &self.text[..start], &self.text[end..]), status: self.status.clone(), lenses: self.lenses.clone(), words: self.words.clone(), ..Head::default() };
        h.atoms.push((start, start + ELLIPSIS.len(), hidden));
        h.atoms.extend(self.atoms.iter().filter(|a| a.1 <= start || a.0 >= end).map(|&(a, b, x)| (at(a), at(b), x)));
        h.atoms.sort_by_key(|a| a.0);
        h.glyphs = self.glyphs.iter().filter(|g| g.0 < start || g.0 >= end).map(|&(p, i)| (at(p), i)).collect();
        h.gap = self.gap.map(at);
        h.place = self.place.map(|(a, b)| (at(a), at(b.max(end))));
        h.bar = self.bar.map(at);
        h.caret = self.caret.map(at);
        h
    }

    /// The label, when there is one, before the path: what the window
    /// is called where it is called anything (a terminal's title, a
    /// tool's name for its window), and then the gap.
    /// Where the label ends, before the `›` that parts it from a path:
    /// what to cut back to when there is no path.
    fn label(&mut self, label: Option<&str>) -> Option<usize> {
        let l = label.filter(|l| !l.is_empty())?;
        self.push(l, Some(Atom::Label));
        let end = self.text.len();
        self.push(" ", None);
        self.sep();
        Some(end)
    }

    /// The status this head has to say, kept for its pill at the row's
    /// right: always there, whatever it says, so that nothing in the
    /// head moves as it comes and goes.
    fn says(&mut self, status: Option<StatusChip>) {
        self.status = status.filter(|s| !s.text.is_empty());
    }

    /// A chevron between two parts of the head, and the space after it.
    fn sep(&mut self) {
        self.push("|", Some(Atom::Sep));
        self.push(" ", None);
    }

    /// The label, if any, and then the path as a path is written: its
    /// folders each a part when `split`, then its name -- from `base` on
    /// as `./` when it is inside it; `./` alone when it is `base`. One
    /// thing is bright: the label, and then all of the path is quiet
    /// (`place`); else the path's last part, a file's name or a
    /// directory's last folder.
    fn path(&mut self, path: &str, label: Option<&str>, split: bool, untitled: bool, base: &str) {
        let labelled = self.label(label);
        let a = self.text.len();
        if path.is_empty() {
            if untitled {
                self.push("untitled", Some(Atom::Untitled));
            }
        } else if !split {
            self.push(path, Some(Atom::Name));
        } else if inside(path, base) == Some(path.len()) {
            self.here(Atom::Name);
        } else {
            let name = path.trim_end_matches('/').rfind('/').map_or(0, |i| i + 1);
            let mut from = 0;
            if let Some(k) = inside(path, base) {
                self.here(Atom::Dir(k));
                from = k;
            }
            let skip = from;
            for (i, c) in path[..name].char_indices().skip_while(|(i, _)| *i < skip) {
                if c == '/' {
                    self.push(&path[from..=i], Some(Atom::Dir(i + 1)));
                    from = i + 1;
                }
            }
            if name < path.len() {
                self.push(&path[name..], Some(Atom::Name));
            }
        }
        if let Some(end) = labelled {
            if self.text.len() > a {
                self.place = Some((a, self.text.len()));
            } else {
                // a label and no path: nothing for the chevron to part
                self.text.truncate(end);
                self.atoms.retain(|x| x.0 < end);
            }
        }
    }

    /// The label cut to its first `n` characters and an ellipsis, the
    /// rest as it was, further back by the difference. Unchanged when it
    /// is no longer than that.
    pub fn cropped(&self, n: usize) -> Head {
        let Some(&(a, b, _)) = self.atoms.iter().find(|x| x.2 == Atom::Label) else { return self.clone() };
        let label = &self.text[a..b];
        let Some((cut, _)) = label.char_indices().nth(n) else { return self.clone() };
        let short = format!("{}…", label[..cut].trim_end());
        let end = a + short.len();
        let at = |p: usize| if p >= b { p + end - b } else { p };
        let mut h = Head { text: format!("{}{short}{}", &self.text[..a], &self.text[b..]), status: self.status.clone(), lenses: self.lenses.clone(), words: self.words.clone(), ..Head::default() };
        h.atoms = self.atoms.iter().map(|&(p, q, x)| if x == Atom::Label { (a, end, x) } else { (at(p), at(q), x) }).collect();
        h.glyphs = self.glyphs.iter().map(|&(p, i)| (at(p), i)).collect();
        h.gap = self.gap.map(at);
        h.place = self.place.map(|(p, q)| (at(p), at(q)));
        h.bar = self.bar.map(at);
        h.caret = self.caret.map(at);
        h
    }

    /// How many characters the label has.
    pub fn label_len(&self) -> usize {
        self.atoms.iter().find(|x| x.2 == Atom::Label).map_or(0, |&(a, b, _)| self.text[a..b].chars().count())
    }

    /// The lenses the window has, beside what it is called -- its label,
    /// or with none its path, whose name is that: each its icon in a
    /// cell, or its name where it has none. A lens is a way of seeing
    /// the thing named, not a part of where it is. They are states of
    /// the one window -- on, or not -- and change nothing else of its
    /// tag.
    pub fn with_lenses(mut self, lenses: &[LensChip]) -> Head {
        let Some(bar) = self.bar.filter(|_| !lenses.is_empty()) else { return self };
        let label = self.atoms.iter().filter(|a| a.2 == Atom::Label).map(|a| a.1).max();
        let path = self.atoms.iter().filter(|a| matches!(a.2, Atom::Dir(_) | Atom::Name | Atom::Untitled | Atom::Typed)).map(|a| a.1).max();
        let at = label.or(path).unwrap_or(0);
        let mut ins = String::new();
        let mut atoms = Vec::new();
        for (i, l) in lenses.iter().enumerate() {
            if at > 0 || i > 0 {
                ins.push(' ');
            }
            let a = at + ins.len();
            match l.mark {
                Some(_) => ins.push(ICON_CELL),
                None => ins.push_str(&l.name),
            }
            atoms.push((a, at + ins.len(), Atom::Lens(i)));
        }
        if at == 0 {
            ins.push(' ');
        }
        let by = ins.len();
        let after = |p: usize| if p >= at { p + by } else { p };
        self.text.insert_str(at, &ins);
        for x in self.atoms.iter_mut().filter(|x| x.0 >= at) {
            *x = (x.0 + by, x.1 + by, x.2);
        }
        self.atoms.extend(atoms);
        self.atoms.sort_by_key(|a| a.0);
        for g in self.glyphs.iter_mut() {
            g.0 = after(g.0);
        }
        self.bar = Some(bar + by);
        self.caret = self.caret.map(after);
        self.lenses = lenses.to_vec();
        self
    }

    /// The tools' words for the window after apex's verbs, before the
    /// divider: words of the head, so no edit of the tag takes them
    /// away.
    pub fn with_words(mut self, words: &[String]) -> Head {
        let Some(bar) = self.bar.filter(|_| !words.is_empty()) else { return self };
        self.text.truncate(bar);
        for (i, w) in words.iter().enumerate() {
            // (one apex has a drawing for -- a PDF's Highlight and Note --
            // is drawn as a verb is, and run as one: the icon's name is
            // the word)
            match crate::icons::verb(w) {
                Some(icon) => {
                    let mut cell = [0u8; 4];
                    self.push(ICON_CELL.encode_utf8(&mut cell), Some(Atom::Verb(icon)));
                }
                None => self.push(w, Some(Atom::Word(i))),
            }
            self.push(" ", None);
        }
        self.words = words.to_vec();
        self.bar = Some(self.text.len());
        self.push("| ", None);
        self
    }

    /// After what it is called and where it is: the verbs, the divider;
    /// the status kept for its pill.
    fn rest(&mut self, verbs: &[&str]) {
        if !self.text.is_empty() {
            self.push(" ", None);
        }
        for v in verbs {
            if let Some(i) = crate::icons::verb(v) {
                let mut cell = [0u8; 4];
                self.push(ICON_CELL.encode_utf8(&mut cell), Some(Atom::Verb(i)));
                self.push(" ", None);
            }
        }
        self.bar = Some(self.text.len());
        self.push("| ", None);
    }
}

/// What a calm tag's first line says in place of its head
/// (`Source::alias`), if it does: not where the head has a lens, which
/// stands after its path and is to be seen.
fn aliased<'a>(pp: &'a Prepaint, line: &LineInfo) -> Option<&'a SharedString> {
    pp.alias.as_ref().filter(|_| line.head > 0 && !line.atoms.iter().any(|a| matches!(a.2, Atom::Lens(_))))
}

/// `alias` drawn at `at` in a row `lh` high, cut to `most` wide with an
/// ellipsis ending it: in the full ink, as a name is, and in the tag's
/// plain face, a weight under a name's -- it is what the text says, and
/// no name anybody gave it.
fn paint_alias(window: &mut Window, alias: &SharedString, fontspec: &FontSpec, at: Point<Pixels>, lh: Pixels, most: Pixels, cx: &mut App) {
    let font = fontspec.font.clone();
    let shaped = |window: &Window, t: SharedString| {
        let run = TextRun { len: t.len(), font: font.clone(), color: rgb(crate::theme::theme().text).into(), background_color: None, underline: None, strikethrough: None };
        window.text_system().shape_line(t, fontspec.size, &[run], None)
    };
    let mut line = shaped(window, alias.clone());
    if line.width > most {
        let dots = shaped(window, "…".into()).width;
        let mut end = line.closest_index_for_x(most - dots).min(alias.len());
        while !alias.is_char_boundary(end) {
            end -= 1;
        }
        let cut = alias[..end].trim_end();
        if cut.is_empty() {
            return;
        }
        line = shaped(window, format!("{cut}…").into());
    }
    let _ = line.paint(at, lh, gpui::TextAlign::Left, None, window, cx);
}

/// How far a calm tag's line is drawn, in display bytes
/// (`Source::calm`): to the end of what it is called and its lenses,
/// which the head begins with; none of a line that has no head.
fn kept(atoms: &[(usize, usize, Atom)], head: usize) -> usize {
    atoms.iter().filter(|a| a.0 < head && matches!(a.2, Atom::Label | Atom::Dir(_) | Atom::Name | Atom::Untitled | Atom::Typed | Atom::Lens(_))).map(|a| a.1).max().unwrap_or(0)
}

/// A line as it is shaped, each tab a space (widened to its tab stop
/// once shaped: `retab`), byte for byte where it was; and the
/// display-byte to rune map.
fn spaced(src: &str, start: usize) -> (String, Vec<usize>) {
    let mut map = Vec::with_capacity(src.len() + 1);
    let mut r = start;
    for c in src.chars() {
        map.extend(std::iter::repeat_n(r, c.len_utf8()));
        r += 1;
    }
    map.push(r);
    (src.replace('\t', " "), map)
}

/// `line` laid out again with its tabs (the display offsets `tabs`, each
/// shaped as a space) reaching tab stops `maxtab` apart, and wrapped
/// `wrap` wide (`tab_layout`): its glyphs moved, and its rows found
/// afresh, so that whatever asks it where an offset is, or which offset
/// is at a point, agrees with what is drawn.
fn retab(line: &mut WrappedLine, tabs: &[usize], maxtab: Pixels, wrap: Option<Pixels>) {
    let new = {
        let lay = &line.unwrapped_layout;
        let at: Vec<(usize, usize)> = lay.runs.iter().enumerate().flat_map(|(r, run)| (0..run.glyphs.len()).map(move |g| (r, g))).collect();
        let glyph = |&(r, g): &(usize, usize)| &lay.runs[r].glyphs[g];
        let cells: Vec<Cell> = at
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let g = glyph(p);
                let next = at.get(i + 1).map_or(lay.width, |q| glyph(q).position.x);
                Cell { ch: line.text[g.index..].chars().next().unwrap_or(' '), adv: f32::from(next - g.position.x), tab: tabs.binary_search(&g.index).is_ok() }
            })
            .collect();
        let (xs, width, rows) = tab_layout(&cells, f32::from(maxtab), wrap.map(f32::from));
        let mut runs = lay.runs.clone();
        let mut glyphs: Vec<Vec<gpui::ShapedGlyph>> = runs.iter_mut().map(|r| std::mem::take(&mut r.glyphs).into_vec()).collect();
        for (&(r, g), x) in at.iter().zip(xs) {
            glyphs[r][g].position.x = px(x);
        }
        for (run, glyphs) in runs.iter_mut().zip(glyphs) {
            run.glyphs = gpui::ShapedGlyphs::from_vec(glyphs);
        }
        let unwrapped = LineLayout { font_size: lay.font_size, width: px(width), ascent: lay.ascent, descent: lay.descent, runs, len: lay.len };
        let wrap_boundaries = rows.iter().map(|&i| WrapBoundary { run_ix: at[i].0, glyph_ix: at[i].1 }).collect();
        WrappedLineLayout { unwrapped_layout: Arc::new(unwrapped), wrap_boundaries, wrap_width: wrap }
    };
    let slot: &mut Arc<WrappedLineLayout> = line;
    *slot = Arc::new(new);
}

/// One glyph of a line for `tab_layout`: its character, how far it
/// advances as shaped, and whether it stands for a tab.
#[derive(Clone, Copy)]
struct Cell {
    ch: char,
    adv: f32,
    tab: bool,
}

/// Where a line's glyphs go (`cells`), each tab widened to the next tab
/// stop -- a multiple of `maxtab` from the start of its row -- as
/// libframe's `_frnewwid0` widens them: a tab already on a stop goes on
/// to the next, and one that would come out narrower than its own
/// (a space's) width, or reach past the row's end, is that width. With
/// `wrap`, the line is wrapped that wide as gpui wraps a line
/// (`compute_wrap_boundaries`): after a space before a word, or before
/// any other mark, or where a word itself overflows; each row's tabs
/// counted from where it starts. The glyphs' x across the unwrapped line,
/// its width, and the glyph each row after the first starts at.
fn tab_layout(cells: &[Cell], maxtab: f32, wrap: Option<f32>) -> (Vec<f32>, f32, Vec<usize>) {
    let mut xs = vec![0.; cells.len()];
    let mut rows = Vec::new();
    let first_ink = cells.iter().position(|c| c.ch != ' ').unwrap_or(cells.len());
    let (mut row, mut row_x) = (0, 0.);
    'rows: loop {
        let mut x = row_x;
        let mut candidate = None;
        for i in row..cells.len() {
            let c = cells[i];
            xs[i] = x;
            let mut adv = c.adv;
            if c.tab && maxtab > 0. {
                // (a little give, so a tab just short of a stop by the
                // sum of the glyphs' rounding is on it)
                let rel = x - row_x;
                let stop = ((rel + 0.02) / maxtab).floor() * maxtab + maxtab;
                if stop - rel >= c.adv && wrap.is_none_or(|w| stop <= w) {
                    adv = stop - rel;
                }
            }
            let prev = if i > 0 { cells[i - 1].ch } else { '\0' };
            let inked = first_ink < i;
            if i > row && inked && c.ch != ' ' && (!is_word_char(c.ch) || prev == ' ') {
                candidate = Some(i);
            }
            x += adv;
            if wrap.is_some_and(|w| x - row_x > w) && i > row {
                row = candidate.unwrap_or(i);
                row_x = xs[row];
                rows.push(row);
                continue 'rows;
            }
        }
        return (xs, x, rows);
    }
}

/// gpui's `LineWrapper::is_word_char`: a character a line is not
/// wrapped before when it follows another.
fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || matches!(c, '\u{00C0}'..='\u{024F}' | '\u{0400}'..='\u{04FF}' | '\u{1E00}'..='\u{1EFF}' | '\u{0300}'..='\u{036F}' | '\u{0980}'..='\u{09FF}')
        || matches!(c, '-' | '_' | '.' | '\'' | '’' | '‘' | '$' | '%' | '@' | '#' | '^' | '~' | ',' | '=' | ':' | ';')
        || matches!(c, '!' | ')' | ']' | '}' | '"' | '”' | '»' | '…' | '⋯')
        || matches!(c, '\u{202F}' | '\u{00A0}' | '\u{2011}')
}

/// How far apart `fontspec`'s tab stops are: its `tabstop` widths of
/// '0', as acme's frame's `maxtab`.
fn tab_width(window: &Window, fontspec: &FontSpec) -> Pixels {
    let run = TextRun { len: 1, font: fontspec.font.clone(), color: gpui::black(), background_color: None, underline: None, strikethrough: None };
    window.text_system().shape_line(SharedString::new_static("0"), fontspec.size, &[run], None).width * fontspec.tabstop as f32
}

/// What the element needs from the app for one view.
pub struct Source {
    pub kind: Kind,
    /// A window's tag: what it shows before its text.
    pub head: Option<Head>,
    /// A body scrolled by the pixel (the trackpad): how far its text is
    /// moved up from the top of the row its origin is on, negative when
    /// pulled down past the start.
    pub shift: f32,
    pub mono: bool,
    /// A body's window's `Tab`: its tab stops this many widths of '0'
    /// apart.
    pub tabstop: usize,
    pub dirty: bool,
    /// Dirty, and the file (or directory) changed on disk since.
    pub stale: bool,
    /// A tag whose window is at work (a tool behind it, a page
    /// loading): its name shimmers.
    pub working: bool,
    /// A tag whose window has an icon to stand where its handle does
    /// (`icons::of_window`, where the user asks for icons).
    pub icon: Option<crate::icons::HandleIcon>,
    /// A tag whose window's work says how far along it is, in percent
    /// (`Node::window_progress`): its status's pill, filled that far.
    pub progress: Option<u8>,
    /// This client no longer leads (its leases went elsewhere): the top
    /// row's square says so.
    pub fenced: bool,
    /// The pointer is on it: a tag's commands in the ink, quiet otherwise
    /// (`Theme::tag_inks`).
    pub hovered: bool,
    /// A window's tag that is not where the user is
    /// (`Acme::quiet`): it draws what the window is called and
    /// how it stands -- its handle, its label and path, its lenses,
    /// its status's pill -- and none of what is to be run or typed
    /// there: apex's verbs, the tools' words, its own text, with its
    /// selection and caret (`kept`). All of it is laid out as ever, so
    /// the tag is as high and nothing in it moves as it comes back.
    pub calm: bool,
    /// The tag of the window the keys are in: where a name glows
    /// (`theme::name_glow`), as the caret does -- light is where the
    /// user is, and every other name as crisp as it is set.
    pub keyed: bool,
    /// What a calm tag says in place of its head, of a text nobody has
    /// named, in a window folded to its tag (`Acme::tag_alias`; an open
    /// one's text is there to be read): how the text starts, where `untitled`
    /// and its directory are the same from one such window to the next.
    /// Drawn over the head's room and not laid out (`paint_alias`): the
    /// tag is as high as ever, and the head as it was under the pointer.
    pub alias: Option<SharedString>,
    /// Its outer corners rounded, as the top (a tag) or the foot (a body)
    /// of a card: (top, bottom).
    pub round: (bool, bool),
    /// A body's scrollbar: whether it is in use (its bar in the full
    /// ink), and when it is to be drawn again, if it is
    /// (`Acme::scroller`).
    pub scroller: (bool, Option<std::time::Instant>),
    /// A column grown to the whole row, others hidden behind it: its
    /// grip squared.
    pub hiding: bool,
    /// The keys go here: its caret is the blue one, and whether it shows
    /// just now (it blinks). None for any other view, whose caret is the
    /// quiet one.
    pub key_caret: Option<bool>,
    /// The top row with the session's directory before it and nothing
    /// for its square to say: no room kept for the square, its head's
    /// chevron right after the directory.
    pub bare: bool,
    pub text: Text,
    pub sel: (usize, usize),
    pub origin: usize,
    pub hl: Option<(usize, usize, HlKind)>,
    /// What B2 just ran here, drawn as its sweep at this strength (0
    /// blinked off) while it goes (`app::ran_fade`).
    pub ran: Option<(usize, usize, f32)>,
    /// What was just copied here, and how far the band of light is
    /// across it (`shimmer`).
    pub copied: Option<(usize, usize, f32)>,
    /// A window tag's path just copied: the band across it, as `copied`.
    pub head_copied: Option<f32>,
    /// A window was just copied, by a reference to it: the band across
    /// its whole tag.
    pub bar_copied: Option<f32>,
    /// A window tag's path held by B2, or just run by it: drawn under
    /// B2's sweep at this strength, as `ran`.
    pub head_swept: Option<f32>,
    /// What a click would take here with the modifier held (⌘: B3's,
    /// ⌥: B2's), on a pill.
    pub hint: Option<(usize, usize, HlKind)>,
    /// A body: where its window's Look word is, washed faintly while a
    /// look goes on there (`Acme::look_marks`).
    pub marks: std::rc::Rc<Vec<(usize, usize)>>,
    /// A tag: its Look's argument struck through (a live look that found
    /// nothing).
    pub strike: Option<(usize, usize)>,
    pub want_visible: bool,
    /// Bring this position on screen when it is not: acme's `textshow`,
    /// the position `quarters` quarters of the window down (one for new
    /// errors text, three for a program's output into a win).
    pub show_at: Option<(usize, usize)>,
    /// A body drawn as the document its text describes (`Window::doc`).
    pub doc: Option<DocSrc>,
    /// A body drawn as the diff its text is (`Pane::diff`).
    pub diff: Option<DiffSrc>,
}

pub struct TextElement {
    pub acme: Entity<Acme>,
    pub view: ViewId,
}

pub struct Prepaint {
    /// A window tag's status's pill, at the right of its first row.
    pill: Option<Pill>,
    /// ... and the lenses its head has (`Head::lenses`).
    lenses: Vec<LensChip>,

    /// How far a line that does not wrap is scrolled across, and whether
    /// text is hidden past its start and past its end: faded out there.
    hscroll: Pixels,
    overflow: (bool, bool),
    kind: Kind,
    fontspec: FontSpec,
    lines: Vec<LineInfo>,
    rows: Vec<usize>,
    rows_end: bool,
    /// The text from the top row to the end of the last row in view: what
    /// the scrollbar's bar covers, as acme's covers the runes its frame
    /// shows.
    shown: (usize, usize),
    text_len: usize,
    total_lines: usize,
    first_line: usize,
    sel: (usize, usize),
    hl: Option<(usize, usize, HlKind)>,
    ran: Option<(usize, usize, f32)>,
    copied: Option<(usize, usize, f32)>,
    head_copied: Option<f32>,
    bar_copied: Option<f32>,
    head_swept: Option<f32>,
    hint: Option<(usize, usize, HlKind)>,
    marks: std::rc::Rc<Vec<(usize, usize)>>,
    strike: Option<(usize, usize)>,
    dirty: bool,
    stale: bool,
    working: bool,
    icon: Option<crate::icons::HandleIcon>,
    fenced: bool,
    /// A tag that draws its name alone (`Source::calm`).
    calm: bool,
    keyed: bool,
    alias: Option<SharedString>,
    round: (bool, bool),
    scroller: (bool, Option<std::time::Instant>),
    /// The pointer in the scrollbar's lane, or its outline out.
    lane: bool,
    chosen: Option<usize>,
    /// The Look's word's places down it, every one in the text
    /// (`Acme::look_ticks`), and how far through the text the one the
    /// selection is on is.
    ticks: std::rc::Rc<Vec<(f32, f32)>>,
    here: Option<f32>,
    hiding: bool,
    key_caret: Option<bool>,
    bare: bool,
    /// A document's (`TextLayout`'s), and the status drawn at its foot.
    doc: bool,
    row_px: Vec<f32>,
    top_row: usize,
    foot_room: Pixels,
    span: Option<usize>,
    foot: Option<Foot>,
    /// The pointer, when it is on a code block of this document, whose
    /// copy handle then shows; and the block whose handle says it has
    /// copied, until when (`Acme::code_handle`).
    handle: Option<(Point<Pixels>, Option<(u32, std::time::Instant)>)>,
}

/// How wide the fade is where a line that does not wrap goes on out of
/// sight: less than the room `tag_scroll` keeps past the caret, so the
/// caret is never in it.
const FADE: f32 = 20.;

/// How far a tag that does not wrap (`view`, its `lines`) is scrolled
/// across, `room` wide: as it was, unless its caret at `q` would be out of
/// view, or nearer an edge than a little; then just far enough that it
/// is not. Never past the text's end more than that little.
fn tag_scroll(acme: &mut Acme, view: ViewId, lines: &[LineInfo], q: usize, room: Pixels) -> Pixels {
    const AIR: f32 = 24.;
    let air = px(AIR).min(room / 3.);
    let mut s = px(acme.tag_scroll.get(&view).copied().unwrap_or(0.));
    if let Some(l) = lines.iter().find(|l| l.start <= q && q <= l.end) {
        let x = l.layout.unwrapped_layout.x_for_index(l.to_disp(q));
        if x - s > room - air {
            s = x - room + air;
        }
        if x - s < air {
            s = x - air;
        }
    }
    let widest = lines.iter().map(|l| l.layout.unwrapped_layout.width).fold(px(0.), |a, b| a.max(b));
    s = s.min(widest - room + air).max(px(0.));
    acme.tag_scroll.insert(view, f32::from(s));
    s
}

/// The row to have at the top so that the row `q` is on starts `room`
/// down the view (or as near as whole rows come without going over),
/// counting rows as the lines wrap: a long line of output is many rows,
/// and counting it as one leaves what was to be shown below the bottom.
/// The rest of `q`'s line is kept in the `height` when it can be. The
/// top row may be any row of a line, as acme's origin may be anywhere.
fn top_for(window: &Window, text: &apex_core::text::Text, fontspec: &FontSpec, wrap: Option<Pixels>, q: usize, room: Pixels, height: Pixels) -> usize {
    let lh = fontspec.line_height;
    let text_len = text.len();
    let line = |n: usize| text.line_range(n).map(|(s, e)| shape(window, &text.slice(s, e), s, e, e < text_len, fontspec, None, 1., wrap, px(0.), None, None));
    let cl = text.line_of(q.min(text_len));
    let Some(li) = line(cl) else { return 0 };
    let r = li.row_of(q);
    // (a line taller than the view cannot be kept in it: `q` goes where
    // it was to go)
    let rest = lh * (li.subs.len() - r) as f32;
    let room = if rest <= height { room.min(height - rest) } else { room }.max(px(0.));
    let mut up = (room / lh).floor() as usize;
    let starts = li.row_starts();
    if up <= r {
        return starts[r - up];
    }
    up -= r;
    let mut n = cl;
    while n > 0 {
        n -= 1;
        let Some(li) = line(n) else { break };
        let starts = li.row_starts();
        if up <= starts.len() {
            return starts[starts.len() - up];
        }
        up -= starts.len();
    }
    0
}

/// How a tag's text is inked: in `text` (the user's words in a window's
/// tag; a column's tag and the top row, all commands, faint until the
/// pointer is on them), a head's verbs in `rest`.
#[derive(Clone, Copy)]
pub struct Tint {
    pub rest: Hsla,
    pub text: Hsla,
    /// The tag's selection: what of its secondary ink is in it is drawn in
    /// the primary, which reads on the selection where the secondary may
    /// not (a column tag's, on a dark ground).
    pub sel: (usize, usize),
}

/// A status's pill as a tag lays it out: its words shaped, its icon, the
/// gap between them (half a space), its tint and its ink, and how wide
/// it all is with its padding.
struct Pill {
    /// Said plainly, on no pill: words in the quiet ink at the row's
    /// right. What a window at work says of it, and what was said and
    /// has been seen -- a pill is for what wants the user.
    plain: bool,
    line: gpui::ShapedLine,
    icon: Option<usize>,
    /// The dot of one that wants the user, in its tone's colour.
    dot: Option<u32>,
    gap: Pixels,
    hue: u32,
    ink: Hsla,
    width: Pixels,
    /// Plain words, as the band over words at work lifts them, a step
    /// at a time toward the pill they are on (`shimmer::work_band`):
    /// the last as far as it lifts them.
    lit: Vec<gpui::ShapedLine>,
    /// How far along the work is, when it says: the pill filled that
    /// far (`Theme::pill_fill`), and its words over the fill lifted
    /// toward that.
    at: Option<u8>,
    lit_in: Vec<gpui::ShapedLine>,
}

/// Padding inside a status's pill, each side; room left of it before the
/// tag's text, and right of it to the tag's edge.
const PILL_PAD: f32 = 6.;
const PILL_GAP: f32 = 8.;
const PILL_RIGHT: f32 = 4.;

/// Status `s`'s pill in `fontspec`, no wider than `most` (its words cut
/// short, an ellipsis ending them, until it is); filled as far as `at`,
/// where it is of work that says how far along it is.
fn pill(window: &Window, fontspec: &FontSpec, s: &StatusChip, at: Option<u8>, most: Pixels) -> Option<Pill> {
    let th = crate::theme::theme();
    let plain = !s.asks && s.tone.is_none();
    let hue = if s.asks { th.stale } else { th.accent };
    let at = at.filter(|_| plain);
    // (on a fill the quiet ink would not read)
    let quiet = if at.is_some() { th.text } else { th.text_dim };
    let ink: Hsla = if plain { rgb(quiet).into() } else { rgb(mix(hue, th.text, if s.asks { 0.5 } else { 0.35 })).into() };
    // (plain words have no mark before them: the name's motion says
    // the work)
    let mark = !plain && (s.icon.is_some() || s.tone.is_some());
    let ts = window.text_system();
    let shaped_in = |t: &str, ink: Hsla| {
        let run = TextRun { len: t.len(), font: fontspec.font.clone(), color: ink, background_color: None, underline: None, strikethrough: None };
        ts.shape_line(SharedString::from(t.to_string()), fontspec.size, &[run], None)
    };
    let shaped = |t: &str| shaped_in(t, ink);
    // half a space between the icon and the words
    let gap = shaped(" ").width / 2.;
    let side = if mark { fontspec.size + gap } else { px(0.) };
    let mut words: Vec<char> = s.text.chars().collect();
    loop {
        let text: String = if words.len() < s.text.chars().count() { format!("{}…", words.iter().collect::<String>().trim_end()) } else { s.text.clone() };
        let line = shaped(&text);
        let width = px(PILL_PAD * 2.) + side + line.width;
        if width <= most || words.len() <= 1 {
            // (plain words may be at work: lifted toward the pale pill)
            let under = th.tag_head().unwrap_or(th.tag_bg);
            let toward = |ground: u32| (1..=crate::shimmer::WORK_STEPS).map(|k| shaped_in(&text, rgb(crate::shimmer::work_ink(quiet, ground, k)).into())).collect();
            let lit = if plain && width <= most { toward(th.chip(under, 0.9)) } else { Vec::new() };
            let lit_in = if at.is_some() && width <= most { toward(th.pill_fill(under)) } else { Vec::new() };
            return (width <= most).then_some(Pill { plain, line, icon: s.icon.filter(|_| mark), dot: s.tone.map(|tone| th.tone(tone)), gap, hue, ink, width, lit, at, lit_in });
        }
        words.pop();
    }
}

/// The least of a label left when it is cut to fit.
const LABEL_LEAST: usize = 8;

/// A window tag's head made to fit one line, when its label and path are
/// long -- more than half the tag's width -- and are what make the tag
/// wrap. What is given up, in order, and only as much as it takes: the
/// path's leading folders, the fewest put away (`Head::elided`); then,
/// all of them away, the label's end (`Head::cropped`), down to a few
/// characters. The path's name is always kept. With room, all of it is
/// shown: None when the tag fits whole.
fn shortened(window: &Window, text: &apex_core::text::Text, fontspec: &FontSpec, wrap: Option<Pixels>, tint: Option<Tint>, head: &Head) -> Option<Head> {
    let wrap = wrap?;
    let dirs = head.path_dirs();
    let label = head.label_len();
    if dirs.is_empty() && label <= LABEL_LEAST {
        return None;
    }
    let (s, e) = text.line_range(0)?;
    let line = |h: &Head| shape(window, &text.slice(s, e), s, e, false, fontspec, None, 1., Some(wrap), px(0.), tint, Some(h));
    let whole = line(head);
    if whole.subs.len() <= 1 {
        return None;
    }
    // the label and the path: from the head's start to the path's end
    let end = head.atoms.iter().filter(|a| matches!(a.2, Atom::Label | Atom::Dir(_) | Atom::Name)).map(|a| a.1).max()?;
    let lay = &whole.layout.unwrapped_layout;
    if lay.x_for_index(end) - lay.x_for_index(0) <= wrap / 2. {
        return None;
    }
    let fits = |h: &Head| line(h).subs.len() <= 1;
    // the fewest folders put away for one line -- shortened the same
    // however the tag's icons come and go, not whole again for want of a
    // pixel
    let least = elide_from(head);
    if least <= dirs.len() {
        if let Some(h) = (least..=dirs.len()).map(|n| head.elided(n)).find(|h| fits(h)) {
            return Some(h);
        }
    }
    // all of them away, and the label's end: the most of it that fits
    let bare = if least <= dirs.len() { head.elided(dirs.len()) } else { head.clone() };
    if label <= LABEL_LEAST {
        return (least <= dirs.len()).then_some(bare);
    }
    let (mut lo, mut hi) = (LABEL_LEAST, label - 1);
    if !fits(&bare.cropped(lo)) {
        return Some(bare.cropped(lo));
    }
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fits(&bare.cropped(mid)) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    Some(bare.cropped(lo))
}

/// Words that may say the session's directory (`sidebar::shown`: a
/// row's name, a card's place), drawn as they are written: the
/// directory is `./`, as a tag writes it, and no mark stands for it.
pub fn said(text: impl Into<SharedString>, _size: f32) -> gpui::AnyElement {
    let text: SharedString = text.into();
    text.into_any_element()
}

/// The fewest folders worth putting away behind `⋯/`: one, but two for a
/// path drawn from the session's directory's mark, which is no wider
/// than the `⋯/` that would stand for it (so a file in the directory
/// itself is never shortened: its mark is all the folders it shows).
fn elide_from(head: &Head) -> usize {
    if head.from_here() {
        2
    } else {
        1
    }
}

/// Where the session's directory's mark is drawn in its cell, whose left
/// is `x`, its middle at `middle` -- the middle of the capitals of the
/// text beside it, `text` high: a box two steps under the text's size
/// (10 points beside text of 13: a folder as tall as the letters reads
/// larger than they do), on whole points. The folder is in the middle
/// of its drawing's box (from 1 to 11 of its 12), so the box's middle is
/// the folder's.
fn here_box(x: Pixels, middle: Pixels, text: Pixels) -> Bounds<Pixels> {
    let side = (f32::from(text) * 10. / 13.).round().max(6.);
    let top = (f32::from(middle) - side / 2.).round();
    Bounds::new(point(x, px(top)), size(px(side), px(side)))
}

/// How tall a capital of the face is at its size, from the baseline:
/// what an icon set among capitals is centred on. Measured once per face
/// and size.
/// The small `›` between two parts of a head -- a window's tag's, the
/// session's row's, the title bar's: centred on `at`, `half` high
/// either side of it, in the quiet `ink`.
pub(crate) fn paint_sep(window: &mut Window, at: Point<Pixels>, half: Pixels, ink: Hsla) {
    let deep = half * 0.6;
    let mut p = gpui::PathBuilder::stroke(px(1.2));
    p.move_to(point(at.x - deep / 2., at.y - half));
    p.line_to(point(at.x + deep / 2., at.y));
    p.line_to(point(at.x - deep / 2., at.y + half));
    if let Ok(path) = p.build() {
        window.paint_path(path, ink.opacity(0.7));
    }
}

/// How high that `›` is either side of its middle, in the font the
/// tags are set in.
pub(crate) fn sep_half(window: &Window) -> Pixels {
    cap_height(window, &font_for(false)) * 0.42
}

fn cap_height(window: &Window, fs: &FontSpec) -> Pixels {
    let key = (fs.font.family.to_string(), f32::from(fs.size).to_bits());
    let h = CAPS.with(|m| m.borrow().get(&key).copied()).unwrap_or_else(|| {
        let ts = window.text_system();
        let id = ts.resolve_font(&fs.font);
        let h = ts.typographic_bounds(id, fs.size, 'H').map(|b| f32::from(b.origin.y + b.size.height)).ok().filter(|h| *h > 0.).unwrap_or(f32::from(fs.size) * 0.72);
        CAPS.with(|m| m.borrow_mut().insert(key, h));
        h
    });
    px(h)
}

fn shape(
    window: &Window,
    line_text: &str,
    start: usize,
    end: usize,
    has_newline: bool,
    fontspec: &FontSpec,
    hl: Option<(usize, usize, HlKind)>,
    fade: f32,
    wrap_width: Option<Pixels>,
    y: Pixels,
    tint: Option<Tint>,
    head: Option<&Head>,
) -> LineInfo {
    let (mut disp, mut map) = spaced(line_text, start);
    let hn = head.map_or(0, |h| h.text.len());
    let tabs: Vec<usize> = line_text.match_indices('\t').map(|(i, _)| hn + i).collect();
    if let Some(h) = head {
        disp.insert_str(0, &h.text);
        map.splice(0..0, std::iter::repeat_n(start, hn));
    }
    let del = icon_index("Del");
    let icon_at: Vec<(usize, usize)> = head
        .map(|h| {
            h.atoms
                .iter()
                .filter_map(|&(a, _, x)| match x {
                    Atom::Verb(i) => Some((a, i)),
                    Atom::ProcKill(_) => Some((a, del)),
                    // a lens's icon, where it is one of apex's own (a
                    // tool's is painted from its drawing: `paint`)
                    Atom::Lens(k) => match h.lenses.get(k).and_then(|l| l.mark.as_ref()) {
                        Some(crate::icons::Mark::Own(i)) => Some((a, *i)),
                        _ => None,
                    },
                    _ => None,
                })
                .chain(h.glyphs.iter().copied())
                .collect()
        })
        .unwrap_or_default();
    let glyph_cell = |a: usize| head.is_some_and(|h| h.glyphs.iter().any(|&(d, _)| a >= d && a < d + ICON_CELL.len_utf8()));
    let atom_of = |a: usize| head.and_then(|h| h.atoms.iter().find(|&&(p, q, _)| a >= p && a < q)).map(|x| x.2);
    let disp: SharedString = disp.into();
    let black = rgb(crate::theme::theme().text);
    let dimmed = rgb(crate::theme::theme().text_dim);
    let on_chip = rgb(crate::theme::theme().chip_ink());
    // a tag's name is set a weight heavier than the words after it, as a
    // title is over a toolbar's
    let strong = Font { weight: crate::fonts::weight(gpui::FontWeight::MEDIUM), ..fontspec.font.clone() };
    // an icon's cell: an em space in a face whose em space is an em (a
    // face's own may be narrower, or missing -- Styrene's -- and the
    // icons then stood on one another)
    let cell_face = Font { family: ".SystemUIFont".into(), ..fontspec.font.clone() };
    let mut info = LineInfo {
        start,
        end,
        has_newline,
        disp: disp.clone(),
        map,
        layout: WrappedLine::default(),
        y,
        subs: Vec::new(),
        colors: Vec::new(),
        strong: Vec::new(),
        bar: None,
        icons: Vec::new(),
        head: hn,
        atoms: head.map(|h| h.atoms.clone()).unwrap_or_default(),
        caret: head.and_then(|h| h.caret),
        lh: fontspec.line_height,
        indent: px(0.),
        above: px(0.),
        below: px(0.),
        gone: false,
        deco: None,
    };
    // the line cut where its ink or face changes: the sweep, and a head's
    // parts -- its folders, its name, its label, its verbs
    let n = disp.len();
    // the divider, a glyph left clear for the hairline drawn in its place
    let bar = head.and_then(|h| h.bar).map(|d| (d, d + 1));
    // the space after the path set in the mono face, whose space is
    // wider, for air between the path and the rest (a real advance, so
    // clicks agree with what is drawn)
    let gap = head.and_then(|h| h.gap).map(|p| (p, p + 1));
    let wide = font_for(true).font;
    let sweep = match hl {
        Some((lo, hi, _)) if lo < end && hi > start && lo < hi => Some((info.to_disp(lo.max(start)), info.to_disp(hi.min(end)))),
        _ => None,
    };
    let sweep_ink = rgb(crate::theme::theme().sweep(matches!(hl, Some((_, _, HlKind::Exec)))).1);
    // (what B2 ran, fading: its ink on the way back to the text's own)
    let fade = fade.clamp(0., 1.);
    let chosen = match tint.map(|t| t.sel) {
        Some((lo, hi)) if lo < end && hi > start && lo < hi => Some((info.to_disp(lo.max(start)), info.to_disp(hi.min(end)))),
        _ => None,
    };
    let mut cuts = vec![0, n, hn];
    for &(a, b, _) in head.map(|h| h.atoms.as_slice()).unwrap_or_default() {
        cuts.extend([a, b]);
    }
    for &(d, _) in head.map(|h| h.glyphs.as_slice()).unwrap_or_default() {
        cuts.extend([d, d + ICON_CELL.len_utf8()]);
    }
    if let Some((a, b)) = chosen {
        cuts.extend([a, b]);
    }
    if let Some((a, b)) = bar {
        cuts.extend([a, b]);
    }
    if let Some((a, b)) = gap {
        cuts.extend([a, b]);
    }
    if let Some((a, b)) = sweep {
        cuts.extend([a, b]);
    }
    cuts.sort_unstable();
    cuts.dedup();
    let mut runs = Vec::new();
    let mut colors = Vec::new();
    let mut named = Vec::new();
    for w in cuts.windows(2) {
        let (a, b) = (w[0], w[1]);
        if a >= b {
            continue;
        }
        let swept = sweep.is_some_and(|(lo, hi)| a >= lo && b <= hi);
        let selected = chosen.is_some_and(|(lo, hi)| a >= lo && b <= hi);
        let atom = atom_of(a);
        // (a chevron's cell is clear as the divider's is)
        let is_bar = bar.is_some_and(|(p, q)| a >= p && b <= q) || atom == Some(Atom::Sep);
        // where the window is: quiet, whatever part of it this is
        let placed = head.and_then(|h| h.place).is_some_and(|(p, q)| a >= p && b <= q);
        let color = if is_bar {
            gpui::transparent_black()
        } else if swept && fade >= 1. {
            sweep_ink
        } else if selected {
            black
        } else if a < hn {
            match atom {
                _ if placed => dimmed,
                Some(Atom::Name | Atom::Typed | Atom::Label) => black,
                // a tool's word: as the words after it are, to be read
                Some(Atom::Word(_)) => tint.map(|t| t.text).unwrap_or(black),
                // a process's pill, quiet: its name in the secondary ink,
                // its × as faint as the verbs
                Some(Atom::Verb(_) | Atom::ProcKill(_)) | None => tint.map(|t| t.rest).unwrap_or(dimmed),
                // a lens: lit while it is on, as the name is; quiet
                // while it is not, as the verbs are
                Some(Atom::Lens(k)) if head.and_then(|h| h.lenses.get(k)).is_some_and(|l| l.on) => black,
                Some(Atom::Lens(_)) => tint.map(|t| t.rest).unwrap_or(dimmed),
                Some(Atom::Dir(_) | Atom::Untitled) => dimmed,
                // on a chip, which takes some of the ink's contrast
                Some(Atom::Proc(_)) => on_chip,
                Some(Atom::Sep) => gpui::transparent_black(),
            }
        } else {
            tint.map(|t| t.text).unwrap_or(black)
        };
        let color = if swept && fade < 1. && !is_bar { blend(color, sweep_ink, fade) } else { color };
        let lens_cell = matches!(atom, Some(Atom::Lens(k)) if head.and_then(|h| h.lenses.get(k)).is_some_and(|l| l.mark.is_some()));
        let face = if matches!(atom, Some(Atom::Verb(_) | Atom::ProcKill(_))) || lens_cell || glyph_cell(a) {
            cell_face.clone()
        } else if gap.is_some_and(|(p, q)| a >= p && b <= q) {
            wide.clone()
        } else if matches!(atom, Some(Atom::Name | Atom::Label)) && !placed {
            named.push((a, b));
            strong.clone()
        } else {
            fontspec.font.clone()
        };
        runs.push(TextRun { len: b - a, font: face, color, background_color: None, underline: None, strikethrough: None });
        colors.push((a, b, color));
    }
    if runs.is_empty() {
        runs.push(TextRun { len: 0, font: fontspec.font.clone(), color: black, background_color: None, underline: None, strikethrough: None });
        colors.push((0, 0, black));
    }
    info.colors = colors;
    info.strong = named;
    info.bar = bar.map(|(p, _)| p);
    info.icons = icon_at;
    // a line with tabs is wrapped once they are widened (`retab`)
    let mut shaped = window
        .text_system()
        .shape_text(disp.clone(), fontspec.size, &runs, if tabs.is_empty() { wrap_width } else { None }, None)
        .ok()
        .and_then(|mut v| if v.is_empty() { None } else { Some(v.remove(0)) })
        .unwrap_or_default();
    if !tabs.is_empty() {
        retab(&mut shaped, &tabs, tab_width(window, fontspec), wrap_width);
    }
    let mut subs = Vec::new();
    let mut s = 0;
    for b in shaped.wrap_boundaries() {
        let ix = shaped.runs()[b.run_ix].glyphs[b.glyph_ix].index;
        subs.push((s, ix));
        s = ix;
    }
    subs.push((s, disp.len()));
    info.layout = shaped;
    info.subs = subs;
    info
}

// ---- documents ---------------------------------------------------------
//
// A body drawn as the document its markdown describes (DESIGN.md
// "Documents"; `doc.rs` reads it). The same lines, laid out by the same
// frame and painted by the same loop: a document's line is a `LineInfo`
// whose display string leaves its markup out, with a height, an indent
// and faces of its own, and a `Deco` for what it has besides glyphs.

/// What a document's body is drawn from besides its text.
pub struct DocSrc {
    /// The document, as read for this version of its buffer.
    pub doc: std::rc::Rc<crate::doc::Cached>,
    /// Its folds that are open, each by its place among them.
    pub open: Vec<usize>,
    /// How the work behind its window stands, to be said at its foot.
    pub foot: Option<Foot>,
    /// The room an input strip floating over its foot takes of it.
    pub under: f32,
    /// Its figures that are images, each as read so far: one of the
    /// document's `figures` each, none for what is no image or is not
    /// read (yet, or ever: it is drawn as its description).
    pub pictures: Vec<Option<crate::pictures::Picture>>,
    /// Its measure, in ems: how wide its running text is set at most
    /// (`doc::MEASURE`, `doc::MEASURE_PAGE`); infinite for one set as
    /// wide as its window (`Wide`).
    pub measure: f32,
}

/// A document's status at its foot (`Node::window_status`): turning while
/// it works, what it is blocked on, what went wrong; nothing of a place
/// idle or done.
#[derive(Clone, Debug, PartialEq)]
pub struct Foot {
    pub state: apex_core::status::State,
    pub kind: Option<apex_core::status::Kind>,
    pub text: String,
    pub progress: Option<u8>,
}

impl Foot {
    pub fn of(s: &apex_core::state::WindowStatus) -> Option<Foot> {
        use apex_core::status::State;
        let text = match s.state {
            State::Idle | State::Done => return None,
            State::Working => s.text().unwrap_or_else(|| "Working".into()),
            State::Blocked | State::Error => s.text()?,
        };
        Some(Foot { state: s.state, kind: s.kind, text, progress: s.progress.filter(|_| s.state == State::Working) })
    }
}

/// What a document's line has besides its glyphs. Every x is from the
/// text's left, not the line's indent.
pub struct Deco {
    /// How far the line's face's ink is lifted, and how a caret stands in it.
    lift: Pixels,
    stand: Stand,
    /// A block's wash under the line (a code block's, a prompt's).
    wash: Option<Wash>,
    /// Inline code, on a small wash each; what is struck through: display
    /// bytes.
    chips: Vec<(usize, usize)>,
    strikes: Vec<(usize, usize)>,
    /// A quote's bars.
    bars: Vec<Pixels>,
    mark: Option<Mark>,
    /// A hairline from here to there: a thematic break, in the line's
    /// middle; or under it, a table's head's.
    rule: Option<(Pixels, Pixels, bool)>,
    /// A table's row whose cells wrap in their columns: the cells
    /// after its first, each a line of its own set at its column, the
    /// first being the row's own (`DocSet::wrapped`).
    cells: Vec<LineInfo>,
    /// A list's entry: its row, wholly selected, is washed across.
    entry: bool,
    /// A figure, drawn in the line's place: the line has no glyphs.
    figure: Option<Figure>,
    /// A line of a code block on its wash: which of `Doc::codes`, and
    /// whether it is the block's first, where its copy handle is.
    code: Option<(u32, bool)>,
    /// And on a block's first line, its fence's info word (its
    /// language), where it is drawn: on that row, left of the handle.
    lang: Option<(gpui::ShapedLine, Pixels)>,
    /// A line of a diff that is added or removed: its tint, on the wash
    /// under its rows.
    tint: Option<Hsla>,
    /// A line of a body drawn as a diff (`diffs`): its gutter, its
    /// tints, and the line beside it.
    diff: Option<Box<diffs::DiffDeco>>,
}

impl Deco {
    /// A line with nothing but its glyphs, their ink `lift`ed and a caret's
    /// `stand`.
    fn plain(lift: Pixels, stand: Stand) -> Deco {
        Deco { lift, stand, wash: None, chips: Vec::new(), strikes: Vec::new(), bars: Vec::new(), mark: None, rule: None, entry: false, figure: None, code: None, lang: None, tint: None, diff: None, cells: Vec::new() }
    }
}

/// A document's figure as its line draws it. A diagram: laid out (kept
/// with the document, `doc::Cached::scene`), at the scale it fits its
/// room at, in the faces it was measured in. An image: as read
/// (`pictures`), this wide and high.
enum Figure {
    Scene { scene: std::rc::Rc<apex_mermaid::Scene>, scale: f32, faces: apex_mermaid::draw::Faces },
    Picture { image: Arc<gpui::RenderImage>, wide: f32, high: f32 },
}

struct Wash {
    x0: Pixels,
    x1: Pixels,
    /// How far past the line's rows it reaches, and whether its corners
    /// there are round: a block's first line and its last.
    up: Pixels,
    down: Pixels,
    top: bool,
    bottom: bool,
    radius: f32,
}

/// What is drawn in a line's indent, where: a list item's marker (a
/// bullet's and a box's middle, a number's left -- and a footnote's
/// label, drawn as a number is), a fold's chevron.
enum Mark {
    Bullet(Pixels),
    Number(gpui::ShapedLine, Pixels),
    Task(bool, Pixels),
    Chevron(bool, Pixels),
}

/// A quote's indent a level; a fold's lines', under its chevron; the room
/// in a code block's wash beside its lines, and over and under them; a
/// prompt's; between a table's columns.
const QUOTE_IN: f32 = 14.;
const FOLD_IN: f32 = 14.;
const CODE_PAD: f32 = 8.;
const CODE_PAD_V: f32 = 4.;
const PROMPT_PAD: f32 = 11.;
const PROMPT_PAD_V: f32 = 6.;
const COL_GAP: f32 = 18.;
/// A figure's diagram laid out turned downwards, among those kept
/// (`Cached::scene`): its number with this bit.
const TURNED: u32 = 1 << 31;
/// The narrowest a column whose cells wrap is made, in ems of the text.
const COL_LEAST: f32 = 5.;
/// A code block's copy handle: its box's side, how far in it is from
/// its wash's top and right, and the room kept between the block's first
/// line and it.
const HANDLE: f32 = 20.;
const HANDLE_IN: f32 = 3.;
const HANDLE_GAP: f32 = 6.;
/// How long a handle that has copied says so.
pub const HANDLE_SAYS: std::time::Duration = std::time::Duration::from_millis(1200);
/// A list's entry: its indent a level, the room right of what is said
/// of it, and its row's corners when it is the chosen one.
const ENTRY_IN: f32 = 16.;
const ENTRY_RIGHT: f32 = 8.;
const ENTRY_RADIUS: f32 = 6.;
/// How much of the width a prompt may take, at the right.
const PROMPT_MOST: f32 = 0.82;

/// The wash code is on, and a prompt: a page's `--apex-code-bg`
/// (`web::theme_rules`), so a document's is a preview's.
fn doc_wash() -> Hsla {
    rgb(doc_wash_hue())
}

fn doc_wash_hue() -> u32 {
    if crate::theme::is_dark() { 0x2A2A2C } else { 0xF0F0EE }
}

/// What a diagram's colours are in this theme (`apex_mermaid::Role`),
/// each one the document has already: its inks, its code's wash for a
/// node and that half way back to the paper for what groups nodes, the
/// stale gold most of the way to the paper for a note (a sticky note's
/// yellow, on light paper and on dark), the accent. Lines in the
/// secondary ink: the border's is too faint to follow across the paper.
fn figure_hue(role: apex_mermaid::Role, th: &crate::theme::Theme, wash: u32) -> u32 {
    use apex_mermaid::Role;
    // Pele's roles, in this theme's colours: its lines are the ink's own
    // and its borders a grey between the secondary ink and the paper; a
    // node is on the wash code is on, a group and a note on one a step
    // nearer the ink -- a group's half let through to the paper, as
    // Pele's is drawn half clear
    let alt = mix(wash, th.text, FIGURE_ALT);
    match role {
        Role::Ink | Role::Line => th.text,
        Role::Dim => th.text_dim,
        Role::Border => mix(th.text_dim, th.body_bg, FIGURE_BORDER),
        Role::Node => wash,
        Role::Group => mix(alt, th.body_bg, 0.5),
        Role::Note => alt,
        Role::Accent => th.accent,
        Role::Critical => th.ansi[1],
        Role::Paper => th.body_bg,
    }
}

/// How far a diagram's second wash (a group's, a note's) is from the
/// first toward the ink, and how far its borders are from the secondary
/// ink toward the paper: as Pele's surface-alt is from its surface, and
/// its border from its muted.
const FIGURE_ALT: f32 = 0.07;
const FIGURE_BORDER: f32 = 0.3;

/// A document's diagram painted, its top left at `at`: on the paper,
/// with nothing behind it, as a figure is.
fn paint_figure(window: &mut Window, f: &Figure, at: Point<Pixels>, cx: &mut App) {
    match f {
        Figure::Scene { scene, scale, faces } => {
            let th = crate::theme::theme();
            let wash = doc_wash_hue();
            apex_mermaid::draw::paint(scene, at, *scale, &|role| rgb(figure_hue(role, &th, wash)), faces, window, cx);
        }
        Figure::Picture { image, wide, high } => {
            let b = Bounds::new(at, size(px(*wide), px(*high)));
            let _ = window.paint_image(b, b, gpui::Corners::default(), image.clone(), 0, false);
        }
    }
}

/// The face a document's running text is set in: the font set's prose
/// (`fonts::prose`: Apex Serif, unless another set says another), at
/// the text's size, its lines a little further apart.
fn prose_spec() -> FontSpec {
    let spec = crate::fonts::text();
    let family = crate::fonts::prose(crate::fonts::current());
    // (Apex Serif's cursive letters, where they are asked for)
    let cursive = crate::fonts::prose_features(crate::fonts::current(), crate::fonts::cursive());
    let features = if cursive.is_empty() { spec.features } else { cursive };
    let f = Font { weight: crate::fonts::weight(spec.weight), ..unjoined(with_symbols(font(SharedString::from(family))), features) };
    FontSpec { font: f, size: spec.size, line_height: px((f32::from(spec.line_height) * 1.15).round()), tabstop: TABSTOP }
}

/// What a document's lines are set by: its text and what was read of
/// it, the faces, the room.
struct DocSet<'a> {
    text: &'a Text,
    text_len: usize,
    cached: &'a crate::doc::Cached,
    open: &'a [usize],
    pictures: &'a [Option<crate::pictures::Picture>],
    /// The body's own face: a line the document has not (never, the two
    /// being of one version) is drawn as text.
    plain: &'a FontSpec,
    prose: FontSpec,
    sans: FontSpec,
    mono: FontSpec,
    /// A column of the mono face.
    cell: Pixels,
    room: Pixels,
    /// The document's measure, in ems (`DocSrc::measure`).
    measure: f32,
    /// What is measured is measured for these faces (`faces`), and a
    /// prompt in this room too (`key`).
    faces: u64,
    key: u64,
}

impl<'a> DocSet<'a> {
    fn new(window: &Window, text: &'a Text, d: &'a DocSrc, plain: &'a FontSpec, room: Pixels) -> DocSet<'a> {
        use std::hash::{Hash, Hasher};
        let (prose, sans, mono) = (prose_spec(), font_for(false), font_for(true));
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for f in [&prose, &sans, &mono] {
            f.font.family.hash(&mut h);
            f32::from(f.size).to_bits().hash(&mut h);
        }
        // (the serif's cursive letters are not as wide as its plain ones)
        crate::fonts::cursive().hash(&mut h);
        let faces = h.finish();
        f32::from(room).to_bits().hash(&mut h);
        let cell = tab_width(window, &mono) / mono.tabstop.max(1) as f32;
        DocSet { text, text_len: text.len(), cached: &d.doc, open: &d.open, pictures: &d.pictures, plain, prose, sans, mono, cell, room, measure: d.measure, faces, key: h.finish() }
    }

    /// Is the line not drawn: a fence, or in a fold that is closed.
    fn gone(&self, l: &crate::doc::Line) -> bool {
        l.block == crate::doc::Block::Hidden || l.fold.is_some_and(|f| !self.open.contains(&(f as usize)))
    }

    /// Has source line `n` no line of its own in the frame: not drawn, or
    /// a continuation, flowed into its owner (`Doc::owner`) and drawn
    /// there.
    fn skip(&self, n: usize) -> bool {
        let d = &self.cached.doc;
        d.flowed(n) || d.lines.get(n).is_some_and(|l| self.gone(l))
    }

    /// Line `n` of the text as the document draws it, its box's top at
    /// `y` (its first row `above` under that); swept by `hl`. A logical
    /// line's first source line is all of it, to the end of the last
    /// line flowed into it; each of those is a line of no height after
    /// it, so the frame still has a line a source line -- but whoever
    /// asks for the line an offset or a source line is on asks for its
    /// owner's.
    fn line(&self, window: &Window, n: usize, y: Pixels, hl: Option<(usize, usize, HlKind)>, fade: f32) -> Option<LineInfo> {
        let (s, e) = self.text.line_range(n)?;
        let nl = e < self.text_len;
        let d = &self.cached.doc;
        let Some(dl) = d.lines.get(n).filter(|l| (l.start, l.end) == (s, e)) else {
            return Some(shape(window, &self.text.slice(s, e), s, e, nl, self.plain, hl, fade, Some(self.room), y, None, None));
        };
        if self.gone(dl) || dl.owner != n {
            return Some(LineInfo::gone(s, e, nl, y));
        }
        let nl = d.lines.get(dl.last).map_or(e, |l| l.end) < self.text_len;
        let mut li = match dl.container {
            // a prompt: at the right, as wide as its widest line and no
            // wider than most of the room, on a wash
            crate::doc::Container::Prompt(p) => {
                let pad = px(PROMPT_PAD);
                let most = (self.room * PROMPT_MOST - pad * 2.).max(px(40.));
                let wide = self.prompt_width(window, p, most);
                let x0 = (self.room - wide - pad * 2.).max(px(0.));
                let mut li = self.set(window, dl, x0 + pad, most.min(self.room - pad * 2.), hl, fade, true);
                let (a, z) = d.prompts.get(p as usize).copied().unwrap_or((n, n + 1));
                let (top, bottom) = (n == a, dl.last.max(n) + 1 == z);
                let (up, down) = (if top { px(PROMPT_PAD_V) } else { px(0.) }, if bottom { px(PROMPT_PAD_V) } else { px(0.) });
                li.above += up;
                li.below += down;
                if let Some(deco) = li.deco.as_mut() {
                    deco.wash = Some(Wash { x0, x1: x0 + wide + pad * 2., up, down, top, bottom, radius: 12. });
                }
                li
            }
            _ => self.set(window, dl, px(0.), self.room, hl, fade, true),
        };
        li.has_newline = nl;
        li.put(y + li.above);
        Some(li)
    }

    /// How wide prompt `p` is inside its wash: its widest line, wrapped
    /// no wider than `most`. (A long one is taken to fill it.)
    fn prompt_width(&self, window: &Window, p: u32, most: Pixels) -> Pixels {
        let d = &self.cached.doc;
        let m = self.cached.measured((2, p, self.key), || {
            let (a, z) = d.prompts.get(p as usize).copied().unwrap_or((0, 0));
            if z.saturating_sub(a) > 64 {
                return vec![f32::from(most)];
            }
            let wide = (a.min(d.lines.len())..z.min(d.lines.len())).filter(|&n| !self.skip(n) && d.lines[n].end <= self.text_len).map(|n| {
                let li = self.set(window, &d.lines[n], px(0.), most, None, 1., true);
                li.indent + li.subs.iter().map(|&(ds, de)| li.layout.unwrapped_layout.x_for_index(de) - li.layout.unwrapped_layout.x_for_index(ds)).fold(px(0.), |a, b| a.max(b))
            });
            vec![f32::from(wide.fold(px(24.), |a, b| a.max(b)).min(most))]
        });
        px(m.first().copied().unwrap_or(f32::from(most)))
    }

    /// Table `t`'s columns' widths: each its widest cell's, every row
    /// shaped once to find them.
    fn columns(&self, window: &Window, t: u32) -> std::rc::Rc<Vec<f32>> {
        let d = &self.cached.doc;
        self.cached.measured((1, t, self.faces), || {
            let (a, z) = d.tables.get(t as usize).map_or((0, 0), |t| t.lines);
            let rows: Vec<Vec<f32>> = (a.min(d.lines.len())..z.min(d.lines.len()))
                .filter(|&n| matches!(d.lines[n].block, crate::doc::Block::Row { .. }) && d.lines[n].end <= self.text_len)
                .map(|n| {
                    let l = &d.lines[n];
                    let cells = crate::doc::display(&self.text.slice(l.start, l.end), d, n).cells;
                    let li = self.set(window, l, px(0.), self.room, None, 1., false);
                    let x = |i: usize| f32::from(li.layout.unwrapped_layout.x_for_index(i));
                    cells.iter().map(|&(ds, de)| x(de) - x(ds)).collect()
                })
                .collect();
            crate::doc::column_widths(&rows)
        })
    }

    /// Is table `t` wider than the room its row `dl` has of `avail`: its
    /// columns and the gaps between them more than what is left of the
    /// room after what the row is set in by. Such a table's rows are not
    /// set at those columns, where they would be cut at the window's edge
    /// with nothing to scroll them by: its columns are narrowed to the
    /// room and each cell wraps in its own (`wrapped`). Only where the
    /// room is too little for that as well (`fitted`) is each row drawn
    /// as its source -- its pipes and its marks with it, in the fixed
    /// face, wrapping as code does. The delimiter row stays undrawn.
    /// Asked for every row of the table alike, so it is all one way.
    fn cramped(&self, window: &Window, t: u32, dl: &crate::doc::Line, avail: Pixels) -> bool {
        crate::doc::columns_wide(&self.columns(window, t), COL_GAP) > f32::from(avail) - self.lead(dl)
    }

    /// A line that is drawn, set in the room from `left`, `avail` wide:
    /// its markup left out, in its block's face and size, its styles'
    /// faces and inks, indented as what it is in asks. `columns`: a
    /// table's row with its cells at their columns (not while those are
    /// being measured), or as its source where the table has not the
    /// room.
    #[allow(clippy::too_many_arguments)]
    fn set(&self, window: &Window, dl: &crate::doc::Line, left: Pixels, avail: Pixels, hl: Option<(usize, usize, HlKind)>, fade: f32, columns: bool) -> LineInfo {
        match (columns, &dl.block) {
            (true, crate::doc::Block::Row { table, .. }) if self.cramped(window, *table, dl, avail) => match self.fitted(window, *table, dl, avail) {
                Some(widths) => self.wrapped(window, dl, left, avail, hl, fade, &widths),
                None => self.set_in(window, dl, left, avail, hl, fade, true, None),
            },
            _ => self.set_in(window, dl, left, avail, hl, fade, columns, None),
        }
    }

    /// What a row is set in by before its first cell: its quote's bars,
    /// its fold, its list's levels.
    fn lead(&self, dl: &crate::doc::Line) -> f32 {
        let step = (f32::from(self.prose.size) * 1.7).round();
        QUOTE_IN * f32::from(dl.quote) + if dl.fold.is_some() { FOLD_IN } else { 0. } + step * f32::from(dl.list) + if dl.note.is_some() { step } else { 0. }
    }

    /// The columns of table `t`, which has not the room for them as
    /// wide as their widest cells: narrowed to fit it (`doc::fit`), the
    /// cells of each to wrap in it. None where there is not the room
    /// for that either.
    fn fitted(&self, window: &Window, t: u32, dl: &crate::doc::Line, avail: Pixels) -> Option<Vec<f32>> {
        let natural = self.columns(window, t);
        let room = f32::from(avail) - self.lead(dl) - COL_GAP * natural.len().saturating_sub(1) as f32;
        crate::doc::fit(&natural, room, f32::from(self.prose.size) * COL_LEAST)
    }

    /// A row of a table too wide for its room, its columns `widths`:
    /// each cell a line of its own, wrapped in its column, the first
    /// the row's and the rest with it (`Deco::cells`); the row as high
    /// as its tallest cell.
    #[allow(clippy::too_many_arguments)]
    fn wrapped(&self, window: &Window, dl: &crate::doc::Line, left: Pixels, avail: Pixels, hl: Option<(usize, usize, HlKind)>, fade: f32, widths: &[f32]) -> LineInfo {
        let starts = crate::doc::column_starts(widths, COL_GAP);
        let cell = |k: usize| self.set_in(window, dl, left, avail, hl, fade, false, Some((k, starts[k], widths[k])));
        let mut own = cell(0);
        let cells: Vec<LineInfo> = (1..widths.len())
            .map(cell)
            .filter(|c| !c.disp.is_empty())
            .map(|mut c| {
                (c.start, c.end, c.has_newline) = (c.map[0], c.map[c.map.len() - 1], false);
                if let Some(d) = c.deco.as_mut() {
                    (d.bars, d.mark, d.rule) = (Vec::new(), None, None);
                }
                c
            })
            .collect();
        let rows = cells.iter().map(|c| c.subs.len()).fold(own.subs.len(), usize::max);
        own.below += own.lh * (rows - own.subs.len()) as f32;
        if let Some(d) = own.deco.as_mut() {
            if let crate::doc::Block::Row { head: true, .. } = dl.block {
                let x = own.indent - px(starts[0]);
                d.rule = Some((x, x + px(crate::doc::columns_wide(widths, COL_GAP)), true));
            }
            d.cells = cells;
        }
        own
    }

    /// `set`, of the line itself; or, with `cell`, of one cell of a
    /// table's row alone -- which cell, where its column starts and how
    /// wide that is -- wrapped in its column.
    #[allow(clippy::too_many_arguments)]
    fn set_in(&self, window: &Window, dl: &crate::doc::Line, left: Pixels, avail: Pixels, hl: Option<(usize, usize, HlKind)>, fade: f32, columns: bool, cell: Option<(usize, f32, f32)>) -> LineInfo {
        use crate::doc::{Block, Container, Marker};
        let th = crate::theme::theme();
        let d = &self.cached.doc;
        // (all of its logical line: to the end of the last line flowed
        // into it)
        let end = d.lines.get(dl.last).map_or(dl.end, |l| l.end.max(dl.end));
        let (s, e) = (dl.start, end.min(self.text_len));
        // a table wider than its room is drawn as its source (`cramped`)
        let source = columns && matches!(dl.block, Block::Row { table, .. } if self.cramped(window, table, dl, avail));
        let mut disp = if source { crate::doc::display_source(&self.text.slice(s.min(e), e), s) } else { crate::doc::display(&self.text.slice(s.min(e), e), d, dl.owner) };
        if let Some((k, ..)) = cell {
            disp = disp.cell(k, e);
        }
        let prompt = matches!(dl.container, Container::Prompt(_));
        // what the user wrote in the interface's sans, and a list's
        // entries; the rest in prose
        let listed = match dl.container {
            Container::List(i) => d.lists.get(i as usize),
            _ => None,
        };
        let body = if prompt || listed.is_some() { &self.sans } else { &self.prose };
        let (mut face, mut size, mut lh) = (body.font.clone(), body.size, body.line_height);
        match &dl.block {
            // larger by its level, then the text's size, heavier
            Block::Heading(l) => {
                let k = [1.5, 1.3, 1.15].get(usize::from(l.saturating_sub(1))).copied().unwrap_or(1.);
                size = px((f32::from(body.size) * k * 2.).round() / 2.);
                lh = px((f32::from(body.line_height) * k).round());
                face.weight = crate::fonts::weight(if *l <= 3 { gpui::FontWeight::SEMIBOLD } else { gpui::FontWeight::BOLD });
            }
            Block::Code(_) => (face, size, lh) = (self.mono.font.clone(), self.mono.size, self.mono.line_height + px(1.)),
            // a fold's summary: the small fixed face
            Block::Summary(_) => (face, size) = (self.mono.font.clone(), self.mono.size - px(0.5)),
            // front matter: the fixed face, its lines as close as code's
            Block::Matter => (face, size, lh) = (self.mono.font.clone(), self.mono.size, self.mono.line_height + px(1.)),
            // a row as its source: the fixed face, as code is set
            Block::Row { .. } if source => (face, size, lh) = (self.mono.font.clone(), self.mono.size, self.mono.line_height + px(1.)),
            Block::Row { head, .. } => {
                lh += px(4.);
                if *head {
                    face.weight = crate::fonts::weight(gpui::FontWeight::SEMIBOLD);
                }
            }
            // an entry: a row of a palette, taller than a line of text,
            // the top level heavier where there are levels
            Block::Entry { depth, .. } => {
                lh = px((f32::from(lh) * 1.6).round());
                if *depth == 0 && listed.is_some_and(|l| l.levels) {
                    face.weight = crate::fonts::weight(gpui::FontWeight::SEMIBOLD);
                }
            }
            Block::Blank => lh = px((f32::from(lh) / 2.).round()),
            _ => {}
        }
        // an aside, a fold and its lines, front matter: the secondary ink
        let dim = dl.container == Container::Aside || dl.fold.is_some() || matches!(dl.block, Block::Summary(_) | Block::Matter);
        let ink_ = rgb(if dim { th.text_dim } else { th.text });
        let fs = FontSpec { font: face.clone(), size, line_height: lh, tabstop: self.plain.tabstop };
        let (lift, stand) = (ink_lift(window, &fs), Stand::of(window, &fs));
        let mut deco = Deco { lift, stand, wash: None, chips: Vec::new(), strikes: Vec::new(), bars: Vec::new(), mark: None, rule: None, entry: matches!(dl.block, Block::Entry { .. }), figure: None, code: None, lang: None, tint: None, diff: None, cells: Vec::new() };
        let (mut above, mut below) = (px(0.), px(0.));
        // where it is set in from: a quote's bars, a fold's lines under
        // its chevron, a list's levels (the marker in the indent, so the
        // rows it wraps to hang under its first rune)
        let em = f32::from(body.size);
        let mut x = left;
        for _ in 0..dl.quote {
            deco.bars.push(x + px(3.));
            x += px(QUOTE_IN);
        }
        if dl.fold.is_some() {
            x += px(FOLD_IN);
        }
        if dl.list > 0 {
            x += px((em * 1.7).round()) * f32::from(dl.list);
        }
        let shaped_in = |t: String, f: &Font, color: Hsla| {
            let run = TextRun { len: t.len(), font: f.clone(), color, background_color: None, underline: None, strikethrough: None };
            window.text_system().shape_line(SharedString::from(t), size, &[run], None)
        };
        // a footnote's definition: its lines hang under its label, which
        // is in their indent as an item's number is, in the brackets its
        // references are drawn in
        let mut label = None;
        if let Some(note) = dl.note.and_then(|i| d.notes.get(i as usize)) {
            let line = shaped_in(format!("[{}]", note.label), &face, rgb(th.text_dim));
            let inset = (line.width + px(em * 0.5)).max(px((em * 1.7).round()));
            label = Some((line, x));
            x += inset;
        }
        deco.mark = match dl.marker {
            Some(Marker::Note(_)) => label.map(|(line, at)| Mark::Number(line, at)),
            Some(Marker::Bullet) => Some(Mark::Bullet(x - px(em * 0.75))),
            Some(Marker::Task(done)) => Some(Mark::Task(done, x - px(em * 0.75))),
            Some(Marker::Number(k)) => {
                let line = shaped_in(format!("{k}."), &face, ink_);
                let at = (x - px(em * 0.4) - line.width).max(left);
                Some(Mark::Number(line, at))
            }
            None => None,
        };
        if let Block::Entry { depth, .. } = dl.block {
            x += px(ENTRY_IN) * f32::from(depth);
        }
        if let Block::Summary(f) = dl.block {
            deco.mark = Some(Mark::Chevron(self.open.contains(&(f as usize)), x + px(FOLD_IN / 2. - 2.)));
            x += px(FOLD_IN);
        }
        // running text is set to a measure (`measured`), from the
        // document's left; what is centred is centred in all the room
        let edge = left + avail;
        let mut right = left + px(measured(dl, f32::from(avail), em, self.measure));
        // a figure: set in as a code block there is, in the room from
        // there to the right, in its middle where that is said. (An
        // image not read is no figure yet: the line's text, its
        // description, is drawn as a line is.)
        if let Block::Figure(i) = dl.block {
            let room = f32::from(right - x);
            if let Some((figure, wide, high)) = self.figure(window, i, room) {
                // (a list's marker is its item's first line's, which a
                // code block's fence is not drawn to have)
                deco.mark = None;
                deco.figure = Some(figure);
                let at = if dl.center { x + px(((room - wide) / 2.).max(0.)) } else { x };
                return LineInfo::figure(dl.start, dl.end, dl.end < self.text_len, at, high, deco);
            }
        }
        match dl.block {
            // code on a wash as wide as its block's widest line, or the
            // room (in a prompt, which is a wash, none)
            Block::Code(i) if !prompt => {
                let (n, c) = (d.line_at(s), d.codes.get(i as usize));
                let (a, z, cols, first) = c.map_or((n, n + 1, 0, 0), |c| (c.lines.0, c.lines.1, c.cols, c.first));
                let pad = px(CODE_PAD);
                let (top, bottom) = (n == a, n + 1 == z);
                // its info word (its language), small and in the
                // secondary ink: said on its first row, left of the
                // handle. (As wide as its columns are, the face being
                // fixed: every line of the block reckons the wash alike,
                // and only its first shapes the word.)
                let word = c.map(|c| c.lang.as_str()).filter(|w| !w.is_empty());
                let small = self.mono.size - px(1.);
                let wide = word.map_or(px(0.), |w| self.cell * w.chars().count() as f32 * (small / self.mono.size));
                let said = if word.is_some() { wide + px(HANDLE_GAP) } else { px(0.) };
                // (and wide enough that its copy handle, and the word,
                // are clear of its first line, where there is the room)
                let first_end = x + pad + self.cell * first as f32;
                let clear = first_end + said + px(HANDLE_GAP + HANDLE + HANDLE_IN);
                let x1 = (x + self.cell * cols as f32 + pad * 2.).max(clear).min(right).max(x + pad * 2.);
                if let Some(w) = word.filter(|_| top) {
                    let at = crate::doc::lang_start(f32::from(x1), f32::from(first_end), f32::from(wide), HANDLE + HANDLE_IN, HANDLE_GAP);
                    deco.lang = at.map(|at| {
                        let run = TextRun { len: w.len(), font: self.mono.font.clone(), color: rgb(th.text_dim), background_color: None, underline: None, strikethrough: None };
                        (window.text_system().shape_line(SharedString::from(w.to_string()), small, &[run], None), px(at))
                    });
                }
                // a diff's lines added and removed, on the tints `apex
                // diff` has them on (the theme's: a blue and an orange,
                // apart to an eye that does not tell red from green, and
                // each line says which it is by its `+` or `-` besides)
                if c.is_some_and(|c| crate::doc::is_diff(&c.lang)) {
                    deco.tint = crate::doc::change(&disp.text).map(|c| rgb(if c == crate::doc::Change::Added { th.diff_add } else { th.diff_del }));
                }
                deco.code = Some((i, top));
                (above, below) = (if top { px(CODE_PAD_V) } else { px(0.) }, if bottom { px(CODE_PAD_V) } else { px(0.) });
                deco.wash = Some(Wash { x0: x, x1, up: above, down: below, top, bottom, radius: 6. });
                x += pad;
                right -= pad;
            }
            Block::Rule => deco.rule = Some((x, right, false)),
            _ => {}
        }
        if let Some((_, at, _)) = cell {
            x += px(at);
        }
        let wrap = cell.map_or((right - x).max(px(20.)), |c| px(c.2.max(20.)));
        // the line cut where its face or ink changes: its styles, the sweep
        let n = disp.text.len();
        let to_disp = |q: usize| disp.map.partition_point(|&m| m < q).min(n);
        let sweep = match hl {
            Some((lo, hi, _)) if lo < end && hi > s && lo < hi => Some((to_disp(lo.max(s)), to_disp(hi.min(end)))).filter(|(a, b)| a < b),
            _ => None,
        };
        let sweep_ink = rgb(th.sweep(matches!(hl, Some((_, _, HlKind::Exec)))).1);
        let link_ink = rgb(th.sweep(false).1);
        let fade = fade.clamp(0., 1.);
        let mut cuts = vec![0, n];
        for &(a, b, _) in &disp.runs {
            cuts.extend([a, b]);
        }
        if let Some((a, b)) = sweep {
            cuts.extend([a, b]);
        }
        // what is said of an entry: the secondary ink
        let said = match dl.block {
            Block::Entry { .. } => disp.cells.get(1).map(|c| c.0),
            _ => None,
        };
        cuts.extend(said);
        cuts.sort_unstable();
        cuts.dedup();
        let code_line = matches!(dl.block, Block::Code(_));
        let mut runs = Vec::new();
        let mut colors = Vec::new();
        for w in cuts.windows(2) {
            let (a, b) = (w[0], w[1]);
            let style = disp.runs[disp.runs.partition_point(|r| r.1 <= a).min(disp.runs.len().saturating_sub(1))].2;
            let swept = sweep.is_some_and(|(lo, hi)| a >= lo && b <= hi);
            let base = if style.link.is_some() { link_ink } else if said.is_some_and(|d| a >= d) { rgb(th.text_dim) } else { ink_ };
            let color = if swept { blend(base, sweep_ink, fade) } else { base };
            let mut f = if style.code && !code_line { Font { weight: face.weight, ..self.mono.font.clone() } } else { face.clone() };
            if style.strong {
                f.weight = crate::fonts::weight(gpui::FontWeight::BOLD);
            }
            if style.emph {
                f.style = gpui::FontStyle::Italic;
            }
            let join = |v: &mut Vec<(usize, usize)>| match v.last_mut() {
                Some(last) if last.1 == a => last.1 = b,
                _ => v.push((a, b)),
            };
            if style.code && !code_line {
                join(&mut deco.chips);
            }
            if style.strike {
                join(&mut deco.strikes);
            }
            runs.push(TextRun { len: b - a, font: f, color, background_color: None, underline: None, strikethrough: None });
            colors.push((a, b, color));
        }
        if runs.is_empty() {
            runs.push(TextRun { len: 0, font: face.clone(), color: ink_, background_color: None, underline: None, strikethrough: None });
            colors.push((0, 0, ink_));
        }
        // a table's row does not wrap (one that would be cut at the
        // window's edge is its source, which does)
        let row = matches!(dl.block, Block::Row { .. } | Block::Entry { .. }) && !source && cell.is_none();
        let wrap = (!row).then_some(wrap);
        let text: SharedString = disp.text.into();
        let mut shaped = window
            .text_system()
            .shape_text(text.clone(), size, &runs, if disp.tabs.is_empty() { wrap } else { None }, None)
            .ok()
            .and_then(|mut v| if v.is_empty() { None } else { Some(v.remove(0)) })
            .unwrap_or_default();
        if !disp.tabs.is_empty() {
            retab(&mut shaped, &disp.tabs, tab_width(window, &fs), wrap);
        }
        if let (Block::Row { table, head, .. }, true) = (&dl.block, columns && !source) {
            let widths = self.columns(window, *table);
            let starts = crate::doc::column_starts(&widths, COL_GAP);
            // each cell where its column sets it: at its left, in its
            // middle, at its right
            let align = d.tables.get(*table as usize).map_or(&[][..], |t| &t.align[..]);
            let xs = cell_starts(&shaped, &disp.cells, &starts, &widths, align);
            to_columns(&mut shaped, &disp.cells, &xs);
            if *head {
                let wide = starts.last().copied().unwrap_or(0.) + widths.last().copied().unwrap_or(0.);
                deco.rule = Some((x, x + px(wide), true));
            }
        }
        // what is said of an entry at the row's right, as a table's cell
        // is at its column
        if let (Block::Entry { .. }, [title, detail]) = (&dl.block, &disp.cells[..]) {
            let w = |c: &(usize, usize)| f32::from(shaped.unwrapped_layout.x_for_index(c.1) - shaped.unwrapped_layout.x_for_index(c.0));
            let at = crate::doc::detail_start(w(title), w(detail), f32::from(right - x - px(ENTRY_RIGHT)), COL_GAP);
            to_columns(&mut shaped, &disp.cells, &[0., at]);
        }
        let mut subs = Vec::new();
        let mut at = 0;
        for b in shaped.wrap_boundaries() {
            let ix = shaped.runs()[b.run_ix].glyphs[b.glyph_ix].index;
            subs.push((at, ix));
            at = ix;
        }
        subs.push((at, text.len()));
        // centred: its widest row in the middle of its room -- a line
        // that wraps is centred as one piece, not row by row
        if dl.center {
            let lay = &shaped.unwrapped_layout;
            let widest = subs.iter().map(|&(ds, de)| lay.x_for_index(de) - lay.x_for_index(ds)).fold(px(0.), |a, b| a.max(b));
            x += ((edge - x - widest) / 2.).max(px(0.));
        }
        LineInfo { start: dl.start, end, has_newline: end < self.text_len, disp: text, map: disp.map, layout: shaped, y: px(0.), subs, colors, strong: Vec::new(), bar: None, icons: Vec::new(), head: 0, atoms: Vec::new(), caret: None, lh, indent: x, above, below, gone: false, deco: Some(Box::new(deco)) }
    }

    /// Figure `i` as it is drawn in `room`, and how wide and high that
    /// is; none for an image not read. A diagram is laid out -- once for
    /// these faces, kept with the document, and so never as a frame is
    /// drawn; one that runs across and is wider than the room is run
    /// downwards -- and scaled to the room but not under half
    /// (`doc::figure_fit`); an image is its own size, or what its `<img>`
    /// says at most, and as small as the room. A figure's line
    /// (`LineInfo::figure`) has no glyphs; its rows are bands of its
    /// height (`doc::figure_rows`), the k-th starting at the k-th rune of
    /// its line, so that one taller than the window is scrolled through
    /// row by row as a long paragraph is.
    fn figure(&self, window: &Window, i: u32, room: f32) -> Option<(Figure, f32, f32)> {
        use crate::doc::What;
        match &self.cached.doc.figures.get(i as usize)?.what {
            What::Diagram(read) => {
                let faces = apex_mermaid::draw::Faces { text: self.sans.font.clone(), mono: self.mono.font.clone() };
                let lay = |g: &apex_mermaid::Diagram| apex_mermaid::layout(g, &apex_mermaid::draw::measure(window, &faces), &apex_mermaid::Options { font_size: f32::from(self.prose.size) });
                let mut scene = self.cached.scene((i, self.faces), || read.as_ref().map(&lay).unwrap_or_default());
                // one written to run across that has not the room to:
                // run downwards (`Diagram::turned`), where that is
                // narrower -- there is room down a page, and none to
                // scroll across it by
                if scene.width > room {
                    if let Some(turned) = read.as_ref().and_then(|g| g.turned()) {
                        let down = self.cached.scene((i | TURNED, self.faces), || lay(&turned));
                        if down.width < scene.width {
                            scene = down;
                        }
                    }
                }
                let (scale, high) = crate::doc::figure_fit(scene.width, scene.height, room, crate::doc::FIGURE_LEAST);
                let wide = scene.width * scale;
                Some((Figure::Scene { scene, scale, faces }, wide, high))
            }
            What::Image { width, height, .. } => {
                let p = self.pictures.get(i as usize)?.as_ref()?;
                let (wide, high) = crate::doc::image_size((p.wide, p.high), *width, *height);
                let (scale, high) = crate::doc::figure_fit(wide, high, room, crate::doc::IMAGE_LEAST);
                let wide = wide * scale;
                Some((Figure::Picture { image: p.image.clone(), wide, high }, wide, high))
            }
        }
    }

}

/// What `lay_doc` lays a frame out from: a body drawn as something its
/// text describes -- a document (`DocSet`), a diff (`DiffSet`) -- which
/// says what each of the text's lines is drawn as, a `LineInfo` of a
/// height of its own, and which of them are not drawn, or are drawn in
/// another's.
trait Frame {
    fn text(&self) -> &Text;
    /// The body's own face, for what is reckoned in its lines.
    fn plain(&self) -> &FontSpec;
    /// The line whose `LineInfo` source line `n` is drawn in: itself,
    /// or the one it is flowed into, or beside.
    fn owner(&self, n: usize) -> usize;
    /// Is `n` flowed into the line before it: laid out with it, so the
    /// frame does not end between them.
    fn flowed(&self, n: usize) -> bool;
    /// Has `n` no rows of its own.
    fn skip(&self, n: usize) -> bool;
    /// `top`, or, when it is on a line not drawn, the start of one that is.
    fn drawn(&self, top: usize) -> usize;
    fn line(&self, window: &Window, n: usize, y: Pixels, hl: Option<(usize, usize, HlKind)>, fade: f32) -> Option<LineInfo>;
}

impl Frame for DocSet<'_> {
    fn text(&self) -> &Text {
        self.text
    }
    fn plain(&self) -> &FontSpec {
        self.plain
    }
    fn owner(&self, n: usize) -> usize {
        self.cached.doc.owner(n)
    }
    fn flowed(&self, n: usize) -> bool {
        self.cached.doc.flowed(n)
    }
    fn skip(&self, n: usize) -> bool {
        DocSet::skip(self, n)
    }
    fn drawn(&self, top: usize) -> usize {
        let d = &self.cached.doc;
        let total = self.text.line_count();
        let n = self.text.line_of(top).min(total.saturating_sub(1));
        if d.lines.get(n).is_none_or(|l| !self.gone(l)) {
            return top;
        }
        let next = d.lines[n + 1..].iter().find(|l| !self.gone(l)).or_else(|| d.lines[..n].iter().rev().find(|l| !self.gone(l)));
        next.map_or(top, |l| l.start.min(self.text_len))
    }
    fn line(&self, window: &Window, n: usize, y: Pixels, hl: Option<(usize, usize, HlKind)>, fade: f32) -> Option<LineInfo> {
        DocSet::line(self, window, n, y, hl, fade)
    }
}

/// `top_for`, of a frame: the row to have at the top so that the row
/// `q` is on starts `room` down the view, the rows above it each as
/// high as they are, the lines not drawn no height at all.
fn frame_top_for<F: Frame>(set: &F, window: &Window, q: usize, room: Pixels, height: Pixels) -> usize {
    {
        let this = set;
        let text_len = this.text().len();
        let cl = this.owner(this.text().line_of(q.min(text_len)));
        let Some(li) = this.line(window, cl, px(0.), None, 1.) else { return 0 };
        let r = li.row_of(q);
        let rest = li.lh * (li.subs.len() - r) as f32 + li.below;
        let mut left = if rest <= height { room.min(height - rest) } else { room }.max(px(0.));
        let starts = li.row_starts();
        let mut best = starts[r];
        for i in (0..r).rev() {
            if left < li.lh {
                return best;
            }
            left -= li.lh;
            best = starts[i];
        }
        left -= li.above;
        let mut n = cl;
        while n > 0 {
            n -= 1;
            if this.skip(n) {
                continue;
            }
            let Some(li) = this.line(window, n, px(0.), None, 1.) else { break };
            left -= li.below;
            let starts = li.row_starts();
            for i in (0..starts.len()).rev() {
                if left < li.lh {
                    return best;
                }
                left -= li.lh;
                best = starts[i];
            }
            left -= li.above;
        }
        best
    }
}

/// A line's rows as a scroll steps across them: where each starts
/// and how high it is, the room over the line its first row's and
/// the room under it its last's. A line not drawn has none.
fn rows_of(li: &LineInfo) -> Vec<(usize, f32)> {
    if li.gone {
        return Vec::new();
    }
    let starts = li.row_starts();
    let last = starts.len().saturating_sub(1);
    starts.iter().enumerate().map(|(i, &s)| (s, f32::from(li.lh + if i == 0 { li.above } else { px(0.) } + if i == last { li.below } else { px(0.) }))).collect()
}

/// A document's frame as `lay_doc` lays it out: what a text's is, and
/// its rows' heights.
struct DocLaid {
    lines: Vec<LineInfo>,
    rows: Vec<usize>,
    row_px: Vec<f32>,
    top_row: usize,
    rows_end: bool,
    shown: (usize, usize),
    first: usize,
    top: usize,
    shift: Pixels,
    span: Option<usize>,
}

/// A document's lines from its origin down, as the frame of a text is
/// laid out (`prepaint`), each line as high as it is: the same two
/// passes, the second when something is to be brought into view. The
/// origin is never left on a line that is not drawn (a scroll would step
/// from a row nobody sees). `under` of the height is under an input
/// strip, and nothing is brought there; `foot` is the room kept after
/// the last line.
#[allow(clippy::too_many_arguments)]
fn lay_doc<F: Frame>(window: &Window, set: &F, src: &Source, swept: Option<(usize, usize, HlKind)>, fade: f32, height: Pixels, under: Pixels, foot: Pixels) -> DocLaid {
    let text = set.text();
    let text_len = text.len();
    let total = text.line_count();
    let d = set;
    let drawn = |top: usize| set.drawn(top);
    let vis = (height - under).max(height / 2.);
    let mut top = drawn(src.origin.min(text_len));
    let mut shift = if src.show_at.is_some() { px(0.) } else { px(src.shift) };
    let mut lines: Vec<LineInfo> = Vec::new();
    let mut first = 0;
    for pass in 0..2 {
        lines.clear();
        // from the line the origin's row is a row of: its logical line's
        // first, when it is in a line flowed into that one
        first = d.owner(text.line_of(top).min(total.saturating_sub(1)));
        let mut y = -shift;
        let mut n = first;
        // (the lines flowed into the last one laid out go with it: they
        // are in it)
        while y < height || d.flowed(n) {
            let Some(mut li) = set.line(window, n, y, swept, fade) else { break };
            if n == first {
                // the rows of the first line above the top one are above
                // the view
                let r = li.row_of(top);
                if r > 0 {
                    li.put(-shift - li.lh * r as f32);
                }
            }
            y = li.y + li.height();
            lines.push(li);
            n += 1;
        }
        if pass == 1 {
            break;
        }
        let want = match (src.show_at, src.want_visible) {
            // four quarters: the place at the foot of what shows -- a
            // conversation's end, with what is said under it (the status)
            // still over the strip
            (Some((q, quarters)), _) if quarters >= 4 => Some((q, Some((vis - (foot - under) - set.plain().line_height * 1.5).max(px(0.))))),
            (Some((q, quarters)), _) => Some((q, Some(vis * (quarters as f32 / 4.)))),
            (None, true) => Some((src.sel.0, None)),
            _ => None,
        };
        let Some((q, room)) = want else { break };
        let q = q.min(text_len);
        let cl = d.owner(text.line_of(q));
        let row = cl.checked_sub(first).and_then(|i| lines.get(i)).map(|l| (l.y + l.lh * l.row_of(q) as f32, l.lh));
        // in sight already, and left where it is -- which for the end at
        // the foot means with what is said under it in sight too: the
        // last line over the strip and the status under it behind the
        // strip is not the end shown (`TextLayout::end_shown` would say
        // it is scrolled up, and what comes would not be followed)
        let floor = if matches!(src.show_at, Some((_, quarters)) if quarters >= 4) { vis - (foot - under) } else { vis };
        if row.is_some_and(|(ry, h)| ry + h > px(0.) && ry + h <= floor) {
            break;
        }
        let above_top = cl < first || row.is_some_and(|(ry, _)| ry < px(0.));
        let room = room.unwrap_or(if above_top { px(0.) } else { vis / 2. });
        top = drawn(frame_top_for(set, window, q, room, vis));
        shift = px(0.);
    }
    let (mut rows, mut row_px, mut top_row) = (Vec::new(), Vec::new(), 0);
    let (mut rows_end, mut shown, mut span) = (true, (0, text_len), None);
    if let Some(l) = lines.first() {
        let own = rows_of(l);
        let r0 = l.row_of(top).min(own.len());
        // a screen of rows above the top one, for scrolling back across
        let mut up: Vec<(usize, f32)> = own[..r0].iter().rev().copied().collect();
        let mut over: f32 = up.iter().map(|r| r.1).sum();
        let mut n = first;
        // (every line above looked at: the rows reach the text's start)
        let mut start = true;
        while n > 0 {
            if px(over) > height {
                start = false;
                break;
            }
            n -= 1;
            if set.skip(n) {
                continue;
            }
            let Some(li) = set.line(window, n, px(0.), None, 1.) else {
                start = false;
                break;
            };
            for r in rows_of(&li).into_iter().rev() {
                over += r.1;
                up.push(r);
            }
        }
        up.reverse();
        top_row = up.len();
        up.extend(own[r0..].iter().copied());
        // the first row there is starts where the text does, whatever
        // of it is not drawn (a heading's `# `, lines hidden before it):
        // that is how a scroll knows the start from rows it has yet to
        // see (`TextLayout::rows`), and stops at it. Taken for more rows
        // above, a scroll up from the top found none, and left the top
        // row part way up for want of them
        if let (true, Some(r)) = (start, up.first_mut()) {
            r.0 = 0;
        }
        for li in &lines[1..] {
            up.extend(rows_of(li));
        }
        rows_end = first + lines.len() >= total;
        // the room after the last line is its last row's: scrolled by the
        // pixel, the end comes up that far off the bottom
        if let (true, Some(last)) = (rows_end, up.last_mut()) {
            last.1 += f32::from(foot);
        }
        (rows, row_px) = up.into_iter().unzip();
        let from = rows.get(top_row).copied().unwrap_or(top);
        let mut end = from;
        for li in lines.iter().filter(|l| !l.gone) {
            let starts = li.row_starts();
            for (i, _) in starts.iter().enumerate() {
                if li.y + li.lh * i as f32 >= height {
                    break;
                }
                end = starts.get(i + 1).copied().unwrap_or(li.end + usize::from(li.has_newline));
            }
        }
        shown = (from, end.max(from));
        // as many of the body's lines as it is high from its first line
        // on, for the tiling: what is laid out as it is, a line each for
        // what is not
        let last = lines.last().unwrap_or(l);
        let high = last.y + last.height() - (l.y - l.above) + foot;
        let lh = f32::from(set.plain().line_height).max(1.);
        span = Some((f32::from(high) / lh).ceil().max(1.) as usize + total.saturating_sub(first + lines.len()));
    }
    DocLaid { lines, rows, row_px, top_row, rows_end, shown, first, top, shift, span }
}

/// How much of `avail`, the room a document's line has, the line is set
/// in, the prose face `em` in size: running text -- a paragraph's line,
/// an item's, a quote's, a heading -- the measure at most
/// (`doc::measure`), so that a wide window's lines are no longer than
/// are read with ease; a narrow one's are as they were. Code, a table's
/// row, a figure, a rule, a fold's summary, front matter and a list's
/// entries have all of it, and a prompt, which has a width of its own
/// (`PROMPT_MOST`).
fn measured(dl: &crate::doc::Line, avail: f32, em: f32, ems: f32) -> f32 {
    use crate::doc::{Block, Container};
    let running = matches!(dl.block, Block::Paragraph | Block::Heading(_)) && !matches!(dl.container, Container::Prompt(_) | Container::List(_));
    if running { crate::doc::measure(avail, em, ems) } else { avail }
}

/// Where each cell of a table's row `line` (its display bytes `cells`)
/// starts, its columns starting at `starts` and `widths` wide: set in
/// its column as the table's delimiter row says (`doc::cell_start`), a
/// column that says nothing at its left.
fn cell_starts(line: &WrappedLine, cells: &[(usize, usize)], starts: &[f32], widths: &[f32], align: &[crate::doc::Align]) -> Vec<f32> {
    let lay = &line.unwrapped_layout;
    let wide = |&(ds, de): &(usize, usize)| f32::from(lay.x_for_index(de) - lay.x_for_index(ds));
    cells.iter().zip(starts).enumerate().map(|(k, (c, &x))| crate::doc::cell_start(x, widths.get(k).copied().unwrap_or(0.), wide(c), align.get(k).copied().unwrap_or_default())).collect()
}

/// A table's row laid out again with each of its cells (display bytes)
/// at its column's x: its glyphs moved, as `retab` moves a line's to
/// their stops, so that what asks where an offset is agrees with what is
/// drawn. The space between two cells goes with the cell before it.
fn to_columns(line: &mut WrappedLine, cells: &[(usize, usize)], xs: &[f32]) {
    let new = {
        let lay = &line.unwrapped_layout;
        let shifts: Vec<Pixels> = cells.iter().zip(xs).map(|(&(ds, _), &x)| px(x) - lay.x_for_index(ds)).collect();
        let shift = |index: usize| shifts.get(cells.partition_point(|c| c.0 <= index).saturating_sub(1)).copied().unwrap_or(px(0.));
        let mut runs = lay.runs.clone();
        for run in &mut runs {
            let mut glyphs = std::mem::take(&mut run.glyphs).into_vec();
            for g in &mut glyphs {
                g.position.x += shift(g.index);
            }
            run.glyphs = gpui::ShapedGlyphs::from_vec(glyphs);
        }
        let width = lay.width + shifts.last().copied().unwrap_or(px(0.));
        let unwrapped = LineLayout { font_size: lay.font_size, width, ascent: lay.ascent, descent: lay.descent, runs, len: lay.len };
        WrappedLineLayout { unwrapped_layout: Arc::new(unwrapped), wrap_boundaries: Default::default(), wrap_width: None }
    };
    let slot: &mut Arc<WrappedLineLayout> = line;
    *slot = Arc::new(new);
}

/// What a document's line has under its glyphs: its block's wash (and,
/// on a code block's, its language), a quote's bars, its marker, inline
/// code's washes, a rule. `origin` is
/// the text's, not the line's.
fn paint_deco(window: &mut Window, d: &Deco, line: &LineInfo, origin: Point<Pixels>, cx: &mut App) {
    let th = crate::theme::theme();
    let top = origin.y + line.y;
    let high = line.lh * line.subs.len() as f32;
    let wash = doc_wash();
    if let Some(diff) = &d.diff {
        diffs::paint_diff(window, diff, d.lift, line, origin, cx);
    }
    if let Some(w) = &d.wash {
        let r = |on: bool| if on { px(w.radius) } else { px(0.) };
        let b = Bounds::from_corners(point(origin.x + w.x0, top - w.up), point(origin.x + w.x1, top + high + w.down));
        window.paint_quad(fill(b, wash).corner_radii(gpui::Corners { top_left: r(w.top), top_right: r(w.top), bottom_left: r(w.bottom), bottom_right: r(w.bottom) }));
    }
    // (inside the wash's round corners, where it is the block's first
    // line or its last)
    if let (Some(tint), Some(w)) = (d.tint, &d.wash) {
        let r = |on: bool, pad: Pixels| if on { (px(w.radius) - pad).max(px(0.)) } else { px(0.) };
        let b = Bounds::from_corners(point(origin.x + w.x0, top), point(origin.x + w.x1, top + high));
        window.paint_quad(fill(b, tint).corner_radii(gpui::Corners { top_left: r(w.top, w.up), top_right: r(w.top, w.up), bottom_left: r(w.bottom, w.down), bottom_right: r(w.bottom, w.down) }));
    }
    if let Some((word, at)) = &d.lang {
        let _ = word.paint(point(origin.x + *at, top - d.lift), line.lh, gpui::TextAlign::Left, None, window, cx);
    }
    for &x in &d.bars {
        let b = Bounds::from_corners(point(origin.x + x, top - line.above), point(origin.x + x + px(3.), top + high + line.below));
        window.paint_quad(fill(b, rgb(th.body_border)));
    }
    let x = |i: usize| line.layout.unwrapped_layout.x_for_index(i);
    for &(a, b) in &d.chips {
        for (i, &(ds, de)) in line.subs.iter().enumerate() {
            let (s, e) = (a.max(ds), b.min(de));
            if s < e {
                let sy = top + line.lh * i as f32;
                let r = Bounds::from_corners(point(origin.x + line.indent + x(s) - x(ds) - px(2.), sy + px(1.)), point(origin.x + line.indent + x(e) - x(ds) + px(2.), sy + line.lh - px(1.)));
                window.paint_quad(fill(r, wash).corner_radii(px(3.)));
            }
        }
    }
    let mid = top + line.lh / 2.;
    let stroke = |window: &mut Window, pts: [Point<Pixels>; 3], w: f32, color: Hsla| {
        let mut p = gpui::PathBuilder::stroke(px(w));
        p.move_to(pts[0]);
        p.line_to(pts[1]);
        p.line_to(pts[2]);
        if let Ok(path) = p.build() {
            window.paint_path(path, color);
        }
    };
    match &d.mark {
        Some(Mark::Bullet(at)) => {
            let c = point(origin.x + *at, mid);
            window.paint_quad(fill(Bounds::new(point(c.x - px(2.), c.y - px(2.)), size(px(4.), px(4.))), rgb(th.text_dim)).corner_radii(px(2.)));
        }
        Some(Mark::Number(l, at)) => {
            let _ = l.paint(point(origin.x + *at, top - d.lift), line.lh, gpui::TextAlign::Left, None, window, cx);
        }
        Some(Mark::Task(done, at)) => {
            let b = Bounds::new(point(origin.x + *at - px(5.5), mid - px(5.5)), size(px(11.), px(11.)));
            if *done {
                window.paint_quad(fill(b, rgb(th.accent)).corner_radii(px(2.5)));
                let c = b.center();
                stroke(window, [point(c.x - px(3.), c.y), point(c.x - px(1.), c.y + px(2.5)), point(c.x + px(3.), c.y - px(2.5))], 1.5, rgb(th.body_bg));
            } else {
                window.paint_quad(gpui::quad(b, px(2.5), gpui::transparent_black(), px(1.), rgb(th.text_dim), gpui::BorderStyle::Solid));
            }
        }
        // a fold's ›, turned down when it is open
        Some(Mark::Chevron(open, at)) => {
            let c = point(origin.x + *at, mid);
            let pts = if *open { [point(c.x - px(3.5), c.y - px(1.5)), point(c.x, c.y + px(2.)), point(c.x + px(3.5), c.y - px(1.5))] } else { [point(c.x - px(1.5), c.y - px(3.5)), point(c.x + px(2.), c.y), point(c.x - px(1.5), c.y + px(3.5))] };
            stroke(window, pts, 1.25, rgb(th.text_dim));
        }
        None => {}
    }
    if let Some((x0, x1, under)) = d.rule {
        let y = if under { top + high - px(1.) } else { mid };
        window.paint_quad(fill(Bounds::from_corners(point(origin.x + x0, y), point(origin.x + x1, y + px(1.))), rgb(th.body_border)));
    }
}

/// What a document's line has over its glyphs: what is struck through.
/// `origin` is the line's.
fn paint_deco_over(window: &mut Window, d: &Deco, line: &LineInfo, origin: Point<Pixels>) {
    let x = |i: usize| line.layout.unwrapped_layout.x_for_index(i);
    for &(a, b) in &d.strikes {
        let ink = line.colors.iter().find(|c| a >= c.0 && a < c.1).map(|c| c.2).unwrap_or_else(|| rgb(crate::theme::theme().text_dim));
        for (i, &(ds, de)) in line.subs.iter().enumerate() {
            let (s, e) = (a.max(ds), b.min(de));
            if s < e {
                let cy = origin.y + line.y + line.lh * i as f32 + line.lh / 2. - d.lift + px(1.);
                let r = Bounds::from_corners(point(origin.x + x(s) - x(ds), cy - px(0.5)), point(origin.x + x(e) - x(ds), cy + px(0.5)));
                window.paint_quad(fill(r, ink));
            }
        }
    }
}

/// The code block whose wash `pos` is on, among a document's `lines`
/// drawn from `origin`, and whether `pos` is on its copy handle.
fn code_under(lines: &[LineInfo], origin: Point<Pixels>, pos: Point<Pixels>) -> Option<(u32, bool)> {
    lines.iter().filter(|l| !l.gone).find_map(|line| {
        let d = line.deco.as_ref()?;
        let ((code, _), w) = (d.code?, d.wash.as_ref()?);
        let top = origin.y + line.y;
        let b = Bounds::from_corners(point(origin.x + w.x0, top - w.up), point(origin.x + w.x1, top + line.lh * line.subs.len() as f32 + w.down));
        b.contains(&pos).then(|| (code, handle_box(line, origin).is_some_and(|h| h.contains(&pos))))
    })
}

/// Where the copy handle of the code block whose first line is `line`
/// is, `origin` the text's: a small box at the top right of the block's
/// wash, inside it. None for a line that is no block's first.
fn handle_box(line: &LineInfo, origin: Point<Pixels>) -> Option<Bounds<Pixels>> {
    let d = line.deco.as_ref().filter(|d| !line.gone && matches!(d.code, Some((_, true))))?;
    let w = d.wash.as_ref()?;
    let top = origin.y + line.y - w.up;
    Some(Bounds::new(point(origin.x + w.x1 - px(HANDLE_IN + HANDLE), top + px(HANDLE_IN)), size(px(HANDLE), px(HANDLE))))
}

/// A code block's copy handle (DESIGN.md "Documents"), drawn over the
/// block's first line `line` while the pointer is on the block: the icon
/// Snarf has in a tag, in the secondary ink, on the wash; in the ink and
/// on a step of it when the pointer is on the handle (`on`); a tick
/// while it says it has copied (`copied`). It is no part of the text: no
/// line is set for it, and no rune is under it but the code's.
fn paint_handle(window: &mut Window, line: &LineInfo, origin: Point<Pixels>, on: bool, copied: bool, cx: &mut App) {
    let Some(b) = handle_box(line, origin) else { return };
    let th = crate::theme::theme();
    let wash = doc_wash_hue();
    // (on the wash's own colour, so that code under it does not show
    // through the icon where a line wraps as far as the handle)
    window.paint_quad(fill(b, rgb(if on { mix(wash, th.text, 0.1) } else { wash })).corner_radii(px(5.)));
    let i = icon_index(if copied { COPIED } else { "Snarf" });
    let ink = rgb(if on || copied { th.text } else { th.text_dim });
    // (the 16 drawing as it is drawn, two points of the box round it)
    crate::icons::paint_at(window, i, b.center(), px(16.), ink, cx);
}

/// The status at a document's foot, under its last line (`at`: the
/// text's left, the line's bottom): the spinner every handle has while
/// it works, with what it says it is doing and how far along; what it is
/// blocked on, with its state's icon, in the ink a pill that asks has;
/// what went wrong.
fn paint_foot(window: &mut Window, f: &Foot, at: Point<Pixels>, cx: &mut App) {
    use apex_core::status::State;
    let th = crate::theme::theme();
    let fs = font_for(false);
    let lh = fs.line_height;
    let top = at.y + lh / 2.;
    if top > window.viewport_size().height {
        return;
    }
    let ink_: Hsla = match f.state {
        State::Blocked => rgb(mix(th.stale, th.text, 0.5)),
        State::Error => rgb(th.text),
        _ => rgb(th.text_dim),
    };
    let side = fs.size;
    let c = point(at.x + side / 2., top + lh / 2.);
    match f.state {
        State::Working => paint_work(window, c, SPIN_R, 1.5, rgb(th.accent), f.progress),
        _ => {
            if let Some(i) = status_icon(f.state, f.kind) {
                // in the room a letter's height across, at its own size
                crate::icons::paint_at(window, i, c, px(crate::icons::fit(f32::from(side))), ink_, cx);
            }
        }
    }
    let words = match f.progress {
        Some(p) => format!("{} · {p}%", f.text),
        None => f.text.clone(),
    };
    // one line of it: a status is a line
    let words = words.lines().next().unwrap_or_default().to_string();
    let run = TextRun { len: words.len(), font: fs.font.clone(), color: ink_, background_color: None, underline: None, strikethrough: None };
    let line = window.text_system().shape_line(SharedString::from(words), fs.size, &[run], None);
    let lift = ink_lift(window, &fs);
    let _ = line.paint(point(at.x + side + px(7.), top - lift), lh, gpui::TextAlign::Left, None, window, cx);
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = Option<Prepaint>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        // (drawn without waiting for a text's chunks: `apex_core::text`)
        apex_core::text::unwaited(|| {
            // acme's tiling decides every rectangle; the element fills the
            // box it is given
            let mut style = Style::default();
            style.size.width = relative(1.).into();
            style.size.height = relative(1.).into();
            let kind = Kind::of(self.view);
            if kind != Kind::Top && kind != Kind::Top {
                (window.request_layout(style, [], cx), ())
            } else {
                // the top row: its processes' pills, then its text
                let text: SharedString = {
                    let acme = self.acme.read(cx);
                    format!("{}{}", acme.top_head().text, acme.view_text(self.view)).into()
                };
                let mut fontspec = font_for(false);
                fontspec.line_height = tag_row_height();
                let pad = tag_line_height() - tag_row_height();
                let id = window.request_measured_layout(
                    style,
                    move |known: Size<Option<Pixels>>, avail: Size<AvailableSpace>, window, _cx| {
                        let width = known.width.or(match avail.width {
                            AvailableSpace::Definite(w) => Some(w),
                            _ => None,
                        });
                        // the top row does not wrap: it scrolls across (`tag_scroll`)
                        let wrap: Option<Pixels> = None;
                        let run = TextRun {
                            len: text.len(),
                            font: fontspec.font.clone(),
                            color: gpui::black(),
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        let n: usize = window
                            .text_system()
                            .shape_text(text.clone(), fontspec.size, &[run], wrap, None)
                            .map(|ls| ls.iter().map(|l| l.wrap_boundaries().len() + 1).sum())
                            .unwrap_or(1);
                        let extra = if kind == Kind::WinTag { px(1.) } else { px(0.) };
                        size(width.unwrap_or(px(100.)), fontspec.line_height * n.max(1) as f32 + pad + extra)
                    },
                );
                (id, ())
            }
        })
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Prepaint> {
        // (drawn without waiting for a text's chunks: `apex_core::text`)
        apex_core::text::unwaited(|| {
            let view = self.view;
            self.acme.update(cx, |acme, _cx| {
                let src = acme.source(view)?;
                let kind = src.kind;
                let mut fontspec = font_for(src.mono && kind == Kind::Body);
                if kind == Kind::Body {
                    fontspec.tabstop = src.tabstop;
                }
                // a tag's rows (its card's pad over and under them)
                if kind != Kind::Body {
                    fontspec.line_height = tag_row_height();
                }
                let lh = fontspec.line_height;
                let margin = if src.bare { px(0.) } else { px(MARGIN) };
                let room = (bounds.size.width - margin - px(4.)).max(px(10.));
                // the top row and the column tags are a line each, scrolled
                // across to their caret rather than wrapped
                let across = matches!(kind, Kind::Top | Kind::ColTag);
                let wrap = (!across).then_some(room);
                let height = bounds.size.height;
                let text = &src.text;
                let text_len = text.len();
                let total = text.line_count();
                // the sweep the text is set for: one under way, else what a
                // modifier-click would take, else what B2 just ran (`ran`),
                // its ink as strong as its wash
                let mut copied = src.copied;
                let (mut swept, fade) = match (src.hl.or(src.hint), src.ran) {
                    (Some(h), _) => (Some(h), 1.),
                    (None, Some((lo, hi, f))) if f > 0. => (Some((lo, hi, HlKind::Exec)), f),
                    _ => (None, 1.),
                };

                let mut lines = Vec::new();
                let mut rows = Vec::new();
                let (mut rows_end, mut shown) = (true, (0, text_len));
                let mut first = 0;
                let mut tag_pill = None;
                let (mut row_px, mut top_row, mut span, mut foot_room, mut doc_shown) = (Vec::new(), 0, None, px(0.), None);
                if kind != Kind::Body {
                    // what acme's wintaglines asks: how many lines the tag wraps to
                    let mut y = px(0.);
                    let mut n = 0;
                    let mut wrapped = 0usize;
                    // a window's name: its directory in the secondary ink, its
                    // last part in the primary; the commands after it (and a
                    // column's tag and the top row, all commands) quiet until
                    // the pointer is on the tag -- quiet, and still read
                    let th = crate::theme::theme();
                    let under = if kind == Kind::WinTag { th.tag_bg } else { ground(&th) };
                    let (marks, words) = th.tag_inks(under, src.hovered);
                    // the user's words in a window's tag: a step above apex's
                    let tint = Some(Tint { rest: rgb(marks), text: rgb(if kind == Kind::WinTag { th.text_dim } else { words }), sel: src.sel });
                    let head = src.head.as_ref().filter(|_| matches!(kind, Kind::WinTag | Kind::Top));
                    // the status on its pill at the right of the first row, no
                    // wider than near half the tag: the text wraps short of it
                    tag_pill = head.and_then(|h| h.status.as_ref()).filter(|_| kind == Kind::WinTag).and_then(|s| pill(window, &fontspec, s, src.progress.filter(|_| src.working), wrap.map_or(px(240.), |w| w * 0.45)));
                    let wrap = match &tag_pill {
                        Some(p) => wrap.map(|w| (w - p.width - px(PILL_GAP)).max(px(40.))),
                        None => wrap,
                    };
                    // a window's path shortened when it is what makes the tag
                    // wrap (`shortened`); a tag of more lines than one is long
                    // anyway, and keeps it whole
                    let short = match (kind, head) {
                        (Kind::WinTag, Some(h)) if total == 1 => shortened(window, text, &fontspec, wrap, tint, h),
                        _ => None,
                    };
                    let head = short.as_ref().or(head);
                    while let Some((s, e)) = text.line_range(n) {
                        let li = shape(window, &text.slice(s, e), s, e, e < text_len, &fontspec, swept, fade, wrap, y, tint, head.filter(|_| n == 0));
                        wrapped += li.subs.len().max(1);
                        y += li.height();
                        lines.push(li);
                        n += 1;
                    }
                    let trailing = text_len > 0 && text.char_at(text_len - 1) == '\n';
                    // acme's wintaglines counts the rows of text and adds the
                    // line a trailing newline leaves the caret on; the text's
                    // lines have that empty one already, counted once here
                    // the tiling sized this tag from the last frame's count (or
                    // none, a new tag): one that changed (the picker closed, a
                    // rename) is laid out again in the next frame, as acme's
                    // winresize does at once
                    let need = (wrapped - usize::from(trailing), trailing);
                    if acme.tag_need.insert(view, need) != Some(need) {
                        window.request_animation_frame();
                    }
                } else if let Some(d) = src.diff.as_ref() {
                    // a diff: the frame a document has, its lines the diff's
                    let set = diffs::DiffSet::new(window, text, d, &fontspec, room);
                    let laid = lay_doc(window, &set, &src, swept, fade, height, px(0.), px(0.));
                    if laid.top != src.origin || src.want_visible || src.show_at.is_some() {
                        acme.set_origin(view, laid.top);
                    }
                    if laid.shift == px(0.) && src.shift != 0. {
                        acme.forget_smooth(view);
                    }
                    first = laid.first;
                    lines = laid.lines;
                    rows = laid.rows;
                    rows_end = laid.rows_end;
                    shown = laid.shown;
                    row_px = laid.row_px;
                    top_row = laid.top_row;
                    span = laid.span;
                } else if let Some(d) = src.doc.as_ref() {
                    // a document: the same frame, its lines each of a height
                    // of their own (`lay_doc`)
                    let set = DocSet::new(window, text, d, &fontspec, room);
                    let as_shown = |r: (usize, usize, HlKind)| {
                        let (a, b) = d.doc.doc.shown((r.0, r.1));
                        (a, b, r.2)
                    };
                    // what a click takes of a link is where it goes, which is
                    // not drawn: the pill and the sweep are its label's
                    swept = swept.map(as_shown);
                    copied = copied.map(|(a, b, t)| {
                        let (a, b) = d.doc.doc.shown((a, b));
                        (a, b, t)
                    });
                    doc_shown = Some((src.hl.map(as_shown), src.hint.map(as_shown), src.ran.map(|(a, b, f)| {
                        let (a, b) = d.doc.doc.shown((a, b));
                        (a, b, f)
                    })));
                    let foot_h = if d.foot.is_some() { set.sans.line_height * 2. } else { px(0.) };
                    foot_room = foot_h + px(d.under);
                    let laid = lay_doc(window, &set, &src, swept, fade, height, px(d.under), foot_room);
                    if laid.top != src.origin || src.want_visible || src.show_at.is_some() {
                        acme.set_origin(view, laid.top);
                    }
                    if laid.shift == px(0.) && src.shift != 0. {
                        acme.forget_smooth(view);
                    }
                    first = laid.first;
                    lines = laid.lines;
                    rows = laid.rows;
                    rows_end = laid.rows_end;
                    shown = laid.shown;
                    row_px = laid.row_px;
                    top_row = laid.top_row;
                    span = laid.span;
                } else if kind == Kind::Body {
                    // acme's frame: from the origin, which may be anywhere in a
                    // line -- the view starts at the row it is on, the line
                    // wrapped from its own start whatever row is at the top --
                    // and down the rows to the bottom
                    let line = |n: usize, y: Pixels, hl| text.line_range(n).map(|(s, e)| shape(window, &text.slice(s, e), s, e, e < text_len, &fontspec, hl, fade, wrap, y, None, None));
                    let mut top = src.origin.min(text_len);
                    // a view being brought somewhere is at its row, not between;
                    // one whose selection is in view already (typing) stays
                    // where it is scrolled, or it would jump there and back
                    let mut shift = if src.show_at.is_some() { px(0.) } else { px(src.shift) };
                    for pass in 0..2 {
                        lines.clear();
                        first = text.line_of(top).min(total.saturating_sub(1));
                        let mut y = -shift;
                        let mut n = first;
                        while y < height {
                            let Some(mut li) = line(n, y, swept) else { break };
                            if n == first {
                                // the rows of the first line above the top one
                                // are above the view
                                li.y -= lh * li.row_of(top) as f32;
                                y = li.y;
                            }
                            y += li.height();
                            lines.push(li);
                            n += 1;
                        }
                        if pass == 1 {
                            break;
                        }
                        // what is to be shown: textshow's position, `quarters`
                        // quarters of the window down (one for new errors
                        // text, three for a program's output), or the selection
                        // (a selection by its start: a line plumbed or looked
                        // to ends at the next line's start, and shown by its end
                        // from below it came to the top as the line under it,
                        // the line itself just out of sight above)
                        let want = match (src.show_at, src.want_visible) {
                            (Some((q, quarters)), _) => Some((q, Some(height * (quarters as f32 / 4.)))),
                            (None, true) => Some((src.sel.0, None)),
                            _ => None,
                        };
                        let Some((q, room)) = want else { break };
                        let q = q.min(text_len);
                        let cl = text.line_of(q);
                        // in view: its row wholly on screen (the top one while
                        // scrolled into it counts)
                        let row_y = cl.checked_sub(first).and_then(|i| lines.get(i)).map(|l| l.y + lh * l.row_of(q) as f32);
                        if row_y.is_some_and(|ry| ry + lh > px(0.) && ry + lh <= height) {
                            break;
                        }
                        let above_top = cl < first || row_y.is_some_and(|ry| ry < px(0.));
                        // the selection above: its row at the top; else half
                        // way down, as acme's textshow
                        let room = room.unwrap_or(if above_top { px(0.) } else { height / 2. });
                        top = top_for(window, text, &fontspec, wrap, q, room, height);
                        shift = px(0.);
                    }
                    if top != src.origin || src.want_visible || src.show_at.is_some() {
                        acme.set_origin(view, top);
                    }
                    // brought to a row: the scroll between rows is gone with it
                    if shift == px(0.) && src.shift != 0. {
                        acme.forget_smooth(view);
                    }
                    // the rows: a screen of them above the top, for scrolling
                    // back across, and those laid out from it down
                    let mut up = Vec::new();
                    if let Some(l) = lines.first() {
                        let starts = l.row_starts();
                        let r0 = l.row_of(top);
                        up.extend(starts[..r0].iter().rev());
                        let mut n = first;
                        while n > 0 && lh * up.len() as f32 <= height {
                            n -= 1;
                            let Some(li) = line(n, px(0.), None) else { break };
                            up.extend(li.row_starts().iter().rev());
                        }
                        up.reverse();
                        up.extend(starts[r0..].iter());
                        for li in &lines[1..] {
                            up.extend(li.row_starts());
                        }
                        rows_end = first + lines.len() >= total;
                        // what shows, from the top row to the end of the last
                        // row whose top is in view
                        let mut end = l.start;
                        for li in &lines {
                            let starts = li.row_starts();
                            for (i, _) in starts.iter().enumerate() {
                                if li.y + lh * i as f32 >= height {
                                    break;
                                }
                                end = starts.get(i + 1).copied().unwrap_or(li.end + usize::from(li.has_newline));
                            }
                        }
                        shown = (starts[r0], end.max(starts[r0]));
                    }
                    rows = up;
                } else {
                    unreachable!()
                }
                let hscroll = if across { tag_scroll(acme, view, &lines, src.sel.1, room) } else { px(0.) };
                let widest = lines.iter().map(|l| l.layout.unwrapped_layout.width).fold(px(0.), |a, b| a.max(b));
                let overflow = if across { (hscroll > px(0.5), widest - hscroll > room + px(0.5)) } else { (false, false) };
                // the body this draws, when it is one: its lane's outline,
                // ticks and handle are that body's
                let body = view.face().filter(|_| view.is_body());
                let hushed = body.is_some_and(|at| acme.hushed(at));
                Some(Prepaint {
                    pill: tag_pill,
                    lenses: src.head.as_ref().filter(|_| kind == Kind::WinTag).map(|h| h.lenses.clone()).unwrap_or_default(),
                    hscroll,
                    overflow,
                    kind,
                    fontspec,
                    lines,
                    rows,
                    rows_end,
                    shown,
                    text_len,
                    total_lines: total,
                    first_line: first,
                    // (a calm tag draws none of its words, and so
                    // nothing that is on them: `Source::calm`)
                    sel: if src.calm { (0, 0) } else { src.sel },
                    hl: doc_shown.map_or(src.hl, |s| s.0),
                    ran: doc_shown.map_or(src.ran, |s| s.2),
                    copied,
                    head_copied: src.head_copied,
                    bar_copied: src.bar_copied,
                    head_swept: src.head_swept,
                    hint: doc_shown.map_or(src.hint, |s| s.1),
                    marks: src.marks.clone(),
                    strike: src.strike.filter(|_| !src.calm),
                    dirty: src.dirty,
                    stale: src.stale,
                    working: src.working,
                    icon: src.icon.clone(),
                    fenced: src.fenced,
                    calm: src.calm,
                    keyed: src.keyed,
                    alias: src.alias.clone().filter(|_| src.calm && kind == Kind::WinTag),
                    round: src.round,
                    scroller: src.scroller,
                    lane: acme.lane_open(view) || body.is_some_and(|at| acme.outline.open == Some(at)),
                    chosen: body.and_then(|at| acme.lane_chosen(at)),
                    // the places the body's marks are, all of them, while
                    // it has marks -- in a window that is not quiet, or
                    // with the pointer in its lane (`Acme::quiet`)
                    ticks: match body {
                        Some(at) if !src.marks.is_empty() && !hushed => acme.look_ticks(at, &src.marks, text_len, f32::from(bounds.size.height), window.scale_factor()),
                        _ => Default::default(),
                    },
                    here: Some(src.sel).filter(|sel| !hushed && crate::look::on_mark(&src.marks, *sel)).map(|sel| crate::lane::share(sel.0, text_len)),
                    hiding: src.hiding,
                    key_caret: src.key_caret,
                    bare: src.bare,
                    doc: src.doc.is_some() || src.diff.is_some(),
                    row_px,
                    top_row,
                    foot_room,
                    span,
                    foot: src.doc.as_ref().and_then(|d| d.foot.clone()),
                    handle: body.filter(|_| src.doc.is_some()).and_then(|at| acme.code_handle(at)),
                })
            })
        })
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepaint: &mut Option<Prepaint>,
        window: &mut Window,
        cx: &mut App,
    ) {
        // (drawn without waiting for a text's chunks: `apex_core::text`)
        apex_core::text::unwaited(|| {
            let Some(pp) = prepaint.take() else { return };
            // what B2 ran, going: drawn again until it has gone, blinked off
            // or not
            if pp.ran.is_some() || pp.head_swept.is_some_and(|f| f < 1.) || pp.copied.is_some() || pp.head_copied.is_some() || pp.bar_copied.is_some() {
                window.request_animation_frame();
            }
            let mut pal = palette(pp.kind);
            // a tag the keys are not going to: its selection at rest, a third
            // back to the ground it is on -- as its written ground is the
            // bar's own then, the tag with the keys the one that stands out
            if pp.kind != Kind::Body && pp.key_caret.is_none() {
                let th = crate::theme::theme();
                if !th.acme {
                    let under = if pp.kind == Kind::WinTag { th.tag_bg } else { ground(&th) };
                    pal.sel = rgb(mix(th.tag_sel, under, 0.35));
                }
            }
            // the tag's words are in a field now (below): what is drawn on
            // them is the field's height, and not the bar's round it
            let fielded = pp.kind == Kind::WinTag && pp.key_caret.is_some() && crate::theme::theme().tag_head().is_some();
            let lh = pp.fontspec.line_height;
            let lift = ink_lift(window, &pp.fontspec);
            // where a status's pill is drawn, for a click on it to find
            let pills = self.acme.read(cx).status_pills.clone();
            // a tag's lines centred in its card, as much room over them as
            // under (a tag's card is a pixel taller than its line, for its
            // border); a folded window's card is a little shorter than the
            // line, which is then clipped as much top as bottom. On whole
            // pixels, so the text stays crisp.
            // Text wrapped to more rows than its tag has room for (a narrow
            // column's tag) keeps its top where it was, as acme's does: only
            // spare room is shared out, and a single line clipped evenly.
            // A tag wrapped to rows with room for one alone (a folded
            // window's): its first row is all of it, drawn as a tag of one
            // row is -- centred, its head's ground and its bands to the
            // card's foot -- and nothing of the next under it.
            let rows: usize = pp.lines.iter().map(|l| l.subs.len().max(1)).sum::<usize>().max(1);
            let first_only = pp.kind != Kind::Body && rows > 1 && bounds.size.height < lh * 2.;
            let rows = if first_only { 1 } else { rows };
            // a tag's line past its row, each way: what is drawn the height of
            // a line reaches into the card's pad (`tag_row_height`)
            let ext = if pp.kind != Kind::Body { (tag_line_height() - lh) / 2. } else { px(0.) };
            let shift = if pp.kind != Kind::Body {
                let spare = bounds.size.height - lh * rows as f32;
                let half = if spare >= px(0.) || rows == 1 { f32::from(spare) / 2. } else { 0. };
                let scale = window.scale_factor();
                px((half * scale).round() / scale)
            } else {
                px(0.)
            };
            let margin = if pp.bare { px(0.) } else { px(MARGIN) };
            let origin = point(bounds.left() + margin, bounds.top() + shift);
            // how far a band on the row at `sy` reaches past it, up and down:
            // into the pad over the first row and under the last, not into
            // another row
            let first_y = origin.y + pp.lines.first().map_or(px(0.), |l| l.y);
            let last_y = first_y + lh * (rows - 1) as f32;
            let reach = move |sy: Pixels| (if sy <= first_y + px(0.5) { ext } else { px(0.) }, if sy >= last_y - px(0.5) { ext } else { px(0.) });

            // (a notified window says so by its handle, not its header)
            // (a folded window's, quiet: a step back toward the ground the
            // cards are on -- a column of them is less of a ladder)
            let header_bg = if pp.kind == Kind::WinTag && pp.calm && pp.round.1 {
                let th = crate::theme::theme();
                rgb(mix(th.tag_bg, ground(&th), FOLDED_BACK)).into()
            } else {
                pal.bg
            };
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                // a card's corners where it has them; the column tags and the
                // top row on the ground, with no card of their own
                let r = px(CARD_RADIUS);
                let radii = gpui::Corners { top_left: if pp.round.0 { r } else { px(0.) }, top_right: if pp.round.0 { r } else { px(0.) }, bottom_left: if pp.round.1 { r } else { px(0.) }, bottom_right: if pp.round.1 { r } else { px(0.) } };
                let bg = if matches!(pp.kind, Kind::ColTag | Kind::Top) { rgb(ground(&crate::theme::theme())) } else { header_bg };
                // a window's tag has two grounds: the head on the tag's own,
                // and where the user's words are typed another, a step
                // toward the paper (`Theme::tag_head`) -- what is written on
                // (only while what is typed would go to the tag's words --
                // the keys' view is this tag; at rest the bar is one tone,
                // its own)
                let head_tone = crate::theme::theme().tag_head().filter(|_| pp.kind == Kind::WinTag && pp.key_caret.is_some());
                window.paint_quad(fill(bounds, bg).corner_radii(radii));
                // the second ground: a field in the bar, the bar's own
                // colour all round it -- the room over the first row and
                // under the last is the bar's, and as much at the right --
                // from where the head ends to there, and every row after
                // that one from the left. Rounded at each corner it has, so
                // it is a shape of its own and not the paper come up: the
                // bar is still a bar over the body, and the words in the
                // field stand off the paper under them. (A head that takes
                // its rows whole leaves none.)
                if let (Some(light), Some(line)) = (head_tone, pp.lines.first()) {
                    let (from, sub) = match line.bar {
                        Some(d) => {
                            let lay = &line.layout.unwrapped_layout;
                            let sub = line.subs.iter().position(|&(ds, de)| d >= ds && d < de).unwrap_or(0);
                            let end = origin.x + (lay.x_for_index(d) + lay.x_for_index(d + 1)) / 2. - lay.x_for_index(line.subs[sub].0);
                            ((end - px(HEAD_LEAD)).clamp(bounds.left(), bounds.right()), sub)
                        }
                        None => (bounds.left(), 0),
                    };
                    let (top, foot) = (first_y.max(bounds.top()), (first_y + lh * rows as f32).min(bounds.bottom()));
                    // (the room at the sides: what there is under it, a
                    // little at least and never much)
                    let side = (bounds.bottom() - foot).clamp(px(2.), px(3.));
                    let (left, right) = (bounds.left() + side, bounds.right() - side);
                    let fr = r.min(lh / 2.);
                    let sub = sub.min(rows - 1);
                    // (a head that fills its row to the right leaves the
                    // field none of it: the field begins with the next)
                    let first = if from.max(left) >= right { sub + 1 } else { sub };
                    // the step where the row under the head comes out to
                    // the left of the first: its two corners, the one
                    // that turns out and the one that turns in, as round
                    // as the rest, or as the step has room for
                    let step = if first == sub { (from - left).max(px(0.)) } else { px(0.) };
                    let sr = fr.min(step / 2.);
                    for i in first..rows {
                        let (y0, y1) = (top + lh * i as f32, if i + 1 == rows { foot } else { top + lh * (i + 1) as f32 });
                        let x0 = if i == sub { from.max(left) } else { left };
                        // no corner of the field is square: its first
                        // row's top, its last's foot, and the step
                        let juts = i == first + 1 && step > px(0.);
                        let corners = gpui::Corners {
                            top_left: if i == first { fr } else if juts { sr } else { px(0.) },
                            top_right: if i == first { fr } else { px(0.) },
                            bottom_left: if i + 1 == rows { fr } else { px(0.) },
                            bottom_right: if i + 1 == rows { fr } else { px(0.) },
                        };
                        window.paint_quad(fill(Bounds::from_corners(point(x0, y0), point(right, y1)), rgb(light)).corner_radii(corners));
                        // the corner that turns in: the field in its
                        // square, and the bar over that with its own
                        // corner round -- the head's foot runs into the
                        // field's side in one curve
                        if juts && sr > px(0.5) {
                            let nook = Bounds::from_corners(point(from - sr, y0 - sr), point(from, y0));
                            window.paint_quad(fill(nook, rgb(light)));
                            window.paint_quad(fill(nook, bg).corner_radii(gpui::Corners { bottom_right: sr, ..Default::default() }));
                        }
                    }
                }
                // the session's row, and a column's tag: the same ground under
                // the user's words while the keys would go to them, and only
                // then -- from where apex's own part ends (the session's
                // processes; a column's tag is all the user's, past its
                // grip) to the row's right. On the columns' ground, not a
                // card with a body under it: rounded all round
                if let (Kind::Top | Kind::ColTag, true, Some(line)) = (pp.kind, pp.key_caret.is_some(), pp.lines.first()) {
                    let th = crate::theme::theme();
                    if let Some(light) = th.written_on(ground(&th)) {
                        let lay = &line.layout.unwrapped_layout;
                        let lead = if line.head > 0 && line.subs.first().is_some_and(|&(_, de)| line.head <= de) { lay.x_for_index(line.head) - px(HEAD_LEAD) } else { px(-5.) };
                        let x0 = (origin.x + lead).clamp(bounds.left(), bounds.right());
                        let tall = (first_y + lh * rows as f32).min(bounds.bottom());
                        window.paint_quad(fill(Bounds::from_corners(point(x0, first_y.max(bounds.top())), point(bounds.right(), tall)), rgb(light)).corner_radii(r.min(lh / 2.)));
                    }
                }
                // between what a window is called and where it is, a small
                // `›` at the middle of the row, in the quiet ink: the one
                // shape the row high is the head's end
                // (and between the parts of the session's row, the same)
                if let (Kind::WinTag | Kind::Top, Some(line)) = (pp.kind, pp.lines.first()) {
                    let lay = &line.layout.unwrapped_layout;
                    let ink: Hsla = rgb(crate::theme::theme().text_dim).into();
                    let half = cap_height(window, &pp.fontspec) * 0.42;
                    // (none in a head that is not drawn: `aliased`)
                    for &(d, _, atom) in line.atoms.iter().filter(|_| aliased(&pp, line).is_none()) {
                        let Some(sub) = line.subs.iter().position(|&(ds, de)| d >= ds && d < de).filter(|&i| atom == Atom::Sep && i < rows) else { continue };
                        let cy = first_y + lh * sub as f32 + lh / 2.;
                        let mid = origin.x + (lay.x_for_index(d) + lay.x_for_index(d + 1)) / 2. - lay.x_for_index(line.subs[sub].0);
                        paint_sep(window, point(mid, cy), half, ink);
                    }
                }

                let mut scrollbar = None;
                let mut overlay = None;
                let mut layout_box = None;
                match pp.kind {
                    Kind::Body => {
                        // the lane is acme's, B1, B2 and B3 all as ever, down
                        // the body's left under the handle; what shows in it
                        // is a line and a bar (`lane`)
                        let sb = Bounds::new(bounds.origin, size(px(LANE), bounds.size.height));
                        // acme's: the runes shown, of all of them
                        let total = pp.text_len.max(1) as f32;
                        let (s0, s1) = if pp.text_len == 0 { (0., 1.) } else { (pp.shown.0 as f32 / total, (pp.shown.1 as f32 / total).min(1.)) };
                        // in the full ink while the text moves or the pointer
                        // is in the lane; drawn once the text is
                        let (used, again) = pp.scroller;
                        // (an input strip is a box of a line or two with no
                        // handle over it: its lane is empty until what is
                        // typed there is more than it shows)
                        let strip = self.view.is_input() && s0 <= 0. && s1 >= 1.;
                        overlay = (!strip).then_some((s0, s1, used || pp.lane));
                        if let Some(at) = again {
                            draw_again_at(window, at);
                        }
                        scrollbar = Some(sb);
                    }
                    Kind::WinTag => {
                        let th = crate::theme::theme();
                        let b = Bounds::new(point(bounds.left(), origin.y - ext), size(px(SCROLLWID), lh + ext * 2.));
                        // (its shape and its fill, no more: the work is
                        // the name's to say, and the pill's)
                        // (nor that it has grown to its column: what is
                        // behind it shows its edges under its foot)
                        let d = dot(&th, pp.stale, pp.dirty, false, None);
                        // in from the card's rounded corner, over the bar
                        let c = point(b.left() + px(SPINE), b.top() + b.size.height / 2.);
                        match &pp.icon {
                            // its icon where the circle would be, saying
                            // what the circle does the same way: in outline
                            // in the quiet ink, filled in the fill's
                            Some(i) => {
                                let side = px(crate::icons::HANDLE_SIDE).min(b.size.height);
                                let r = Bounds::new(point(c.x - side / 2., c.y - side / 2.), size(side, side));
                                let ink = d.fill.or(d.ring).unwrap_or(th.text_dim);
                                crate::icons::paint_mark(window, &i.mark, r, rgb(ink).into(), cx);
                                if i.pip {
                                    // a set with no filled drawing: the
                                    // circle's fill, small, at its corner
                                    let pr = px(2.25);
                                    let at = point(r.right() - pr, r.bottom() - pr);
                                    let pip = Bounds::new(point(at.x - pr, at.y - pr), size(pr * 2., pr * 2.));
                                    window.paint_quad(gpui::quad(pip, pr, rgb(ink), px(1.), header_bg, gpui::BorderStyle::Solid));
                                }
                            }
                            None => paint_dot(window, &d, c),
                        }
                        layout_box = Some(b);
                    }
                    Kind::ColTag => {
                        let b = Bounds::new(point(bounds.left(), origin.y - ext), size(px(SCROLLWID), lh + ext * 2.));
                        paint_grip_as(window, b, rgb(crate::theme::theme().text_dim), pp.hiding);
                        layout_box = Some(b);
                    }
                    // bare: nothing for the square to say, and no room for it
                    Kind::Top if pp.bare => {}
                    Kind::Top => {
                        // the session's own square: nothing to drag, so no grip;
                        // a click takes the oldest notification (watching is
                        // the title bar's chip and banner to say: `standing`)
                        let b = Bounds::new(point(bounds.left(), origin.y - ext), size(px(SCROLLWID), lh + ext * 2.));
                        layout_box = Some(b);
                    }
                }

                let (q0, q1) = pp.sel;
                let right = bounds.right();
                // a line that does not wrap, scrolled across: drawn and hit
                // that far left, and kept off the margin before it (a pill's
                // wash still reaching its three pixels into it)
                let origin = point(origin.x - pp.hscroll, origin.y);
                let clip = if pp.hscroll > px(0.) { Bounds::from_corners(point(bounds.left() + margin - px(3.), bounds.top()), bounds.bottom_right()) } else { bounds };
                let clip = if first_only { Bounds::from_corners(clip.origin, point(clip.right(), (first_y + lh).min(clip.bottom()))) } else { clip };
                window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
                    // (a diff's row is its line and the one set beside it)
                    // where what was just copied is drawn, a box a row of it:
                    // the band of light goes over them when all is drawn
                    let mut copied_rows: Vec<Bounds<Pixels>> = Vec::new();
                    for line in pp.lines.iter().flat_map(|l| std::iter::once(l).chain(l.others())) {
                        if line.gone {
                            continue;
                        }
                        // a document's line: what it has under its glyphs,
                        // and then its own height, place and ink's lift
                        if let Some(d) = &line.deco {
                            paint_deco(window, d, line, origin, cx);
                            // a list's entry dot is all of: the chosen row of
                            // a palette, washed from edge to edge
                            if d.entry && q0 < q1 && (q0, q1) == (line.start, line.end) {
                                let r = Bounds::from_corners(point(origin.x - px(4.), origin.y + line.y), point(right - px(4.), origin.y + line.y + line.lh));
                                window.paint_quad(fill(r, pal.sel).corner_radii(px(ENTRY_RADIUS)));
                            }
                            // a diagram is all its line has: no glyphs, and so
                            // no selection, sweep or caret drawn over it
                            if let Some(f) = &d.figure {
                                paint_figure(window, f, point(origin.x + line.indent, origin.y + line.y), cx);
                                continue;
                            }
                        }
                        let (lh, lift) = (line.lh, line.deco.as_ref().map_or(lift, |d| d.lift));
                        let origin = point(origin.x + line.indent, origin.y);
                        let ly = origin.y + line.y;
                        let x = |d: usize| line.layout.unwrapped_layout.x_for_index(d);
                        // the selection a ⌘- or ⌥-click would take (the pointer
                        // on it): shown as the pill, not under it as the selection
                        // the Look word's places, faintly, under the selection
                        if !pp.marks.is_empty() {
                            let wash = rgb(crate::theme::theme().look_mark());
                            let from = pp.marks.partition_point(|m| m.1 <= line.start);
                            for &(a, b) in pp.marks[from..].iter().take_while(|m| m.0 <= line.end) {
                                let (lo, hi) = (a.max(line.start), b.min(line.end));
                                if lo >= hi {
                                    continue;
                                }
                                let (dlo, dhi) = (line.to_disp(lo), line.to_disp(hi));
                                for (i, &(ds, de)) in line.subs.iter().enumerate() {
                                    let (s, e) = (dlo.max(ds), dhi.min(de));
                                    if s < e {
                                        let sy = ly + lh * i as f32;
                                        let r = Bounds::from_corners(point(origin.x + x(s) - x(ds) - px(1.), sy + px(1.)), point(origin.x + x(e) - x(ds) + px(1.), sy + lh - px(1.)));
                                        window.paint_quad(fill(r, wash).corner_radii(px(3.)));
                                    }
                                }
                            }
                        }
                        let sel_is_pill = q0 < q1 && pp.hint.is_some_and(|(a, b, _)| (a, b) == (q0, q1));
                        let ranges: [(usize, usize, Hsla); 2] = [
                            if sel_is_pill { (0, 0, pal.sel) } else { (q0, q1, pal.sel) },
                            match (pp.hl, pp.ran) {
                                (Some((lo, hi, HlKind::Exec)), _) => (lo, hi, rgb(crate::theme::theme().sweep(true).0)),
                                (Some((lo, hi, HlKind::Look)), _) => (lo, hi, rgb(crate::theme::theme().sweep(false).0)),
                                // what B2 ran: its sweep, as strong as it still is
                                (None, Some((lo, hi, f))) if f > 0. => (lo, hi, rgb(crate::theme::theme().sweep(true).0).opacity(f)),
                                _ => (0, 0, pal.sel),
                            },
                        ];
                        // a pill under what a click with ⌘ (B3) or ⌥ (B2) held
                        // would take, in that sweep's own colour, its text in the
                        // sweep's ink: what the click would drag, before it does
                        {
                            let th = crate::theme::theme();
                            let pill = match pp.hint {
                                Some((a, b, HlKind::Look)) => Some((a, b, th.sweep(false).0)),
                                Some((a, b, HlKind::Exec)) => Some((a, b, th.sweep(true).0)),
                                None => None,
                            };
                            if let Some((a, b, color)) = pill {
                                let (lo, hi) = (a.max(line.start), b.min(line.end));
                                if lo < hi {
                                    let (dlo, dhi) = (line.to_disp(lo), line.to_disp(hi));
                                    for (i, &(ds, de)) in line.subs.iter().enumerate() {
                                        let (s, e) = (dlo.max(ds), dhi.min(de));
                                        if s < e {
                                            let sy = ly + lh * i as f32;
                                            let (up, down) = reach(sy);
                                            let r = Bounds::from_corners(point(origin.x + x(s) - x(ds) - px(3.), sy - up + px(1.)), point(origin.x + x(e) - x(ds) + px(3.), sy + lh + down - px(1.)));
                                            window.paint_quad(fill(r, rgb(color)).corner_radii(px(SWEEP_RADIUS)));
                                        }
                                    }
                                }
                            }
                        }
                        for (k, (a, b, color)) in ranges.into_iter().enumerate() {
                            if a >= b {
                                continue;
                            }
                            let lo = a.max(line.start);
                            let hi = b.min(line.end + usize::from(line.has_newline));
                            if lo > line.end || hi < line.start || (lo >= hi && !(line.has_newline && a <= line.end && b > line.end)) {
                                continue;
                            }
                            let incl_nl = line.has_newline && b > line.end && a <= line.end;
                            let dlo = line.to_disp(lo.min(line.end));
                            let dhi = line.to_disp(hi.min(line.end));
                            for (i, &(ds, de)) in line.subs.iter().enumerate() {
                                let last = i + 1 == line.subs.len();
                                let s = dlo.max(ds);
                                let e = dhi.min(de);
                                let mut x0 = None;
                                let mut x1 = None;
                                if s < e {
                                    x0 = Some(x(s) - x(ds));
                                    x1 = Some(x(e) - x(ds));
                                }
                                if last && incl_nl && dlo <= de {
                                    x0 = Some(x0.unwrap_or(x(dlo.max(ds)) - x(ds)));
                                    // a text's line is selected to the edge;
                                    // a document's (and a diff's) is set in a
                                    // measure of its own, so its end is a
                                    // stub past its last rune and no further
                                    x1 = Some(if pp.doc { x(dhi.clamp(ds, de)) - x(ds) + lh * 0.3 } else { right - origin.x });
                                }
                                if let (Some(x0), Some(x1)) = (x0, x1) {
                                    let sy = ly + lh * i as f32;
                                    // softly rounded, as a modern editor's selection
                                    // is: the whole of it one shape, its rows joined
                                    // square -- only the top row's top corners and
                                    // the bottom row's bottom ones rounded, or each
                                    // row's corners would notch its edges
                                    let top = a >= line.start && dlo >= ds && (dlo < de || last);
                                    let bottom = if incl_nl { last && b == line.end + 1 } else { dhi > ds && dhi <= de };
                                    let r = px(if k == 1 { SWEEP_RADIUS } else { 3. });
                                    let radii = gpui::Corners {
                                        top_left: if top { r } else { px(0.) },
                                        top_right: if top { r } else { px(0.) },
                                        bottom_left: if bottom { r } else { px(0.) },
                                        bottom_right: if bottom { r } else { px(0.) },
                                    };
                                    // (in the field, a row of it and no more:
                                    // the bar's colour stays all round the field)
                                    let in_field = fielded && line.bar.is_none_or(|d| dlo.max(ds) > d);
                                    let (up, down) = if in_field { (px(0.), px(0.)) } else { reach(sy) };
                                    window.paint_quad(fill(Bounds::from_corners(point(origin.x + x0, sy - up), point(origin.x + x1, sy + lh + down)), color).corner_radii(radii));
                                }
                            }
                        }

                        // where the selection is drawn, row for row (above):
                        // a row that wraps is lit to its last rune, and a
                        // line the copy goes on past to the edge only where
                        // the selection does -- a text's; a document's and a
                        // diff's, a stub past its end. (It was lit to the
                        // window's edge wherever the copy went on, across
                        // a page whose selection was a few words wide.)
                        if let Some((a, b, _)) = pp.copied.filter(|c| c.1 > line.start && c.0 <= line.end) {
                            let (lo, hi) = (a.max(line.start), b.min(line.end));
                            let incl_nl = line.has_newline && b > line.end;
                            let (dlo, dhi) = (line.to_disp(lo), line.to_disp(hi));
                            let last = line.subs.len() - 1;
                            for (i, &(ds, de)) in line.subs.iter().enumerate() {
                                let (s, e) = (dlo.max(ds), dhi.min(de));
                                let mut span = (s < e).then(|| (x(s) - x(ds), x(e) - x(ds)));
                                if i == last && incl_nl && dlo <= de {
                                    let x0 = span.map_or(x(dlo.max(ds)) - x(ds), |p| p.0);
                                    span = Some((x0, if pp.doc { x(dhi.clamp(ds, de)) - x(ds) + lh * 0.3 } else { right - origin.x }));
                                }
                                if let Some((x0, x1)) = span {
                                    let sy = ly + lh * i as f32;
                                    copied_rows.push(Bounds::from_corners(point(origin.x + x0, sy), point(origin.x + x1.max(x0), sy + lh)));
                                }
                            }
                        }
                        if pp.head_copied.is_some() {
                            for (i, &(ds, de)) in line.subs.iter().enumerate() {
                                let parts = line.atoms.iter().filter(|x| matches!(x.2, Atom::Dir(_) | Atom::Name)).map(|x| (x.0.max(ds), x.1.min(de))).filter(|(s, e)| s < e);
                                let Some((s, e)) = parts.reduce(|u, v| (u.0.min(v.0), u.1.max(v.1))) else { continue };
                                let sy = ly + lh * i as f32;
                                copied_rows.push(Bounds::from_corners(point(origin.x + x(s) - x(ds), sy), point(origin.x + x(e) - x(ds), sy + lh)));
                            }
                        }

                        // the path B2 holds or just ran, under B2's sweep: its
                        // folders and name, one piece on each row they are on
                        if let Some(f) = pp.head_swept.filter(|&f| f > 0.) {
                            let color = rgb(crate::theme::theme().sweep(true).0).opacity(f);
                            for (i, &(ds, de)) in line.subs.iter().enumerate() {
                                let parts = line.atoms.iter().filter(|x| matches!(x.2, Atom::Dir(_) | Atom::Name)).map(|x| (x.0.max(ds), x.1.min(de))).filter(|(s, e)| s < e);
                                let Some((s, e)) = parts.reduce(|u, v| (u.0.min(v.0), u.1.max(v.1))) else { continue };
                                let sy = ly + lh * i as f32;
                                let (up, down) = reach(sy);
                                let r = Bounds::from_corners(point(origin.x + x(s) - x(ds), sy - up), point(origin.x + x(e) - x(ds), sy + lh + down));
                                window.paint_quad(fill(r, color).corner_radii(px(SWEEP_RADIUS)));
                            }
                        }

                        // a chip under display bytes `a..b`, a piece on each row it
                        // is on where the line wraps -- its ends rounded only where
                        // it starts and ends; as tall as the ink and a little, and
                        // never more than the card less a margin (a folded
                        // window's is shorter)
                        // (capped by the card's line, as ever -- and, the tag
                        // wrapped, by its rows' pitch, a gap between each row's)
                        let tall = (ink(window, &pp.fontspec).1 + px(4.)).min(bounds.size.height.min(lh + ext * 2.) - px(3.));
                        let tall = if rows > 1 { tall.min(lh - px(1.)) } else { tall };
                        let chip = |window: &mut Window, a: usize, b: usize, past: Pixels, color: Hsla| {
                            for (i, &(ds, de)) in line.subs.iter().enumerate() {
                                let (s, e) = (a.max(ds), b.min(de));
                                if s >= e {
                                    continue;
                                }
                                let sy = ly + lh * i as f32 + (lh - tall) / 2.;
                                let x1 = origin.x + x(e) - x(ds) + if e == b { past } else { px(0.) };
                                let r = Bounds::from_corners(point(origin.x + x(s) - x(ds), sy), point(x1, sy + tall));
                                let (open, shut) = (if s == a { tall / 2. } else { px(0.) }, if e == b { tall / 2. } else { px(0.) });
                                window.paint_quad(fill(r, color).corner_radii(gpui::Corners { top_left: open, bottom_left: open, top_right: shut, bottom_right: shut }));
                            }
                        };
                        let th = crate::theme::theme();
                        // a process on a pill: its name and its ×
                        for &(a, _, atom) in &line.atoms {
                            let Atom::Proc(id) = atom else { continue };
                            let Some(&(_, b, _)) = line.atoms.iter().find(|x| x.2 == Atom::ProcKill(id)) else { continue };
                            let under = if pp.kind == Kind::WinTag { th.tag_bg } else { ground(&th) };
                            chip(window, a, b, px(3.), rgb(th.chip(under, 0.9)));
                        }
                        // a lens that is on: its icon filled and in the full
                        // ink, where off it is in outline and quiet -- by
                        // its shape and its lightness, not by a hue; one
                        // with no filled drawing, or written by its name,
                        // on a chip, as a button held down is. And a tool's
                        // own drawing for it, painted in its cell
                        for &(a, b, atom) in &line.atoms {
                            let Atom::Lens(k) = atom else { continue };
                            let Some(l) = pp.lenses.get(k) else { continue };
                            // (a filled drawing says it itself)
                            if l.on && !l.filled {
                                chip(window, a, b, px(0.), rgb(th.chip(th.tag_bg, 0.82)));
                            }
                            if let Some(mark @ crate::icons::Mark::Given { .. }) = &l.mark {
                                let Some((i, &(ds, _))) = line.subs.iter().enumerate().find(|(_, &(ds, de))| a >= ds && a < de) else { continue };
                                let (x0, x1) = (origin.x + x(a) - x(ds), origin.x + x(b) - x(ds));
                                let side = icon_side(pp.fontspec.size, lh + ext * 2. - px(4.));
                                let c = point((x0 + x1) / 2., ly + lh * i as f32 + lh / 2.);
                                let ink = line.colors.iter().find(|&&(p, q, _)| a >= p && a < q).map(|c| c.2).unwrap_or_else(|| rgb(th.text_dim));
                                crate::icons::paint_mark(window, mark, Bounds::new(point(c.x - side / 2., c.y - side / 2.), size(side, side)), ink, cx);
                            }
                        }
                        // the status on its pill at the right of the first row,
                        // in the accent's tint (the stale gold's, when it wants
                        // the user): how its work stands (the dots, or a dot in
                        // its tone), half a space, its words
                        if let Some(p) = pp.pill.as_ref().filter(|_| line.head > 0) {
                            let x1 = right - px(PILL_RIGHT);
                            let x0 = x1 - p.width;
                            let sy = ly + (lh - tall) / 2.;
                            let r = Bounds::from_corners(point(x0, sy), point(x1, sy + tall));
                            // always a pill, its weight what it says: tinted
                            // for what wants the user; faint for work under
                            // way and for what has been seen
                            let under = th.tag_head().unwrap_or(th.tag_bg);
                            let pale = th.chip(under, 0.9);
                            window.paint_quad(fill(r, rgb(if p.plain { pale } else { mix(p.hue, th.tag_bg, 0.74) })).corner_radii(tall / 2.));
                            // work that says how far along it is: the pill
                            // filled that far, from its left, and ringed in
                            // the fill, so that where it ends is seen too.
                            // (The work itself is the light that crosses its
                            // words, below: the name beside it is still)
                            let filled = p.at.map_or(x0, |at| x0 + p.width * (f32::from(at.min(100)) / 100.));
                            if p.at.is_some() {
                                let hue = rgb(th.pill_fill(under));
                                let part = Bounds::from_corners(r.origin, point(filled, r.bottom()));
                                window.with_content_mask(Some(ContentMask { bounds: part }), |window| {
                                    window.paint_quad(fill(r, hue).corner_radii(tall / 2.));
                                });
                                window.paint_quad(gpui::outline(r, hue, gpui::BorderStyle::Solid).corner_radii(tall / 2.));
                            }
                            if let ViewId::Tag(w) = self.view {
                                pills.borrow_mut().insert(w, r);
                            }
                            let mut x = x0 + px(PILL_PAD);
                            if let Some(tone) = p.dot {
                                // wanting the user: a dot in its tone, in the
                                // icon's room
                                let side = pp.fontspec.size.min(tall - px(2.));
                                let c = point(x + side / 2., ly + lh / 2.);
                                let r = (side * 0.3).max(px(3.));
                                window.paint_quad(fill(Bounds::new(point(c.x - r, c.y - r), size(r * 2., r * 2.)), rgb(tone)).corner_radii(r));
                                x += side + p.gap;
                            } else if let Some(i) = p.icon {
                                let side = pp.fontspec.size.min(tall - px(2.));
                                let c = point(x + side / 2., ly + lh / 2.);
                                crate::icons::paint_at(window, i, c, icon_side(pp.fontspec.size, tall - px(2.)), p.ink, cx);
                                x += side + p.gap;
                            }
                            let _ = p.line.paint(point(x, ly - lift), lh, gpui::TextAlign::Left, None, window, cx);
                            // at work: the band crosses its words, lifting
                            // their ink a slice at a time (`shimmer`)
                            if p.plain && pp.working && !p.lit.is_empty() {
                                crate::shimmer::paint_work(window, cx, point(x, ly - lift), lh, (r.top(), r.size.height), f32::from(p.line.width), &p.lit, &p.lit_in, filled);
                            }
                        }
                        // where a caret before display byte `d` is drawn, on row
                        // `sub`, which starts at `ds`: its middle, its top, and how
                        // tall it is
                        let caret_at = |window: &Window, d: usize, sub: usize, ds: usize| {
                            let stand = line.deco.as_ref().map_or_else(|| Stand::of(window, &pp.fontspec), |d| d.stand);
                            let top = ly + lh * sub as f32;
                            let base = stand.baseline(&line.layout.unwrapped_layout, top, lh, lift);
                            let card = (pp.kind != Kind::Body).then_some((top - ext, top + lh + ext));
                            let (y, tall) = stand.span(base, lh, card, window.scale_factor());
                            // (on a text's first row, kept in sight: over
                            // it is the tag, and it would be cut)
                            let (y, tall) = if card.is_none() && top >= bounds.top() { caret_in_sight(y, tall, bounds.top()) } else { (y, tall) };
                            let before = line.disp.get(..d).and_then(|t| t.chars().next_back()).filter(|_| d > ds);
                            let lean = caret_lean(before, line.disp.get(d..).and_then(|t| t.chars().next()));
                            (point(origin.x + x(d) - x(ds) + lean, y), tall)
                        };
                        // The line's carets, found before its glyphs are drawn:
                        // the glow of one that glows goes under them
                        // (`paint_caret_glow`), and it is drawn over them.
                        // The path's picker's, in what is typed in the head;
                        // and the tick's (below)
                        let picked = line.caret.map(|d| {
                            let sub = line.subs.iter().rposition(|&(ds, _)| ds <= d).unwrap_or(0);
                            let (ds, _) = line.subs[sub];
                            caret_at(window, d, sub, ds)
                        });
                        let header = pp.kind != Kind::Body;
                        let keys = pp.key_caret.is_some();
                        let shows = pp.key_caret.unwrap_or(true);
                        let tick = (q0 == q1 && q0 >= line.start && q0 <= line.end && line.draws(q0) && !(header && q0 == 0 && !keys) && shows).then(|| {
                            let d = line.to_disp(q0);
                            let mut sub = line.subs.len() - 1;
                            for (i, &(ds, de)) in line.subs.iter().enumerate() {
                                if d >= ds && d < de {
                                    sub = i;
                                    break;
                                }
                            }
                            let (ds, _) = line.subs[sub];
                            let (mut at, tall) = caret_at(window, d, sub, ds);
                            if keys {
                                // gliding there, with Smooth Cursor on
                                let frame = caret_frame(bounds, pp.shown.0 as u64, origin.y - bounds.top());
                                at = glide_caret(&self.acme, CaretKey::View(self.view), frame, at, window, cx);
                            }
                            (at, tall)
                        });
                        for (at, tall) in picked.into_iter().chain(tick.filter(|_| keys && !pp.fenced)) {
                            paint_caret_glow(window, at, tall);
                        }
                        // (a calm tag: what it is called, and no more)
                        // (and a text of no name: how it starts, and none
                        // of its head)
                        let alias = aliased(&pp, line);
                        let upto = if alias.is_some() { 0 } else if pp.calm { kept(&line.atoms, line.head) } else { usize::MAX };
                        paint_glyphs(window, &line.layout.unwrapped_layout, &line.subs, point(origin.x, ly), lh, &line.colors, lift, upto, name_glow(line).filter(|_| pp.keyed));
                        if let Some(alias) = alias {
                            // from where the head starts to the status's
                            // pill, or the row's right
                            let x0 = origin.x + x(line.atoms.iter().map(|a| a.0).min().unwrap_or(0)) - x(line.subs[0].0);
                            let x1 = right - px(PILL_RIGHT) - pp.pill.as_ref().map_or(px(0.), |p| p.width + px(PILL_GAP));
                            paint_alias(window, alias, &pp.fontspec, point(x0, ly - lift), lh, x1 - x0, cx);
                        }
                        if let Some(d) = &line.deco {
                            paint_deco_over(window, d, line, origin);
                        }
                        // a Look's argument that found nothing: struck through
                        if let Some((a, b)) = pp.strike {
                            let (lo, hi) = (a.max(line.start), b.min(line.end));
                            if lo < hi {
                                let (dlo, dhi) = (line.to_disp(lo), line.to_disp(hi));
                                for (i, &(ds, de)) in line.subs.iter().enumerate() {
                                    let (s, e) = (dlo.max(ds), dhi.min(de));
                                    if s < e {
                                        let cy = ly + lh * i as f32 + lh / 2.;
                                        let r = Bounds::from_corners(point(origin.x + x(s) - x(ds), cy - px(0.6)), point(origin.x + x(e) - x(ds), cy + px(0.6)));
                                        window.paint_quad(fill(r, rgb(crate::theme::theme().text)));
                                    }
                                }
                            }
                        }
                        // apex's verbs, drawn as their icons on their em spaces, in
                        // the ink the word would have (faint, swept, hinted)
                        let here = icon_index(HERE);
                        for &(d, i) in &line.icons {
                            // (not a verb's, in a tag the user is not in)
                            if d >= upto {
                                continue;
                            }
                            let sub = line.subs.iter().position(|&(ds, de)| d >= ds && d < de).unwrap_or(0);
                            let (ds, _) = line.subs[sub];
                            let (x0, x1) = (origin.x + x(d) - x(ds), origin.x + x(d + ICON_CELL.len_utf8()) - x(ds));
                            let side = icon_side(pp.fontspec.size, lh + ext * 2. - px(4.));
                            let c = point((x0 + x1) / 2., ly + lh * sub as f32 + lh / 2.);
                            let ink = line.colors.iter().find(|&&(a, b, _)| d >= a && d < b).map(|c| c.2).unwrap_or_else(|| rgb(crate::theme::theme().text_dim));
                            if i == here {
                                // the session's directory's mark: at the
                                // left of its cell, its middle the middle
                                // of the capitals beside it -- not of the
                                // line, which is lower: half a capital over
                                // the baseline (`paint_glyphs`' baseline)
                                let lay = &line.layout.unwrapped_layout;
                                let baseline = ly + lh * sub as f32 + (lh - lay.ascent - lay.descent) / 2. + lay.ascent - lift;
                                let middle = baseline - cap_height(window, &pp.fontspec) / 2.;
                                crate::icons::paint(window, i, here_box(x0, middle, pp.fontspec.size), ink, cx);
                                continue;
                            }
                            crate::icons::paint_at(window, i, c, side, ink, cx);
                        }
                        // the path's picker's caret, in what is typed in the head
                        if let Some((at, tall)) = picked {
                            paint_caret(window, at, tall, true, false);
                        }
                        // the divider before the user's words, a hairline as tall
                        // as the ink
                        // (a window's tag with two grounds has no need of
                        // it: where the one ends is the line)
                        if let Some(d) = line.bar.filter(|_| !pp.calm && (pp.kind != Kind::WinTag || crate::theme::theme().tag_head().is_none())) {
                            let sub = line.subs.iter().position(|&(ds, de)| d >= ds && d < de).unwrap_or(0);
                            let (ds, _) = line.subs[sub];
                            let mid = origin.x + (x(d) + x(d + 1)) / 2. - x(ds);
                            let tall = ink(window, &pp.fontspec).1;
                            let sy = ly + lh * sub as f32 + (lh - tall) / 2.;
                            let th = crate::theme::theme();
                            window.paint_quad(fill(Bounds::new(point(mid - px(0.5), sy), size(px(1.), tall)), rgb(th.body_border)));
                        }

                        // the tick, as a Mac text view's caret: a plain line in the
                        // middle of its gap (`caret_at`). A header's is left out where
                        // it only sits at its start, as every
                        // one's does until it is typed in or clicked in
                        // The keys' view has the blue one, a little wider, which
                        // blinks as iOS's does -- and which, being the one, says
                        // where typing goes; a header's shows even at its start
                        // then, since that is where a key would land
                        // (fenced, another client leads, and nothing typed
                        // takes: hollow, `standing`)
                        if let Some((at, tall)) = tick {
                            paint_caret(window, at, tall, keys, pp.fenced);
                        }
                    }
                    if let Some(t) = pp.copied.map(|c| c.2).or(pp.head_copied) {
                        crate::shimmer::paint(window, &copied_rows, t);
                    }
                    if let Some(t) = pp.bar_copied {
                        crate::shimmer::paint(window, &[bounds], t);
                    }
                    // the copy handle of the code block the pointer is on, over
                    // the block's first line -- the block under it as the
                    // lines are now, which a scroll may have moved since the
                    // pointer did. Drawn again when it has said it copied
                    // for long enough, and not otherwise
                    if let Some((code, on)) = pp.handle.and_then(|(pos, _)| code_under(&pp.lines, origin, pos)) {
                        if let Some(line) = pp.lines.iter().find(|l| l.deco.as_ref().is_some_and(|d| d.code == Some((code, true)))) {
                            let says = pp.handle.and_then(|h| h.1).filter(|c| c.0 == code).map(|c| c.1);
                            paint_handle(window, line, origin, on, says.is_some(), cx);
                            if let Some(until) = says {
                                draw_again_at(window, until);
                            }
                        }
                    }
                    // a document's foot: how the work behind it stands, after
                    // its last line (and so only when that is laid out)
                    if let (Some(f), true, Some(last)) = (&pp.foot, pp.rows_end, pp.lines.last()) {
                        paint_foot(window, f, point(origin.x, origin.y + last.y + last.height()), cx);
                    }
                });

                // a line that does not wrap, more of it than shows: faded out
                // where it goes on, into the ground it is drawn on
                if pp.overflow.0 || pp.overflow.1 {
                    let under: gpui::Hsla = rgb(ground(&crate::theme::theme())).into();
                    let clear = under.opacity(0.);
                    let w = px(FADE);
                    if pp.overflow.0 {
                        let r = Bounds::new(point(bounds.left() + margin, bounds.top()), size(w, bounds.size.height));
                        window.paint_quad(fill(r, gpui::linear_gradient(90., gpui::linear_color_stop(under, 0.), gpui::linear_color_stop(clear, 1.))));
                    }
                    if pp.overflow.1 {
                        let r = Bounds::new(point(bounds.right() - w, bounds.top()), size(w, bounds.size.height));
                        window.paint_quad(fill(r, gpui::linear_gradient(90., gpui::linear_color_stop(clear, 0.), gpui::linear_color_stop(under, 1.))));
                    }
                }

                let layout = TextLayout {
                    bounds,
                    text_origin: origin,
                    line_height: lh,
                    lines: pp.lines,
                    rows: pp.rows,
                    rows_end: pp.rows_end,
                    text_len: pp.text_len,
                    total_lines: pp.total_lines,
                    first_line: pp.first_line,
                    scrollbar,
                    layout_box,
                    padded: pp.kind != Kind::Body,
                    doc: pp.doc,
                    row_px: pp.row_px,
                    top_row: pp.top_row,
                    foot: pp.foot_room,
                    span: pp.span,
                };
                let view = self.view;
                // (the outline's marks beside their lines are placed by the
                // lines as they are laid out now, not as they were a
                // frame ago: made again once the layout is kept)
                let beside = view.face().filter(|_| view.is_body());
                let high = f32::from(bounds.size.height);
                let (dropped, stops) = self.acme.update(cx, |acme, _| {
                    acme.layouts.insert(view, layout);
                    let stops = beside.and_then(|at| acme.lane_marks(at, high));
                    (acme.pictures.take_dropped(), stops)
                });
                // a body's scrollbar
                if let Some((s0, s1, used)) = overlay {
                    crate::lane::paint_lane(window, bounds, crate::lane::Lane { ground: crate::theme::theme().body_bg, s0, s1, used, aimed: pp.lane, ticks: &pp.ticks, here: pp.here, marks: stops.as_deref(), chosen: pp.chosen });
                }
                // images no longer kept: their textures go too
                for image in dropped {
                    cx.drop_image(image, Some(window));
                }
            });
        })
    }
}

#[cfg(test)]
mod doc_tests {
    use super::*;

    /// A line of a document `rows` rows of `lh`, with nothing shaped.
    fn line(start: usize, rows: usize, lh: f32, above: f32, below: f32) -> LineInfo {
        let mut l = LineInfo::gone(start, start + rows * 10, true, px(0.));
        (l.gone, l.lh, l.above, l.below) = (false, px(lh), px(above), px(below));
        l.map = (start..=start + rows * 10).collect();
        l.disp = "x".repeat(rows * 10).into();
        l.subs = (0..rows).map(|r| (r * 10, r * 10 + 10)).collect();
        l
    }

    #[test]
    fn running_text_wraps_at_the_measure_in_a_wide_room_and_code_and_tables_have_the_room() {
        let src = "# Head\n\nA paragraph of words.\n\n- an item\n\n> a quote\n\n```\ncode\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n---\n\n:::prompt\nasked\n:::\n:::fold more\nfolded\n:::\n";
        let d = crate::doc::Doc::parse(src);
        let line = |word: &str| &d.lines[src[..src.find(word).unwrap()].matches('\n').count()];
        let most = crate::doc::MEASURE * 13.;
        // a wide room: running text no wider than the measure
        for word in ["# Head", "A paragraph", "- an item", "> a quote", "folded"] {
            assert_eq!(measured(line(word), 1600., 13., crate::doc::MEASURE), most, "{word}");
        }
        // a page's measure is wider, and one made Wide has the room
        assert_eq!(measured(line("A paragraph"), 1600., 13., crate::doc::MEASURE_PAGE), crate::doc::MEASURE_PAGE * 13.);
        assert_eq!(measured(line("A paragraph"), 1600., 13., f32::INFINITY), 1600.);
        // what is not running text has the room
        for word in ["code", "| a | b |", "| 1 | 2 |", "---\n\n:::", "asked", ":::fold more"] {
            assert_eq!(measured(line(word), 1600., 13., crate::doc::MEASURE), 1600., "{word}");
        }
        // a narrow room: every line as it was
        for l in &d.lines {
            assert_eq!(measured(l, 300., 13., crate::doc::MEASURE), 300.);
        }
    }

    #[test]
    fn a_lines_rows_are_as_high_as_it_is_and_one_not_drawn_has_none() {
        let l = line(100, 3, 20., 6., 4.);
        assert_eq!(l.height(), px(64.), "its rows and the room under them");
        assert_eq!(rows_of(&l), vec![(100, 26.), (110, 20.), (120, 24.)]);
        assert_eq!(rows_of(&line(0, 1, 9., 0., 0.)), vec![(0, 9.)]);
        let gone = LineInfo::gone(7, 20, true, px(5.));
        assert_eq!(gone.height(), px(0.));
        assert!(rows_of(&gone).is_empty());
        assert_eq!((gone.row_of(12), gone.to_disp(15), gone.to_src(0)), (0, 0, 7));
    }

    /// A line of code block `code` on a wash from 10 to `x1`, the
    /// block's first (with its room over it) or not.
    fn code_line(start: usize, y: f32, code: u32, first: bool, x1: f32) -> LineInfo {
        let up = if first { CODE_PAD_V } else { 0. };
        let mut l = line(start, 1, 18., up, 0.);
        l.y = px(y + up);
        let wash = Wash { x0: px(10.), x1: px(x1), up: px(up), down: px(0.), top: first, bottom: false, radius: 6. };
        l.deco = Some(Box::new(Deco { lift: px(0.), stand: Stand::default(), wash: Some(wash), chips: Vec::new(), strikes: Vec::new(), bars: Vec::new(), mark: None, rule: None, entry: false, figure: None, code: Some((code, first)), lang: None, tint: None, diff: None, cells: Vec::new() }));
        l
    }

    /// A paragraph's line, then a code block of two lines, then another
    /// block's first line: a document scrolled to where its text starts
    /// at (100, 50).
    fn with_code() -> TextLayout {
        let lines = vec![line(0, 1, 20., 0., 0.), code_line(20, 20., 0, true, 210.), code_line(40, 42., 0, false, 210.), code_line(60, 60., 1, true, 150.)];
        TextLayout { bounds: Bounds::new(point(px(90.), px(50.)), size(px(400.), px(300.))), text_origin: point(px(100.), px(50.)), line_height: px(20.), lines, rows: vec![0, 20, 40, 60], rows_end: true, text_len: 71, total_lines: 4, first_line: 0, scrollbar: None, layout_box: None, padded: false, doc: true, row_px: vec![20., 22., 18., 22.], top_row: 0, foot: px(0.), span: None }
    }

    #[test]
    fn a_code_blocks_handle_is_a_box_inside_its_washs_top_right_and_its_first_lines_alone() {
        let l = with_code();
        // the wash's top is the room over the first line; its right, x1
        let b = handle_box(&l.lines[1], l.text_origin).unwrap();
        assert_eq!((b.right(), b.top()), (px(100. + 210. - HANDLE_IN), px(50. + 20. + HANDLE_IN)));
        assert_eq!(b.size, size(px(HANDLE), px(HANDLE)));
        assert!(handle_box(&l.lines[0], l.text_origin).is_none(), "a paragraph has none");
        assert!(handle_box(&l.lines[2], l.text_origin).is_none(), "nor a block's second line");
        // it goes with its block: the text scrolled, it is as far up
        let up = handle_box(&l.lines[1], point(px(100.), px(20.))).unwrap();
        assert_eq!((up.left(), up.top()), (b.left(), b.top() - px(30.)));
    }

    #[test]
    fn the_pointer_is_on_a_block_anywhere_on_its_wash_and_on_its_handle_only_in_its_box() {
        let l = with_code();
        let at = |x: f32, y: f32| l.code_at(point(px(100. + x), px(50. + y)));
        assert_eq!(at(20., 10.), None, "on the paragraph");
        assert_eq!(at(20., 30.), Some((0, false)));
        assert_eq!(at(20., 21.), Some((0, false)), "in the room over its first line");
        assert_eq!(at(20., 50.), Some((0, false)), "on its second line");
        assert_eq!(at(215., 30.), None, "past its wash's right");
        assert_eq!(at(5., 30.), None, "and before its left");
        // its handle: the box, and no more of the line
        assert_eq!(at(210. - HANDLE_IN - 1., 20. + HANDLE_IN + 1.), Some((0, true)));
        assert_eq!(at(210. - HANDLE_IN - HANDLE - 2., 30.), Some((0, false)));
        // the block after it is another, with a handle of its own
        assert_eq!(at(20., 70.), Some((1, false)));
        assert_eq!(at(150. - HANDLE_IN - 1., 62. + HANDLE_IN + 1.), Some((1, true)));
        assert_eq!(at(200., 70.), None, "under the first block's handle, past the second's wash");
        // off the body, nothing; and a text that is no document has none
        assert_eq!(l.code_at(point(px(50.), px(80.))), None);
        let mut plain = with_code();
        plain.doc = false;
        assert_eq!(plain.code_at(point(px(120.), px(80.))), None);
    }

    #[test]
    fn a_handle_is_no_line_and_changes_no_lines_height_and_no_click() {
        let (with, mut without) = (with_code(), with_code());
        for l in &mut without.lines {
            if let Some(d) = l.deco.as_mut() {
                d.code = None;
            }
        }
        assert_eq!(with.lines.len(), 4, "a line a source line, and none the handle's");
        assert_eq!(with.lines.iter().map(|l| (l.y, l.height())).collect::<Vec<_>>(), without.lines.iter().map(|l| (l.y, l.height())).collect::<Vec<_>>());
        assert_eq!(without.code_at(point(px(120.), px(80.))), None);
        // a click anywhere, the handle's box among it, is on the rune it
        // was on: the handle has none of its own
        for (x, y) in [(120., 80.), (100. + 210. - HANDLE_IN - 1., 50. + 20. + HANDLE_IN + 1.), (120., 95.), (120., 115.)] {
            let p = point(px(x), px(y));
            assert_eq!(with.offset_at(p), without.offset_at(p));
            assert!(with.lines.iter().any(|l| l.start <= with.offset_at(p) && with.offset_at(p) <= l.end));
        }
    }

    #[test]
    fn the_handles_icons_are_of_the_set() {
        assert_eq!(crate::icons::ICONS[icon_index("Snarf")].name, "Snarf");
        assert_eq!(crate::icons::ICONS[icon_index(COPIED)].name, COPIED);
        // (the handle's icon is the 16 drawing, in a box of 16 inside it)
        assert!(HANDLE >= 16. && crate::icons::drawing(icon_index(COPIED), 16.).key.ends_with("-16.svg"));
    }

    #[test]
    fn a_page_of_a_document_is_the_rows_that_fit_whatever_their_heights() {
        let mut l = TextLayout { bounds: Bounds::new(point(px(0.), px(0.)), size(px(200.), px(100.))), text_origin: point(px(0.), px(0.)), line_height: px(17.), lines: Vec::new(), rows: vec![0, 10, 20, 30, 40, 50], rows_end: true, text_len: 60, total_lines: 6, first_line: 0, scrollbar: None, layout_box: None, padded: false, doc: true, row_px: vec![30., 30., 40., 10., 50., 20.], top_row: 1, foot: px(0.), span: None };
        // from the top row: 30, 40 and 10 fit in 100, the 50 after does not
        assert_eq!(l.lines_that_fit(), 3);
        l.row_px = vec![30., 300.];
        assert_eq!(l.lines_that_fit(), 1, "never none");
        l.doc = false;
        assert_eq!(l.lines_that_fit(), 5, "a text's: by its line's height");
    }

    #[test]
    fn a_click_is_on_no_line_that_is_not_drawn_and_one_there_is_drawn_where_the_next_is() {
        // a line, a fence not drawn, a line: nothing shaped, so every
        // point of a line is its start
        let (a, mut b) = (line(0, 1, 20., 0., 0.), line(40, 1, 20., 0., 0.));
        b.y = px(20.);
        b.indent = px(30.);
        let fence = LineInfo::gone(11, 39, true, px(20.));
        let l = TextLayout { bounds: Bounds::new(point(px(0.), px(0.)), size(px(200.), px(100.))), text_origin: point(px(0.), px(0.)), line_height: px(20.), lines: vec![a, fence, b], rows: vec![0, 40], rows_end: true, text_len: 51, total_lines: 3, first_line: 0, scrollbar: None, layout_box: None, padded: false, doc: true, row_px: vec![20., 20.], top_row: 0, foot: px(0.), span: None };
        assert_eq!(l.offset_at(point(px(5.), px(10.))), 0);
        assert_eq!(l.offset_at(point(px(5.), px(25.))), 40, "under the first line: the next drawn, not the fence");
        // under everything: after the last rune drawn
        assert_eq!(l.offset_at(point(px(5.), px(90.))), 50);
        // a rune of the fence is drawn where the next line starts, at its indent
        assert_eq!(l.point_of(20), Some(point(px(30.), px(20.))));
    }

    #[test]
    fn an_offset_in_a_line_flowed_into_another_is_on_that_ones_rows() {
        // a paragraph broken over two source lines, 0..14 and 15..30,
        // drawn as one line of three rows; then a line of its own
        let src = format!("{}\n{}\n\nz", "a".repeat(14), "b".repeat(15));
        let d = crate::doc::Doc::parse(&src);
        let text = Text::new(&src);
        let (mut para, cont, mut next) = (line(0, 3, 20., 0., 0.), LineInfo::gone(15, 30, true, px(60.)), line(32, 1, 20., 0., 0.));
        para.end = d.lines[d.lines[0].last].end;
        next.y = px(70.);
        assert_eq!((para.end, d.owner(1)), (30, 0));
        // an origin in the continuation: laid out from its owner, at the
        // row the origin is on -- and every row of it a place to scroll to
        let top = 22;
        let first = d.owner(text.line_of(top));
        assert_eq!((first, para.row_of(top)), (0, 2));
        assert_eq!(para.row_starts(), vec![0, 10, 20]);
        assert_eq!(rows_of(&para).len() + rows_of(&cont).len(), 3);
        let l = TextLayout { bounds: Bounds::new(point(px(0.), px(0.)), size(px(200.), px(100.))), text_origin: point(px(0.), px(0.)), line_height: px(20.), lines: vec![para, cont, next], rows: vec![0, 10, 20, 32], rows_end: true, text_len: 33, total_lines: 4, first_line: 0, scrollbar: None, layout_box: None, padded: false, doc: true, row_px: vec![20.; 4], top_row: 0, foot: px(0.), span: None };
        // the line an offset is on is the first it is in: the owner, not
        // the continuation after it (which is nowhere)
        let on = |off: usize| l.lines.iter().position(|x| x.start <= off && off <= x.end);
        assert_eq!((on(5), on(22), on(30), on(32)), (Some(0), Some(0), Some(0), Some(2)));
        // (`point_of` finds its line so; where in it needs glyphs, which
        // nothing here has shaped)
        // a point under the paragraph's rows is the next line's, never
        // the continuation's
        assert_eq!(l.offset_at(point(px(5.), px(75.))), 32);
        assert_eq!(l.row_from(22, -1), 10);
        assert_eq!(l.row_from(22, 1), 32);
    }

    /// A line shaped as if every byte of `text` were a glyph ten wide.
    fn tens(text: &str) -> WrappedLine {
        let glyphs = (0..text.len()).map(|i| gpui::ShapedGlyph { id: GlyphId(0), position: point(px(10. * i as f32), px(0.)), index: i, is_emoji: false }).collect();
        let lay = LineLayout { font_size: px(10.), width: px(10. * text.len() as f32), ascent: px(8.), descent: px(2.), runs: vec![gpui::ShapedRun { font_id: FontId(0), glyphs }], len: text.len() };
        let mut line = WrappedLine::default();
        let slot: &mut Arc<WrappedLineLayout> = &mut line;
        *slot = Arc::new(WrappedLineLayout { unwrapped_layout: Arc::new(lay), wrap_boundaries: Default::default(), wrap_width: None });
        line
    }

    #[test]
    fn a_cell_set_at_its_columns_right_or_middle_is_clicked_where_it_is_drawn() {
        // a column at the left, one at the right, one in the middle
        let src = "| name | count | mid |\n|:--|--:|:-:|\n| ab | 7 | x |\n";
        let d = crate::doc::Doc::parse(src);
        let dl = &d.lines[2];
        let disp = crate::doc::display(&src[dl.start..dl.end], &d, 2);
        assert_eq!((disp.text.as_str(), &disp.cells[..]), ("ab 7 x", &[(0, 2), (3, 4), (5, 6)][..]));
        // the columns as wide as the head's cells, a gap of 20 between
        let (widths, starts) = ([40., 50., 30.], [0., 60., 130.]);
        let mut shaped = tens(&disp.text);
        let xs = cell_starts(&shaped, &disp.cells, &starts, &widths, &d.tables[0].align);
        assert_eq!(xs, vec![0., 100., 140.], "at the left; its end at the column's; in its middle");
        to_columns(&mut shaped, &disp.cells, &xs);
        let x = |i: usize| f32::from(shaped.unwrapped_layout.x_for_index(i));
        assert_eq!((x(0), x(1), x(3), x(5)), (0., 10., 100., 140.));
        assert_eq!(f32::from(shaped.unwrapped_layout.width), 150., "the row ends where its last cell does");
        // as a line of a document, set in 30 from the text's left at (100, 50)
        let mut li = line(dl.start, 1, 20., 0., 0.);
        (li.end, li.disp, li.map, li.subs, li.layout, li.indent) = (dl.end, disp.text.clone().into(), disp.map.clone(), vec![(0, disp.text.len())], shaped, px(30.));
        let l = TextLayout { bounds: Bounds::new(point(px(90.), px(50.)), size(px(400.), px(300.))), text_origin: point(px(100.), px(50.)), line_height: px(20.), lines: vec![li], rows: vec![dl.start], rows_end: true, text_len: src.len(), total_lines: 1, first_line: 2, scrollbar: None, layout_box: None, padded: false, doc: true, row_px: vec![20.], top_row: 0, foot: px(0.), span: None };
        let rune = |word: &str| src.rfind(word).unwrap();
        let at = |x: f32| l.offset_at(point(px(100. + 30. + x), px(60.)));
        // on the 7, at its column's right: the 7's own rune, before it and after
        assert_eq!((at(101.), at(108.)), (rune("7"), rune("7") + 1));
        // where it would be were it at its column's left, nothing of it
        // is: the room before it is the end of the cell before, or the
        // 7's start, whichever is nearer
        assert_eq!((at(40.), at(90.)), (rune("ab") + 2, rune("7")));
        // the x in the middle of its column, and the first cell where it was
        assert_eq!((at(138.), at(148.), at(2.), at(12.)), (rune("x"), rune("x") + 1, rune("ab"), rune("ab") + 1));
        // and a rune is drawn where a click on it lands
        assert_eq!(l.point_of(rune("7")), Some(point(px(100. + 30. + 100.), px(50.))));
        assert_eq!(l.point_of(rune("x")), Some(point(px(100. + 30. + 140.), px(50.))));
        // swept across the 7: the source's runes, which are what is copied
        assert_eq!(&src[at(101.)..at(108.)], "7");
    }

    /// A diagram's line, `high` in all, with nothing laid out in it.
    fn figure(start: usize, end: usize, high: f32) -> LineInfo {
        let faces = apex_mermaid::draw::Faces { text: font("a"), mono: font("a") };
        let fig = Figure::Scene { scene: Default::default(), scale: 1., faces };
        LineInfo::figure(start, end, true, px(24.), high, Deco { lift: px(0.), stand: Stand::default(), wash: None, chips: Vec::new(), strikes: Vec::new(), bars: Vec::new(), mark: None, rule: None, entry: false, figure: Some(fig), code: None, lang: None, tint: None, diff: None, cells: Vec::new() })
    }

    #[test]
    fn a_diagram_is_a_line_with_no_glyphs_whose_rows_are_bands_of_it() {
        // "```mermaid" at 100: 300 high, three bands of 100
        let l = figure(100, 110, 300.);
        assert!(l.is_figure() && !l.gone);
        assert_eq!((l.lh, l.subs.len(), l.height()), (px(100.), 3, px(300. + CODE_PAD_V)));
        assert_eq!(l.row_starts(), vec![100, 101, 102]);
        assert_eq!(rows_of(&l), vec![(100, 100. + CODE_PAD_V), (101, 100.), (102, 100. + CODE_PAD_V)]);
        // every rune of its line is on a row: the rest of them the last
        assert_eq!((l.row_of(100), l.row_of(101), l.row_of(102), l.row_of(103), l.row_of(110)), (0, 1, 2, 2, 2));
        assert_eq!(l.to_src(l.disp.len()), 102);
        // a small one is one row; one taller than its line has runes for
        // has rows as many as that, each taller
        assert_eq!(rows_of(&figure(0, 10, 80.)), vec![(0, 80. + CODE_PAD_V * 2.)]);
        let tall = figure(0, 10, 6000.);
        assert_eq!((tall.subs.len(), tall.lh), (10, px(600.)));
        // and one nothing was laid out for: a line of no height but its air
        let none = figure(0, 10, 0.);
        assert_eq!((none.subs.len(), none.lh, none.height()), (1, px(0.), px(CODE_PAD_V)));
    }

    #[test]
    fn a_click_on_a_diagram_is_at_the_band_under_it_and_a_rune_of_it_is_drawn_at_its_band() {
        // a line, a diagram 300 high (its other lines not drawn), a line
        let (a, mut fig, mut b) = (line(0, 1, 20., 0., 0.), figure(11, 21, 300.), line(40, 1, 20., 0., 0.));
        fig.y = px(20. + CODE_PAD_V);
        b.y = fig.y + fig.height();
        let (body, fence) = (LineInfo::gone(22, 35, true, b.y), LineInfo::gone(36, 39, true, b.y));
        let below = b.y;
        let l = TextLayout { bounds: Bounds::new(point(px(0.), px(0.)), size(px(400.), px(400.))), text_origin: point(px(0.), px(0.)), line_height: px(20.), lines: vec![a, fig, body, fence, b], rows: vec![0, 11, 12, 13, 40], rows_end: true, text_len: 51, total_lines: 5, first_line: 0, scrollbar: None, layout_box: None, padded: false, doc: true, row_px: vec![20., 104., 100., 104., 20.], top_row: 0, foot: px(0.), span: None };
        // wherever across it, and in the air over it: its band's rune
        assert_eq!(l.offset_at(point(px(5.), px(22.))), 11);
        assert_eq!(l.offset_at(point(px(300.), px(60.))), 11);
        assert_eq!(l.offset_at(point(px(30.), px(130.))), 12);
        assert_eq!(l.offset_at(point(px(30.), px(300.))), 13);
        assert_eq!(l.offset_at(point(px(30.), below - px(1.))), 13, "the air under it");
        assert_eq!(l.offset_at(point(px(30.), below + px(5.))), 40);
        // where a band's rune is: its left, its top
        assert_eq!(l.point_of(11), Some(point(px(24.), px(24.))));
        assert_eq!(l.point_of(12), Some(point(px(24.), px(124.))));
        assert_eq!(l.point_of(18), Some(point(px(24.), px(224.))), "a rune past its rows: the last");
        // a rune of its source, which is not drawn: where the next line is
        assert_eq!(l.point_of(30), Some(point(px(0.), below)));
        // a scroll steps through it band by band
        assert_eq!((l.row_from(0, 1), l.row_from(11, 1), l.row_from(13, 1), l.row_from(40, -1), l.row_from(12, -1)), (11, 12, 40, 13, 11));
        // and a page of it is the bands that fit
        let mut l = l;
        (l.top_row, l.bounds.size.height) = (1, px(250.));
        assert_eq!(l.lines_that_fit(), 2);
    }

    #[test]
    fn a_diagrams_colours_are_the_documents_own_and_its_lines_are_seen_on_the_paper() {
        use apex_mermaid::Role;
        // the contrast of two colours, as WCAG reckons it
        let lum = |c: u32| {
            let ch = |s: u32| {
                let v = ((c >> s) & 0xff) as f32 / 255.;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0)
        };
        let ratio = |a: u32, b: u32| {
            let (a, b) = (lum(a), lum(b));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };
        let th = crate::theme::theme();
        let wash = doc_wash_hue();
        let hue = |r| figure_hue(r, &th, wash);
        assert_eq!((hue(Role::Ink), hue(Role::Dim), hue(Role::Accent), hue(Role::Paper), hue(Role::Node)), (th.text, th.text_dim, th.accent, th.body_bg, wash));
        assert!(ratio(hue(Role::Line), th.body_bg) >= 3., "a line is seen on the paper");
        // every fill is read on: the ink on a node, a group and a note
        for fill in [Role::Node, Role::Group, Role::Note] {
            assert!(ratio(hue(Role::Ink), hue(fill)) >= 4.5, "{fill:?}");
        }
        // lines are the ink's own, as Pele's are, and a border is seen on
        // the paper but is quieter than a line
        assert_eq!(hue(Role::Line), th.text);
        assert!(ratio(hue(Role::Border), th.body_bg) >= 2.5 && ratio(hue(Role::Border), th.body_bg) < ratio(hue(Role::Line), th.body_bg), "a border is seen, and is not a line");
        // a note's wash is a step from a node's toward the ink, a group's
        // that let half through to the paper: each its own
        assert!(hue(Role::Note) != hue(Role::Node) && hue(Role::Note) != hue(Role::Paper));
        assert!(hue(Role::Group) != hue(Role::Note) && hue(Role::Group) != hue(Role::Paper));
    }

    #[test]
    fn the_foot_says_work_going_on_and_what_blocks_and_nothing_of_idle_or_done() {
        use apex_core::state::WindowStatus;
        use apex_core::status::State;
        let st = |state, msg: Option<&str>, progress| WindowStatus { state, kind: None, progress, msg: msg.map(str::to_string), by: apex_core::SERVER, since: 0 };
        assert_eq!(Foot::of(&st(State::Idle, Some("make not running"), None)), None);
        assert_eq!(Foot::of(&st(State::Done, Some("ok"), None)), None);
        let w = Foot::of(&st(State::Working, Some("Reading"), Some(40))).unwrap();
        assert_eq!((w.text.as_str(), w.progress), ("Reading", Some(40)));
        assert!(!Foot::of(&st(State::Working, None, None)).unwrap().text.is_empty());
        let b = Foot::of(&st(State::Blocked, Some("May I run make?"), Some(3))).unwrap();
        assert_eq!((b.state, b.text.as_str(), b.progress), (State::Blocked, "May I run make?", None));
    }
}

#[cfg(test)]
mod row_tests {
    use super::TextLayout;
    use gpui::{point, px, Bounds};

    fn laid(rows: Vec<usize>) -> TextLayout {
        TextLayout {
            bounds: Bounds::default(),
            text_origin: point(px(0.), px(0.)),
            line_height: px(16.),
            lines: Vec::new(),
            rows,
            rows_end: true,
            text_len: 1000,
            total_lines: 1,
            first_line: 0,
            scrollbar: None,
            layout_box: None,
            padded: false,
            doc: false,
            row_px: Vec::new(),
            top_row: 0,
            foot: px(0.),
            span: None,
        }
    }

    #[test]
    fn scrolling_steps_across_rows_from_wherever_the_origin_is() {
        // one line wrapped every 80 runes
        let l = laid((0..10).map(|r| r * 80).collect());
        assert_eq!(l.row_from(0, 3), 240, "three rows into the line");
        assert_eq!(l.row_from(250, -1), 160, "from a row's middle, a row back");
        assert_eq!(l.row_from(250, 0), 250, "no scroll, no move");
        assert_eq!(l.row_from(160, 100), 720, "the last row can come to the top");
        assert_eq!(l.row_from(160, -100), 0);
    }
}

#[cfg(test)]
mod dot_tests {
    use super::dot;

    #[test]
    fn a_handle_is_a_circle_with_its_marks() {
        let th = crate::theme::theme();
        // clean: a hollow circle; dirty and stale: filled
        let clean = dot(&th, false, false, false, None);
        assert_eq!((clean.fill, clean.ring, clean.spin, clean.note), (None, Some(th.text_dim), None, None));
        let dirty = dot(&th, false, true, false, None);
        assert_eq!((dirty.fill, dirty.ring), (Some(th.dirty), None));
        assert_eq!(dot(&th, true, true, false, None).fill, Some(th.stale));
        // where it stands alone it carries the work too, with its fill
        let all = dot(&th, false, true, true, Some(0.));
        assert!(all.fill.is_some() && all.spin.is_some() && all.note.is_some(), "{all:?}");
        // how far along: only of work going on
        assert_eq!(dot(&th, false, false, true, None).at(Some(50)).at, Some(50));
        assert_eq!(dot(&th, false, false, false, None).at(Some(50)).at, None);
    }
}

#[cfg(test)]
mod ligature_tests {
    use super::font_for;

    #[test]
    fn text_fonts_join_no_letters_into_one_glyph() {
        // with liga, clig and calt off CoreText gives each of ff, fi, fl,
        // ffi and ffl a glyph a letter in Lucida Grande (and Menlo), so a
        // click or the cursor can land between any two of them. An Apex
        // face's calt is on: it puts one glyph where one was (a colon
        // between figures, raised), and joins nothing
        for mono in [false, true] {
            let f = font_for(mono).font;
            let off: Vec<(String, u32)> = f.features.tag_value_list().to_vec();
            let ours = f.family.starts_with("Apex ");
            for tag in ["liga", "clig", "calt"] {
                let want = (tag == "calt" && ours) as u32;
                assert!(off.contains(&(tag.to_string(), want)), "{tag} {want} in {} ({off:?})", f.family);
                assert_eq!(off.iter().filter(|(t, _)| t == tag).count(), 1, "{tag} said once in {}", f.family);
            }
        }
    }
}

#[cfg(test)]
mod head_tests {
    use super::{icon_index, Atom, Head, HERE, ICON_CELL};

    /// The head's parts, less the chevrons between them.
    fn said(h: &Head) -> Vec<(&str, Atom)> {
        h.atoms.iter().filter(|x| x.2 != Atom::Sep).map(|&(a, b, x)| (&h.text[a..b], x)).collect()
    }

    /// The head's text, a chevron's cell written `›`.
    fn drawn(h: &Head) -> String {
        let mut t = h.text.clone();
        for &(a, b, _) in h.atoms.iter().filter(|x| x.2 == Atom::Sep) {
            t.replace_range(a..b, ">");
        }
        t
    }

    #[test]
    fn a_label_is_parted_from_what_follows_it_and_a_status_is_never_in_the_head() {
        let c = ICON_CELL;
        // called › where, and then the verbs with nothing before them
        let h = Head::build("/a/notes.md", Some("mine"), &["Del"], true, true);
        assert_eq!(drawn(&h), format!("mine > /a/notes.md {c} | "));
        // no label: nothing to part
        assert_eq!(drawn(&Head::build("/a/notes.md", None, &["Del"], true, true)), format!("/a/notes.md {c} | "));
        // a label and no path: nothing after it to part it from ...
        assert_eq!(drawn(&Head::build("", Some("mine"), &["Del"], true, false)), format!("mine {c} | "));
        // ... and a lens is beside it
        assert_eq!(drawn(&Head::build("", Some("mine"), &["Del"], true, false).with_lenses(&[super::LensChip { name: "conversation".into(), mark: None, filled: false, on: true, toggles: true }])), format!("mine conversation {c} | "));
        // whatever a status says -- wanting the user or at work -- it
        // is kept for its pill at the right, the head as without it
        for look in [crate::activity::Look::Failed { read: false }, crate::activity::Look::Working(None)] {
            let chip = super::StatusChip::of("Said".into(), Some(look));
            let s = Head::build_in("/a/notes.md", Some("mine"), Some(chip.clone()), &["Del"], true, true, "");
            assert_eq!((s.text == h.text, s.status.as_ref()), (true, Some(&chip)));
        }
        // shortened, the › goes with its label
        let h = Head::build("/a/b/notes.md", Some("mine"), &["Del"], true, true);
        assert_eq!(drawn(&h.elided(2)), format!("mine > ⋯/b/notes.md {c} | "));
    }

    #[test]
    fn a_calm_tag_is_drawn_as_far_as_what_it_is_called_and_its_lenses() {
        let upto = |h: &Head| h.text[..super::kept(&h.atoms, h.text.len())].to_string();
        // its path, and none of its verbs, its words or what follows
        let h = Head::build("/a/b/notes.md", None, &["Del", "Put"], true, true).with_words(&["apex".to_string()]);
        assert_eq!(upto(&h), "/a/b/notes.md");
        // its label and where it is; a lens after them is kept, on or off
        let lens = super::LensChip { name: "preview".into(), mark: None, filled: false, on: true, toggles: true };
        let h = Head::build("/a/b/notes.md", Some("mine"), &["Del"], true, true);
        // (the › between them is drawn in a cell the text has a bar in)
        assert_eq!(upto(&h), "mine | /a/b/notes.md");
        // (beside the label, where there is one: before the path)
        assert_eq!(upto(&h.clone().with_lenses(std::slice::from_ref(&lens))), "mine preview | /a/b/notes.md");
        assert_eq!(upto(&Head::build("/a/b/notes.md", None, &["Del"], true, true).with_lenses(&[lens])), "/a/b/notes.md preview");
        // a path being picked: what is typed of it
        assert_eq!(upto(&Head::picking("/a/", "no", 2, true, None, &["Del"])), "/a/no");
        // a line of the tag that has no head (its text gone on to another
        // line): none of it
        assert_eq!(super::kept(&h.atoms, 0), 0);
    }

    #[test]
    fn a_head_is_the_label_then_the_path_as_it_is_written_and_the_verbs() {
        // the label first, then the path in its parts, in order; no
        // chip under anything. With a label, all of the path is quiet
        let h = Head::build("/a/b/notes.md", Some("mine"), &["Del", "Nothing", "Put"], true, true);
        assert_eq!(drawn(&h), format!("mine > /a/b/notes.md {ICON_CELL} {ICON_CELL} | "));
        assert_eq!(said(&h), vec![("mine", Atom::Label), ("/", Atom::Dir(1)), ("a/", Atom::Dir(3)), ("b/", Atom::Dir(5)), ("notes.md", Atom::Name), (&*ICON_CELL.to_string(), Atom::Verb(0)), (&*ICON_CELL.to_string(), Atom::Verb(4))]);
        assert_eq!(h.place.map(|(a, b)| &h.text[a..b]), Some("/a/b/notes.md"));
        assert_eq!(&h.text[h.bar.unwrap()..], "| ");
        // no label: the path alone, from the head's start, its last
        // part the one thing bright (nothing of it marked quiet)
        let plain = Head::build("/a/b/notes.md", None, &[], true, true);
        assert!(plain.text.starts_with("/a/b/notes.md ") && plain.place.is_none(), "{:?}", plain.text);
        // a window called by its label, at the directory it is about (a
        // terminal, a tool's window)
        let t = Head::build_in("/a/b/src/", Some("monitor.rs"), None, &[], true, false, "/a/b/");
        assert_eq!(said(&t), vec![("monitor.rs", Atom::Label), ("./", Atom::Dir(5)), ("src/", Atom::Name)]);
        assert_eq!(t.place.map(|(a, b)| &t.text[a..b]), Some("./src/"));
        // a label cut to fit: its first characters and an ellipsis, what
        // follows as it was, further back
        let long = Head::build_in("/a/b/src/", Some("monitor.rs lines 694 to 720"), None, &["Del"], true, false, "/a/b/");
        let c = long.cropped(10);
        assert!(drawn(&c).starts_with("monitor.rs… > ./src/ "), "{:?}", c.text);
        assert_eq!(said(&c)[..3], [("monitor.rs…", Atom::Label), ("./", Atom::Dir(5)), ("src/", Atom::Name)]);
        assert_eq!((c.place.map(|(a, b)| &c.text[a..b]), &c.text[c.bar.unwrap()..]), (Some("./src/"), "| "));
        assert_eq!((long.label_len(), c.label_len(), long.cropped(99).text == long.text), (27, 11, true));
        // and with its folders put away first, both
        let both = long.elided(1).cropped(10);
        assert!(drawn(&both).starts_with("monitor.rs… > ⋯/src/ "), "{:?}", both.text);
        // a status is not in the head's text but kept for its pill, at
        // the row's right; a path shortened keeps it
        let working = super::status_icon(apex_core::status::State::Working, None);
        let chip = super::StatusChip { text: "Building".into(), asks: false, icon: working, tone: None };
        assert_eq!(super::StatusChip::of("Building".into(), Some(crate::activity::Look::Working(Some(4)))), chip, "at work: the dots");
        // wanting the user: a dot in its tone, and the gold; seen, its
        // words alone, said plainly
        let wants = super::StatusChip::of("Failed".into(), Some(crate::activity::Look::Failed { read: false }));
        assert_eq!((wants.asks, wants.icon, wants.tone), (true, None, Some(crate::activity::Tone::Failed)));
        let seen = super::StatusChip::of("Failed".into(), Some(crate::activity::Look::Failed { read: true }));
        assert_eq!((seen.asks, seen.icon, seen.tone), (false, None, None));
        let s = Head::build_in("/a/b/notes.md", Some("mine"), Some(chip.clone()), &["Del", "Nothing", "Put"], true, true, "");
        assert_eq!(s.text, h.text, "the same head as without it");
        assert_eq!(s.status.as_ref(), Some(&chip));
        assert_eq!(s.elided(1).status, Some(chip));
        let empty = super::StatusChip { text: String::new(), asks: false, icon: None, tone: None };
        assert_eq!(Head::build_in("/a/b/notes.md", None, Some(empty), &[], true, true, "").status, None, "nothing to say, no pill");
        // a directory's name is its last folder; a URL is whole; no path
        // is Untitled
        let d = Head::build("/a/b/", None, &[], true, true);
        assert_eq!(d.atoms.iter().map(|&(a, b, _)| &d.text[a..b]).collect::<Vec<_>>(), vec!["/", "a/", "b/"]);
        assert_eq!(d.atoms.last().unwrap().2, Atom::Name);
        assert_eq!((d.place, d.gap), (None, None));
        let u = Head::build("https://x.org/a", None, &[], false, true);
        assert_eq!(u.atoms, vec![(0, 15, Atom::Name)]);
        assert_eq!(Head::build("", None, &[], true, true).atoms, vec![(0, 8, Atom::Untitled)]);
        // picking: the folder, what is typed, the caret in it
        let p = Head::picking("/a/", "no", 1, true, None, &["Del"]);
        assert_eq!(p.atoms[..3], [(0, 1, Atom::Dir(1)), (1, 3, Atom::Dir(3)), (3, 5, Atom::Typed)]);
        assert_eq!(p.caret, Some(4));
        // the session's errors window: its label alone
        // inside the session's directory: from `./` on -- the parts
        // still the whole path's, and no drawing stands for any of it
        let r = Head::build_in("/a/b/src/x.rs", None, None, &[], true, true, "/a/b/");
        assert_eq!(said(&r), vec![("./", Atom::Dir(5)), ("src/", Atom::Dir(9)), ("x.rs", Atom::Name)]);
        assert!(r.glyphs.is_empty() && r.from_here());
        // the directory itself: `./`, its name
        let d = Head::build_in("/a/b/", None, None, &[], true, true, "/a/b/");
        assert_eq!(said(&d), vec![("./", Atom::Name)]);
        let out = Head::build_in("/a/c/x.rs", None, None, &[], true, true, "/a/b/");
        assert!(out.text.starts_with("/a/c/x.rs"), "{:?}", out.text);
        // picking: the folder listed from `./`, as the path was
        let p = Head::picking_in("/a/b/", "s", 1, false, None, None, &[], "/a/b/");
        assert!(p.text.starts_with("./s"), "{:?}", p.text);
        assert_eq!(p.atoms[0].2, Atom::Dir(5));
        let p = Head::picking_in("/a/b/src/", "", 0, false, None, None, &[], "/a/b/");
        assert!(p.text.starts_with("./src/"), "{:?}", p.text);
        assert_eq!((p.atoms[0].2, p.atoms[1].2, p.glyphs.len()), (Atom::Dir(5), Atom::Dir(9), 0));
        // shortened to a suffix: the first folders behind `⋯/`, itself the
        // last of them put away (B1 lists it, B3 plumbs it); the rest, the
        // label and the verbs as they were, further along by the difference
        let h = Head::build("/a/bb/c/notes.md", Some("mine"), &["Del"], true, true);
        // (its folders `/`, `a/`, `bb/`, `c/`: three put away)
        let e = h.elided(3);
        assert_eq!(&said(&e)[..4], &[("mine", Atom::Label), ("⋯/", Atom::Dir(6)), ("c/", Atom::Dir(8)), ("notes.md", Atom::Name)]);
        assert!(drawn(&e).starts_with("mine > ⋯/c/notes.md "), "{:?}", e.text);
        assert_eq!(e.place.map(|(a, b)| &e.text[a..b]), Some("⋯/c/notes.md"), "still the path, and quiet");
        let (bar, ebar) = (h.bar.unwrap(), e.bar.unwrap());
        assert_eq!(&h.text[bar..], &e.text[ebar..], "what follows the path, as it was");
        assert_eq!(h.text.len() - bar, e.text.len() - ebar);
        // the name always kept: no more folders put away than there are
        assert_eq!(h.elided(5).text, h.text);
        assert_eq!(h.path_dirs().len(), 4);
        // the session's processes: a pill each, its name and its ×
        let p = Head::procs(&[(7, "make".into())], true);
        let seps = |h: &Head| h.atoms.iter().filter(|x| x.2 == Atom::Sep).count();
        assert_eq!(seps(&p), 2, "a chevron each side of the pills");
        assert_eq!(seps(&Head::procs(&[], true)), 1, "no pills, one chevron");
        assert!(Head::procs(&[], false).text.is_empty());
        assert_eq!(p.atoms.iter().map(|x| x.2).filter(|a| *a != Atom::Sep).collect::<Vec<_>>(), vec![Atom::Proc(7), Atom::ProcKill(7)]);
        let e = Head::build("", Some("Errors"), &["Del"], true, false);
        assert_eq!(e.atoms[0], (0, 6, Atom::Label));
    }

    fn chip(name: &str, icon: bool, on: bool) -> super::LensChip {
        super::LensChip { name: name.into(), mark: icon.then(|| crate::icons::Mark::Own(icon_index("eye"))), filled: false, on, toggles: true }
    }

    #[test]
    fn a_windows_lenses_are_after_its_path_on_or_not_and_change_nothing_else() {
        let c = ICON_CELL;
        let plain = Head::build_in("/a/b/docs/notes.md", None, None, &["Del"], true, true, "/a/b/");
        // a lens with an icon is a cell after the path, before the
        // verbs, whether it is on or not: the tag is as wide either way
        let (off, on) = (plain.clone().with_lenses(&[chip("preview", true, false)]), plain.clone().with_lenses(&[chip("preview", true, true)]));
        assert_eq!(drawn(&on), format!("./docs/notes.md {c} {c} | "));
        assert_eq!((off.text == on.text, off.lenses[0].on, on.lenses[0].on), (true, false, true));
        assert_eq!(said(&on)[3..], [(&*c.to_string(), Atom::Lens(0)), (&*c.to_string(), Atom::Verb(0))]);
        // the path as it was, its name still the one thing bright
        assert_eq!((said(&on)[..3].to_vec(), on.place), (said(&plain)[..3].to_vec(), None));
        assert_eq!(&on.text[on.bar.unwrap()..], "| ");
        // one with no icon is written by its name; several, in order
        let two = plain.clone().with_lenses(&[chip("preview", true, true), chip("outline", false, false)]);
        assert_eq!(drawn(&two), format!("./docs/notes.md {c} outline {c} | "));
        assert_eq!(said(&two)[3..5], [(&*c.to_string(), Atom::Lens(0)), ("outline", Atom::Lens(1))]);
        // beside the label where there is one, before its path; and
        // kept when the tag is cut to fit
        let t = Head::build_in("/a/b/", Some("airy"), None, &["Del"], true, false, "/a/b/").with_lenses(&[chip("conversation", true, true)]);
        assert!(drawn(&t).starts_with(&format!("airy {c} > ./ {c} ")), "{:?}", t.text);
        let e = Head::build("/a/bb/c/notes.md", None, &["Del"], true, true).with_lenses(&[chip("preview", false, true)]).elided(3);
        assert!(e.text.starts_with("⋯/c/notes.md preview ") && e.lenses.len() == 1, "{:?}", e.text);
        // none: the head as it is
        assert_eq!(plain.clone().with_lenses(&[]).text, plain.text);
    }

    /// A head's path in its parts as it is drawn.
    fn parts(path: &str, base: &str) -> Vec<(String, Atom)> {
        let h = Head::build_in(path, None, None, &["Del"], true, true, base);
        assert!(h.glyphs.is_empty(), "no drawing in a path");
        h.atoms.iter().filter(|x| matches!(x.2, Atom::Dir(_) | Atom::Name)).map(|&(a, b, x)| (h.text[a..b].to_string(), x)).collect()
    }

    #[test]
    fn a_path_always_has_its_directory_as_a_part_to_press() {
        let base = "/a/b/";
        let p = |said: &str, atom| (said.to_string(), atom);
        // a file in the session's directory itself: the mark is its
        // directory, a folder of the path as any other
        assert_eq!(parts("/a/b/README.md", base), vec![p("./", Atom::Dir(5)), p("README.md", Atom::Name)]);
        // deeper: the mark, then its folders
        assert_eq!(parts("/a/b/src/main.rs", base), vec![p("./", Atom::Dir(5)), p("src/", Atom::Dir(9)), p("main.rs", Atom::Name)]);
        // a folder in it, as its own window names it
        assert_eq!(parts("/a/b/src/", base), vec![p("./", Atom::Dir(5)), p("src/", Atom::Name)]);
        // the directory itself: the mark is its name
        assert_eq!(parts(base, base), vec![p("./", Atom::Name)]);
        // outside it: whole, and no mark
        assert_eq!(parts("/etc/hosts", base), vec![p("/", Atom::Dir(1)), p("etc/", Atom::Dir(5)), p("hosts", Atom::Name)]);
        assert_eq!(parts("~/notes/todo.md", base), vec![p("~/", Atom::Dir(2)), p("notes/", Atom::Dir(8)), p("todo.md", Atom::Name)]);
        // (a neighbour whose name starts as the directory's does is outside)
        assert_eq!(parts("/a/bc/x", base)[0], p("/", Atom::Dir(1)));
        // no session's directory known: whole
        assert_eq!(parts("/a/b/README.md", "")[0], p("/", Atom::Dir(1)));
        // every folder's length is of the whole path, the mark's the
        // directory's: what is listed, plumbed or snarfed from a part is
        // the path to there, and the path is nowhere changed
        for path in ["/a/b/README.md", "/a/b/src/main.rs", "/etc/hosts"] {
            let h = Head::build_in(path, None, None, &[], true, true, base);
            let dirs: Vec<&str> = h.atoms.iter().filter_map(|x| if let Atom::Dir(k) = x.2 { Some(&path[..k]) } else { None }).collect();
            assert!(dirs.iter().all(|d| d.ends_with('/') && path.starts_with(d)), "{dirs:?}");
            assert_eq!(*dirs.last().unwrap(), &path[..=path.rfind('/').unwrap()], "the last is the file's directory");
        }
        // a URL is not a path: whole, one part
        let u = Head::build_in("https://x.org/a", None, None, &[], false, true, base);
        assert!(u.glyphs.is_empty() && !u.from_here());
    }

    #[test]
    fn the_mark_is_centred_where_it_is_told_and_is_not_put_away_alone() {
        use gpui::px;
        // beside text of 13: 10 points, on whole points, its middle
        // where it is told (the capitals' middle, the caller's to say)
        let b = super::here_box(px(40.), px(100.), px(13.));
        assert_eq!((b.origin.x, b.size.width, b.size.height), (px(40.), px(10.), px(10.)));
        assert!((f32::from(b.origin.y) + 5. - 100.).abs() <= 0.5, "{b:?}");
        assert!(crate::icons::drawing(icon_index(HERE), 10.).key.contains("apex/Here/outline-12"));
        // larger text, a larger mark, always well under the text's size
        for (text, side) in [(11., 8.), (12., 9.), (14., 11.), (16., 12.), (20., 15.)] {
            let b = super::here_box(px(0.), px(50.), px(text));
            assert_eq!(f32::from(b.size.width), side, "{text}");
            assert!(side < text && (f32::from(b.origin.y) + side / 2. - 50.).abs() <= 0.5, "{text}");
        }
        // shortened to fit: `./` alone is not what is put away -- it
        // is no wider than the `⋯/` that would stand for it
        let h = Head::build_in("/a/b/src/deep/x.rs", None, None, &[], true, true, "/a/b/");
        assert!(h.from_here());
        assert_eq!(super::elide_from(&h), 2);
        let e = h.elided(2);
        assert!(e.text.starts_with("⋯/deep/x.rs") && e.glyphs.is_empty() && !e.from_here(), "{:?}", e.text);
        assert_eq!(e.atoms[0].2, Atom::Dir(9), "the folder put away last: B3 on the dots plumbs it");
        // a file in the directory itself has nothing to put away
        let root = Head::build_in("/a/b/README.md", None, None, &[], true, true, "/a/b/");
        assert!(super::elide_from(&root) > root.path_dirs().len());
        assert_eq!(super::elide_from(&Head::build("/a/b/x.rs", None, &[], true, true)), 1);
    }
}

#[cfg(test)]
mod icon_tests {
    use super::{icon_index, icon_side};
    use gpui::px;

    #[test]
    fn a_tags_icons_are_drawn_at_their_drawings_own_size_on_whole_points() {
        // beside a tag's text of 13 points (and of 12): the 12 drawing, in
        // a box of 12; from 14, the 16 in 16; whole points whatever the
        // text's size is set to
        let tall = px(40.);
        assert_eq!([12., 13., 13.4, 14., 15., 16., 17.].map(|t| icon_side(px(t), tall)), [12., 12., 12., 16., 16., 16., 16.].map(px));
        assert!(crate::icons::drawing(icon_index("Del"), 12.).key.ends_with("-12.svg") && crate::icons::drawing(icon_index("Del"), 16.).key.ends_with("-16.svg"));
        // a row squeezed gives what it has, still whole points
        assert_eq!((icon_side(px(13.), px(10.6)), icon_side(px(14.), px(15.))), (px(10.), px(15.)));
        for t in [9., 10.4, 11., 13., 13.5, 18.3, 22.] {
            let side = f32::from(icon_side(px(t), tall));
            assert_eq!(side, side.round(), "{t}");
        }
    }
}

#[cfg(test)]
mod spinner_tests {
    use super::*;

    #[test]
    fn the_hare_runs_ahead_and_the_tortoise_catches_up() {
        let near = |a: f32, b: f32| (a - b).abs() < 0.01;
        // a dot to begin with
        let (t, h) = hare(0);
        assert!(near(t, 0.) && h - t < 0.01, "{t} {h}");
        // halfway, the head nearly round and the tail barely gone: the
        // longest it gets, short of the whole circle
        let (t, h) = hare(750);
        assert!(near(t, 35. / 125.66) && near(h, 125. / 125.66), "{t} {h}");
        // at the end the tail has caught the head up
        let (t, h) = hare(1499);
        assert!(h - t < 0.02, "{t} {h}");
        // the head never runs backwards, nor past the tail's lap
        let mut last = 0.;
        for ms in 0..1500 {
            let (t, h) = hare(ms);
            assert!(h >= t && h - t < 1.);
            assert!(t >= last - 1e-4, "{ms}");
            last = t;
        }
        assert!(near(ease_in_out(0.5), 0.5) && near(ease_in_out(0.), 0.) && near(ease_in_out(1.), 1.));
    }
}

#[cfg(test)]
mod tab_tests {
    use super::*;

    /// `s` in a font each of whose characters is `w` wide, a tab a space.
    fn cells(s: &str, w: f32) -> Vec<Cell> {
        s.chars().map(|ch| Cell { ch: if ch == '\t' { ' ' } else { ch }, adv: w, tab: ch == '\t' }).collect()
    }

    #[test]
    fn tabs_reach_the_next_stop_whatever_is_before_them() {
        // proportional: "ab" 13 wide, "abcd" 23 wide; stops 20 apart
        let mut c = vec![Cell { ch: 'a', adv: 6., tab: false }, Cell { ch: 'b', adv: 7., tab: false }];
        c.extend(cells("\tx", 4.));
        let (xs, w, rows) = tab_layout(&c, 20., None);
        assert_eq!(xs, vec![0., 6., 13., 20.]);
        assert_eq!((w, rows), (24., vec![]));
        let mut c = vec![Cell { ch: 'a', adv: 6., tab: false }, Cell { ch: 'b', adv: 7., tab: false }, Cell { ch: 'c', adv: 5., tab: false }, Cell { ch: 'd', adv: 5., tab: false }];
        c.extend(cells("\t\tx", 4.));
        let (xs, _, _) = tab_layout(&c, 20., None);
        assert_eq!(xs[4..], [23., 40., 60.]);
    }

    #[test]
    fn a_tab_on_a_stop_goes_to_the_next_and_none_is_narrower_than_a_space() {
        // fixed width 5, stops 4 characters (20) apart: as acme's columns
        let (xs, _, _) = tab_layout(&cells("abcd\tx", 5.), 20., None);
        assert_eq!(xs[5], 40.);
        let (xs, _, _) = tab_layout(&cells("\tx", 5.), 20., None);
        assert_eq!(xs[1], 20.);
        let (xs, _, _) = tab_layout(&cells("abc\tx", 5.), 20., None);
        assert_eq!(xs[4], 20.);
        // just short of a stop: a space's width, not past the stop
        let c = vec![Cell { ch: 'a', adv: 18., tab: false }, Cell { ch: ' ', adv: 5., tab: true }, Cell { ch: 'x', adv: 5., tab: false }];
        assert_eq!(tab_layout(&c, 20., None).0[2], 23.);
        // stops 8 characters apart
        let (xs, _, _) = tab_layout(&cells("abcd\tx", 5.), 40., None);
        assert_eq!(xs[5], 40.);
    }

    #[test]
    fn a_wrapped_rows_tabs_count_from_where_it_starts() {
        // 10 wide, rows 55: "aaaa bb\tc" wraps before "bb"
        let (xs, _, rows) = tab_layout(&cells("aaaa bb\tc", 10.), 30., Some(55.));
        assert_eq!(rows, vec![5]);
        // "bb" at 50 (the row's 0), so its tab stops at the row's 30
        assert_eq!(xs[5..], [50., 60., 70., 80.]);
        // a tab whose stop is past the row's end is a space's width (and
        // what follows wraps as after a space)
        let (xs, _, rows) = tab_layout(&cells("aaa\tb", 10.), 30., Some(40.));
        assert_eq!((xs[4], rows), (40., vec![4]));
        // a word longer than the row is cut where it overflows
        let (_, _, rows) = tab_layout(&cells("aaaaaaaaa", 10.), 30., Some(40.));
        assert_eq!(rows, vec![4, 8]);
    }
}

#[cfg(test)]
mod caret_tests {
    use super::*;

    /// A face of Apex's at 13, its capitals `cap` high.
    fn stand(cap: f32) -> Stand {
        Stand { ascent: px(12.06), descent: px(2.74), cap: px(cap) }
    }

    #[test]
    fn a_caret_is_as_tall_as_its_row_and_as_far_under_the_capitals_as_over() {
        // a window's row of 17, its glyphs lifted by one: the baseline is
        // drawn at 12, the caret from 13 over it to 4 under, the capitals 9
        let s = stand(9.1);
        let base = s.baseline(&LineLayout::default(), px(0.), px(17.), px(1.));
        assert_eq!(s.span(base, px(17.), None, 2.), (px(-1.), px(17.)));
        // a terminal's of 16, the baseline at 12.5: the row itself
        let s = stand(9.39);
        let base = s.baseline(&LineLayout::default(), px(0.), px(16.), px(0.));
        assert_eq!(s.span(base, px(16.), None, 2.), (px(0.), px(16.)));
    }

    #[test]
    fn a_tags_caret_keeps_in_its_card() {
        let s = stand(9.1);
        let base = s.baseline(&LineLayout::default(), px(0.), px(17.), px(1.));
        // a card with room for it, and one without: as much off each end
        assert_eq!(s.span(base, px(17.), Some((px(-3.), px(20.))), 2.), (px(-1.), px(17.)));
        assert_eq!(s.span(base, px(17.), Some((px(0.), px(17.))), 2.), (px(1.), px(13.)));
        assert_eq!(s.span(base, px(17.), Some((px(7.), px(8.))), 2.).1, px(0.));
    }

    #[test]
    fn a_caret_on_a_texts_first_row_is_kept_in_sight() {
        assert_eq!(caret_in_sight(px(-1.), px(17.), px(0.)), (px(0.), px(17.)));
        assert_eq!(caret_in_sight(px(3.), px(17.), px(0.)), (px(3.), px(17.)));
    }

    #[test]
    fn a_caret_leans_to_a_blank_at_one_side() {
        assert_eq!(caret_lean(Some('a'), Some('b')), px(0.));
        assert_eq!(caret_lean(Some(' '), Some('b')), px(-0.5));
        assert_eq!(caret_lean(None, Some('b')), px(-0.5));
        assert_eq!(caret_lean(Some('a'), None), px(0.5));
        assert_eq!(caret_lean(Some('a'), Some(' ')), px(0.5));
        assert_eq!(caret_lean(Some(' '), None), px(0.));
        assert_eq!(caret_lean(None, None), px(0.));
    }
}
