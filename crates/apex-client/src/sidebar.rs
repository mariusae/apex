//! The sidebar (the modern-mac experiment): the sessions down the left
//! as vertical tabs, in a card a little in from the window's edges as
//! Manifold's is -- every known host's, under the host (this Mac first,
//! a host named only when there is more than one), asked for in the
//! background: those open in the app as their tabs, the others fainter,
//! a click opening one. A host that does not answer keeps what it had
//! last, and says so. A session is a row: its initial on its disc and
//! its name -- the one shown told by its disc in the accent and its name
//! in the full ink, the others grey and in the secondary ink; no row of
//! a session has a ground but the pointer's faint one.
//!
//! The one shown has its windows listed under it, a little in from it,
//! each a quiet row: one glyph and its name. All of the session's are
//! there -- those in the tiling in its order, column by column, a little
//! more room where a column ends; then, fainter under a hairline, those
//! out of it: hidden behind a window grown to its column or the row, and
//! stashed. A window is one row, named for what it shows. The glyph is the
//! window's kind, unless the window has something to say: how its work
//! stands (`activity`, the one rule every surface asks) -- a dot when it
//! wants the user, its colour why (gold: it needs you; blue: done; red:
//! failed), and nothing once seen -- else, modified, its handle's dot.
//! A window at work keeps its kind's glyph and says the work in its
//! name: the band of light that crosses a tag's status crosses it
//! (`working_name`), and work that says how far along it is fills the
//! row that far, as it fills the tag's pill. Only a window
//! that wants the user says more, on a second line; anything else a
//! window says is on the card the pointer brings up beside its row. The window with the
//! keys has the one raised pill, the only raised thing in the sidebar. A
//! click on a row reveals its window and lands on it, as taking a
//! notification does (a stashed one comes back).
//!
//! Every session's disc, the shown one's too, carries at its upper right
//! the one mark of how its work stands (`activity::session_look`): a dot
//! in its tone for the most pressing of what wants the user there, else
//! a hollow ring while any window of it works, still. The other sessions
//! stay as they are, a row each, but for what wants the user: a window
//! there that does (blocked; done or failed and not yet seen) comes out
//! from under its session, a row as any window's, saying what it waits
//! for and since when, a click going to it there. One that merely works
//! does not, nor one whose failure has been seen.
//!
//! At the card's foot, under the list, a quiet row whose chevron opens a
//! menu of the windows, open and lately closed, and of the other
//! sessions (`finder`, ⌘⇧A). Nothing
//! here is new to apex but the way in: the rows are the tabs the strip
//! had, and a window row is acme's `show`.

use gpui::{div, prelude::*, px, rgb, BoxShadow, Context, FontWeight, MouseButton};

use apex_core::{Node, WindowId};

use crate::app::Acme;
use crate::card::Kind;
use crate::pool::{Pool, Tab, TabId};
use crate::activity::Look;
use crate::shell::{Host, Loading};
use crate::theme;

/// How far the card sits in from the window's edges.
pub const INSET: f32 = 6.;
/// A session's row, a window's under it, and the row at the card's foot.
const ROW_H: f32 = 30.;
const WIN_ROW_H: f32 = 28.;
pub const FOOT_H: f32 = 30.;
/// From the card's edge to its rows.
const PAD: f32 = 6.;
/// How far in from its session's row a window's row stands, so the tree
/// reads: its glyph's box begins where the session's disc ends its first
/// half, its name clear to the right of the session's.
const INDENT: f32 = 10.;
/// A session's disc.
pub(crate) const AVATAR: f32 = 18.;
/// The more room over a row where a column ends.
const COLUMN_GAP: f32 = 8.;
/// A row's name, in runes: what fits its width at its size (`fit_path`).
const NAME_ROOM: usize = 23;
/// How long the pointer rests on a row before its card comes.
pub const REST: std::time::Duration = std::time::Duration::from_millis(450);
/// A row's card: how wide.
const CARD_W: f32 = 300.;

/// The disc of a session not shown, and the pill of the window with the
/// keys.
pub fn avatar_idle(dark: bool) -> u32 {
    if dark { 0x58585C } else { 0xB8B8BC }
}

pub fn chosen_row(dark: bool) -> u32 {
    if dark { 0x3A3A3C } else { 0xFFFFFF }
}

/// A window's name while it works, drawn over the name as it is laid
/// out (which is there and not drawn): `text` in `ink`, cut short with
/// an ellipsis where its room is less, and the band that crosses a
/// tag's status crossing it (`shimmer::paint_work`: the one painter,
/// the one clock), its ink lifted toward the row's `ground`. Where the
/// row is filled -- work that says how far along it is: `filled`, the
/// part of the row (`row`, where it is drawn) and the fill -- the
/// words over the fill are lifted toward that. In the font, the size
/// and the weight the name has: the text style it is drawn in.
fn working_name(text: String, ink: u32, ground: u32, filled: Option<(f32, u32)>, row: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| {},
        move |b, _, window, cx| {
            let style = window.text_style();
            let (font, size) = (style.font(), style.font_size.to_pixels(window.rem_size()));
            let ts = window.text_system().clone();
            let shaped_in = |t: &str, c: u32| {
                let run = gpui::TextRun { len: t.len(), font: font.clone(), color: rgb(c).into(), background_color: None, underline: None, strikethrough: None };
                ts.shape_line(gpui::SharedString::from(t.to_string()), size, &[run], None)
            };
            let mut words: Vec<char> = text.chars().collect();
            let (said, line) = loop {
                let said = if words.len() < text.chars().count() { format!("{}…", words.iter().collect::<String>().trim_end()) } else { text.clone() };
                let line = shaped_in(&said, ink);
                if line.width <= b.size.width + px(0.5) || words.len() <= 1 {
                    break (said, line);
                }
                words.pop();
            };
            let toward = |ground: u32| (1..=crate::shimmer::WORK_STEPS).map(|k| shaped_in(&said, crate::shimmer::work_ink(ink, ground, k))).collect::<Vec<_>>();
            let lit = toward(ground);
            let (lit_in, upto) = match (filled, row.get()) {
                (Some((part, fill)), Some(r)) => (toward(fill), r.left() + r.size.width * part),
                _ => (Vec::new(), b.left()),
            };
            let _ = line.paint(b.origin, b.size.height, gpui::TextAlign::Left, None, window, cx);
            crate::shimmer::paint_work(window, cx, b.origin, b.size.height, (b.top(), b.size.height), f32::from(line.width), &lit, &lit_in, upto);
        },
    )
    .absolute()
    .top(px(0.))
    .left(px(0.))
    .size_full()
}

/// The raised pill's shadow: the row of the window with the keys.
fn raised(dark: bool) -> Vec<BoxShadow> {
    vec![BoxShadow { color: gpui::hsla(0., 0., 0., if dark { 0.4 } else { 0.08 }), offset: gpui::point(px(0.), px(1.)), blur_radius: px(2.), spread_radius: px(0.), inset: false }]
}

// ---- the sessions ------------------------------------------------------------

/// A row of the list over the windows.
#[derive(Clone, Debug)]
pub enum Entry {
    /// A host's name, over its sessions: its place among the hosts,
    /// whether it failed to answer, and the host when it may be forgotten
    /// (not this Mac, and none of its sessions open here).
    Host { at: usize, name: String, down: bool, forget: Option<Host> },
    /// One of the app's tabs (its place among them).
    Tab(usize, Tab),
    /// A host's session not open in the app.
    Known(usize, apex_server::providers::SessionUrl),
}

/// The list's rows, from the hosts as they are known -- each with its
/// sessions as last heard and whether it failed to answer -- and the
/// app's tabs: this Mac first, then the other hosts in their order (a
/// host only a tab is on after them); a host named over its sessions
/// only when there is more than one host; under each its tabs, in the
/// tabs' order, then its other sessions.
pub fn entries(hosts: &[(Host, Vec<apex_server::providers::SessionUrl>, bool)], tabs: &[Tab]) -> Vec<Entry> {
    let mut order: Vec<(Host, &[apex_server::providers::SessionUrl], bool)> = hosts.iter().map(|(h, s, down)| (h.clone(), s.as_slice(), *down)).collect();
    for t in tabs {
        let h = Host::of(&t.url);
        if !order.iter().any(|(x, _, _)| *x == h) {
            order.push((h, &[], false));
        }
    }
    // (stable: the others keep their order)
    order.sort_by_key(|(h, _, _)| !h.is_local());
    let same = |a: &apex_server::providers::SessionUrl, b: &apex_server::providers::SessionUrl| a.provider == b.provider && a.arg == b.arg && a.session == b.session;
    let headed = order.len() > 1;
    let mut out = Vec::new();
    let mut k = 0;
    for (at, (h, known, down)) in order.into_iter().enumerate() {
        let open = tabs.iter().any(|t| Host::of(&t.url) == h);
        if headed {
            let name = if h.is_local() { "This Mac".to_string() } else { h.arg.clone() };
            out.push(Entry::Host { at, name, down, forget: (!h.is_local() && !open).then(|| h.clone()) });
        }
        for (i, t) in tabs.iter().enumerate().filter(|(_, t)| Host::of(&t.url) == h) {
            out.push(Entry::Tab(i, t.clone()));
        }
        for u in known.iter().filter(|u| !tabs.iter().any(|t| same(&t.url, u))) {
            out.push(Entry::Known(k, u.clone()));
            k += 1;
        }
    }
    out
}

/// A session's row dragged over another's, the pointer at `y` and the
/// other's middle at `mid`: does the dragged one (at `from` among the
/// tabs) go after the other (at `to`), before it, or stay. It moves
/// only once the pointer is past the other's middle on the far side
/// from where it came, so the row that then lies under the pointer is
/// the dragged one, and nothing moves back.
pub fn drop_side(from: usize, to: usize, y: f32, mid: f32) -> Option<bool> {
    match from.cmp(&to) {
        std::cmp::Ordering::Less if y > mid => Some(true),
        std::cmp::Ordering::Greater if y < mid => Some(false),
        _ => None,
    }
}

/// A session's row with B1 down on it: where the button went down and
/// where in the row that was, where the pointer is now, and whether
/// the row has been picked up (`picked_up`) -- from then on it is under
/// the pointer, out of the list, until it is let go.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct SessionDrag {
    pub id: TabId,
    pub from: gpui::Point<gpui::Pixels>,
    pub grab: gpui::Point<gpui::Pixels>,
    pub at: gpui::Point<gpui::Pixels>,
    pub lifted: bool,
}

/// How far the pointer goes with B1 down on a row before the row is
/// picked up: a press that shows a session is not a steady hand's.
pub const LIFT: f32 = 4.;

/// Has a row pressed at `from` been picked up, the pointer at `at`.
pub fn picked_up(from: (f32, f32), at: (f32, f32)) -> bool {
    (at.0 - from.0).hypot(at.1 - from.1) > LIFT
}

// ---- the rows ----------------------------------------------------------------

/// A row's one glyph: what kind of window it is, or -- the window having
/// something to say -- how its work stands, else its handle's dot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Glyph {
    Kind(Kind),
    /// Modified: its kind's icon still, made solid.
    Modified(Kind),
    /// How its work stands (`activity::look`): at work, or wanting the
    /// user.
    Look(Look),
}

/// A window's row.
#[derive(Clone, Debug, PartialEq)]
pub struct WinRow {
    pub w: WindowId,
    pub name: String,
    /// Where it is, after its name, when the name does not say which
    /// window it is (`apart`); else nothing.
    pub place: String,
    pub glyph: Glyph,
    /// What it waits for, when it wants the user (`Look::wants`): one
    /// line; and since when (seconds, 0 not known).
    pub waits: Option<String>,
    pub since: u64,
    /// The window with the keys: the raised pill.
    pub chosen: bool,
    /// Out of the tiling: hidden behind a window grown to its column or
    /// the row, or stashed -- the last, fainter group.
    pub away: bool,
    pub stashed: bool,
    /// The first of a column after the first: a little more room over it.
    pub column: bool,
}

