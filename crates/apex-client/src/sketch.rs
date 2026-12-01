//! A session sketched, for the sidebar's card of another session (the
//! pointer on its row) and for ctrl-tab's cards (`switcher`), the one
//! drawing for both -- and a single window so, for the card of a row the
//! pointer rests on (`sidebar`): not its text drawn small -- a screenshot in all
//! but name, too fine to read -- but what is on its screen, as Manifold's
//! space switcher draws a space: its windows where the tiling has them,
//! at their sizes, each a tile with its handle's dot -- or, its work
//! having something to show, the mark of how that stands (`activity`: a
//! dot in its tone for what wants the user, a hollow ring for what
//! works) -- what kind of window it is and its name, the one last worked
//! in ringed. In a tile with the
//! room for it, what its window has to say for itself (`card::summary`):
//! a terminal's last command and how it ended, a file's lines where it
//! is scrolled to, what an agent was last asked -- as many lines as fit
//! at a size that reads, fewer rather than smaller. From the session's
//! own replica, so it is the session as it is now.

use apex_core::{Node, WindowId};
use gpui::{div, prelude::*, px, AnyElement};

pub use crate::card::{kind, Kind};
use crate::card::{Summary, Tone};
use crate::text_element::{icon_index, rgb, Dot};
use crate::theme::Theme;

/// A window, as the sketch has it: where it is, in the session's area
/// taken as the unit square (y down), and what it shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    pub window: WindowId,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Its tag's share of its height: the whole of it for a window shrunk
    /// to its tag.
    pub tag: f32,
    pub kind: Kind,
    /// Its name, and what it says for itself in a few lines.
    pub summary: Summary,
    pub dot: Dot,
    /// How its work stands (`activity::look`): drawn in the dot's place
    /// while there is anything to show for it.
    pub look: Option<crate::activity::Look>,
    /// The window last worked in (the session's selected text's).
    pub focused: bool,
}

/// A session's screen, sketched.
#[derive(Clone, Debug, PartialEq)]
pub struct Sketch {
    /// Its area's width over its height.
    pub aspect: f32,
    pub tiles: Vec<Tile>,
    /// The windows put away in the stash.
    pub stashed: usize,
}

/// Session `node` as it is now, sketched: every window the tiling shows,
/// column by column (one hidden behind a window grown to its column, not).
pub fn sketch(node: &Node) -> Sketch {
    let l = &node.state.layout;
    let (x0, y0) = (l.r.x0 as f32, l.r.y0 as f32);
    let (aw, ah) = (((l.r.x1 - l.r.x0) as f32).max(1.), ((l.r.y1 - l.r.y0) as f32).max(1.));
    let focused = node.seltext.and_then(|v| v.window()).map(|w| l.top_of(w));
    let mut tiles = Vec::new();
    for c in &l.cols {
        for s in &c.wins {
            let w = s.window;
            if c.hides(w) {
                continue;
            }
            let (h, tag) = ((s.r.y1 - s.r.y0) as f32, (s.body.y0 - s.r.y0) as f32);
            if h <= 0. || s.r.x1 <= s.r.x0 {
                continue;
            }
            tiles.push(Tile {
                x: (s.r.x0 as f32 - x0) / aw,
                y: (s.r.y0 as f32 - y0) / ah,
                w: (s.r.x1 - s.r.x0) as f32 / aw,
                h: h / ah,
                tag: (tag / h).clamp(0., 1.),
                window: w,
                kind: kind(node, w),
                summary: crate::card::summary(node, w),
                dot: crate::strips::dot_in(node, w, None),
                look: crate::activity::look(node, w),
                focused: focused == Some(w),
            });
        }
    }
    Sketch { aspect: aw / ah, tiles, stashed: l.stash.len() }
}

/// The bar across a tile's top: its tag, as tall as a line of the
/// sketch's type.
const BAR: f32 = 14.;
/// The space between tiles, and round them.
const GAP: f32 = 2.;
/// A line of a tile's body: its type's size (the least that is read at a
/// glance) and its height; the room round the lines; and the narrowest
/// tile that has any.
const TYPE: f32 = 10.;
const LINE_H: f32 = 13.;
const PAD: f32 = 4.;
const LEAST_W: f32 = 64.;

