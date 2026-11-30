//! The sidebar (the modern-mac experiment), a browser's as Dia has it:
//! in a card a little in from the window's edges, as Manifold's is, the
//! sessions as a grid of small square tiles at its top, the shown
//! session's windows as one flat list of one kind of row under them, and
//! a quiet row at its foot whose chevron opens a menu of the windows,
//! open and lately closed.
//!
//! A tile is a session: its initial on its disc, the one shown raised.
//! Every known host's sessions are there, asked for in the background --
//! this Mac's first, then each other host's together, a host's run of
//! tiles underlined in its colour as Manifold underlines another
//! machine's spaces (a run broken by a row's end underlined on each
//! row); those open in the app as their tabs, the others fainter, a
//! click opening one. A host that does not answer keeps what it had
//! last, its line dashed. A tile's corner says how its session's work
//! stands: a dot while a window there is working, its status's icon when
//! one waits for the user (⌘⇧J lists them). The pointer on a tile shows
//! the session sketched (`switcher`), B3 what else is done with it. The
//! last tile, dashed, is a session not here yet.
//!
//! A row is a window: one glyph and its name. All of the session's are
//! there -- those in the tiling in its order, column by column, a little
//! more room where a column ends; then, fainter under a hairline, those
//! out of it: hidden behind a window grown to its column or the row, and
//! stashed. A window under a lens is its lens's row. The glyph is the
//! window's kind, unless the window has something to say, when it is its
//! handle's mark: working, waiting, failed, modified. Only a window that
//! waits says more, on a second line; anything else a window says is on
//! the card the pointer brings up beside its row. The window with the
//! keys has the one raised pill. A click on a row reveals its window and
//! lands on it, as taking a notification does (a stashed one comes
//! back). Nothing here is new to apex but the way in: a tile is the tab
//! the strip had, and a window row is acme's `show`.

use gpui::{div, prelude::*, px, rgb, BoxShadow, Context, FontWeight, MouseButton};

use apex_core::{Node, WindowId};

use crate::app::Acme;
use crate::card::Kind;
use crate::pool::{Pool, Tab, TabId};
use crate::shell::pjw;
use crate::shell::{Host, Loading};
use crate::text_element::Dot;
use crate::theme;

/// How far the card sits in from the window's edges.
pub const INSET: f32 = 6.;
/// A window's row, and the row at the card's foot.
const ROW_H: f32 = 30.;
pub const FOOT_H: f32 = 30.;
/// From the card's edge to its tiles and rows.
const PAD: f32 = 9.;
/// A session's tile: square, five across the card (`shell::SIDEBAR_W`
/// less the card's inset, its hairline and `PAD` on each side is 204:
/// five tiles and the four gaps between them), its avatar the disc a
/// session's row had.
pub const TILE: f32 = 36.;
pub const TILE_GAP: f32 = 6.;
pub const PER_ROW: usize = 5;
const AVATAR: f32 = 20.;
/// A host's underline, Manifold's (`SpaceStrip`): more room between rows
/// when there are underlines, so each is its row's; how far under its
/// tiles a line is, how thick, and how far in from its run's ends.
pub const UNDERLINE_ROOM: f32 = 8.;
const UNDERLINE_DROP: f32 = 4.5;
const UNDERLINE_W: f32 = 2.;
const UNDERLINE_IN: f32 = 2.;
/// The more room over a row where a column ends.
const COLUMN_GAP: f32 = 8.;
/// A row's name, in runes: what fits its width at its size (`fit_path`).
const NAME_ROOM: usize = 24;
/// How long the pointer rests on a row before its card comes.
pub const REST: std::time::Duration = std::time::Duration::from_millis(450);
/// A row's card: how wide.
const CARD_W: f32 = 300.;

/// The disc of a session not shown, and the row of the one that is.
pub fn avatar_idle(dark: bool) -> u32 {
    if dark { 0x58585C } else { 0xB8B8BC }
}

pub fn chosen_row(dark: bool) -> u32 {
    if dark { 0x3A3A3C } else { 0xFFFFFF }
}

/// The raised pill's shadow: the chosen tile's and the chosen row's.
fn raised(dark: bool) -> Vec<BoxShadow> {
    vec![BoxShadow { color: gpui::hsla(0., 0., 0., if dark { 0.4 } else { 0.08 }), offset: gpui::point(px(0.), px(1.)), blur_radius: px(2.), spread_radius: px(0.), inset: false }]
}

// ---- the tiles ---------------------------------------------------------------

/// Whose a tile is: one of the app's tabs, or a host's session not open
/// in the app.
#[derive(Clone, Debug, PartialEq)]
pub enum Who {
    Tab(TabId),
    Known(apex_server::providers::SessionUrl),
}

/// A session's tile.
#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    pub who: Who,
    pub name: String,
    /// Its host, when that is not this Mac: which of the remote hosts,
    /// in the order they stand (`host_colors` colours them by it).
    pub remote: Option<usize>,
    /// Its host's name, when that is not this Mac.
    pub host: Option<Host>,
    /// Its host did not answer when asked for its sessions.
    pub down: bool,
}

/// The tiles in their order, from the hosts as they are known -- each
/// with its sessions as last heard and whether it failed to answer --
/// and the app's tabs: this Mac's first, then each other host's
/// together, in the hosts' order (a host only a tab is on after them);
/// under each host its tabs, in the tabs' order, then its other
/// sessions.
pub fn tiles(hosts: &[(Host, Vec<apex_server::providers::SessionUrl>, bool)], tabs: &[Tab]) -> Vec<Tile> {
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
    let mut out = Vec::new();
    let mut remotes = 0;
    for (h, known, down) in order {
        let remote = (!h.is_local()).then(|| {
            remotes += 1;
            remotes - 1
        });
        let host = remote.map(|_| h.clone());
        for t in tabs.iter().filter(|t| Host::of(&t.url) == h) {
            out.push(Tile { who: Who::Tab(t.id), name: t.url.session.clone(), remote, host: host.clone(), down });
        }
        for u in known.iter().filter(|u| !tabs.iter().any(|t| same(&t.url, u))) {
            out.push(Tile { who: Who::Known(u.clone()), name: u.session.clone(), remote, host: host.clone(), down });
        }
    }
    out
}

/// A host's line under a run of its tiles: the row, the tiles it is
/// under (from the first to the one past the last, across the row), and
/// which remote host's it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub row: usize,
    pub from: usize,
    pub to: usize,
    pub remote: usize,
}

/// The underlines for tiles in rows of `per_row`, each tile's remote
/// host given (none for this Mac's): one line across each run of a
/// host's tiles, a run broken by a row's end a line on each row; none
/// under this Mac's.
pub fn runs(remotes: &[Option<usize>], per_row: usize) -> Vec<Run> {
    let per_row = per_row.max(1);
    let mut out: Vec<Run> = Vec::new();
    for (i, r) in remotes.iter().enumerate() {
        let Some(remote) = *r else { continue };
        let (row, at) = (i / per_row, i % per_row);
        match out.last_mut() {
            Some(run) if run.remote == remote && run.row == row && run.to == at => run.to = at + 1,
            _ => out.push(Run { row, from: at, to: at + 1, remote }),
        }
    }
    out
}

