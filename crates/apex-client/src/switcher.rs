//! ctrl-tab: the connected sessions, the title bar's tabs, walked as
//! Manifold walks its spaces. A press begins the walk on the session
//! last settled on before this one, and each press more goes one on
//! (ctrl-shift-tab: one back); nothing is shown and nothing switched
//! while it goes. Control let go quickly, the window goes to the one
//! chosen, sliding in over this one -- so a tap is the last session, two
//! the one before it -- and nothing else is seen. Held past a moment
//! (`HOLD`, Manifold's), the cards come up over the window: a card a
//! session, in the walk's order, each its screen sketched (`sketch`, the
//! sidebar's preview's drawing) over its name, its host and what waits
//! there, the one chosen ringed in the accent. The presses then move the
//! ring, as the arrows do and the pointer once it moves, the window
//! behind staying as it is; control let go, or a click on a card, goes
//! to the one chosen, and escape puts the cards away with the window
//! where the walk began. The order is the one when control was pressed
//! and holds while it is held, most recently settled on first (this one,
//! then the parked ones), so the presses walk the list rather than
//! bouncing between the last two.
//!
//! ⌘⇧\ (or ⌘'): all the sessions at once, as Mission Control shows the
//! windows -- the same cards as the walk's, as large as the window
//! allows and all of them, in the sidebar's order, each tile with the
//! room saying more of what its window holds. The window shrinks into
//! its card as the grid comes up (drawn small as it goes, `miniature`,
//! and dissolving into its sketch); one ring (the accent's) is on the
//! card chosen, and is at once on the one under the pointer or the
//! arrows' next; a click or return goes to it, its session's window
//! growing out of the card to fill this one. Escape, ⌘⇧\ again or a
//! click off the cards goes back to this one the same way. The cards
//! are made when the grid comes up and again when a session changes;
//! standing still, it asks for no frames.

use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{div, px, rgb, AnyElement, Context, FontWeight, MouseButton, Window};

use crate::app::Acme;
use crate::glide::ease;
use crate::miniature::{snapshot, Mini};
use crate::pool::{Pool, TabId};

/// How long a session takes to slide in.
const SLIDE: Duration = Duration::from_millis(220);
/// The label over a card: its session's initial and name.
const LABEL: f32 = 26.;
/// How long the overview takes to come up, and to go (a card growing to
/// the window).
const OVERVIEW_RISE: Duration = Duration::from_millis(260);
const OVERVIEW_PICK: Duration = Duration::from_millis(240);
/// Round a session's window drawn small (`session_card`).
const CARD_R: f32 = 12.;

/// How long control is held before the cards show: Manifold's moment
/// (its `spaceSwitchShow`, 0.2 s). Let go sooner, the walk switches with
/// nothing shown.
pub const HOLD: Duration = Duration::from_millis(200);

/// The walk itself, apart from what draws it: the sessions in the order
/// they are walked, the one chosen, and whether the cards are up.
#[derive(Clone, Debug, PartialEq)]
pub struct Walk {
    /// The connected sessions (the tabs), most recently settled on first
    /// as they were when control was pressed: this window's, where the
    /// walk began, then the parked ones.
    pub entries: Vec<TabId>,
    pub index: usize,
    /// The cards are up (control was held past `HOLD`).
    pub shown: bool,
    /// Which way the last step went: 1 on, -1 back -- the side the
    /// session gone to slides in from.
    pub dir: f32,
    /// Where the pointer was when the cards came up. Until it is
    /// somewhere else it chooses nothing: the cards came under it, it
    /// did not go to one.
    rest: Option<(f32, f32)>,
}

impl Walk {
    /// The walk begun by a press (`back`: with shift), on the session
    /// before this one or the one after. None with fewer than two
    /// sessions: there is nowhere to go.
    pub fn begin(entries: Vec<TabId>, back: bool) -> Option<Walk> {
        if entries.len() < 2 {
            return None;
        }
        let mut w = Walk { entries, index: 0, shown: false, dir: 1., rest: None };
        w.step(back);
        Some(w)
    }

    /// A press more: the next session, or the one before, round the list.
    pub fn step(&mut self, back: bool) {
        let n = self.entries.len();
        self.index = if back { (self.index + n - 1) % n } else { (self.index + 1) % n };
        self.dir = if back { -1. } else { 1. };
    }

    /// An arrow up or down with the cards in rows of `cols`: the card
    /// over or under the one chosen, when there is one.
    pub fn step_rows(&mut self, down: bool, cols: usize) {
        let to = if down { Some(self.index + cols).filter(|&i| i < self.entries.len()) } else { self.index.checked_sub(cols) };
        if let Some(i) = to {
            self.pick(i);
        }
    }

    /// Control has been held past `HOLD`: the cards come up, the pointer
    /// at `pointer`.
    pub fn show(&mut self, pointer: (f32, f32)) {
        self.shown = true;
        self.rest = Some(pointer);
    }

    /// The pointer at `at`, over card `over`: chosen, once the pointer
    /// has moved from where the cards found it. True when the choice
    /// changed.
    pub fn pointer(&mut self, at: (f32, f32), over: usize) -> bool {
        if self.rest.is_some_and(|r| (r.0 - at.0).abs() < 2. && (r.1 - at.1).abs() < 2.) {
            return false;
        }
        self.rest = None;
        let was = self.index;
        self.pick(over);
        self.index != was
    }

    /// Card `i` chosen outright (a click on it, an arrow).
    pub fn pick(&mut self, i: usize) {
        if i < self.entries.len() && i != self.index {
            self.dir = if i < self.index { -1. } else { 1. };
            self.index = i;
        }
    }

    /// Control let go: the session to go to, and from which side. None
    /// when the walk has come round to where it began.
    pub fn release(self) -> Option<(TabId, f32)> {
        (self.index != 0).then(|| (self.entries[self.index], self.dir))
    }
}

/// What tells one state of a session's replica from the next: how far
/// each of its shards has been applied.
type Stamp = std::collections::BTreeMap<apex_core::Shard, apex_core::Seq>;

