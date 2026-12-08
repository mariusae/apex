//! A window's outline in its scrollbar: a page's headings, or the
//! outline a tool gives a text (`Buffer::outline`, a language server's
//! symbols), a terminal's commands, a conversation's turns -- shown
//! alike, a text's lines standing for a page's height.
//!
//! The scrollbar down a window's left is acme's, and carries the
//! window's outline down it (`lane::marks`): at rest its structure, not
//! its items -- the top level's stops circles, a crowd a run, what
//! failed a diamond, the stop the view is at in the accent. The lane is
//! for scrolling first and its buttons are acme's as ever, on a stop as
//! off one.
//!
//! The pointer in the lane scrubs: the stop nearest its height is the
//! chosen one, wherever in the lane the pointer is -- there is no dot
//! to hit -- and beside the pointer a small list names it, its title
//! the middle row, up to three neighbours above and below, each step
//! from it smaller and fainter (`scrub`), the middle row level with the
//! stop. The list follows the pointer down the lane. It does not drop:
//! it stands while the pointer is in the lane, on the list, or between
//! the two, and for a moment after it has left both (`hold`). On the
//! list the rows stop moving, and the row under the pointer is the
//! chosen one: B3 goes there, B2 sends it (a command run again, a
//! prompt asked again), and B1 opens the list into the whole outline,
//! every stop a full row, which then stays without the pointer: B1
//! there chooses a row, the arrows too, B3 or return goes and puts it
//! away, as do escape and a press elsewhere. The whole outline has a
//! picker's search field at its top, the keys its from the moment it
//! is out: what is typed narrows the rows (`narrow`), in the outline's
//! order, a deep row that matches under its headings. ⌘K brings the
//! whole outline of the window the keys are in, with no pointer in its
//! lane (`recall`), and puts it away again. What was typed in the
//! field is remembered, a window's own for as long as the window is
//! (`Remembered`): the list comes back narrowed by it, the text
//! selected to be typed over, however it is brought; emptying the
//! field (its ×, its keys) forgets it, and escape does not.
//!
//! With the marks beside their lines (`theme::outline_beside`, an
//! experiment) there is no scrubbing: a stop beside its line is named
//! by the line, so the pointer on it brings only what more it says, in
//! a tag (`outline_tag`), and B1 there selects what it is of, with a
//! row's chords (`outline_dot_down`); the other buttons scroll, as
//! anywhere in the lane. The lane's ends hold the stops of lines out
//! of view: the pointer staying on one brings the scrub list, its
//! middle row the first stop out of view that way -- the last thing,
//! most often what is wanted, under the pointer as it comes -- and
//! from there it is the scrub list it ever was, B1 on it opening the
//! whole outline, the stops in view ruled down their left
//! (`outline_hover_beside`).

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{anchored, deferred, div, point, px, rgb, AnyElement, Bounds, Context, MouseButton, Pixels, Point};

use apex_core::FaceRef;

use crate::app::Acme;
use crate::web::{Toc, TocHead};
use apex_core::buffer::Crop;

/// A row of the outline's list: a popover's.
const ROW: f32 = crate::shell::POPOVER_ROW_H;

/// The list's padding, its border's included.
const PAD: f32 = crate::shell::POPOVER_PAD + crate::shell::HAIRLINE;

/// How near a window's edge the lists come.
const EDGE: f32 = 8.;

/// How many neighbours the scrub list shows each side of the chosen stop.
pub const NEIGHBOURS: usize = 3;

/// The scrub list's rows by how many steps they are from the chosen
/// one: the text's size, how much of its ink is left, and the row's
/// height, which shrinks with its text. The chosen row is a popover's;
/// each step from it is smaller and fainter -- the Dock's falloff, of
/// text.
pub const FALL: [(f32, f32, f32); NEIGHBOURS + 1] = [(crate::shell::POPOVER_TEXT, 1., ROW), (11.9, 0.78, 22.), (10.6, 0.56, 19.), (9.5, 0.38, 17.)];

/// What the whole outline's field says while nothing is typed in it,
/// worded as the pickers' fields are.
const HINT: &str = "Filter the outline…";

/// How long the pointer is on a stack before its outline comes out
/// (marks beside their lines): the stacks are small, at the ends of a
/// scrollbar, and the pointer passes over them on its way elsewhere.
pub const DWELL: Duration = Duration::from_millis(120);

/// The tag beside a stop the pointer is on: how high, and its text.
const TAG_H: f32 = 22.;
const TAG_TEXT: f32 = 12.;

/// How wide the scrub list is.
const SCRUB_W: f32 = 260.;

/// How long the scrub list stands after the pointer has left both the
/// lane and the list: a slip off either does not lose it.
pub const GRACE: Duration = Duration::from_millis(250);

/// How far outside the list the pointer still counts as on its way.
const SLACK: f32 = 6.;

/// Where the pointer is, for the scrub list: in a lane with an outline,
/// on the list, between the two (the gap from the lane to the list, the
/// list's very edge), or away from both.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Where {
    Lane,
    List,
    Between,
    Away,
}

/// Why the scrub list is out: the pointer in the lane (it follows), on
/// the list (it holds still), or gone from both, until when.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Hold {
    #[default]
    Gone,
    Lane,
    List,
    Leaving(Instant),
}

/// The scrub list's hold with the pointer now `at`, having been `was`.
/// In a lane it is out; on the list it stays, held still; between the
/// two it is as it was, for as long as it takes; away from both it has
/// `GRACE` to be come back to, and is gone when that is over. A list
/// that is not out is not brought out by where it would have been.
pub fn hold(was: Hold, at: Where, now: Instant) -> Hold {
    match (was, at) {
        (_, Where::Lane) => Hold::Lane,
        (Hold::Gone, _) => Hold::Gone,
        (_, Where::List) => Hold::List,
        (Hold::Leaving(until), _) if now >= until => Hold::Gone,
        (Hold::Leaving(until), _) => Hold::Leaving(until),
        (was, Where::Between) => was,
        (_, Where::Away) => Hold::Leaving(now + GRACE),
    }
}

/// Where `pos` is by the scrub list at `list`, out beside the lane
/// `lane`: on the list; between -- in the gap from the lane to it, or
/// within `SLACK` of its edge; else away. (In a lane is the caller's to
/// say: any window's lane counts, not this one's alone.)
pub fn whereabouts(pos: Point<Pixels>, lane: Bounds<Pixels>, list: Option<Bounds<Pixels>>) -> Where {
    let Some(list) = list else { return Where::Away };
    if list.contains(&pos) {
        return Where::List;
    }
    let gap = Bounds::from_corners(point(lane.right().min(list.right()), list.top()), point(lane.left().max(list.left()), list.bottom()));
    if list.dilate(px(SLACK)).contains(&pos) || gap.dilate(px(SLACK)).contains(&pos) {
        return Where::Between;
    }
    Where::Away
}

/// One row of the scrub list: the stop it names, how many steps it is
/// from the chosen one (`FALL`), its top from the list's, and its height.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ScrubRow {
    pub stop: usize,
    pub step: usize,
    pub top: f32,
    pub high: f32,
}

/// The scrub list as it stands: its top in the window, its height, and
/// its rows.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Scrub {
    pub top: f32,
    pub high: f32,
    pub rows: Vec<ScrubRow>,
}

/// The scrub list for stop `chosen` of an outline of `n`, the stop `y`
/// down a window `window_h` high: the chosen stop's row in the middle,
/// up to `NEIGHBOURS` before it and after it -- fewer at the outline's
/// ends -- and the middle row level with the stop, but that the list
/// is kept in the window.
pub fn scrub(n: usize, chosen: usize, y: f32, window_h: f32) -> Scrub {
    if n == 0 {
        return Scrub::default();
    }
    let chosen = chosen.min(n - 1);
    let (mut down, mut mid) = (PAD, 0.);
    let rows = (chosen.saturating_sub(NEIGHBOURS)..=(chosen + NEIGHBOURS).min(n - 1))
        .map(|stop| {
            let step = stop.abs_diff(chosen);
            let row = ScrubRow { stop, step, top: down, high: FALL[step].2 };
            if step == 0 {
                mid = down + row.high / 2.;
            }
            down += row.high;
            row
        })
        .collect();
    let high = down + PAD;
    Scrub { top: (y - mid).min(window_h - EDGE - high).max(EDGE), high, rows }
}

impl Scrub {
    /// The stop whose row is at `y` in the window: the first or the last
    /// past the list's ends, the pointer being on its padding there.
    pub fn row_at(&self, y: f32) -> Option<usize> {
        let y = y - self.top;
        self.rows.iter().find(|r| y < r.top + r.high).or(self.rows.last()).map(|r| r.stop)
    }
}

/// What a button down on a row of the outline's lists does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Press {
    /// B1 on the scrub list: the whole outline, pinned, this row chosen.
    Expand,
    /// B1 on the whole outline: this row chosen, nothing done.
    Choose,
    /// B3: the window goes there; the whole outline is put away
    /// (`away`), the scrub list stays under the pointer.
    Go { away: bool },
    /// B2 on something to send: down, and sent when let go on this row.
    Arm,
    /// B2 with B1 held on this row: the entry taken, as a sweep's B2
    /// takes what is swept (`outline_take`).
    Take,
    /// B3 with B2 down: B2 taken back, as acme's B2 B3 does.
    TakeBack,
    /// B3 after B2 with B1 held on a row, acme's 1-2-3, its copy: what
    /// B2 cut is put back, nothing sent or gone to.
    PutBack,
    Nothing,
}

/// Is button `b` down the end of 1-2-3 on a row: B3, with B1 held on
/// a row (`b1`) and B2 pressed there since (`b12`). (On any row: what
/// B2 cut is gone from the list, and another row is under the pointer.)
pub fn puts_back(b: MouseButton, b1: bool, b12: bool) -> bool {
    b == MouseButton::Right && b1 && b12
}

/// What button `b` down on a row does: `whole`, the list is the whole
/// outline, not the scrub list; `b1` and `b2`, that button is down on
/// this row and a list's row already; `sendable`, the row has something
/// B2 sends; `busy`, a row was just sent and blinks still. B2 is Send
/// and B3 is go, as on the row of any list; B1 is the list's own --
/// opening it, choosing in it -- and held, B2 takes the entry, whatever
/// it is an entry of.
pub fn press(b: MouseButton, whole: bool, b1: bool, b2: bool, sendable: bool, busy: bool) -> Press {
    match b {
        MouseButton::Left if whole => Press::Choose,
        MouseButton::Left => Press::Expand,
        MouseButton::Right if b2 => Press::TakeBack,
        MouseButton::Right => Press::Go { away: whole },
        MouseButton::Middle if b1 => Press::Take,
        MouseButton::Middle if sendable && !busy => Press::Arm,
        _ => Press::Nothing,
    }
}

/// What B2 takes of an outline's entry, B1 held on it: what a sweep's
/// B2 takes of what is swept.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Take {
    /// With shift: a reference to it, as ⇧⌘C takes one. It pulses.
    Reference,
    /// Its text, cut where the text can be and copied where it cannot
    /// (a terminal, a document, a lens), as ⌘X and ⌘C; and B3 then puts
    /// back what was cut, which is acme's copy, 1-2-3.
    Text,
    /// It has no text here (a page's heading, a PDF's): nothing.
    Nothing,
}

/// What B2 takes of an entry: `shift` held, and `text`, the entry is of
/// text that is here. The same whatever the entry is of and wherever
/// it is pressed -- its row in a list, its mark in a lane, a command's
/// dot by its prompt.
pub fn take(shift: bool, text: bool) -> Take {
    match (shift, text) {
        (true, _) => Take::Reference,
        (false, true) => Take::Text,
        (false, false) => Take::Nothing,
    }
}

/// A window's outline, kept for its lane: what it was made from
/// (`Acme::outline_what`), the outline, and the lane's marks.
#[derive(Default)]
pub struct Kept {
    what: u64,
    toc: Option<Rc<Toc>>,
    marks: crate::lane::KeptMarks,
    /// The marks as last made: the lane as the pointer finds it.
    last: Rc<crate::lane::Marks>,
    /// Its stops on their way to their places beside their lines, and
    /// when they were last moved (`lane::settle`).
    glide: crate::lane::Glide,
    glided: Option<std::time::Instant>,
    glide_high: f32,
    /// How much of themselves its marks show (`lane::shown`).
    shown: f32,
    /// How many stops each end of its lane had swallowed when it was
    /// last drawn, and the ripple there, since when (`lane::ripple`).
    ends: [f32; 2],
    ripples: [Option<std::time::Instant>; 2],
}

/// The outline's state in the app: which window's is out, its lane (as
/// the pointer last found it: the lanes are laid out after the panel is
/// made), the chosen stop, whether the list out is the scrub list or
/// the whole outline (pinned), and where each was drawn.
#[derive(Default)]
pub struct Outline {
    pub open: Option<FaceRef>,
    /// The chosen stop: the one nearest the pointer in the lane, the
    /// row under it on the scrub list, the row chosen in the whole list.
    pub near: Option<usize>,
    pub bar: Option<Bounds<Pixels>>,
    /// The whole outline is out, pinned: it stays without the pointer.
    pub whole: bool,
    /// Why the scrub list is out (`hold`).
    pub hold: Hold,
    /// A button went down in a lane to scroll by it (`outline_scrolled`):
    /// the pointer is there for the scrollbar, not the outline, and no
    /// list comes out until it has left the lane and come back.
    pub scrolling: bool,
    /// The scrub list as it stands: made as the pointer scrubs, kept as
    /// it was while the pointer is on it.
    pub scrub: Scrub,
    /// The whole list's top.
    pub top: Pixels,
    pub panel_at: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub scroll: gpui::ScrollHandle,
    /// The whole list's row under the pointer: what ⌘C copies, a command's.
    pub hover: Option<usize>,
    /// The whole outline's search field, when its caret last moved, and
    /// whether its blink goes on (`outline_blink`).
    pub filter: crate::field::LineEdit,
    pub caret_since: Option<Instant>,
    blinking: bool,
    /// The whole outline's rows as the field leaves them (`narrow`):
    /// each a stop, and whether it matches; and the outline they were
    /// made from (`Kept::what`), to be made again when it is another.
    pub rows: Vec<(usize, bool)>,
    rows_of: u64,
    /// What was typed in each window's field, for the next time
    /// (`Remembered`).
    pub remembered: Remembered,
    /// Which side of the lane the lists go, and how wide they may be
    /// there (`side`): the same side for both, so the whole outline
    /// opens where the scrub list was.
    pub left: bool,
    pub room: Pixels,
    /// How wide the whole outline is, as it was opened (`width`).
    pub wide: f32,
    /// The window's height, as the pointer last moved in it.
    pub window_h: Pixels,
    /// B2 down on this row: let go on it, it is sent (`outline_send`);
    /// off it, or B3 with it, not.
    pub b2: Option<usize>,
    /// B1 down on this row: B2 with it takes the entry (`outline_take`).
    pub b1: Option<usize>,
    /// B2 has gone down on that row since B1 did: B3 then is the end
    /// of 1-2-3, and puts back what B2 cut.
    pub b12: bool,
    /// That B1 opened the whole outline from the scrub list: 1-2-3
    /// made there puts it away again, the press having been for it.
    pub b1_opened: bool,
    /// The row just sent, and when: it blinks as B2's run text does, then
    /// the outline goes (`outline_settle`).
    pub sent: Option<(usize, Instant)>,
    /// Marks beside their lines (`theme::outline_beside`), the pointer
    /// on a stop there (`near`): no list is out, only what more the
    /// stop says, in a tag by it (`outline_tag`).
    pub beside: bool,
    /// The scrub list is out for a lane's end, marks beside their
    /// lines (the top one?): it keeps still there, the end being no
    /// place to scrub by.
    pub end: Option<bool>,
    /// The stack the pointer is on (the top one?), and since when.
    pub dwell: Option<(FaceRef, bool, Instant)>,
    /// B1 is down on this stop in a lane, and B2 has gone down since:
    /// the chords a row has (`outline_dot_down`).
    pub dot: Option<(FaceRef, usize)>,
    pub dot12: bool,
    /// B2 is down on this stop in a lane: let go on it, it is sent.
    pub dot2: Option<(FaceRef, usize)>,
}

impl Outline {
    /// The row the pointer is on, of whichever list is out.
    pub fn pointed(&self) -> Option<usize> {
        match (self.whole, self.hold) {
            (true, _) => self.hover,
            (false, Hold::List) => self.near,
            // (on a stop beside its line: the stop)
            (false, Hold::Lane) if self.beside => self.near,
            _ => None,
        }
    }
}

/// How wide the list may be: wider with a column of runs at its right.
fn widest(toc: &Toc) -> f32 {
    if toc.heads.iter().any(|h| h.detail.is_some()) { 520. } else { 320. }
}

/// How much of the window's width a list made wide for its titles
/// (`Show::wide`) may take.
const WIDE: f32 = 0.6;

/// How wide the whole outline is, opened: `base` (`widest`), or, for
/// one whose provider would have its entries read whole (`wide`), as
/// wide as the longest of its rows needs (`needs`), up to `WIDE` of a
/// window `window_w` wide. Reckoned once, as it opens, and held: what
/// is typed in its field takes rows away and leaves its width alone.
pub fn width(base: f32, wide: bool, needs: impl IntoIterator<Item = f32>, window_w: f32) -> f32 {
    if !wide {
        return base;
    }
    needs.into_iter().fold(base, f32::max).min((window_w * WIDE).max(base)).ceil()
}

