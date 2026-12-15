//! How a window's work stands, and a session's: the one rule, asked by
//! every place that says it -- a window's row in the sidebar, a session's
//! disc, what comes out from under a session not shown, a sketch's tiles,
//! ctrl-tab's cards and the overview's, the strip of a column put away,
//! the sidebar button's badge, the windows' menu's sessions, a tag's pill. Manifold's rule
//! (its DESIGN.md §3.7, `StatusGlyph`), taken as it stands: **motion is
//! at work, a filled dot wants you -- its colour why -- and nothing once
//! seen.**
//!
//! A window has a look only by what its program, or the tool behind it,
//! says (`Node::window_status`: OSC 7501, OSC 9;4, an agent's hooks, a
//! tool's `set_status`). Nothing is inferred: a shell at its prompt, a
//! command that merely runs (OSC 133 says so, and its card does), a page
//! loading, a process of the session's -- none of them is at work here.
//!
//! - working: three dots, a light going along them (`glyph`); where
//!   nothing is to move -- a session's disc, a sketch, a card's label --
//!   a hollow ring (`mark`).
//! - blocked: needs you. A dot in the gold, there until its program goes
//!   on: looking at it clears nothing.
//! - done, and failed: a dot in the blue, or in the red, until seen --
//!   and seen is the window's notification taken, which working in the
//!   window does (`Acme::attend`), or its finishing while it has the keys
//!   (`finished`). Seen, nothing: a failure read marks no window and no
//!   session. There is no `read` on the wire; the notification standing
//!   is the status not yet read.
//!
//! Of several -- a session's windows, a put-away column's -- the one most
//! pressing (`urgency`): what needs you, then what failed, then what is
//! done, then what works. One mark, never a count.
//!
//! Where apex departs from Manifold: a tag's handle keeps its turning arc
//! while its window works, and its pulse while a page loads (the handle
//! is acme's, and says more than status); a text edited and changed on
//! disk under the edits is the handle's gold and no look; and nothing is
//! asleep -- there is no moon.

use gpui::{div, prelude::*, px, AnyElement};

use apex_core::status::{Kind, State};
use apex_core::{Node, WindowId};

use crate::text_element::rgb;
use crate::theme::Theme;

/// How a window's work stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// At work, and how far along when it says (percent).
    Working(Option<u8>),
    /// It cannot go on without the user, and for what.
    NeedsYou(Option<Kind>),
    /// Finished; `read` once its notification has been taken.
    Done { read: bool },
    /// Failed; `read` likewise.
    Failed { read: bool },
}

/// Why a dot wants the user: its colour (`Theme::tone`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Needs,
    Done,
    Failed,
}

impl Tone {
    /// The tone of a status that asks, while its notification stands.
    pub fn of(state: State) -> Option<Tone> {
        match state {
            State::Blocked => Some(Tone::Needs),
            State::Done => Some(Tone::Done),
            State::Error => Some(Tone::Failed),
            State::Idle | State::Working => None,
        }
    }
}

/// The most pressing a look can be and still be shown: at work.
const SHOWN: u8 = 3;

impl Look {
    /// How pressing, the most first: what needs you, what failed, what
    /// is done, what works -- and, past `SHOWN`, what has been read.
    pub fn urgency(self) -> u8 {
        match self {
            Look::NeedsYou(_) => 0,
            Look::Failed { read: false } => 1,
            Look::Done { read: false } => 2,
            Look::Working(_) => SHOWN,
            Look::Done { read: true } | Look::Failed { read: true } => 7,
        }
    }

    /// Is there anything to show for it: it wants the user, or works?
    pub fn shown(self) -> bool {
        self.urgency() <= SHOWN
    }

    /// The tone of its dot, when it wants the user.
    pub fn tone(self) -> Option<Tone> {
        match self {
            Look::NeedsYou(_) => Some(Tone::Needs),
            Look::Failed { read: false } => Some(Tone::Failed),
            Look::Done { read: false } => Some(Tone::Done),
            _ => None,
        }
    }

