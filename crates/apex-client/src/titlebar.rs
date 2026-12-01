//! The title bar's session: its name in bold after the sidebar's button,
//! the one mark of how its work stands (`activity::session_look`, as its
//! disc has it in the sidebar), and a chevron after it; another session
//! wanting the user is the button's badge.
//! A click on the name makes it a field: return renames the session (on
//! its daemon, as the picker's rename does), escape or a click elsewhere
//! leaves it as it was. A click on the chevron brings the sessions down
//! under it -- this one checked, each with its mark -- and a
//! click on one goes to it; New Session opens the picker.

use std::time::Instant;

use gpui::{deferred, div, prelude::*, px, rgb, AnyElement, Context, FontWeight, MouseButton, Window};

use crate::app::Acme;
use crate::field::{Edited, LineEdit};
use crate::pool::Pool;

/// The session's name being typed.
pub struct SessionEdit {
    pub field: LineEdit,
    pub caret_since: Instant,
}

impl SessionEdit {
    fn caret_on(&self) -> bool {
        (self.caret_since.elapsed().as_millis() / 530) % 2 == 0
    }
}

impl Acme {
    /// The name, what the sidebar calls this session too.
    pub(crate) fn session_label(&self) -> String {
        if self.in_process() {
            "in-process".to_string()
        } else {
            self.session.clone()
        }
    }

    /// A click on the name: it becomes a field, all of it selected.
    pub fn session_edit_start(&mut self, cx: &mut Context<Self>) {
        let mut field = LineEdit::new();
        field.set(&self.session_label());
        field.select_all();
        self.session_menu = false;
        self.session_edit = Some(SessionEdit { field, caret_since: Instant::now() });
        cx.notify();
    }

    /// A key while the name is being typed: return renames the session,
    /// escape leaves it as it was, the rest edit it.
    pub fn session_edit_key(&mut self, key: &str, ch: Option<&str>, mods: &gpui::Modifiers, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.session_edit.as_mut() else { return };
        e.caret_since = Instant::now();
        match key {
            "escape" => self.session_edit = None,
            "enter" => {
                let Some(e) = self.session_edit.take() else { return };
                let to = e.field.trim().to_string();
                if !to.is_empty() && !to.contains(char::is_whitespace) {
                    self.rename_session(&to, window);
                    cx.defer(|cx| crate::shell::save_open(cx));
                }
            }
            _ => {
                if e.field.key(key, ch, mods) == Edited::No {
                    return;
                }
            }
        }
        cx.notify();
    }

    /// The name (or its field), the chevron, and the mark for another
    /// session's notifications: the title bar's, after the sidebar's
    /// button.
    pub fn session_title(&self, h: f32, cx: &mut Context<Self>) -> AnyElement {
        let t = crate::theme::theme();
        let ground = crate::text_element::ground(&t);
        let hover = crate::theme::step(ground, 1);
        let name: AnyElement = match &self.session_edit {
            Some(e) => div()
                .id("session-name-field")
                .min_w(px(120.))
                .h(px(24.))
                .px(px(6.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .bg(rgb(t.body_bg))
                .border_1()
                .border_color(rgb(t.accent))
                .text_size(px(13.5))
                .font_weight(crate::fonts::weight(FontWeight::SEMIBOLD))
                .child(crate::field::field_view(&e.field, e.caret_on(), "Session name", true))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .into_any_element(),
            None => div()
                .id("session-name")
                .h(px(24.))
                .px(px(6.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .text_size(px(13.5))
                .font_weight(crate::fonts::weight(FontWeight::SEMIBOLD))
                .text_color(rgb(t.text))
                .whitespace_nowrap()
                .cursor(gpui::CursorStyle::IBeam)
                .hover(move |s| s.bg(rgb(hover)))
                .child(self.session_label())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.session_edit_start(cx);
                        cx.stop_propagation();
                    }),
                )
                .into_any_element(),
        };
        let open = self.session_menu;
        let chevron = div()
            .id("session-chevron")
            .size(px(20.))
            .rounded(px(5.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_default()
            .relative()
            .when(open, move |d| d.bg(rgb(hover)))
            .hover(move |s| s.bg(rgb(hover)))
            .child(chevron_glyph(crate::text_element::rgb(t.text_dim)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.session_edit = None;
                    this.session_menu = !this.session_menu;
                    cx.notify();
                    cx.stop_propagation();
                }),
            );
        // how this session's work stands, its one mark after its name: the
        // sidebar is in while this is drawn, and its disc with it.
        // (Another session wanting the user is the sidebar button's badge
        // to say: `sidebar_badge`)
        let look = crate::activity::mark(self.tab_look(self.tab, cx), crate::activity::LABEL, t.text, &t).map(|m| div().flex_none().mx(px(3.)).child(m));
        let menu = open.then(|| self.session_menu_panel(h, cx));
        div()
            .relative()
            .flex_none()
            .h(px(h))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.))
            .font_family(crate::fonts::ui())
            .child(name)
            .children(look)
            .child(chevron)
            .children(menu)
            .into_any_element()
    }