/// A session's card, as it was made when the cards came up and again
/// when its session has changed since (`switcher_refresh`): not each
/// frame.
#[derive(Clone)]
pub(crate) struct Card {
    id: TabId,
    name: String,
    /// Its host, when it is not this Mac.
    host: Option<String>,
    /// What its tab is doing when it is not simply up, as its sidebar
    /// row says it: "connecting…", "offline".
    word: Option<String>,
    /// A tool there wants the user (pjw's face on its row).
    notified: bool,
    /// The most pressing status of its windows: its icon, what it says,
    /// and whether it asks for the user (`sidebar::waiting`).
    waits: Option<(Option<usize>, String, bool)>,
    /// Its screen sketched; none while it has no replica here (still
    /// attaching, its link down).
    sketch: Option<std::rc::Rc<crate::sketch::Sketch>>,
    stamp: Option<Stamp>,
}

impl Card {
    /// Is it drawn as `other` is? (The sketch by its stamp.)
    fn same(&self, other: &Card) -> bool {
        (self.id, &self.name, &self.host, &self.word, self.notified, &self.waits, &self.stamp) == (other.id, &other.name, &other.host, &other.word, other.notified, &other.waits, &other.stamp)
    }
}

/// The walk under way in a window (control held): the walk, and its
/// cards once they are up.
pub struct Switcher {
    pub walk: Walk,
    /// Which walk this is, for the timer that shows its cards.
    serial: u64,
    cards: Vec<Card>,
    /// The first row of cards shown, when there are more rows than fit.
    first: usize,
}

impl Switcher {
    /// The cards are up: the keys and the clicks are theirs.
    pub fn shown(&self) -> bool {
        self.walk.shown
    }
}

/// The cards' grid: at most this many across, and this many rows at
/// once (more: the rows scroll, following the ring).
const COLS: usize = 4;
const ROWS: usize = 3;
/// A card's picture: its width at most and at least, and its shape (its
/// width over its height), which every card has whatever its session's
/// own -- a session's sketch is fitted into it.
const CARD_MAX: f32 = 280.;
const CARD_MIN: f32 = 120.;
const CARD_ASPECT: f32 = 1.6;
/// Under a card's picture: its name's row and the row of what waits.
const UNDER: f32 = 40.;
/// Round a card: the ring's width and the room between it and the card.
const RING: f32 = 2.5;
const RING_GAP: f32 = 4.;
/// Between cards, and between them and the panel's edge.
const CARD_GAP: f32 = 6.;
const PANEL_PAD: f32 = 12.;
/// The line under the rows that says there are more.
const MORE_H: f32 = 20.;
/// The widest an overview's card is, of the window's width.
const OVERVIEW_MAX: f32 = 0.45;

/// How the cards are laid out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rows {
    pub cols: usize,
    /// The rows shown at once, of `total`.
    pub rows: usize,
    pub total: usize,
    /// A card's picture's width and height.
    pub w: f32,
    pub h: f32,
}

impl Rows {
    /// A card's whole width and height: its picture, what is under it,
    /// and the ring's room round both.
    pub fn cell(&self) -> (f32, f32) {
        let out = 2. * (RING + RING_GAP);
        (self.w + out, self.h + UNDER + out)
    }

    /// The panel's width and height.
    pub fn panel(&self) -> (f32, f32) {
        let (cw, ch) = self.cell();
        let more = if self.total > self.rows { MORE_H } else { 0. };
        (2. * PANEL_PAD + self.cols as f32 * cw + (self.cols as f32 - 1.) * CARD_GAP, 2. * PANEL_PAD + self.rows as f32 * ch + (self.rows as f32 - 1.) * CARD_GAP + more)
    }
}

/// `n` cards in rows of `cols` in a window `vw` by `vh`, at most
/// `most` rows of them at once: the cards as large as fit (to `max`
/// wide), the whole within the window with a margin.
fn laid(n: usize, cols: usize, most: usize, max: f32, vw: f32, vh: f32) -> Rows {
    let cols = cols.max(1);
    let total = n.max(1).div_ceil(cols);
    let shown = total.min(most);
    let out = 2. * (RING + RING_GAP);
    let across = (0.92 * vw - 2. * PANEL_PAD - (cols as f32 - 1.) * CARD_GAP) / cols as f32 - out;
    let more = if total > shown { MORE_H } else { 0. };
    let down = ((0.9 * vh - 2. * PANEL_PAD - more - (shown as f32 - 1.) * CARD_GAP) / shown as f32 - UNDER - out) * CARD_ASPECT;
    let w = across.min(down).min(max).max(CARD_MIN).floor();
    Rows { cols, rows: shown, total, w, h: (w / CARD_ASPECT).floor() }
}

/// The walk's cards, `n` of them: rows of at most `COLS`, at most `ROWS`
/// of them at once, a card `CARD_MAX` wide at most.
pub fn rows(n: usize, vw: f32, vh: f32) -> Rows {
    laid(n, n.clamp(1, COLS), ROWS, CARD_MAX, vw, vh)
}

/// The overview's cards, all `n` at once: in as many columns as make
/// them largest (of two ways as large, the wider), none over
/// `OVERVIEW_MAX` of the window's width.
pub fn overview_rows(n: usize, vw: f32, vh: f32) -> Rows {
    let n = n.max(1);
    (1..=n).map(|cols| laid(n, cols, usize::MAX, OVERVIEW_MAX * vw, vw, vh)).reduce(|a, b| if b.w >= a.w { b } else { a }).unwrap_or_else(|| laid(n, 1, usize::MAX, OVERVIEW_MAX * vw, vw, vh))
}

/// The first row shown, of `rows` shown at once, so that `row` is among
/// them: `first` when it already is, else moved the least that shows it.
pub fn scrolled(first: usize, row: usize, rows: usize) -> usize {
    if row < first {
        row
    } else if row >= first + rows {
        row + 1 - rows
    } else {
        first
    }
}

/// The session shown sliding in over the one it replaced: which way
/// (1 from the right, -1 from the left), since when, and the one it
/// replaced as it was, sliding out.
pub struct SwitchSlide {
    dir: f32,
    at: Instant,
    outgoing: Option<std::rc::Rc<Mini>>,
}

impl SwitchSlide {
    /// How far across the window the incoming session still is, 0 to 1.
    fn left(&self) -> f32 {
        1. - ease(self.at.elapsed().as_secs_f32() / SLIDE.as_secs_f32())
    }
}

