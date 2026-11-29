//! ⌘⇧J: everything waiting for the user, in every session the app has
//! open -- shown in this window or parked in a tab -- in one list: the
//! windows a tool has raised a notification on, and those whose program
//! is blocked or has failed, whether or not they were looked at since
//! (`attention::waits`). The most pressing first; Return goes to the one
//! chosen as ⌘J goes to the oldest.

use std::time::Instant;

use gpui::prelude::*;
use gpui::{deferred, div, px, AnyElement, Context, MouseButton, Window};

use crate::app::Acme;
use crate::attention::Wait;
use crate::field::{Edited, LineEdit};

/// The rows shown at once.
const ROWS: usize = 12;

pub struct Waits {
    pub filter: LineEdit,
    pub cursor: usize,
    pub caret_since: Instant,
}

impl Acme {
    /// ⌘⇧J: the list, or away with it.
    pub fn open_waits(&mut self, cx: &mut Context<Self>) {
        self.waits = match self.waits {
            Some(_) => None,
            None => Some(Waits { filter: LineEdit::new(), cursor: 0, caret_since: Instant::now() }),
        };
        cx.notify();
    }

    /// What waits, across the sessions, as the list has it: ordered
    /// (`attention::order`), and narrowed by what is typed -- matched in
    /// a window's name, its session's, or what it says.
    pub fn waits_rows(&self, cx: &gpui::App) -> Vec<Wait> {
        let mut all = crate::attention::waits(self.tab, &self.session, &self.node);
        for (id, url, node) in crate::pool::Pool::parked_nodes(cx) {
            if id != self.tab {
                all.extend(crate::attention::waits(id, &url.session, node));
            }
        }
        crate::attention::order(&mut all);
        let q = self.waits.as_ref().map(|w| w.filter.trim().to_string()).unwrap_or_default();
        if !q.is_empty() {
            all.retain(|w| crate::commands::score(&format!("{} {} {}", w.name, w.session, w.says), &q).is_some());
        }
        all
    }

    pub fn waits_key(&mut self, key: &str, ch: Option<&str>, mods: &gpui::Modifiers, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.waits_rows(cx);
        let Some(w) = self.waits.as_mut() else { return };
        w.caret_since = Instant::now();
        match key {
            "escape" => self.waits = None,
            "up" => w.cursor = w.cursor.saturating_sub(1),
            "down" => w.cursor = (w.cursor + 1).min(rows.len().saturating_sub(1)),
            "enter" => {
                let at = rows.get(w.cursor).map(|r| (r.tab, r.window));
                self.waits = None;
                if let Some((tab, win)) = at {
                    self.go_to_waiting(tab, win, window, cx);
                }
            }
            _ => match w.filter.key(key, ch, mods) {
                Edited::Changed => w.cursor = 0,
                Edited::Moved => {}
                Edited::No => return,
            },
        }
        cx.notify();
    }

    /// The list, centred over the window as the palette is.
    pub fn waits_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let w = self.waits.as_ref()?;
        let t = crate::theme::theme();
        let rows = self.waits_rows(cx);
        let caret_on = (w.caret_since.elapsed().as_millis() / 530) % 2 == 0;
        let field = crate::shell::palette_field(crate::field::field_view(&w.filter, caret_on, "What is waiting for you…", true));
        let now = crate::sidebar::now_secs();
        let mut list = div().id("wait-rows").flex().flex_col().px(px(6.)).pb(px(6.));
        // the rows about the cursor, when there are more than fit
        let first = w.cursor.saturating_sub(ROWS - 1);
        for (i, r) in rows.iter().enumerate().skip(first).take(ROWS) {
            let picked = i == w.cursor;
            let dim = crate::shell::palette_dim(picked, crate::shell::Act::Look);
            // one looked at and still waiting is said quietly: its icon and
            // its words in the secondary ink, not the gold that asks
            let asks = crate::text_element::mix(t.stale, t.panel_text, 0.45);
            let ink = if r.visited { t.panel_dim } else { asks };
            let icon = match r.state.and_then(|s| crate::text_element::status_icon(s, r.kind)) {
                Some(i) => crate::sidebar::icon_element(i, 14., ink).into_any_element(),
                None => div().flex_none().size(px(7.)).rounded(px(3.5)).bg(gpui::rgb(if r.visited { t.panel_dim } else { t.accent })).into_any_element(),
            };
            let (tab, win) = (r.tab, r.window);
            list = list.child(
                crate::shell::palette_row(picked, crate::shell::Act::Look)
                    .id(("wait", i))
                    .cursor_default()
                    .child(div().flex_none().w(px(16.)).flex().justify_center().child(icon))
                    .child(div().flex_none().max_w(px(220.)).truncate().child(r.name.clone()))
                    .child(div().flex_none().max_w(px(120.)).truncate().text_size(px(12.)).text_color(dim).child(r.session.clone()))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(if picked || r.visited { dim } else { crate::text_element::rgb(asks) }).child(r.says.clone()))
                    .children(r.since.map(|s| div().flex_none().text_size(px(12.)).text_color(dim).child(crate::sidebar::age(s, now))))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.waits = None;
                            this.go_to_waiting(tab, win, window, cx);
                            cx.stop_propagation();
                        }),
                    ),
            );
        }
        if rows.is_empty() {
            let what = if w.filter.trim().is_empty() { "Nothing is waiting for you" } else { crate::shell::NOTHING };
            list = list.child(crate::shell::empty(what));
        }
        let panel = crate::shell::palette_panel().child(self.overlay_mark()).child(field).child(list);
        Some(deferred(crate::shell::palette_place(panel)).with_priority(2).into_any_element())
    }
}