    /// The sessions, dropped down under the chevron.
    fn session_menu_panel(&self, h: f32, cx: &mut Context<Self>) -> AnyElement {
        let t = crate::theme::theme();
        let mut panel = crate::shell::popover()
            .id("session-menu")
            .absolute()
            .top(px(h - 4.))
            .left(px(0.))
            .min_w(px(220.))
            .max_w(px(360.))
            .p(px(crate::shell::POPOVER_PAD))
            .flex()
            .flex_col()
            .child(self.overlay_mark())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        // going to a session is B3's: its wash, ink and bar under the
        // pointer, as every list's chosen row
        let row = |id: (&'static str, usize)| {
            let row = div().id(id).relative().flex_none().h(px(crate::shell::POPOVER_ROW_H)).pl(px(12.)).pr(px(8.)).rounded(px(crate::shell::POPOVER_ROW_R)).flex().flex_row().items_center().gap(px(8.)).cursor_default();
            crate::shell::chosen_under_pointer(row, crate::shell::Act::Look, crate::shell::BAR_INSET, "session-menu-row")
        };
        for (i, tab) in Pool::tabs(cx).into_iter().enumerate() {
            let id = tab.id;
            let current = id == self.tab;
            let name = if current { self.session_label() } else { tab.url.session.clone() };
            let host = (!tab.url.is_local()).then(|| tab.url.arg.clone());
            // where it stands, when it does not lead: the same word the
            // tabs and the sidebar say
            let word = self.tab_word(&tab, cx);
            // and how its work stands, its one mark, as its disc has it
            // in the sidebar and its row in the windows' menu
            let look = self.tab_look(id, cx);
            panel = panel.child(
                row(("session-menu-row", i))
                    // the one shown: the quiet mark every list has for where it is
                    .child(div().flex_none().w(px(12.)).text_color(rgb(t.panel_dim)).child(if current { crate::shell::HERE } else { "" }))
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .children(crate::activity::mark(look, crate::activity::LABEL, t.panel_text, &t))
                    .when_some(host, |d, host| d.child(div().flex_none().text_size(px(12.)).text_color(rgb(t.panel_dim)).child(host)))
                    .when_some(word, |d, word| d.child(div().flex_none().text_size(px(12.)).italic().text_color(rgb(t.panel_dim)).child(word)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.session_menu = false;
                            if !current {
                                this.switch_to(id, window, cx);
                                cx.defer(|cx| crate::shell::save_open(cx));
                            }
                            cx.notify();
                            cx.stop_propagation();
                        }),
                    ),
            );
        }
        panel = panel.child(crate::shell::divider()).child(
            row(("session-menu-new", 0))
                .child(div().flex_none().w(px(12.)).text_color(rgb(t.panel_dim)).child("+"))
                .child("New Session…")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.session_menu = false;
                        this.open_selector(cx);
                        cx.stop_propagation();
                    }),
                ),
        );
        deferred(crate::shell::fade_in("session-menu", panel)).with_priority(2).into_any_element()
    }
}

/// A chevron pointing down, 8 across.
pub(crate) fn chevron_glyph(ink: gpui::Hsla) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let c = b.center();
            let mut p = gpui::PathBuilder::stroke(px(1.5));
            p.move_to(gpui::point(c.x - px(4.), c.y - px(2.)));
            p.line_to(gpui::point(c.x, c.y + px(2.)));
            p.line_to(gpui::point(c.x + px(4.), c.y - px(2.)));
            if let Ok(path) = p.build() {
                window.paint_path(path, ink);
            }
        },
    )
    .size(px(12.))
}