/// The overview (⌘⇧\): when it came up, the card chosen (the ring's),
/// and the card gone to and when (growing to fill the window).
pub struct Overview {
    opened: Instant,
    focus: usize,
    picked: Option<(TabId, Instant)>,
    /// Every session's card, in the sidebar's order.
    cards: Vec<Card>,
}

/// A rectangle, left, top, width, height.
type Box4 = (f32, f32, f32, f32);

fn mix(a: Box4, b: Box4, k: f32) -> Box4 {
    (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k, a.2 + (b.2 - a.2) * k, a.3 + (b.3 - a.3) * k)
}

impl Acme {
    fn switcher_entries(&self, cx: &Context<Self>) -> Vec<TabId> {
        let mut out: Vec<TabId> = vec![self.tab];
        for id in Pool::by_recency(cx) {
            if !out.contains(&id) {
                out.push(id);
            }
        }
        out
    }

    /// Session `id` shown, sliding in from `dir`'s side over this one.
    fn slide_to(&mut self, id: TabId, dir: f32, window: &mut Window, cx: &mut Context<Self>) {
        if id == self.tab {
            return;
        }
        let t = crate::theme::theme();
        let outgoing = (self.connected && self.waiting.is_none()).then(|| std::rc::Rc::new(snapshot(&self.node, &t)));
        self.switch_to(id, window, cx);
        self.switch_slide = Some(SwitchSlide { dir, at: Instant::now(), outgoing });
        cx.notify();
    }