/// How many of a summary's lines (`most` of them at most), and whether
/// its note, go in a body with room for `cap` rows: the lines first, the
/// note under them when there is a row left -- but a note that says its
/// work goes on, failed or waits on the user is kept before any line.
pub fn fitted(s: &Summary, cap: usize, most: usize) -> (usize, bool) {
    let pressing = s.note.is_some() && matches!(s.tone, Tone::Running | Tone::Failed | Tone::Attention);
    let held = s.lines.len().min(most);
    if pressing {
        return (held.min(cap.saturating_sub(1)), cap >= 1);
    }
    let lines = held.min(cap);
    (lines, s.note.is_some() && cap > lines)
}

/// The mark of a summary's tone, by its shape and not its colour alone:
/// its status's icon (the triangle of one failed, the shield, the question
/// or the lock of one that waits, the tick of one done), and the ink it
/// and the note are in -- the terminal's red for one failed (an orange
/// in every palette), the gold of a status that asks for one waiting,
/// as its pill and its sidebar row have it.
fn mark(s: &Summary, t: &Theme) -> (Option<usize>, u32) {
    use apex_core::status::State;
    let icon = |state| crate::text_element::status_icon(state, s.asks);
    match s.tone {
        Tone::Failed => (icon(State::Error), t.ansi[1]),
        Tone::Attention => (icon(State::Blocked), crate::text_element::mix(t.stale, t.text, 0.45)),
        Tone::Done => (icon(State::Done), t.text_dim),
        Tone::Running | Tone::Plain => (None, t.text_dim),
    }
}

impl Sketch {
    /// The page's own name on a page's tile, where `of` knows it: the
    /// window showing a page has its title, which the replica has not.
    pub fn titled(mut self, of: impl Fn(WindowId) -> Option<String>) -> Sketch {
        for tile in self.tiles.iter_mut().filter(|t| t.kind == Kind::Page) {
            if let Some(title) = of(tile.window) {
                tile.summary.title = crate::card::one_line(&title, crate::card::TITLE);
            }
        }
        self
    }

    /// How tall the sketch's picture is, drawn `w` wide.
    pub fn height(&self, w: f32) -> f32 {
        w / self.aspect.max(0.1)
    }

    /// "2 stashed", when any are.
    pub fn stashed_words(&self) -> String {
        if self.stashed == 1 { "1 stashed".to_string() } else { format!("{} stashed", self.stashed) }
    }