/// How tall `n` tiles (the dashed one among them) stand in rows of
/// `per_row`, with the room for underlines when there are any.
pub fn tiles_height(n: usize, per_row: usize, underlined: bool) -> f32 {
    let rows = n.max(1).div_ceil(per_row.max(1)) as f32;
    let room = if underlined { UNDERLINE_ROOM } else { 0. };
    rows * TILE + (rows - 1.) * (TILE_GAP + room) + room
}

/// The colours remote hosts are told apart by, Manifold's (`hostPalette`):
/// an azure, an orange, a deep plum by day; sky, amber, a pale pink by
/// night -- apart in lightness as well as hue, so told apart by eyes
/// that do not tell red from green; three, a fourth host sharing one.
const HOST_PALETTE: [(u32, u32); 3] = [(0x2266FF, 0x99BBFF), (0xBB5500, 0xFFAA00), (0x771155, 0xFFCCDD)];

/// Which of the palette each remote host has, Manifold's rule: its own
/// from its name (the same wherever it is seen), the next one free if
/// another host has that already.
pub fn host_colors(hosts: &[String]) -> Vec<usize> {
    let n = HOST_PALETTE.len();
    let mut taken: Vec<usize> = Vec::new();
    hosts
        .iter()
        .map(|host| {
            // (FNV-1a, as Manifold hashes a host's name)
            let h = host.bytes().fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
            let mut i = (h % n as u32) as usize;
            for _ in 0..n {
                if !taken.contains(&i) {
                    break;
                }
                i = (i + 1) % n;
            }
            taken.push(i);
            i
        })
        .collect()
}

/// Colour `i` of the hosts' as a line on `ground`: deepened by day or
/// lightened by night until it stands off the ground as a mark must.
pub fn host_line(i: usize, dark: bool, ground: u32) -> u32 {
    let (day, night) = HOST_PALETTE[i % HOST_PALETTE.len()];
    let (mut c, toward) = if dark { (night, 0xFFFFFF) } else { (day, 0x000000) };
    for _ in 0..20 {
        if crate::contrast::ratio(c, ground) >= 3. {
            break;
        }
        c = crate::text_element::mix(c, toward, 0.1);
    }
    c
}

/// What a tile's corner says of its session's work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    None,
    /// A window there is working: a dot.
    Working,
    /// One waits for the user: its status's icon (none where it has no
    /// status: a tool's notification alone, pjw's face).
    Waits(Option<usize>),
}

/// Does window `w`'s status wait for the user: blocked or failed, looked
/// at or not, or done with its notification still standing?
fn waits(node: &Node, w: WindowId, s: &apex_core::state::WindowStatus) -> bool {
    // (a notification on a window under a lens is its place's)
    crate::attention::stands(s.state) || (asks(s.state) && node.state.layout.chain(w).iter().any(|x| node.window_notified(*x)))
}

/// Every window of a session a row stands for: those in the tiling,
/// column by column, then the stashed.
fn places(node: &Node) -> impl Iterator<Item = WindowId> + '_ {
    let l = &node.state.layout;
    l.cols.iter().flat_map(|c| c.wins.iter().map(|s| s.window)).chain(l.stash.iter().map(|s| s.slot.window))
}

/// A session's tile's mark, from its replica: the most pressing status
/// that waits for the user, else that something there is working.
pub fn tile_mark(node: &Node) -> Mark {
    let waiting = places(node).filter_map(|w| node.place_status(w).filter(|s| waits(node, w, s))).max_by_key(|s| s.state.rank());
    if let Some(s) = waiting {
        return Mark::Waits(crate::text_element::status_icon(s.state, s.kind));
    }
    if node.notifications().next().is_some() {
        return Mark::Waits(None);
    }
    if places(node).any(|w| node.place_working(w)) { Mark::Working } else { Mark::None }
}

// ---- the rows ----------------------------------------------------------------

/// A row's one glyph: what kind of window it is, or -- the window having
/// something to say -- its handle's mark.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Glyph {
    Kind(Kind),
    /// Its handle's dot as its tag shows it: working (the ring round it),
    /// modified (filled).
    Dot(Dot),
    /// It waits for the user, or failed: its status's icon.
    Status(usize),
}

/// A window's row.
#[derive(Clone, Debug, PartialEq)]
pub struct WinRow {
    pub w: WindowId,
    pub name: String,
    pub glyph: Glyph,
    /// What it waits for, when it waits for the user: one line.
    pub waits: Option<String>,
    /// The window with the keys: the raised pill.
    pub chosen: bool,
    /// Out of the tiling: hidden behind a window grown to its column or
    /// the row, or stashed -- the last, fainter group.
    pub away: bool,
    pub stashed: bool,
    /// The first of a column after the first: a little more room over it.
    pub column: bool,
}

/// Window `w`'s glyph: its status's icon when it waits for the user or
/// failed; its handle's dot while it works or is modified; else its
/// kind's icon.
pub fn glyph(node: &Node, w: WindowId) -> Glyph {
    if let Some(i) = node.place_status(w).filter(|s| waits(node, w, s)).and_then(|s| crate::text_element::status_icon(s.state, s.kind)) {
        return Glyph::Status(i);
    }
    if node.place_working(w) || node.window_unsaved(w) {
        return Glyph::Dot(crate::strips::dot_in(node, w, None));
    }
    Glyph::Kind(crate::card::kind(node, w))
}

