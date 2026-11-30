//! ⌘⇧J: everything waiting for the user, in every session the app has
//! open -- shown in this window or parked in a tab -- in one list: the
//! places that want the user by the one rule (`activity`: blocked,
//! looked at since or not; done or failed and not yet seen), and the
//! windows a tool has raised a notification on that says no more
//! (`attention::waits`). A failure that has been seen is not listed. The most pressing first; Return goes to the one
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
    /// The row chosen, by what it is, not where: the list is made anew
    /// each frame, and rows come, go and change places under it. None is
    /// the first.
    pub chosen: Option<(crate::pool::TabId, apex_core::WindowId)>,
    /// The first row shown, when there are more than fit.
    pub top: usize,
    pub caret_since: Instant,
}

impl Waits {
    /// Where the chosen row is in `rows` now: the first, when it has gone.
    fn cursor(&self, rows: &[Wait]) -> usize {
        self.chosen.and_then(|c| rows.iter().position(|r| (r.tab, r.window) == c)).unwrap_or(0)
    }

    /// The first row to show so that row `cursor` of `n` is in sight.
    fn first(&self, cursor: usize, n: usize) -> usize {
        let top = self.top.min(n.saturating_sub(ROWS));
        if cursor < top {
            cursor
        } else if cursor >= top + ROWS {
            cursor + 1 - ROWS
        } else {
            top
        }
    }
}

impl Acme {
    /// ⌘⇧J: the list, or away with it.
    pub fn open_waits(&mut self, cx: &mut Context<Self>) {
        self.waits = match self.waits {
            Some(_) => None,
            None => Some(Waits { filter: LineEdit::new(), chosen: None, top: 0, caret_since: Instant::now() }),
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
        let cursor = w.cursor(&rows);
        let go = |w: &mut Waits, to: usize| {
            w.chosen = rows.get(to).map(|r| (r.tab, r.window));
            w.top = w.first(to, rows.len());
        };
        let last = rows.len().saturating_sub(1);
        match key {
            "escape" => self.waits = None,
            "up" => go(w, cursor.saturating_sub(1)),
            "down" => go(w, (cursor + 1).min(last)),
            "pageup" => go(w, cursor.saturating_sub(ROWS)),
            "pagedown" => go(w, (cursor + ROWS).min(last)),
            "enter" => {
                let at = rows.get(cursor).map(|r| (r.tab, r.window));
                self.waits = None;
                if let Some((tab, win)) = at {
                    self.go_to_waiting(tab, win, window, cx);
                }
            }
            _ => match w.filter.key(key, ch, mods) {
                Edited::Changed => {
                    w.chosen = None;
                    w.top = 0;
                }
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
        let cursor = w.cursor(&rows);
        let first = w.first(cursor, rows.len());
        for (i, r) in rows.iter().enumerate().skip(first).take(ROWS) {
            let picked = i == cursor;
            let dim = crate::shell::palette_dim(picked, crate::shell::Act::Look);
            // its dot, in the tone of why it wants the user (gold, blue,
            // red; a notification that says no more, the accent). One
            // blocked that has been looked at and waits still is said
            // quietly: its dot and its words in the secondary ink
            let asks = crate::text_element::mix(t.stale, t.panel_text, 0.45);
            let tone = r.state.and_then(crate::activity::Tone::of).map_or(t.accent, |tone| t.tone(tone));
            let icon = crate::activity::dot(7.25, if r.visited { t.panel_dim } else { tone });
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
        // what is out of sight, and what the keys do here
        let more = rows.len().saturating_sub(ROWS);
        let left = (more > 0).then(|| div().child(format!("{} of {}", (first + 1).min(rows.len()), rows.len())).into_any_element());
        let foot = crate::shell::foot(left, "↩ go there   esc close");
        // (a press in the panel, off its rows, is not a press off it)
        let panel = crate::shell::palette_panel().child(self.overlay_mark()).child(field).child(list).child(foot).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        Some(deferred(crate::shell::palette_place(panel)).with_priority(2).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{Waits, ROWS};
    use crate::attention::Wait;
    use crate::field::LineEdit;
    use crate::pool::TabId;
    use apex_core::WindowId;

    fn rows(ids: &[u64]) -> Vec<Wait> {
        ids.iter().map(|n| Wait { tab: TabId(1), window: WindowId(*n), name: String::new(), session: String::new(), state: None, kind: None, says: String::new(), since: None, visited: false }).collect()
    }

    #[test]
    fn the_chosen_row_is_followed_as_the_list_changes_under_it() {
        let mut w = Waits { filter: LineEdit::new(), chosen: None, top: 0, caret_since: std::time::Instant::now() };
        // nothing chosen is the first
        assert_eq!(w.cursor(&rows(&[5, 6, 7])), 0);
        // chosen by what it is: found where it has moved to
        w.chosen = Some((TabId(1), WindowId(7)));
        assert_eq!(w.cursor(&rows(&[5, 6, 7])), 2);
        assert_eq!(w.cursor(&rows(&[7, 5, 6])), 0);
        // gone: the first again, never past the end
        assert_eq!(w.cursor(&rows(&[5])), 0);
        assert_eq!(w.cursor(&rows(&[])), 0);
    }

    #[test]
    fn the_cursor_is_kept_in_sight_and_the_list_never_shown_past_its_end() {
        let mut w = Waits { filter: LineEdit::new(), chosen: None, top: 0, caret_since: std::time::Instant::now() };
        // fewer than fit: from the top, wherever the cursor is
        assert_eq!(w.first(3, 5), 0);
        // down past the last shown: the list moves a row
        assert_eq!(w.first(ROWS, 30), 1);
        // up above the first shown: it moves back
        w.top = 10;
        assert_eq!(w.first(4, 30), 4);
        assert_eq!(w.first(12, 30), 10);
        // the list grown short under a top far down: not shown from past its end
        w.top = 25;
        assert_eq!(w.first(0, 3), 0);
        assert_eq!(w.first(2, 3), 0);
    }
}