    /// Does it want the user: blocked, or done or failed and not read?
    pub fn wants(self) -> bool {
        self.tone().is_some()
    }
}

/// Can a status in this state ask for the user at all (a notification is
/// raised for it): done, blocked, failed?
pub fn asks(state: State) -> bool {
    Tone::of(state).is_some()
}

/// How the work in window `w` stands (`Node::window_status`: the most
/// pressing of what its bodies say, its own and its faces' -- an agent's
/// terminal under its conversation is the window's). None for a window
/// that says nothing, or is at rest.
pub fn look(node: &Node, w: WindowId) -> Option<Look> {
    let s = node.window_status(w)?;
    let read = || !node.window_notified(w);
    match s.state {
        State::Idle => None,
        State::Working => Some(Look::Working(s.progress)),
        State::Blocked => Some(Look::NeedsYou(s.kind)),
        State::Done => Some(Look::Done { read: read() }),
        State::Error => Some(Look::Failed { read: read() }),
    }
}

/// The most pressing of several, of those with anything to show.
pub fn strongest(looks: impl IntoIterator<Item = Option<Look>>) -> Option<Look> {
    looks.into_iter().flatten().filter(|l| l.shown()).min_by_key(|l| l.urgency())
}

/// Every place of a session: its windows in the tiling, column by
/// column, then the stashed.
pub fn places(node: &Node) -> impl Iterator<Item = WindowId> + '_ {
    let l = &node.state.layout;
    l.cols.iter().flat_map(|c| c.wins.iter().map(|s| s.window)).chain(l.stash.iter().map(|s| s.slot.window))
}

/// A session's look: the most pressing of its places', the stashed
/// among them. The window with the keys is not left out -- what it has
/// done or failed at is read as it finishes (`finished`), and what it
/// works at or is blocked on marks its session as any other's does.
pub fn session_look(node: &Node) -> Option<Look> {
    strongest(places(node).map(|w| look(node, w)))
}

/// The status behind a place's look when it wants the user: what its
/// row says under its name, and since when.
pub fn wanting(node: &Node, w: WindowId) -> Option<apex_core::state::WindowStatus> {
    look(node, w).filter(|l| l.wants()).and_then(|_| node.window_status(w))
}

/// Has window `key` -- the one with the keys -- finished, or failed,
/// and not been read? Then it is read at once, the user being
/// there (`Acme::attend_finished`): nothing is left to say of a turn
/// that ended under the user's eyes.
pub fn finished(node: &Node, key: WindowId) -> bool {
    matches!(look(node, key), Some(Look::Done { read: false } | Look::Failed { read: false }))
}

// ---- the wave -----------------------------------------------------------------

/// The dots of a window at work: three, a round of their light 1.2 s,
/// each lit 0.2 s after the one before, and no dimmer than `DIM` of the
/// ink (Manifold's `StatusGlyph`: `dotPeriod`, `dotStep`, `dotDim`).
pub const DOTS: usize = 3;
const PERIOD: f64 = 1.2;
const STEP: f64 = 0.2;
const DIM: f32 = 0.35;
/// How much of the ink a dot fully lit is.
const LIT: f32 = 0.9;
/// The wave's frames: twenty a second, plenty for a fade of a fifth of a
/// second and more -- each is the whole window's.
const WAVE_FRAME: std::time::Duration = std::time::Duration::from_millis(50);
/// Where the dots stand when nothing is to move (Reduce Motion): the
/// light on its way along them, the first lit and the last not yet.
const STILL: f64 = 0.3;

/// How lit dot `i` is at `phase` (seconds, by the clock, so every row's
/// wave is the one wave): up quickly, down more slowly, then dim until
/// its turn comes again. `DIM` to 1.
pub fn light(i: usize, phase: f64) -> f32 {
    let t = ((phase - STEP * i as f64).rem_euclid(PERIOD) / PERIOD) as f32;
    if t < 0.17 {
        DIM + (1. - DIM) * (t / 0.17)
    } else if t < 0.45 {
        1. - (1. - DIM) * ((t - 0.17) / 0.28)
    } else {
        DIM
    }
}

