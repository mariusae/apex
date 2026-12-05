//! A column is a strip two ways, as a window is shown two ways when it
//! has not its room. Stashed (B3 on its box) it stands at the row's
//! right, as a window stashed goes to its column's foot: drawn as the
//! edges of sheets stood on their sides, the whole of it its column's
//! box -- B1 brings it back where it stood, B2 back and maximized, a drag
//! moves it. The pointer on it brings out a slice of the column, live,
//! as wide as it would come back, beside the strip; a click there brings
//! it back. Folded (B2 on another's box, a drag, a neighbour's growth)
//! it stands where it is, among the others in their order, as a folded
//! window keeps its tag: a slim card on its side, its outline rounded,
//! the column's grip at its top where the column's tag would be (it is
//! the column's box, and says it is a column), each window's handle down
//! it where the window stands. A click on a
//! handle brings the column back and lands on that window; anywhere else
//! on it is the column's box.

use gpui::prelude::*;
use gpui::{canvas, div, px, rgb, AnyElement, Context, MouseButton, Pixels, Point};

use apex_core::state::Layout;
use apex_core::{tiling, ColumnId};

use crate::app::Acme;

impl Acme {
    /// The strip under the pointer (`p`, in the window's coordinates), its
    /// slice out at once, and put away a moment after the pointer leaves
    /// both. True when it came or went.
    pub fn strip_tick(&mut self, p: Point<Pixels>, held: bool) -> bool {
        let (x, y) = self.row_pt(p);
        let l = &self.node.state.layout;
        // stashed ones only: a folded one shows its handles
        let on_strip = (0..l.cols.len()).find(|&ci| l.shows(ci) && l.cols[ci].stashed && tiling::is_strip(l.cols[ci].r) && l.cols[ci].r.contains(x, y)).map(|ci| l.cols[ci].id);
        if let Some(open) = self.strip_open {
            let over_slice = self.strip_slice_rect(open).is_some_and(|r| r.contains(x, y));
            if on_strip == Some(open) || over_slice || held {
                self.strip_leaving = None;
                return false;
            }
            if on_strip.is_some() {
                self.strip_open = on_strip;
                self.strip_leaving = None;
                return true;
            }
            return match self.strip_leaving {
                None => {
                    self.strip_leaving = Some(std::time::Instant::now());
                    false
                }
                Some(t) if t.elapsed() >= std::time::Duration::from_millis(150) => {
                    self.strip_open = None;
                    self.strip_leaving = None;
                    true
                }
                Some(_) => false,
            };
        }
        if held || on_strip.is_none() {
            return false;
        }
        self.strip_open = on_strip;
        true
    }

    /// Where strip `c`'s slice goes, in the area's coordinates: as wide as
    /// the column would come back, beside the strip on the side with
    /// more room.
    pub fn strip_slice_rect(&self, c: ColumnId) -> Option<tiling::Rect> {
        let l = &self.node.state.layout;
        let col = l.column(c)?;
        let row = l.r.dx();
        let had = if col.restore > 0 { (col.restore as i64 * row as i64 / 1_000_000) as i32 } else { row / 3 };
        let w = had.clamp(240, (row / 2).max(240));
        let right = col.r.x0 < l.r.x0 + row / 2;
        let x0 = if right { col.r.x1 + 4 } else { col.r.x0 - 4 - w };
        Some(tiling::Rect::new(x0, col.r.y0, x0 + w, col.r.y1))
    }