/// Window `w`'s glyph: how its work stands while there is anything to
/// show for it (at work; wanting the user); else its kind's icon --
/// solid where the window has changes not written, so a row says what
/// its window is whether it is modified or not.
pub fn glyph(node: &Node, w: WindowId) -> Glyph {
    if let Some(l) = crate::activity::look(node, w).filter(|l| l.shown()) {
        return Glyph::Look(l);
    }
    let kind = crate::card::kind(node, w);
    if node.window_uncommitted(w) {
        return Glyph::Modified(kind);
    }
    Glyph::Kind(kind)
}

/// The shown session's rows: its windows in the tiling's order, column
/// by column and down each; then those out of it -- hidden behind a
/// window grown to its column or the row, then the stashed, the latest
/// put away first. `ringed` is the window with the keys (`Acme::
/// key_window`), whose row is the chosen one; `page` what a
/// page calls itself, where the window showing it knows.
pub fn rows(node: &Node, ringed: Option<WindowId>, page: impl Fn(WindowId) -> Option<String>) -> Vec<WinRow> {
    let l = &node.state.layout;
    let mut places = wheres(node, &page, &[], ROW_ROOM);
    let mut row = |w: WindowId, away: bool, stashed: bool, column: bool| WinRow { chosen: ringed == Some(w), away, stashed, column, place: places.remove(&w).unwrap_or_default(), ..row_of(node, w, page(w).as_deref()) };
    let mut out = Vec::new();
    let mut hidden = Vec::new();
    for (ci, c) in l.cols.iter().enumerate() {
        let mut first = true;
        for s in &c.wins {
            if c.hides(s.window) || !l.shows(ci) {
                hidden.push(s.window);
                continue;
            }
            out.push(row(s.window, false, false, first && !out.is_empty()));
            first = false;
        }
    }
    out.extend(hidden.into_iter().map(|w| row(w, true, false, false)));
    out.extend(l.stash.iter().rev().map(|s| row(s.slot.window, true, true, false)));
    out
}

/// Window `w`'s row as it is wherever it stands: its name, its glyph,
/// and what it waits for.
fn row_of(node: &Node, w: WindowId, page: Option<&str>) -> WinRow {
    let waiting = crate::activity::wanting(node, w);
    WinRow {
        w,
        name: title(node, w, page, NAME_ROOM),
        place: String::new(),
        glyph: glyph(node, w),
        waits: waiting.as_ref().and_then(|s| s.text()).map(|t| crate::card::one_line(&t, 120)),
        since: waiting.map_or(0, |s| s.since),
        chosen: false,
        away: false,
        stashed: false,
        column: false,
    }
}

/// What comes out from under a session that is not the one shown: its
/// windows that want the user (`Look::wants`: blocked, or done or failed
/// and not yet seen), those in the tiling first, then the stashed -- and
/// no other: one that works, one whose failure has been seen, or one
/// that says anything else, stays in.
pub fn waiting_rows(node: &Node) -> Vec<WinRow> {
    let mut places = wheres(node, |_| None, &[], ROW_ROOM);
    crate::activity::places(node).filter(|w| crate::activity::look(node, *w).is_some_and(|l| l.wants())).map(|w| WinRow { stashed: node.state.layout.is_stashed(w), place: places.remove(&w).unwrap_or_default(), ..row_of(node, w, None) }).collect()
}

/// A window as its row names it: what it is called, as its tag says it
/// first -- a page by what it calls itself, a file by its name, a
/// directory by its last folder, a window with a label by the label.
/// Not where it is: that is its tag's to say, after its name, and a
/// row's only when the name is not enough (`apart`).
pub(crate) fn title(node: &Node, w: WindowId, page: Option<&str>, _room: usize) -> String {
    if let Some(t) = page.filter(|t| !t.trim().is_empty() && node.is_url_page(w)) {
        return crate::card::one_line(t, crate::card::TITLE);
    }
    names(node, w).0
}

/// A session not shown, as its row and what comes out from under it
/// have it: how its work stands, and its windows that want the user.
pub(crate) type Other = (Option<Look>, std::rc::Rc<Vec<WinRow>>);