    /// ctrl-tab (`back`: ctrl-shift-tab): the walk begun, or gone a step
    /// on. Nothing is shown for it and nothing switched: the cards come
    /// up if control is still held in a moment (`switcher_held`), and the
    /// window goes to the session chosen when control is let go
    /// (`switcher_commit`).
    pub fn switcher_step(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = self.switcher.as_mut() {
            s.walk.step(back);
            if s.shown() {
                self.switcher_follow(window);
                cx.notify();
            }
            return;
        }
        let Some(walk) = Walk::begin(self.switcher_entries(cx), back) else { return };
        self.switcher_serial += 1;
        let serial = self.switcher_serial;
        self.switcher = Some(Switcher { walk, serial, cards: Vec::new(), first: 0 });
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(HOLD).await;
            let _ = this.update_in(cx, |acme, window, cx| acme.switcher_held(serial, window, cx));
        })
        .detach();
    }

    /// A moment after walk `serial` began: control still held, its cards
    /// come up. Let go where it was not heard (a page had the keys), the
    /// walk ends as the key coming up ends it.
    fn switcher_held(&mut self, serial: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.switcher.as_ref().is_some_and(|s| s.serial == serial && !s.shown()) {
            return;
        }
        if !crate::web::modifiers_down().1 {
            return self.switcher_commit(window, cx);
        }
        let entries = self.switcher.as_ref().map(|s| s.walk.entries.clone()).unwrap_or_default();
        let cards: Vec<Card> = entries.iter().filter_map(|&id| self.switcher_card(id, None, cx)).collect();
        let at = (f32::from(self.last_mouse.x), f32::from(self.last_mouse.y));
        if let Some(s) = self.switcher.as_mut() {
            // (a session let go of since the walk began has no card)
            s.walk.entries.retain(|id| cards.iter().any(|c| c.id == *id));
            s.walk.index = s.walk.index.min(s.walk.entries.len().saturating_sub(1));
            s.cards = cards;
            s.walk.show(at);
        }
        self.switcher_follow(window);
        cx.notify();
    }

    /// The rows scrolled so that the card chosen is among those shown.
    fn switcher_follow(&mut self, window: &Window) {
        let vp = window.viewport_size();
        let Some(s) = self.switcher.as_mut() else { return };
        let r = rows(s.cards.len(), f32::from(vp.width), f32::from(vp.height));
        s.first = scrolled(s.first, s.walk.index / r.cols, r.rows).min(r.total - r.rows);
    }

    /// Session `id`'s card as it is now; its sketch `was`'s, when the
    /// session has not changed since that was made.
    fn switcher_card(&self, id: TabId, was: Option<&Card>, cx: &gpui::App) -> Option<Card> {
        let tab = Pool::tab(cx, id)?;
        let current = id == self.tab;
        let parked = Pool::parked_nodes(cx);
        let node = if current { (self.connected && self.waiting.is_none()).then_some(&self.node) } else { parked.iter().find(|(p, _, _)| *p == id).map(|(_, _, n)| *n) };
        let stamp = node.map(|n| n.state.applied.clone());
        let sketch = match was.filter(|w| w.stamp == stamp).and_then(|w| w.sketch.clone()) {
            Some(s) => Some(s),
            None => node.map(|n| std::rc::Rc::new(self.session_sketch(id, n))),
        };
        Some(Card {
            id,
            name: if current && self.in_process() { "in-process".to_string() } else { tab.url.session.clone() },
            host: (!tab.url.is_local()).then(|| tab.url.arg.clone()),
            word: self.tab_word(&tab, cx),
            notified: !current && self.tab_notified(id, cx),
            waits: node.and_then(crate::sidebar::waiting),
            sketch,
            stamp,
        })
    }

    /// Session `id` sketched from its replica `node`; the shown one's
    /// pages under their own names, which this window has.
    fn session_sketch(&self, id: TabId, node: &apex_core::Node) -> crate::sketch::Sketch {
        let s = crate::sketch::sketch(node);
        if id == self.tab { s.titled(|w| self.webs.title(w).map(str::to_string)) } else { s }
    }

    /// Every tick while cards are up (the walk's, the overview's): a
    /// card whose session has changed since it was made is made again,
    /// and the overview's are made over when a session has come or gone.
    /// True when any was, for the cards to be drawn again; nothing is
    /// drawn while they are still.
    pub fn switcher_refresh(&mut self, cx: &gpui::App) -> bool {
        let mut changed = false;
        if let Some(cards) = self.switcher.as_ref().filter(|s| s.shown()).map(|s| &s.cards) {
            let fresh = self.cards_changed(cards, cx);
            let cards = &mut self.switcher.as_mut().unwrap().cards;
            for (c, f) in cards.iter_mut().zip(fresh) {
                if let Some(f) = f {
                    (*c, changed) = (f, true);
                }
            }
        }
        if let Some(o) = self.overview.as_ref() {
            let ids: Vec<TabId> = Pool::tabs(cx).iter().map(|t| t.id).collect();
            if ids.iter().ne(o.cards.iter().map(|c| &c.id)) {
                let chosen = o.cards.get(o.focus).map(|c| c.id);
                let cards: Vec<Card> = ids.iter().filter_map(|&id| self.switcher_card(id, o.cards.iter().find(|c| c.id == id), cx)).collect();
                let o = self.overview.as_mut().unwrap();
                o.focus = cards.iter().position(|c| Some(c.id) == chosen).unwrap_or(0);
                (o.cards, changed) = (cards, true);
            } else {
                let fresh = self.cards_changed(&o.cards, cx);
                let cards = &mut self.overview.as_mut().unwrap().cards;
                for (c, f) in cards.iter_mut().zip(fresh) {
                    if let Some(f) = f {
                        (*c, changed) = (f, true);
                    }
                }
            }
        }
        changed
    }

    /// For each of `cards`, the card to put in its place: none for one
    /// that would be drawn as it is.
    fn cards_changed(&self, cards: &[Card], cx: &gpui::App) -> Vec<Option<Card>> {
        cards.iter().map(|c| self.switcher_card(c.id, Some(c), cx).filter(|f| !f.same(c))).collect()
    }

    /// Card `c`'s face, the same wherever a session's card is drawn (the
    /// walk, the overview): its picture `w` by `h` -- its screen
    /// sketched and fitted into the card's shape, each tile showing
    /// `most` of its lines at most; with no replica here, what its tab is
    /// doing -- and under it its name, its host when it is not this Mac,
    /// and what waits there.
    fn card_face(&self, c: &Card, w: f32, h: f32, chosen: bool, most: usize) -> gpui::Div {
        let t = crate::theme::theme();
        let current = c.id == self.tab;
        let picture = match &c.sketch {
            Some(k) => k.picture(w.min(h * k.aspect.max(0.1)), &t, most),
            None => div().text_size(px(12.)).text_color(rgb(t.text_dim)).child(c.word.clone().unwrap_or_else(|| "not connected".to_string())).into_any_element(),
        };
        let disc = if current { t.accent } else { crate::sidebar::avatar_idle(crate::theme::is_dark()) };
        let initial = c.name.chars().next().map(|x| x.to_uppercase().to_string()).unwrap_or_else(|| "·".into());
        let name = div()
            .h(px(20.))
            .flex()
            .items_center()
            .gap(px(6.))
            .child(div().flex_none().size(px(14.)).rounded_full().flex().items_center().justify_center().bg(rgb(disc)).text_color(rgb(t.initial_ink(disc))).text_size(px(9.)).font_weight(crate::fonts::weight(FontWeight::BOLD)).child(initial))
            .child(div().flex_1().min_w_0().truncate().text_size(px(12.5)).font_weight(crate::fonts::weight(if chosen { FontWeight::MEDIUM } else { FontWeight::NORMAL })).text_color(rgb(t.panel_text)).child(c.name.clone()))
            .when(c.notified, |d| d.child(div().flex_none().child(crate::shell::pjw(13., t.panel_text))))
            .when_some(c.host.clone(), |d, host| d.child(div().flex_none().max_w(px(w * 0.45)).truncate().text_size(px(11.)).text_color(rgb(t.panel_dim)).child(host)));
        // under its name what waits there, as its windows' rows in the
        // sidebar say it; else what its tab is doing, or what it has put
        // away
        let under = match (&c.waits, &c.word, &c.sketch) {
            (Some((icon, text, asks)), _, _) => {
                let ink = if *asks { crate::text_element::mix(t.stale, t.panel_text, 0.45) } else { t.panel_dim };
                div().flex().items_center().gap(px(4.)).text_color(rgb(ink)).children(icon.map(|i| crate::sidebar::icon_element(i, 11., ink))).child(div().flex_1().min_w_0().truncate().child(text.clone()))
            }
            (None, Some(word), Some(_)) => div().truncate().child(word.clone()),
            (None, _, Some(k)) if k.stashed > 0 => div().truncate().child(k.stashed_words()),
            _ => div(),
        };
        div()
            .flex()
            .flex_col()
            .font_family(crate::fonts::ui())
            .child(div().flex_none().w(px(w)).h(px(h)).rounded(px(6.)).overflow_hidden().bg(rgb(crate::text_element::ground(&t))).flex().items_center().justify_center().child(picture))
            .child(div().flex_none().h(px(UNDER)).pt(px(4.)).px(px(2.)).flex().flex_col().child(name).child(under.h(px(14.)).text_size(px(11.)).line_height(px(14.)).text_color(rgb(t.panel_dim))))
    }

    /// A card's cell, `r`'s size: its face with the ring's room round it,
    /// the ring there when it is the one chosen (so no ring is ever
    /// clipped, and none moves a card).
    fn card_cell(&self, c: &Card, r: &Rows, chosen: bool, most: usize) -> gpui::Div {
        let t = crate::theme::theme();
        let (cw, ch) = r.cell();
        div()
            .flex_none()
            .w(px(cw))
            .h(px(ch))
            .p(px(RING_GAP))
            .rounded(px(10.))
            .border(px(RING))
            .border_color(if chosen { gpui::Hsla::from(rgb(t.accent)) } else { gpui::transparent_black() })
            .cursor_pointer()
            .child(self.card_face(c, r.w, r.h, chosen, most))
    }

    /// Control let go (or a click on the card chosen): the window goes
    /// to the session chosen, sliding in, and that is where it has
    /// settled; the cards, if they were up, are gone.
    pub fn switcher_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.switcher.take() else { return };
        // (one let go of while the walk went on is nowhere to go)
        if let Some((id, dir)) = s.walk.release().filter(|(id, _)| Pool::tab(cx, *id).is_some()) {
            self.slide_to(id, dir, window, cx);
        }
        Pool::note_settled(cx, self.tab);
        cx.notify();
    }

    /// Escape with control still held: the walk over, the window where
    /// it began.
    pub fn close_switcher(&mut self, cx: &mut Context<Self>) {
        self.switcher = None;
        cx.notify();
    }

    /// A key while the walk goes on (control held): escape ends it; with
    /// the cards up the arrows move the ring and return goes to its
    /// card. Every other key is swallowed.
    pub fn switcher_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let vp = window.viewport_size();
        let Some(s) = self.switcher.as_mut() else { return };
        if key == "escape" {
            return self.close_switcher(cx);
        }
        if !s.shown() {
            return;
        }
        let cols = rows(s.cards.len(), f32::from(vp.width), f32::from(vp.height)).cols;
        match key {
            "left" => s.walk.step(true),
            "right" => s.walk.step(false),
            "up" => s.walk.step_rows(false, cols),
            "down" => s.walk.step_rows(true, cols),
            "enter" => return self.switcher_commit(window, cx),
            _ => return,
        }
        self.switcher_follow(window);
        cx.notify();
    }

    /// The cards, over the window: a panel in its middle, a card a
    /// session in the walk's order, the ring on the one chosen.
    pub fn switcher_overlay(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = self.switcher.as_ref().filter(|s| s.shown())?;
        let t = crate::theme::theme();
        let vp = window.viewport_size();
        let r = rows(s.cards.len(), f32::from(vp.width), f32::from(vp.height));
        let (pw, ph) = r.panel();
        let shadow = gpui::BoxShadow { color: gpui::hsla(0., 0., 0., 0.2), offset: gpui::point(px(0.), px(6.)), blur_radius: px(24.), spread_radius: px(0.), inset: false };
        let mut grid = div().flex().flex_col().gap(px(CARD_GAP));
        let first = s.first.min(r.total - r.rows);
        for row in first..first + r.rows {
            let mut line = div().flex().flex_row().gap(px(CARD_GAP)).justify_center();
            for i in row * r.cols..((row + 1) * r.cols).min(s.cards.len()) {
                let c = &s.cards[i];
                let id = c.id;
                line = line.child(
                    self.card_cell(c, &r, i == s.walk.index, crate::card::GLANCE)
                        .id(("switcher-card", i))
                        // the pointer chooses once it has moved: the
                        // cards coming up under it is no choice
                        .on_mouse_move(cx.listener(move |this, e: &gpui::MouseMoveEvent, _, cx| {
                            let at = (f32::from(e.position.x), f32::from(e.position.y));
                            if this.switcher.as_mut().is_some_and(|s| s.walk.pointer(at, i)) {
                                cx.notify();
                            }
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                if let Some(s) = this.switcher.as_mut().filter(|s| s.walk.entries.get(i) == Some(&id)) {
                                    s.walk.pick(i);
                                    // (a click on where the walk began
                                    // stays there, from whichever side)
                                    this.switcher_commit(window, cx);
                                }
                                cx.stop_propagation();
                            }),
                        ),
                );
            }
            grid = grid.child(line);
        }
        // more rows than fit: which of them these are (the ring, going
        // on, brings the others)
        let more = (r.total > r.rows).then(|| div().h(px(MORE_H)).flex().items_end().justify_center().text_size(px(11.)).text_color(rgb(t.panel_dim)).child(format!("rows {}–{} of {}", first + 1, first + r.rows, r.total)));
        let panel = div()
            .relative()
            .flex_none()
            .w(px(pw))
            .h(px(ph))
            .p(px(PANEL_PAD))
            .bg(rgb(t.panel_bg))
            .border(px(crate::shell::HAIRLINE))
            .border_color(rgb(t.panel_border))
            .rounded(px(12.))
            .shadow(vec![shadow])
            .flex()
            .flex_col()
            .font_family(crate::fonts::ui())
            .child(self.overlay_mark())
            .child(grid)
            .children(more);
        Some(
            div()
                .id("switcher")
                .absolute()
                .top(px(0.))
                .left(px(0.))
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgba(crate::shell::veil()))
                // a press off the cards is the cards' all the same: the
                // window behind takes nothing while they are up
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                .child(panel)
                .into_any_element(),
        )
    }

    /// Where the content is drawn across while a session slides in (0
    /// once it has), and the one it replaced drawn beside it, sliding
    /// out, in a box `width` wide from `left` across.
    pub fn switch_slide(&mut self, window: &mut Window, left: f32, width: f32, height: f32) -> (f32, Option<AnyElement>) {
        let Some(s) = self.switch_slide.as_ref() else { return (0., None) };
        let k = s.left();
        if k <= 0. {
            self.switch_slide = None;
            return (0., None);
        }
        window.request_animation_frame();
        let off = s.dir * width * k;
        let out = s.outgoing.clone().map(|m| {
            let x = off - s.dir * width;
            let t = crate::theme::theme();
            let body = gpui::canvas(|_, _, _| {}, move |b, _, window, cx| m.paint(b, window, cx)).size_full();
            div()
                .absolute()
                .left(px(left))
                .top(px(0.))
                .w(px(width))
                .h(px(height))
                .overflow_hidden()
                .child(div().absolute().left(px(x)).top(px(0.)).w(px(width)).h(px(height)).bg(rgb(t.column)).child(body))
                .into_any_element()
        });
        (off, out)
    }

    /// ⌘⇧\: the overview up, or away (back to this session, as escape).
    pub fn toggle_overview(&mut self, cx: &mut Context<Self>) {
        match &self.overview {
            Some(_) => self.overview_pick(self.tab, cx),
            None => {
                let cards: Vec<Card> = Pool::tabs(cx).iter().filter_map(|t| self.switcher_card(t.id, None, cx)).collect();
                let focus = cards.iter().position(|c| c.id == self.tab).unwrap_or(0);
                self.overview = Some(Overview { opened: Instant::now(), focus, picked: None, cards });
            }
        }
        cx.notify();
    }

    /// Session `id` chosen in the overview: its window grows out of its
    /// card to fill this one, and then it is gone to (`overview_tick`).
    fn overview_pick(&mut self, id: TabId, cx: &mut Context<Self>) {
        let Some(o) = self.overview.as_mut() else { return };
        if o.picked.is_some() {
            return;
        }
        if let Some(i) = o.cards.iter().position(|c| c.id == id) {
            o.focus = i;
        }
        o.picked = Some((id, Instant::now()));
        cx.notify();
    }

    /// The ring to card `i` (the pointer on it, an arrow), at once.
    fn overview_focus(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(o) = self.overview.as_mut() else { return };
        if o.picked.is_some() || o.focus == i {
            return;
        }
        o.focus = i;
        cx.notify();
    }

    /// A key while the overview is up: the arrows move the ring through
    /// the grid, return goes to its card, escape back to this one.
    pub fn overview_key(&mut self, key: &str, window: &Window, cx: &mut Context<Self>) {
        let Some(o) = self.overview.as_ref() else { return };
        let n = o.cards.len();
        if n == 0 || o.picked.is_some() {
            return;
        }
        let vp = window.viewport_size();
        let cols = overview_rows(n, f32::from(vp.width), f32::from(vp.height)).cols;
        let f = o.focus;
        let to = match key {
            "left" => f.checked_sub(1),
            "right" | "tab" => (f + 1 < n).then_some(f + 1),
            "up" => f.checked_sub(cols),
            "down" => (f + cols < n).then_some(f + cols),
            "enter" => {
                if let Some(id) = o.cards.get(f).map(|c| c.id) {
                    self.overview_pick(id, cx);
                }
                return;
            }
            "escape" => {
                self.overview_pick(self.tab, cx);
                return;
            }
            _ => None,
        };
        if let Some(i) = to {
            self.overview_focus(i, cx);
        }
    }

    /// Each frame: a card gone to whose window has grown to fill this
    /// one is the session shown now, and the overview goes.
    pub fn overview_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, at)) = self.overview.as_ref().and_then(|o| o.picked) else { return };
        if at.elapsed() < OVERVIEW_PICK {
            return;
        }
        self.overview = None;
        if id != self.tab && Pool::tab(cx, id).is_some() {
            self.switch_to(id, window, cx);
        }
        Pool::note_settled(cx, self.tab);
        cx.notify();
    }

    /// Session `id`'s card, `w` by `h` (its window, small and live) with
    /// its label over it; the shown one's edge in the accent.
    pub(crate) fn session_card(&self, id: TabId, w: f32, h: f32, label_alpha: f32, cx: &mut Context<Self>) -> gpui::Div {
        let t = crate::theme::theme();
        let dark = crate::theme::is_dark();
        let avatar_idle = if dark { 0x58585C } else { 0xB8B8BC };
        let parked = Pool::parked_nodes(cx);
        let tabs = Pool::tabs(cx);
        let url = tabs.iter().find(|t| t.id == id).map(|t| t.url.clone());
        let name = url.as_ref().map(|u| u.session.clone()).unwrap_or_default();
        let shown = id == self.tab;
        let mini: Option<Mini> = if shown && self.connected {
            Some(snapshot(&self.node, &t))
        } else {
            parked.iter().find(|(p, _, _)| *p == id).map(|(_, _, n)| snapshot(n, &t))
        };
        let word = if mini.is_none() { Pool::state(cx, id).word().unwrap_or("not connected").to_string() } else { String::new() };
        let notified = self.tab_notified(id, cx);
        let initial = name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "·".into());
        let label = div()
            .h(px(LABEL))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .px(px(2.))
            .child(
                div()
                    .flex_none()
                    .size(px(16.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgb(if shown { t.accent } else { avatar_idle }))
                    .text_color(rgb(0xFFFFFF))
                    .text_size(px(9.))
                    .font_weight(crate::fonts::weight(FontWeight::BOLD))
                    .child(initial),
            )
            .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).font_weight(crate::fonts::weight(FontWeight::MEDIUM)).text_color(rgb(t.text)).child(name))
            .when(notified && !shown, |d| d.child(div().flex_none().child(crate::shell::pjw(13., t.accent))))
            .when_some(url.filter(|u| !u.is_local()).map(|u| u.arg), |d, host| d.child(div().flex_none().text_size(px(12.)).text_color(rgb(t.text_dim)).child(host)));
        let shadow = gpui::BoxShadow { color: gpui::hsla(0., 0., 0., 0.22), offset: gpui::point(px(0.), px(6.)), blur_radius: px(18.), spread_radius: px(0.), inset: false };
        let body = gpui::canvas(
            |_, _, _| {},
            move |b, _, window, cx| {
                if let Some(m) = &mini {
                    m.paint(b, window, cx);
                }
            },
        )
        .size_full();
        let holder = div()
            .relative()
            .w(px(w))
            .h(px(h))
            .rounded(px(CARD_R))
            .overflow_hidden()
            .bg(rgb(t.body_bg))
            .border_1()
            .border_color(rgb(t.panel_border))
            .shadow(vec![shadow])
            .child(body)
            .when(!word.is_empty(), |d| {
                d.child(div().absolute().top(px(0.)).left(px(0.)).size_full().flex().items_center().justify_center().text_size(px(13.)).text_color(rgb(t.text_dim)).child(word))
            });
        div().w(px(w)).flex().flex_col().font_family(crate::fonts::ui()).child(label.opacity(label_alpha)).child(holder)
    }

    /// The overview, over the whole window: every session a card (the
    /// walk's, `card_cell`, larger, its tiles with all their lines), in
    /// a grid as even as the window allows, in the sidebar's order, the
    /// ring on the one chosen. Coming up, this session's window is drawn
    /// small (`session_card`) shrinking from the window into its card
    /// and dissolving into it; going, the window of the one gone to
    /// grows out of its card the same way. Between the two nothing
    /// moves, and no frame is asked for.
    pub fn overview_overlay(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let o = self.overview.as_ref()?;
        let dark = crate::theme::is_dark();
        let n = o.cards.len();
        let vp = window.viewport_size();
        let (ww, wh) = (f32::from(vp.width), f32::from(vp.height));
        let r = overview_rows(n, ww, wh);
        let (cw, ch) = r.cell();
        let (pw, ph) = r.panel();
        let (x0, y0) = ((ww - pw) / 2. + PANEL_PAD, (wh - ph) / 2. + PANEL_PAD);
        // coming up, and going (the window of the one gone to growing)
        let rise = ease(o.opened.elapsed().as_secs_f32() / OVERVIEW_RISE.as_secs_f32());
        let (gone, go) = match o.picked {
            Some((id, at)) => (Some(id), ease(at.elapsed().as_secs_f32() / OVERVIEW_PICK.as_secs_f32())),
            None => (None, 0.),
        };
        // (going: until the tick has gone there, which a frame asks)
        if rise < 1. || gone.is_some() {
            window.request_animation_frame();
        }
        // where card `i` stands, and the picture in it
        let cell = |i: usize| -> (f32, f32) { (x0 + (i % r.cols) as f32 * (cw + CARD_GAP), y0 + (i / r.cols) as f32 * (ch + CARD_GAP)) };
        let picture = |i: usize| -> Box4 {
            let (x, y) = cell(i);
            (x + RING + RING_GAP, y + RING + RING_GAP, r.w, r.h)
        };
        let ground = if dark { 0x141414 } else { 0xEDEDED };
        // opaque once up: nothing of the window behind shows through
        let up = if gone.is_some() { 1. - go } else { rise };
        let mut overlay = div()
            .id("overview")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .bg(gpui::Hsla::from(rgb(ground)).opacity(up))
            // a click off the cards goes back to this session
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.overview_pick(this.tab, cx);
                    cx.stop_propagation();
                }),
            )
            .child(self.overlay_mark());
        for (i, c) in o.cards.iter().enumerate() {
            let id = c.id;
            let (x, y) = cell(i);
            overlay = overlay.child(
                self.card_cell(c, &r, i == o.focus, crate::card::LINES)
                    .id(("overview-card", i))
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .opacity(up)
                    .hover_listener_mode(gpui::HoverListenerMode::InputModalityAware)
                    .on_hover(cx.listener(move |this, on: &bool, _, cx| {
                        if *on {
                            this.overview_focus(i, cx);
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.overview_pick(id, cx);
                            cx.stop_propagation();
                        }),
                    ),
            );
        }
        // the window between its card and this one: this session's as
        // the grid comes up, the one gone to as it goes -- drawn small
        // and live for the moment it takes, over its sketch, which it
        // dissolves into (or out of)
        let full: Box4 = (self.left(), self.top(), ww - self.left(), wh - self.top());
        let moving = match gone {
            Some(id) => o.cards.iter().position(|c| c.id == id).map(|i| (id, mix(picture(i), full, go), go.min(0.5) * 2.)),
            None if rise < 1. => o.cards.iter().position(|c| c.id == self.tab).map(|i| (self.tab, mix(full, picture(i), rise), 1. - rise * rise)),
            None => None,
        };
        if let Some((id, (x, y, w, h), alpha)) = moving {
            overlay = overlay.child(div().absolute().left(px(x)).top(px(y - LABEL)).opacity(alpha).child(self.session_card(id, w, h, 0., cx)));
        }
        Some(overlay.into_any_element())
    }
}