    /// Strip `ci`'s drawing: the edges of sheets on their sides, the whole
    /// of it its column's box.
    pub fn strip_element(&self, ci: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = crate::theme::theme();
        let c = self.node.state.layout.cols[ci].id;
        let open = self.strip_open == Some(c);
        // how the work put away in it stands (`activity`): the most
        // pressing of its windows' looks at its head -- a dot in its tone
        // for what wants the user, a hollow ring for what works -- so it
        // is not blank while something in it goes on; and the strip
        // tinted while anything there wants the user (blocked; done or
        // failed and not yet seen; a tool's notification)
        let look = crate::activity::strongest(self.node.state.layout.cols[ci].wins.iter().map(|s| crate::activity::look(&self.node, s.window)));
        let notified = look.is_some_and(|l| l.wants()) || self.node.state.layout.cols[ci].wins.iter().any(|s| self.window_notified(s.window));
        let edge = if notified { crate::text_element::mix(t.tag_bg, t.accent, 0.12) } else if open { crate::theme::step(t.tag_bg, 1) } else { t.tag_bg };
        let line = t.body_border;
        let sheets = canvas(
            |_, _, _| {},
            move |b, _, window, _| {
                // three edges, the nearest widest, the others behind it
                for i in (0..3).rev() {
                    let inset = px(1. + 2. * i as f32);
                    let r = gpui::Bounds::new(gpui::point(b.left() + inset, b.top() + px(2. + 3. * i as f32)), gpui::size(b.size.width - inset * 2., b.size.height - px(4. + 6. * i as f32)));
                    window.paint_quad(gpui::quad(r, px(4.), gpui::rgb(edge), px(1.), gpui::rgb(line), gpui::BorderStyle::Solid));
                }
            },
        )
        .size_full();
        let press = |b: MouseButton| cx.listener(move |this: &mut Acme, e: &gpui::MouseDownEvent, _, cx| this.press_col_box(c, b, e.position, e.modifiers.shift, cx));
        div()
            .id(("strip", ci))
            .size_full()
            .relative()
            .cursor(gpui::CursorStyle::OpenHand)
            .child(sheets)
            .children(crate::activity::mark(look, crate::activity::CORNER, t.text, &t).map(|m| div().absolute().top(px(9.)).left_0().right_0().flex().justify_center().child(m)))
            .on_mouse_down(MouseButton::Left, press(MouseButton::Left))
            .on_mouse_down(MouseButton::Middle, press(MouseButton::Middle))
            .on_mouse_down(MouseButton::Right, press(MouseButton::Right))
            .into_any_element()
    }

    /// What is hidden behind a window grown to its column (`under`: its
    /// edges under the window's foot), or behind a column grown to the
    /// row (at its right): the edges of the sheets under the top one of
    /// a pile -- one for one hidden, two for two, three for more -- each
    /// in from the one over it and fainter. It fills the room the
    /// tiling keeps for it (`tiling::BEHIND`); a click anywhere on it
    /// gives back what is hidden, as B1 on the grown one's box does.
    pub fn behind_element(&self, what: Behind, hidden: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = crate::theme::theme();
        let ground = crate::text_element::ground(&t);
        let under = matches!(what, Behind::Window(_));
        let mut el = div().id(match what {
            Behind::Window(w) => ("behind-window", w.0),
            Behind::Column(c) => ("behind-column", c.0),
        });
        el = el.size_full().relative().cursor(gpui::CursorStyle::PointingHand);
        for k in 0..hidden.min(SHEETS) {
            // (each a step nearer the ground it lies on)
            let ink = crate::text_element::mix(t.body_bg, ground, 0.3 * (k + 1) as f32);
            let (step, inset) = (px(k as f32 * SHEET), px((k + 1) as f32 * SHEET_IN));
            let sheet = div().absolute().bg(rgb(ink));
            el = el.child(if under { sheet.top(step).left(inset).right(inset).h(px(SHEET)).rounded_b(px(SHEET)) } else { sheet.left(step).top(inset).bottom(inset).w(px(SHEET)).rounded_r(px(SHEET)) });
        }
        let me = cx.entity();
        [MouseButton::Left, MouseButton::Right]
            .into_iter()
            .fold(el, |d, b| {
                let me = me.clone();
                d.on_mouse_down(b, move |ev, _, cx| {
                    me.update(cx, |this, cx| match what {
                        Behind::Window(w) => {
                            let _ = this.node.grow_window(&mut this.log, w, 1);
                            this.after();
                            cx.notify();
                        }
                        Behind::Column(c) => this.bring_back_column(c, ev.position, cx),
                    });
                    cx.stop_propagation();
                })
            })
            .into_any_element()
    }

    /// Window `w`'s handle as its tag shows it.
    pub(crate) fn window_dot(&self, w: apex_core::WindowId) -> crate::text_element::Dot {
        dot_in(&self.node, w, self.note_age(w))
    }