impl Acme {
    /// The sidebar: a column down the window's left, under the title bar,
    /// its card on the columns' ground -- the list (hosts, sessions, and
    /// the windows under them, scrolling as one), and at its foot what is
    /// on its way (`transfers`) and the row with the menu's chevron.
    pub fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme::theme();
        let dark = theme::is_dark();
        let card = t.strip;
        let hover = theme::step(card, 1);
        let mut list = div().id("sessions").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(2.)).px(px(PAD));
        let others = self.other_sessions(cx);
        let now = now_secs();
        // a session's row picked up (`SessionDrag`): drawn at the pointer
        let mut ghost = None;
        for entry in self.sidebar_entries(cx) {
            match entry {
                Entry::Host { at, name, down, forget } => list = list.child(self.host_row(at, name, down, forget, cx)),
                Entry::Known(k, url) => list = list.child(self.known_row(k, url, cx)),
                Entry::Tab(i, tab) => {
                    let id = tab.id;
                    let other = others.get(&id);
                    // the shown session's from this window's replica
                    let look = if id == self.tab { (self.connected && self.waiting.is_none()).then(|| crate::activity::session_look(&self.node)).flatten() } else { other.and_then(|o| o.0) };
                    if let Some(d) = self.session_drag.filter(|d| d.lifted && d.id == id) {
                        ghost = Some(self.session_ghost(&tab, look, d, cx));
                    }
                    list = list.child(self.session_row(i, tab, look, cx));
                    if id == self.tab && self.waiting.is_none() {
                        list = list.child(self.window_rows(cx));
                    }
                    // one not shown: only its windows that wait for the user
                    for r in other.into_iter().flat_map(|o| o.1.iter()) {
                        list = list.child(self.win_row(r.clone(), Some(id), now, cx));
                    }
                }
            }
        }
        // one more row: a session not here yet, as the strip's + was
        let new = div()
            .id("new-session")
            .flex_none()
            .h(px(ROW_H))
            .px(px(8.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_default()
            .hover(move |s| s.bg(rgb(hover)))
            .text_color(rgb(t.text_dim))
            .child(div().flex_none().w(px(AVATAR)).flex().justify_center().child(crate::icons::glyph("plus", 16.)))
            .child(div().text_size(px(13.)).child("New Session"))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.selector.is_some() {
                        this.close_selector(cx);
                    } else {
                        this.open_selector(cx);
                    }
                    cx.stop_propagation();
                }),
            );
        list = list.child(new);
        let shadow = BoxShadow { color: gpui::hsla(0., 0., 0., if dark { 0.5 } else { 0.10 }), offset: gpui::point(px(0.), px(2.)), blur_radius: px(8.), spread_radius: px(0.), inset: false };
        // round the card: the ground the windows stand on, as under the
        // column tags and between the cards
        div()
            .id("sidebar")
            .flex_none()
            .h_full()
            .font_family(crate::fonts::ui())
            .w(px(crate::shell::SIDEBAR_W))
            .px(px(INSET))
            .pb(px(INSET))
            .bg(rgb(crate::text_element::ground(&t)))
            .child(
                // its top is the title bar's, round the window's buttons
                // (`title_bar`): joined to it, square and open there
                div()
                    .relative()
                    .size_full()
                    .rounded_b(px(crate::card_radius()))
                    .bg(rgb(card))
                    .border_l_1()
                    .border_r_1()
                    .border_b_1()
                    .border_color(rgb(t.border))
                    .shadow(vec![shadow])
                    .flex()
                    .flex_col()
                    .pt(px(6.))
                    .child(list)
                    // files on their way (`transfers`)
                    .children(self.transfers_foot(cx))
                    .child(self.sidebar_foot(cx)),
            )
            .children(ghost)
            // a click in the sidebar is the sidebar's, not acme's
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
    }

    /// The list's rows as they stand now (`entries`): the hosts as they
    /// are known, and the app's tabs.
    pub(crate) fn sidebar_entries(&self, cx: &gpui::App) -> Vec<Entry> {
        let mut hosts: Vec<(Host, Vec<apex_server::providers::SessionUrl>, bool)> =
            self.sidebar_hosts.iter().map(|(h, l)| (h.clone(), l.sessions().iter().map(|s| h.url_of(s)).collect(), matches!(l, Loading::Failed(..)))).collect();
        if hosts.is_empty() {
            hosts = crate::shell::known_hosts().into_iter().map(|h| (h, Vec::new(), false)).collect();
        }
        entries(&hosts, &Pool::tabs(cx))
    }

    /// The sessions attached here and not shown, each as its row has it
    /// (`activity::session_look`, `waiting_rows`): read from its replica when that
    /// has changed since the last look, not each frame.
    pub(crate) fn other_sessions(&self, cx: &gpui::App) -> std::collections::HashMap<TabId, Other> {
        let parked = Pool::parked_nodes(cx);
        let mut seen = self.others_seen.borrow_mut();
        seen.retain(|id, _| parked.iter().any(|(p, _, _)| p == id));
        let mut out = std::collections::HashMap::new();
        for (id, _, node) in parked.into_iter().filter(|(id, _, _)| *id != self.tab) {
            let stamp = node.state.applied.values().sum::<u64>() + node.state.applied.len() as u64;
            let kept = seen.get(&id).filter(|(at, _)| *at == stamp).map(|(_, o)| o.clone());
            let other = kept.unwrap_or_else(|| {
                let o: Other = (crate::activity::session_look(node), std::rc::Rc::new(waiting_rows(node)));
                seen.insert(id, (stamp, o.clone()));
                o
            });
            out.insert(id, other);
        }
        out
    }

    /// A host's name over its sessions, and whether it could be asked;
    /// the pointer on one with nothing open here has an × at the right
    /// to forget it.
    fn host_row(&self, k: usize, name: String, down: bool, forget: Option<Host>, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme::theme();
        let forget = forget.filter(|_| self.host_hover == Some(k)).map(|h| {
            div()
                .id(("host-forget", k))
                .flex_none()
                .size(px(16.))
                .rounded(px(4.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .font_weight(crate::fonts::weight(FontWeight::NORMAL))
                .text_color(rgb(t.text_dim))
                .hover(move |s| s.bg(rgb(theme::step(t.strip, 2))).text_color(rgb(t.text)))
                .child(crate::icons::glyph("Del", 12.))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.forget_host(&h);
                        cx.notify();
                        cx.stop_propagation();
                    }),
                )
        });
        div()
            .id(("host", k))
            .flex_none()
            .h(px(16. + if k == 0 { 2. } else { 10. } + 2.))
            .flex()
            .flex_row()
            .items_end()
            .gap(px(6.))
            .px(px(8.))
            .pt(px(if k == 0 { 2. } else { 10. }))
            .pb(px(2.))
            .text_size(px(11.))
            .font_weight(crate::fonts::weight(FontWeight::MEDIUM))
            .text_color(rgb(t.text_dim))
            .child(div().h(px(16.)).flex().items_center().child(name))
            .when(down, |d| d.child(div().h(px(16.)).flex().items_center().font_weight(crate::fonts::weight(FontWeight::NORMAL)).child("unreachable")))
            .child(div().flex_1())
            .children(forget)
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                if *over {
                    this.host_hover = Some(k);
                } else if this.host_hover == Some(k) {
                    this.host_hover = None;
                }
                cx.notify();
            }))
    }

    /// A session not open in the app: fainter (a ring for a disc), a
    /// click opens it.
    fn known_row(&self, k: usize, url: apex_server::providers::SessionUrl, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme::theme();
        let hover = theme::step(t.strip, 1);
        let name = url.session.clone();
        let initial = name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "·".into());
        div()
            .id(("known-session", k))
            .flex_none()
            .min_h(px(ROW_H))
            .py(px(4.))
            .px(px(8.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_default()
            .hover(move |s| s.bg(rgb(hover)))
            .child(
                div()
                    .flex_none()
                    .size(px(AVATAR))
                    .rounded_full()
                    .border(px(1.25))
                    .border_color(rgb(avatar_idle(theme::is_dark())))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(t.text_dim))
                    .text_size(px(11.))
                    .font_weight(crate::fonts::weight(FontWeight::BOLD))
                    .child(initial),
            )
            .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).text_color(rgb(t.text_dim)).child(name))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.switch_to_url(&url, window, cx);
                    cx.defer(|cx| crate::shell::save_open(cx));
                    cx.notify();
                    cx.stop_propagation();
                }),
            )
    }

    /// A tab's row: its session's initial on its disc and its name, and
    /// under the name what the tab is doing when it is not simply up,
    /// else where it is when elsewhere. No ground but the pointer's faint
    /// one, the shown session's too: that one is told by its disc in the
    /// accent and its name in the full ink, the others' discs grey and
    /// their names in the secondary ink. Over its disc's upper right,
    /// the shown one's too, how its work stands (`activity::corner`: one
    /// mark, still). At its right, under the pointer, an × that lets the
    /// session go (the session stays on its host; the tab goes). B1
    /// shows it, B3 renames it, and the pointer on it has its card
    /// (`session_preview`). Dragged by B1 it is picked up, and follows
    /// the pointer (`session_dragged`, `session_ghost`); let go, it is
    /// where the list had opened for it among its host's: the sessions'
    /// order under a host is the user's. So B1 shows a session when it
    /// is let go, not moved.
    /// What a session's row says (`session_row`): its disc, with how its
    /// work stands cut out of it by the ground `under`, and its name
    /// with what is under that.
    fn session_face(&self, tab: &Tab, look: Option<Look>, under: u32, cx: &mut Context<Self>) -> (gpui::Div, gpui::Div) {
        let t = theme::theme();
        let id = tab.id;
        let current = id == self.tab;
        let u = tab.url.clone();
        let name = if current && self.in_process() { "in-process".to_string() } else { u.session.clone() };
        // what the tab is doing, else where it is when elsewhere
        let word = self.tab_word(tab, cx);
        let second = word.clone().or_else(|| (!u.is_local()).then(|| u.arg.clone()));
        let initial = name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "·".into());
        let disc = if current { t.accent } else { avatar_idle(theme::is_dark()) };
        let avatar = div()
            .flex_none()
            .size(px(AVATAR))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(disc))
            // (white on a light disc did not read)
            .text_color(rgb(t.initial_ink(disc)))
            .text_size(px(11.))
            .font_weight(crate::fonts::weight(FontWeight::BOLD))
            .child(initial);
        // how its work stands, over the disc's upper right (the shown
        // session's too): one mark, cut out of the disc by the row's ground
        let avatar = div().flex_none().relative().size(px(AVATAR)).child(avatar).children(crate::activity::corner(look, AVATAR, under, t.text, &t));
        let mut text = div().flex_1().min_w_0().flex().flex_col().child(
            div()
                .truncate()
                .text_size(px(13.))
                .line_height(px(16.))
                .font_weight(crate::fonts::weight(if current { FontWeight::MEDIUM } else { FontWeight::NORMAL }))
                .text_color(rgb(if current && word.is_none() { t.text } else { t.text_dim }))
                .child(name),
        );
        if let Some(s) = second {
            text = text.child(div().truncate().text_size(px(11.)).line_height(px(13.)).text_color(rgb(t.text_dim)).child(s));
        }
        (avatar, text)
    }

    /// A session's row picked up (`SessionDrag`): the row as it is in
    /// the list, on a card of its own that casts a shadow, where the
    /// pointer has it -- held where it was taken hold of.
    fn session_ghost(&self, tab: &Tab, look: Option<Look>, d: SessionDrag, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = theme::theme();
        let ground = theme::step(t.strip, 2);
        let (avatar, text) = self.session_face(tab, look, ground, cx);
        let wide = self.sidebar_rows.borrow().get(&d.id).map_or(px(crate::shell::SIDEBAR_W - 2. * (INSET + PAD)), |b| b.size.width);
        let shadow = BoxShadow { color: gpui::hsla(0., 0., 0., if theme::is_dark() { 0.6 } else { 0.22 }), offset: gpui::point(px(0.), px(4.)), blur_radius: px(12.), spread_radius: px(0.), inset: false };
        let card = div().w(wide).min_h(px(ROW_H)).py(px(4.)).px(px(8.)).rounded(px(8.)).bg(rgb(ground)).border_1().border_color(rgb(t.border)).shadow(vec![shadow]).flex().items_center().gap(px(8.)).font_family(crate::fonts::ui()).child(avatar).child(text);
        gpui::deferred(gpui::anchored().position(d.at - d.grab).snap_to_window().child(card)).with_priority(3).into_any_element()
    }

    /// The pointer moved to `pos` with a session's row held (`SessionDrag`):
    /// picked up once it has gone far enough, the row follows it, and
    /// passing the middle of another row of its host it takes that
    /// row's place (`drop_side`, `Pool::move_tab`) -- the list closes up
    /// behind it and opens where it would be let go.
    pub fn session_dragged(&mut self, pos: gpui::Point<gpui::Pixels>, pressed: Option<MouseButton>, cx: &mut Context<Self>) {
        let Some(mut d) = self.session_drag else { return };
        if pressed != Some(MouseButton::Left) {
            self.session_drag = None;
            cx.notify();
            return;
        }
        d.at = pos;
        d.lifted = d.lifted || picked_up((f32::from(d.from.x), f32::from(d.from.y)), (f32::from(pos.x), f32::from(pos.y)));
        if d.lifted {
            self.sidebar_hover = None;
            let tabs = Pool::tabs(cx);
            // (by the picked-up row's middle, not the pointer: it is the
            // row that passes another)
            let to = (|| {
                let rows = self.sidebar_rows.borrow();
                let from = tabs.iter().position(|t| t.id == d.id)?;
                let y = f32::from(pos.y - d.grab.y + rows.get(&d.id)?.size.height / 2.);
                let host = Host::of(&tabs[from].url);
                tabs.iter().enumerate().filter(|(_, t)| t.id != d.id && Host::of(&t.url) == host).find_map(|(to, t)| {
                    let b = rows.get(&t.id)?;
                    (y >= f32::from(b.top()) && y < f32::from(b.bottom())).then(|| drop_side(from, to, y, f32::from(b.center().y)).map(|after| (t.id, after)))?
                })
            })();
            if let Some((by, after)) = to {
                Pool::move_tab(cx, d.id, by, after);
            }
        }
        self.session_drag = Some(d);
        cx.notify();
    }

    fn session_row(&self, i: usize, tab: Tab, look: Option<Look>, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme::theme();
        let hover = theme::step(t.strip, 1);
        let id = tab.id;
        let current = id == self.tab;
        let u = tab.url.clone();
        // (picked up: it is at the pointer, and here is the room it has
        // in the list, where it would be let go)
        let lifted = self.session_drag.is_some_and(|d| d.lifted && d.id == id);
        let dragging = self.session_drag.is_some_and(|d| d.lifted);
        let (avatar, text) = self.session_face(&tab, look, if self.sidebar_hover == Some(id) && !dragging { hover } else { t.strip }, cx);
        // where the row is drawn: its card stands beside it
        let rows = self.sidebar_rows.clone();
        let mut row = div()
            .id(("session", i))
            .relative()
            .child(gpui::canvas(move |b, _, _| { rows.borrow_mut().insert(id, b); }, |_, _, _, _| {}).absolute().top(px(0.)).left(px(0.)).size_full())
            .flex_none()
            .min_h(px(ROW_H))
            .py(px(4.))
            .px(px(8.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_default()
            .when(!dragging, |d| d.hover(move |s| s.bg(rgb(hover))))
            .child(avatar)
            .child(text);
        // (picked up: its room in the list, with nothing in it but a
        // faint ground that says where it would go)
        if lifted {
            row = row.opacity(0.35);
        }
        // the pointer on it: put it away -- let go of here, its tab gone,
        // the session running on where it is -- and, at the row's end,
        // × to end it there (asked first: its windows and its commands
        // go with it)
        if self.sidebar_hover == Some(id) && !dragging {
            let button = |name: &'static str, glyph: &'static str| {
                div()
                    .id((name, i))
                    .flex_none()
                    .size(px(18.))
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(14.))
                    .text_color(rgb(t.text_dim))
                    .hover(move |s| s.bg(rgb(theme::step(hover, 1))).text_color(rgb(t.text)))
                    .child(crate::icons::glyph(glyph, 12.))
            };
            let ending = u.clone();
            row = row
                .child(button("session-away", crate::icons::PUT_AWAY).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        if current {
                            this.close_current_session(window, cx);
                        } else {
                            crate::pool::Pool::let_go(cx, id);
                        }
                        this.sidebar_hover = None;
                        cx.notify();
                        cx.stop_propagation();
                    }),
                ))
                .child(button("session-end", "Del").ml(px(-6.)).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        if current {
                            this.ask_end_session(window, cx);
                        } else {
                            this.ask_end_parked(id, ending.clone(), window, cx);
                        }
                        cx.notify();
                        cx.stop_propagation();
                    }),
                ));
        }
        let url = u.clone();
        row.on_hover(cx.listener(move |this, over: &bool, _, cx| {
            // (a row picked up is the pointer's business: no other
            // row's buttons or card come out under it)
            if *over && this.session_drag.is_some_and(|d| d.lifted) {
                return;
            }
            if *over {
                this.sidebar_hover = Some(id);
            } else if this.sidebar_hover == Some(id) {
                this.sidebar_hover = None;
            }
            cx.notify();
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                let origin = this.sidebar_rows.borrow().get(&id).map_or(e.position, |b| b.origin);
                this.session_drag = Some(SessionDrag { id, from: e.position, grab: e.position - origin, at: e.position, lifted: false });
                cx.notify();
                cx.stop_propagation();
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |this, _, window, cx| {
                // let go where it went down, not moved: shown
                if this.session_drag.take().is_some_and(|d| d.id == id && !d.lifted) && !current {
                    this.switch_to(id, window, cx);
                }
                cx.notify();
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                if this.session_drag.is_some_and(|d| d.id == id) {
                    this.session_drag = None;
                    cx.notify();
                }
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, _, _, cx| {
                this.open_rename(url.clone(), cx);
                cx.stop_propagation();
            }),
        )
    }

    /// The shown session's windows, a row each (`rows`), in from its row
    /// by `INDENT`, a hairline over those out of the tiling; then `New`,
    /// as a column's tag has it.
    fn window_rows(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme::theme();
        let mut list = div().flex().flex_col().pb(px(4.));
        let hairline = || div().flex_none().h(px(crate::shell::HAIRLINE)).ml(px(INDENT + 8.)).mr(px(8.)).my(px(6.)).bg(rgb(t.border));
        let now = now_secs();
        let mut away = false;
        for r in rows(&self.node, self.key_window(), |w| self.webs.title(self.node.shown(w)).map(str::to_string)) {
            if r.away && !away {
                list = list.child(hairline());
                away = true;
            }
            list = list.child(self.win_row(r, None, now, cx));
        }
        // a new window, in the last column: what New in its tag does
        let hover = theme::step(t.strip, 1);
        list = list.child(
            div()
                .id("new-window")
                .flex_none()
                .h(px(WIN_ROW_H))
                .ml(px(INDENT))
                .px(px(8.))
                .rounded(px(8.))
                .flex()
                .items_center()
                .gap(px(8.))
                .cursor_default()
                .text_color(rgb(t.text_dim))
                .hover(move |s| s.bg(rgb(hover)))
                .child(div().flex_none().w(px(16.)).flex().justify_center().child(crate::icons::glyph("plus", 16.)))
                .child(div().text_size(px(13.)).child("New"))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        let ctx = this.node.state.layout.cols.last().map_or(apex_core::ExecCtx::Top, |c| apex_core::ExecCtx::Column(c.id));
                        this.execute(ctx, "New", cx);
                        cx.stop_propagation();
                    }),
                ),
        );
        list
    }

    /// A window's row, in the shown session (`tab` none) or another: its
    /// glyph in a 16 pt box and its name; under the name, only for one
    /// that waits for the user, what it waits for and since when. The
    /// one with the keys on the raised pill, no other with any ground
    /// but the pointer's faint one; those out of the tiling fainter. B1
    /// reveals its window and lands on it (a stashed one comes back; in
    /// another session, once that is shown); in the shown session the
    /// pointer on it has a × that closes it, as Del in its tag would,
    /// and, resting, its card (`window_preview`).
    fn win_row(&self, r: WinRow, tab: Option<TabId>, now: u64, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme::theme();
        let dark = theme::is_dark();
        let hover = theme::step(t.strip, 1);
        let (w, stashed, chosen) = (r.w, r.stashed, r.chosen);
        let under = if chosen { chosen_row(dark) } else { t.strip };
        // what one that wants the user says, in the stale gold, as its pill is
        let gold = crate::text_element::mix(t.stale, t.text, 0.45);
        let kind = |k: Kind| crate::icons::element(k.icon(), 16., t.text_dim).into_any_element();
        // the icon its tool gave the window, where it has one: the one
        // its tag has in its handle's place, so a window is the same
        // drawing in both -- in outline, and filled (or, its set having
        // no filled drawing, its outline in the full ink) when modified
        let given = |dirty: bool| match crate::icons::of_window(&self.node, w, dirty) {
            Some(crate::icons::HandleIcon { mark: mark @ crate::icons::Mark::Given { .. }, .. }) => Some(crate::icons::mark_element(mark, 16., if dirty { t.text } else { t.text_dim }).into_any_element()),
            _ => None,
        };
        let glyph = match r.glyph {
            Glyph::Kind(k) => given(false).unwrap_or_else(|| kind(k)),
            // (in the full ink, a step over a clean one's: solid and darker)
            Glyph::Modified(k) => given(true).unwrap_or_else(|| crate::icons::element(k.icon_modified(), 16., t.text).into_any_element()),
            // at work: what it is, as ever -- its name says the work
            // (`working_name`)
            // (on a row filled as far as its work has come, in the
            // full ink: the quiet one would not read on the fill)
            Glyph::Look(Look::Working(at)) => {
                let (k, dirty) = (crate::card::kind(&self.node, w), self.node.window_uncommitted(w));
                given(dirty).unwrap_or_else(|| match (dirty, at) {
                    (true, _) => crate::icons::element(k.icon_modified(), 16., t.text).into_any_element(),
                    (false, Some(_)) => crate::icons::element(k.icon(), 16., t.text).into_any_element(),
                    (false, None) => kind(k),
                })
            }
            Glyph::Look(l) => crate::activity::glyph(Some(l), &t).unwrap_or_else(|| kind(crate::card::kind(&self.node, w))),
        };
        // at work: the band that crosses a tag's status crosses its name
        // here, and work that says how far along it is fills the row
        // that far, as it fills its pill (`Theme::pill_fill`), ringed
        // in the fill so that where it ends is seen
        let working = match r.glyph {
            Glyph::Look(Look::Working(at)) => Some(at),
            _ => None,
        };
        let filled = working.flatten().map(|at| (f32::from(at.min(100)) / 100., t.pill_fill(under)));
        // (where the row is, for the name to know which of it is on the fill)
        let row_at: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>> = Default::default();
        // the pointer on it: an × that closes it (a dirty one warned of once)
        let close = (tab.is_none() && self.win_hover == Some(w)).then(|| {
            div()
                .id(("win-close", w.0))
                .flex_none()
                .size(px(16.))
                .rounded(px(4.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .text_color(rgb(t.text_dim))
                .hover(move |s| s.bg(rgb(theme::step(under, 2))).text_color(rgb(t.text)))
                .child(crate::icons::glyph("Del", 12.))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.win_hover = None;
                        // (as its tag's ×: Del in what it shows -- but the
                        // mouse is not sent to the window that takes its
                        // place: it is here, on the list)
                        this.closed_from_list = Some((w, std::time::Instant::now()));
                        this.execute(this.node.ctx_of(w), "Del", cx);
                        cx.stop_propagation();
                    }),
                )
        });
        let waits = r.waits.is_some();
        // (on a fill the quiet ink would not read)
        let ink = if r.away && filled.is_none() { t.text_dim } else { t.text };
        let name = div().relative().truncate().text_size(px(13.)).line_height(px(16.)).font_weight(crate::fonts::weight(if chosen { FontWeight::MEDIUM } else { FontWeight::NORMAL }));
        let name = match working {
            // (its words laid out as ever and not drawn: drawn by the
            // band's painter, which draws them again as it crosses)
            Some(_) => name.text_color(gpui::transparent_black()).child(crate::text_element::said(r.name.clone(), 13.)).child(working_name(r.name.clone(), ink, under, filled, row_at.clone())),
            None => name.text_color(rgb(ink)).child(crate::text_element::said(r.name, 13.)),
        };
        // and where it is, when its name does not say which it is: after
        // the name, quieter, and the first to give way
        let place = (!r.place.is_empty()).then(|| div().flex_1().min_w_0().truncate().text_size(px(11.5)).line_height(px(16.)).text_color(rgb(if filled.is_some() { t.text } else { t.text_dim })).child(crate::text_element::said(r.place, 11.5)));
        let first = div().flex().items_baseline().gap(px(6.)).child(name.min_w_0()).children(place);
        let since = r.since;
        let second = r.waits.map(|s| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(11.))
                .line_height(px(13.))
                .child(div().flex_1().min_w_0().truncate().text_color(rgb(gold)).child(s))
                .when(since > 0, |d| d.child(div().flex_none().text_color(rgb(t.text_dim)).child(age(since, now))))
        });
        // where the row is drawn: its card stands beside it
        let at = self.win_rows.clone();
        let mut row = div()
            .id(match tab {
                None => gpui::ElementId::from(("win", w.0)),
                Some(id) => gpui::ElementId::from(gpui::SharedString::from(format!("win-{}-{}", id.0, w.0))),
            })
            .relative()
            .flex_none()
            .min_h(px(WIN_ROW_H))
            .when(waits, |d| d.py(px(4.)))
            .when(r.column, |d| d.mt(px(COLUMN_GAP)))
            .ml(px(INDENT))
            .px(px(8.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_default()
            .when(tab.is_none(), |d| d.child(gpui::canvas(move |b, _, _| { at.borrow_mut().insert(w, b); }, |_, _, _, _| {}).absolute().top(px(0.)).left(px(0.)).size_full()))
            .when_some(filled, |d, (part, fill)| {
                let row_at = row_at.clone();
                d.child(
                    gpui::canvas(
                        move |b, _, _| row_at.set(Some(b)),
                        move |b, _, window, _| {
                            let (hue, round) = (rgb(fill), px(8.));
                            let done = gpui::Bounds::from_corners(b.origin, gpui::point(b.left() + b.size.width * part, b.bottom()));
                            window.with_content_mask(Some(gpui::ContentMask { bounds: done }), |window| window.paint_quad(gpui::fill(b, hue).corner_radii(round)));
                            window.paint_quad(gpui::outline(b, hue, gpui::BorderStyle::Solid).corner_radii(round));
                        },
                    )
                    .absolute()
                    .top(px(0.))
                    .left(px(0.))
                    .size_full(),
                )
            })
            .child(div().flex_none().size(px(16.)).flex().items_center().justify_center().child(glyph))
            .child(div().flex_1().min_w_0().flex().flex_col().child(first).children(second))
            .children(close);
        row = if chosen { row.bg(rgb(chosen_row(dark))).shadow(raised(dark)) } else { row.hover(move |s| s.bg(rgb(hover))) };
        row.when(tab.is_none(), |d| d.on_hover(cx.listener(move |this, over: &bool, _, cx| {
            if *over {
                this.win_hover = Some(w);
                this.win_hover_since = std::time::Instant::now();
                // its card, once the pointer has rested
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(REST).await;
                    let _ = cx.update(|cx| {
                        let _ = this.update(cx, |acme, cx| {
                            if acme.win_hover == Some(w) {
                                cx.notify();
                            }
                        });
                    });
                })
                .detach();
            } else if this.win_hover == Some(w) {
                this.win_hover = None;
            }
            cx.notify();
        })))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, window, cx| {
                this.win_hover = None;
                match tab {
                    Some(id) => this.go_in_tab(Some(id), apex_core::Loc { session: None, name: w.0.to_string(), pos: apex_core::Pos::Keep }, window, cx),
                    None if stashed => this.unstash(w, cx),
                    None => this.reveal_window(w, cx),
                }
                cx.stop_propagation();
            }),
        )
    }

    /// The pointer rested on a window's row: its card beside the row --
    /// the window in a few lines (`card::summary`: its name, where it
    /// is, what it holds, how its work stands), drawn as a sketch's tile
    /// is. Made when the pointer has rested and again when the session
    /// changes, not each frame.
    pub fn window_preview(&self) -> Option<gpui::AnyElement> {
        if !self.sidebar_shown() || self.finder.is_some() {
            return None;
        }
        let w = self.win_hover.filter(|_| self.win_hover_since.elapsed() >= REST)?;
        let at = self.win_rows.borrow().get(&w).copied()?;
        self.node.state.window(w).ok()?;
        let t = theme::theme();
        let stamp = self.node.state.applied.values().sum::<u64>();
        let kept = self.row_card.borrow().as_ref().filter(|(of, s, _)| *of == w && *s == stamp).map(|(_, _, k)| k.clone());
        let sketch = kept.unwrap_or_else(|| {
            let k = std::rc::Rc::new(card_sketch(&self.node, w, self.webs.title(self.node.shown(w))));
            *self.row_card.borrow_mut() = Some((w, stamp, k.clone()));
            k
        });
        // beside the sidebar, level with the row
        let (x, y) = (crate::shell::SIDEBAR_W + 4., (f32::from(at.top()) - 4.).max(8.));
        let shadow = BoxShadow { color: gpui::hsla(0., 0., 0., 0.25), offset: gpui::point(px(0.), px(6.)), blur_radius: px(18.), spread_radius: px(0.), inset: false };
        Some(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(CARD_W))
                .rounded(px(8.))
                .overflow_hidden()
                .border(px(crate::shell::HAIRLINE))
                .border_color(rgb(t.panel_border))
                .shadow(vec![shadow])
                .child(sketch.picture(CARD_W, &t, crate::card::LINES))
                .child(self.overlay_mark())
                .into_any_element(),
        )
    }

    /// The row at the card's foot: nothing at its left, and at its right
    /// the chevron that opens the windows' menu (`finder`, ⌘⇧A).
    fn sidebar_foot(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme::theme();
        let hover = theme::step(t.strip, 1);
        let open = self.finder.as_ref().is_some_and(|f| f.menu.is_some());
        div().flex_none().h(px(FOOT_H)).px(px(PAD)).flex().items_center().child(div().flex_1()).child(
            div()
                .id("windows-chevron")
                .flex_none()
                .size(px(22.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_default()
                .when(open, move |d| d.bg(rgb(hover)))
                .hover(move |s| s.bg(rgb(hover)))
                .child(crate::titlebar::chevron_glyph(t.text_dim))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.open_windows_menu(cx);
                        cx.stop_propagation();
                    }),
                ),
        )
    }
}