impl Acme {
    /// The pointer on a session's tile in the sidebar: its card beside
    /// the tile -- for a session attached here and not the one shown,
    /// the walk's card (`card_face`): its screen sketched (`sketch`) --
    /// its windows where they are, what each is, its name and what it
    /// says for itself -- rather than drawn small, which says less for
    /// being finer, over its name, its host and what waits there; for
    /// any other, its name and its host, and what its tab is doing. A
    /// host that did not answer is said to be unreachable.
    pub fn session_preview(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // only while the sidebar is shown, and not under a tile's menu
        if !self.sidebar_shown() || self.tile_menu.is_some() {
            return None;
        }
        let i = self.tile_hover?;
        let at = self.sidebar_rows.borrow().get(&i).copied()?;
        let tile = self.sidebar_tiles(cx).into_iter().nth(i)?;
        let t = crate::theme::theme();
        // made again when the session has changed, not each frame
        let card = match tile.who {
            crate::sidebar::Who::Tab(id) if id != self.tab => {
                let was = self.preview_card.borrow().as_ref().filter(|c| c.id == id).cloned();
                let card = self.switcher_card(id, was.as_ref(), cx);
                *self.preview_card.borrow_mut() = card.clone();
                card.filter(|c| c.sketch.is_some())
            }
            _ => None,
        };
        let w = 320f32;
        let unreachable = tile.down.then(|| div().px(px(8.)).pb(px(6.)).text_size(px(11.)).text_color(rgb(t.panel_dim)).child("unreachable: as its host last said"));
        let face = match &card {
            Some(c) => {
                let h = c.sketch.as_ref().map_or(w / CARD_ASPECT, |k| k.height(w)).min(w);
                self.card_face(c, w, h, false, crate::card::GLANCE).p(px(6.))
            }
            // no replica here (the one shown, one not open, one still
            // coming): its name, where it is, and what its tab is doing
            None => {
                let word = match &tile.who {
                    crate::sidebar::Who::Tab(id) => Pool::tab(cx, *id).and_then(|tab| self.tab_word(&tab, cx)),
                    crate::sidebar::Who::Known(_) => Some("not open here".to_string()),
                };
                div()
                    .px(px(10.))
                    .py(px(6.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .font_family(crate::fonts::ui())
                    .child(div().flex_none().text_size(px(12.5)).font_weight(crate::fonts::weight(FontWeight::MEDIUM)).text_color(rgb(t.panel_text)).child(tile.name.clone()))
                    .children(tile.host.as_ref().map(|h| div().flex_none().text_size(px(11.)).text_color(rgb(t.panel_dim)).child(h.arg.clone())))
                    .children(word.map(|w| div().flex_none().text_size(px(11.)).italic().text_color(rgb(t.panel_dim)).child(w)))
            }
        };
        // beside the sidebar, level with the tile: the tiles and the rows
        // under them stay in sight
        let (x, y) = (crate::shell::SIDEBAR_W + 4., (f32::from(at.top()) - 8.).max(8.));
        let shadow = gpui::BoxShadow { color: gpui::hsla(0., 0., 0., 0.25), offset: gpui::point(px(0.), px(6.)), blur_radius: px(18.), spread_radius: px(0.), inset: false };
        Some(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .rounded(px(10.))
                .overflow_hidden()
                .bg(rgb(t.panel_bg))
                .border(px(0.5))
                .border_color(rgb(t.panel_border))
                .shadow(vec![shadow])
                .flex()
                .flex_col()
                .child(face)
                .children(unreachable)
                .child(self.overlay_mark())
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walk(n: u64, back: bool) -> Option<Walk> {
        Walk::begin((1..=n).map(TabId).collect(), back)
    }

    #[test]
    fn a_tap_goes_to_the_session_before_and_two_to_the_one_before_that() {
        // most recently settled on first: 1 is this one, 2 the last
        let w = walk(4, false).unwrap();
        assert!(!w.shown);
        assert_eq!(w.release(), Some((TabId(2), 1.)));
        let mut w = walk(4, false).unwrap();
        w.step(false);
        assert_eq!(w.release(), Some((TabId(3), 1.)));
    }

    #[test]
    fn shift_walks_back_and_the_walk_comes_round_to_where_it_began() {
        let w = walk(4, true).unwrap();
        assert_eq!(w.release(), Some((TabId(4), -1.)));
        let mut w = walk(3, false).unwrap();
        w.step(false);
        w.step(true);
        assert_eq!(w.clone().release(), Some((TabId(2), -1.)));
        // on and back again: nowhere to go
        w.step(true);
        assert_eq!(w.release(), None);
        // two sessions: a tap is the other, either way
        assert_eq!(walk(2, false).unwrap().release(), Some((TabId(2), 1.)));
        assert_eq!(walk(2, true).unwrap().release(), Some((TabId(2), -1.)));
    }

    #[test]
    fn one_session_is_no_walk() {
        assert_eq!(walk(1, false), None);
        assert_eq!(walk(0, true), None);
    }

    #[test]
    fn held_the_cards_show_and_the_presses_move_the_ring_until_control_is_let_go() {
        let mut w = walk(5, false).unwrap();
        w.show((100., 100.));
        assert!(w.shown);
        // the presses and the arrows move the ring; where the window is
        // (the first of them) does not change until the release says
        w.step(false);
        w.step(false);
        assert_eq!((w.index, w.entries[0]), (3, TabId(1)));
        w.step_rows(false, 4);
        assert_eq!(w.index, 3, "no row above the first");
        w.step_rows(true, 4);
        assert_eq!(w.index, 3, "nor a card under it in a short last row");
        w.pick(0);
        w.step_rows(true, 4);
        assert_eq!((w.index, w.dir), (4, 1.));
        assert_eq!(w.release(), Some((TabId(5), 1.)));
    }

    #[test]
    fn escape_is_the_walk_dropped_and_a_click_on_where_it_began_stays() {
        // (escape drops the walk whole, `close_switcher`: nothing is
        // released, so nothing is gone to)
        let mut w = walk(3, false).unwrap();
        w.show((0., 0.));
        w.pick(0);
        assert_eq!(w.release(), None);
        let mut w = walk(3, false).unwrap();
        w.show((0., 0.));
        w.pick(2);
        assert_eq!(w.release(), Some((TabId(3), 1.)));
    }

    #[test]
    fn a_pointer_at_rest_chooses_nothing_and_one_that_moves_does() {
        let mut w = walk(4, false).unwrap();
        // the cards come up with the pointer over the fourth
        w.show((300., 200.));
        assert!(!w.pointer((300., 200.), 3));
        assert!(!w.pointer((301., 200.5), 3), "a tremor is no move");
        assert_eq!(w.index, 1);
        // moved: the card under it, and from then on wherever it is
        assert!(w.pointer((310., 200.), 3));
        assert_eq!((w.index, w.dir), (3, 1.));
        assert!(!w.pointer((311., 200.), 3), "the same card: no change");
        assert!(w.pointer((300., 200.), 0), "back over where it rested, having moved");
        assert_eq!((w.index, w.dir), (0, -1.));
    }

    #[test]
    fn the_cards_stand_in_rows_of_four_and_three_rows_at_once_within_the_window() {
        let (vw, vh) = (1440., 900.);
        assert_eq!([1, 2, 4, 5, 12, 13, 30].map(|n| { let r = rows(n, vw, vh); (r.cols, r.rows, r.total) }), [(1, 1, 1), (2, 1, 1), (4, 1, 1), (4, 2, 2), (4, 3, 3), (4, 3, 4), (4, 3, 8)]);
        // a card as large as allowed where there is room; smaller in a
        // small window, and the panel inside it all the same
        assert_eq!(rows(3, vw, vh).w, CARD_MAX);
        for (n, vw, vh) in [(12, 1440., 900.), (30, 900., 600.), (4, 700., 500.), (9, 1100., 620.)] {
            let r = rows(n, vw, vh);
            let (pw, ph) = r.panel();
            assert!(r.w >= CARD_MIN && r.w <= CARD_MAX, "{r:?}");
            assert!(pw <= vw && ph <= vh, "{n} in {vw}x{vh}: {pw}x{ph}");
        }
    }

    #[test]
    fn the_overview_shows_every_card_as_large_as_the_window_allows() {
        let (vw, vh) = (1440., 900.);
        // every one at once, however many: no row is scrolled to
        for n in [1, 2, 3, 5, 9, 14, 30] {
            let r = overview_rows(n, vw, vh);
            let (pw, ph) = r.panel();
            assert_eq!(r.rows, r.total, "{n}: {r:?}");
            assert!(r.cols * r.rows >= n && pw <= vw && ph <= vh, "{n}: {r:?} {pw}x{ph}");
            // no smaller than the walk's, which scrolls past twelve
            assert!(n > 12 || r.w >= rows(n, vw, vh).w, "{n}: {r:?}");
        }
        // one or two: no wider than their share of the window; two side
        // by side in a wide one
        assert_eq!(overview_rows(1, vw, vh).w, (OVERVIEW_MAX * vw).floor());
        assert_eq!(overview_rows(2, vw, vh).cols, 2);
        // a tall window stacks them
        assert_eq!(overview_rows(2, 600., 1200.).cols, 1);
    }

    #[test]
    fn the_rows_scroll_the_least_that_keeps_the_ring_in_sight() {
        assert_eq!([0, 2, 3, 5].map(|row| scrolled(0, row, 3)), [0, 0, 1, 3]);
        assert_eq!([4, 2, 1, 0].map(|row| scrolled(2, row, 3)), [2, 2, 1, 0]);
    }
}
