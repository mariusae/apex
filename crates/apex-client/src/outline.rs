//! A window's outline in its scrollbar: a page's headings, or the
//! outline a tool gives a text (`Buffer::outline`, a language server's
//! symbols), shown alike, a text's lines standing for a page's height.
//!
//! The scrollbar down a page's left
//! (a preview's, a diff's) is acme's, as a text's, and carries the
//! page's headings (`web::Toc`) as stops down it, dots on the track
//! where each heading is, over the bar as over the track -- the
//! heading the view is in in the accent, the others dark, bigger the
//! higher the heading. The bar is for scrolling first: the pointer in it
//! brings out only a pill by the accent's stop, naming the part being
//! read; the pointer onto the pill (it waits for one on its way there,
//! as a submenu does) opens it into the whole outline, that heading
//! under the pointer, and a heading chosen there is where the page goes.
//! Back in the bar, it is a pill again. The bar's buttons are acme's as
//! ever.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{anchored, deferred, div, point, px, rgb, AnyElement, Bounds, Context, MouseButton, Pixels, Point};

use apex_core::WindowId;

use crate::app::Acme;
use crate::web::{Toc, TocHead};

/// A row of the outline's list: a popover's.
const ROW: f32 = crate::shell::POPOVER_ROW_H;

/// The list's padding, its border's included.
const PAD: f32 = crate::shell::POPOVER_PAD + crate::shell::HAIRLINE;

/// How big a stop is across, by its heading's level: a first a little
/// wider than the bar (3), which it sits on, smaller down to a fourth.
/// Whole points, centred on the lane's axis: a circle, where a Look's
/// tick (`lane`) is a line.
const STOP: [f32; 5] = [0., 4., 3., 2., 2.];

/// How tall the pill naming the part being read is: a popover row's, a
/// target the pointer finds.
const PILL: f32 = crate::shell::POPOVER_ROW_H;

/// The outline's state in the app: which page's is out, its bar (as the
/// pointer last found it: the bars are laid out after the panel is made),
/// whether it is the whole list or the pill, the list's top, where the
/// pill or the list was drawn, and the list's scroll.
#[derive(Default)]
pub struct Outline {
    pub open: Option<WindowId>,
    /// The item whose stop is nearest the pointer in the bar: what the
    /// pill names, and what the list opens level with.
    pub near: Option<usize>,
    pub bar: Option<Bounds<Pixels>>,
    pub whole: bool,
    pub top: Pixels,
    pub panel_at: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub scroll: gpui::ScrollHandle,
    /// The list's row under the pointer: what ⌘C copies, a command's.
    pub hover: Option<usize>,
    /// Where the pointer last was in the bar, and since when it has been
    /// out of it on its way to the pill (`toward_pill`).
    pub left_bar: Option<(Point<Pixels>, Option<std::time::Instant>)>,
    /// The pill as last drawn: its entry and its width -- what `pill_now`
    /// takes for its width while it names that entry.
    pub pill_w: Rc<Cell<Option<(usize, f32)>>>,
    /// Where the pointer was at its last move, for which way it goes.
    pub last_pos: Option<Point<Pixels>>,
    /// Which side of the bar the pill and the list go, and how wide they
    /// may be there (`side`): the same side for both, so the list opens
    /// where the pill was.
    pub left: bool,
    pub room: Pixels,
    /// The window's height, as the pointer last moved in it.
    pub window_h: Pixels,
    /// B2 down on this row: let go on it, it is sent (`outline_send`);
    /// off it, or B3 with it, not.
    pub b2: Option<usize>,
    /// B1 down on this row: B2 with it copies the command and its output,
    /// as on its dot.
    pub b1: Option<usize>,
    /// The row just sent, and when: it blinks as B2's run text does, then
    /// the outline goes (`outline_settle`).
    pub sent: Option<(usize, std::time::Instant)>,
}

/// How wide the list may be: wider with a column of runs at its right.
fn widest(toc: &Toc) -> f32 {
    if toc.heads.iter().any(|h| h.detail.is_some()) { 520. } else { 320. }
}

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

/// How long the pill waits for a pointer on its way to it, out of the bar.
const ON_THE_WAY: std::time::Duration = std::time::Duration::from_millis(700);