    /// The picture alone, `w` wide: the ground the columns stand on, a
    /// tile a window -- its bar its dot or how its work stands, its icon,
    /// its name and where it is; its body paper, with
    /// what the window says in it where there is room (`fitted`: `most`
    /// of its lines at most, a glance's few on a small card, all it
    /// holds on a large one), its
    /// icon large and faint where it says nothing -- the window last
    /// worked in ringed in the accent. Nothing in it moves.
    pub fn picture(&self, w: f32, t: &Theme, most: usize) -> AnyElement {
        let h = self.height(w);
        let mut map = div().relative().flex_none().w(px(w)).h(px(h)).bg(rgb(t.border)).overflow_hidden();
        if self.tiles.is_empty() {
            map = map.flex().items_center().justify_center().text_size(px(11.)).text_color(rgb(t.text_dim)).child("No windows");
        }
        let fixed = crate::fonts::mono().family;
        for tile in &self.tiles {
            let (x, y) = (tile.x * w + GAP / 2., tile.y * h + GAP / 2.);
            let (tw, th) = ((tile.w * w - GAP).max(0.), (tile.h * h - GAP).max(0.));
            if tw < 6. || th < 3. {
                continue;
            }
            let s = &tile.summary;
            let bar = BAR.min(th).max(tile.tag * th).min(th);
            let icon = icon_index(tile.kind.icon());
            let (sign, ink) = mark(s, t);
            let mut head = div().flex_none().h(px(bar)).w_full().flex().items_center().gap(px(4.)).px(px(4.)).bg(rgb(t.tag_bg)).overflow_hidden();
            if bar >= 8. {
                if tw > 24. {
                    // how its work stands, where it says: a dot in its
                    // tone when it wants the user, a hollow ring while it
                    // works (still: a sketch asks for no frames); else
                    // its handle's dot -- modified, live, clean
                    let lead = match crate::activity::mark(tile.look, crate::activity::CORNER, t.text, t) {
                        Some(m) => div().flex_none().size(px(9.)).flex().items_center().justify_center().child(m),
                        None => div().flex_none().child(crate::sidebar::dot_still(&Dot { spin: None, at: None, ..tile.dot })),
                    };
                    head = head.child(lead);
                }
                if tw > 40. {
                    // (its 12 drawing as drawn where the bar has the room,
                    // which it has unless it is squeezed)
                    head = head.child(crate::icons::element_of(icon, if bar >= 12. { 12. } else { 9. }, t.text_dim));
                }
                // (at 11, the least that is read; a bar squeezed under that goes without)
                if tw > 56. && bar >= 11. {
                    let place = s.place.clone().filter(|_| tw > 150.);
                    let name = div().truncate().text_size(px(11.)).line_height(px(bar)).text_color(rgb(t.text)).child(crate::text_element::said(s.title.clone(), 11.));
                    head = match place {
                        Some(p) => head
                            .child(name.flex_none().max_w(px(tw * 0.55)))
                            .child(div().flex_1().min_w_0().truncate().text_size(px(TYPE)).line_height(px(bar)).text_color(rgb(t.text_dim)).child(crate::text_element::said(p, TYPE))),
                        None => head.child(name.flex_1().min_w_0()),
                    };
                }
            }
            let room = th - bar;
            let cap = if tw >= LEAST_W { ((room - PAD) / LINE_H).floor().max(0.) as usize } else { 0 };
            let (lines, note) = fitted(s, cap, most);
            let mut body = div().flex_1().min_h_0().w_full().bg(rgb(t.body_bg)).overflow_hidden();
            if lines > 0 || note {
                body = body.flex().flex_col().px(px(PAD)).pt(px(PAD / 2.)).text_size(px(TYPE)).line_height(px(LINE_H)).text_color(rgb(t.text_dim));
                for l in s.shown(lines) {
                    let row = div().flex_none().h(px(LINE_H)).w_full().truncate().child(l.clone());
                    body = body.child(if s.code { row.font_family(fixed) } else { row });
                }
                if let Some(n) = s.note.clone().filter(|_| note) {
                    // how far along, after what it says
                    let n = match s.progress.filter(|_| s.tone == Tone::Running) {
                        Some(at) => format!("{n} · {at}%"),
                        None => n,
                    };
                    body = body.child(
                        div()
                            .flex_none()
                            .h(px(LINE_H))
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(3.))
                            .text_color(rgb(ink))
                            .children(sign.map(|i| crate::icons::element_of(i, 12., ink)))
                            .child(div().flex_1().min_w_0().truncate().child(n)),
                    );
                }
            } else if s.is_blank() && room > 30. && tw > 30. {
                body = body.flex().items_center().justify_center().child(crate::icons::element_of(icon, 16., theme_faint(t)));
            }
            let mut el = div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(tw))
                .h(px(th))
                .rounded(px(3.))
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(head)
                .child(body);
            if tile.focused && self.tiles.len() > 1 {
                el = el.border(px(1.5)).border_color(rgb(t.accent));
            }
            map = map.child(el);
        }
        map.into_any_element()
    }
}