/// Window `w` as a row's card draws it: a sketch of the one tile, its
/// summary in it (`page`: what a page calls itself), as tall as what it
/// has to say.
fn card_sketch(node: &Node, w: WindowId, page: Option<&str>) -> crate::sketch::Sketch {
    let mut summary = crate::card::summary(node, w);
    if let Some(t) = page.filter(|_| node.is_url_page(w)) {
        summary.title = crate::card::one_line(t, crate::card::TITLE);
    }
    // a face says what it is over, which its place's directory says less
    if let Some(o) = over(node, w) {
        summary.place = Some(crate::card::one_line(&o, crate::card::PLACE));
    }
    // its bar, its lines, its note, and the room round them
    let said = summary.lines.len().min(crate::card::LINES) + usize::from(summary.note.is_some());
    let h = 14. + if said > 0 { 6. + said as f32 * 13. + 4. } else { 40. };
    let tile = crate::sketch::Tile { window: w, x: 0., y: 0., w: 1., h: 1., tag: 0., kind: crate::card::kind(node, w), summary, dot: crate::strips::dot_in(node, w, None), look: crate::activity::look(node, w), focused: false };
    crate::sketch::Sketch { aspect: CARD_W / h, tiles: vec![tile], stashed: 0 }
}

/// What the face a window shows is over, said on its row's card where
/// its directory would be: "over terminal", "over notes.md over
/// terminal" -- the window's bodies under it, the nearest first. None
/// for a window showing its own body.
pub(crate) fn over(node: &Node, w: WindowId) -> Option<String> {
    let name = |x: apex_core::FaceRef| match node.pane(x).map(|p| p.body) {
        Some(apex_core::Body::Term(_)) => "terminal".to_string(),
        _ => names_of(node, x).0,
    };
    let under: Vec<String> = std::iter::successors(node.under(node.shown(w)), |x| node.under(*x)).map(|x| format!("over {}", name(x))).collect();
    (!under.is_empty()).then(|| under.join(" "))
}