/// `text` as it fits in `room`, by `measure` (a string's width): whole
/// if it does, else cut where `crop` says, an ellipsis where the cut
/// is, and as much kept as there is room for -- its end, for a cut at
/// its start; both its ends, the start the longer by the odd rune, for
/// one in its middle. A room too small for anything: the ellipsis.
pub fn fit(text: &str, crop: Crop, room: f32, measure: impl Fn(&str) -> f32) -> String {
    if measure(text) <= room {
        return text.to_string();
    }
    let runes: Vec<char> = text.chars().collect();
    let cut = |keep: usize| -> String {
        match crop {
            Crop::End => runes[..keep].iter().chain(&['…']).collect(),
            Crop::Start => ['…'].iter().chain(&runes[runes.len() - keep..]).collect(),
            Crop::Middle => {
                let tail = keep / 2;
                runes[..keep - tail].iter().chain(&['…']).chain(&runes[runes.len() - tail..]).collect()
            }
        }
    };
    // the most runes kept that fit: a longer string is no narrower
    let (mut lo, mut hi) = (0, runes.len() - 1);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if measure(&cut(mid)) <= room {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    cut(lo)
}

/// A title in a row of a list, on one line, cut where its provider
/// says when it is too long (`Crop`): at its end, the row's own
/// ellipsis; at its start or its middle, fitted to the room the row
/// has when it is drawn (`fit`), in the row's own font and ink.
fn cropped(text: &str, crop: Crop) -> gpui::Div {
    let cell = div().flex_1().min_w_0().overflow_hidden();
    if crop == Crop::End {
        return cell.text_ellipsis().child(text.to_string());
    }
    let text = text.to_string();
    cell.h_full().child(
        gpui::canvas(|_, _, _| {}, move |b, _, window, cx| {
            let style = window.text_style();
            let size = style.font_size.to_pixels(window.rem_size());
            let run = |s: &str| gpui::TextRun { len: s.len(), font: style.font(), color: style.color, background_color: None, underline: None, strikethrough: None };
            let shape = |s: &str| window.text_system().shape_line(s.to_string().into(), size, &[run(s)], None);
            let line = shape(&fit(&text, crop, f32::from(b.size.width), |s| f32::from(shape(s).width)));
            let high = window.line_height();
            let _ = line.paint(point(b.left(), b.top() + (b.size.height - high) / 2.), high, gpui::TextAlign::Left, None, window, cx);
        })
        .size_full(),
    )
}

/// The line over the whole outline's rows that says what their titles
/// share (`Toc::lead`), once: how high it is.
const LEAD: f32 = 20.;

/// Which side of `bar` the outline goes in a window `width` wide, for a
/// list as wide as `want`: the right, where it fits; else the side with
/// more room. Whether left, and the room there.
fn side(bar: Bounds<Pixels>, width: Pixels, want: f32) -> (bool, Pixels) {
    let right = width - bar.right() - px(2. + 8.);
    let left = bar.left() - px(2. + 8.);
    if right >= px(want) || right >= left {
        (false, right)
    } else {
        (true, left)
    }
}

/// The whole outline's search field: a picker's (`shell::palette_field`).
const FIELD: f32 = 38.;

/// What is under the whole outline's rows: a popover's padding, and its
/// two hairlines, the top's and the foot's.
const FOOT: f32 = crate::shell::POPOVER_PAD + 2. * crate::shell::HAIRLINE;

/// How tall the whole outline showing `n` rows is in a window
/// `window_h` high: its field and its rows, no taller than the window
/// has room for; a list that scrolls has no height of its own it would
/// take from its rows.
///
/// `head` is what else is over its rows: the line of what their titles
/// share (`LEAD`), where it has one.
///
/// Nor is it taller than the body whose outline it is (`pane`, its top
/// and its foot), which it is put over (`placed`) and not over the
/// body's neighbours -- but that a small body's outline has `ROOMY`
/// rows of room all the same.
fn tall(n: usize, head: f32, window_h: Pixels, pane: (Pixels, Pixels)) -> Pixels {
    let most = (pane.1 - pane.0).max(px(FIELD + head + ROW * ROOMY + FOOT)).min(window_h - px(2. * EDGE));
    px(FIELD + head + ROW * n as f32 + FOOT).min(most).max(px(FIELD + head + ROW + FOOT))
}

/// How many rows the whole outline has room for however small the body
/// it is of.
const ROOMY: f32 = 12.;

/// Where the whole outline of `n` stops goes, opened with row `i` at
/// `y` (the pointer's height) in a window `window_h` high: its top, and
/// how far its list is scrolled.
///
/// The row is under the pointer, which leaves the panel as much play
/// as its list has to scroll, and that play is spent on having the
/// panel over the body whose outline it is (`pane`, its top and its
/// foot), not over its neighbours: within the body where it fits in
/// it, about its middle where it does not. A list with nothing to
/// scroll has no play, and is where the row puts it. All within the
/// window; where the panel can go no further the row is as near the
/// pointer as the list scrolls.
fn placed(n: usize, i: usize, y: Pixels, head: f32, window_h: Pixels, pane: (Pixels, Pixels)) -> (Pixels, Pixels) {
    let tall = tall(n, head, window_h, pane);
    let row = px(crate::shell::HAIRLINE + FIELD + head + ROW * (i as f32 + 0.5));
    let play = px(FIELD + head + ROW * n as f32 + FOOT) - tall;
    let want = if tall <= pane.1 - pane.0 { (y - row).max(pane.0).min(pane.1 - tall) } else { (pane.0 + pane.1 - tall) / 2. };
    let top = want.max(y - row).min(y - row + play);
    let top = top.min(window_h - px(EDGE) - tall).max(px(EDGE));
    let off = (top + row - y).max(px(0.)).min(play);
    (top, off)
}

/// The whole outline's rows for what is typed in its field: of `heads`
/// (each stop's level and title), which are shown -- the stop, and
/// whether it matches -- and the one to choose.
///
/// Nothing typed: every stop, and nothing chosen anew. Else the stops
/// whose titles match (`apex_core::fuzzy`, the pickers' scorer: a small
/// letter is either case), in the outline's order, not the scorer's --
/// an outline's order is its meaning -- and the best of them chosen,
/// the first of the best. A match under headings keeps them over it,
/// though they do not match (shown fainter): it is seen where it
/// belongs. Nothing matching: no rows.
pub fn narrow<'a>(heads: impl IntoIterator<Item = (u8, &'a str)>, query: &str) -> (Vec<(usize, bool)>, Option<usize>) {
    let query = query.trim();
    if query.is_empty() {
        return (heads.into_iter().enumerate().map(|(i, _)| (i, true)).collect(), None);
    }
    let (query, mut scorer) = (apex_core::fuzzy::Query::new(query), apex_core::fuzzy::Scorer::default());
    let mut rows: Vec<(usize, bool)> = Vec::new();
    let mut best: Option<(usize, f64)> = None;
    // the headings the stop at hand is under, and whether each is shown
    let mut over: Vec<(u8, usize, bool)> = Vec::new();
    for (i, (level, title)) in heads.into_iter().enumerate() {
        while over.last().is_some_and(|o| o.0 >= level) {
            over.pop();
        }
        let score = scorer.score(&query, title);
        if let Some(score) = score {
            for o in over.iter_mut().filter(|o| !o.2) {
                rows.push((o.1, false));
                o.2 = true;
            }
            rows.push((i, true));
            if best.is_none_or(|b| score > b.1) {
                best = Some((i, score));
            }
        }
        over.push((level, i, score.is_some()));
    }
    (rows, best.map(|b| b.0))
}

/// What ⌘K does: the whole outline of the window the keys are in,
/// pinned; away with it, when it is that window's that is out; nothing
/// (a beep) where no window has the keys or the one that has has no
/// outline.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Recall {
    Open,
    Close,
    Nothing,
}

/// `subject`: the window the keys act on (`subject::decide`), if one;
/// `outlined`: it has an outline in its lane; `pinned`: the window
/// whose whole outline is out now. A picker's own key again closes it,
/// as the pickers' keys do (`list::closes`); another window's outline
/// out gives way to this one's.
pub fn recall(subject: Option<FaceRef>, outlined: bool, pinned: Option<FaceRef>) -> Recall {
    match subject {
        Some(w) if pinned == Some(w) => Recall::Close,
        Some(_) if outlined => Recall::Open,
        _ => Recall::Nothing,
    }
}

/// What was last typed in each window's whole outline's field: kept
/// here in the client while the window is, for the next time its
/// outline is brought out, by B1 on the scrub list or by ⌘K.
#[derive(Default, Debug, PartialEq)]
pub struct Remembered(std::collections::HashMap<FaceRef, String>);

impl Remembered {
    /// Body `w`'s field holds `text` now: remembered, or, emptied (by
    /// its ×, by a key, by a cut), forgotten.
    pub fn note(&mut self, w: FaceRef, text: &str) {
        if text.is_empty() {
            self.0.remove(&w);
        } else {
            self.0.insert(w, text.to_string());
        }
    }

    pub fn of(&self, w: FaceRef) -> Option<&str> {
        self.0.get(&w).map(String::as_str)
    }

    /// Those of windows that are no more, dropped.
    pub fn keep(&mut self, mut is: impl FnMut(FaceRef) -> bool) {
        self.0.retain(|w, _| is(*w));
    }
}

/// The field as the whole outline opens with it: what was remembered,
/// all of it selected -- typing replaces it, → or End keeps it, as ⌘F
/// has the old Look word -- or empty.
pub fn recalled(text: Option<&str>) -> crate::field::LineEdit {
    let mut field = crate::field::LineEdit::new();
    if let Some(text) = text {
        field.set(text);
        field.select_all();
    }
    field
}

/// Whether the field has its ×: only while it holds something to clear.
pub fn clearable(field: &str) -> bool {
    !field.is_empty()
}

/// What a key is to the whole outline, pinned: the keys are all its,
/// as a picker's are.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    /// Escape: put away, at once, whatever is typed -- as the windows'
    /// menu goes.
    Close,
    /// Return, and ⌘Return: to the row chosen, as B3 on it, and put
    /// away. (⌘ is B3's modifier: ⌘-click looks.)
    Go,
    /// ⌥Return: the row chosen sent, as B2 on it -- a prompt asked
    /// again, a command run again. (⌥ is B2's modifier: ⌥-click runs.
    /// The keys go by the mouse's here, a row being a thing clicked.)
    Send,
    /// ↑ ↓ and the lists' other moves (`list::Move`): another row chosen.
    Move(crate::list::Move),
    /// Any other: the field's, to edit with or to type.
    Field,
}

pub fn key(key: &str, mods: &gpui::Modifiers) -> Key {
    match key {
        "escape" => Key::Close,
        "enter" if mods.alt => Key::Send,
        "enter" => Key::Go,
        _ => crate::list::Move::of(key, mods.control, mods.platform, mods.shift).map_or(Key::Field, Key::Move),
    }
}

/// Whether the outline stays quiet after a press scrolled by the lane
/// (`quiet`), the pointer now in a lane or not: while it is in one. Out
/// of the lane, it is the outline's again when it comes back.
pub fn quiet_still(quiet: bool, in_lane: bool) -> bool {
    quiet && in_lane
}

/// The row chosen after move `m` in the rows shown (`narrow`), `near`
/// chosen before, `page` rows to a page: the matching row before or
/// after it -- a heading kept over a match is passed over -- stopping
/// at the ends, as a list's cursor does. With none chosen, the first
/// (or, going up, the last).
pub fn step(rows: &[(usize, bool)], near: Option<usize>, m: crate::list::Move, page: usize) -> Option<usize> {
    use crate::list::Move;
    let hits: Vec<usize> = rows.iter().filter(|r| r.1).map(|r| r.0).collect();
    let last = hits.len().checked_sub(1)?;
    let at = near.and_then(|n| hits.iter().position(|&h| h == n));
    let to = match (m, at) {
        (Move::First, _) | (Move::Down | Move::PageDown, None) => 0,
        (Move::Last, _) | (Move::Up | Move::PageUp, None) => last,
        (Move::Up, Some(k)) => k.saturating_sub(1),
        (Move::Down, Some(k)) => (k + 1).min(last),
        (Move::PageUp, Some(k)) => k.saturating_sub(page.max(1)),
        (Move::PageDown, Some(k)) => (k + page.max(1)).min(last),
    };
    Some(hits[to])
}

/// Is what the lanes' marks are placed by to be written out
/// (`lane_beside`)? Asked once: the file is there when the app starts.
fn lane_debug() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::shell::state_file().with_file_name("lanedebug").exists())
}

/// How far down a line's height a mark beside it is: its middle. (Six
/// tenths, tried for the small letters' sake, read as sitting on the
/// line's foot.)
const MIDDLE: f32 = 0.5;

/// The stops of `toc` as a lane has them, each where it is in the text
/// as long as `scroll` says it is now (`Toc::at`: a page may have grown
/// since it said its outline, a terminal's history since its last command).
fn lane_stops(toc: &Toc, scroll: Option<(f64, f64, f64)>) -> Vec<crate::lane::Stop> {
    toc.heads.iter().enumerate().map(|(i, h)| crate::lane::Stop { at: toc.at(i, scroll), level: h.level, failed: h.failed }).collect()
}

/// How wide the whole outline of `toc` opens (`width`): its rows
/// measured as they are drawn -- a title without the lead, in from the
/// left by its depth, bold where a first level is; what a command says
/// of its run and its dot after it -- within the panel's own edges.
fn outline_width(toc: &Toc, window: &gpui::Window) -> f32 {
    let base = widest(toc);
    if !toc.show.wide {
        return base;
    }
    let nested = toc.heads.iter().any(|h| h.level > 1);
    let needs = toc.heads.iter().map(|h| {
        let weight = if h.level == 1 && nested { gpui::FontWeight::SEMIBOLD } else { gpui::FontWeight::NORMAL };
        let title = crate::titlefit::ui_w(window, toc.listed(h), crate::shell::POPOVER_TEXT, crate::fonts::weight(weight));
        let detail = h.detail.as_deref().map_or(0., |d| 10. + crate::titlefit::ui_w(window, d, 12., gpui::FontWeight::NORMAL) + 24.);
        2. * (crate::shell::POPOVER_PAD + crate::shell::HAIRLINE) + 12. + 12. * h.level.saturating_sub(1) as f32 + title + detail + 8. + 1.
    });
    width(base, true, needs, f32::from(window.viewport_size().width))
}

/// What is over the whole outline's rows beside its field (`tall`).
fn head_of(toc: &Toc) -> f32 {
    if toc.lead().is_some() { LEAD } else { 0. }
}