/// How lit dot `i` is for work `at` percent done: the dots lit as far as
/// it has come, left to right, still.
pub fn lit(i: usize, at: u8) -> f32 {
    let far = f32::from(at.min(100)) / 100. * DOTS as f32;
    DIM + (1. - DIM) * (far - i as f32).clamp(0., 1.)
}

/// The dots in a glyph `side` across: how wide each is, and where their
/// middles are, across its own middle (at 13: 3 wide, 4.5 apart).
fn dots(side: f32) -> (f32, [f32; DOTS]) {
    let half = |v: f32| (v * 2.).round() / 2.;
    let (d, gap) = (half(side * 0.215), half(side * 0.34));
    (d, [side / 2. - gap, side / 2., side / 2. + gap])
}

/// Does the system ask for less motion (System Settings ▸ Accessibility
/// ▸ Display ▸ Reduce motion)? Asked of AppKit, at most once a second.
pub(crate) fn reduce_motion() -> bool {
    use objc::runtime::Object;
    use objc::{class, msg_send, sel, sel_impl};
    thread_local! {
        static ASKED: std::cell::Cell<Option<(std::time::Instant, bool)>> = const { std::cell::Cell::new(None) };
    }
    ASKED.with(|a| {
        if let Some((_, said)) = a.get().filter(|(at, _)| at.elapsed() < std::time::Duration::from_secs(1)) {
            return said;
        }
        // SAFETY: AppKit on the main thread, where everything is painted
        let said = unsafe {
            let ws: *mut Object = msg_send![class!(NSWorkspace), sharedWorkspace];
            let reduce: objc::runtime::BOOL = msg_send![ws, accessibilityDisplayShouldReduceMotion];
            reduce != objc::runtime::NO
        };
        a.set(Some((std::time::Instant::now(), said)));
        said
    })
}

// ---- the drawings --------------------------------------------------------------

/// A row's glyph is this wide (Manifold's `StatusGlyph.size`), and its
/// dot this much of it across.
pub const GLYPH: f32 = 13.;
const GLYPH_DOT: f32 = 7.25;
/// A corner's mark (a session's disc), and a label's (a card's).
pub const CORNER: f32 = 7.;
pub const LABEL: f32 = 8.;

/// A filled dot `side` across, in `ink`: what wants the user.
pub fn dot(side: f32, ink: u32) -> gpui::Div {
    div().flex_none().size(px(side)).rounded_full().bg(rgb(ink))
}

/// A hollow ring `side` across, in `ink` a little faded: work going on,
/// where nothing is to move.
fn ring(side: f32, ink: u32) -> gpui::Div {
    div().flex_none().size(px(side)).rounded_full().border(px(1.5)).border_color(rgb(ink).opacity(0.8))
}

/// A look's mark, `side` across, where it is one of many and stands
/// still: a dot in its tone for what wants the user; a hollow ring, in
/// `ink`, for work going on; nothing for what has been read.
pub fn mark(look: Option<Look>, side: f32, ink: u32, t: &Theme) -> Option<gpui::Div> {
    let look = look.filter(|l| l.shown())?;
    Some(match look.tone() {
        Some(tone) => dot(side, t.tone(tone)),
        None => ring(side, ink),
    })
}

/// A session's mark over its disc's upper right, the disc `avatar`
/// across: `mark` at a corner's size, on a disc of `under` (the row's
/// ground) that cuts it out of the session's own -- its middle on the
/// disc's edge, half way between its top and its right. To be a child
/// of the disc's box, which is `relative`.
pub fn corner(look: Option<Look>, avatar: f32, under: u32, ink: u32, t: &Theme) -> Option<gpui::Div> {
    const KNOCK: f32 = CORNER + 3.;
    let m = mark(look, CORNER, ink, t)?;
    // (a round disc: a square's corner is off it)
    let out = KNOCK / 2. - avatar / 2. * (1. - std::f32::consts::FRAC_1_SQRT_2);
    Some(div().absolute().top(px(-out)).right(px(-out)).size(px(KNOCK)).rounded_full().bg(rgb(under)).flex().items_center().justify_center().child(m))
}