/// The shown session's rows: its windows in the tiling's order, column
/// by column and down each; then those out of it -- hidden behind a
/// window grown to its column or the row, then the stashed, the latest
/// put away first. `ringed` is the window with the keys (`Acme::
/// key_window`), whose place's row is the chosen one; `page` what a
/// page calls itself, where the window showing it knows.
pub fn rows(node: &Node, ringed: Option<WindowId>, page: impl Fn(WindowId) -> Option<String>) -> Vec<WinRow> {
    let l = &node.state.layout;
    let ringed = ringed.map(|w| l.top_of(w));
    let row = |w: WindowId, away: bool, stashed: bool, column: bool| WinRow {
        w,
        name: title(node, w, page(w).as_deref(), NAME_ROOM),
        glyph: glyph(node, w),
        waits: node.place_status(w).filter(|s| waits(node, w, s)).and_then(|s| s.text()).map(|t| crate::card::one_line(&t, 120)),
        chosen: ringed == Some(w),
        away,
        stashed,
        column,
    };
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

/// A window as its row names it, in `room` runes: a page by what it
/// calls itself; a file or a directory by its path from the session's
/// directory, its folders given up before its name is (`fit_path`); a
/// window with a label by the label -- a terminal's or a transcript's
/// with its directory's last part after it, which tells one shell from
/// the next.
pub(crate) fn title(node: &Node, w: WindowId, page: Option<&str>, room: usize) -> String {
    if let Some(t) = page.filter(|t| !t.trim().is_empty() && node.is_url_page(w)) {
        return crate::card::one_line(t, crate::card::TITLE);
    }
    let (what, place) = names(node, w);
    let path = node.window_path(w);
    // (its own label, or the one its kind gives it: `names`)
    let labelled = node.window_label(w).is_some() || node.window_kind(w) == apex_core::WinKind::Errors || node.is_buffer_page(w);
    match labelled {
        false if path.starts_with('/') => fit_path(&shown(&path, &node.state.meta.cwd), room),
        true if path.ends_with('/') && place != "./" => {
            let folder = split_name(&path).0;
            if what.chars().count() + folder.chars().count() + 3 <= room { format!("{what} · {folder}") } else { what }
        }
        _ => what,
    }
}

/// A path in `room` runes, cut in its middle so its name survives: its
/// first folder kept, as an address keeps its host, and the folders
/// after it put away behind `/⋯`, the fewest that make it fit
/// (`webbar::fit`, an address's fitting); its name alone when even that
/// is too long.
pub(crate) fn fit_path(path: &str, room: usize) -> String {
    if path.chars().count() <= room {
        return path.to_string();
    }
    let trimmed = path.trim_end_matches('/');
    let slash = if path.ends_with('/') && !trimmed.is_empty() { "/" } else { "" };
    let (root, rest) = match trimmed.strip_prefix('/') {
        Some(r) => ("/", r),
        None => ("", trimmed),
    };
    let steps: Vec<&str> = rest.split('/').collect();
    let n = steps.len();
    let parts: Vec<crate::webbar::Part> = steps
        .iter()
        .enumerate()
        .map(|(i, s)| crate::webbar::Part { text: format!("{}{s}{}", if i == 0 { root } else { "/" }, if i + 1 == n { slash } else { "" }), bright: i == 0, to: String::new() })
        .collect();
    let fitted: String = crate::webbar::fit(parts, room).iter().map(|p| p.text.as_str()).collect();
    if n > 1 && fitted.chars().count() <= room { fitted } else { format!("{}{slash}", steps[n - 1]) }
}

impl Acme {
    /// The sidebar: a column down the window's left, under the title bar,
    /// its card on the columns' ground -- the tiles, the rows, and at its
    /// foot what is on its way (`transfers`) and the row with the menu's
    /// chevron.
    pub fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme::theme();
        let dark = theme::is_dark();
        let card = t.strip;
        // the tiles stay where they are; the rows scroll under them
        let grid = div().flex_none().px(px(PAD)).child(self.tile_grid(cx));
        let mut list = div().id("sessions").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().px(px(PAD));
        if self.waiting.is_none() {
            list = list.child(self.window_rows(cx));
        }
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
                    .child(grid)
                    .child(list)
                    // files on their way (`transfers`)
                    .children(self.transfers_foot(cx))
                    .child(self.sidebar_foot(cx)),
            )
            // a click in the sidebar is the sidebar's, not acme's
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
    }

    /// The tiles as they stand now (`tiles`): the hosts as they are
    /// known, and the app's tabs.
    pub(crate) fn sidebar_tiles(&self, cx: &gpui::App) -> Vec<Tile> {
        let mut hosts: Vec<(Host, Vec<apex_server::providers::SessionUrl>, bool)> =
            self.sidebar_hosts.iter().map(|(h, l)| (h.clone(), l.sessions().iter().map(|s| h.url_of(s)).collect(), matches!(l, Loading::Failed(..)))).collect();
        if hosts.is_empty() {
            hosts = crate::shell::known_hosts().into_iter().map(|h| (h, Vec::new(), false)).collect();
        }
        let mut out = tiles(&hosts, &Pool::tabs(cx));
        // (this window knows its own session's name before its tab does)
        if self.in_process() {
            for t in out.iter_mut().filter(|t| t.who == Who::Tab(self.tab)) {
                t.name = "in-process".to_string();
            }
        }
        out
    }

    /// The grid of tiles at the card's top: a session a tile, five
    /// across, each remote host's run underlined in its colour, and last
    /// the dashed tile that is a session not here yet (the picker's).
    fn tile_grid(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme::theme();
        let dark = theme::is_dark();
        let tiles = self.sidebar_tiles(cx);
        let remotes: Vec<Option<usize>> = tiles.iter().map(|t| t.remote).collect();
        let underlined = remotes.iter().any(Option::is_some);
        // each remote host's colour, by its name
        let mut names: Vec<String> = Vec::new();
        for tile in &tiles {
            if let (Some(i), Some(h)) = (tile.remote, &tile.host) {
                if names.len() == i {
                    names.push(h.arg.clone());
                }
            }
        }
        let colors = host_colors(&names);
        let step = TILE + TILE_GAP + if underlined { UNDERLINE_ROOM } else { 0. };
        let at = |i: usize| ((i % PER_ROW) as f32 * (TILE + TILE_GAP), (i / PER_ROW) as f32 * step);
        let mut grid = div().relative().flex_none().w(px(PER_ROW as f32 * TILE + (PER_ROW as f32 - 1.) * TILE_GAP)).h(px(tiles_height(tiles.len() + 1, PER_ROW, underlined))).mb(px(10.));
        // how each one's work stands, from its replica: this window's, or
        // the parked one's
        let marks: Vec<Mark> = {
            let parked = Pool::parked_nodes(cx);
            let node = |tile: &Tile| match tile.who {
                Who::Tab(id) if id == self.tab => (self.connected && self.waiting.is_none()).then_some(&self.node),
                Who::Tab(id) => parked.iter().find(|(p, _, _)| *p == id).map(|(_, _, n)| *n),
                Who::Known(_) => None,
            };
            tiles.iter().map(|tile| node(tile).map_or(Mark::None, tile_mark)).collect()
        };
        for (i, tile) in tiles.iter().enumerate() {
            let (x, y) = at(i);
            grid = grid.child(self.tile(i, tile, marks[i], cx).absolute().left(px(x)).top(px(y)));
        }
        // another host's sessions: underlined in its colour, row by row
        // (this Mac's are not), dashed where the host did not answer
        for run in runs(&remotes, PER_ROW) {
            let (x, y) = at(run.row * PER_ROW + run.from);
            let w = (run.to - run.from) as f32 * (TILE + TILE_GAP) - TILE_GAP;
            let ink = colors.get(run.remote).map_or(t.text_dim, |c| host_line(*c, dark, t.strip));
            let down = tiles[run.row * PER_ROW + run.from].down;
            let line = div().absolute().left(px(x + UNDERLINE_IN)).top(px(y + TILE + UNDERLINE_DROP)).w(px(w - 2. * UNDERLINE_IN)).h(px(UNDERLINE_W));
            grid = grid.child(if down { line.border_t(px(UNDERLINE_W)).border_dashed().border_color(rgb(ink)) } else { line.rounded(px(1.)).bg(rgb(ink)) });
        }
        // one more: a session not here yet, as the strip's + was
        let (x, y) = at(tiles.len());
        let hover = theme::step(t.strip, 1);
        grid.child(
            div()
                .id("new-session")
                .absolute()
                .left(px(x))
                .top(px(y))
                .size(px(TILE))
                .rounded(px(9.))
                .border_1()
                .border_dashed()
                .border_color(rgb(crate::text_element::mix(t.strip, t.text_dim, 0.6)))
                .flex()
                .items_center()
                .justify_center()
                .cursor_default()
                .text_size(px(16.))
                .text_color(rgb(t.text_dim))
                .hover(move |s| s.bg(rgb(hover)))
                .child("+")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.tile_menu = None;
                        if this.selector.is_some() {
                            this.close_selector(cx);
                        } else {
                            this.open_selector(cx);
                        }
                        cx.stop_propagation();
                    }),
                ),
        )
    }

    /// Tile `i`: its session's initial on its disc -- the shown one's in
    /// the accent, on the raised fill; one not open in the app a ring,
    /// fainter; one whose tab is not simply up (connecting, offline)
    /// dimmed -- and in its corner how its work stands (`tile_mark`).
    /// B1 goes there (one not open is opened), B3 has what else is done
    /// with it (`tile_menu_panel`), and the pointer on it its card
    /// (`session_preview`).
    fn tile(&self, i: usize, tile: &Tile, mark: Mark, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let t = theme::theme();
        let dark = theme::is_dark();
        let (chosen, idle) = (chosen_row(dark), avatar_idle(dark));
        let flat = theme::step(t.strip, 1);
        let hover = theme::step(t.strip, 2);
        let current = tile.who == Who::Tab(self.tab);
        let tab = match &tile.who {
            Who::Tab(id) => Pool::tab(cx, *id),
            Who::Known(_) => None,
        };
        let word = tab.as_ref().and_then(|tab| self.tab_word(tab, cx));
        let initial = tile.name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "·".into());
        let disc = if current { t.accent } else { idle };
        let avatar = div().flex_none().size(px(AVATAR)).rounded_full().flex().items_center().justify_center().text_size(px(11.)).font_weight(crate::fonts::weight(FontWeight::BOLD)).child(initial);
        let avatar = match tile.who {
            // (white on a light disc did not read)
            Who::Tab(_) => avatar.bg(rgb(disc)).text_color(rgb(t.initial_ink(disc))).when(word.is_some() && !current, |d| d.opacity(0.55)),
            Who::Known(_) => avatar.border(px(1.25)).border_color(rgb(idle)).text_color(rgb(t.text_dim)),
        };
        let under = if current { chosen } else { flat };
        let mark = match mark {
            // (this session's own notifications are its rows' to say)
            Mark::Waits(None) if current => None,
            Mark::None => None,
            m => Some(mark_element(m, under)),
        };
        // where the tile is drawn: its card stands beside it
        let at = self.sidebar_rows.clone();
        let mut el = div()
            .id(("session", i))
            .size(px(TILE))
            .rounded(px(9.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_default()
            .child(gpui::canvas(move |b, _, _| { at.borrow_mut().insert(i, b); }, |_, _, _, _| {}).absolute().top(px(0.)).left(px(0.)).size_full())
            .child(avatar)
            .children(mark);
        el = match (&tile.who, current) {
            (_, true) => el.bg(rgb(chosen)).shadow(raised(dark)),
            (Who::Tab(_), false) => el.bg(rgb(flat)).hover(move |s| s.bg(rgb(hover))),
            (Who::Known(_), false) => el.hover(move |s| s.bg(rgb(flat))),
        };
        let (who, menu) = (tile.who.clone(), tile.clone());
        el.on_hover(cx.listener(move |this, over: &bool, _, cx| {
            if *over {
                this.tile_hover = Some(i);
            } else if this.tile_hover == Some(i) {
                this.tile_hover = None;
            }
            cx.notify();
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, window, cx| {
                this.tile_menu = None;
                match &who {
                    Who::Tab(id) if *id != this.tab => this.switch_to(*id, window, cx),
                    Who::Tab(_) => {}
                    Who::Known(url) => {
                        this.switch_to_url(url, window, cx);
                        cx.defer(|cx| crate::shell::save_open(cx));
                    }
                }
                cx.notify();
                cx.stop_propagation();
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, _, _, cx| {
                this.tile_menu = Some((i, menu.clone()));
                cx.notify();
                cx.stop_propagation();
            }),
        )
    }

    /// What B3 on a tile offers, beside it: for a tab, a new name for its
    /// session and the tab closed (the session stays on its host), as a
    /// session's row had on B3 and its ×; for a session not open here,
    /// opening it, and its host forgotten when none of that host's is
    /// open (as the host's row had).
    pub fn tile_menu_panel(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let (i, tile) = self.tile_menu.as_ref()?;
        if !self.sidebar_shown() {
            return None;
        }
        let at = self.sidebar_rows.borrow().get(i).copied()?;
        let row = |id: &'static str| {
            let row = div().id(id).relative().flex_none().h(px(crate::shell::POPOVER_ROW_H)).pl(px(12.)).pr(px(12.)).rounded(px(crate::shell::POPOVER_ROW_R)).flex().flex_row().items_center().cursor_default();
            crate::shell::chosen_under_pointer(row, crate::shell::Act::Exec, crate::shell::BAR_INSET, "tile-menu-row")
        };
        let mut panel = crate::shell::popover()
            .id("tile-menu")
            .absolute()
            .left(at.left())
            .top(at.bottom() + px(4.))
            .min_w(px(160.))
            .p(px(crate::shell::POPOVER_PAD))
            .flex()
            .flex_col()
            .child(self.overlay_mark())
            .child(crate::shell::note(match &tile.host {
                Some(h) => format!("{} · {}", tile.name, h.arg),
                None => tile.name.clone(),
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        match tile.who.clone() {
            Who::Tab(id) => {
                let url = Pool::url_of(cx, id)?;
                let current = id == self.tab;
                panel = panel
                    .child(row("tile-rename").child("Rename…").on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.tile_menu = None;
                            this.open_rename(url.clone(), cx);
                            cx.stop_propagation();
                        }),
                    ))
                    .child(row("tile-close").child("Close Tab").on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.tile_menu = None;
                            if current {
                                this.close_current_session(window, cx);
                            } else {
                                Pool::let_go(cx, id);
                            }
                            cx.notify();
                            cx.stop_propagation();
                        }),
                    ));
            }
            Who::Known(url) => {
                let host = Host::of(&url);
                let open = Pool::tabs(cx).iter().any(|t| Host::of(&t.url) == host);
                let u = url.clone();
                panel = panel.child(row("tile-open").child("Open").on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.tile_menu = None;
                        this.switch_to_url(&u, window, cx);
                        cx.defer(|cx| crate::shell::save_open(cx));
                        cx.notify();
                        cx.stop_propagation();
                    }),
                ));
                if !host.is_local() && !open {
                    panel = panel.child(crate::shell::divider()).child(row("tile-forget").child(format!("Forget {}", host.arg)).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.tile_menu = None;
                            this.forget_host(&host);
                            cx.notify();
                            cx.stop_propagation();
                        }),
                    ));
                }
            }
        }
        // a press off it puts it away
        let off = cx.listener(|this: &mut Acme, _: &gpui::MouseDownEvent, _, cx| {
            this.tile_menu = None;
            cx.notify();
            cx.stop_propagation();
        });
        let off2 = cx.listener(|this: &mut Acme, _: &gpui::MouseDownEvent, _, cx| {
            this.tile_menu = None;
            cx.notify();
            cx.stop_propagation();
        });
        let panel = div().id("tile-menu-off").absolute().top(px(0.)).left(px(0.)).size_full().on_mouse_down(MouseButton::Left, off).on_mouse_down(MouseButton::Right, off2).child(panel);
        Some(gpui::deferred(crate::shell::fade_in("tile-menu", panel)).with_priority(3).into_any_element())
    }

    /// The shown session's windows, a row each (`rows`), a hairline over
    /// those out of the tiling; then `New`, as a column's tag has it; and
    /// what runs for the session, as its tag's pills show it.
    fn window_rows(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme::theme();
        let mut list = div().flex().flex_col().pb(px(4.));
        let hairline = || div().flex_none().h(px(crate::shell::HAIRLINE)).mx(px(8.)).my(px(6.)).bg(rgb(t.border));
        let mut away = false;
        for r in rows(&self.node, self.key_window(), |w| self.webs.title(w).map(str::to_string)) {
            if r.away && !away {
                list = list.child(hairline());
                away = true;
            }
            list = list.child(self.win_row(r, cx));
        }
        // a new window, in the last column: what New in its tag does
        let hover = theme::step(t.strip, 1);
        list = list.child(
            div()
                .id("new-window")
                .flex_none()
                .h(px(ROW_H))
                .px(px(8.))
                .rounded(px(8.))
                .flex()
                .items_center()
                .gap(px(8.))
                .cursor_default()
                .text_color(rgb(t.text_dim))
                .hover(move |s| s.bg(rgb(hover)))
                .child(div().flex_none().w(px(16.)).flex().justify_center().text_size(px(16.)).child("+"))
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
        let procs = self.running_procs();
        if !procs.is_empty() {
            list = list.child(hairline());
            for p in &procs {
                list = list.child(self.proc_row(p, cx));
            }
        }
        list
    }

    /// A process's row: live as a terminal's handle is, its name, and a
    /// × that ends it. B1 goes to its output, B3 to where it was run
    /// from, as its pill's do.
    fn proc_row(&self, p: &apex_core::state::Proc, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme::theme();
        let hover = theme::step(t.strip, 1);
        let press = theme::step(t.strip, 2);
        let id = p.id;
        let d = crate::text_element::dot(&t, false, false, true, false, None);
        div()
            .id(("proc", id))
            .flex_none()
            .h(px(ROW_H))
            .px(px(8.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_default()
            .hover(move |s| s.bg(rgb(hover)))
            .child(div().flex_none().size(px(16.)).flex().items_center().justify_center().child(dot_still(&d)))
            .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).text_color(rgb(t.text_dim)).child(p.name.clone()))
            .child(
                div()
                    .id(("proc-kill", id))
                    .flex_none()
                    .size(px(18.))
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.))
                    .text_color(rgb(t.text_dim))
                    .hover(move |s| s.bg(rgb(press)).text_color(rgb(t.text)))
                    .child("×")
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.kill_proc(id, cx);
                            cx.stop_propagation();
                        }),
                    ),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.proc_output(id, cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| {
                    this.proc_origin(id, cx);
                    cx.stop_propagation();
                }),
            )
    }

    /// A window's row: its glyph in a 16 pt box and its name; under the
    /// name, only for one that waits for the user, what it waits for.
    /// The one with the keys on the raised pill, no other with any
    /// ground but the pointer's faint one; those out of the tiling
    /// fainter. B1 reveals its window and lands on it (a stashed one
    /// comes back); the pointer on it has a × that closes it, as Del in
    /// its tag would, and, resting, its card (`window_preview`).
    fn win_row(&self, r: WinRow, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme::theme();
        let dark = theme::is_dark();
        let hover = theme::step(t.strip, 1);
        let (w, stashed, chosen) = (r.w, r.stashed, r.chosen);
        let under = if chosen { chosen_row(dark) } else { t.strip };
        // one that asks for the user in the stale gold, as its pill is
        let gold = crate::text_element::mix(t.stale, t.text, 0.45);
        let glyph = match r.glyph {
            Glyph::Kind(k) => icon_element(crate::text_element::icon_index(k.icon()), 14., t.text_dim).into_any_element(),
            Glyph::Dot(d) => dot_still(&d).into_any_element(),
            Glyph::Status(i) => icon_element(i, 14., gold).into_any_element(),
        };
        // the pointer on it: an × that closes it (a dirty one warned of once)
        let close = (self.win_hover == Some(w)).then(|| {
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
                .child("×")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.win_hover = None;
                        this.execute(apex_core::ExecCtx::Window(w), "Del", cx);
                        cx.stop_propagation();
                    }),
                )
        });
        let waits = r.waits.is_some();
        let name = div().truncate().text_size(px(13.)).line_height(px(16.)).font_weight(crate::fonts::weight(if chosen { FontWeight::MEDIUM } else { FontWeight::NORMAL })).text_color(rgb(if r.away { t.text_dim } else { t.text })).child(r.name);
        let second = r.waits.map(|s| div().truncate().text_size(px(11.)).line_height(px(13.)).text_color(rgb(gold)).child(s));
        // where the row is drawn: its card stands beside it
        let at = self.win_rows.clone();
        let mut row = div()
            .id(("win", w.0))
            .relative()
            .flex_none()
            .min_h(px(ROW_H))
            .when(waits, |d| d.py(px(4.)))
            .when(r.column, |d| d.mt(px(COLUMN_GAP)))
            .px(px(8.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_default()
            .child(gpui::canvas(move |b, _, _| { at.borrow_mut().insert(w, b); }, |_, _, _, _| {}).absolute().top(px(0.)).left(px(0.)).size_full())
            .child(div().flex_none().size(px(16.)).flex().items_center().justify_center().child(glyph))
            .child(div().flex_1().min_w_0().flex().flex_col().child(name).children(second))
            .children(close);
        row = if chosen { row.bg(rgb(chosen_row(dark))).shadow(raised(dark)) } else { row.hover(move |s| s.bg(rgb(hover))) };
        row.on_hover(cx.listener(move |this, over: &bool, _, cx| {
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
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                this.win_hover = None;
                if stashed {
                    this.unstash(w, cx);
                } else {
                    this.reveal_window(w, cx);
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
            let k = std::rc::Rc::new(card_sketch(&self.node, w, self.webs.title(w)));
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
        div().flex_none().h(px(FOOT_H)).px(px(PAD - 2.)).flex().items_center().child(div().flex_1()).child(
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
                .child(crate::titlebar::chevron_glyph(crate::text_element::rgb(t.text_dim)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.tile_menu = None;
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
    // a lens says what it is over, which its place's directory says less
    if let Some(o) = over(node, w) {
        summary.place = Some(crate::card::one_line(&o, crate::card::PLACE));
    }
    // its bar, its lines, its note, and the room round them
    let said = summary.lines.len().min(crate::card::LINES) + usize::from(summary.note.is_some());
    let h = 14. + if said > 0 { 6. + said as f32 * 13. + 4. } else { 40. };
    let tile = crate::sketch::Tile { window: w, x: 0., y: 0., w: 1., h: 1., tag: 0., kind: crate::card::kind(node, w), summary, dot: crate::strips::dot_in(node, w, None), focused: false };
    crate::sketch::Sketch { aspect: CARD_W / h, tiles: vec![tile], stashed: 0 }
}

/// A tile's mark, in its corner: a dot for work going on, the icon of a
/// status that waits (the gold of one that asks) or pjw's face for a
/// notification with none -- told apart by their shapes. `under` is the
/// tile's ground, ringing it apart.
fn mark_element(m: Mark, under: u32) -> gpui::AnyElement {
    let t = theme::theme();
    let corner = |side: f32| div().absolute().top(px(-2.)).right(px(-2.)).size(px(side)).rounded_full().bg(rgb(under)).flex().items_center().justify_center();
    match m {
        Mark::Working => corner(9.).child(div().size(px(6.)).rounded_full().bg(rgb(t.accent))).into_any_element(),
        Mark::Waits(Some(i)) => corner(14.).child(icon_element(i, 11., crate::text_element::mix(t.stale, t.text, 0.45))).into_any_element(),
        Mark::Waits(None) => corner(14.).child(pjw(11., t.text)).into_any_element(),
        Mark::None => div().into_any_element(),
    }
}

/// What a lens is over, said on its row's card where its directory would
/// be: "over terminal", "over notes.md over terminal" -- the windows
/// under it in its place, the nearest first. None for a window that is
/// no lens.
pub(crate) fn over(node: &Node, w: WindowId) -> Option<String> {
    let chain = node.state.layout.chain(w);
    if chain.first() != Some(&w) || chain.len() < 2 {
        return None;
    }
    let name = |x: &WindowId| match node.state.window(*x).map(|win| win.body) {
        Ok(apex_core::Body::Term(_)) => "terminal".to_string(),
        _ => names(node, *x).0,
    };
    Some(chain[1..].iter().map(|x| format!("over {}", name(x))).collect::<Vec<_>>().join(" "))
}

/// Does a status in this state ask for the user: done, blocked, failed?
pub(crate) fn asks(state: apex_core::status::State) -> bool {
    use apex_core::status::State;
    matches!(state, State::Done | State::Blocked | State::Error)
}

/// A session's windows that have a status with something to say: laid out, column by column,
/// then stashed, the latest put away first.
pub(crate) fn status_windows(node: &Node) -> Vec<WindowId> {
    let l = &node.state.layout;
    let laid = l.cols.iter().flat_map(|c| c.wins.iter().map(|s| s.window));
    let stashed = l.stash.iter().rev().map(|s| s.slot.window);
    laid.chain(stashed).filter(|w| node.window_status(*w).is_some_and(|s| s.text().is_some())).collect()
}

/// What waits in a session, in a line: the most pressing status of its
/// windows (`status_windows`) -- its state's icon, the window's name and
/// what it says, and whether it asks for the user, as that window's row
/// would have it.
pub(crate) fn waiting(node: &Node) -> Option<(Option<usize>, String, bool)> {
    let (w, s) = status_windows(node).into_iter().filter_map(|w| Some((w, node.window_status(w)?))).rev().max_by_key(|(_, s)| s.state.rank())?;
    let text = shortened(&format!("{} — {}", names(node, w).0, s.text()?), 120);
    Some((crate::text_element::status_icon(s.state, s.kind), text.replace(['\n', '\r', '\t'], " "), asks(s.state) && node.window_notified(w)))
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
    use apex_core::WinKind;
    let path = node.window_path(w);
    let kind = node.window_kind(w);
    let cwd = &node.state.meta.cwd;
    let label = node.window_label(w).or_else(|| match kind {
        WinKind::Errors => Some("Errors".into()),
        WinKind::Page if node.is_buffer_page(w) => Some(format!("{} preview", split_name(&path).0)),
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

/// Icon `i` of `VERB_ICONS`, `side` across, in `ink`.
pub(crate) fn icon_element(i: usize, side: f32, ink: u32) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| {},
        move |b, _, window, cx| {
            let name: gpui::SharedString = format!("apex-verb-{i}.svg").into();
            let _ = window.paint_svg(b, name, Some(crate::text_element::verb_svg(i)), gpui::TransformationMatrix::unit(), rgb(ink).into(), cx);
        },
    )
    .flex_none()
    .size(px(side))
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
    if let Some(c) = d.core {
        el = el.flex().items_center().justify_center().child(div().size(px(3.5)).rounded_full().bg(rgb(c)));
    }
    div().flex_none().relative().size(px(9.)).children(note).child(el).children(spin)
}

/// The sidebar button's badge, over its glyph's corner: another
/// session's latest notification -- its status's icon, in the gold of a
/// status that asks for the user, or, the notification saying no more,
/// a blue dot. `under` is the button's ground, ringing it apart.
pub fn sidebar_badge(badge: Option<Option<usize>>, under: u32) -> Option<gpui::AnyElement> {
    let t = theme::theme();
    let el = match badge? {
        Some(i) => div()
            .absolute()
            .top(px(-1.))
            .right(px(-2.))
            .size(px(13.))
            .rounded_full()
            .bg(rgb(under))
            .flex()
            .items_center()
            .justify_center()
            .child(icon_element(i, 10., crate::text_element::mix(t.stale, t.text, 0.5)))
            .into_any_element(),
        None => div().absolute().top(px(2.)).right(px(2.)).size(px(8.)).rounded_full().bg(rgb(t.accent)).border(px(1.5)).border_color(rgb(under)).into_any_element(),
    };
    Some(el)
}

/// The sidebar button's glyph: a window with a panel down its left.
pub fn sidebar_glyph(ink: u32) -> impl IntoElement {
    div()
        .w(px(15.))
        .h(px(12.))
        .rounded(px(3.))
        .border(px(1.25))
        .border_color(rgb(ink))
        .flex()
        .child(div().w(px(4.5)).h_full().border_r(px(1.25)).border_color(rgb(ink)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_core::state::{Term, WindowStatus};
    use apex_core::status::State;
    use apex_core::{AttachmentKind, Cell, ColumnId, Log, Rect, Shard, TermId, WinKind, SERVER};
    use apex_server::providers::SessionUrl;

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

    #[test]
    fn the_tiles_are_grouped_by_host_this_macs_first() {
        let (dev, lab) = (remote("dev"), remote("lab"));
        // the tabs in the order the app has them: hosts mixed
        let tabs = vec![tab(1, dev.url("api")), tab(2, SessionUrl::local("main")), tab(3, lab.url("gpu")), tab(4, SessionUrl::local("notes"))];
        // the hosts as known: dev before this Mac, dev with a session not
        // open here and not answering; lab known only by its tab
        let hosts = vec![(dev.clone(), vec![dev.url("api"), dev.url("web")], true), (Host::local(), vec![SessionUrl::local("main"), SessionUrl::local("old")], false)];
        let ts = tiles(&hosts, &tabs);
        let said: Vec<(&str, Option<usize>, bool)> = ts.iter().map(|t| (t.name.as_str(), t.remote, matches!(t.who, Who::Tab(_)))).collect();
        assert_eq!(said, vec![("main", None, true), ("notes", None, true), ("old", None, false), ("api", Some(0), true), ("web", Some(0), false), ("gpu", Some(1), true)]);
        // a host that did not answer says so on each of its tiles, and a
        // remote tile names its host
        assert_eq!(ts.iter().map(|t| t.down).collect::<Vec<_>>(), [false, false, false, true, true, false]);
        assert_eq!((ts[0].host.clone(), ts[3].host.clone()), (None, Some(dev)));
        assert_eq!(ts[3].who, Who::Tab(TabId(1)));
    }

    #[test]
    fn a_hosts_run_of_tiles_is_underlined_and_a_run_broken_by_a_rows_end_on_each_row() {
        // three of this Mac's, four of one host's, two of another's, in
        // rows of five: the first host's run is split at the row's end
        let remotes = [None, None, None, Some(0), Some(0), Some(0), Some(0), Some(1), Some(1)];
        assert_eq!(runs(&remotes, 5), vec![Run { row: 0, from: 3, to: 5, remote: 0 }, Run { row: 1, from: 0, to: 2, remote: 0 }, Run { row: 1, from: 2, to: 4, remote: 1 }]);
        // none for this Mac's, and with no remote hosts none at all, and
        // no room left for any
        assert_eq!(runs(&[None, None, None], 5), vec![]);
        assert_eq!(tiles_height(4, 5, false), TILE);
        assert_eq!(tiles_height(6, 5, false), 2. * TILE + TILE_GAP);
        assert_eq!(tiles_height(6, 5, true), 2. * TILE + TILE_GAP + 2. * UNDERLINE_ROOM);
        // five across, in the card
        assert!(PER_ROW as f32 * TILE + (PER_ROW as f32 - 1.) * TILE_GAP <= crate::shell::SIDEBAR_W - 2. * INSET - 2. - 2. * PAD);
    }

    #[test]
    fn a_host_has_its_own_colour_from_its_name_and_no_two_share_one_while_there_are_enough() {
        let names: Vec<String> = ["dev", "lab", "attic"].map(String::from).to_vec();
        let c = host_colors(&names);
        let mut each = c.clone();
        each.sort();
        assert_eq!(each, [0, 1, 2], "{c:?}");
        // the same wherever it is seen first
        assert_eq!(host_colors(&names[..1])[0], c[0]);
        // a fourth shares one
        assert!(host_colors(&["a", "b", "c", "d"].map(String::from))[3] < 3);
        // a line stands off every palette's sidebar, by day and by
        // night, as a mark must
        for (ground, dark) in [(0xE8EFF1, false), (0x273032, true), (0xEAFFFF, false), (0xF3EFE6, false), (0x282420, true), (0xFAFAFA, false), (0x1F1F1F, true)] {
            for i in 0..3 {
                let line = host_line(i, dark, ground);
                assert!(crate::contrast::ratio(line, ground) >= 3., "{i} on {ground:06x}: {line:06x}");
            }
        }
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
        node.state.terms.insert(t, Term { cols: 20, rows: 4, grid: vec![vec![blank; 20]; 4], links: Vec::new(), cursor: (0, 0), cursor_visible: true, exit: None, top: 0, total: 4, working: false, progress: None, marks: Vec::new(), alt: false, status: Vec::new(), resume: None });
        node.open_term_window(log, col, dir, Some(label.into()), t).unwrap()
    }

    fn status(state: State, msg: &str) -> WindowStatus {
        WindowStatus { state, kind: None, progress: None, msg: Some(msg.to_string()).filter(|m| !m.is_empty()), by: SERVER, since: 0 }
    }

    #[test]
    fn a_tiles_mark_says_that_its_session_works_or_waits() {
        let (mut log, mut node, col) = session();
        let a = term(&mut log, &mut node, col, "/tmp/proj/", "zsh");
        let b = node.new_window(&mut log, col, "/tmp/proj/b.rs", "").unwrap();
        assert_eq!(tile_mark(&node), Mark::None);
        // working: a dot
        node.set_window_status(&mut log, a, Some(status(State::Working, "Running make"))).unwrap();
        assert_eq!(tile_mark(&node), Mark::Working);
        // one blocked, looked at or not: its status's icon, before the
        // one that works -- and a stashed window waits as any does
        node.set_window_status(&mut log, b, Some(status(State::Blocked, "Wants to run make"))).unwrap();
        node.stash_window(&mut log, b).unwrap();
        let hand = crate::text_element::status_icon(State::Blocked, None);
        assert!(hand.is_some());
        assert_eq!(tile_mark(&node), Mark::Waits(hand));
        // one failed beside it: the more pressing of the two, the one
        // blocked; that one answered, the triangle of the one failed
        node.set_window_status(&mut log, a, Some(status(State::Error, "make failed"))).unwrap();
        assert_eq!(tile_mark(&node), Mark::Waits(hand));
        node.set_window_status(&mut log, b, None).unwrap();
        assert_eq!(tile_mark(&node), Mark::Waits(crate::text_element::status_icon(State::Error, None)));
    }

    #[test]
    fn the_rows_are_every_window_in_the_tilings_order_then_those_out_of_it() {
        let (mut log, mut node, col) = session();
        let a = node.new_window(&mut log, col, "/tmp/proj/a.rs", "fn a() {}\n").unwrap();
        let b = node.new_window(&mut log, col, "/tmp/proj/b.rs", "").unwrap();
        let col2 = node.new_column(&mut log, None).unwrap();
        let c = node.new_window(&mut log, col2, "/tmp/proj/c.rs", "").unwrap();
        let d = node.new_window(&mut log, col2, "/tmp/proj/d.rs", "").unwrap();
        let e = node.new_window(&mut log, col2, "/tmp/proj/e.rs", "").unwrap();
        // a lens on a: one row for the chain, named for its lens
        let by = node.attachment;
        let buf = node.create_buffer_as(&mut log, "/tmp/proj/+claude", "", None, WinKind::File, true).unwrap();
        let lens = node.lens_text(&mut log, a, buf, by).unwrap();
        node.set_window_label(&mut log, lens, Some("claude: fix it")).unwrap();
        // e stashed; d grown to its column, c hidden behind it
        node.stash_window(&mut log, e).unwrap();
        node.grow_window(&mut log, d, 3).unwrap();
        let rs = rows(&node, Some(a), |_| None);
        let said: Vec<(WindowId, &str, bool, bool, bool)> = rs.iter().map(|r| (r.w, r.name.as_str(), r.away, r.stashed, r.column)).collect();
        assert_eq!(said, vec![(lens, "claude: fix it", false, false, false), (b, "/tmp/proj/b.rs", false, false, false), (d, "/tmp/proj/d.rs", false, false, true), (c, "/tmp/proj/c.rs", true, false, false), (e, "/tmp/proj/e.rs", true, true, false)]);
        // the ringed window's place is the chosen row: a, under its lens
        assert_eq!(rs.iter().map(|r| r.chosen).collect::<Vec<_>>(), [true, false, false, false, false]);
        assert_eq!(rows(&node, None, |_| None).iter().filter(|r| r.chosen).count(), 0);
    }

    #[test]
    fn a_rows_glyph_is_its_kind_unless_it_has_something_to_say_and_only_one_that_waits_has_a_second_line() {
        let (mut log, mut node, col) = session();
        let file = node.new_window(&mut log, col, "/tmp/proj/a.rs", "fn a() {}\n").unwrap();
        let dir = node.new_window_as(&mut log, col, "/tmp/proj/", "a.rs\n", &apex_core::node::Spec { kind: WinKind::Dir, ..Default::default() }).unwrap();
        let shell = term(&mut log, &mut node, col, "/tmp/proj/", "zsh");
        let agent = term(&mut log, &mut node, col, "/tmp/proj/", "claude");
        let of = |node: &Node, w: WindowId| rows(node, None, |_| None).into_iter().find(|r| r.w == w).unwrap();
        // nothing to say: what kind of window it is
        assert_eq!([file, dir, shell].map(|w| of(&node, w).glyph), [Glyph::Kind(Kind::Text), Glyph::Kind(Kind::Dir), Glyph::Kind(Kind::Term)]);
        // modified: its handle's dot, filled; nothing under its name
        let b = node.state.window(file).unwrap().body_buffer().unwrap();
        node.insert_text(&mut log, b, 0, "// more\n").unwrap();
        let r = of(&node, file);
        assert!(matches!(r.glyph, Glyph::Dot(d) if d.fill.is_some() && d.spin.is_none()), "{:?}", r.glyph);
        assert_eq!(r.waits, None);
        // working: its dot with the ring round it; what it says is its
        // card's to show, not its row's
        node.set_window_status(&mut log, shell, Some(status(State::Working, "Running make"))).unwrap();
        let r = of(&node, shell);
        assert!(matches!(r.glyph, Glyph::Dot(d) if d.spin.is_some()), "{:?}", r.glyph);
        assert_eq!(r.waits, None);
        // waiting for the user: its status's icon, and what it waits for
        node.set_window_status(&mut log, agent, Some(status(State::Blocked, "Wants to run\nmake"))).unwrap();
        let r = of(&node, agent);
        assert_eq!((r.glyph, r.waits.as_deref()), (Glyph::Status(crate::text_element::status_icon(State::Blocked, None).unwrap()), Some("Wants to run make")));
        // failed: the triangle
        node.set_window_status(&mut log, agent, Some(status(State::Error, "exit 2"))).unwrap();
        assert_eq!(of(&node, agent).glyph, Glyph::Status(crate::text_element::status_icon(State::Error, None).unwrap()));
    }

    #[test]
    fn a_row_names_a_page_by_its_title_a_file_by_its_path_and_a_shell_with_its_folder() {
        let (mut log, mut node, col) = session();
        let web = node.open_web_window(&mut log, col, "https://example.com/docs").unwrap();
        let file = node.new_window(&mut log, col, "/tmp/proj/crates/apex-client/src/sidebar.rs", "").unwrap();
        let shell = term(&mut log, &mut node, col, "/tmp/proj/", "zsh");
        let rs = rows(&node, None, |w| (w == web).then(|| "Example\nDomain".to_string()));
        let name = |w: WindowId| rs.iter().find(|r| r.w == w).unwrap().name.clone();
        assert_eq!(name(web), "Example Domain");
        assert_eq!(name(file), "/tmp/⋯/src/sidebar.rs");
        assert_eq!(name(shell), "zsh · proj/");
    }

    #[test]
    fn a_path_cut_in_its_middle_keeps_its_name() {
        // whole when it fits
        assert_eq!(fit_path("src/main.rs", 26), "src/main.rs");
        // its first folder kept, the fewest after it put away
        assert_eq!(fit_path("crates/apex-client/src/sidebar.rs", 26), "crates/⋯/src/sidebar.rs");
        assert_eq!(fit_path("crates/apex-client/src/text_element.rs", 26), "crates/⋯/text_element.rs");
        assert_eq!(fit_path("/Users/me/src/apex/notes.md", 20), "/Users/⋯/notes.md");
        // a folder keeps its slash
        assert_eq!(fit_path("crates/apex-client/assets/icons/", 20), "crates/⋯/icons/");
        // the name alone when nothing else fits, never cut here
        assert_eq!(fit_path("a-very-long-folder-name/another/main.rs", 12), "main.rs");
        assert_eq!(fit_path("dir/a-file-with-a-very-long-name.rs", 12), "a-file-with-a-very-long-name.rs");
        for (p, room) in [("crates/apex-client/src/sidebar.rs", 26), ("/a/b/c/d/e/f/g.rs", 10), ("x/y/z/", 4)] {
            assert!(fit_path(p, room).ends_with(split_name(p).0.as_str()), "{p} in {room}: {}", fit_path(p, room));
        }
    }
}

impl Acme {
    /// Host `h` forgotten (a tile's menu): out of the known hosts and the
    /// recent sessions, and off the sidebar.
    fn forget_host(&mut self, h: &Host) {
        crate::shell::forget_host(h);
        self.sidebar_hosts.retain(|(x, _)| x != h);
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