impl Acme {
    /// Body `w`'s outline, as its lane and its lists show it: the
    /// outline the session has for it (`apex_server::outline::of`, over
    /// `Node::outline`: whoever said it, a tool, the daemon or a page),
    /// each entry where it is down the window -- a text's at its line,
    /// a terminal's command at its prompt's row, a page's heading where
    /// the page says it is; with where the view is (top, height, how
    /// much shows: a page's pixels, a text's lines) and the entry it is
    /// in. A terminal's and a page's when there are two or more.
    pub fn outline_of(&self, w: FaceRef) -> Option<(Toc, Option<(f64, f64, f64)>, Option<usize>)> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        let entries = apex_server::outline::of(&self.node, w, now)?;
        // a page: where its headings are is the page's own to say, and
        // this client's to know (`Webs::said`); a page not shown here,
        // or one that has said another outline than the session has
        // yet, has no lane
        if self.node.pane(w)?.is_page() {
            let said = self.webs.said(w).filter(|t| t.heads.len() == entries.len() && entries.len() >= 2)?;
            let heads = entries.into_iter().zip(&said.heads).map(|(e, h)| TocHead { level: e.level, title: e.title, top: h.top, crop: e.crop, detail: e.detail, failed: e.failed, send: h.send.clone(), id: e.id }).collect();
            let toc = Toc { height: said.height, heads, show: self.node.outline_show(w) };
            let scroll = self.webs.page_scroll(w);
            let current = toc.current(scroll);
            return Some((toc, scroll, current));
        }
        let scroll = self.outline_scroll(w)?;
        // a PDF: each entry at its page, down the pages it has
        if self.node.is_bytes(w) {
            let heads = entries.into_iter().map(|e| TocHead { level: e.level, title: e.title, top: match e.at { apex_server::outline::At::Sheet(n) => f64::from(n.max(1) - 1), _ => 0. }, crop: e.crop, detail: e.detail, failed: e.failed, send: None, id: e.id }).collect();
            let toc = Toc { height: scroll.1, heads, show: self.node.outline_show(w) };
            let current = toc.current(Some(scroll));
            return Some((toc, Some(scroll), current));
        }
        let (heads, height): (Vec<TocHead>, f64) = match self.node.pane(w)?.body {
            apex_core::Body::Term(_) => {
                if entries.len() < 2 {
                    return None;
                }
                let heads = entries.into_iter().map(|e| TocHead { level: e.level, title: e.title, top: match e.at { apex_server::outline::At::Term(l) => l as f64, _ => 0. }, crop: e.crop, detail: e.detail, failed: e.failed, send: None, id: e.id }).collect();
                (heads, scroll.1)
            }
            apex_core::Body::Text(b) => {
                let buf = self.node.state.buffer(b).ok()?;
                let n = buf.text.line_count().max(1);
                let heads = entries.into_iter().map(|e| TocHead { level: e.level, title: e.title, top: match e.at { apex_server::outline::At::Text(a) => buf.text.line_of(a.min(buf.text.len())) as f64, _ => 0. }, crop: e.crop, detail: e.detail, failed: e.failed, send: None, id: e.id }).collect();
                (heads, n as f64)
            }
            // (a page's, above)
            apex_core::Body::Page(_) => return None,
        };
        let toc = Toc { height, heads, show: self.node.outline_show(w) };
        let current = toc.current(Some(scroll));
        Some((toc, Some(scroll), current))
    }

    /// Where body `w`'s view is, as its outline reckons it: its top,
    /// how long the whole is, and how much of it shows -- a page's
    /// pixels, a terminal's rows of history, a text's lines.
    fn outline_scroll(&self, w: FaceRef) -> Option<(f64, f64, f64)> {
        // (a PDF's, in pages, where it is shown here)
        if self.node.is_bytes(w) {
            return self.pdfs.scroll(w);
        }
        match self.node.pane(w)?.body {
            apex_core::Body::Page(_) => self.webs.page_scroll(w),
            apex_core::Body::Term(t) => {
                let term = self.node.state.terms.get(&t)?;
                Some((term.top as f64, term.total.max(1) as f64, term.rows as f64))
            }
            apex_core::Body::Text(b) => {
                let buf = self.node.state.buffer(b).ok()?;
                Some(match self.layouts.get(&w.view()) {
                    Some(l) => (l.first_line as f64, l.total_lines.max(1) as f64, l.lines.len() as f64),
                    None => {
                        let origin = buf.views.get(&w.view()).map(|v| v.origin).unwrap_or(0);
                        (buf.text.line_of(origin.min(buf.text.len())) as f64, buf.text.line_count().max(1) as f64, 1.)
                    }
                })
            }
        }
    }

    /// What body `w`'s outline is made from, as one number that is
    /// another when the outline shown would be: its entries, as the
    /// session has them (`Node::outline_stamp`), and what places them:
    /// a text's version, where a page says its headings are. None where there is none to make.
    /// It is asked at every frame, and the outline shown (its titles,
    /// its words on how a command ran) made when it changes.
    fn outline_what(&self, w: FaceRef) -> Option<u64> {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let win = self.node.pane(w)?;
        let (stamp, n) = self.node.outline_stamp(w)?;
        stamp.hash(&mut h);
        match win.body {
            // (one command is no outline to go about in)
            apex_core::Body::Term(_) if n < 2 => return None,
            apex_core::Body::Term(_) => {}
            // (a PDF's: its entries' pages and how many there are)
            apex_core::Body::Text(_) if self.node.is_bytes(w) => self.pdfs.scroll(w)?.1.to_bits().hash(&mut h),
            apex_core::Body::Text(b) => self.node.state.buffer(b).ok()?.version.hash(&mut h),
            apex_core::Body::Page(_) => {
                let said = self.webs.said(w).filter(|t| t.heads.len() == n && n >= 2)?;
                said.height.to_bits().hash(&mut h);
                for head in &said.heads {
                    head.top.to_bits().hash(&mut h);
                }
            }
        }
        Some(h.finish())
    }

    /// Body `w`'s outline as its lane, `height` high, draws it
    /// (`lane::marks`): made when the outline changes, the view comes to
    /// another stop or the lane is another, and kept between -- at rest
    /// a frame asks what it is made from and no more.
    pub fn lane_marks(&mut self, w: FaceRef, height: f32, scale: f32) -> Option<Rc<crate::lane::Marks>> {
        let Some(what) = self.outline_what(w) else {
            self.outline_kept.remove(&w);
            return None;
        };
        if self.outline_kept.get(&w).is_none_or(|k| k.what != what) {
            let toc = self.outline_of(w).map(|(toc, _, _)| Rc::new(toc));
            self.outline_kept.insert(w, Kept { what, toc, ..Default::default() });
        }
        let toc = self.outline_kept.get(&w)?.toc.clone()?;
        let scroll = self.outline_scroll(w);
        let current = toc.current(scroll);
        // how long the text is now is in the key: the stops are placed by it
        let long = scroll.map_or(toc.height, |s| s.1);
        // (the experiment: each stop beside its line, those out of view
        // squeezed into the lane's ends -- made again as the view moves,
        // which is what moves them)
        if crate::theme::outline_beside() {
            // (none in a lane too short for them: `lane::SHORT`)
            let stops = if height < crate::lane::SHORT { Vec::new() } else { self.lane_beside(w, &toc, scroll, height) };
            // (the marks the pointer's: all of them while it is in the
            // lane or its list is out, and coming and going between)
            let show = if !crate::theme::lane_hover() || self.lane_open(w.view()) || self.outline.open == Some(w) { 1. } else { 0. };
            let kept = self.outline_kept.get_mut(&w)?;
            // (a stop whose place has jumped -- the text scrolled a
            // screen in a frame -- glides to it: `lane::settle`)
            // (it is one lane's: asked for a lane of another height --
            // the body measured before it is drawn -- the stops are
            // where they belong in that, at once, and nothing is pulled
            // back and forth between the two)
            let now = std::time::Instant::now();
            let fresh = kept.glide_high != height || kept.glide.at.len() != stops.len();
            if kept.glide_high != height {
                (kept.glide, kept.glide_high) = (Default::default(), height);
            }
            let dt = kept.glided.map_or(std::time::Duration::ZERO, |t| now.duration_since(t));
            let (glide, moving) = crate::lane::settle(&kept.glide, &crate::lane::aims(&stops, height), dt);
            // (an outline just made is as it is to be, at once)
            let shown = if kept.glided.is_none() { show } else { crate::lane::shown(kept.shown, show, dt) };
            let turning = shown != kept.shown || shown != show;
            kept.shown = shown;
            let mut marks = crate::lane::drawn(&stops, &glide.at, current, height, crate::theme::lane_end(), shown);
            marks.moving = moving || shown != show;
            // a stop gone into an end: a ripple there, one at a time
            // (not for an outline just made, or made again)
            for end in 0..2 {
                let running = kept.ripples[end].is_some_and(|t| now.duration_since(t) < crate::lane::RIPPLE);
                if !running {
                    kept.ripples[end] = (!fresh && !turning && crate::lane::swallowed(kept.ends[end], marks.ends[end])).then_some(now);
                }
                if let Some(t) = kept.ripples[end] {
                    crate::lane::ripple(&mut marks, end == 0, height, now.duration_since(t).as_secs_f32() / crate::lane::RIPPLE.as_secs_f32(), crate::theme::lane_end());
                    marks.moving = true;
                }
            }
            kept.ends = marks.ends;
            (kept.glide, kept.glided) = (glide, Some(now));
            kept.last = Rc::new(marks);
            return Some(kept.last.clone());
        }
        let kept = self.outline_kept.get_mut(&w)?;
        let key = crate::lane::MarkKey::new(what ^ long.to_bits().rotate_left(17), current, height, scale);
        kept.last = kept.marks.of(key, || crate::lane::marks(&lane_stops(&toc, scroll), current, height, scale));
        Some(kept.last.clone())
    }

    /// The stops of `toc` as a lane `height` high has them beside their
    /// lines (`lane::beside`): how far down the lane each one's line
    /// is, as the view stands. A text's by its lines as they are laid
    /// out -- the middle of the line itself where it shows, and by so
    /// many lines' height above the first or below the last where it
    /// does not; anything else's by its share of what shows (a
    /// terminal's rows, a page's pixels, a PDF's pages).
    fn lane_beside(&self, w: FaceRef, toc: &Toc, scroll: Option<(f64, f64, f64)>, height: f32) -> Vec<crate::lane::Beside> {
        // a text's lines as they are laid out: each one's number in the
        // text and how far down the lane its middle is (a document's
        // rows are not all one line each, nor all as high)
        let text: Option<(Vec<(usize, f32)>, f32)> = match self.node.pane(w).map(|p| p.body) {
            Some(apex_core::Body::Text(b)) if !self.node.is_bytes(w) => self.layouts.get(&w.view()).filter(|l| !l.lines.is_empty()).zip(self.node.state.buffer(b).ok()).map(|(l, buf)| {
                let lh = f32::from(l.line_height);
                let first = f32::from(l.text_origin.y - l.bounds.top());
                (l.lines.iter().map(|line| (buf.text.line_of(line.start.min(buf.text.len())), first + f32::from(line.y) + lh * MIDDLE)).collect(), lh)
            }),
            _ => None,
        };
        let (top, _, shown) = scroll.unwrap_or((0., toc.height, toc.height));
        // a terminal's rows as they are laid out: where the first is
        // down the lane, and how high each (the lane is the body's,
        // which has room round its rows)
        let rows: Option<(f32, f32)> = match self.node.pane(w).map(|p| p.body) {
            Some(apex_core::Body::Term(_)) => self.term_layouts.get(&w.window).map(|l| (f32::from(l.text_origin.y - l.bounds.top()), f32::from(l.line_height))),
            _ => None,
        };
        let out: Vec<crate::lane::Beside> = toc.heads
            .iter()
            .map(|h| {
                let y = match &text {
                    Some((lines, lh)) => {
                        let n = h.top as usize;
                        let (first, last) = (lines[0], lines[lines.len() - 1]);
                        if n < first.0 {
                            first.1 - (first.0 - n) as f32 * lh
                        } else if n > last.0 {
                            last.1 + (n - last.0) as f32 * lh
                        } else {
                            // (the first row of its line; a line not laid
                            // out for itself -- folded away -- the one before)
                            let i = lines.partition_point(|l| l.0 < n);
                            lines.get(i).filter(|l| l.0 == n).or_else(|| lines.get(i.saturating_sub(1))).map_or(first.1, |l| l.1)
                        }
                    }
                    None => match rows {
                        // (the middle of its prompt's row)
                        Some((first, high)) => first + ((h.top - top) as f32 + MIDDLE) * high,
                        None => ((h.top - top) / shown.max(1e-6)) as f32 * height,
                    },
                };
                crate::lane::Beside { y, level: h.level, failed: h.failed }
            })
            .collect();
        // (to find why a mark is not beside its line: with the file
        // `lanedebug` beside the app's state, what each lane's marks
        // were placed by is written out, once for each change)
        if lane_debug() {
            use std::fmt::Write;
            let mut d = format!("window {:?} height {height} scroll {scroll:?} text-lines {:?} term-rows {rows:?}\n", w, text.as_ref().map(|t| (t.0.len(), t.0.first().copied(), t.0.last().copied(), t.1)));
            let term = self.term_layouts.get(&w.window).filter(|_| rows.is_some());
            for (h, b) in toc.heads.iter().zip(&out) {
                let row = term.and_then(|l| l.rows.get((h.top - top) as usize).filter(|_| h.top >= top)).map(|r| r.chars().take(40).collect::<String>());
                let _ = writeln!(d, "  top {:>8.2}  y {:>8.2}  level {} failed {}  {:?}  row {:?}", h.top, b.y, h.level, h.failed, h.title.chars().take(30).collect::<String>(), row);
            }
            thread_local!(static LAST: std::cell::RefCell<std::collections::HashMap<String, String>> = Default::default());
            let name = format!("/tmp/apex-lane-debug-{}.txt", format!("{:?}", w).chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>());
            LAST.with(|last| {
                let mut last = last.borrow_mut();
                if last.get(&name) != Some(&d) {
                    let _ = std::fs::write(&name, &d);
                    last.insert(name, d);
                }
            });
        }
        out
    }

    /// The stop chosen from body `w`'s outline, while its lists are
    /// out: its mark shows in the lane, though it was folded into a run.
    pub fn lane_chosen(&self, w: FaceRef) -> Option<usize> {
        self.outline.near.filter(|_| self.outline.open == Some(w))
    }

    /// ⌘↑ ⌘↓ in body `w`: to the outline's entry before or after the
    /// line at the top -- ⌘↑ to the start of the entry the view is in when
    /// that is scrolled past -- and past the first, the top; past the
    /// last, the end (a terminal's screen, a text's end as End shows it).
    /// A terminal's commands are its prompts' lines; a text's entries a
    /// tool gave it: win's commands, scrolled to, the typing left where it
    /// is; a file's symbols, scrolled to and dot put there. Whether `w`
    /// has an outline to go by (else the keys are what they were).
    pub fn outline_jump(&mut self, w: FaceRef, up: bool) -> bool {
        let Some(body) = self.node.pane(w).map(|x| x.body) else { return false };
        // a PDF: to the entry's page before or after the one at the top;
        // past the first, the first page, past the last, the last
        if self.node.is_bytes(w) {
            let (Some(entries), Some((_, pages, _)), Some(now)) = (self.node.outline(w), self.pdfs.scroll(w), self.pdfs.page(w)) else { return false };
            let ats: Vec<u32> = entries.iter().map(|e| e.at as u32).collect();
            let to = if up { ats.iter().rev().copied().find(|&a| a < now).unwrap_or(1) } else { ats.iter().copied().find(|&a| a > now).unwrap_or(pages as u32) };
            self.go_sheet(w, to);
            return true;
        }
        match body {
            apex_core::Body::Term(t) => {
                let Some(term) = self.node.state.terms.get(&t) else { return false };
                let (top, last) = (term.top, term.total.saturating_sub(term.rows as u64));
                // its commands' prompts (past the last, the end, where
                // the prompt that waits is)
                let prompts: Vec<u64> = self.node.outline(w).unwrap_or_default().iter().map(|it| it.at as u64).collect();
                let to = if up {
                    prompts.iter().rev().copied().find(|&p| p < top).unwrap_or(0)
                } else {
                    prompts.iter().copied().find(|&p| p > top).unwrap_or(last).min(last.max(top))
                };
                if to != top {
                    self.term_scroll(t, to as isize - top as isize);
                }
                true
            }
            apex_core::Body::Text(_) => {
                let Some(entries) = self.node.outline(w) else { return false };
                let commands = entries.iter().any(|it| it.started.is_some() || it.output.is_some());
                let v = w.view();
                let Some(t) = self.text_of(v) else { return false };
                let origin = self.node.view_buffer(v).ok().and_then(|b| self.node.state.buffer(b).ok()).map(|b| b.view(v).origin).unwrap_or(0).min(t.len());
                let top = t.line_of(origin);
                let ats: Vec<usize> = entries.iter().map(|e| e.at.min(t.len())).collect();
                let to = if up { ats.iter().rev().copied().find(|&a| t.line_of(a) < top) } else { ats.iter().copied().find(|&a| t.line_of(a) > top) };
                match to {
                    Some(a) => {
                        let _ = self.node.set_origin(&mut self.log, v, t.line_start(t.line_of(a)));
                        if !commands {
                            let _ = self.node.select(&mut self.log, v, a, a);
                        }
                    }
                    None if up => {
                        if origin > 0 {
                            let _ = self.node.set_origin(&mut self.log, v, 0);
                        }
                    }
                    // the end, as End shows it: a live window's with room
                    // under it for what comes
                    None => {
                        let quarters = if self.node.live_of(w) { 3 } else { 1 };
                        self.show_at.insert(v, (t.len(), quarters));
                    }
                }
                self.after();
                true
            }
            apex_core::Body::Page(_) => false,
        }
    }

    /// Body `w` at its outline's item `i`: a page scrolled to the
    /// heading; a text with the item's line at its top, dot there.
    pub fn outline_go(&mut self, w: FaceRef, i: usize) {
        // a PDF: to the entry's page
        if self.node.is_bytes(w) {
            if let Some(apex_server::outline::At::Sheet(n)) = apex_server::outline::of(&self.node, w, 0).and_then(|es| es.get(i).map(|e| e.at)) {
                self.go_sheet(w, n);
            }
            return;
        }
        // a page: scrolled to the entry by its place, here where it is shown
        if self.node.pane(w).is_some_and(|x| x.is_page()) {
            self.webs.toc_go(w, i);
            return;
        }
        // a terminal: its view to the command's prompt
        if let Some(apex_core::Body::Term(t)) = self.node.pane(w).map(|x| x.body) {
            let Some((toc, _, _)) = self.outline_of(w) else { return };
            let (Some(head), Some(term)) = (toc.heads.get(i), self.node.state.terms.get(&t)) else { return };
            let delta = head.top as isize - term.top as isize;
            self.term_scroll(t, delta);
            return;
        }
        // the entry as the outline shown counts them (`outline::of`): a
        // tool's item, or a document's heading, which no tool gave it
        let entry = apex_server::outline::of(&self.node, w, 0).and_then(|es| es.get(i).map(|e| e.at));
        let Some(apex_server::outline::At::Text(at)) = entry else { return };
        let v = w.view();
        let Some(start) = self.text_of(v).map(|t| t.line_start(t.line_of(at.min(t.len())))) else { return };
        let _ = self.node.set_origin(&mut self.log, v, start);
        let _ = self.node.select(&mut self.log, v, at, at);
        self.after();
    }

    /// PDF `w` to its page `n`, as `name:n` takes it there: the window's
    /// state says so, and its views follow (`pdf::Pdfs::place`).
    pub fn go_sheet(&mut self, w: FaceRef, n: u32) {
        let _ = apex_server::proposal::apply(&mut self.node, &mut self.log, apex_server::Proposal::PageScroll { window: w, scroll: Some(apex_core::Scroll::Line(n)) });
        self.sync();
        self.after();
    }

    /// Whether entry `i` of body `w`'s outline has something B2 sends:
    /// a command (a terminal's, win's, a face's line for one), or an
    /// agent's turn (what was asked).
    pub fn outline_sendable(&self, w: FaceRef, i: usize) -> bool {
        if self.page_sends(w, i).is_some() {
            return true;
        }
        self.outline_asked(w, i).is_some() || apex_server::outline::run_of(&self.node, w, i).is_some_and(|r| !r.cmd.trim().is_empty())
    }

    /// What B2 on entry `i` of page `w`'s outline sends, where the page
    /// says its entries send something (`data-apex-send`): the page's
    /// own to say, and not in the session's outline of it.
    fn page_sends(&self, w: FaceRef, i: usize) -> Option<String> {
        self.webs.said(w)?.heads.get(i)?.send.clone()
    }

    /// What was asked at entry `i` of body `w`'s outline, when `w` is a
    /// document and the entry is in a prompt of it (a conversation's
    /// turn): the prompt's text, as the user wrote it (`asked_at`).
    fn outline_asked(&self, w: FaceRef, i: usize) -> Option<String> {
        if !self.node.pane(w).is_some_and(|x| x.doc) {
            return None;
        }
        let entry = apex_server::outline::of(&self.node, w, 0)?.get(i)?.at;
        let apex_server::outline::At::Text(at) = entry else { return None };
        let text = self.text_of(w.view())?.to_string();
        asked_at(&text, at)
    }

    /// B2 on entry `i` of body `w`'s outline, let go: Send, as B2 means
    /// everywhere -- a command run again, typed to its shell (`run_again`:
    /// a terminal's typed, win's sent as its Send does); an agent's turn,
    /// what was asked, sent to the agent again (`Send TEXT` in its face,
    /// the strip's draft left). Then the window at its end, where it goes
    /// on, and the row blinking before the outline goes.
    pub fn outline_send(&mut self, w: FaceRef, i: usize, cx: &mut Context<Self>) {
        let send = self.page_sends(w, i).or_else(|| self.outline_asked(w, i));
        match send {
            // (the conversation scrolls its page to the end itself)
            Some(text) => self.execute(w.ctx(), &format!("Send {text}"), cx),
            None => {
                self.run_again(w, i, cx);
                // a face's line: the body under it is where it runs
                let at = self.run_home(w, i).map_or(w, |(base, _)| base);
                self.outline_to_end(at);
            }
        }
        self.outline.sent = Some((i, std::time::Instant::now()));
        cx.notify();
    }

    /// A button down on entry `i`'s row in body `w`'s outline, the
    /// pointer at `y` (`press`). B3 goes there, as the Outline face has it -- or,
    /// with B2 down, takes B2 back, as acme's B2 B3 does; B2 is Send, as
    /// everywhere: down here, sent when let go here (`outline_row_up`).
    /// B1 is the list's own: on the scrub list it opens the whole
    /// outline, pinned, this row under the pointer and chosen; there it
    /// chooses a row and does nothing more (and, held, B2 with it
    /// takes the entry and B3 after puts back what that cut, as on its
    /// mark in the lane: `outline_take`).
    fn outline_row_down(&mut self, w: FaceRef, i: usize, b: MouseButton, y: Pixels, window: &mut gpui::Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let o = &self.outline;
        let held = o.b1 == Some(i);
        let what = if puts_back(b, o.b1.is_some(), o.b12) { Press::PutBack } else { press(b, o.whole, held, o.b2.is_some(), self.outline_sendable(w, i), o.sent.is_some()) };
        if b == MouseButton::Middle && held {
            self.outline.b12 = true;
        }
        match what {
            Press::Expand => {
                self.outline_expand(i, y, window, cx);
                (self.outline.b1, self.outline.b12, self.outline.b1_opened) = (Some(i), false, true);
            }
            Press::Choose => (self.outline.near, self.outline.b1, self.outline.b12, self.outline.b1_opened) = (Some(i), Some(i), false, false),
            Press::PutBack => {
                (self.outline.b2, self.outline.b12) = (None, false);
                self.outline_put_back(w, cx);
                // the whole outline that B1 opened from the scrub list
                // for this chord is put away again, once the row has
                // said it was copied
                if self.outline.b1_opened {
                    self.outline.b1_opened = false;
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(crate::shimmer::LAST).await;
                        let _ = cx.update(|cx| {
                            let _ = this.update(cx, |acme, cx| {
                                if acme.outline.open == Some(w) && acme.outline.whole {
                                    acme.outline_close();
                                    cx.notify();
                                }
                            });
                        });
                    })
                    .detach();
                }
            }
            Press::Go { away } => {
                self.outline_go(w, i);
                if away {
                    self.outline_close();
                }
            }
            Press::TakeBack => self.outline.b2 = None,
            Press::Take => self.outline_take(w, i, true, cx),
            Press::Arm => self.outline.b2 = Some(i),
            Press::Nothing => {}
        }
        cx.notify();
    }

    /// The scrub list opened into the whole outline, row `i` chosen and
    /// at `y`, under the pointer (`placed`). It is pinned: it stays
    /// without the pointer, until escape, a press elsewhere, or a row
    /// gone to. Its field is empty and has the keys (`has_field`).
    fn outline_expand(&mut self, i: usize, y: Pixels, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let Some(toc) = self.outline_toc() else { return };
        let n = toc.heads.len();
        self.outline.wide = outline_width(&toc, window);
        let pane = self.outline_pane();
        let (top, off) = placed(n, i, y, head_of(&toc), self.outline.window_h, pane);
        self.outline.top = top;
        self.outline.scroll.set_offset(point(px(0.), -off));
        (self.outline.whole, self.outline.near, self.outline.hold, self.outline.hover) = (true, Some(i), Hold::Gone, None);
        self.outline.panel_at.set(None);
        // what was typed here last, selected, and the rows narrowed by
        // it: the row chosen stays if it is among them, else the best is
        let before = self.outline.open.and_then(|w| self.outline.remembered.of(w));
        let narrowed = before.is_some();
        self.outline.filter = recalled(before);
        self.outline.caret_since = Some(Instant::now());
        self.outline_narrow(false);
        if narrowed {
            self.outline.scroll.set_offset(point(px(0.), px(0.)));
            self.outline_show_chosen();
        }
        self.outline_blink(cx);
    }

    /// The body the outline that is out is of, its top and its foot:
    /// what the whole outline is no taller than, and is put over.
    fn outline_pane(&self) -> (Pixels, Pixels) {
        self.outline.bar.map_or((px(0.), self.outline.window_h), |b| (b.top(), b.bottom()))
    }

    /// The lane of body `w`, if it has an outline in it (one its lane
    /// has drawn): what its lists stand beside, the pointer there or not.
    fn outline_bar_of(&self, w: FaceRef) -> Option<Bounds<Pixels>> {
        self.outline_kept.get(&w)?.toc.as_ref()?;
        if let Some(b) = self.web_bars.get(&w) {
            return Some(*b);
        }
        if let Some(l) = self.term_layouts.get(&w.window).filter(|_| w.face.is_none()) {
            return Some(Bounds::new(l.scrollbar.origin, gpui::size(l.scrollbar.size.width, l.bounds.size.height)));
        }
        let l = self.layouts.get(&w.view())?;
        Some(Bounds::new(l.bounds.origin, gpui::size(px(crate::text_element::LANE), l.bounds.size.height)))
    }

    /// ⌘K (`recall`): the whole outline of the window the keys are in,
    /// pinned, as B1 on the scrub list opens it -- beside that window's
    /// lane, the stop the view is at chosen and level with its place
    /// there, the field with the keys. The pointer is not asked where it
    /// is, nor moved. Again, it is put away. No window, or one with no
    /// outline: a beep.
    pub fn outline_recall(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let subject = self.subject(window, cx).window.map(|w| self.node.shown(w));
        let bar = subject.and_then(|w| self.outline_bar_of(w));
        match (recall(subject, bar.is_some(), self.outline.open.filter(|_| self.outline.whole)), subject.zip(bar)) {
            (Recall::Open, Some((w, bar))) => {
                // one list at a time: a picker that is up gives way
                (self.selector, self.commands, self.finder) = (None, None, None);
                self.close_quick(cx);
                self.outline_close();
                let size = window.viewport_size();
                let Some(kept) = self.outline_kept.get(&w) else { return };
                let Some(toc) = kept.toc.clone() else { return };
                let i = toc.current(self.outline_scroll(w)).unwrap_or(0);
                let y = bar.top() + px(kept.last.places.get(i).map_or(0., |p| p.0));
                (self.outline.left, self.outline.room) = side(bar, size.width, outline_width(&toc, window));
                (self.outline.open, self.outline.bar, self.outline.window_h) = (Some(w), Some(bar), size.height);
                self.outline_expand(i, y, window, cx);
            }
            (Recall::Close, _) => self.outline_close(),
            _ => crate::attention::beep(),
        }
        cx.notify();
    }

    /// The field's × : the field emptied, what was remembered of it
    /// forgotten, and the list left up, whole again.
    fn outline_clear(&mut self, cx: &mut Context<Self>) {
        cx.stop_propagation();
        self.outline.filter.clear();
        self.outline.caret_since = Some(Instant::now());
        self.outline_narrow(true);
        cx.notify();
    }

    /// The outline that is out, as its lane keeps it (`lane_marks`):
    /// what the lists are drawn from and the field narrows, gathered
    /// when the outline changed and not for a frame or a key.
    fn outline_toc(&self) -> Option<Rc<Toc>> {
        self.outline_kept.get(&self.outline.open?)?.toc.clone()
    }

    /// The whole outline's rows made for what is in its field
    /// (`narrow`). `typed`: the field changed, so the best match is
    /// chosen and the list shows it; else (the outline itself changed
    /// under the list) the row chosen stays while it is still shown.
    pub fn outline_narrow(&mut self, typed: bool) {
        let Some(toc) = self.outline_toc() else { return };
        let (rows, best) = narrow(toc.heads.iter().map(|h| (h.level, h.title.as_str())), &self.outline.filter);
        self.outline.rows_of = self.outline.open.and_then(|w| self.outline_kept.get(&w)).map_or(0, |k| k.what);
        self.outline.rows = rows;
        if typed {
            // what the field holds now is what is remembered: emptied,
            // by whatever means, nothing is
            if let Some(w) = self.outline.open {
                self.outline.remembered.note(w, &self.outline.filter);
            }
            self.outline.near = best.or(self.outline.near.filter(|_| self.outline.filter.trim().is_empty()));
            self.outline.scroll.set_offset(point(px(0.), px(0.)));
            self.outline_show_chosen();
        } else if self.outline.near.is_some_and(|n| !self.outline.rows.iter().any(|r| r.0 == n)) {
            self.outline.near = best;
        }
    }

    /// The whole outline's list scrolled to have the row chosen in view.
    fn outline_show_chosen(&mut self) {
        if let Some(k) = self.outline.near.and_then(|n| self.outline.rows.iter().position(|r| r.0 == n)) {
            self.outline.scroll.scroll_to_item(k);
        }
    }

    /// The field's caret blinking while the whole outline is out: a
    /// draw a blink, as the finder's.
    fn outline_blink(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.outline.blinking, true) {
            return;
        }
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(crate::shell::BLINK).await;
            let on = this.update(cx, |acme, cx| {
                acme.outline.blinking = acme.outline.whole;
                cx.notify();
                acme.outline.whole
            });
            if !on.unwrap_or(false) {
                break;
            }
        })
        .detach();
    }

    /// The outline's lists put away.
    /// A button went down in a lane, to scroll by it (acme's B1, B2 or
    /// B3 there): the outline's lists go at once, the pinned one too --
    /// the press says what the pointer came for -- and none comes out
    /// under the pointer until it has left the lane (`quiet_still`).
    pub fn outline_scrolled(&mut self) {
        if self.outline.open.is_some() {
            self.outline_close();
        }
        self.outline.scrolling = true;
    }

    pub fn outline_close(&mut self) {
        let o = &mut self.outline;
        (o.open, o.whole, o.near, o.hover, o.b2, o.b1, o.sent, o.hold) = (None, false, None, None, None, None, None, Hold::Gone);
        (o.b12, o.b1_opened, o.beside, o.end) = (false, false, false, None);
        o.scrub = Scrub::default();
        o.panel_at.set(None);
        o.filter.clear();
        o.rows.clear();
    }

    /// Is an outline's row what the user is pointing at: the whole
    /// outline out, or the pointer in a lane or on its scrub list with
    /// a row chosen there.
    pub fn outline_points(&self) -> bool {
        let o = &self.outline;
        o.open.is_some() && (o.whole || (matches!(o.hold, Hold::Lane | Hold::List) && o.near.is_some()))
    }

    /// ⌘⇧C while an outline's row is pointed at (`outline_points`): a
    /// reference to the chosen row, as a section of its window (`NAME:@ID`), into the snarf
    /// buffer and onto the clipboard. Every row is a section now that
    /// every outline is one a provider said; with no row chosen the
    /// key beeps.
    pub fn outline_addr(&mut self) {
        // (the whole outline's rows are those its field has narrowed
        // them to; the scrub list has every stop)
        let chosen = self.outline.open.zip(self.outline.near.filter(|n| !self.outline.whole || self.outline.rows.iter().any(|r| r.0 == *n)));
        match chosen.and_then(|(w, i)| row_reference(&self.node, w, i).map(|r| (w, i, r))) {
            Some((w, i, r)) => {
                self.snarf_text(r);
                self.copied_at(crate::shimmer::Where::Row(w, i));
            }
            None => crate::attention::beep(),
        }
    }

    /// A key while the whole outline is out, pinned (`key`): escape
    /// puts it away; the arrows choose the matching row before or after,
    /// kept in view (`step`); return goes to the one chosen, as B3 on it
    /// does, and puts the list away -- with nothing matching it does
    /// nothing; any other is the field's, and what it types narrows the
    /// rows (`outline_narrow`).
    pub fn outline_key(&mut self, k: &str, ch: Option<&str>, mods: &gpui::Modifiers, cx: &mut Context<Self>) {
        let Some(w) = self.outline.open else { return };
        self.outline.caret_since = Some(Instant::now());
        match key(k, mods) {
            Key::Close => self.outline_close(),
            Key::Go => {
                let Some(i) = self.outline.near.filter(|n| self.outline.rows.iter().any(|r| r.0 == *n)) else { return };
                self.outline_go(w, i);
                self.outline_close();
            }
            Key::Send => {
                let Some(i) = self.outline.near.filter(|n| self.outline.rows.iter().any(|r| r.0 == *n)) else { return };
                // (what B2 let go on its row does, its blink and all;
                // a row with nothing to send: the key has nothing to do)
                if self.outline_sendable(w, i) {
                    self.outline_send(w, i, cx);
                } else {
                    crate::attention::beep();
                }
            }
            Key::Move(m) => {
                let page = (f32::from(tall(self.outline.rows.len(), 0., self.outline.window_h, self.outline_pane())) / ROW) as usize;
                self.outline.near = step(&self.outline.rows, self.outline.near, m, page.saturating_sub(2)).or(self.outline.near);
                self.outline_show_chosen();
            }
            Key::Field => {
                if self.outline.filter.key(k, ch, mods) == crate::field::Edited::Changed {
                    self.outline_narrow(true);
                }
            }
        }
        cx.notify();
    }

    /// A button let go on entry `i`'s row: B2 down on it, sent.
    fn outline_row_up(&mut self, w: FaceRef, i: usize, cx: &mut Context<Self>) {
        if self.outline.b2 == Some(i) {
            cx.stop_propagation();
            self.outline.b2 = None;
            self.outline_send(w, i, cx);
        }
        cx.notify();
    }

    /// Body `w` at its end, as End shows it: a terminal's screen, a
    /// text's end with room under it for what comes.
    fn outline_to_end(&mut self, w: FaceRef) {
        let Some(body) = self.node.pane(w).map(|x| x.body) else { return };
        match body {
            apex_core::Body::Term(t) => {
                let Some(term) = self.node.state.terms.get(&t) else { return };
                let (top, last) = (term.top, term.total.saturating_sub(term.rows as u64));
                if last > top {
                    self.term_scroll(t, (last - top) as isize);
                }
            }
            apex_core::Body::Text(_) => {
                let v = w.view();
                if let Some(n) = self.text_of(v).map(|t| t.len()) {
                    let quarters = if self.node.live_of(w) { 3 } else { 1 };
                    self.show_at.insert(v, (n, quarters));
                }
                self.after();
            }
            apex_core::Body::Page(_) => {}
        }
    }

    /// Each frame: a row sent, once its blink is over, takes the outline
    /// with it; drawn again until then. And an outline whose window has
    /// gone goes too.
    pub fn outline_settle(&mut self, window: &mut gpui::Window) {
        // (its body gone, or no longer the one drawn in its window's
        // place: another face put on over it, or the one looked under
        // let go)
        let drawn = |w: FaceRef| self.node.shown(w.window) == w || self.peeked().is_some_and(|(_, under)| under == w);
        if self.outline.open.is_some_and(|w| self.node.pane(w).is_none() || !drawn(w)) {
            self.outline_close();
        }
        // what was typed in a window that has gone, gone with it
        let node = &self.node;
        self.outline.remembered.keep(|w| node.pane(w).is_some());
        // an outline that is no more (its tool gone) takes its lists
        if self.outline.open.is_some() && self.outline_toc().is_none() {
            self.outline_close();
        }
        // the outline another under its whole list (a command more):
        // its rows made for it, what is typed kept
        if self.outline.whole && self.outline.open.and_then(|w| self.outline_kept.get(&w)).is_some_and(|k| k.what != self.outline.rows_of) {
            self.outline_narrow(false);
        }
        let Some((_, at)) = self.outline.sent else { return };
        if crate::app::ran_fade(at.elapsed()).is_some() {
            window.request_animation_frame();
            return;
        }
        self.outline_close();
    }

    /// The scrollbar a pointer at `pos` is in, of a window with an
    /// outline (one its lane has drawn: `lane_marks`): a page's, a
    /// text's, a terminal's. The lane for the body's whole height.
    fn outline_bar_at(&self, pos: Point<Pixels>) -> Option<(FaceRef, Bounds<Pixels>)> {
        let has = |w: &FaceRef| self.outline_kept.get(w).is_some_and(|k| k.toc.is_some());
        if let Some((w, b)) = self.web_bars.iter().find(|(w, b)| b.contains(&pos) && has(w)) {
            return Some((*w, *b));
        }
        if let Some(found) = self.layouts.iter().find_map(|(v, l)| match (v, l.scrollbar) {
            (v, Some(bar)) if v.is_body() && bar.contains(&pos) => v.face().filter(has).map(|w| (w, Bounds::new(bar.origin, gpui::size(bar.size.width, l.bounds.size.height)))),
            _ => None,
        }) {
            return Some(found);
        }
        self.term_layouts.iter().map(|(w, l)| (FaceRef::body(*w), l)).find_map(|(w, l)| (l.scrollbar.contains(&pos) && has(&w)).then(|| (w, Bounds::new(l.scrollbar.origin, gpui::size(l.scrollbar.size.width, l.bounds.size.height)))))
    }

    /// The pointer moved to `pos`. In the lane of a window with an
    /// outline it scrubs: the stop nearest its height is chosen
    /// (`lane::nearest`, by the lane as it was last drawn) and the scrub
    /// list is out beside it, level with that stop (`scrub`). On the
    /// list the rows keep still and the row under the pointer is the
    /// chosen one. Off both, the list has its grace (`hold`), one timer
    /// and no frames. The whole outline, pinned, is not the pointer's
    /// to move or to put away.
    pub fn outline_hover(&mut self, pos: Point<Pixels>, win: &mut gpui::Window, cx: &mut Context<Self>) {
        if crate::theme::outline_beside() {
            return self.outline_hover_beside(pos, win, cx);
        }
        let window = win.viewport_size();
        self.outline.window_h = window.height;
        if self.outline.whole {
            return;
        }
        let was = (self.outline.open, self.outline.near, self.outline.hold);
        // a button held from elsewhere -- a sweep, a drag, a chord --
        // that takes the pointer through a lane is not the pointer come
        // to the outline: no list is brought out by it (one out already
        // is as it was, and has its grace)
        let in_bar = self.outline_bar_at(pos).filter(|_| self.outline.open.is_some() || !self.held_any());
        // scrolled by the lane: quiet while the pointer stays in it
        if self.outline.scrolling {
            self.outline.scrolling = quiet_still(true, in_bar.is_some());
            if self.outline.scrolling {
                return;
            }
        }
        let at = match (in_bar, self.outline.bar) {
            (Some(_), _) => Where::Lane,
            (None, Some(bar)) if self.outline.open.is_some() => whereabouts(pos, bar, self.outline.panel_at.get()),
            _ => Where::Away,
        };
        let now = Instant::now();
        self.outline.hold = hold(self.outline.hold, at, now);
        match (self.outline.hold, in_bar) {
            (Hold::Lane, Some((w, bar))) => {
                let kept = self.outline_kept.get(&w);
                let places = kept.map(|k| k.last.places.clone()).unwrap_or_default();
                let near = crate::lane::nearest(&places, f32::from(pos.y - bar.top()));
                if let Some(toc) = kept.and_then(|k| k.toc.as_ref()) {
                    (self.outline.left, self.outline.room) = side(bar, window.width, widest(toc));
                }
                (self.outline.open, self.outline.bar, self.outline.near) = (Some(w), Some(bar), near);
                match near {
                    Some(i) => self.outline.scrub = scrub(places.len(), i, f32::from(bar.top()) + places[i].0, f32::from(window.height)),
                    None => self.outline.hold = Hold::Gone,
                }
            }
            (Hold::List, _) if at == Where::List => {
                self.outline.near = self.outline.scrub.row_at(f32::from(pos.y));
                // off the row B2 went down on: not sent
                if self.outline.b2.is_some() && self.outline.b2 != self.outline.near {
                    self.outline.b2 = None;
                }
            }
            _ => {}
        }
        match self.outline.hold {
            Hold::Gone if self.outline.open.is_some() && self.outline.sent.is_none() => self.outline_close(),
            // the grace's one timer: when it is over the list goes, if
            // the pointer has not come back
            Hold::Leaving(until) if was.2 != Hold::Leaving(until) => self.outline_grace(until, cx),
            _ => {}
        }
        if was != (self.outline.open, self.outline.near, self.outline.hold) {
            cx.notify();
        }
    }

    /// The grace's one timer, to `until`.
    fn outline_grace(&mut self, until: Instant, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(until.saturating_duration_since(Instant::now())).await;
            let _ = this.update(cx, |acme, cx| {
                if acme.outline_lapse(Instant::now()) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The pointer moved to `pos`, the outlines' marks beside their
    /// lines (`theme::outline_beside`). A stop beside its line needs no
    /// list -- its line is there to be read: the pointer on one
    /// (`lane::over`) has it chosen, in the accent, and what more it
    /// says in a tag by it (`outline_tag`). A lane's end holds lines
    /// that are not there: the pointer staying on one (`DWELL`) brings
    /// the scrub list (`outline_dwelt`), which stays while the pointer
    /// is on the end, on the list or between them, and a moment after
    /// (`hold`); on the list the row under the pointer is the chosen
    /// one, as ever. The whole outline is not the pointer's.
    fn outline_hover_beside(&mut self, pos: Point<Pixels>, window: &mut gpui::Window, cx: &mut Context<Self>) {
        use crate::lane::Over;
        let size = window.viewport_size();
        self.outline.window_h = size.height;
        if self.outline.whole {
            return;
        }
        let was = (self.outline.open, self.outline.near, self.outline.hold, self.outline.whole);
        let in_bar = self.outline_bar_at(pos).filter(|_| self.outline.open.is_some() || !self.held_any());
        // scrolled by the lane: its stacks are quiet while the pointer
        // stays in it (a stop's tag is in nobody's way)
        if self.outline.scrolling {
            self.outline.scrolling = quiet_still(true, in_bar.is_some());
        }
        let over = in_bar.and_then(|(w, bar)| {
            let k = self.outline_kept.get(&w)?;
            Some((w, bar, crate::lane::over(&k.glide.at, f32::from(pos.y - bar.top()), f32::from(bar.size.height))))
        });
        match over {
            Some((w, bar, Over::Dot(i))) => {
                self.outline.dwell = None;
                if self.outline.end.is_some() {
                    self.outline_close();
                }
                (self.outline.left, self.outline.room) = side(bar, size.width, SCRUB_W);
                (self.outline.open, self.outline.bar, self.outline.near, self.outline.hold, self.outline.beside) = (Some(w), Some(bar), Some(i), Hold::Lane, true);
            }
            // (on the end its list is out for: the list as it is)
            Some((w, _, Over::Stack { top })) if self.outline.open == Some(w) && self.outline.end == Some(top) => self.outline.hold = Hold::Lane,
            Some((w, _, Over::Stack { top })) if !self.outline.scrolling && !self.has_field() => {
                if self.outline.open.is_some() {
                    self.outline_close();
                }
                if self.outline.dwell.map(|d| (d.0, d.1)) != Some((w, top)) {
                    let since = Instant::now();
                    self.outline.dwell = Some((w, top, since));
                    cx.spawn_in(window, async move |this, cx| {
                        cx.background_executor().timer(DWELL).await;
                        let _ = this.update_in(cx, |acme, window, cx| acme.outline_dwelt((w, top, since), window, cx));
                    })
                    .detach();
                }
            }
            // off the end with its list out: on the list, on the way to
            // it, or away, with the list's grace (elsewhere in the lane
            // is away: it is the end's list, not the lane's)
            _ if self.outline.end.is_some() => {
                self.outline.dwell = None;
                let at = match self.outline.bar {
                    Some(bar) if in_bar.is_none() => whereabouts(pos, bar, self.outline.panel_at.get()),
                    _ => Where::Away,
                };
                self.outline.hold = hold(self.outline.hold, at, Instant::now());
                match self.outline.hold {
                    Hold::List if at == Where::List => {
                        self.outline.near = self.outline.scrub.row_at(f32::from(pos.y));
                        // off the row B2 went down on: not sent
                        if self.outline.b2.is_some() && self.outline.b2 != self.outline.near {
                            self.outline.b2 = None;
                        }
                    }
                    Hold::Gone if self.outline.sent.is_none() => self.outline_close(),
                    Hold::Leaving(until) if was.2 != Hold::Leaving(until) => self.outline_grace(until, cx),
                    _ => {}
                }
            }
            _ => {
                self.outline.dwell = None;
                if self.outline.open.is_some() {
                    self.outline_close();
                }
            }
        }
        if was != (self.outline.open, self.outline.near, self.outline.hold, self.outline.whole) {
            cx.notify();
        }
    }

    /// The pointer has been on a lane's end for `DWELL` (`dwell`, as it
    /// was when the wait began: a pointer that left, or went to the
    /// other end, began another): the scrub list, beside the lane, its
    /// middle row the first stop out of view that way (`lane::front`)
    /// and level with the pointer.
    fn outline_dwelt(&mut self, dwell: (FaceRef, bool, Instant), window: &mut gpui::Window, cx: &mut Context<Self>) {
        if self.outline.dwell != Some(dwell) || self.outline.whole || self.has_field() || self.held_any() {
            return;
        }
        self.outline.dwell = None;
        let (w, top, _) = dwell;
        let (Some(bar), Some(kept)) = (self.outline_bar_of(w), self.outline_kept.get(&w)) else { return };
        let Some(wide) = kept.toc.as_ref().map(|t| widest(t)) else { return };
        let Some(i) = crate::lane::front(&kept.glide.at, top, f32::from(bar.size.height)) else { return };
        let n = kept.glide.at.len();
        let size = window.viewport_size();
        let y = self.pointer(window).y;
        self.outline_close();
        (self.outline.left, self.outline.room) = side(bar, size.width, wide);
        (self.outline.open, self.outline.bar, self.outline.window_h) = (Some(w), Some(bar), size.height);
        (self.outline.near, self.outline.hold, self.outline.end) = (Some(i), Hold::Lane, Some(top));
        self.outline.scrub = scrub(n, i, f32::from(y), f32::from(size.height));
        cx.notify();
    }

    /// Do the keys go to the whole outline: it is out.
    pub fn outline_keys(&self) -> bool {
        self.outline.whole
    }

    /// A button up at `pos` with B2 down on a stop: on that stop
    /// still, it is sent (`outline_send`). Whether B2 was.
    pub fn outline_dot_up(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some((w, i)) = self.outline.dot2.take() else { return false };
        if self.outline_dot_at(pos) == Some((w, i)) {
            self.outline_send(w, i, cx);
        }
        cx.notify();
        true
    }

    /// The stop beside its line that `pos` is on, in a lane.
    fn outline_dot_at(&self, pos: Point<Pixels>) -> Option<(FaceRef, usize)> {
        let (w, bar) = self.outline_bar_at(pos)?;
        match crate::lane::over(&self.outline_kept.get(&w)?.glide.at, f32::from(pos.y - bar.top()), f32::from(bar.size.height)) {
            crate::lane::Over::Dot(i) => Some((w, i)),
            _ => None,
        }
    }

    /// Entry `i` of body `w` selected, all of it: a command with what
    /// it printed, a heading with what is under it, a function. Whether
    /// it could be (a page's text is not here, nor a PDF's).
    fn outline_select(&mut self, w: FaceRef, i: usize) -> bool {
        if self.node.is_bytes(w) || self.node.pane(w).is_none_or(|x| x.is_page()) {
            return false;
        }
        if self.run_state(w, i).is_some() {
            self.run_select(w, i);
            return true;
        }
        let Some((q0, q1)) = self.node.sections(w).sections.get(i).map(|s| (s.start, s.end)) else { return false };
        let _ = self.node.select(&mut self.log, w.view(), q0, q1);
        self.node.seltext = Some(w.view());
        self.sync();
        true
    }

    /// B2 with B1 held on entry `i` of body `w`'s outline (`take`), the
    /// same wherever the entry is pressed and whatever it is of: with
    /// shift a reference to it, which pulses; else its text, selected
    /// and cut as a sweep's B2 cuts -- or copied, where the text is only
    /// read (a terminal, a document, a lens), the band of light over
    /// it. `row`: it was pressed in a list, and its row there says so.
    pub fn outline_take(&mut self, w: FaceRef, i: usize, row: bool, cx: &mut Context<Self>) {
        // a face's line stands for a command in the body under it: its
        // text is there, and is copied from there
        let away = self.run_home(w, i).is_some();
        let text = away || !(self.node.is_bytes(w) || self.node.pane(w).is_none_or(|x| x.is_page()));
        match take(self.shift_held(), text) {
            Take::Reference => match row_reference(&self.node, w, i) {
                Some(r) => {
                    self.snarf_text(r);
                    if !row {
                        self.outline_select(w, i);
                    }
                    self.outline_took(w, i, row, true);
                }
                None => crate::attention::beep(),
            },
            Take::Text if away || matches!(self.node.pane(w).map(|x| x.body), Some(apex_core::Body::Term(_))) => {
                if !away {
                    self.outline_select(w, i);
                }
                self.run_act(w, i, crate::runs::RunAct::Copy, cx);
                self.outline_took(w, i, row, false);
            }
            Take::Text => {
                if !self.outline_select(w, i) {
                    return crate::attention::beep();
                }
                let _ = self.node.mark(&mut self.log, w.view());
                self.chord_cut(w.view(), cx);
                self.after();
                // (in a list the text may be out of sight: the row says it)
                if row {
                    self.outline_took(w, i, true, false);
                }
            }
            Take::Nothing => crate::attention::beep(),
        }
    }

    /// B3 after `outline_take`, B1 held still: what was cut from body
    /// `w` is put back, selected, which makes of the three acme's copy.
    /// Nothing, where nothing was cut.
    pub fn outline_put_back(&mut self, w: FaceRef, cx: &mut Context<Self>) {
        if self.cut_by_chord() {
            let _ = self.node.mark(&mut self.log, w.view());
            self.chord_paste(w.view(), cx);
            self.after();
        }
    }

    /// Entry `i` of body `w` says it was taken: its row in the list, or
    /// what is selected of it in the body; pulsed for a reference
    /// (`refer`), crossed by the band for its text.
    fn outline_took(&mut self, w: FaceRef, i: usize, row: bool, refer: bool) {
        if row {
            self.copied_at(crate::shimmer::Where::Row(w, i));
        } else {
            self.outline_dot_lit(w);
        }
        crate::shimmer::set_pulsed(refer);
    }

    /// What is selected in body `w` says it was copied (`shimmer`).
    fn outline_dot_lit(&mut self, w: FaceRef) {
        if let Some((win, a, b)) = self.term_sel.filter(|s| s.0 == w.window) {
            self.copied_at(crate::shimmer::Where::Term(win, a, b));
        } else if let Some((q0, q1)) = self.node.selection(w.view()).ok().filter(|(q0, q1)| q0 < q1).filter(|_| !self.node.pane(w).is_none_or(|x| x.is_page())) {
            self.copied_at(crate::shimmer::Where::Text(w.view(), q0, q1));
        } else {
            // (nothing of it selected here -- a page's, a PDF's: the
            // window's tag says it)
            self.copied_at(crate::shimmer::Where::Bar(w.window));
        }
    }

    /// A button down at `pos`, the marks beside their lines. A lane's
    /// buttons scroll, as acme's do, but for B1 on a stop beside its
    /// the buttons on a stop beside its line, which are what they are on
    /// its row: B1 selects what the stop is of (`outline_select`), and
    /// held, has the chords a sweep has -- B2 takes it, cut where its
    /// text can be and copied where not, and B3 after B2 puts back what
    /// was cut (1-2-3, a copy); with shift B2 takes a reference to it
    /// (`outline_take`). That is so whatever the window is: a stop with
    /// no text here (a page's, a PDF's) selects nothing, and has only
    /// the reference. B2 alone sends it (a command run again, a prompt
    /// asked again) when let go there, and B3 takes that back; B3 on a
    /// command opens it. A stop with nothing to send, and B3 on one
    /// that is no command, scroll. True when the press was a stop's.
    pub fn outline_dot_down(&mut self, pos: Point<Pixels>, button: MouseButton, cx: &mut Context<Self>) -> bool {
        if !crate::theme::outline_beside() {
            return false;
        }
        if let Some((w, i)) = self.outline.dot {
            match button {
                MouseButton::Middle => {
                    self.outline.dot12 = true;
                    self.outline_take(w, i, false, cx);
                    cx.notify();
                    return true;
                }
                MouseButton::Right if self.outline.dot12 => {
                    self.outline.dot12 = false;
                    self.outline_put_back(w, cx);
                    cx.notify();
                    return true;
                }
                _ => {}
            }
        }
        // B3 with B2 down on a stop: B2 taken back
        if button == MouseButton::Right && self.outline.dot2.take().is_some() {
            cx.notify();
            return true;
        }
        if self.outline.whole {
            return false;
        }
        let Some((w, i)) = self.outline_dot_at(pos) else { return false };
        match button {
            MouseButton::Left => {}
            // B2 is Send, as on its row: down here, sent when let go here
            MouseButton::Middle if self.outline_sendable(w, i) && self.outline.sent.is_none() => {
                self.outline.dot2 = Some((w, i));
                cx.notify();
                return true;
            }
            // B3 on a command opens it, as on its own dot
            MouseButton::Right if self.run_state(w, i).is_some() => {
                self.run_act(w, i, crate::runs::RunAct::Open, cx);
                cx.notify();
                return true;
            }
            _ => return false,
        }
        // (a page's stop, a PDF's: nothing here to select, and the
        // chords are its still)
        self.outline_select(w, i);
        (self.outline.dot, self.outline.dot12) = (Some((w, i)), false);
        cx.notify();
        true
    }

    /// The grace over at `now`, the pointer not back in the lane or on
    /// the list: the scrub list goes. Whether it did.
    fn outline_lapse(&mut self, now: Instant) -> bool {
        let leaving = matches!(self.outline.hold, Hold::Leaving(_));
        if self.outline_keys() || self.outline.sent.is_some() || !leaving || hold(self.outline.hold, Where::Away, now) != Hold::Gone {
            return false;
        }
        self.outline_close();
        true
    }

    /// The outline's list beside the lane of the window whose it is:
    /// the scrub list (`outline_scrub`), or, opened from it, the whole
    /// outline: a stop a row, indented by level, the one chosen in B3's
    /// colours (B3 goes), the one the view is at with the accent's
    /// circle it has in the lane.
    pub fn outline_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let w = self.outline.open?;
        let bar = self.outline.bar?;
        let toc = self.outline_toc()?;
        if !self.outline.whole {
            if self.outline.beside {
                return self.outline_tag(w, bar, &toc);
            }
            return self.outline_scrub(w, bar, &toc, cx);
        }
        // marks beside their lines: which stops are beside a line in
        // view, to be told from those that are not
        let seen: Vec<bool> = if crate::theme::outline_beside() { self.outline_kept.get(&w).map(|k| k.glide.at.iter().map(|a| !crate::lane::stacked(a.1)).collect()).unwrap_or_default() } else { Vec::new() };
        let pinned = self.outline_keys();
        let current = toc.current(self.outline_scroll(w));
        let t = crate::theme::theme();
        let at = self.outline.panel_at.clone();
        // a first level is a title over what is under it, bold, only
        // when there is something under it: a flat list (an agent's
        // turns, a terminal's commands) is all of a kind, none bold
        let nested = toc.heads.iter().any(|h| h.level > 1);
        let rows: Vec<_> = self.outline.rows.iter().filter_map(|&(i, matches)| {
            let h = toc.heads.get(i)?;
            let here = current == Some(i);
            let row = div()
                .id(("toc", i))
                .relative()
                .flex_none()
                .h(px(ROW))
                .flex()
                .items_center()
                .pl(px(12.))
                .pr(px(8.))
                .rounded(px(crate::shell::POPOVER_ROW_R))
                .whitespace_nowrap()
                .overflow_hidden()
                .cursor_default()
                .when(h.level == 1 && nested, |d| d.font_weight(crate::fonts::weight(gpui::FontWeight::SEMIBOLD)))
                .child(div().flex_none().w(px(12. * (h.level.saturating_sub(1)) as f32)))
                // a heading kept over a match, not one itself: fainter
                .child(cropped(toc.listed(h), h.crop).when(!matches && self.outline.near != Some(i), |d| d.text_color(rgb(t.panel_dim))))
                // what more it says (a command's run), quieter, at the right
                .when_some(h.detail.clone(), |d, detail| d.child(div().flex_none().pl(px(10.)).text_size(px(12.)).font_weight(crate::fonts::weight(gpui::FontWeight::NORMAL)).text_color(rgb(if h.failed { t.text } else { t.panel_dim })).child(detail)))
                // a command's dot: the command's own buttons, as by its prompt
                .children(self.dot_view(w, i, cx).map(|d| d.ml(px(6.))))
                .on_hover(cx.listener(move |acme, over: &bool, _, cx| {
                    if *over {
                        acme.outline.hover = Some(i);
                    } else {
                        if acme.outline.hover == Some(i) {
                            acme.outline.hover = None;
                        }
                        // off the row with B2 down: not sent
                        if acme.outline.b2 == Some(i) {
                            acme.outline.b2 = None;
                            cx.notify();
                        }
                    }
                }));
            let row = self.outline_row(row, w, i, ROW, cx);
            // the stop the view is at: the accent's circle, as in the lane,
            // beside where a chosen row's bar is
            let row = row.when(here, |d| d.child(div().absolute().left(px(6.5)).top(px(ROW / 2. - 2.)).size(px(4.)).rounded_full().bg(rgb(t.accent))));
            // a stop whose line is in view: a rule down its row's left,
            // which with its neighbours' brackets what the window shows
            Some(row.when(seen.get(i) == Some(&true), |d| d.child(div().absolute().left(px(1.)).top(px(0.)).bottom(px(0.)).w(px(2.)).bg(rgb(crate::text_element::mix(t.panel_bg, t.panel_dim, 0.7))))))
        }).collect();
        // the field: a picker's, the keys its while the list is out
        let field = crate::shell::palette_field(crate::field::field_view(&self.outline.filter, pinned && self.outline.caret_since.is_none_or(crate::tagedit::caret_on), HINT, pinned))
            // its ×, while it holds something: quiet until the pointer
            // comes, as a tag's verbs are; B1 empties the field
            .when(clearable(&self.outline.filter), |d| {
                d.child(
                    div()
                        .id("toc-clear")
                        .flex_none()
                        .size(px(18.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(5.))
                        .cursor_default()
                        .text_color(rgb(t.panel_dim))
                        .hover(|s| s.bg(rgb(t.panel_hover)).text_color(rgb(t.panel_text)))
                        .child(crate::icons::glyph("Del", 12.))
                        .on_mouse_down(MouseButton::Left, cx.listener(|acme, _, _, cx| acme.outline_clear(cx))),
                )
            });
        let n = self.outline.rows.len();
        // the list scrolls in the panel; what marks where the panel is
        // (its hole in the page, `panel_at`) is the panel's, and stays
        let list = div()
            .id("toc-panel")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .track_scroll(&self.outline.scroll)
            .px(px(crate::shell::POPOVER_PAD))
            .pb(px(crate::shell::POPOVER_PAD))
            .children(rows)
            .when(n == 0, |d| d.child(crate::shell::empty(crate::shell::NOTHING)));
        // one width, whatever is typed (as the scrub list has one): the
        // one it opened at (`width`), which is its titles' only where
        // its provider asked for that, and then reckoned once. The
        // panel's top and its width stay, and it is shorter by the rows
        // that are gone. (It was as wide as
        // its titles made it, and held with something typed at the
        // width it was last drawn at -- measured inside its hairline,
        // so each drawing was a point narrower than the last, and a
        // recalled filter shrank it away as its caret blinked.)
        let panel = crate::shell::popover()
            .relative()
            .flex()
            .flex_col()
            .w(px(self.outline.wide).min(self.outline.room))
            .h(tall(n.max(1), head_of(&toc), self.outline.window_h, self.outline_pane()))
            .overflow_hidden()
            .child(self.overlay_mark_by(px(0.)))
            .child(gpui::canvas(move |b, _, _| at.set(Some(b)), |_, _, _, _| {}).absolute().top(px(0.)).left(px(0.)).size_full())
            .child(field)
            // what the titles share, said once: quiet, and by its end
            // where it is too long, which is nearest what it leads
            .children(toc.lead().map(|lead| div().flex_none().h(px(LEAD)).flex().items_start().pl(px(crate::shell::POPOVER_PAD + 12.)).pr(px(crate::shell::POPOVER_PAD + 8.)).text_size(px(11.5)).text_color(rgb(t.panel_dim)).whitespace_nowrap().child(cropped(lead, Crop::Start))))
            .child(list);
        Some(deferred(self.beside(bar, self.outline.top).child(crate::shell::fade_in("toc-panel", panel))).with_priority(2).into_any_element())
    }

    /// What more the stop the pointer is on says (a command's when and
    /// how long), in a tag: by the lane, over the stop's line and not
    /// on it -- under it at the lane's top. A stop that says no more
    /// has none: its line says what it is.
    fn outline_tag(&self, w: FaceRef, bar: Bounds<Pixels>, toc: &Toc) -> Option<AnyElement> {
        let i = self.outline.near?;
        let h = toc.heads.get(i)?;
        let detail = h.detail.clone()?;
        let y = self.outline_kept.get(&w)?.glide.at.get(i)?.0;
        let t = crate::theme::theme();
        let over = y - crate::lane::REACH - 2. - TAG_H;
        let top = if over < 0. { y + crate::lane::REACH + 2. } else { over };
        let tag = crate::shell::popover().h(px(TAG_H)).px(px(8.)).flex().items_center().whitespace_nowrap().text_size(px(TAG_TEXT)).text_color(rgb(if h.failed { t.text } else { t.panel_dim })).child(detail);
        Some(deferred(self.beside(bar, bar.top() + px(top)).child(tag)).with_priority(2).into_any_element())
    }

    /// The scrub list (`scrub`): the chosen stop's title its middle
    /// row, in a chosen row's colours, B3's -- B3 goes; its neighbours
    /// each step smaller and fainter (`FALL`). A row keeps what says
    /// what it is: a failed command its diamond, as in the lane, and
    /// the failed tone; a stop of the top level over deeper ones (a
    /// prompt over its tool calls) the accent's §; a command its dot.
    fn outline_scrub(&self, w: FaceRef, bar: Bounds<Pixels>, toc: &Toc, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = crate::theme::theme();
        let at = self.outline.panel_at.clone();
        let top = toc.heads.iter().map(|h| h.level).min()?;
        let nested = toc.heads.iter().any(|h| h.level > top);
        let rows: Vec<_> = self
            .outline
            .scrub
            .rows
            .iter()
            .filter_map(|r| {
                let (i, h) = (r.stop, toc.heads.get(r.stop)?);
                let (size, strength, high) = FALL[r.step];
                let picked = self.outline.near == Some(i);
                // the chosen row is read whatever its step: the pointer
                // on a neighbour brings it up to the full ink
                let faded = |ink: u32| crate::text_element::mix(t.panel_bg, ink, if picked { 1. } else { strength });
                let mark = if h.failed {
                    let ink = crate::text_element::rgb(faded(t.tone_failed));
                    let d = (size * 0.6).round();
                    Some(gpui::canvas(|_, _, _| {}, move |b, _, window, _| {
                        let (x, y, r) = (f32::from(b.center().x), f32::from(b.center().y), d / 2.);
                        crate::miniature::quad(window, [(x, y - r), (x + r, y), (x, y + r), (x - r, y)], ink);
                    }).flex_none().size(px(d)).into_any_element())
                } else if nested && h.level == top {
                    Some(div().flex_none().text_color(rgb(faded(t.accent))).child("§").into_any_element())
                } else {
                    None
                };
                let row = div()
                    .id(("scrub", i))
                    .relative()
                    .flex_none()
                    .h(px(high))
                    .flex()
                    .items_center()
                    .gap(px((size * 0.4).round()))
                    .pl(px(12.))
                    .pr(px(8.))
                    .rounded(px(crate::shell::POPOVER_ROW_R))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .cursor_default()
                    .text_size(px(size))
                    .children(mark)
                    .child(cropped(toc.listed(h), h.crop).when(!picked, |d| d.text_color(rgb(faded(if h.failed { t.tone_failed } else { t.panel_text })))))
                    .children(self.dot_view(w, i, cx).map(|d| d.opacity(if picked { 1. } else { strength })));
                Some(self.outline_row(row, w, i, high, cx))
            })
            .collect();
        let panel = crate::shell::popover()
            .relative()
            .flex()
            .flex_col()
            // one width, whatever its titles: it does not jump about as
            // the pointer scrubs
            .w(px(SCRUB_W).min(self.outline.room))
            .p(px(crate::shell::POPOVER_PAD))
            .child(self.overlay_mark_by(px(0.)))
            .child(gpui::canvas(move |b, _, _| at.set(Some(b)), |_, _, _, _| {}).absolute().top(px(0.)).left(px(0.)).size_full())
            .children(rows);
        Some(deferred(self.beside(bar, px(self.outline.scrub.top)).child(panel)).with_priority(2).into_any_element())
    }

    /// A row of either list, `high` tall, with its buttons (B2 and B3
    /// as option- and command-click too: `outline_row_down`) and in its
    /// colours: the chosen one B3's, going there being B3's; B2 down on
    /// it, or just sent (blinking off a moment, as B2's run text does),
    /// B2's.
    fn outline_row(&self, row: gpui::Stateful<gpui::Div>, w: FaceRef, i: usize, high: f32, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let exec = self.outline.b2 == Some(i) || self.outline.sent.is_some_and(|(j, at)| j == i && crate::app::ran_fade(at.elapsed()).is_some_and(|f| f > 0.));
        let row = row
            .on_mouse_down(MouseButton::Left, cx.listener(move |acme, e: &gpui::MouseDownEvent, window, cx| acme.outline_row_down(w, i, crate::app::laptop_button(e), e.position.y, window, cx)))
            .on_mouse_down(MouseButton::Middle, cx.listener(move |acme, e: &gpui::MouseDownEvent, window, cx| acme.outline_row_down(w, i, MouseButton::Middle, e.position.y, window, cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(move |acme, e: &gpui::MouseDownEvent, window, cx| acme.outline_row_down(w, i, MouseButton::Right, e.position.y, window, cx)))
            // B2 let go on the row it went down on: sent (option-click's
            // B2 lets go as B1)
            .on_mouse_up(MouseButton::Middle, cx.listener(move |acme, _, _, cx| acme.outline_row_up(w, i, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(move |acme, _, _, cx| acme.outline_row_up(w, i, cx)));
        // just copied (its reference, or its command and what that
        // printed): the band of light across it (`shimmer`)
        let lit = self.copied.filter(|c| c.at == crate::shimmer::Where::Row(w, i)).and_then(|c| crate::shimmer::phase(c.since.elapsed()));
        let row = row.relative().children(lit.map(|t| {
            gpui::canvas(|_, _, _| {}, move |b, _, window, _| {
                crate::shimmer::paint(window, &[b], t);
                window.request_animation_frame();
            })
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
        }));
        let inset = crate::shell::BAR_INSET * high / ROW;
        if exec {
            return crate::shell::chosen(row, true, crate::shell::Act::Exec, inset);
        }
        crate::shell::chosen(row, self.outline.near == Some(i), crate::shell::Act::Look, inset)
    }

    /// Where a list goes: beside `bar` at `top`, on the side chosen
    /// (`side`), its near edge against the bar.
    fn beside(&self, bar: Bounds<Pixels>, top: Pixels) -> gpui::Anchored {
        if self.outline.left {
            anchored().anchor(gpui::Anchor::TopRight).position(point(bar.left() - px(2.), top))
        } else {
            anchored().anchor(gpui::Anchor::TopLeft).position(point(bar.right() + px(2.), top))
        }
    }
}

/// The prompt (`:::prompt`, DESIGN.md "Documents") that rune `at` of a
/// document's `text` is in, as it was written: its lines, less what was
/// put there to keep markdown from reading them as markup -- a backslash
/// before a mark, a zero-width space before a line that would be a fence.
/// None when `at` is in no prompt.
pub fn asked_at(text: &str, at: usize) -> Option<String> {
    let fence = |l: &str| l.trim_start_matches([' ', '\t']).trim_end().to_string();
    let mut start = 0usize;
    // the lines of the prompt open at `at`, if one is
    let mut open: Option<Vec<&str>> = None;
    let mut inside = false;
    for line in text.split('\n') {
        let end = start + line.chars().count();
        let f = fence(line);
        match &mut open {
            None if f == ":::prompt" => open = Some(Vec::new()),
            // another container's fence, or its end: not a prompt's
            None => {}
            Some(_) if f == ":::" => {
                if inside {
                    break;
                }
                open = None;
            }
            Some(lines) => {
                lines.push(line);
                inside |= start <= at && at <= end;
            }
        }
        if open.is_none() && start > at {
            return None;
        }
        start = end + 1;
    }
    let lines = open.filter(|_| inside)?;
    let mut out = String::new();
    for (k, line) in lines.iter().enumerate() {
        if k > 0 {
            out.push('\n');
        }
        let mut cs = line.trim_end_matches('\r').chars().peekable();
        while let Some(c) = cs.next() {
            match c {
                '\u{200B}' => {}
                '\\' if cs.peek().is_some_and(|n| n.is_ascii_punctuation()) => {}
                c => out.push(c),
            }
        }
    }
    let out = out.trim().to_string();
    (!out.is_empty()).then_some(out)
}

/// The reference of the `i`th entry of body `w`'s outline, as the
/// lists show them (`outline::of`): `NAME:@ID`, where it is a section.
pub fn row_reference(node: &apex_core::Node, w: FaceRef, i: usize) -> Option<String> {
    let entries = apex_server::outline::of(node, w, 0)?;
    node.reference_to(w, entries.get(i)?.id.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_core::WindowId;

    /// A width a rune, for what is measured.
    fn runes(s: &str) -> f32 {
        s.chars().count() as f32
    }

    #[test]
    fn a_title_too_long_is_cut_where_its_provider_says() {
        let path = "src/channel/net/server.rs";
        // what fits is whole, whatever the rule
        for crop in [Crop::End, Crop::Start, Crop::Middle] {
            assert_eq!(fit(path, crop, 25., runes), path);
            assert_eq!(fit(path, crop, 100., runes), path);
        }
        // else as much as there is room for, the ellipsis where the cut is
        assert_eq!(fit(path, Crop::End, 12., runes), "src/channel…");
        assert_eq!(fit(path, Crop::Start, 12., runes), "…t/server.rs", "a path by its file");
        assert_eq!(fit(path, Crop::Middle, 12., runes), "src/ch…er.rs", "the start the longer by the odd rune");
        assert_eq!(fit(path, Crop::Middle, 11., runes), "src/c…er.rs");
        // runes, not bytes
        assert_eq!(fit("naïve/café/résumé.md", Crop::Start, 10., runes), "…résumé.md");
        // no room: the ellipsis alone, and nothing panics
        for crop in [Crop::End, Crop::Start, Crop::Middle] {
            assert_eq!(fit(path, crop, 1., runes), "…");
            assert_eq!(fit(path, crop, 0., runes), "…");
            assert_eq!(fit("", crop, 0., runes), "");
        }
    }

    #[test]
    fn the_list_is_as_wide_as_its_rows_need_only_where_its_provider_asks() {
        // not asked: the one width, whatever its titles
        assert_eq!(width(320., false, [900.], 1600.), 320.);
        // asked: the longest row's, no narrower than the one width
        assert_eq!(width(320., true, [200., 410.2, 380.], 1600.), 411.);
        assert_eq!(width(320., true, [200., 120.], 1600.), 320.);
        assert_eq!(width(320., true, [], 1600.), 320.);
        // and no wider than its share of the window
        assert_eq!(width(320., true, [2000.], 1000.), 600.);
        // a window too small for that still has the one width (its room
        // beside the lane is what bounds it then)
        assert_eq!(width(320., true, [2000.], 400.), 320.);
    }

    #[test]
    fn what_the_titles_share_is_said_once_and_left_off_each() {
        use apex_core::buffer::Show;
        let head = |title: &str| TocHead { detail: None, failed: false, level: 2, title: title.into(), top: 0., crop: Crop::Start, send: None, id: None };
        let mut toc = Toc { height: 1., heads: vec![head("src/a/x.rs"), head("src/b/y.rs"), head("Summary"), head("src/")], show: Show { lead: Some("src/".into()), wide: true } };
        assert_eq!(toc.lead(), Some("src/"));
        assert_eq!(toc.heads.iter().map(|h| toc.listed(h)).collect::<Vec<_>>(), vec!["a/x.rs", "b/y.rs", "Summary", "src/"], "a title that is the lead and no more is itself");
        assert_eq!(head_of(&toc), LEAD);
        // a lead no title has is not said; nor one that is empty
        toc.show.lead = Some("lib/".into());
        assert_eq!((toc.lead(), toc.listed(&toc.heads[0]), head_of(&toc)), (None, "src/a/x.rs", 0.));
        toc.show.lead = Some(String::new());
        assert_eq!((toc.lead(), toc.listed(&toc.heads[0])), (None, "src/a/x.rs"));
        // the line over the rows is in the panel's height and in where a row is
        assert_eq!(tall(10, LEAD, px(900.), (px(0.), px(900.))), tall(10, 0., px(900.), (px(0.), px(900.))) + px(LEAD));
        let ((top, _), (lower, _)) = (placed(10, 4, px(300.), 0., px(900.), (px(0.), px(900.))), placed(10, 4, px(300.), LEAD, px(900.), (px(0.), px(900.))));
        assert_eq!(lower, top - px(LEAD), "the row is still under the pointer");
    }

    #[test]
    fn the_outline_goes_where_it_fits_the_right_first() {
        let bar = Bounds::new(point(px(770.), px(0.)), gpui::size(px(10.), px(500.)));
        // room for it on the right
        assert_eq!(side(bar, px(1400.), 520.), (false, px(1400. - 780. - 10.)));
        // not: the left, which has more
        assert_eq!(side(bar, px(1100.), 520.), (true, px(760.)));
        // a bar near the left edge keeps the right, cramped as it is
        let near = Bounds::new(point(px(40.), px(0.)), gpui::size(px(10.), px(500.)));
        assert_eq!(side(near, px(400.), 520.), (false, px(340.)));
    }

    #[test]
    fn the_scrub_list_has_the_chosen_stop_in_the_middle_and_its_neighbours_falling_off() {
        // the tenth of twenty, its stop 400 down a window of 900
        let s = scrub(20, 10, 400., 900.);
        assert_eq!(s.rows.iter().map(|r| (r.stop, r.step)).collect::<Vec<_>>(), vec![(7, 3), (8, 2), (9, 1), (10, 0), (11, 1), (12, 2), (13, 3)]);
        // each step smaller and fainter, and its row shorter with it
        for step in 1..=NEIGHBOURS {
            let ((size, strength, high), (s0, st0, h0)) = (FALL[step], FALL[step - 1]);
            assert!(size < s0 && strength < st0 && high < h0, "step {step}");
            assert!(high >= size * 1.6, "a row has room for its text");
        }
        assert_eq!(FALL[0], (crate::shell::POPOVER_TEXT, 1., crate::shell::POPOVER_ROW_H), "the chosen row is a popover's");
        assert_eq!(s.rows.iter().map(|r| r.high).collect::<Vec<_>>(), vec![17., 19., 22., 26., 22., 19., 17.]);
        // the rows one under another, from the padding to the padding
        let mut down = PAD;
        for r in &s.rows {
            assert_eq!(r.top, down);
            down += r.high;
        }
        assert_eq!(s.high, down + PAD);
        // the middle row level with the stop
        let mid = s.rows[3];
        assert_eq!(s.top + mid.top + mid.high / 2., 400.);
    }

    #[test]
    fn the_scrub_list_is_clipped_at_the_outlines_ends() {
        // the first: none before it
        let s = scrub(20, 0, 400., 900.);
        assert_eq!(s.rows.iter().map(|r| (r.stop, r.step)).collect::<Vec<_>>(), vec![(0, 0), (1, 1), (2, 2), (3, 3)]);
        assert_eq!(s.top + s.rows[0].top + 13., 400., "still level with its stop");
        // the last but one: one after it
        let s = scrub(20, 18, 400., 900.);
        assert_eq!(s.rows.iter().map(|r| r.stop).collect::<Vec<_>>(), vec![15, 16, 17, 18, 19]);
        // an outline of two
        assert_eq!(scrub(2, 1, 400., 900.).rows.iter().map(|r| (r.stop, r.step)).collect::<Vec<_>>(), vec![(0, 1), (1, 0)]);
        // a stop there is none of (the outline grew shorter): the last
        assert_eq!(scrub(3, 9, 400., 900.).rows.last().map(|r| (r.stop, r.step)), Some((2, 0)));
        // and of none, nothing
        assert_eq!(scrub(0, 0, 400., 900.), Scrub::default());
    }

    #[test]
    fn the_scrub_list_is_kept_in_the_window_at_its_top_and_its_foot() {
        // a stop at the lane's very top: the list as high as it can be
        let s = scrub(20, 10, 4., 900.);
        assert_eq!(s.top, EDGE);
        // and at its foot
        let s = scrub(20, 10, 897., 900.);
        assert_eq!(s.top + s.high, 900. - EDGE);
        // a window too short for it: from the top
        assert_eq!(scrub(20, 10, 60., 100.).top, EDGE);
    }

    #[test]
    fn on_the_scrub_list_the_row_under_the_pointer_is_the_chosen_one() {
        let s = scrub(20, 10, 400., 900.);
        for r in &s.rows {
            assert_eq!(s.row_at(s.top + r.top + 1.), Some(r.stop));
            assert_eq!(s.row_at(s.top + r.top + r.high - 1.), Some(r.stop));
        }
        // on its padding, over the first row and under the last: those
        assert_eq!(s.row_at(s.top + 1.), Some(7));
        assert_eq!(s.row_at(s.top + s.high - 1.), Some(13));
        assert_eq!(Scrub::default().row_at(10.), None);
    }

    #[test]
    fn the_scrub_list_holds_in_the_lane_on_the_list_and_between_and_for_a_grace_after() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        // into a lane: out; down it: still
        let h = hold(Hold::Gone, Where::Lane, t0);
        assert_eq!(h, Hold::Lane);
        assert_eq!(hold(h, Where::Lane, t0 + ms(5000)), Hold::Lane);
        // across the gap to the list, however slowly: as it was, then held
        let h = hold(h, Where::Between, t0 + ms(6000));
        assert_eq!(h, Hold::Lane);
        assert_eq!(hold(h, Where::Between, t0 + ms(9000)), Hold::Lane, "no clock runs between the two");
        let h = hold(h, Where::List, t0 + ms(9100));
        assert_eq!(h, Hold::List);
        // and back the same way
        assert_eq!(hold(hold(h, Where::Between, t0 + ms(9200)), Where::Lane, t0 + ms(9300)), Hold::Lane);
        // a slip off the list: it has its grace, counted from the slip
        let off = t0 + ms(10_000);
        let h = hold(Hold::List, Where::Away, off);
        assert_eq!(h, Hold::Leaving(off + GRACE));
        assert_eq!(hold(h, Where::Away, off + ms(100)), h, "not begun again by a move");
        // back in time, to either: held again
        assert_eq!(hold(h, Where::List, off + ms(200)), Hold::List);
        assert_eq!(hold(h, Where::Lane, off + ms(200)), Hold::Lane);
        // not back: gone when the grace is over, by a move or by its timer
        assert_eq!(hold(h, Where::Away, off + GRACE), Hold::Gone);
        assert_eq!(hold(h, Where::Between, off + GRACE + ms(1)), Hold::Gone);
        // and from the lane the same
        assert_eq!(hold(Hold::Lane, Where::Away, off), Hold::Leaving(off + GRACE));
        // a list that is gone is not brought out by where it was
        assert_eq!(hold(Hold::Gone, Where::List, off), Hold::Gone);
        assert_eq!(hold(Hold::Gone, Where::Between, off), Hold::Gone);
        assert_eq!(hold(Hold::Gone, Where::Away, off), Hold::Gone);
        assert_eq!(GRACE, ms(250));
    }

    #[test]
    fn the_pointer_is_on_the_list_between_it_and_the_lane_or_away() {
        let b = |x: f32, y: f32, w: f32, h: f32| Bounds::new(point(px(x), px(y)), gpui::size(px(w), px(h)));
        let at = |x: f32, y: f32| point(px(x), px(y));
        // a lane at the window's left, the list 2 to its right
        let (lane, list) = (b(0., 0., 15., 600.), b(17., 200., 240., 150.));
        assert_eq!(whereabouts(at(100., 250.), lane, Some(list)), Where::List);
        // in the gap, and a slip just past the list's edges
        assert_eq!(whereabouts(at(16., 250.), lane, Some(list)), Where::Between);
        assert_eq!(whereabouts(at(100., 196.), lane, Some(list)), Where::Between);
        assert_eq!(whereabouts(at(260., 353.), lane, Some(list)), Where::Between);
        // well off it
        assert_eq!(whereabouts(at(100., 180.), lane, Some(list)), Where::Away);
        assert_eq!(whereabouts(at(400., 250.), lane, Some(list)), Where::Away);
        // a list out to the lane's left (no room on the right)
        let (lane, list) = (b(900., 0., 15., 600.), b(658., 200., 240., 150.));
        assert_eq!(whereabouts(at(899., 250.), lane, Some(list)), Where::Between);
        assert_eq!(whereabouts(at(700., 250.), lane, Some(list)), Where::List);
        // no list drawn yet: there is nothing to be on
        assert_eq!(whereabouts(at(100., 250.), lane, None), Where::Away);
    }

    #[test]
    fn b3_on_a_row_goes_and_b2_sends_and_b1_is_the_lists_own() {
        use MouseButton::{Left, Middle, Right};
        // (the list whole, B1 here, B2 down, sendable, busy)
        // B3 goes, on either list; the whole outline is put away by it,
        // the scrub list stays under the pointer
        assert_eq!(press(Right, false, false, false, true, false), Press::Go { away: false });
        assert_eq!(press(Right, true, false, false, false, false), Press::Go { away: true });
        // with B2 down it takes B2 back, and goes nowhere
        assert_eq!(press(Right, false, false, true, true, false), Press::TakeBack);
        // B2 is Send where there is something to send, on either list
        assert_eq!(press(Middle, false, false, false, true, false), Press::Arm);
        assert_eq!(press(Middle, true, false, false, true, false), Press::Arm);
        // a heading, a symbol: nothing to send, nothing done
        assert_eq!(press(Middle, false, false, false, false, false), Press::Nothing);
        // nor while the row just sent still blinks
        assert_eq!(press(Middle, true, false, false, true, true), Press::Nothing);
        // B1 held on a row and B2: the entry taken, whatever it is of
        // and whether or not it has something to send
        assert_eq!(press(Middle, true, true, false, true, false), Press::Take);
        assert_eq!(press(Middle, true, true, false, false, false), Press::Take);
        assert_eq!(press(Middle, true, true, false, true, true), Press::Take);
        // B1 on the scrub list opens the whole outline; there it chooses
        // a row, and neither goes anywhere
        assert_eq!(press(Left, false, false, false, true, false), Press::Expand);
        assert_eq!(press(Left, true, false, false, true, false), Press::Choose);
        assert_eq!(press(Left, true, true, false, false, true), Press::Choose);
        // 1-2-3 on a row puts back what B2 cut: B3 only after B2, and
        // only with B1 held
        assert!(puts_back(Right, true, true));
        assert!(!puts_back(Right, true, false) && !puts_back(Right, false, true) && !puts_back(Middle, true, true));
    }

    #[test]
    fn b2_takes_an_entrys_text_and_with_shift_a_reference_to_it_whatever_it_is_of() {
        // its text, as a sweep's B2 takes what is swept
        assert_eq!(take(false, true), Take::Text);
        // with shift a reference, text here or not (a page's heading)
        assert_eq!((take(true, true), take(true, false)), (Take::Reference, Take::Reference));
        // no text here, no shift: nothing to take
        assert_eq!(take(false, false), Take::Nothing);
    }

    #[test]
    fn the_whole_outline_opens_with_the_chosen_row_under_the_pointer_and_as_tall_as_the_window_allows() {
        // where row `i` is down the panel: under its hairline and its field
        let row = |i: f32| px(crate::shell::HAIRLINE + FIELD + ROW * (i + 0.5));
        // few rows: as tall as its field and they are, the row put at the pointer
        let (top, off) = placed(10, 4, px(300.), 0., px(900.), (px(0.), px(900.)));
        assert_eq!(top + row(4.), px(300.));
        assert_eq!(off, px(0.));
        assert_eq!(tall(10, 0., px(900.), (px(0.), px(900.))), px(FIELD + ROW * 10. + FOOT));
        // more than the window holds: all of the window but its edges,
        // and the list scrolled to bring the row to the pointer
        let n = 200;
        assert_eq!(tall(n, 0., px(900.), (px(0.), px(900.))), px(900. - 2. * EDGE));
        let (top, off) = placed(n, 120, px(300.), 0., px(900.), (px(0.), px(900.)));
        assert_eq!(top, px(EDGE));
        assert_eq!(top + row(120.) - off, px(300.));
        // the last row, the pointer near the top: scrolled as far as it goes
        let (top, off) = placed(n, n - 1, px(20.), 0., px(900.), (px(0.), px(900.)));
        assert_eq!((top, off), (px(EDGE), px(FIELD + ROW * n as f32 + FOOT) - tall(n, 0., px(900.), (px(0.), px(900.)))));
        // near the window's foot the panel is kept in it
        let (top, _) = placed(10, 0, px(890.), 0., px(900.), (px(0.), px(900.)));
        assert_eq!(top + tall(10, 0., px(900.), (px(0.), px(900.))), px(900. - EDGE));
        // no taller than the body it is of, and over it, the list
        // scrolled to have the row under the pointer: at a body's top
        // (the last stop out of view, late in the outline) the panel is
        // down the body, not up over what is above it
        let body = (px(400.), px(880.));
        let high = tall(200, 0., px(900.), body);
        assert_eq!(high, px(480.));
        let (top, off) = placed(200, 150, px(405.), 0., px(900.), body);
        assert_eq!((top, top + row(150.) - off), (px(400.), px(405.)));
        // a small body's has a dozen rows of room, about the body's middle
        let small = (px(400.), px(460.));
        let high = tall(200, 0., px(900.), small);
        assert_eq!(high, px(FIELD + ROW * ROOMY + FOOT));
        let (top, off) = placed(200, 150, px(405.), 0., px(900.), small);
        assert_eq!((top + high / 2., top + row(150.) - off), (px(430.), px(405.)));
        // one with nothing to scroll is where its row puts it
        assert_eq!(placed(10, 8, px(505.), 0., px(900.), body).0 + row(8.), px(505.));
        // narrowed to nothing it still has its field and a row to say so
        assert_eq!(tall(0, 0., px(900.), (px(0.), px(900.))), px(FIELD + ROW + FOOT));
    }

    /// A conversation: prompts, and under each the tools it called.
    const TURNS: [(u8, &str); 8] = [(1, "now the folder icon"), (2, "Read text_element.rs"), (2, "Edit text_element.rs"), (2, "Bash cargo test"), (1, "smaller, and centred"), (2, "Edit icons.rs"), (2, "Bash cargo build"), (1, "please commit")];

    #[test]
    fn what_is_typed_keeps_the_rows_that_match_in_the_outlines_order() {
        // nothing typed: the whole outline, and nothing chosen anew
        let (rows, best) = narrow(TURNS, "");
        assert_eq!(rows, (0..8).map(|i| (i, true)).collect::<Vec<_>>());
        assert_eq!(best, None);
        assert_eq!(narrow(TURNS, "   ").0.len(), 8, "spaces are nothing typed");
        // a flat outline (a terminal's commands): those that match, as
        // they stand in it, whichever the scorer likes best
        let cmds = [(1, "cargo build"), (1, "git status"), (1, "cargo test -p apex-client"), (1, "ls"), (1, "cargo"), (1, "git commit")];
        let (rows, best) = narrow(cmds, "cargo");
        assert_eq!(rows, vec![(0, true), (2, true), (4, true)]);
        assert_eq!(best, Some(4), "the whole of what was typed is the best of them, though it is last");
        // a small letter matches either case
        assert_eq!(narrow([(1, "Makefile"), (1, "make"), (1, "cmake"), (1, "ls")], "m").0, vec![(0, true), (1, true), (2, true)]);
        // as good a match twice: the first is the one chosen
        assert_eq!(narrow([(1, "ls"), (1, "pwd"), (1, "ls")], "ls"), (vec![(0, true), (2, true)], Some(0)));
    }

    #[test]
    fn a_deep_row_that_matches_keeps_its_headings_over_it() {
        // tool calls under two prompts: each prompt shown over its own,
        // not matching, and the prompt with none under it not at all
        let (rows, best) = narrow(TURNS, "cargo");
        assert_eq!(rows, vec![(0, false), (3, true), (4, false), (6, true)]);
        assert!(matches!(best, Some(3 | 6)));
        // a heading that matches is a match, shown once, its own over it
        let doc = [(1, "Apex"), (2, "Windows"), (3, "Tags and windows"), (3, "Bodies"), (2, "Sessions"), (3, "Tabs")];
        assert_eq!(narrow(doc, "windows").0, vec![(0, false), (1, true), (2, true)]);
        // a third under a second under a first: both over it
        assert_eq!(narrow(doc, "tabs").0, vec![(0, false), (4, false), (5, true)]);
        // a level skipped (a third straight under a first) is under what is over it
        assert_eq!(narrow([(1, "a"), (3, "deep"), (2, "b"), (3, "deeper")], "deep").0, vec![(0, false), (1, true), (2, false), (3, true)]);
        // a prompt matching alone brings nothing under it
        assert_eq!(narrow(TURNS, "commit").0, vec![(7, true)]);
    }

    #[test]
    fn the_best_match_is_chosen_as_what_is_typed_changes_and_nothing_matching_is_no_rows() {
        let best = |q: &str| narrow(TURNS, q).1;
        // a letter more, and the one chosen is the best for what is there now
        assert!(matches!(best("icon"), Some(0 | 5)), "one of the two that have it");
        assert_eq!(best("icons"), Some(5));
        assert_eq!(best("please"), Some(7));
        // nothing matches: no rows, none chosen -- the list says so
        assert_eq!(narrow(TURNS, "zzz"), (vec![], None));
        assert_eq!(narrow([], "a"), (vec![], None));
    }

    #[test]
    fn a_press_that_scrolls_by_the_lane_keeps_the_outline_away_until_the_pointer_leaves() {
        // in the lane still: quiet; out of it: the outline's again
        assert!(quiet_still(true, true));
        assert!(!quiet_still(true, false));
        // and with no such press, never quiet
        assert!(!quiet_still(false, true) && !quiet_still(false, false));
    }

    #[test]
    fn the_keys_are_the_whole_outlines_while_it_is_pinned() {
        use crate::list::Move;
        let plain = gpui::Modifiers::default();
        let cmd = gpui::Modifiers { platform: true, ..Default::default() };
        // escape puts it away, at once; return goes to the row chosen
        assert_eq!(key("escape", &plain), Key::Close);
        assert_eq!(key("enter", &plain), Key::Go);
        // with the mouse's modifiers: ⌘ goes, as B3; ⌥ sends, as B2
        let alt = gpui::Modifiers { alt: true, ..Default::default() };
        assert_eq!((key("enter", &alt), key("enter", &cmd)), (Key::Send, Key::Go));
        // the arrows and the lists' other moves choose a row
        assert_eq!(key("up", &plain), Key::Move(Move::Up));
        assert_eq!(key("down", &plain), Key::Move(Move::Down));
        assert_eq!(key("down", &cmd), Key::Move(Move::Last));
        assert_eq!(key("pageup", &plain), Key::Move(Move::PageUp));
        // every other is the field's: a letter, and what edits
        for k in ["a", "space", "left", "right", "backspace", "delete"] {
            assert_eq!(key(k, &plain), Key::Field, "{k}");
        }
        assert_eq!(key("a", &cmd), Key::Field);
        // typing edits the field, and the rows follow what it holds
        let mut field = crate::field::LineEdit::new();
        for ch in ["c", "a", "r", "g", "o"] {
            assert_eq!(field.key(ch, Some(ch), &plain), crate::field::Edited::Changed);
        }
        assert_eq!(&*field, "cargo");
        assert_eq!(narrow(TURNS, &field).0.len(), 4);
        assert_eq!(field.key("left", None, &plain), crate::field::Edited::Moved, "the field's own arrow: nothing narrowed anew");
        // ⌘⌫ from before the last letter: that letter is what is left,
        // and the rows are wider again for it
        assert_eq!(field.key("backspace", None, &cmd), crate::field::Edited::Changed);
        assert_eq!(&*field, "o");
        assert!(narrow(TURNS, &field).0.len() > 4);
    }

    #[test]
    fn the_arrows_choose_among_the_rows_that_match_and_stop_at_the_ends() {
        use crate::list::Move;
        // prompts kept over their matches are passed over
        let (rows, _) = narrow(TURNS, "cargo");
        assert_eq!(step(&rows, Some(3), Move::Down, 8), Some(6));
        assert_eq!(step(&rows, Some(6), Move::Down, 8), Some(6), "the last: it stays");
        assert_eq!(step(&rows, Some(6), Move::Up, 8), Some(3));
        assert_eq!(step(&rows, Some(3), Move::Up, 8), Some(3));
        // none chosen, or one chosen that is not a match: from an end
        assert_eq!(step(&rows, None, Move::Down, 8), Some(3));
        assert_eq!(step(&rows, Some(0), Move::Up, 8), Some(6));
        // the whole outline: row by row, by the page, to the ends
        let (all, _) = narrow(TURNS, "");
        assert_eq!(step(&all, Some(2), Move::Down, 3), Some(3));
        assert_eq!(step(&all, Some(2), Move::PageDown, 3), Some(5));
        assert_eq!(step(&all, Some(6), Move::PageDown, 3), Some(7));
        assert_eq!(step(&all, Some(2), Move::PageUp, 3), Some(0));
        assert_eq!(step(&all, Some(2), Move::First, 3), Some(0));
        assert_eq!(step(&all, Some(2), Move::Last, 3), Some(7));
        // nothing matching: nothing to choose
        assert_eq!(step(&[], Some(2), Move::Down, 3), None);
    }

    #[test]
    fn the_key_brings_the_subjects_whole_outline_and_again_puts_it_away() {
        let (w, other) = (FaceRef::body(WindowId(7)), FaceRef::body(WindowId(3)));
        // the window the keys are in has an outline: out it comes
        assert_eq!(recall(Some(w), true, None), Recall::Open);
        // it is that window's that is out: the key again puts it away,
        // as a picker's own key does
        assert_eq!(recall(Some(w), true, Some(w)), Recall::Close);
        // another window's is out: this one's in its place
        assert_eq!(recall(Some(w), true, Some(other)), Recall::Open);
        // no outline in that window, or no window with the keys: nothing
        // to do, which the client says with its beep
        assert_eq!(recall(Some(w), false, None), Recall::Nothing);
        assert_eq!(recall(Some(w), false, Some(other)), Recall::Nothing);
        assert_eq!(recall(None, false, None), Recall::Nothing);
        assert_eq!(recall(None, true, Some(other)), Recall::Nothing);
    }

    #[test]
    fn what_was_typed_is_remembered_a_windows_own_until_it_is_emptied_or_the_window_goes() {
        let (w, other) = (FaceRef::body(WindowId(7)), FaceRef::body(WindowId(3)));
        let mut r = Remembered::default();
        assert_eq!(r.of(w), None);
        // typed, a letter at a time: the last of it is what is kept
        for text in ["c", "ca", "cargo"] {
            r.note(w, text);
        }
        // the list put away and brought back, by B1 on the scrub list or
        // by ⌘K -- one way in (`outline_expand`), which asks only this
        assert_eq!(r.of(w), Some("cargo"));
        assert_eq!(r.of(w), Some("cargo"), "asking does not use it up");
        // each window its own
        assert_eq!(r.of(other), None);
        r.note(other, "git");
        assert_eq!((r.of(w), r.of(other)), (Some("cargo"), Some("git")));
        // emptied -- the ×, ⌘⌫, a cut, the last letter deleted: forgotten
        r.note(w, "");
        assert_eq!(r.of(w), None);
        // a window gone takes its own with it
        r.note(w, "cargo");
        r.keep(|x| x != other);
        assert_eq!((r.of(w), r.of(other)), (Some("cargo"), None));
    }

    #[test]
    fn the_field_comes_back_with_what_was_remembered_selected_and_the_rows_narrowed() {
        let plain = gpui::Modifiers::default();
        // nothing remembered: an empty field, the whole outline
        let field = recalled(None);
        assert!(field.is_empty() && field.selection().is_none());
        assert_eq!(narrow(TURNS, &field).0.len(), TURNS.len());
        // remembered: there, all of it selected, and the rows narrowed by it
        let field = recalled(Some("cargo"));
        assert_eq!((&*field, field.selection()), ("cargo", Some((0, 5))));
        assert_eq!(narrow(TURNS, &field).0, vec![(0, false), (3, true), (4, false), (6, true)]);
        // the outline another since (a command more): narrowed afresh by
        // the same text
        let grown: Vec<(u8, &str)> = TURNS.iter().copied().chain([(2, "Bash cargo clippy")]).collect();
        assert_eq!(narrow(grown, &field).0.last(), Some(&(8, true)));
        // a letter typed replaces it
        let mut typed = field.clone();
        typed.key("g", Some("g"), &plain);
        assert_eq!(&*typed, "g");
        // → or End keeps it, the caret at its end
        for k in ["right", "end"] {
            let mut kept = field.clone();
            kept.key(k, None, &plain);
            assert_eq!((&*kept, kept.selection(), kept.cursor), ("cargo", None, 5), "{k}");
        }
        // ⌫ on it selected empties it: and what is noted then is forgotten
        let mut gone = field.clone();
        gone.key("backspace", None, &plain);
        let mut r = Remembered::default();
        let w = FaceRef::body(WindowId(7));
        r.note(w, "cargo");
        r.note(w, &gone);
        assert_eq!(r.of(w), None);
        // a face's is its own, apart from its window's own body's
        let face = FaceRef::of(WindowId(7), apex_core::FaceId(1));
        r.note(face, "turn");
        assert_eq!((r.of(face), r.of(w)), (Some("turn"), None));
        r.keep(|at| at != face);
        assert_eq!(r.of(face), None);
    }

    #[test]
    fn the_field_has_its_x_only_while_it_holds_something() {
        assert!(!clearable(&recalled(None)));
        assert!(clearable(&recalled(Some("cargo"))));
        let mut field = recalled(Some("c"));
        field.clear();
        assert!(!clearable(&field));
    }

    #[test]
    fn the_scrub_list_is_of_the_whole_outline_whatever_was_typed() {
        // the field is the whole outline's alone: the scrub list has
        // none, and is laid out by the stops, not by the rows narrowed
        let before = scrub(TURNS.len(), 3, 400., 900.);
        let (rows, _) = narrow(TURNS, "cargo");
        assert!(rows.len() < TURNS.len());
        assert_eq!(scrub(TURNS.len(), 3, 400., 900.), before);
        assert_eq!(before.rows.iter().map(|r| r.stop).collect::<Vec<_>>(), vec![0, 1, 2, 3, 4, 5, 6]);
        // and a list put away forgets what was typed: opened again it
        // is the whole outline
        let mut o = Outline::default();
        o.filter.set("cargo");
        o.filter.clear();
        assert_eq!(narrow(TURNS, &o.filter).0.len(), TURNS.len());
    }

    #[test]
    fn a_lanes_stops_are_placed_by_how_long_the_text_is_now() {
        let head = |top: f64, level: u8, failed: bool| TocHead { detail: None, failed, level, title: String::new(), top, crop: Crop::End, send: None, id: None };
        let toc = Toc { height: 1000., heads: vec![head(0., 1, false), head(250., 2, true), head(1000., 1, false)], show: Default::default() };
        let stops = lane_stops(&toc, Some((0., 1000., 100.)));
        assert_eq!(stops.iter().map(|s| (s.at, s.level, s.failed)).collect::<Vec<_>>(), vec![(0., 1, false), (0.25, 2, true), (1., 1, false)]);
        // a terminal whose history has grown since: its commands higher
        assert_eq!(lane_stops(&toc, Some((0., 2000., 100.)))[1].at, 0.125);
        // before the view has said where it is: as the outline says
        assert_eq!(lane_stops(&toc, None)[1].at, 0.25);
    }

    #[test]
    fn the_row_the_pointer_is_on_is_the_whole_lists_or_the_scrub_lists() {
        let mut o = Outline { near: Some(3), hover: Some(5), ..Default::default() };
        // scrubbing in the lane: on no row
        o.hold = Hold::Lane;
        assert_eq!(o.pointed(), None);
        o.hold = Hold::List;
        assert_eq!(o.pointed(), Some(3));
        // the whole outline: the row under the pointer, not the one chosen
        (o.whole, o.hold) = (true, Hold::Gone);
        assert_eq!(o.pointed(), Some(5));
        // on a stop beside its line: the stop
        (o.whole, o.hold, o.beside) = (false, Hold::Lane, true);
        assert_eq!(o.pointed(), Some(3));
    }
}

#[cfg(test)]
mod asked_tests {
    use super::asked_at;

    #[test]
    fn a_turns_prompt_is_what_was_asked_as_it_was_written() {
        let text = ":::aside\n2 earlier turns\n:::\n\n:::prompt\nfix \\*.rs and a\\_b\n\u{200B}:::not a fence\nC:\\\\tmp ünï\n:::\n\nDone.\n\n:::prompt\nnext\n:::\n";
        let at = |needle: &str| text[..text.find(needle).unwrap()].chars().count();
        // anywhere in the prompt, its first line's start among them
        let want = "fix *.rs and a_b\n:::not a fence\nC:\\tmp ünï";
        assert_eq!(asked_at(text, at("fix")).as_deref(), Some(want));
        assert_eq!(asked_at(text, at("ünï")).as_deref(), Some(want));
        assert_eq!(asked_at(text, at("next")).as_deref(), Some("next"));
        // not in one: an aside, the answer, the fences
        assert_eq!(asked_at(text, at("2 earlier")), None);
        assert_eq!(asked_at(text, at("Done.")), None);
        assert_eq!(asked_at("plain\n", 2), None);
        // one never shut is still what was asked
        assert_eq!(asked_at(":::prompt\nhalf", 10).as_deref(), Some("half"));
    }
}