/// A session's windows that have a status with something to say: laid out, column by column,
/// then stashed, the latest put away first.
pub(crate) fn status_windows(node: &Node) -> Vec<WindowId> {
    let l = &node.state.layout;
    let laid = l.cols.iter().flat_map(|c| c.wins.iter().map(|s| s.window));
    let stashed = l.stash.iter().rev().map(|s| s.slot.window);
    laid.chain(stashed).filter(|w| node.window_status(*w).is_some_and(|s| s.text().is_some())).collect()
}

/// What goes on in a session, in a line: the place whose look is the
/// session's (`activity::session_look`: the most pressing of what wants
/// the user, else of what works; the first of those alike) -- its name
/// and what it says, and its look. None where nothing wants the user and
/// nothing works: what has been seen says no more.
pub(crate) fn waiting(node: &Node) -> Option<(Look, String)> {
    let (w, l) = crate::activity::places(node).filter_map(|w| Some((w, crate::activity::look(node, w).filter(|l| l.shown())?))).min_by_key(|(_, l)| l.urgency())?;
    let text = shortened(&format!("{} — {}", names(node, w).0, node.window_status(w)?.text()?), 120);
    Some((l, text.replace(['\n', '\r', '\t'], " ")))
}

/// How long a status has stood, as a row says it: now, then minutes,
/// hours, days.
pub(crate) fn age(since: u64, now: u64) -> String {
    let s = now.saturating_sub(since);
    match s {
        0..60 => "now".into(),
        60..3600 => format!("{}m", s / 60),
        3600..86400 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86400),
    }
}

pub(crate) fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// `text` no longer than `n` characters, an ellipsis ending it when cut.
pub(crate) fn shortened(text: &str, n: usize) -> String {
    if text.chars().count() <= n {
        return text.to_string();
    }
    format!("{}…", text.chars().take(n.saturating_sub(1)).collect::<String>().trim_end())
}

/// A window as a row or a card names it: what it is (its label, else
/// its path's last part, else what kind of window it is), and where
/// (its directory, or its whole path when the label said what it is),
/// as `shown` says a path: from the session's directory's chevron when
/// it is in it, else whole.
pub(crate) fn names(node: &apex_core::Node, w: apex_core::WindowId) -> (String, String) {
    // (the window's own, whatever lens is on it: `Node::named_by`)
    names_of(node, node.named_by(w))
}

/// `names`, of one body of a window: the one it shows names the window.
pub(crate) fn names_of(node: &apex_core::Node, w: apex_core::FaceRef) -> (String, String) {
    use apex_core::WinKind;
    let path = node.path_of(w);
    let kind = node.kind_of(w);
    let cwd = &node.state.meta.cwd;
    let buffer_page = node.pane(w).is_some_and(|x| matches!(x.body, apex_core::Body::Page(apex_core::Source::Buffer(_))));
    // (a diff nobody has named: the file it is showing, `diffs::title`)
    let label = crate::diffs::title(node, w).or_else(|| node.label_of(w)).or_else(|| match kind {
        WinKind::Errors => Some("Errors".into()),
        WinKind::Output => Some("Output".into()),
        WinKind::Page if buffer_page => Some(format!("{} preview", split_name(&path).0)),
        _ => None,
    });
    match label {
        Some(l) => (l, shown(&path, cwd)),
        None if path.is_empty() => (
            match kind {
                WinKind::Term => "Terminal",
                WinKind::Page => "New page",
                _ => "Untitled",
            }
            .into(),
            String::new(),
        ),
        None => {
            let (last, dir) = split_name(&path);
            (last, if dir.is_empty() { dir } else { shown(&format!("{dir}/"), cwd) })
        }
    }
}

/// A window in a list of them, as `apart` tells it from the rest: its
/// name there; whether that is its kind's word and no name of its own
/// (Output, Errors: each directory has one); where it is, as a row says
/// it (`names`; a page's site); and what it is doing, where it says -- a
/// terminal's last command.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Named {
    pub name: String,
    pub kinds: bool,
    pub place: String,
    pub doing: Option<String>,
}

/// How much of a place a row has room for, in characters: the menu's,
/// and the sidebar's, which is narrower and has the name before it.
pub(crate) const PLACE_ROOM: usize = 26;
const ROW_ROOM: usize = 18;

/// What each of `rows` says after its name, so that a list tells its
/// windows apart: nothing, for one whose name is its own and no other's
/// in the list. One named by its kind's word says where it is, always:
/// "Output" alone leaves of what. One that shares its name says where
/// too, by no more of its place than tells it from those of its name --
/// the folders at the place's end that the others' do not end with. And
/// those of one name in one place say what each is doing, where they
/// say, in its stead: two shells in a directory, by their last commands.
/// What neither tells apart is left alike. A place has `room`
/// characters where it is said whole.
pub(crate) fn apart(rows: &[Named], room: usize) -> Vec<String> {
    rows.iter()
        .map(|r| {
            let same: Vec<&Named> = rows.iter().filter(|o| o.name == r.name).collect();
            if same.len() < 2 {
                return if r.kinds { cut(&r.place, room) } else { String::new() };
            }
            match &r.doing {
                Some(d) if same.iter().filter(|o| o.place == r.place).count() > 1 => shortened(&crate::card::one_line(d, 120), room),
                _ => tail(&r.place, same.iter().map(|o| o.place.as_str()).filter(|p| *p != r.place)),
            }
        })
        .collect()
}

/// The end of `place` that none of `others` ends with: its last folder,
/// or as many more as it takes, after `…/` for what is left off; all of
/// it, when it takes all (and for what is no path: a site).
fn tail<'a>(place: &str, others: impl Iterator<Item = &'a str>) -> String {
    let parts = |p: &'a str| p.trim_end_matches('/').split('/').collect::<Vec<_>>();
    let others: Vec<Vec<&str>> = others.map(parts).collect();
    let own: Vec<&str> = place.trim_end_matches('/').split('/').collect();
    let slash = if place.ends_with('/') && place.len() > 1 { "/" } else { "" };
    for k in 1..own.len() {
        let end = &own[own.len() - k..];
        // (not for the root's slash alone)
        let more = own.len() - k > 1 || !own[0].is_empty();
        if more && !end[0].is_empty() && end != ["."] && others.iter().all(|o| !o.ends_with(end)) {
            return format!("…/{}{slash}", end.join("/"));
        }
    }
    place.to_string()
}

/// `place` in `n` characters, cut at its start: a path's end is what
/// tells it from another, and a long one cut at its end is the same stub
/// as its neighbour. Its last folders, as many as fit, after `…/`; its
/// last alone, however long. What is no path is cut at its end.
pub(crate) fn cut(place: &str, n: usize) -> String {
    if place.chars().count() <= n {
        return place.to_string();
    }
    let trimmed = place.trim_end_matches('/');
    if !trimmed.contains('/') {
        return shortened(place, n);
    }
    let slash = if place.ends_with('/') { "/" } else { "" };
    let parts: Vec<&str> = trimmed.split('/').collect();
    let mut k = 1;
    while k < parts.len() - 1 && parts[parts.len() - k - 1..].join("/").chars().count() + 2 + slash.len() <= n {
        k += 1;
    }
    format!("…/{}{slash}", parts[parts.len() - k..].join("/"))
}

/// What each window of the session says after its name in a list of
/// them all (`apart`): the windows in the tiling and those put away,
/// and `also` what else the list holds (the menu's closed ones), which
/// are told apart from as well. `page` is what a page calls itself.
pub(crate) fn wheres(node: &Node, page: impl Fn(WindowId) -> Option<String>, also: &[Named], room: usize) -> std::collections::HashMap<WindowId, String> {
    use apex_core::{Body, WinKind};
    let l = &node.state.layout;
    let ws: Vec<WindowId> = l.cols.iter().flat_map(|c| c.wins.iter().map(|s| s.window)).chain(l.stash.iter().map(|s| s.slot.window)).collect();
    let mut rows: Vec<Named> = ws
        .iter()
        .map(|&w| {
            let at = node.named_by(w);
            let site = node.is_url_page(w).then(|| crate::card::site(&node.window_path(w))).flatten();
            let doing = match node.pane(node.shown(w)).map(|x| x.body) {
                Some(Body::Term(t)) => node.state.terms.get(&t).and_then(|x| x.marks.iter().rev().find_map(|m| m.cmd.clone().filter(|c| !c.trim().is_empty()))),
                _ => None,
            };
            Named {
                name: title(node, w, page(w).as_deref(), NAME_ROOM),
                kinds: node.label_of(at).is_none() && matches!(node.kind_of(at), WinKind::Errors | WinKind::Output),
                place: site.unwrap_or_else(|| names(node, w).1),
                doing,
            }
        })
        .collect();
    rows.extend(also.iter().cloned());
    ws.into_iter().zip(apart(&rows, room)).filter(|(_, p)| !p.is_empty()).collect()
}

/// A path as apex says it outside a tag: whole, from `/` -- or, inside
/// the session's directory `cwd` (with its slash), from there on, as a
/// tag draws it (`src/main.rs`, the directory itself `./`). Never home as
/// `~`: the session's directory is the one abbreviation.
pub(crate) fn shown(path: &str, cwd: &str) -> String {
    if cwd.is_empty() || !cwd.ends_with('/') {
        return path.to_string();
    }
    if path == cwd || format!("{path}/") == cwd {
        return "./".to_string();
    }
    match path.strip_prefix(cwd) {
        Some(rest) => rest.to_string(),
        None => path.to_string(),
    }
}

pub(crate) fn split_name(name: &str) -> (String, String) {
    let trimmed = name.trim_end_matches('/');
    let slash = if name.ends_with('/') && !trimmed.is_empty() { "/" } else { "" };
    let (dir, last) = match trimmed.rfind('/') {
        Some(i) => (&trimmed[..i], &trimmed[i + 1..]),
        None => ("", trimmed),
    };
    let label = if last.is_empty() { name.to_string() } else { format!("{last}{slash}") };
    (label, dir.to_string())
}

/// The handle's dot as a row draws it: the same marks, at a row's size.
pub(crate) fn dot_element(d: &crate::text_element::Dot) -> impl IntoElement {
    dot_drawn(d, true)
}