/// A look's glyph beside a window's name, `GLYPH` across: three dots
/// while it works -- a light going along them, or, the work saying how
/// far along it is, lit that far -- in `ink`; a dot in its tone when it
/// wants the user; nothing once read. The wave asks for its own frames
/// while it is painted (`draw_again_at`, with a tag's spinner's: the
/// sooner of the two is the one wait), and for none under Reduce Motion.
pub fn glyph(look: Option<Look>, ink: u32, t: &Theme) -> Option<AnyElement> {
    let look = look.filter(|l| l.shown())?;
    let boxed = div().flex_none().size(px(GLYPH)).flex().items_center().justify_center();
    if let Some(tone) = look.tone() {
        return Some(boxed.child(dot(GLYPH_DOT, t.tone(tone))).into_any_element());
    }
    let at = match look {
        Look::Working(at) => at,
        _ => None,
    };
    let wave = gpui::canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let moving = at.is_none() && !reduce_motion();
            let phase = if moving { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.) } else { STILL };
            let (d, xs) = dots(GLYPH);
            let y = b.top() + b.size.height / 2. - px(d / 2.);
            for (i, x) in xs.into_iter().enumerate() {
                let a = LIT * at.map_or_else(|| light(i, phase), |p| lit(i, p));
                let r = gpui::Bounds::new(gpui::point(b.left() + px(x - d / 2.), y), gpui::size(px(d), px(d)));
                window.paint_quad(gpui::fill(r, rgb(ink).opacity(a)).corner_radii(px(d / 2.)));
            }
            if moving {
                crate::text_element::draw_again_at(window, std::time::Instant::now() + WAVE_FRAME);
            }
        },
    )
    .size(px(GLYPH));
    Some(boxed.child(wave).into_any_element())
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_core::state::{Term, WindowStatus};
    use apex_core::{AttachmentKind, Cell, ColumnId, Log, PromptMark, Rect, Shard, TermId, WinKind, SERVER};

    fn session() -> (Log, Node, ColumnId) {
        let mut log = Log::new();
        let (a, _) = log.attach(AttachmentKind::Ui, "ui");
        let mut node = Node::new(a);
        node.catch_up(&log).unwrap();
        let col = node.init_session(&mut log).unwrap();
        node.resize_layout(&mut log, Rect::new(0, 0, 1000, 600)).unwrap();
        (log, node, col)
    }

    /// A terminal, its shell having marked `marks` (OSC 133). (Its shard
    /// is its server's to write: its state is put here as the server's
    /// entries would leave it.)
    fn term(log: &mut Log, node: &mut Node, col: ColumnId, marks: Vec<PromptMark>) -> WindowId {
        let t = TermId(node.state.terms.len() as u64 + 1);
        node.create_shard(log, Shard::Term(t)).unwrap();
        let blank = Cell { ch: ' ', fg: 0, bg: 0, flags: 0, link: 0 };
        node.state.terms.insert(t, Term { cols: 20, rows: 4, grid: vec![vec![blank; 20]; 4], links: Vec::new(), cursor: (0, 0), cursor_visible: true, exit: None, top: 0, total: 4, working: false, progress: None, marks, hits: None, alt: false, status: Vec::new(), resume: None });
        node.open_term_window(log, col, "/tmp/proj/", Some("zsh".into()), t).unwrap()
    }

    fn status(state: State) -> WindowStatus {
        WindowStatus { state, kind: None, progress: None, msg: None, by: SERVER, since: 0 }
    }

    /// The daemon's part (`Server::status_flags`): a notification raised
    /// on `w`, and lowered as the user's taking it lowers it.
    fn notify(log: &mut Log, node: &mut Node, w: WindowId) {
        log.notify(SERVER, w);
        node.catch_up(log).unwrap();
    }

    fn take(log: &mut Log, node: &mut Node, w: WindowId) {
        log.unnotify(w);
        node.catch_up(log).unwrap();
    }

    #[test]
    fn a_window_has_a_look_only_by_what_its_program_says() {
        let (mut log, mut node, col) = session();
        // a shell at its prompt, and one whose command merely runs (OSC
        // 133 says it began and not that it ended): nothing
        let idle = term(&mut log, &mut node, col, Vec::new());
        let running = term(&mut log, &mut node, col, vec![PromptMark { prompt: 0, output: Some(1), end: None, exit: None, cmd: Some("make".into()), started: Some(1), ended: None, seq: 1 }]);
        assert_eq!((look(&node, idle), look(&node, running)), (None, None));
        // a status at rest, whatever it says: nothing
        node.set_window_status(&mut log, idle, Some(WindowStatus { msg: Some("Ready".into()), ..status(State::Idle) })).unwrap();
        assert_eq!(look(&node, idle), None);
        // working, with and without word of how far
        let w = running;
        node.set_window_status(&mut log, w, Some(status(State::Working))).unwrap();
        assert_eq!(look(&node, w), Some(Look::Working(None)));
        node.set_window_status(&mut log, w, Some(WindowStatus { progress: Some(40), ..status(State::Working) })).unwrap();
        assert_eq!(look(&node, w), Some(Look::Working(Some(40))));
        // blocked, by what for: it needs the user, notified or not --
        // looking at it clears nothing
        for kind in [None, Some(Kind::Permission), Some(Kind::Question), Some(Kind::Auth)] {
            node.set_window_status(&mut log, w, Some(WindowStatus { kind, ..status(State::Blocked) })).unwrap();
            assert_eq!(look(&node, w), Some(Look::NeedsYou(kind)));
        }
        notify(&mut log, &mut node, w);
        assert_eq!(look(&node, w), Some(Look::NeedsYou(Some(Kind::Auth))));
        take(&mut log, &mut node, w);
        assert_eq!(look(&node, w), Some(Look::NeedsYou(Some(Kind::Auth))));
        // done, and failed: not read while the notification stands, read
        // once it is taken
        for (state, unread, read) in [(State::Done, Look::Done { read: false }, Look::Done { read: true }), (State::Error, Look::Failed { read: false }, Look::Failed { read: true })] {
            node.set_window_status(&mut log, w, Some(status(state))).unwrap();
            notify(&mut log, &mut node, w);
            assert_eq!(look(&node, w), Some(unread));
            assert!(unread.wants() && unread.shown());
            take(&mut log, &mut node, w);
            assert_eq!(look(&node, w), Some(read));
            assert!(!read.wants() && !read.shown());
        }
    }

    #[test]
    fn a_text_changed_on_disk_under_its_edits_is_its_handles_to_say() {
        let (mut log, mut node, col) = session();
        let w = node.new_window(&mut log, col, "/tmp/proj/a.rs", "fn a() {}\n").unwrap();
        let b = node.state.window(w).unwrap().body_buffer().unwrap();
        node.insert_text(&mut log, b, 0, "// more\n").unwrap();
        node.state.buffers.get_mut(&b).unwrap().disk_hash = Some("moved".into());
        assert!(node.window_unsaved(w));
        assert_eq!(look(&node, w), None);
        assert_eq!(session_look(&node), None);
    }

    #[test]
    fn a_window_with_faces_is_one_place_with_the_most_pressing_of_what_its_bodies_say() {
        let (mut log, mut node, col) = session();
        let w = term(&mut log, &mut node, col, Vec::new());
        let by = node.attachment;
        let buf = node.create_buffer_as(&mut log, "/tmp/proj/+claude", "", None, WinKind::File, true).unwrap();
        let face = node.face_text(&mut log, w, "conversation", buf, by).unwrap();
        // the agent under its conversation works: the window is at work,
        // whatever it shows
        node.set_window_status(&mut log, w, Some(status(State::Working))).unwrap();
        assert_eq!(look(&node, w), Some(Look::Working(None)));
        // the conversation says it is blocked: the window needs the user
        node.set_window_status(&mut log, face, Some(WindowStatus { kind: Some(Kind::Question), ..status(State::Blocked) })).unwrap();
        assert_eq!(look(&node, w), Some(Look::NeedsYou(Some(Kind::Question))));
        // done under the face, the window notified: not read, and the
        // window's -- one notification, one place
        node.set_window_status(&mut log, face, None).unwrap();
        node.set_window_status(&mut log, w, Some(status(State::Done))).unwrap();
        notify(&mut log, &mut node, w);
        assert_eq!(look(&node, w), Some(Look::Done { read: false }));
        assert_eq!(places(&node).collect::<Vec<_>>(), [w], "one place");
        assert!(finished(&node, w), "the keys in it, whatever it shows");
        // the face taken away: the window is as it was, its terminal's
        // status its own still
        node.take_face(&mut log, face).unwrap();
        assert_eq!(look(&node, w), Some(Look::Done { read: false }));
        take(&mut log, &mut node, w);
        assert_eq!(look(&node, w), Some(Look::Done { read: true }));
    }

    #[test]
    fn of_several_the_most_pressing_and_what_is_read_or_at_rest_is_none() {
        let order = [Look::NeedsYou(None), Look::Failed { read: false }, Look::Done { read: false }, Look::Working(Some(10))];
        assert_eq!(order.map(Look::urgency), [0, 1, 2, 3]);
        for (i, l) in order.into_iter().enumerate() {
            // each before all that come after it, in whatever order given
            let mut rest: Vec<Option<Look>> = order[i..].iter().copied().map(Some).collect();
            rest.push(None);
            rest.push(Some(Look::Done { read: true }));
            rest.push(Some(Look::Failed { read: true }));
            rest.reverse();
            assert_eq!(strongest(rest), Some(l));
        }
        assert_eq!(strongest([None, Some(Look::Done { read: true }), Some(Look::Failed { read: true })]), None);
        assert_eq!(strongest([]), None);
        // the tones: one for each look that wants the user
        assert_eq!(order.map(Look::tone), [Some(Tone::Needs), Some(Tone::Failed), Some(Tone::Done), None]);
        assert_eq!([State::Blocked, State::Error, State::Done, State::Working, State::Idle].map(Tone::of), [Some(Tone::Needs), Some(Tone::Failed), Some(Tone::Done), None, None]);
        assert!(asks(State::Done) && asks(State::Blocked) && asks(State::Error) && !asks(State::Working) && !asks(State::Idle));
    }

    #[test]
    fn a_sessions_look_is_the_most_pressing_of_its_windows_the_stashed_among_them() {
        let (mut log, mut node, col) = session();
        let a = term(&mut log, &mut node, col, Vec::new());
        let b = term(&mut log, &mut node, col, Vec::new());
        let c = term(&mut log, &mut node, col, Vec::new());
        assert_eq!(session_look(&node), None);
        // any window at work rings it
        node.set_window_status(&mut log, a, Some(WindowStatus { progress: Some(5), ..status(State::Working) })).unwrap();
        assert_eq!(session_look(&node), Some(Look::Working(Some(5))));
        // one done and not read, before it; one failed and not read,
        // before that; one blocked -- stashed -- before them all
        node.set_window_status(&mut log, b, Some(status(State::Done))).unwrap();
        notify(&mut log, &mut node, b);
        assert_eq!(session_look(&node), Some(Look::Done { read: false }));
        node.set_window_status(&mut log, c, Some(status(State::Error))).unwrap();
        notify(&mut log, &mut node, c);
        assert_eq!(session_look(&node), Some(Look::Failed { read: false }));
        node.set_window_status(&mut log, a, Some(status(State::Blocked))).unwrap();
        node.stash_window(&mut log, a).unwrap();
        assert_eq!(session_look(&node), Some(Look::NeedsYou(None)));
        // the blocked one answered and the others read: nothing, though
        // the failure's status still stands
        node.set_window_status(&mut log, a, None).unwrap();
        take(&mut log, &mut node, b);
        take(&mut log, &mut node, c);
        assert_eq!(node.window_status(c).map(|s| s.state), Some(State::Error));
        assert_eq!(session_look(&node), None);
        assert_eq!((wanting(&node, b), wanting(&node, c)), (None, None));
    }

    #[test]
    fn what_finishes_in_the_window_with_the_keys_is_to_be_read_at_once() {
        let (mut log, mut node, col) = session();
        let w = term(&mut log, &mut node, col, Vec::new());
        let other = term(&mut log, &mut node, col, Vec::new());
        // at work, or blocked: nothing to read
        node.set_window_status(&mut log, w, Some(status(State::Working))).unwrap();
        assert!(!finished(&node, w));
        node.set_window_status(&mut log, w, Some(status(State::Blocked))).unwrap();
        notify(&mut log, &mut node, w);
        assert!(!finished(&node, w));
        // done, or failed, its notification standing: to be read -- and
        // only by the keys being in it
        for state in [State::Done, State::Error] {
            node.set_window_status(&mut log, w, Some(status(state))).unwrap();
            notify(&mut log, &mut node, w);
            assert!(finished(&node, w) && !finished(&node, other));
            // read (as `Acme::attend` reads it, taking the notification):
            // not again
            take(&mut log, &mut node, w);
            assert!(!finished(&node, w));
        }
    }

    #[test]
    fn the_wave_is_manifolds() {
        // Manifold's `StatusGlyph.dotLight`, worked by hand: a round of
        // 1.2 s; a dot up from 0.35 over the round's first 17%, down
        // again by 45%, dim for the rest; each 0.2 s after the one before
        let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
        for (i, phase, want) in [
            (0, 0.0, 0.35),
            (0, 0.102, 0.675),  // half way up: t = 0.085
            (0, 0.204, 1.0),    // t = 0.17
            (0, 0.372, 0.675),  // half way down: t = 0.31
            (0, 0.54, 0.35),    // t = 0.45
            (0, 0.9, 0.35),
            (0, 1.2, 0.35),     // round again
            (0, 1.404, 1.0),
            (1, 0.404, 1.0),    // the second, 0.2 s on
            (2, 0.604, 1.0),    // the third, 0.4 s on
            (1, 0.0, 0.35),     // before its turn: the round before's rest
            (2, 0.1, 0.35),
        ] {
            assert!(near(light(i, phase), want), "dot {i} at {phase}: {} not {want}", light(i, phase));
        }
        // never dimmer than dim nor brighter than lit
        for k in 0..240 {
            for i in 0..DOTS {
                let l = light(i, k as f64 * 0.01);
                assert!((DIM..=1.).contains(&l), "dot {i} at {k}: {l}");
            }
        }
        // by the clock, whose seconds are many: the same wave
        assert!(light(0, 1_500_000_000. * PERIOD + 0.204) > 0.99);
        // work saying how far: the dots lit that far, left to right
        assert_eq!([0, 1, 2].map(|i| lit(i, 0)), [DIM, DIM, DIM]);
        assert_eq!([0, 1, 2].map(|i| lit(i, 100)), [1., 1., 1.]);
        assert!(near(lit(0, 50), 1.) && near(lit(1, 50), DIM + (1. - DIM) * 0.5) && near(lit(2, 50), DIM));
        assert_eq!(lit(2, 200), 1., "past the end is the end");
        // where they stand in a glyph 13 across: 3 wide, 4.5 apart
        assert_eq!(dots(13.), (3., [2., 6.5, 11.]));
    }
}