    /// Folded column `ci`'s drawing: a slim card on its side, where it
    /// stands, each window's handle down it where the window is.
    pub fn folded_element(&self, ci: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = crate::theme::theme();
        let col = &self.node.state.layout.cols[ci];
        let c = col.id;
        // (a notified window's handle down it says so)
        let card = t.tag_bg;
        let line = t.body_border;
        let grip = crate::text_element::rgb(t.text_dim);
        let font = f32::from(crate::text_element::tag_line_height());
        let handles: Vec<(apex_core::WindowId, f32)> = col.wins.iter().map(|s| (s.window, (s.r.y0 - col.r.y0) as f32)).collect();
        let dots: Vec<(f32, crate::text_element::Dot)> = handles.iter().map(|&(w, y)| (y + font / 2., self.window_dot(w))).collect();
        let drawn = canvas(
            |_, _, _| {},
            move |b, _, window, _| {
                let r = gpui::Bounds::new(gpui::point(b.left() + px(1.), b.top() + px(1.)), gpui::size(b.size.width - px(2.), b.size.height - px(2.)));
                window.paint_quad(gpui::quad(r, px(5.), gpui::rgb(card), px(1.), gpui::rgb(line), gpui::BorderStyle::Solid));
                // the column's grip on its tag's row, as a column tag has it
                crate::text_element::paint_grip(window, gpui::Bounds::new(b.origin, gpui::size(b.size.width, px(font))), grip);
                for (y, d) in &dots {
                    crate::text_element::paint_dot(window, d, gpui::point(b.left() + b.size.width / 2., b.top() + px(*y)));
                }
            },
        )
        .size_full();
        let press = |b: MouseButton| cx.listener(move |this: &mut Acme, e: &gpui::MouseDownEvent, _, cx| this.press_col_box(c, b, e.position, e.modifiers.shift, cx));
        let mut el = div()
            .id(("folded", ci))
            .relative()
            .size_full()
            .cursor(gpui::CursorStyle::OpenHand)
            .child(drawn)
            .on_mouse_down(MouseButton::Left, press(MouseButton::Left))
            .on_mouse_down(MouseButton::Middle, press(MouseButton::Middle))
            .on_mouse_down(MouseButton::Right, press(MouseButton::Right));
        // each handle its window's box, as a folded window's is
        for (k, &(w, y)) in handles.iter().enumerate() {
            let hit = |b: MouseButton| cx.listener(move |this: &mut Acme, e: &gpui::MouseDownEvent, _, cx| this.press_handle(w, b, e.position, e.modifiers.shift, cx));
            el = el.child(
                div()
                    .id(("folded-handle", ci * 1000 + k))
                    .absolute()
                    .left(px(0.))
                    .top(px(y))
                    .w_full()
                    .h(px(font))
                    .on_mouse_down(MouseButton::Left, hit(MouseButton::Left))
                    .on_mouse_down(MouseButton::Middle, hit(MouseButton::Middle))
                    .on_mouse_down(MouseButton::Right, hit(MouseButton::Right)),
            );
        }
        el.into_any_element()
    }

    /// The slice of the strip under the pointer: the column, live, as it
    /// would stand brought back; a click brings it back.
    pub fn strip_slice(&self, l: &Layout, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = self.strip_open?;
        let ci = l.column_index(c)?;
        let r = self.strip_slice_rect(c)?;
        let t = crate::theme::theme();
        let (mini, _) = crate::miniature::snapshot_column_at(&self.node, ci, Some(r.dx() as f32), &t)?;
        let shadow = gpui::BoxShadow { color: gpui::hsla(0., 0., 0., 0.22), offset: gpui::point(px(0.), px(6.)), blur_radius: px(18.), spread_radius: px(0.), inset: false };
        let body = canvas(|_, _, _| {}, move |b, _, window, cx| mini.paint(b, window, cx)).size_full();
        let slice = div()
            .id(("strip-slice", ci))
            .absolute()
            .left(px(r.x0 as f32))
            .top(px(r.y0 as f32))
            .w(px(r.dx() as f32))
            .h(px(r.dy() as f32))
            .rounded(px(crate::text_element::CARD_RADIUS))
            .overflow_hidden()
            .bg(rgb(t.body_bg))
            .border(px(0.5))
            .border_color(rgb(t.panel_border))
            .shadow(vec![shadow])
            .flex()
            .flex_col()
            .cursor(gpui::CursorStyle::PointingHand)
            .child(div().flex_none().px(px(10.)).py(px(4.)).text_size(px(12.)).text_color(rgb(t.text_dim)).bg(rgb(t.tag_bg)).truncate().font_family(crate::fonts::ui()).child("Put away — click to bring back"))
            .child(div().flex_1().relative().child(body))
            .child(self.overlay_mark())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                    this.strip_open = None;
                    this.bring_back_column(c, e.position, cx);
                    cx.stop_propagation();
                }),
            );
        Some(slice.into_any_element())
    }
}

/// What has others hidden behind it (`Acme::behind_element`): a window
/// grown to its column, or a column grown to the row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Behind {
    Window(apex_core::WindowId),
    Column(apex_core::ColumnId),
}

/// The most sheets' edges shown, how thick each is and how far in from
/// the one over it: three of two points fill `tiling::BEHIND`.
const SHEETS: usize = 3;
const SHEET: f32 = 2.;
const SHEET_IN: f32 = 8.;

/// Window `w`'s handle as its tag in `node`'s session shows it, its
/// notification `note` seconds old.
pub(crate) fn dot_in(node: &apex_core::Node, w: apex_core::WindowId, note: Option<f32>) -> crate::text_element::Dot {
    let t = crate::theme::theme();
    crate::text_element::dot(&t, false, node.window_uncommitted(w), node.window_working(w), note).at(node.window_progress(w))
}