/// The dot as a sketch draws it: the same marks, none of them moving --
/// work that does not say how far along it is a ring round the handle,
/// not an arc turning, so a sketch standing on the screen asks for no
/// frames.
pub(crate) fn dot_still(d: &crate::text_element::Dot) -> impl IntoElement {
    dot_drawn(d, false)
}

fn dot_drawn(d: &crate::text_element::Dot, turning: bool) -> impl IntoElement {
    // a notification's halo behind it, and its ping as it comes
    let note = d.note.map(|age| {
        gpui::canvas(|_, _, _| {}, move |b, _, window, _| crate::text_element::paint_note(window, age, b.center()))
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
    });
    // working: the arc turning round it, as a tag's handle has (or the
    // circle filled as far as the work says)
    let at = d.at;
    let spin = d.spin.map(|ink| {
        gpui::canvas(|_, _, _| {}, move |b, _, window, _| {
            if turning {
                crate::text_element::paint_work(window, b.center(), 5.25, 1.5, rgb(ink).into(), at);
                window.request_animation_frame();
            } else if at.is_some() {
                crate::text_element::paint_work(window, b.center(), 5.25, 1.5, rgb(ink).into(), at);
            } else {
                let r = px(5.25 + 0.75);
                let ring = gpui::Bounds::new(gpui::point(b.center().x - r, b.center().y - r), gpui::size(r * 2., r * 2.));
                window.paint_quad(gpui::quad(ring, r, gpui::transparent_black(), px(1.5), rgb(ink), gpui::BorderStyle::Solid));
            }
        })
        .absolute()
        .top(px(0.))
        .left(px(0.))
        .size_full()
    });
    let mut el = div().flex_none().size(px(9.)).rounded_full();
    if let Some(f) = d.fill {
        el = el.bg(rgb(f));
    }
    if let Some(r) = d.ring {
        el = el.border(px(1.25)).border_color(rgb(r));
    }
    div().flex_none().relative().size(px(9.)).children(note).child(el).children(spin)
}

/// The sidebar button's badge, over its glyph's corner: another
/// session's latest notification -- a dot in the tone of the status that
/// raised it (gold: it needs the user; blue: done; red: failed -- not
/// yet seen, the notification standing), or, the notification saying no
/// more, in the accent. `under` is the button's ground, ringing it apart.
pub fn sidebar_badge(badge: Option<Option<crate::activity::Tone>>, under: u32) -> Option<gpui::AnyElement> {
    let t = theme::theme();
    let ink = badge?.map_or(t.accent, |tone| t.tone(tone));
    Some(div().absolute().top(px(2.)).right(px(2.)).size(px(8.)).rounded_full().bg(rgb(ink)).border(px(1.5)).border_color(rgb(under)).into_any_element())
}