/// The ink of a tile's large icon: the body's, faint.
fn theme_faint(t: &Theme) -> u32 {
    crate::theme::step(t.body_bg, 4)
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_core::{AttachmentKind, Log, Rect, WinKind};

    fn session() -> (Log, Node, apex_core::ColumnId) {
        let mut log = Log::new();
        let (a, _) = log.attach(AttachmentKind::Ui, "ui");
        let mut node = Node::new(a);
        node.catch_up(&log).unwrap();
        let col = node.init_session(&mut log).unwrap();
        node.resize_layout(&mut log, Rect::new(0, 0, 1000, 600)).unwrap();
        (log, node, col)
    }

    #[test]
    fn a_session_is_sketched_as_its_windows_where_they_are() {
        let (mut log, mut node, col) = session();
        let a = node.new_window(&mut log, col, "/tmp/a.rs", "fn main() {}\n").unwrap();
        let dir = apex_core::node::Spec { kind: WinKind::Dir, ..Default::default() };
        let b = node.new_window_as(&mut log, col, "/tmp/", "a.rs\n", &dir).unwrap();
        node.select(&mut log, apex_core::ViewId::Body(a), 0, 0).unwrap();
        let s = sketch(&node);
        assert_eq!(s.tiles.len(), 2);
        assert!((s.aspect - 1000. / 600.).abs() < 0.01);
        let (ta, tb) = (&s.tiles[0], &s.tiles[1]);
        assert_eq!((ta.summary.title.as_str(), ta.kind, ta.focused), ("a.rs", Kind::Text, true));
        assert_eq!((tb.kind, tb.focused), (Kind::Dir, false));
        // in the unit square, one over the other, the column's whole width
        for t in &s.tiles {
            assert!(t.x >= 0. && t.y >= 0. && t.x + t.w <= 1.001 && t.y + t.h <= 1.001, "{t:?}");
        }
        assert!(ta.y + ta.h <= tb.y + 0.001 || tb.y + tb.h <= ta.y + 0.001, "they overlap: {ta:?} {tb:?}");
        let _ = b;
    }

    #[test]
    fn a_tile_carries_what_its_window_says() {
        let (mut log, mut node, col) = session();
        let a = node.new_window(&mut log, col, "/tmp/proj/a.rs", "fn main() {}\n").unwrap();
        let dir = apex_core::node::Spec { kind: WinKind::Dir, ..Default::default() };
        let b = node.new_window_as(&mut log, col, "/tmp/proj/", "a.rs\nb.rs\n", &dir).unwrap();
        let web = node.open_web_window(&mut log, col, "https://example.com/docs").unwrap();
        let s = sketch(&node).titled(|w| (w == web).then(|| "Example\nDomain".to_string()));
        let of = |w| s.tiles.iter().find(|t| t.window == w).map(|t| &t.summary).unwrap();
        assert_eq!((of(a).title.as_str(), of(a).place.as_deref(), of(a).lines.clone(), of(a).code), ("a.rs", Some("/tmp/proj/"), vec!["fn main() {}".to_string()], true));
        assert_eq!((of(b).note.as_deref(), of(b).lines.len()), (Some("2 entries"), 2));
        // a page's own name, from the window showing it; only a page's
        assert_eq!((of(web).title.as_str(), of(web).place.as_deref()), ("Example Domain", Some("example.com")));
        assert_eq!(sketch(&node).titled(|_| Some("x".into())).tiles.iter().filter(|t| t.summary.title == "x").count(), 1);
        // and how its work stands, by the one rule (`activity::look`): a
        // tile at rest has none, and keeps its handle's dot
        assert!(s.tiles.iter().all(|t| t.look.is_none()));
        let st = apex_core::state::WindowStatus { state: apex_core::status::State::Working, kind: None, progress: None, msg: None, by: apex_core::SERVER, since: 0 };
        node.set_window_status(&mut log, a, Some(st)).unwrap();
        let s = sketch(&node);
        assert_eq!(s.tiles.iter().map(|t| (t.window == a, t.look)).filter(|(_, l)| l.is_some()).collect::<Vec<_>>(), [(true, Some(crate::activity::Look::Working(None)))]);
    }

    #[test]
    fn a_small_tile_shows_fewer_lines_and_keeps_what_presses() {
        let lines = vec!["one".to_string(), "two".to_string(), "three".to_string()];
        let quiet = Summary { lines: lines.clone(), note: Some("modified".into()), ..Default::default() };
        assert_eq!([0, 1, 3, 4].map(|cap| fitted(&quiet, cap, 3)), [(0, false), (1, false), (3, false), (3, true)]);
        // failed: that it did before what it ran
        let failed = Summary { lines, note: Some("failed (exit 2)".into()), tone: Tone::Failed, ..Default::default() };
        assert_eq!([0, 1, 2, 4].map(|cap| fitted(&failed, cap, 3)), [(0, false), (0, true), (1, true), (3, true)]);
        // nothing said: nothing drawn, whatever the room
        assert_eq!(fitted(&Summary::default(), 5, 3), (0, false));
    }
}