/// Whether the pill keeps the stop it names, `held` from the pointer,
/// though another is nearer (`best` from it, `gap` from the one held):
/// until the pointer is past the middle between them by a quarter of
/// the gap.
fn keeps(held: f32, best: f32, gap: f32) -> bool {
    held - best <= gap / 4.
}

/// Whether `p` is in the triangle `a b c` (either way round).
fn in_triangle(p: Point<Pixels>, a: Point<Pixels>, b: Point<Pixels>, c: Point<Pixels>) -> bool {
    let side = |p: Point<Pixels>, q: Point<Pixels>, r: Point<Pixels>| f32::from(q.x - p.x) * f32::from(r.y - p.y) - f32::from(q.y - p.y) * f32::from(r.x - p.x);
    let (d1, d2, d3) = (side(p, a, b), side(p, b, c), side(p, c, a));
    let neg = d1 < 0. || d2 < 0. || d3 < 0.;
    let pos = d1 > 0. || d2 > 0. || d3 > 0.;
    !(neg && pos)
}

/// The stops down the bar: each heading where it is in the page
/// (`toc.at`), as big as its level says, the current one in the accent,
/// the others darker than the bar at its darkest, whatever they are
/// over; as `lane::paint_lane` has them.
pub fn stops(toc: &Toc, scroll: Option<(f64, f64, f64)>, current: Option<usize>) -> Vec<(f32, f32, u32, f32)> {
    let t = crate::theme::theme();
    (0..toc.heads.len())
        .map(|i| {
            let d = STOP[toc.heads[i].level.min(4) as usize];
            let (rgb, alpha) = if current == Some(i) { (t.accent, 1.) } else { (crate::text_element::mix(t.text_dim, t.text, 0.5), 1.) };
            (toc.at(i, scroll), d, rgb, alpha)
        })
        .collect()
}

/// How tall the panel of `n` headings is by `bar`: as its rows, no
/// taller than the bar; a list that scrolls has no height of its own it
/// would take from its rows.
fn tall(n: usize, bar: Bounds<Pixels>) -> Pixels {
    px(ROW * n as f32 + 2. * PAD).min(bar.size.height - px(16.))
}

/// Where heading `i`'s stop is down `bar`, as `lane::paint_lane` draws it.
fn stop_y(toc: &Toc, scroll: Option<(f64, f64, f64)>, bar: Bounds<Pixels>, i: usize) -> Pixels {
    bar.top() + px(crate::lane::place(f32::from(bar.size.height), toc.at(i, scroll)))
}

/// A heading's title as the outline shows it: a path by its end, which
/// says most, when it is long.
fn title(h: &TocHead) -> String {
    if h.path && h.title.chars().count() > 44 {
        format!("…{}", h.title.chars().skip(h.title.chars().count() - 43).collect::<String>())
    } else {
        h.title.clone()
    }
}

impl Acme {
    /// Window `w`'s outline: a page's headings (two or more), or the
    /// outline a tool gave its text, each item at its line; with where
    /// the view is (top, height, how much shows: a page's pixels, a
    /// text's lines) and the item it is in.
    pub fn outline_of(&self, w: WindowId) -> Option<(Toc, Option<(f64, f64, f64)>, Option<usize>)> {
        if let Some((toc, current)) = self.webs.toc(w) {
            return Some((toc.clone(), self.webs.page_scroll(w), current));
        }
        // a terminal's or a text's, as the session says it
        // (`apex_server::outline`): a terminal's commands, each at its
        // prompt's line, with when it ran and how it went; the outline a
        // tool gave a text, each item at its line
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        let entries = apex_server::outline::of(&self.node, w, now)?;
        let (heads, height, scroll): (Vec<TocHead>, f64, (f64, f64, f64)) = match self.node.state.window(w).ok()?.body {
            apex_core::Body::Term(t) => {
                let term = self.node.state.terms.get(&t)?;
                if entries.len() < 2 {
                    return None;
                }
                let heads = entries.into_iter().map(|e| TocHead { level: e.level, title: e.title, top: match e.at { apex_server::outline::At::Term(l) => l as f64, _ => 0. }, path: false, detail: e.detail, failed: e.failed, send: None }).collect();
                let height = term.total.max(1) as f64;
                (heads, height, (term.top as f64, height, term.rows as f64))
            }
            apex_core::Body::Text(b) => {
                let buf = self.node.state.buffer(b).ok()?;
                let n = buf.text.line_count().max(1);
                let heads = entries.into_iter().map(|e| TocHead { level: e.level, title: e.title, top: match e.at { apex_server::outline::At::Text(a) => buf.text.line_of(a.min(buf.text.len())) as f64, _ => 0. }, path: false, detail: e.detail, failed: e.failed, send: None }).collect();
                let scroll = match self.layouts.get(&apex_core::ViewId::Body(w)) {
                    Some(l) => (l.first_line as f64, l.total_lines.max(1) as f64, l.lines.len() as f64),
                    None => {
                        let origin = buf.views.get(&apex_core::ViewId::Body(w)).map(|v| v.origin).unwrap_or(0);
                        (buf.text.line_of(origin.min(buf.text.len())) as f64, n as f64, 1.)
                    }
                };
                (heads, n as f64, scroll)
            }
            // a page's is the client's own, positions and all (above)
            apex_core::Body::Page(_) => return None,
        };
        let toc = Toc { height, heads };
        let current = toc.current(Some(scroll));
        Some((toc, Some(scroll), current))
    }