/// The sidebar button's glyph: a window with a panel down its left.
pub fn sidebar_glyph(ink: u32) -> impl IntoElement {
    crate::icons::element("sidebar", 16., ink)
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_core::state::{Term, WindowStatus};
    use apex_core::status::State;
    use apex_core::{AttachmentKind, Cell, ColumnId, Log, Rect, Shard, TermId, WinKind, SERVER};
    use apex_server::providers::SessionUrl;

    #[test]
    fn a_host_that_does_not_answer_is_asked_less_and_less_often() {
        use std::time::Duration;
        assert_eq!(ask_after(0), Duration::from_secs(60));
        assert_eq!(ask_after(1), Duration::from_secs(120));
        assert_eq!(ask_after(3), Duration::from_secs(480));
        assert_eq!(ask_after(4), ask_after(40));
        // one never asked, or that answered, is asked; one that has just
        // failed is not
        let h = Host { provider: "ssh".into(), arg: "asked-test-host".into() };
        assert!(asking(&h));
        asked(&h, true);
        assert!(asking(&h));
        asked(&h, false);
        assert!(!asking(&h));
        asked(&h, true);
        assert!(asking(&h));
        // ... nor after that, until the Mac wakes or its network changes
        asked(&h, false);
        assert!(!asking(&h));
        ask_all_again();
        assert!(asking(&h));
        // and a row's card says why a tab is down, not that it is not attached
        assert_eq!(why_down(&crate::pool::State::Down("box: closed before welcome: Permission denied (publickey).".into())).as_deref(), Some("Offline: box: closed before welcome: Permission denied (publickey)."));
        assert!(why_down(&crate::pool::State::Stalled).is_some_and(|w| w.starts_with("Stalled")));
        assert_eq!(why_down(&crate::pool::State::Down("not attached".into())), None);
        assert_eq!(why_down(&crate::pool::State::Up), None);
    }

    #[test]
    fn a_status_says_how_long_it_has_stood_and_is_cut_short_when_long() {
        let t = 1_000_000;
        assert_eq!([0, 59, 60, 3599, 3600, 86399, 86400 * 3].map(|s| age(t - s, t)), ["now", "now", "1m", "59m", "1h", "23h", "3d"]);
        assert_eq!(age(t + 5, t), "now", "a clock behind the status's");
        assert_eq!(shortened("Working", 7), "Working");
        assert_eq!(shortened("Checking local tools", 10), "Checking…");
    }

    #[test]
    fn a_window_row_names_the_last_part_and_its_folder() {
        assert_eq!(split_name("/tmp/proj/main.rs"), ("main.rs".into(), "/tmp/proj".into()));
        assert_eq!(split_name("/tmp/proj/"), ("proj/".into(), "/tmp".into()));
        assert_eq!(split_name("+Errors"), ("+Errors".into(), "".into()));
    }

    #[test]
    fn a_dragged_session_takes_a_rows_place_once_the_pointer_is_past_its_middle() {
        // from above: after it, once below its middle
        assert_eq!(drop_side(0, 2, 99., 100.), None);
        assert_eq!(drop_side(0, 2, 101., 100.), Some(true));
        // from below: before it, once above its middle
        assert_eq!(drop_side(3, 1, 101., 100.), None);
        assert_eq!(drop_side(3, 1, 99., 100.), Some(false));
        // over itself: nothing
        assert_eq!(drop_side(2, 2, 0., 100.), None);
        // a row is picked up once the pointer has gone a little way
        assert!(!picked_up((10., 10.), (12., 13.)) && picked_up((10., 10.), (10., 15.)) && picked_up((10., 10.), (14., 13.5)));
    }

    #[test]
    fn a_path_is_whole_or_from_the_sessions_chevron_and_never_from_home() {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/Users/me".into());
        let cwd = format!("{home}/src/apex/");
        assert_eq!(shown(&format!("{home}/src/apex/notes.md"), &cwd), "notes.md");
        assert_eq!(shown(&cwd, &cwd), "./");
        assert_eq!(shown(cwd.trim_end_matches('/'), &cwd), "./");
        assert_eq!(shown(&format!("{home}/elsewhere/x"), &cwd), format!("{home}/elsewhere/x"));
        assert_eq!(shown(&format!("{home}/elsewhere/x"), ""), format!("{home}/elsewhere/x"));
    }

    fn tab(id: u64, url: SessionUrl) -> Tab {
        Tab { id: TabId(id), url, state: crate::pool::State::Up }
    }

    fn remote(host: &str) -> Host {
        Host { provider: "ssh".into(), arg: host.into() }
    }

    /// The rows, said: a host's name (with what it says of itself), a
    /// tab's session, a known session's in brackets.
    fn said(es: &[Entry]) -> Vec<String> {
        es.iter()
            .map(|e| match e {
                Entry::Host { name, down, forget, .. } => format!("# {name}{}{}", if *down { " unreachable" } else { "" }, if forget.is_some() { " ×" } else { "" }),
                Entry::Tab(_, t) => t.url.session.clone(),
                Entry::Known(_, u) => format!("[{}]", u.session),
            })
            .collect()
    }

    #[test]
    fn the_sessions_are_under_their_hosts_this_macs_first_the_open_before_the_known() {
        let (dev, lab, attic) = (remote("dev"), remote("lab"), remote("attic"));
        // the tabs in the order the app has them: hosts mixed
        let tabs = vec![tab(1, dev.url("api")), tab(2, SessionUrl::local("main")), tab(3, lab.url("gpu")), tab(4, SessionUrl::local("notes"))];
        // the hosts as known: dev before this Mac, dev with a session not
        // open here and not answering; attic with nothing open here; lab
        // known only by its tab
        let hosts = vec![(dev.clone(), vec![dev.url("api"), dev.url("web")], true), (Host::local(), vec![SessionUrl::local("main"), SessionUrl::local("old")], false), (attic.clone(), vec![attic.url("box")], false)];
        let es = entries(&hosts, &tabs);
        // a host with nothing open here may be forgotten; one that did
        // not answer says so
        assert_eq!(said(&es), ["# This Mac", "main", "notes", "[old]", "# dev unreachable", "api", "[web]", "# attic ×", "[box]", "# lab", "gpu"]);
        // a tab's row has its place among the tabs, whatever its host's
        assert!(matches!(&es[5], Entry::Tab(0, t) if t.id == TabId(1)));
        assert!(matches!(&es[7], Entry::Host { forget: Some(h), .. } if *h == attic));
    }

    #[test]
    fn a_host_is_named_only_when_there_is_more_than_one() {
        let tabs = vec![tab(1, SessionUrl::local("main"))];
        let hosts = vec![(Host::local(), vec![SessionUrl::local("main"), SessionUrl::local("old")], false)];
        assert_eq!(said(&entries(&hosts, &tabs)), ["main", "[old]"]);
        // no host known yet: the tabs all the same
        assert_eq!(said(&entries(&[], &tabs)), ["main"]);
        // a tab elsewhere is a second host
        let tabs = vec![tab(1, SessionUrl::local("main")), tab(2, remote("dev").url("api"))];
        assert_eq!(said(&entries(&hosts, &tabs)), ["# This Mac", "main", "[old]", "# dev", "api"]);
    }

    fn session() -> (Log, Node, ColumnId) {
        let mut log = Log::new();
        let (a, _) = log.attach(AttachmentKind::Ui, "ui");
        let mut node = Node::new(a);
        node.catch_up(&log).unwrap();
        let col = node.init_session(&mut log).unwrap();
        node.resize_layout(&mut log, Rect::new(0, 0, 1000, 600)).unwrap();
        (log, node, col)
    }

    /// A terminal in `dir`, labelled `label`. (Its shard is its server's
    /// to write: its state is put here as the server's entries would
    /// leave it.)
    fn term(log: &mut Log, node: &mut Node, col: ColumnId, dir: &str, label: &str) -> WindowId {
        let t = TermId(node.state.terms.len() as u64 + 1);
        node.create_shard(log, Shard::Term(t)).unwrap();
        let blank = Cell { ch: ' ', fg: 0, bg: 0, flags: 0, link: 0 };
        node.state.terms.insert(t, Term { cols: 20, rows: 4, grid: vec![vec![blank; 20]; 4], links: Vec::new(), cursor: (0, 0), cursor_visible: true, exit: None, top: 0, total: 4, working: false, progress: None, marks: Vec::new(), hits: None, alt: false, status: Vec::new(), resume: None });
        node.open_term_window(log, col, dir, Some(label.into()), t).unwrap()
    }

    fn status(state: State, msg: &str) -> WindowStatus {
        WindowStatus { state, kind: None, progress: None, msg: Some(msg.to_string()).filter(|m| !m.is_empty()), by: SERVER, since: 0 }
    }

    /// The daemon's part (`Server::status_flags`): a notification raised
    /// on `w` as its status comes to ask, and lowered as taking it does.
    fn notify(log: &mut Log, node: &mut Node, w: WindowId) {
        log.notify(SERVER, w);
        node.catch_up(log).unwrap();
    }

    fn take(log: &mut Log, node: &mut Node, w: WindowId) {
        log.unnotify(w);
        node.catch_up(log).unwrap();
    }

    #[test]
    fn of_a_session_not_shown_only_the_windows_that_want_the_user_come_out() {
        let (mut log, mut node, col) = session();
        let file = node.new_window(&mut log, col, "/tmp/proj/a.rs", "").unwrap();
        let build = term(&mut log, &mut node, col, "/tmp/proj/", "make");
        let agent = term(&mut log, &mut node, col, "/tmp/proj/", "claude");
        let other = term(&mut log, &mut node, col, "/tmp/proj/", "codex");
        // nothing wants the user: nothing comes out, whatever is modified
        // or works -- the session's disc is ringed, and its line says what
        // works
        let b = node.state.window(file).unwrap().body_buffer().unwrap();
        node.insert_text(&mut log, b, 0, "// more\n").unwrap();
        node.set_window_status(&mut log, build, Some(status(State::Working, "Running make"))).unwrap();
        assert_eq!(waiting_rows(&node), vec![]);
        assert_eq!(crate::activity::session_look(&node), Some(Look::Working(None)));
        assert_eq!(waiting(&node), Some((Look::Working(None), "make — Running make".to_string())));
        // one blocked: it, and it alone, saying what it waits for and
        // since when -- the one working stays in
        node.set_window_status(&mut log, agent, Some(WindowStatus { since: 1_000, ..status(State::Blocked, "Wants to run\nmake") })).unwrap();
        let rs = waiting_rows(&node);
        assert_eq!(rs.iter().map(|r| (r.w, r.name.as_str(), r.waits.as_deref(), r.since)).collect::<Vec<_>>(), [(agent, "claude", Some("Wants to run make"), 1_000)]);
        assert_eq!(rs[0].glyph, Glyph::Look(Look::NeedsYou(None)));
        assert!(!rs[0].chosen && !rs[0].away);
        assert_eq!(waiting(&node), Some((Look::NeedsYou(None), "claude — Wants to run make".to_string())));
        // one failed and not yet seen, stashed: after those in the
        // tiling, and said to be stashed (a click brings it back)
        node.set_window_status(&mut log, other, Some(status(State::Error, "exit 2"))).unwrap();
        notify(&mut log, &mut node, other);
        node.stash_window(&mut log, other).unwrap();
        assert_eq!(waiting_rows(&node).iter().map(|r| (r.w, r.stashed, r.glyph)).collect::<Vec<_>>(), [(agent, false, Glyph::Look(Look::NeedsYou(None))), (other, true, Glyph::Look(Look::Failed { read: false }))]);
        // the failure seen (its notification taken): it goes back in,
        // its status standing still; the blocked one, looked at or not,
        // stays out until its program goes on
        notify(&mut log, &mut node, agent);
        take(&mut log, &mut node, agent);
        take(&mut log, &mut node, other);
        assert_eq!(node.window_status(other).map(|s| s.state), Some(State::Error));
        assert_eq!(waiting_rows(&node).iter().map(|r| r.w).collect::<Vec<_>>(), [agent]);
        // one done comes out only while its notification stands (it has
        // not been seen)
        node.set_window_status(&mut log, agent, Some(status(State::Done, "Fixed the build"))).unwrap();
        assert_eq!(waiting_rows(&node), vec![]);
        notify(&mut log, &mut node, agent);
        assert_eq!(waiting_rows(&node).iter().map(|r| (r.w, r.glyph, r.waits.as_deref())).collect::<Vec<_>>(), [(agent, Glyph::Look(Look::Done { read: false }), Some("Fixed the build"))]);
        take(&mut log, &mut node, agent);
        assert_eq!(waiting_rows(&node), vec![]);
        // and with only what has been seen left beside the one working,
        // the session's line is the one working's
        assert_eq!(waiting(&node).map(|w| w.0), Some(Look::Working(None)));
    }

    #[test]
    fn the_rows_are_every_window_in_the_tilings_order_then_those_out_of_it() {
        let (mut log, mut node, col) = session();
        let a = node.new_window(&mut log, col, "/tmp/proj/a.rs", "fn a() {}\n").unwrap();
        let b = node.new_window(&mut log, col, "b.rs", "").unwrap();
        let col2 = node.new_column(&mut log, None).unwrap();
        let c = node.new_window(&mut log, col2, "c.rs", "").unwrap();
        let d = node.new_window(&mut log, col2, "d.rs", "").unwrap();
        let e = node.new_window(&mut log, col2, "e.rs", "").unwrap();
        // a face on a: a's one row, named as the window is whatever
        // shows on it
        let by = node.attachment;
        let buf = node.create_buffer_as(&mut log, "/tmp/proj/+claude", "", None, WinKind::File, true).unwrap();
        let face = node.face_text(&mut log, a, "conversation", buf, by).unwrap();
        node.set_window_label(&mut log, face, Some("claude: fix it")).unwrap();
        // e stashed; d grown to its column, c hidden behind it
        node.stash_window(&mut log, e).unwrap();
        node.grow_window(&mut log, d, 3).unwrap();
        let rs = rows(&node, Some(a), |_| None);
        let said: Vec<(WindowId, &str, bool, bool, bool)> = rs.iter().map(|r| (r.w, r.name.as_str(), r.away, r.stashed, r.column)).collect();
        assert_eq!(said, vec![(a, "a.rs", false, false, false), (b, "b.rs", false, false, false), (d, "d.rs", false, false, true), (c, "c.rs", true, false, false), (e, "e.rs", true, true, false)]);
        // the ringed window's is the chosen row, whatever it shows
        assert_eq!(rs.iter().map(|r| r.chosen).collect::<Vec<_>>(), [true, false, false, false, false]);
        assert_eq!(rows(&node, None, |_| None).iter().filter(|r| r.chosen).count(), 0);
        // and its card says what the face is over, where its directory
        // would be; one showing its own body says nothing of the kind
        assert_eq!((over(&node, a).as_deref(), over(&node, b)), (Some("over a.rs"), None));
        // the face gone: the row is the window's own again
        node.take_face(&mut log, face).unwrap();
        assert_eq!(rows(&node, None, |_| None)[0].name, "a.rs");
    }

    #[test]
    fn a_rows_glyph_is_its_kind_unless_it_has_something_to_say_and_only_one_that_wants_the_user_has_a_second_line() {
        let (mut log, mut node, col) = session();
        let file = node.new_window(&mut log, col, "/tmp/proj/a.rs", "fn a() {}\n").unwrap();
        let dir = node.new_window_as(&mut log, col, "/tmp/proj/", "a.rs\n", &apex_core::node::Spec { kind: WinKind::Dir, ..Default::default() }).unwrap();
        let shell = term(&mut log, &mut node, col, "/tmp/proj/", "zsh");
        let agent = term(&mut log, &mut node, col, "/tmp/proj/", "claude");
        let of = |node: &Node, w: WindowId| rows(node, None, |_| None).into_iter().find(|r| r.w == w).unwrap();
        // nothing to say: what kind of window it is
        assert_eq!([file, dir, shell].map(|w| of(&node, w).glyph), [Glyph::Kind(Kind::Text), Glyph::Kind(Kind::Dir), Glyph::Kind(Kind::Term)]);
        // modified: its kind's icon, solid; nothing under its name
        let b = node.state.window(file).unwrap().body_buffer().unwrap();
        node.insert_text(&mut log, b, 0, "// more\n").unwrap();
        let r = of(&node, file);
        assert_eq!(r.glyph, Glyph::Modified(Kind::Text));
        assert!(Kind::Text.icon_modified().ends_with("/fill") && crate::icons::index(Kind::Text.icon_modified()) != crate::icons::index(Kind::Text.icon()));
        assert_eq!(r.waits, None);
        // working: its name crossed by the band (its row filled as far as it says it has come); what it
        // says is its card's to show, not its row's -- and modified
        // besides, it is the work that is said
        node.set_window_status(&mut log, shell, Some(status(State::Working, "Running make"))).unwrap();
        let r = of(&node, shell);
        assert_eq!((r.glyph, r.waits), (Glyph::Look(Look::Working(None)), None));
        node.set_window_status(&mut log, file, Some(WindowStatus { progress: Some(30), ..status(State::Working, "Saving") })).unwrap();
        assert_eq!(of(&node, file).glyph, Glyph::Look(Look::Working(Some(30))));
        // wanting the user: its dot, and what it waits for
        node.set_window_status(&mut log, agent, Some(status(State::Blocked, "Wants to run\nmake"))).unwrap();
        let r = of(&node, agent);
        assert_eq!((r.glyph, r.waits.as_deref()), (Glyph::Look(Look::NeedsYou(None)), Some("Wants to run make")));
        // failed, and not yet seen: its dot and what went wrong; seen,
        // its kind again and nothing under its name
        node.set_window_status(&mut log, agent, Some(status(State::Error, "exit 2"))).unwrap();
        notify(&mut log, &mut node, agent);
        let r = of(&node, agent);
        assert_eq!((r.glyph, r.waits.as_deref()), (Glyph::Look(Look::Failed { read: false }), Some("exit 2")));
        take(&mut log, &mut node, agent);
        let r = of(&node, agent);
        assert_eq!((r.glyph, r.waits), (Glyph::Kind(Kind::Term), None));
    }

    #[test]
    fn a_row_names_a_page_by_its_title_a_file_by_its_name_and_a_shell_by_its_label() {
        let (mut log, mut node, col) = session();
        let web = node.open_web_window(&mut log, col, "https://example.com/docs").unwrap();
        let file = node.new_window(&mut log, col, "/tmp/proj/crates/apex-client/src/sidebar.rs", "").unwrap();
        let shell = term(&mut log, &mut node, col, "/tmp/proj/", "zsh");
        let rs = rows(&node, None, |w| (w == web).then(|| "Example\nDomain".to_string()));
        let name = |w: WindowId| rs.iter().find(|r| r.w == w).unwrap().name.clone();
        assert_eq!(name(web), "Example Domain");
        assert_eq!(name(file), "sidebar.rs");
        assert_eq!(name(shell), "zsh");
        // the session's directory's own window: its name, not the mark
        // a tag starts a path with; a file in it from there on, as ever
        let dir = node.new_window_as(&mut log, col, "/tmp/proj/", "a.rs\n", &apex_core::node::Spec { kind: WinKind::Dir, ..Default::default() }).unwrap();
        node.state.meta.cwd = "/tmp/proj/".into();
        assert_eq!(title(&node, dir, None, 24), "proj/");
        assert_eq!(title(&node, file, None, 40), "sidebar.rs");
    }

    #[test]
    fn a_diff_nobody_has_named_is_called_by_the_file_it_is_showing() {
        let (mut log, mut node, col) = session();
        node.state.meta.cwd = "/tmp/proj/".into();
        let file = |name: &str| format!("diff --git a/{name} b/{name}\n--- a/{name}\n+++ b/{name}\n@@ -1 +1 @@\n-a\n+b\n");
        let text = format!("{}{}", file("src/a/x.rs"), file("docs/y.md"));
        let spec = apex_core::node::Spec { scratch: true, ..Default::default() };
        let w = node.new_window_as(&mut log, col, "/tmp/proj/", &text, &spec).unwrap();
        node.set_window_label(&mut log, w, Some(apex_diff::LABEL)).unwrap();
        // a text labelled Diff and not drawn as one is called that
        assert_eq!(names(&node, w), ("Diff".to_string(), "./".to_string()));
        node.set_diff(&mut log, w, true).unwrap();
        // at its top, its first file; by the name's last part
        assert_eq!(names(&node, w), ("diff: x.rs".to_string(), "./".to_string()));
        assert_eq!(title(&node, w, None, 40), "diff: x.rs");
        // scrolled into the second, the second: on its header's line,
        // and on what the diff says of it under that
        let second = text.find("diff --git a/docs").unwrap();
        for at in [second - 3, second, second + 40, text.len()] {
            node.set_origin(&mut log, apex_core::ViewId::Body(w), at).unwrap();
            assert_eq!(names(&node, w).0, if at < second { "diff: x.rs" } else { "diff: y.md" }, "{at}");
        }
        // written over, it is read again
        let b = node.state.window(w).unwrap().body_buffer().unwrap();
        node.replace_text(&mut log, b, 0, text.chars().count(), &file("z.go")).unwrap();
        assert_eq!(names(&node, w).0, "diff: z.go");
        // called something by its user, it is called that; and what is
        // no diff's text has no file to say
        node.set_window_label(&mut log, w, Some("the fix")).unwrap();
        assert_eq!(names(&node, w).0, "the fix");
        node.set_window_label(&mut log, w, Some(apex_diff::LABEL)).unwrap();
        node.replace_text(&mut log, b, 0, file("z.go").chars().count(), "nothing changed\n").unwrap();
        assert_eq!(names(&node, w).0, "Diff");
    }

    #[test]
    fn a_row_says_where_its_window_is_when_its_name_does_not_say_which() {
        let n = |name: &str, place: &str| Named { name: name.into(), place: place.into(), ..Default::default() };
        let apart_ = |rows: &[Named]| apart(rows, PLACE_ROOM);
        // a name that is one window's own says no more
        assert_eq!(apart_(&[n("a.rs", "src/"), n("b.rs", "src/")]), ["", ""]);
        // one that is two's: where each is, by the folders that differ
        assert_eq!(apart_(&[n("mod.rs", "src/a/"), n("mod.rs", "src/b/"), n("x.rs", "src/")]), ["…/a/", "…/b/", ""]);
        assert_eq!(apart_(&[n("mod.rs", "a/src/"), n("mod.rs", "b/src/")]), ["a/src/", "b/src/"]);
        assert_eq!(apart_(&[n("mod.rs", "crates/a/src/"), n("mod.rs", "crates/b/src/")]), ["…/a/src/", "…/b/src/"]);
        // (the session's directory is itself, and one inside another whole)
        assert_eq!(apart_(&[n("Makefile", "./"), n("Makefile", "tools/"), n("Makefile", "/opt/tools/")]), ["./", "tools/", "/opt/tools/"]);
        // a kind's word says where always, cut at its start when long
        let output = |place: &str| Named { name: "Output".into(), kinds: true, place: place.into(), doing: None };
        assert_eq!(apart_(&[output("./")]), ["./"]);
        assert_eq!(apart_(&[output("/data/users/someone/fbsource/fbcode/monarch/hyperactor/")]), ["…/monarch/hyperactor/"]);
        assert_eq!(apart_(&[output("/data/fbcode/monarch/hyperactor/"), output("/data/fbcode/monarch/hyperactor_mesh/")]), ["…/hyperactor/", "…/hyperactor_mesh/"]);
        // two of a name in one place: what each is doing, where it says;
        // the one elsewhere, where; and what says nothing, its place
        let sh = |place: &str, doing: Option<&str>| Named { name: "zsh".into(), kinds: false, place: place.into(), doing: doing.map(String::from) };
        assert_eq!(apart_(&[sh("./", Some("cargo test")), sh("./", Some("vim a.rs")), sh("src/", Some("ls"))]), ["cargo test", "vim a.rs", "src/"]);
        assert_eq!(apart_(&[sh("./", None), sh("./", Some("ls"))]), ["./", "ls"]);
        // a page's site is no path: whole, and cut at its end
        assert_eq!(apart_(&[n("Home", "example.com"), n("Home", "example.org")]), ["example.com", "example.org"]);
        assert_eq!(cut("a-very-long-host-name.example.com", 12), "a-very-long…");
        assert_eq!(cut("/a/b/a-folder-with-a-name-longer-than-the-room/", 12), "…/a-folder-with-a-name-longer-than-the-room/");
    }

    #[test]
    fn the_sessions_rows_tell_two_outputs_and_two_shells_apart() {
        use apex_core::PromptMark;
        let (mut log, mut node, col) = session();
        node.state.meta.cwd = "/tmp/proj/".into();
        let spec = apex_core::node::Spec { kind: WinKind::Output, scratch: true, ..Default::default() };
        let (one, two) = (node.new_window_as(&mut log, col, "/tmp/proj/", "", &spec).unwrap(), node.new_window_as(&mut log, col, "/tmp/proj/sub/", "", &spec).unwrap());
        let file = node.new_window(&mut log, col, "/tmp/proj/src/lib.rs", "").unwrap();
        let (a, b) = (term(&mut log, &mut node, col, "/tmp/proj/", "zsh"), term(&mut log, &mut node, col, "/tmp/proj/", "zsh"));
        let ran = |cmd: &str| PromptMark { prompt: 0, output: None, end: None, exit: None, cmd: Some(cmd.into()), started: None, ended: None, seq: 1 };
        for (t, cmd) in [(1, "cargo test"), (2, "vim a.rs")] {
            node.state.terms.get_mut(&TermId(t)).unwrap().marks.push(ran(cmd));
        }
        let rs = rows(&node, None, |_| None);
        let said = |w: WindowId| rs.iter().find(|r| r.w == w).map(|r| (r.name.as_str(), r.place.as_str())).unwrap();
        assert_eq!([said(one), said(two)], [("Output", "./"), ("Output", "sub/")]);
        assert_eq!(said(file), ("lib.rs", ""));
        assert_eq!([said(a), said(b)], [("zsh", "cargo test"), ("zsh", "vim a.rs")]);
        // and from what else a list holds: the menu's closed ones
        let closed = [Named { name: "lib.rs".into(), place: "old/".into(), ..Default::default() }];
        assert_eq!(wheres(&node, |_| None, &closed, PLACE_ROOM).get(&file).map(String::as_str), Some("src/"));
        assert_eq!(wheres(&node, |_| None, &[], PLACE_ROOM).get(&file), None);
    }
}

/// How long a host is left alone after `fails` askings in a row went
/// unanswered: the minute between askings, doubled each time, up to a
/// quarter of an hour or so. A host that is off is not connected to
/// every minute for as long as the sidebar shows.
fn ask_after(fails: u32) -> std::time::Duration {
    std::time::Duration::from_secs(60 << fails.min(4))
}

/// Each host's askings that failed, in a row, and when the last was.
static ASKED: std::sync::Mutex<Vec<(Host, u32, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());

/// Whether `h` is to be asked for its sessions now (`ask_after`), the
/// sidebar asking every minute.
fn asking(h: &Host) -> bool {
    let asked = ASKED.lock().unwrap();
    // (a little under, so that a tick landing just short does not wait
    // a whole minute more)
    asked.iter().find(|(x, _, _)| x == h).is_none_or(|(_, fails, at)| *fails == 0 || at.elapsed() + std::time::Duration::from_secs(5) >= ask_after(*fails))
}

/// A host answered, or did not.
fn asked(h: &Host, ok: bool) {
    let mut asked = ASKED.lock().unwrap();
    let now = std::time::Instant::now();
    match asked.iter_mut().find(|(x, _, _)| x == h) {
        Some(e) => *e = (h.clone(), if ok { 0 } else { e.1 + 1 }, now),
        None => asked.push((h.clone(), u32::from(!ok), now)),
    }
}

/// Every host is asked at the next asking, whatever it last did: the
/// Mac woke, or its network changed, and what was unreachable may not be.
pub fn ask_all_again() {
    ASKED.lock().unwrap().clear();
}

/// What the card beside a row says of a tab whose link is not up: the
/// reason in full, which the row has only a word for. Nothing for one
/// that is up, coming, or simply not attached yet.
pub(crate) fn why_down(state: &crate::pool::State) -> Option<String> {
    match state {
        crate::pool::State::Down(why) if why != "not attached" => Some(format!("Offline: {why}")),
        crate::pool::State::Stalled => Some("Stalled: the daemon is not answering. What this session last showed is not shown until it does.".into()),
        _ => None,
    }
}

impl Acme {
    /// What stands beside a session's row under the pointer: its card
    /// (`session_preview`) while the app holds its replica, else why it
    /// holds none (`session_why`).
    pub fn session_hover(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        match self.session_preview(cx) {
            Some(card) => Some(card),
            None => self.session_why(cx),
        }
    }

    /// The pointer on the row of a session whose link is down (not the
    /// one shown, whose page says it): beside the row, the session, and
    /// why it is offline in full -- what ssh said, where it said
    /// anything -- which the row's one word cannot hold.
    fn session_why(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if !self.sidebar_shown() {
            return None;
        }
        let id = self.sidebar_hover.filter(|id| *id != self.tab)?;
        let at = self.sidebar_rows.borrow().get(&id).copied()?;
        let tab = Pool::tab(cx, id)?;
        let why = why_down(&tab.state)?;
        let t = theme::theme();
        let (x, y) = (crate::shell::SIDEBAR_W + 4., (f32::from(at.top()) - 8.).max(8.));
        Some(
            crate::shell::popover()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(320.))
                .p(px(10.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .text_size(px(12.5))
                .child(self.overlay_mark())
                .child(div().font_weight(crate::fonts::weight(FontWeight::SEMIBOLD)).child(tab.url.describe()))
                .child(div().child(why))
                .children(Pool::retry_said(cx, id).map(|when| div().text_color(rgb(t.panel_dim)).child(format!("attaching again {when}"))))
                .into_any_element(),
        )
    }

    /// Host `h` forgotten (the × on its row): out of the known hosts and
    /// the recent sessions, and off the sidebar.
    fn forget_host(&mut self, h: &Host) {
        crate::shell::forget_host(h);
        self.sidebar_hosts.retain(|(x, _)| x != h);
        self.host_hover = None;
    }

    /// Every known host asked for its sessions, in the background: what
    /// it had last shown until it answers, and kept if it does not.
    pub fn sidebar_refresh(&mut self, cx: &mut Context<Self>) {
        self.sidebar_asked = Some(std::time::Instant::now());
        let mut hosts = crate::shell::known_hosts();
        for t in Pool::tabs(cx) {
            let h = Host::of(&t.url);
            if !hosts.contains(&h) {
                hosts.push(h);
            }
        }
        let mut known = crate::shell::known_sessions();
        for h in &hosts {
            if !self.sidebar_hosts.iter().any(|(x, _)| x == h) {
                self.sidebar_hosts.push((h.clone(), Loading::Seeded(known.remove(h).unwrap_or_default())));
            }
        }
        self.sidebar_hosts.sort_by_key(|(h, _)| hosts.iter().position(|x| x == h).unwrap_or(usize::MAX));
        for h in hosts {
            // one that has not been answering is asked less and less
            // often: each asking is a connection made to it and waited on
            if !h.is_local() && !asking(&h) {
                continue;
            }
            let (host, socket) = (h.clone(), self.socket.clone());
            let asking = cx.background_executor().spawn(async move {
                if host.is_local() {
                    let Some(socket) = socket else { return Err("no daemon".to_string()) };
                    apex_server::remote::list_sessions(&socket).map_err(|e| e.to_string())
                } else {
                    apex_server::providers::list_sessions(&host.dest()).map_err(|e| e.to_string())
                }
            });
            cx.spawn(async move |this, cx| {
                let r = asking.await;
                let _ = cx.update(|cx| {
                    let _ = this.update(cx, |acme, cx| {
                        let before = acme.sidebar_hosts.iter().find(|(x, _)| *x == h).map(|(_, l)| l.sessions().to_vec()).unwrap_or_default();
                        asked(&h, r.is_ok());
                        let loaded = match r {
                            Ok(names) => {
                                crate::shell::note_sessions(&h, &names);
                                Loading::Ready(names)
                            }
                            Err(e) => Loading::Failed(before, e),
                        };
                        match acme.sidebar_hosts.iter_mut().find(|(x, _)| *x == h) {
                            Some(e) => e.1 = loaded,
                            None => acme.sidebar_hosts.push((h.clone(), loaded)),
                        }
                        cx.notify();
                    });
                });
            })
            .detach();
        }
    }
}