    /// ⌘↑ ⌘↓ in window `w`: to the outline's entry before or after the
    /// line at the top -- ⌘↑ to the start of the entry the view is in when
    /// that is scrolled past -- and past the first, the top; past the
    /// last, the end (a terminal's screen, a text's end as End shows it).
    /// A terminal's commands are its prompts' lines; a text's entries a
    /// tool gave it: win's commands, scrolled to, the typing left where it
    /// is; a file's symbols, scrolled to and dot put there. Whether `w`
    /// has an outline to go by (else the keys are what they were).
    pub fn outline_jump(&mut self, w: WindowId, up: bool) -> bool {
        let Ok(body) = self.node.state.window(w).map(|x| x.body) else { return false };
        match body {
            apex_core::Body::Term(t) => {
                let Some(term) = self.node.state.terms.get(&t) else { return false };
                let (top, last) = (term.top, term.total.saturating_sub(term.rows as u64));
                let to = if up {
                    term.marks.iter().rev().map(|m| m.prompt).find(|&p| p < top).unwrap_or(0)
                } else {
                    term.marks.iter().map(|m| m.prompt).find(|&p| p > top).unwrap_or(last).min(last.max(top))
                };
                if to != top {
                    self.term_scroll(t, to as isize - top as isize);
                }
                true
            }
            apex_core::Body::Text(_) => {
                let Some(entries) = apex_server::outline::of(&self.node, w, 0) else { return false };
                let commands = self.node.window_outline(w).is_some_and(|o| o.items.iter().any(|it| it.of.is_none() && (it.started.is_some() || it.output.is_some())));
                let v = apex_core::ViewId::Body(w);
                let Some(t) = self.text_of(v) else { return false };
                let origin = self.node.view_buffer(v).ok().and_then(|b| self.node.state.buffer(b).ok()).map(|b| b.view(v).origin).unwrap_or(0).min(t.len());
                let top = t.line_of(origin);
                let ats: Vec<usize> = entries.iter().filter_map(|e| match e.at {
                    apex_server::outline::At::Text(a) => Some(a.min(t.len())),
                    _ => None,
                }).collect();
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
                        let quarters = if self.node.window_live(w) { 3 } else { 1 };
                        self.show_at.insert(v, (t.len(), quarters));
                    }
                }
                self.after();
                true
            }
            apex_core::Body::Page(_) => false,
        }
    }

    /// Window `w` at its outline's item `i`: a page scrolled to the
    /// heading; a text with the item's line at its top, dot there.
    pub fn outline_go(&mut self, w: WindowId, i: usize) {
        if self.webs.toc(w).is_some() {
            self.webs.toc_go(w, i);
            return;
        }
        // a terminal: its view to the command's prompt
        if let Some(apex_core::Body::Term(t)) = self.node.state.window(w).ok().map(|x| x.body) {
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
        let v = apex_core::ViewId::Body(w);
        let Some(start) = self.text_of(v).map(|t| t.line_start(t.line_of(at.min(t.len())))) else { return };
        let _ = self.node.set_origin(&mut self.log, v, start);
        let _ = self.node.select(&mut self.log, v, at, at);
        self.after();
    }

    /// Whether entry `i` of window `w`'s outline has something B2 sends:
    /// a command (a terminal's, win's, a lens's line for one), or an
    /// agent's turn (what was asked).
    pub fn outline_sendable(&self, w: WindowId, i: usize) -> bool {
        if let Some((toc, _)) = self.webs.toc(w) {
            return toc.heads.get(i).is_some_and(|h| h.send.is_some());
        }
        self.outline_asked(w, i).is_some() || apex_server::outline::run_of(&self.node, w, i).is_some_and(|r| !r.cmd.trim().is_empty())
    }

    /// What was asked at entry `i` of window `w`'s outline, when `w` is a
    /// document and the entry is in a prompt of it (a conversation's
    /// turn): the prompt's text, as the user wrote it (`asked_at`).
    fn outline_asked(&self, w: WindowId, i: usize) -> Option<String> {
        if !self.node.window_doc(w) {
            return None;
        }
        let entry = apex_server::outline::of(&self.node, w, 0)?.get(i)?.at;
        let apex_server::outline::At::Text(at) = entry else { return None };
        let text = self.text_of(apex_core::ViewId::Body(w))?.to_string();
        asked_at(&text, at)
    }

    /// B2 on entry `i` of window `w`'s outline, let go: Send, as B2 means
    /// everywhere -- a command run again, typed to its shell (`run_again`:
    /// a terminal's typed, win's sent as its Send does); an agent's turn,
    /// what was asked, sent to the agent again (`Send TEXT` in its lens,
    /// the strip's draft left). Then the window at its end, where it goes
    /// on, and the row blinking before the outline goes.
    pub fn outline_send(&mut self, w: WindowId, i: usize, cx: &mut Context<Self>) {
        let send = self.webs.toc(w).and_then(|(toc, _)| toc.heads.get(i)).and_then(|h| h.send.clone()).or_else(|| self.outline_asked(w, i));
        match send {
            // (the lens scrolls its page to the end itself)
            Some(text) => self.execute(apex_core::ExecCtx::Window(w), &format!("Send {text}"), cx),
            None => {
                self.run_again(w, i, cx);
                // a lens's line: the window under it is where it runs
                let at = self.run_home(w, i).map_or(w, |(base, _)| base);
                self.outline_to_end(at);
            }
        }
        self.outline.sent = Some((i, std::time::Instant::now()));
        cx.notify();
    }

    /// A button down on entry `i`'s row in window `w`'s outline. B1 goes
    /// there (and, held, B2 with it copies a command and its output, as
    /// on its dot); B3 goes there too, as the lens has it -- or, with B2
    /// down, takes B2 back, as acme's B2 B3 does; B2 is Send, as
    /// everywhere: down here, sent when let go here (`outline_row_up`).
    fn outline_row_down(&mut self, w: WindowId, i: usize, b: MouseButton, cx: &mut Context<Self>) {
        cx.stop_propagation();
        match b {
            MouseButton::Left => {
                self.outline_go(w, i);
                self.outline.b1 = Some(i);
            }
            MouseButton::Right => {
                if self.outline.b2.take().is_none() {
                    self.outline_go(w, i);
                }
            }
            MouseButton::Middle => {
                if self.outline.b1 == Some(i) && apex_server::outline::run_of(&self.node, w, i).is_some() {
                    self.run_act(w, i, crate::runs::RunAct::Copy, cx);
                } else if self.outline.sent.is_none() && self.outline_sendable(w, i) {
                    self.outline.b2 = Some(i);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    /// A button let go on entry `i`'s row: B2 down on it, sent.
    fn outline_row_up(&mut self, w: WindowId, i: usize, cx: &mut Context<Self>) {
        if self.outline.b2 == Some(i) {
            cx.stop_propagation();
            self.outline.b2 = None;
            self.outline_send(w, i, cx);
        }
        cx.notify();
    }

    /// Window `w` at its end, as End shows it: a terminal's screen, a
    /// text's end with room under it for what comes.
    fn outline_to_end(&mut self, w: WindowId) {
        let Ok(body) = self.node.state.window(w).map(|x| x.body) else { return };
        match body {
            apex_core::Body::Term(t) => {
                let Some(term) = self.node.state.terms.get(&t) else { return };
                let (top, last) = (term.top, term.total.saturating_sub(term.rows as u64));
                if last > top {
                    self.term_scroll(t, (last - top) as isize);
                }
            }
            apex_core::Body::Text(_) => {
                let v = apex_core::ViewId::Body(w);
                if let Some(n) = self.text_of(v).map(|t| t.len()) {
                    let quarters = if self.node.window_live(w) { 3 } else { 1 };
                    self.show_at.insert(v, (n, quarters));
                }
                self.after();
            }
            apex_core::Body::Page(_) => {}
        }
    }

    /// Each frame: a row sent, once its blink is over, takes the outline
    /// with it; drawn again until then.
    pub fn outline_settle(&mut self, window: &mut gpui::Window) {
        let Some((_, at)) = self.outline.sent else { return };
        if crate::app::ran_fade(at.elapsed()).is_some() {
            window.request_animation_frame();
            return;
        }
        self.outline.sent = None;
        (self.outline.open, self.outline.whole, self.outline.near, self.outline.hover, self.outline.b2, self.outline.b1) = (None, false, None, None, None, None);
        self.outline.panel_at.set(None);
        self.outline.left_bar = None;
    }

    /// The scrollbar a pointer at `pos` is in, of a window with an
    /// outline: a page's, or a text body's.
    fn outline_bar_at(&self, pos: Point<Pixels>) -> Option<(WindowId, Bounds<Pixels>)> {
        if let Some((w, b)) = self.web_bars.iter().find(|(w, b)| b.contains(&pos) && self.webs.toc(**w).is_some()) {
            return Some((*w, *b));
        }
        if let Some(found) = self.layouts.iter().find_map(|(v, l)| match (v, l.scrollbar) {
            (apex_core::ViewId::Body(w), Some(bar)) if bar.contains(&pos) && (self.node.window_outline(*w).is_some_and(|o| !o.items.is_empty()) || (self.node.window_doc(*w) && apex_server::outline::of(&self.node, *w, 0).is_some())) => Some((*w, Bounds::new(bar.origin, gpui::size(bar.size.width, l.bounds.size.height)))),
            _ => None,
        }) {
            return Some(found);
        }
        // a terminal's
        self.term_layouts.iter().find_map(|(w, l)| (l.scrollbar.contains(&pos) && self.outline_of(*w).is_some()).then(|| (*w, Bounds::new(l.scrollbar.origin, gpui::size(l.scrollbar.size.width, l.bounds.size.height)))))
    }

    /// The pointer moved: the outline's pill out while it is in a page's
    /// bar (one with an outline); onto the pill, the whole outline from
    /// it, staying while the pointer is on it; back in the bar, the pill
    /// again. Whether anything changed.
    ///
    /// The pill is beside its stop, not the pointer, so the way there
    /// leaves the bar: while the pointer heads for it (in the triangle
    /// from where it left to the pill's near edge, as a submenu waits),
    /// for a moment, the pill stays as it was. The whole outline opens
    /// with the pill's entry under the pointer (`place_outline`).
    pub fn outline_hover(&mut self, pos: Point<Pixels>, window: gpui::Size<Pixels>) -> bool {
        self.outline.window_h = window.height;
        let in_bar = self.outline_bar_at(pos);
        // on the list as drawn; on the pill where it is now, not where it
        // was drawn last, which a quick pointer outruns
        let on_it = if self.outline.whole { self.outline.panel_at.get() } else { self.pill_now() }.is_some_and(|b| b.dilate(px(4.)).contains(&pos));
        let was = (self.outline.open, self.outline.whole, self.outline.near);
        if in_bar.is_some() {
            self.outline.left_bar = Some((pos, None));
        }
        match in_bar {
            Some((w, bar)) => {
                self.outline.bar = Some(bar);
                if let Some((toc, _, _)) = self.outline_of(w) {
                    (self.outline.left, self.outline.room) = side(bar, window.width, widest(&toc));
                }
                let same = self.outline.open == Some(w) && !self.outline.whole;
                (self.outline.open, self.outline.whole) = (Some(w), false);
                // the item under the pointer, not the one being read -- held
                // while the pointer goes sideways (on its way to the pill)
                // and until it is clearly nearer another stop, so stops close
                // together do not pass the pill from one to the next
                let sideways = self.outline.last_pos.is_some_and(|l| (pos.x - l.x).abs() > (pos.y - l.y).abs() * 2.);
                let held = self.outline.near.filter(|_| same);
                self.outline.near = match (held, sideways) {
                    (Some(i), true) => Some(i),
                    _ => self.outline_of(w).and_then(|(toc, scroll, _)| {
                        let d = |i: usize| (stop_y(&toc, scroll, bar, i) - pos.y).abs();
                        let best = (0..toc.heads.len()).min_by(|&a, &b| d(a).partial_cmp(&d(b)).unwrap_or(std::cmp::Ordering::Equal))?;
                        Some(match held {
                            Some(i) if i < toc.heads.len() && i != best => {
                                let gap = (stop_y(&toc, scroll, bar, i) - stop_y(&toc, scroll, bar, best)).abs();
                                if keeps(f32::from(d(i)), f32::from(d(best)), f32::from(gap)) { i } else { best }
                            }
                            _ => best,
                        })
                    }),
                };
            }
            None if on_it && self.outline.open.is_some() => {
                if !self.outline.whole {
                    self.outline.whole = true;
                    self.place_outline(pos.y);
                }
            }
            None if self.toward_pill(pos) => {}
            None => (self.outline.open, self.outline.whole) = (None, false),
        }
        self.outline.last_pos = Some(pos);
        if self.outline.open.is_none() {
            self.outline.left_bar = None;
        }
        if self.outline.open.is_none() {
            self.outline.panel_at.set(None);
            self.outline.near = None;
            self.outline.hover = None;
        }
        was != (self.outline.open, self.outline.whole, self.outline.near)
    }

    /// The pointer out of the bar with the pill out: whether it is on its
    /// way to the pill -- in the triangle from where it left the bar to
    /// the pill's near edge, not long since it left.
    fn toward_pill(&mut self, pos: Point<Pixels>) -> bool {
        if self.outline.whole || self.outline.open.is_none() {
            return false;
        }
        let (Some(pill), Some((from, mut since))) = (self.pill_now(), self.outline.left_bar) else { return false };
        let since = *since.get_or_insert_with(std::time::Instant::now);
        self.outline.left_bar = Some((from, Some(since)));
        if since.elapsed() > ON_THE_WAY {
            return false;
        }
        // a little behind where it left, so a pointer going straight
        // across is well inside; to the pill's corners on its near side,
        // a little past them -- its left, or its right when it is out to
        // the bar's left
        let (behind, near) = if self.outline.left { (px(6.), pill.right() - px(8.)) } else { (px(-6.), pill.left() + px(8.)) };
        let a = point(from.x + behind, from.y);
        let (b, c) = (point(near, pill.top() - px(6.)), point(near, pill.bottom() + px(6.)));
        in_triangle(pos, a, b, c)
    }

    /// Where the pill is now, for the entry it names now: placed as
    /// `outline_pill` places it, as wide as it was last drawn naming that
    /// entry, else as its title makes it -- not where the last frame drew
    /// it, which a pointer quicker than a frame (or than the first frame
    /// of a pill) would miss.
    fn pill_now(&self) -> Option<Bounds<Pixels>> {
        if self.outline.whole {
            return None;
        }
        let (w, bar) = (self.outline.open?, self.outline.bar?);
        let (toc, scroll, current) = self.outline_of(w)?;
        let i = self.outline.near.or(current).unwrap_or(0);
        let head = toc.heads.get(i)?;
        let y = stop_y(&toc, scroll, bar, i);
        let top = (y - px(PILL / 2.)).min(bar.bottom() - px(PILL)).max(bar.top());
        let width = match self.outline.pill_w.get() {
            Some((j, wd)) if j == i => wd,
            // padding, the mark, the gaps and the chevron, and the title
            // at about seven points a character
            _ => (44. + 7.2 * title(head).chars().count() as f32).min(320.).min(f32::from(self.outline.room)),
        };
        let x = if self.outline.left { bar.left() - px(2. + width) } else { bar.right() + px(2.) };
        Some(Bounds::new(point(x, top), gpui::size(px(width), px(PILL))))
    }

    /// The whole outline opened from the pill: the pill's entry under the
    /// pointer, at `y` -- the panel moved for it, within the window, and
    /// where it can go no further, the list scrolled for it.
    fn place_outline(&mut self, y: Pixels) {
        let window_h = self.outline.window_h;
        let (Some(w), Some(bar)) = (self.outline.open, self.outline.bar) else { return };
        let Some((toc, _, current)) = self.outline_of(w) else { return };
        let toc = &toc;
        let i = self.outline.near.or(current).unwrap_or(0);
        let (n, tall) = (toc.heads.len(), tall(toc.heads.len(), bar));
        let row = px(PAD + ROW * (i as f32 + 0.5));
        let top = (y - row).min(window_h - px(8.) - tall).max(px(8.));
        let off = (top + row - y).max(px(0.)).min(px(ROW * n as f32 + 2. * PAD) - tall);
        self.outline.top = top;
        self.outline.scroll.set_offset(point(px(0.), -off));
    }

    /// The outline beside the bar of the page whose it is: its pill
    /// (`outline_pill`), or the whole of it, a heading a row, indented by
    /// level, the view's with a menu's chosen bar at its left; B1 on one, the page there.
    pub fn outline_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let w = self.outline.open?;
        let bar = self.outline.bar?;
        let (toc, _, current) = self.outline_of(w)?;
        if !self.outline.whole {
            return self.outline_pill(w, bar);
        }
        let t = crate::theme::theme();
        let at = self.outline.panel_at.clone();
        // a first level is a title over what is under it, bold, only
        // when there is something under it: a flat list (an agent's
        // turns, a terminal's commands) is all of a kind, none bold
        let nested = toc.heads.iter().any(|h| h.level > 1);
        let rows = toc.heads.iter().enumerate().map(|(i, h)| {
            let here = current == Some(i);
            // B2 down on it, or just sent (blinking off a moment, as B2's
            // run text does): in B2's colours
            let exec = self.outline.b2 == Some(i)
                || self.outline.sent.is_some_and(|(j, at)| j == i && crate::app::ran_fade(at.elapsed()).is_some_and(|f| f > 0.));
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
                // the heading being read: the bar a menu's chosen row
                // has at its left, B3's, as going there is
                .when(here, |d| d.child(div().absolute().left(px(3.)).top(px(crate::shell::BAR_INSET)).bottom(px(crate::shell::BAR_INSET)).w(px(2.5)).rounded(px(1.25)).bg(rgb(t.look_hl))))
                .child(div().flex_none().w(px(12. * (h.level.saturating_sub(1)) as f32)))
                .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().child(title(h)))
                // what more it says (a command's run), quieter, at the right
                .when_some(h.detail.clone(), |d, detail| d.child(div().flex_none().pl(px(10.)).text_size(px(12.)).font_weight(crate::fonts::weight(gpui::FontWeight::NORMAL)).text_color(rgb(if h.failed { t.text } else { t.panel_dim })).child(detail)))
                // a command's dot: the command's own buttons, as by its prompt
                .children(self.dot_view(w, i, cx).map(|d| d.ml(px(6.))))
                // the buttons, B2 and B3 as option- and command-click too
                .on_mouse_down(MouseButton::Left, cx.listener(move |acme, e: &gpui::MouseDownEvent, _, cx| acme.outline_row_down(w, i, crate::app::laptop_button(e), cx)))
                .on_mouse_down(MouseButton::Middle, cx.listener(move |acme, _, _, cx| acme.outline_row_down(w, i, MouseButton::Middle, cx)))
                .on_mouse_down(MouseButton::Right, cx.listener(move |acme, _, _, cx| acme.outline_row_down(w, i, MouseButton::Right, cx)))
                // B2 let go on the row it went down on: sent (option-click's
                // B2 lets go as B1)
                .on_mouse_up(MouseButton::Middle, cx.listener(move |acme, _, _, cx| acme.outline_row_up(w, i, cx)))
                .on_mouse_up(MouseButton::Left, cx.listener(move |acme, _, _, cx| acme.outline_row_up(w, i, cx)))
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
            // going to a heading is B3's: its colours under the pointer;
            // B2 down on it, or just sent, B2's
            if exec {
                return crate::shell::chosen(row, true, crate::shell::Act::Exec, crate::shell::BAR_INSET);
            }
            crate::shell::chosen_under_pointer(row, crate::shell::Act::Look, crate::shell::BAR_INSET, "toc-row")
        });
        let tall = tall(toc.heads.len(), bar);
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
            .p(px(crate::shell::POPOVER_PAD))
            .children(rows);
        let panel = crate::shell::popover()
            .relative()
            .flex()
            .flex_col()
            .min_w(px(170.).min(self.outline.room))
            .max_w(px(widest(&toc)).min(self.outline.room))
            .h(tall)
            .overflow_hidden()
            .child(self.overlay_mark_by(px(0.)))
            .child(gpui::canvas(move |b, _, _| at.set(Some(b)), |_, _, _, _| {}).absolute().top(px(0.)).left(px(0.)).size_full())
            .child(list);
        Some(deferred(self.beside(bar, self.outline.top).child(crate::shell::fade_in("toc-panel", panel))).with_priority(2).into_any_element())
    }

    /// The outline's pill: the part being read, by its stop; the pointer
    /// onto it opens the whole outline (`outline_hover`).
    fn outline_pill(&self, w: WindowId, bar: Bounds<Pixels>) -> Option<AnyElement> {
        let (toc, scroll, current) = self.outline_of(w)?;
        let i = self.outline.near.or(current).unwrap_or(0);
        let head = toc.heads.get(i)?;
        let t = crate::theme::theme();
        let at = self.outline.panel_at.clone();
        let drawn_w = self.outline.pill_w.clone();
        let y = stop_y(&toc, scroll, bar, i);
        let top = (y - px(PILL / 2.)).min(bar.bottom() - px(PILL)).max(bar.top());
        let pill = div()
            .relative()
            .flex()
            .items_center()
            .gap(px(5.))
            .h(px(PILL))
            .max_w(px(320.).min(self.outline.room))
            .px(px(10.))
            .rounded(px(PILL / 2.))
            .bg(rgb(t.tag_bg))
            .border_1()
            .border_color(rgb(t.body_border))
            .font_family(crate::fonts::ui())
            .text_size(px(13.))
            .text_color(rgb(t.text_dim))
            .whitespace_nowrap()
            .child(self.overlay_mark_by(px(0.)))
            .child(
                gpui::canvas(
                    move |b, _, _| {
                        at.set(Some(b));
                        drawn_w.set(Some((i, f32::from(b.size.width))));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top(px(0.))
                .left(px(0.))
                .size_full(),
            )
            // the accent's mark: the stop it names
            .child(div().flex_none().text_color(rgb(t.accent)).child("§"))
            .child(div().min_w_0().overflow_hidden().text_ellipsis().child(title(head)))
            .child(crate::icons::glyph(crate::icons::CHEVRON, 12.));
        Some(deferred(self.beside(bar, top).child(pill)).with_priority(2).into_any_element())
    }

    /// Where the pill or the list goes: beside `bar` at `top`, on the side
    /// chosen (`side`), its near edge against the bar.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pill_holds_its_stop_until_the_pointer_is_clearly_past_the_middle() {
        // stops 16 apart: the middle is 8 from each
        assert!(keeps(8., 8., 16.), "at the middle");
        assert!(keeps(10., 6., 16.), "2 past it, under a quarter of the gap");
        assert!(!keeps(13., 3., 16.), "5 past it, over a quarter");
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
    fn a_pointer_heading_for_the_pill_is_in_its_triangle() {
        // left the bar at (100, 200); the pill's near edge from 190 to 220,
        // as `toward_pill` widens them
        let (a, b, c) = (point(px(94.), px(200.)), point(px(118.), px(184.)), point(px(118.), px(226.)));
        // straight across, and down towards it
        assert!(in_triangle(point(px(102.), px(200.)), a, b, c));
        assert!(in_triangle(point(px(110.), px(215.)), a, b, c));
        // below it, back behind the bar, past its edge
        assert!(!in_triangle(point(px(110.), px(225.)), a, b, c));
        assert!(!in_triangle(point(px(90.), px(200.)), a, b, c));
        assert!(!in_triangle(point(px(130.), px(200.)), a, b, c));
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
