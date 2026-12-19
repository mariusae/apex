#![allow(unexpected_cfgs)] // objc's macros mention cargo-clippy
//! apex-ui: the UI client. Renders a session's state and turns mouse and
//! keys into log entries.
//!
//! `apex-ui [files]` (what the app bundle runs) attaches to the local
//! daemon, starting it if needed, and reopens the sessions it had open
//! last time (else the first existing one, else a new `local`).
//! `--session S` picks one; `--attach [SOCKET]` names the daemon;
//! `--via CMD` attaches through CMD's stdin/stdout; `--remote DEST`
//! attaches to a destination through its provider (`user@host`, or
//! `provider:name`); `--local` runs the server in-process, the old
//! prototype's way. `--geometry WxH[±X±Y]` sizes the window (and places
//! it, else it is centered), over the remembered frame; `--fontsize N`
//! starts at the ⌘+/⌘− step N for this launch.

mod activity;
mod app;
mod attention;
mod contrast;
mod cursor;
mod diffs;
mod doc;
mod field;
mod fonts;
mod finder;
mod menu;
mod notify;
mod shelf;
mod sketch;
mod shell;
mod shimmer;
mod sidebar;
mod bunny;
mod card;
mod commands;
mod clipboard;
mod compose;
mod completion;
mod cwdbar;
mod dragdata;
mod drops;
mod transfers;
mod glide;
mod list;
mod look;
mod outline;
mod media;
mod hostfiles;
mod pdf;
mod pictures;
mod fullscreen;
mod help;
mod icons;
mod keys;
mod lane;
mod miniature;
mod restart;
mod runs;
mod settings;
mod strips;
mod switcher;
mod tagedit;
mod titlebar;
mod titlefit;
mod standing;
mod subject;
mod toasts;
mod webbar;
mod term_element;
mod pool;
mod quickopen;
mod procs;
mod text_element;
mod walk;
mod theme;
mod warp;
mod watch;
mod web;
mod zoom;
mod opens;

use gpui::{
    canvas, div, point, prelude::*, px, size, App, Bounds, Context, MouseButton, TitlebarOptions,
    Window, WindowBounds, WindowOptions,
};

use apex_core::{Body, ViewId};

use apex_server::providers::SessionUrl;
use app::Acme;
use term_element::TermElement;
use text_element::TextElement;

/// A window's card inset in its space, across and down: the ground shows
/// between cards where acme drew its borders.
const CARD_X: i32 = 3;
const CARD_Y: i32 = 1;
/// How thick the ring is round the card of the window the keys go to.
/// It is outside the card, in the ground the insets leave: under what
/// is between two cards across, and all but half a point of what is
/// between two down a column.
const KEY_RING: f32 = 1.5;
/// How many lines an input strip is tall (`Window::input`): as many as
/// its text takes, one to six (its box says it is a place to write).
const STRIP_MIN: usize = 1;
const STRIP_MAX: usize = 6;
/// The strip's box, afloat over the body: its distance from the body's
/// sides and foot, the room inside it round the text, its corners.
const STRIP_MARGIN: i32 = 10;
const STRIP_PAD: i32 = 8;
const STRIP_RADIUS: f32 = 14.;
/// Its border while the keys are its own (a point otherwise).
const STRIP_ACTIVE: f32 = 2.;
/// The send button at the box's right: a circle this wide, an arrow up.
const SEND: f32 = 22.;

impl Render for Acme {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // (drawn without waiting for a text's chunks: `apex_core::text`)
        apex_core::text::unwaited(|| {
            // the overview's card gone to has grown to the window: go there
            self.overview_tick(window, cx);
            // what the Mac handed the app to open (`opens`), once there is a
            // session up to open it in
            self.open_arrived(window, cx);
            if let Some(loc) = self.pending_switch.take() {
                self.switch_for(loc, window, cx);
            }
            if self.leave_requested {
                self.leave(window, cx);
            }
            if self.close_requested {
                shell::log_line(&format!("closing the window on {}", self.url));
                self.park_into_pool(cx);
                window.remove_window(); // Exit: the session stays, parked
                return div().into_any_element();
            }
            // a pending mouse warp uses the layouts of the frame just drawn
            self.resolve_warp(window, cx);
            self.sync();
            self.measure(window.viewport_size(), cx.text_system().clone());
            self.sync();
            // a cursor a page has just asked for (the hand, over a link)
            self.page_cursor(window);
            // a shortcut typed into a page, passed on: as if typed here, once
            // this frame is drawn
            for k in std::mem::take(&mut self.page_keys) {
                window.defer(cx, move |window, cx| {
                    window.dispatch_keystroke(k, cx);
                });
            }
            self.schedule_warp(window);
            let title = self.current_title();
            if title != self.title_shown {
                if std::env::var_os("APEX_DEBUG").is_some() {
                    eprintln!("apex-ui: title: {title}");
                }
                window.set_window_title(&title);
                self.title_shown = title;
            }
            // where things are is this frame's to say: a page's scrollbar left
            // over from where its window was would take the clicks there --
            // on the box of the window that is there now, which sits in the
            // same strip at the column's edge
            // where ^F's list goes: under the name, as the last frame laid it
            // out (the layouts are drawn again below); not laid out yet, the
            // next frame's
            if self.completion_anchor() {
                cx.notify();
            }
            // and the path's picker: under what is typed in the tag
            if self.picker_anchor() {
                cx.notify();
            }
            self.note_held_bounds();
            // the pointer's badge first: what it says the hint's words do not
            self.hint_pointer(window);
            self.hint_anchor();
            self.note_ends();
            self.layouts.clear();
            self.term_layouts.clear();
            self.web_bars.clear();
            self.image_bodies.borrow_mut().clear();
            self.web_heads.clear();
            self.strip_room.clear();
            self.status_pills.borrow_mut().clear();
            self.shelf.preview_at.set(None);
            self.shelf.stack_at.set(None);
            let me = cx.entity();
            let font = f32::from(text_element::tag_line_height()) as i32;

            let t = theme::theme();
            // the overlays record where they land this frame; the last thing
            // laid out cuts the web views' holes to match (`Webs::set_holes`)
            self.overlay_bounds.borrow_mut().clear();
            titlefit::clear(&self.title_marks);
            self.sync_notes();
            self.sync_pulls();
            self.web_cuts.borrow_mut().clear();
            self.toasts_at.borrow_mut().clear();
            let root = div()
                .id("apex")
                .size_full()
                // the interface's regular weight, as the font set asks for it
                // (H&Co's regular is not the weight called regular)
                .font_weight(fonts::weight(gpui::FontWeight::NORMAL))
                .bg(gpui::rgb(text_element::ground(&t)))
                .flex()
                .flex_col()
                .track_focus(&self.focus)
                // a key or a menu's item that runs a word of apex's
                .on_action(cx.listener(|this, run: &keys::Run, window, cx| this.run_word(run, window, cx)))
                // and those that are no words
                .on_action(cx.listener(|this, _: &shell::SelectAll, window, cx| this.menu_edit("select-all", window, cx)))
                .on_action(cx.listener(|this, _: &shell::NewSession, _, cx| this.open_selector(cx)))
                .on_action(cx.listener(|this, _: &shell::RenameSession, _, cx| this.session_edit_start(cx)))
                .on_action(cx.listener(|this, _: &shell::CloseSession, window, cx| this.close_current_session(window, cx)))
                .on_action(cx.listener(|this, _: &shell::EndSession, window, cx| this.ask_end_session(window, cx)))
                // the host's profile, the session's setup: opened, or made
                .on_action(cx.listener(|this, _: &shell::Profile, window, cx| this.menu_command("New ~/.apex/profile", window, cx)))
                .on_action(cx.listener(|this, _: &shell::OpenPath, _, cx| this.open_quick(cx)))
                .on_action(cx.listener(|this, _: &shell::GotoAll, _, cx| this.open_finder(cx)))
                .on_action(cx.listener(|this, _: &shell::Windows, _, cx| this.open_windows_menu(cx)))
                .on_action(cx.listener(|this, _: &shell::WholeOutline, window, cx| this.outline_recall(window, cx)))
                .on_action(cx.listener(|this, _: &shell::FocusTag, window, cx| this.tag_focus(window, cx)))
                .on_action(cx.listener(|this, _: &shell::NextNotification, window, cx| this.next_notification(window, cx)))
                .on_action(cx.listener(|this, _: &shell::FindNext, window, cx| this.find_next(false, window, cx)))
                .on_action(cx.listener(|this, _: &shell::FindPrevious, window, cx| this.find_next(true, window, cx)))
                .on_action(cx.listener(|this, h: &restart::RestartHost, window, cx| this.restart_host_asked(h, window, cx)))
                .on_action(cx.listener(|this, _: &shell::Commands, _, cx| this.open_commands(cx)))
                .on_action(cx.listener(|this, _: &shell::ShowOverview, _, cx| this.toggle_overview(cx)))
                .on_action(cx.listener(|this, _: &shell::Reconnect, window, cx| {
                    this.ask_reconnect(window, cx);
                    cx.notify();
                }))
                .on_action(cx.listener(|this, _: &shell::ToggleFullScreen, window, cx| {
                    fullscreen::toggle(this, window);
                    cx.notify();
                }))
                .on_action(cx.listener(|this, _: &shell::ToggleMacFullScreen, window, cx| {
                    fullscreen::toggle_mac(this, window);
                    cx.notify();
                }))
                // the Mac's own, of the Mac's window
                .on_action(cx.listener(|_, _: &shell::Minimize, window, _| window.minimize_window()))
                .on_action(cx.listener(|_, _: &shell::Zoom, window, _| window.zoom_window()))
                // what apex says of itself (`help`)
                .on_action(cx.listener(|this, _: &shell::About, _, cx| this.show_about(cx)))
                .on_action(cx.listener(|this, _: &shell::Guide, _, cx| this.show_guide(cx)))
                .on_action(cx.listener(|this, _: &shell::Keys, _, cx| this.show_keys(cx)))
                .on_action(cx.listener(|this, _: &shell::Logs, _, cx| this.show_logs(cx)))
                .on_key_down(cx.listener(Self::key_down))
                // a click off the toasts puts them away, wherever it lands (the
                // sidebar and the title bar keep their clicks to themselves)
                .capture_any_mouse_down(cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                    this.compose_abort();
                    this.toasts_click(e.position, cx)
                }))
                .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
                // a force click is B3
                .on_mouse_pressure(cx.listener(Self::mouse_pressure))
                .on_mouse_down(MouseButton::Middle, cx.listener(Self::mouse_down))
                .on_mouse_down(MouseButton::Right, cx.listener(Self::mouse_down))
                .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
                .on_mouse_up(MouseButton::Middle, cx.listener(Self::mouse_up))
                .on_mouse_up(MouseButton::Right, cx.listener(Self::mouse_up))
                // a chord with the pointer off the window is the sweep's still
                .on_mouse_down_out(cx.listener(Self::mouse_down_out))
                .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
                .on_mouse_up_out(MouseButton::Middle, cx.listener(Self::mouse_up))
                .on_mouse_up_out(MouseButton::Right, cx.listener(Self::mouse_up))
                // B4: the tools menu (a real fourth button, or shift-click)
                .on_mouse_down(MouseButton::Navigate(gpui::NavigationDirection::Back), cx.listener(Self::mouse_down))
                .on_mouse_up(MouseButton::Navigate(gpui::NavigationDirection::Back), cx.listener(Self::mouse_up))
                .on_mouse_up_out(MouseButton::Navigate(gpui::NavigationDirection::Back), cx.listener(Self::mouse_up))
                // B5, a mouse's forward button: Back; with shift, Fwd
                .on_mouse_down(MouseButton::Navigate(gpui::NavigationDirection::Forward), cx.listener(Self::b5_down))
                .on_mouse_move(cx.listener(Self::mouse_move))
                // files from the Finder: their paths where they land (`drops`)
                .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, window, cx| {
                    this.drop_paths(paths.paths(), window.mouse_position(), cx);
                }))
                .on_modifiers_changed(cx.listener(Self::modifiers_changed))
                .on_scroll(cx.listener(Self::scroll_wheel));
            // the Mac's full screen (the green button) or apex's own (⌘;),
            // which takes the menu bar's band, round a notch where there is one
            self.fullscreen = window.is_fullscreen() || window.is_simple_fullscreen();
            self.band = if window.is_simple_fullscreen() { fullscreen::band(window) } else { None };
            // full screen: AppKit's own title bar would slide down with the
            // menu bar, an empty bar over our strip; hidden while it lasts
            if self.native_bar_hidden != self.fullscreen {
                web::set_native_titlebar_hidden(window, self.fullscreen);
                self.native_bar_hidden = self.fullscreen;
            }
            // the sidebar, as Manifold's, down the left with the content beside
            // it, shown or not by the title bar's button (⌃⌘S)
            let side = self.sidebar_shown();
            // every host's sessions for it, asked in the background as it
            // shows, and again each minute it stays
            if side && self.sidebar_asked.is_none_or(|t| t.elapsed() > std::time::Duration::from_secs(60)) {
                self.sidebar_refresh(cx);
            }
            // the window's buttons, always on the title bar; every frame, as
            // they are looked at (cheaply): AppKit can make them anew behind
            // our back
            web::set_traffic_lights(window, true);
            // the title bar over all of it, acme's row and a pinned sidebar
            // under it
            let root = root.pt(px(self.bar_h()));
            let root = if side { root.flex_row().child(self.sidebar(cx)) } else { root };
            // a session just gone to (ctrl-tab let go) sliding in over the one
            // it replaced, which slides out beside it
            let vp = window.viewport_size();
            let area_left = self.left();
            let (slide_off, outgoing) = self.switch_slide(window, area_left, f32::from(vp.width) - area_left, f32::from(vp.height));
            // what fills the rest: across from a pinned sidebar, or all of it
            let rest = move |d: gpui::Div| if side { d.flex_1().min_w_0().h_full() } else { d.flex_1().min_h_0().w_full() };
            // a tab with nothing attached to it: no acme, just the page and
            // what the tab is waiting for in the middle of it. The window
            // still takes the keys that reach the other tabs, and the picker
            // still opens over it; the link goes on being made in the pool
            if let Some(what) = self.waiting.clone() {
                // a spinner over the words, as a Mac app waits -- while a link
                // is coming; when one has failed, what to do instead: the next
                // try's countdown, Reconnect now, Restart daemon for another
                // build's (`standing`)
                let accent = text_element::rgb(t.accent);
                let actions = self.waiting_actions(cx);
                let spinner = (actions.is_none() && !self.choosing).then(|| canvas(|_, _, _| {}, move |b, _, window, _| text_element::paint_spinner(window, gpui::point(b.left() + b.size.width / 2., b.top() + b.size.height / 2.), 9., 2., accent)).w(px(24.)).h(px(24.)));
                let blank = rest(div())
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .items_center()
                    .justify_center()
                    .bg(gpui::rgb(t.body_bg))
                    .children(spinner)
                    .child(div().px(px(24.)).max_w(px(640.)).text_center().text_size(px(13.)).font_family(crate::fonts::ui()).text_color(gpui::rgb(t.text_dim)).child(what))
                    .children(actions);
                let root = root.child(blank.relative().left(px(slide_off)));
                let root = root.child(self.title_bar(&me, window, cx));
                let root = match outgoing {
                    Some(o) => root.child(o),
                    None => root,
                };
            // a command's dot, at the end of the prompt row the pointer is on
            let root = root.children(self.run_dot_element());
            let root = match self.selector_panel(cx) {
                    Some(panel) => root.child(panel),
                    None => root,
                };
                // the overview (⌘⇧\), over everything
                let root = match self.overview_overlay(window, cx) {
                    Some(o) => root.child(gpui::deferred(o).with_priority(3)),
                    None => root,
                };
                let root = match self.session_hover(cx) {
                    Some(p) => root.child(gpui::deferred(p).with_priority(3)),
                    None => root,
                };
                // ctrl-tab's cards, control held
                let root = match self.switcher_overlay(window, cx) {
                    Some(c) => root.child(gpui::deferred(c).with_priority(3)),
                    None => root,
                };
                return root.into_any_element();
            }

            // acme's tiling placed everything; draw each piece where it says
            // the tiling's layout, with whatever has just moved on its way
            let l = self.glided_layout();
            if self.glide.any() {
                window.request_animation_frame();
            }
            let at = |x: i32, y: i32, w: i32, h: i32, el: gpui::AnyElement| {
                div().absolute().left(px(x as f32)).top(px(y as f32)).w(px(w.max(0) as f32)).h(px(h.max(0) as f32)).overflow_hidden().child(el)
            };
            let fill = |x: f32, y: f32, w: f32, h: f32, c: u32| div().absolute().left(px(x)).top(px(y)).w(px(w.max(0.))).h(px(h.max(0.))).bg(gpui::rgb(c));
            // the system's pointers, as a Mac app's (the innermost hitbox's
            // style wins): the arrow over text as over everything else -- in
            // apex a click in text does far more than place an insertion
            // point, which is all the I-beam says; the open hand over what
            // drags (a window's handle, a column's box, the session's), the
            // closed hand everywhere while one is held; over a page, the
            // page's own
            use gpui::CursorStyle;
            let dragging = self.dragging_box();
            // the line between columns held: the pointer says left and right;
            // between windows, up and down
            let held = if self.dragging_edge() {
                CursorStyle::ResizeLeftRight
            } else if self.dragging_win_edge() {
                CursorStyle::ResizeUpDown
            } else {
                CursorStyle::ClosedHand
            };
            // over what a ⌘- or ⌥-click would take: the link's hand, badged
            // with where the click opens or goes to when the host has said
            let hand = self.hint_hand();
            let hold = |c: CursorStyle| if dragging { held } else { hand.unwrap_or(c) };
            let pointer = if dragging {
                held
            } else if let Some(hand) = hand {
                hand
            } else if self.over_page(window) {
                cursor::NATIVE_CURSOR // the page's own, set as it asks
            } else {
                CursorStyle::Arrow
            };
            // a drop from another app leaves its drag's cursor, which gpui,
            // asking the arrow before and after, never sets again: set once
            // the window is active (a drop from the Finder activates it a
            // moment later)
            if self.dropped && window.is_window_active() {
                self.dropped = false;
                crate::dragdata::cursor_again(window, pointer);
            }
            // a lane down a text's left: its handle (a row high) or its
            // scrollbar (all the way down), with its own pointer
            let lane = |h: Option<f32>, c: CursorStyle| {
                let d = div().absolute().left(px(0.)).top(px(0.)).w(px(crate::text_element::LANE)).cursor(c);
                match h {
                    Some(h) => d.h(px(h)),
                    None => d.h_full(),
                }
            };
            let mut area = rest(div().relative().left(px(slide_off))).overflow_hidden().cursor(pointer);
            // whether a bunny is drawn: her eyes follow the mouse, so it moving
            // draws again
            let mut bunnies = false;
            // web windows drawn this frame keep their native views; the rest hide
            let mut webs_shown = std::collections::HashSet::new();
            // the ground the windows stand on, and the one the keys go to
            let ground = text_element::ground(&t);
            let key_window = self.key_window();
            // and the one the pointer is on in the sidebar's list
            let pointed_window = self.win_hover;
            let mut rings = Vec::new();
            // a face looked under (⌃⌥ held): the body under it drawn in its
            // window's place, for as long
            let peeked = self.peeked();
            for (ci, col) in l.cols.iter().enumerate() {
                // hidden behind a column grown to the whole row (B3 on its box)
                if !l.shows(ci) {
                    continue;
                }
                // a strip (folded, or stashed at the right): its box and
                // its windows' boxes down it, tags without text, bodies without
                // anything in them -- no text to wrap into a strip's width, no
                // terminal to shrink to one column, no page to squeeze
                let strip = apex_core::tiling::is_strip(col.r);
                // the column on the ground: its windows are cards on it, the
                // ground showing between them where acme drew black borders
                area = area.child(fill(col.r.x0 as f32, col.r.y0 as f32, col.r.dx() as f32, col.r.dy() as f32, ground));
                // a strip (`strips.rs`): stashed, the edges of sheets on their
                // sides, the whole of it the column's box; folded, a slim
                // card where it stands, its windows' handles down it
                if strip {
                    let el = if col.stashed { self.strip_element(ci, cx) } else { self.folded_element(ci, cx) };
                    area = area.child(at(col.r.x0, col.r.y0, col.r.dx(), col.r.dy(), el));
                    continue;
                }
                // (a window grown to the whole column, alone in it or with
                // others behind it, is the column: its tag where the
                // column's was, which is not drawn until it gives it back)
                if !col.taken() {
                    area = area.child(at(col.r.x0, col.r.y0, col.r.dx(), font, TextElement { acme: me.clone(), view: ViewId::ColTag(col.id) }.into_any_element()).cursor(hold(CursorStyle::Arrow)).child(lane(Some(font as f32), hold(CursorStyle::OpenHand))));
                }
                // what is hidden behind: under the foot of a window grown to
                // the whole column, the edges of the windows behind it; at
                // the right of a column grown to the whole row, of the
                // columns behind it -- in the room the tiling keeps
                let behind = apex_core::tiling::BEHIND;
                if let Some(s) = col.full.filter(|_| col.hiding()).and_then(|f| col.wins.iter().find(|s| s.window == f.window)) {
                    let el = self.behind_element(crate::strips::Behind::Window(s.window), col.wins.len() - 1, cx);
                    area = area.child(at(s.r.x0 + CARD_X, s.r.y1 - CARD_Y, s.r.dx() - 2 * CARD_X, behind, el));
                }
                if l.full == Some(col.id) && l.cols.len() > 1 {
                    area = area.child(fill(col.r.x1 as f32, col.r.y0 as f32, behind as f32, col.r.dy() as f32, ground));
                    let el = self.behind_element(crate::strips::Behind::Column(col.id), l.cols.len() - 1, cx);
                    area = area.child(at(col.r.x1 - CARD_X, col.r.y0 + font, behind, col.r.dy() - font, el));
                }
                // a column with no windows: a faint word on what to do there,
                // where there is room for it (it takes no clicks: the ground's
                // buttons are acme's as ever)
                if col.wins.is_empty() && col.r.dx() >= EMPTY_W && col.r.dy() - font >= EMPTY_H {
                    // the space bunny above the hints, where there is room for it too
                    let bunny = col.r.dy() - font >= EMPTY_H + bunny::HEIGHT as i32 + 40;
                    bunnies |= bunny;
                    area = area.child(at(col.r.x0, col.r.y0 + font, col.r.dx(), col.r.dy() - font, empty_column(&t, bunny)));
                }
                for s in &col.wins {
                    if col.hides(s.window) {
                        continue; // behind the window grown to the whole column
                    }
                    // one window, drawn as the body it shows: its tag the
                    // window's, its body, strip and lane that body's (`shows`;
                    // looked under, the body under what shows)
                    let w = s.window;
                    let peeking = peeked.filter(|(top, _)| top.window == w).map(|(_, under)| under);
                    let Ok(win) = self.node.state.window(w) else { continue };
                    let shows = peeking.unwrap_or_else(|| win.shown());
                    let Some(pane) = win.pane_of(shows.face) else { continue };
                    let tag_h = if s.body.dy() > 0 { s.body.y0 - s.r.y0 } else { s.r.dy() };
                    // a card inset in the window's space, the ground round it:
                    // the tag its top (and all of it when folded), the body
                    // the rest
                    let folded = s.body.dy() <= 0;
                    // (the window that is the column is a card as any other
                    // is, the ground over it and its top round: flush and
                    // square, its tag was a band across the column, hard
                    // against the paper under it)
                    let over = CARD_Y;
                    let (tx, ty, tw) = (s.r.x0 + CARD_X, s.r.y0 + over, s.r.dx() - 2 * CARD_X);
                    let th = if folded { tag_h - over - CARD_Y } else { tag_h - over };
                    let (bx, bw, bh) = (s.body.x0 + CARD_X, s.body.dx() - 2 * CARD_X, s.body.dy() - CARD_Y);
                    // an input strip (DESIGN.md "Lenses"): a box at the body's
                    // foot, rounded, apart from what is under it -- so it reads
                    // as a place to write -- as many lines as its text takes
                    // (one to six). Over a text it floats, the text's last line
                    // able to go to the top of its window; a terminal, which
                    // cannot scroll past its last row, and a page, a native
                    // view apex draws nothing over, stop above it, the box in
                    // a band of its own at the foot.
                    let float = match pane.input.filter(|_| s.body.dy() > 0 && !strip) {
                        Some(ib) => {
                            let text = self.node.state.buffer(ib).map(|b| b.text.to_string()).unwrap_or_default();
                            let lh = self.node.tiling.body_font_height(w).max(1);
                            // the rows its text wraps to, shaped as the text is
                            // drawn: its face, and the width the text element
                            // in the box wraps at (the box less its border, its
                            // pads and the button, less the element's margin)
                            let wd = bw - text_element::LANE as i32 - 2 * STRIP_MARGIN;
                            let room = (wd as f32 - 2. - (STRIP_PAD as f32 - 1.) - (STRIP_PAD as f32 + SEND) - text_element::MARGIN - 4.).max(10.);
                            let lines = input_rows(window, &text, win.mono, px(room));
                            // one line to six, room over and under them enough
                            // for the button by the last
                            let vpad = STRIP_PAD.max((SEND as i32 - lh) / 2 + 4);
                            let h = lines.clamp(STRIP_MIN, STRIP_MAX) as i32 * lh + 2 * vpad;
                            (h + 2 * STRIP_MARGIN < bh - lh).then_some((h, lh, vpad))
                        }
                        None => None,
                    };
                    // the room it takes at the body's foot, the margin under it
                    // and over it with it
                    let foot = float.map_or(0, |(h, _, _)| h + 2 * STRIP_MARGIN);
                    // (known to the body before it is laid out, this frame: a
                    // document keeps that much room after its last line, so its
                    // end can be brought up from under the strip floating there)
                    if foot > 0 {
                        self.strip_room.insert(w, foot as f32);
                    }
                    let banded = matches!(pane.body, Body::Term(_) | Body::Page(_));
                    let float_el = float.map(|(h, lh, vpad)| {
                        let x = bx + text_element::LANE as i32 + STRIP_MARGIN;
                        let wd = bw - text_element::LANE as i32 - 2 * STRIP_MARGIN;
                        let y = s.body.y0 + bh - STRIP_MARGIN - h;
                        // the send button: what ⌘↩ in the box does, at its
                        // right, its middle level with its last line's; quiet
                        // while there is nothing to send
                        let empty = pane.input.and_then(|b| self.node.state.buffer(b).ok()).is_none_or(|b| b.text.to_string().trim().is_empty());
                        let send = div()
                            .id(("send", w.0))
                            .flex_none()
                            .size(px(SEND))
                            .rounded(px(SEND / 2.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(if empty { gpui::rgb(t.body_border) } else { gpui::rgb(t.accent) })
                            .cursor(if empty { CursorStyle::Arrow } else { CursorStyle::PointingHand })
                            .child(icons::element("up", 12., t.body_bg))
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |acme, _, _, cx| {
                                    cx.stop_propagation();
                                    acme.execute(shows.ctx(), "Send", cx);
                                    cx.notify();
                                }),
                            );
                        // (inside its border, a point each side: the text's
                        // lines in the middle, the button by the last)
                        let inset = (vpad - 1) as f32;
                        let send_bottom = inset + lh as f32 / 2. - SEND / 2.;
                        let active = self.caret_view == Some(shows.input());
                        let boxed = div()
                            .size_full()
                            .relative()
                            .rounded(px(STRIP_RADIUS))
                            .overflow_hidden()
                            .bg(gpui::rgb(t.body_bg))
                            .border_1()
                            .border_color(gpui::rgb(t.body_border))
                            .child(
                                div()
                                    .absolute()
                                    .top(px(inset))
                                    .bottom(px(inset))
                                    .left(px(STRIP_PAD as f32 - 1.))
                                    .right(px(STRIP_PAD as f32 + SEND))
                                    .child(TextElement { acme: me.clone(), view: shows.input() }.into_any_element()),
                            )
                            .child(div().absolute().right(px(STRIP_PAD as f32 - 3.)).bottom(px(send_bottom)).child(send))
                            // the keys are this box's (the pointer on its
                            // window): its border a little thicker and in the
                            // accent, as the caret and the ring are -- the
                            // border's own ink is too near the paper for a point
                            // more of it to be seen -- drawn over the plain one
                            // so nothing in it moves
                            .children(active.then(|| div().absolute().top(px(-1.)).left(px(-1.)).right(px(-1.)).bottom(px(-1.)).rounded(px(STRIP_RADIUS)).border(px(STRIP_ACTIVE)).border_color(gpui::rgb(t.accent))));
                        // the pointer as over any text: acme's arrow
                        at(x, y, wd, h, boxed.into_any_element()).cursor(hold(CursorStyle::Arrow))
                    });
                    let bh = if banded { bh - foot } else { bh };
                    // (the tag is the window's, and says what it shows: looked
                    // under, it is as it was)
                    if win.showing().body == Body::Page(apex_core::Source::Url) && !strip {
                        // a page's header: its handle, back and forward, and
                        // its address, in the tag's place
                        area = area.child(at(tx, ty, tw, th, self.web_header(w, th as f32, tw as f32, cx)));
                    } else {
                        area = area.child(at(tx, ty, tw, th, TextElement { acme: me.clone(), view: ViewId::Tag(w) }.into_any_element()).cursor(hold(CursorStyle::Arrow)).child(lane(Some(font as f32), hold(CursorStyle::OpenHand))));
                    }
                    // the window the keys go to: a soft ring round its card,
                    // drawn over it once every window is
                    // (dashed while what is drawn is the body under a face,
                    // which the keys would not go to)
                    if key_window == Some(w) || peeking.is_some() {
                        // (strong enough to be seen at the edge of the eye, which
                        // is where it is looked for: at 0.55 it was under 3:1 on
                        // every paper but Acme's, whose own ink is left as it is)
                        let strong = if theme::palette() == theme::Palette::Acme { 0.55 } else { 0.9 };
                        // (round the card and not on it: all of it in the
                        // ground between this card and the next, so it is
                        // across nothing of the card's -- its lane's marks
                        // come to the card's very edge)
                        let ring = div().size_full().rounded(px(text_element::CARD_RADIUS + KEY_RING)).border(px(KEY_RING)).border_color(gpui::Hsla::from(gpui::rgb(t.accent)).opacity(strong)).when(peeking.is_some(), |d| d.border_dashed());
                        let high = (s.r.y1 - CARD_Y - ty).max(0) as f32;
                        rings.push(div().absolute().left(px(tx as f32 - KEY_RING)).top(px(ty as f32 - KEY_RING)).w(px(tw.max(0) as f32 + 2. * KEY_RING)).h(px(high + 2. * KEY_RING)).child(ring));
                    }
                    // the window the pointer is on in the sidebar's list: a ring
                    // round it too, so that the row is seen to be this window --
                    // in the text's ink and not the accent, which says where
                    // the keys go, and they do not go here (told from the
                    // accent by having no colour, not by its hue)
                    else if pointed_window == Some(w) {
                        let ring = div().size_full().rounded(px(text_element::CARD_RADIUS + KEY_RING)).border(px(KEY_RING)).border_color(gpui::Hsla::from(gpui::rgb(t.text)).opacity(0.6));
                        let high = (s.r.y1 - CARD_Y - ty).max(0) as f32;
                        rings.push(div().absolute().left(px(tx as f32 - KEY_RING)).top(px(ty as f32 - KEY_RING)).w(px(tw.max(0) as f32 + 2. * KEY_RING)).h(px(high + 2. * KEY_RING)).child(ring));
                    }
                    if s.body.dy() > 0 && strip {
                        area = area.child(at(bx, s.body.y0, bw, bh, div().size_full().bg(gpui::rgb(t.body_bg)).into_any_element()));
                    } else if s.body.dy() > 0 {
                        let body = match pane.body {
                            // a file shown as itself: what has come of it
                            // (the version of them its buffer holds)
                            Body::Text(_) if self.node.is_bytes(shows) => {
                                let path = self.node.path_of(shows);
                                let want = self.node.bytes_of(shows).map(|b| b.id.clone()).unwrap_or_default();
                                self.media_body(shows, &path, &want, cx)
                            }
                            // an SVG: the picture its text draws
                            Body::Text(_) if self.node.is_picture(shows) => self.picture_body(shows, cx),
                            Body::Text(_) => TextElement { acme: me.clone(), view: shows.view() }.into_any_element(),
                            Body::Term(t) => TermElement { peek: peeking.is_some(), acme: me.clone(), window: w, term: t }.into_any_element(),
                            // a tool's page with its tool gone: a placeholder
                            // saying so (no view; the page comes back with it)
                            Body::Page(_) if self.page_orphaned(shows).is_some() => {
                                let tool = self.page_orphaned(shows).unwrap_or_default();
                                div()
                                    .size_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .px(px(24.))
                                    .bg(gpui::rgb(t.column))
                                    .font_family(crate::fonts::ui())
                                    .text_size(px(13.))
                                    .text_color(gpui::rgb(t.text_dim))
                                    .child(format!("This page is served by {tool}, which is not running. It comes back when {tool} starts again."))
                                    .into_any_element()
                            }
                            // a page that did not come: what was asked for and
                            // why, in the view's place (the view, hidden, still
                            // follows the window's name and its Get)
                            Body::Page(apex_core::Source::Url) if self.webs.failure(shows).is_some() => {
                                let me2 = me.clone();
                                let follow = canvas(
                                    move |bounds, window, cx| {
                                        me2.update(cx, |acme, _| acme.web_place(shows, bounds, window));
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .size_full();
                                div().size_full().relative().bg(gpui::rgb(t.column)).child(follow).children(self.web_failure(shows, cx)).into_any_element()
                            }
                            Body::Page(apex_core::Source::Url) | Body::Page(apex_core::Source::Buffer(_)) => {
                                // the native view goes where this canvas lands;
                                // over it the pointer is the page's own (a style
                                // whose cursor sets nothing, the innermost hitbox's
                                // style winning), so links get the hand
                                // (a page that is a face has a view of its own,
                                // apart from its window's own body's)
                                webs_shown.insert(shows);
                                let me2 = me.clone();
                                // the paper under the view: what shows while an
                                // overlay (the picker, the finder, the tools
                                // menu) has the native view hidden, else the
                                // root's black would
                                let paper = if matches!(pane.body, Body::Page(apex_core::Source::Buffer(_))) { t.body_bg } else { t.column };
                                // acme's scrollbar in a lane down the page's
                                // left, under the handle, as a text's is down
                                // its text's (WEB.md §2.2): the outline's stops
                                // down it (`outline`)
                                let me_bar = me.clone();
                                let bar = canvas(
                                    move |bounds, window, cx| {
                                        me_bar.update(cx, |acme, _| {
                                            acme.web_bars.insert(shows, bounds);
                                            let (t0, t1) = acme.webs.thumb(shows);
                                            let (used, again) = acme.scroller(shows.view(), (t0 * 1e6) as u64);
                                            let open = acme.lane_open(shows.view()) || acme.outline.open == Some(shows);
                                            // the outline's marks, kept between its changes
                                            let stops = acme.lane_marks(shows, f32::from(bounds.size.height));
                                            let chosen = acme.lane_chosen(shows);
                                            // the places its Look's word is, as it said them
                                            // (none in a quiet window: `Acme::hushed`)
                                            let (ticks, here) = if acme.hushed(shows) { Default::default() } else { acme.webs.look_ticks(shows, f32::from(bounds.size.height), window.scale_factor()) };
                                            (t0, t1, used || open, open, again, stops, chosen, ticks, here)
                                        })
                                    },
                                    move |bounds, (t0, t1, used, aimed, again, stops, chosen, ticks, here), window, _| {
                                        lane::paint_lane(window, bounds, lane::Lane { ground: paper, s0: t0, s1: t1, used, aimed, ticks: &ticks, here, marks: stops.as_deref(), chosen });
                                        if let Some(at) = again {
                                            text_element::draw_again_at(window, at);
                                        }
                                    },
                                )
                                .flex_none()
                                .w(px(text_element::LANE))
                                .h_full();
                                div()
                                    .size_full()
                                    .flex()
                                    .flex_row()
                                    .bg(gpui::rgb(paper))
                                    .child(bar)
                                    // in by the key ring's width at the right and
                                    // foot, which the native view would cover
                                    .child(
                                        div().flex_1().h_full().pr(px(crate::web::PAGE_INSET)).pb(px(crate::web::PAGE_INSET)).cursor(cursor::NATIVE_CURSOR).child(
                                            canvas(
                                                move |bounds, window, cx| {
                                                    me2.update(cx, |acme, _| {
                                                        acme.web_place(shows, bounds, window);
                                                    });
                                                },
                                                |_, _, _, _| {},
                                            )
                                            .size_full(),
                                        ),
                                    )
                                    .into_any_element()
                            }
                        };
                        // the arrow over text and terminals, and down the
                        // scrollbar; a page keeps its own pointer
                        let body = if matches!(pane.body, Body::Page(apex_core::Source::Url) | Body::Page(apex_core::Source::Buffer(_))) {
                            at(bx, s.body.y0, bw, bh, body).child(lane(None, hold(CursorStyle::Arrow)))
                        } else if matches!(pane.body, Body::Term(_)) {
                            at(bx, s.body.y0, bw, bh, body).cursor(hold(CursorStyle::Arrow))
                        } else {
                            at(bx, s.body.y0, bw, bh, body).cursor(hold(CursorStyle::Arrow)).child(lane(None, hold(CursorStyle::Arrow)))
                        };
                        area = area.child(body);
                        // the band a terminal's or a page's box stands in: the
                        // body's paper, the box afloat on it, the card's foot
                        // corners its own
                        if banded && foot > 0 {
                            // the paper of what is over it: a page from the web's own
                            let paper = if pane.body == Body::Page(apex_core::Source::Url) { t.column } else { t.body_bg };
                            let band = div().size_full().bg(gpui::rgb(paper)).rounded_bl(px(text_element::CARD_RADIUS)).rounded_br(px(text_element::CARD_RADIUS));
                            area = area.child(at(bx, s.body.y0 + bh, bw, foot, band.into_any_element()));
                        }
                        // a conversation scrolled up from its end: the pill back to
                        // it, in the middle over its foot (over the strip, where
                        // there is one), on top of the text and under nothing
                        if let Some(pill) = self.end_pill(shows, cx) {
                            const PILL: i32 = 30;
                            let y = s.body.y0 + bh - if banded { 0 } else { foot } - PILL - 10;
                            // (its row a little taller than it: room for its shadow
                            // and the dot at its corner, which reach past it)
                            if y > s.body.y0 {
                                area = area.child(at(bx, y - 6, bw, PILL + 12, pill.into_any_element()));
                            }
                        }
                        if let Some(f) = float_el {
                            area = area.child(f);
                        }
                    }
                }
            }
            for r in rings {
                area = area.child(r);
            }
            self.bunnies = bunnies;
            // a window just taken by reference (⌘⇧C with nothing selected in
            // it): all of it pulses, tag and body (`shimmer`)
            if let Some((w, t)) = self.copied.and_then(|c| match c.at {
                shimmer::Where::Bar(w) => shimmer::phase(c.since.elapsed()).map(|t| (w, t)),
                _ => None,
            }) {
                if let Some(s) = l.slot(w) {
                    let pulse = gpui::canvas(|_, _, _| {}, move |b, _, window, _| {
                        shimmer::paint(window, &[b], t);
                        window.request_animation_frame();
                    })
                    .size_full();
                    area = area.child(at(s.r.x0, s.r.y0, s.r.dx(), s.r.dy(), pulse.into_any_element()));
                }
            }
            // the lines between the windows in a column, as between columns:
            // a drag of one makes the windows above and below taller and
            // shorter (a window's box moves it too, and more)
            for (ci, col) in l.cols.iter().enumerate() {
                if !l.shows(ci) || l.full.is_some() || col.full.is_some() || apex_core::tiling::is_strip(col.r) {
                    continue;
                }
                for s in col.wins.iter().skip(1) {
                    let w = s.window;
                    let edge = div().size_full().cursor(hold(CursorStyle::ResizeUpDown)).on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| this.press_win_edge(w, e.position, e.click_count, cx)),
                    );
                    area = area.child(at(s.r.x0, s.r.y0 - 6, s.r.dx(), 7, edge.into_any_element()));
                }
            }
            // the lines between the columns: a drag of one makes the columns
            // on either side wider and narrower (the column's box moves it
            // too, and more)
            for (ci, col) in l.cols.iter().enumerate() {
                if ci == 0 || !l.shows(ci) || l.full.is_some() {
                    continue;
                }
                let c = col.id;
                let edge = div().size_full().cursor(hold(CursorStyle::ResizeLeftRight)).on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| this.press_edge(c, e.position, e.click_count, cx)),
                );
                area = area.child(at(col.r.x0 - 6, col.r.y0, 7, col.r.dy(), edge.into_any_element()));
            }
            // where what is held would land: shaded, as Manifold shows where
            // a dragged sheet would go. Over a page, holes along its edges
            // only, so the outline shows and the page stays (its shade does
            // not reach the page)
            if let Some(r) = self.drag_preview() {
                let edge = |d: gpui::Div| d.absolute().child(self.web_cut_by(px(1.)));
                let shade = div()
                    .size_full()
                    .rounded(px(6.))
                    .bg(gpui::Hsla::from(gpui::rgb(t.accent)).opacity(0.12))
                    .border_2()
                    .border_color(gpui::Hsla::from(gpui::rgb(t.accent)).opacity(0.6))
                    // (4 wide, from 2 outside: the border, whether placed
                    // inside it or not)
                    .child(edge(div().top(px(-2.)).left(px(-2.)).right(px(-2.)).h(px(4.))))
                    .child(edge(div().bottom(px(-2.)).left(px(-2.)).right(px(-2.)).h(px(4.))))
                    .child(edge(div().top(px(-2.)).bottom(px(-2.)).left(px(-2.)).w(px(4.))))
                    .child(edge(div().top(px(-2.)).bottom(px(-2.)).right(px(-2.)).w(px(4.))));
                area = area.child(at(r.x0, r.y0, r.dx(), r.dy(), shade.into_any_element()));
            }
            // a strip under the pointer: its column, live, beside it
            if let Some(s) = self.strip_slice(&l, cx) {
                area = area.child(s);
            }
            // errors just written, by their columns' feet
            for toast in self.toasts_overlay(&l, cx) {
                area = area.child(toast);
            }
            // a blank page just made: its address to be typed, at once
            let blank = self.node.state.windows.iter().find(|(w, win)| win.showing().body == Body::Page(apex_core::Source::Url) && !self.url_asked.contains(*w) && self.node.window_path(**w).is_empty()).map(|(w, _)| *w);
            if let Some(w) = blank {
                self.url_asked.insert(w);
                self.url_edit_start(w, cx);
            }
            // the B4 menu: fading in as it opens; let go, the choice blinking
            // and then the whole fading out (`menu.rs`) -- but a place gone
            // to, which B3 marks with nothing, the fade alone, as quick as in
            // (the clock B2's ran text goes by too, `app::RAN`)
            const MENU_IN: f32 = 90.;
            const BLINK: (f32, f32) = (app::RAN.0, app::RAN.1);
            const MENU_OUT: (f32, f32) = (app::RAN.2, app::RAN.3);
            if let Some(m) = &self.menu {
                let ms = self.menu_opened.map_or(MENU_IN, |t| t.elapsed().as_secs_f32() * 1000.);
                if ms < MENU_IN {
                    window.request_animation_frame();
                }
                area = area.child(menu_element(m, self.overlay_mark(), (ms / MENU_IN).clamp(0., 1.), false));
            } else if let Some((m, at, chosen)) = &self.menu_closing {
                let ms = at.elapsed().as_secs_f32() * 1000.;
                let went = m.chosen().is_some_and(|i| i.go);
                let (start, end) = match (*chosen, went) {
                    (_, true) => (0., MENU_IN),
                    (true, _) => MENU_OUT,
                    _ => (0., MENU_OUT.1),
                };
                if ms < end {
                    window.request_animation_frame();
                    let blink_off = *chosen && !went && ms >= BLINK.0 && ms < BLINK.1;
                    let opacity = 1. - ((ms - start) / (end - start)).clamp(0., 1.);
                    area = area.child(menu_element(m, gpui::div().into_any_element(), opacity, blink_off));
                }
            }
            // (a page's view lives while its body does: a face's hidden under
            // another, and there, as it was left, when it shows again)
            let node = &self.node;
            self.webs.settle(&webs_shown, |at| node.pane(at).is_some());
            // (and a file shown as itself is read while it is drawn)
            let drawn = std::mem::take(&mut *self.media_drawn.borrow_mut());
            self.medias.borrow_mut().keep(&drawn);
            let pdfs_shown = std::mem::take(&mut *self.pdf_drawn.borrow_mut());
            let node = &self.node;
            self.pdfs.settle(&pdfs_shown, |at| node.pane(at).is_some());
            self.image_zoom.borrow_mut().retain(|at, _| node.pane(*at).is_some());
            let mut medias = self.medias.borrow_mut();
            self.svgs.borrow_mut().retain(|b, (_, p)| {
                let keep = node.state.buffers.contains_key(b);
                if let (false, Some(p)) = (keep, p) {
                    medias.let_go(p.image.clone());
                }
                keep
            });
            // (images shown no more: their textures go)
            let dropped = medias.take_dropped();
            drop(medias);
            for image in dropped {
                cx.drop_image(image, Some(window));
            }
            self.pictures.settle();
            let root = root.child(area);
            let root = root.child(self.title_bar(&me, window, cx));
            // what a click with ⌘ or ⌥ held would do, by its pill
            let root = root.children(self.hint_says_element(vp));
            // where this window stands, when it does not lead: what it means
            // and what to do (`standing`)
            let root = root.children(self.standing_banner(cx));
            let root = match outgoing {
                Some(o) => root.child(o),
                None => root,
            };
            let root = match self.selector_panel(cx) {
                Some(panel) => root.child(panel),
                None => root,
            };
            let root = match self.finder_panel(cx) {
                Some(panel) => root.child(panel),
                None => root,
            };
            let root = match self.quick_panel(cx) {
                Some(panel) => root.child(panel),
                None => root,
            };
            let root = match self.commands_panel(cx) {
                Some(panel) => root.child(panel),
                None => root,
            };
            // ^F's list under the caret
            let root = match self.completion_panel(cx) {
                Some(panel) => root.child(panel),
                None => root,
            };
            // a tag's path or label being typed, and the path's picker
            let root = root.children(self.tag_overlays(window, cx));
            // a process's card, under its pill
            let root = root.children(self.proc_card());
            // a page's outline, out beside its scrollbar (gone once a row
            // sent from it has blinked)
            self.outline_settle(window);
            let root = root.children(self.outline_panel(cx));
            // a window held while a drop goes to the host: how far it has got
            let root = root.children(self.held_panels(window, cx));
            // the title bar's crumbs' folders
            let root = root.children(self.cwd_panel(cx));
            let root = root.children(self.web_panel(cx));
            // the overview (⌘⇧\), over everything
            let root = match self.overview_overlay(window, cx) {
                Some(o) => root.child(gpui::deferred(o).with_priority(3)),
                None => root,
            };
            // a session's row under the pointer in the sidebar: its card;
            // a window's row the pointer rests on: its card
            let root = match self.session_hover(cx) {
                Some(p) => root.child(gpui::deferred(p).with_priority(3)),
                None => root,
            };
            let root = match self.window_preview() {
                Some(p) => root.child(gpui::deferred(p).with_priority(3)),
                None => root,
            };
            // ctrl-tab's cards, control held
            let root = match self.switcher_overlay(window, cx) {
                Some(c) => root.child(gpui::deferred(c).with_priority(3)),
                None => root,
            };
            let holes = self.overlay_bounds.clone();
            let cuts = self.web_cuts.clone();
            let me3 = me.clone();
            let cutter = gpui::deferred(
                div().absolute().top(px(0.)).left(px(0.)).w(px(0.)).h(px(0.)).child(canvas(
                    move |_, _, cx| {
                        let holes: Vec<(Bounds<gpui::Pixels>, gpui::Pixels)> = holes.borrow().iter().chain(cuts.borrow().iter()).copied().collect();
                        me3.update(cx, |acme, _| {
                            acme.webs.set_holes(&holes);
                            // the pages go quiet with the rest while the
                            // picker or the finder has the window; a page
                            // held while a drop goes, by itself
                            let dialog = acme.selector.is_some() || acme.finder.is_some() || acme.commands.is_some();
                            let held = acme.held_veils();
                            acme.webs.set_veils(|at| if dialog { Some(shell::veil()) } else { held.get(&at.window).copied() });
                        });
                    },
                    |_, _, _, _| {},
                )),
            )
            .with_priority(3);
            // a button held from a press in the window: the pointer is still
            // followed off it, as X's implicit grab (and AppKit's drag) keep
            // sending the moves, so a sweep goes on scrolling and tracking
            // there. The root's on_mouse_move sees only moves over it
            let me4 = me.clone();
            let follow = div().absolute().top(px(0.)).left(px(0.)).w(px(0.)).h(px(0.)).child(canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    let me = me4.clone();
                    window.on_mouse_event(move |e: &gpui::MouseMoveEvent, phase, window, cx| {
                        let vp = window.viewport_size();
                        let p = e.position;
                        let inside = p.x >= px(0.) && p.y >= px(0.) && p.x < vp.width && p.y < vp.height;
                        if phase != gpui::DispatchPhase::Bubble || inside || e.pressed_button.is_none() {
                            return;
                        }
                        me.update(cx, |acme, cx| acme.mouse_move(e, window, cx));
                    });
                },
            ));
            root.child(follow).child(cutter).into_any_element()
        })
    }
}

/// Where a window's session lives.
#[derive(Clone, Debug)]
enum Target {
    /// The server in this process, the old prototype's way.
    Local(Vec<String>),
    /// A session URL: `local:///name` here, or through a provider.
    Url { url: SessionUrl, files: Vec<String> },
    /// Through an arbitrary command's stdin/stdout.
    Via { cmd: String, session: String, files: Vec<String> },
    /// Nothing reopened (`shell::reopen_refused`): a window on no
    /// session, saying why, the picker up to choose one.
    Choose(String),
}

/// `--geometry WxH[±X±Y]`: the window's size in pixels, optionally
/// where its top left corner goes; without a position the window is
/// centered. X11's geometry, minus the sign on the size.
fn parse_geometry(g: &str) -> Option<(f32, f32, Option<(f32, f32)>)> {
    let (size, pos) = match g.find(['+', '-']) {
        Some(i) => (&g[..i], Some(&g[i..])),
        None => (g, None),
    };
    let (w, h) = size.split_once('x')?;
    let (w, h) = (w.parse().ok()?, h.parse().ok()?);
    if w <= 0. || h <= 0. {
        return None;
    }
    let pos = match pos {
        Some(p) => {
            let (x, p) = signed(p)?;
            let (y, p) = signed(p)?;
            if !p.is_empty() {
                return None;
            }
            Some((x, y))
        }
        None => None,
    };
    Some((w, h, pos))
}

/// A signed number at the front of the string, and what is left after
/// it: a sign, then digits, up to the next sign or the end.
fn signed(s: &str) -> Option<(f32, &str)> {
    if s.is_empty() {
        return None;
    }
    let end = match s[1..].find(['+', '-']) {
        Some(i) => i + 1,
        None => s.len(),
    };
    let (n, rest) = s.split_at(end);
    Some((n.parse().ok()?, rest))
}

fn main() {
    let mut files: Vec<String> = Vec::new();
    let mut local = false;
    let mut socket: Option<std::path::PathBuf> = None;
    let mut via: Option<String> = None;
    let mut remote: Option<String> = None;
    let mut url: Option<String> = None;
    let mut session: Option<String> = None;
    let mut geometry = None;
    let mut fontsize: Option<i8> = None;
    let mut args = std::env::args().skip(1).peekable();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--local" => local = true,
            "--attach" => {
                socket = Some(match args.peek() {
                    Some(p) if p.ends_with(".sock") => std::path::PathBuf::from(args.next().unwrap()),
                    _ => apex_server::daemon::default_socket(),
                });
            }
            "--via" => via = Some(args.next().expect("--via CMD")),
            "--remote" | "--ssh" => remote = Some(args.next().expect("--remote DESTINATION")),
            "--url" => url = Some(args.next().expect("--url URL")),
            "--session" => session = Some(args.next().expect("--session NAME")),
            "--geometry" => geometry = parse_geometry(args.next().expect("--geometry WxH").as_str()),
            "--fontsize" => fontsize = args.next().and_then(|s| s.parse().ok()),
            // Finder passes this when launching a bundle
            a if a.starts_with("-psn_") => {}
            _ => files.push(a),
        }
    }
    if let Some(p) = &socket {
        std::env::set_var("APEX_SOCKET", p);
    }
    let socket = socket.unwrap_or_else(apex_server::daemon::default_socket);

    // from the Finder we start with LaunchServices' bare environment
    let adopted = shell::adopt_login_shell_environment();
    if std::env::var_os("APEX_DEBUG_ENV").is_some() {
        eprintln!("apex-ui: adopted from the login shell: {adopted:?}; PATH={}", std::env::var("PATH").unwrap_or_default());
    }
    // what the Mac hands the app to open -- an apex:// address, a file,
    // a folder (`opens`) -- from before the launch is over: kept, and
    // the window told to take it
    let app = gpui_platform::application();
    app.on_open_urls(opens::arrived);
    let mut arrivals = opens::arrivals();
    app.run(move |cx: &mut App| {
        cx.spawn(async move |cx| {
            use futures::StreamExt;
            while arrivals.next().await.is_some() {
                let _ = cx.update(|cx| {
                    cx.activate(true);
                    for w in cx.windows() {
                        if let Some(h) = w.downcast::<Acme>() {
                            let _ = h.update(cx, |_, _, cx| cx.notify());
                        }
                    }
                });
            }
        })
        .detach();
        attention::dock_icon();
        notify::install();
        cursor::install();
        // images dragged in with no file behind them (`dragdata`)
        dragdata::install();
        text_element::install_symbols();
        fonts::load();
        if let Some(n) = fontsize {
            fonts::set_step(n);
        }
        fonts::install(cx);
        pool::Pool::install(cx);
        theme::load();
        cx.set_menus(shell::menus());
        // the View menu: the theme, the choice marked in the menu
        cx.on_action(|_: &shell::ToggleSidebar, cx| shell::toggle_sidebar(cx));
        // ⌘,: Settings, a window of the app's, whichever window has the keys
        cx.on_action(|_: &shell::Settings, cx| settings::open(cx));
        cx.on_action(|_: &shell::FontBigger, cx| shell::zoom_or_resize(1, cx));
        cx.on_action(|_: &shell::FontSmaller, cx| shell::zoom_or_resize(-1, cx));
        cx.on_action(|_: &shell::FontActual, cx| shell::zoom_or_resize(0, cx));
        let keys = shell::bindings(cx);
        cx.bind_keys(keys);
        // every key, before it is a binding's or a text's: the trackpad's
        // chord hears of it (`Acme::key_before`), since ⌘C pressed with
        // the finger still down is an action's and no `key_down` sees it
        cx.intercept_keystrokes(|e, window, cx| {
            if let Some(Some(acme)) = window.root::<Acme>() {
                acme.update(cx, |acme, cx| acme.key_before(&e.keystroke, cx));
            }
        })
        .detach();
        cx.on_action(|_: &shell::Quit, cx| {
            // the action arrives while the focused window is mid-update,
            // where it cannot be read: everything here waits for that
            cx.defer(|cx| {
                // the windows as they are now come back next time
                shell::save_open(cx);
                shell::QUITTING.store(true, std::sync::atomic::Ordering::Relaxed);
                shell::settled();
                // every link ends before we do: the bridges go with us, and
                // the daemons see the attachments leave
                for w in cx.windows() {
                    if let Some(h) = w.downcast::<Acme>() {
                        let _ = h.update(cx, |acme, _, _| acme.close_link());
                    }
                }
                pool::Pool::close_all(cx);
                cx.quit();
            });
        });
        cx.on_action(|_: &shell::HideApp, cx| cx.hide());
        cx.on_action(|_: &shell::InstallCli, cx| {
            let msg = match shell::install_cli() {
                Ok(where_) => format!("apex command installed: {where_}\n"),
                Err(e) => format!("apex command not installed: {e}\n"),
            };
            eprint!("{msg}");
            if let Some(h) = cx.active_window().and_then(|w| w.downcast::<Acme>()) {
                let _ = h.update(cx, |acme, _, cx| {
                    acme.notice(&msg);
                    cx.notify();
                });
            }
        });
        let default = || session.clone().unwrap_or_else(|| apex_server::providers::DEFAULT_SESSION.to_string());
        // reopening nothing, when macOS says so or the last launch died
        // before it settled; then this launch is marked until it has
        let refused = shell::reopen_refused();
        if let Some(why) = &refused {
            shell::log_line(why);
        }
        shell::launching();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(15)).await;
            shell::settled();
        })
        .detach();
        // apex has one window; everything else it has open is a tab in it
        let mut stale: Option<String> = None;
        let (target, frame): (Target, Option<WindowBounds>) = if local {
            (Target::Local(files.clone()), None)
        } else if let Some(cmd) = via.clone() {
            (Target::Via { cmd, session: default(), files: files.clone() }, None)
        } else if let Some(u) = url.clone() {
            match SessionUrl::parse(&u) {
                Some(url) => (Target::Url { url, files: files.clone() }, None),
                None => {
                    eprintln!("apex-ui: bad session URL {u:?}");
                    std::process::exit(2);
                }
            }
        } else if let Some(dest) = remote.clone() {
            let d = apex_server::providers::Dest::parse(&dest);
            (Target::Url { url: SessionUrl { provider: d.provider, arg: d.name, session: default(), id: None }, files: files.clone() }, None)
        } else {
            match shell::ensure_daemon(&socket) {
                Ok(()) => {}
                // a daemon of another version: the window opens, says so
                // and offers to restart it
                Err(e) if e.kind() == std::io::ErrorKind::Unsupported => {
                    shell::log_line(&format!("the daemon: {e}"));
                    stale = Some(e.to_string());
                }
                // no daemon to be had (it will not start, its socket's
                // directory cannot be made): the window opens all the
                // same, on a page that says why and offers to try again
                // -- opened from the Finder, a line on stderr and gone is
                // an app that does nothing
                Err(e) => {
                    eprintln!("apex-ui: {e}");
                    shell::log_line(&format!("the daemon: {e}"));
                }
            }
            match &session {
                Some(s) => (Target::Url { url: SessionUrl::local(s), files: files.clone() }, None),
                None if refused.is_some() => (Target::Choose(refused.clone().unwrap_or_default()), None),
                None => {
                    // (no daemon to ask which: the default one, whose
                    // window says what is wrong)
                    let (url, frame) = shell::plan(&socket).unwrap_or_else(|e| {
                        eprintln!("apex-ui: {e}");
                        shell::log_line(&format!("no session to open: {e}"));
                        (SessionUrl::local(&default()), None)
                    });
                    (Target::Url { url, files: files.clone() }, frame)
                }
            }
        };
        // a session elsewhere is attached once its window is open, so the
        // link that lands has a window to land in
        let start = match &target {
            Target::Url { url, files } if !url.is_local() => Some(files.clone()),
            _ => None,
        };
        // --geometry wins over the frame remembered from last time,
        // wherever else it came from
        let frame = geometry
            .map(|(w, h, at)| match at {
                Some((x, y)) => WindowBounds::Windowed(Bounds {
                    origin: point(px(x), px(y)),
                    size: size(px(w), px(h)),
                }),
                None => WindowBounds::Windowed(Bounds::centered(None, size(px(w), px(h)), cx)),
            })
            .or(frame);
        let choosing = matches!(target, Target::Choose(_));
        // last time in apex's full screen: into it again once open, the
        // frame remembered the one to come back to
        let own_full = geometry.is_none() && session.is_none() && shell::remembered().first().is_some_and(|r| r.own_full);
        let opening = open_window(cx, target, frame);
        // what follows waits for the window: it is opened in a turn of
        // gpui's own
        cx.spawn(async move |cx| {
            let opened = opening.await;
            cx.update(move |cx| {
                if let (true, Some(h)) = (own_full, opened) {
                    cx.defer(move |cx| {
                        let _ = h.update(cx, |acme, window, cx| {
                            if !window.is_simple_fullscreen() {
                                crate::fullscreen::toggle(acme, window);
                                cx.notify();
                            }
                        });
                    });
                }
                if let (true, Some(h)) = (choosing, opened) {
                    let _ = h.update(cx, |acme, _, cx| acme.open_selector(cx));
                }
                if let (Some(why), Some(h)) = (stale.take(), opened) {
                    let _ = h.update(cx, |acme, window, cx| acme.offer_restart(&why, window, cx));
                }
                if let Some(files) = start {
                    if let Some(tab) = opened.and_then(|h| h.read(cx).ok().map(|a| a.tab)) {
                        pool::Pool::start(cx, tab, pool::Why::Attaching, false, files);
                    }
                }
                shell::save_open(cx);
                // the tabs of last time, attached again in the background and
                // parked -- unless nothing is to be reopened: they wait in the bar
                if !choosing {
                    pool::Pool::restore(cx);
                }
                // the pointer goes while text is typed, and only then: not for a
                // key that does something (gpui's default), which a tab switch is
                cx.set_cursor_hide_mode(gpui::CursorHideMode::OnTyping);
                cx.activate(true);
            });
        })
        .detach();
        // quitting from the Dock or by AppleScript does not run our Quit
        // action: remember the windows before they close on the way out
        cx.on_app_quit(|cx| {
            shell::save_open(cx);
            shell::QUITTING.store(true, std::sync::atomic::Ordering::Relaxed);
                shell::settled();
            // what was sent last is written before the threads that
            // write it end with the app (`remote::Outbound`)
            apex_server::remote::settle_writes(std::time::Duration::from_millis(500));
            gpui::Task::ready(())
        })
        .detach();
        cx.on_window_closed(|cx, _| {
            shell::save_open(cx);
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
    });
}

/// The window. apex has one, on a session, with the rest of what it has
/// open as tabs in it. gpui opens a window in a turn of its own, so
/// this is the window once it is: a task to wait for, and to keep until
/// then (dropped, the window is not opened).
fn open_window(cx: &mut App, target: Target, frame: Option<WindowBounds>) -> gpui::Task<Option<gpui::WindowHandle<Acme>>> {
    let bounds = frame.unwrap_or_else(|| WindowBounds::Windowed(Bounds::centered(None, size(px(1100.), px(760.)), cx)));
    let title = match &target {
        Target::Local(_) | Target::Choose(_) => "apex".to_string(),
        Target::Url { url, .. } => Acme::title(url),
        Target::Via { cmd, session, .. } => format!("{session} via {} — apex", cmd.split_whitespace().nth(1).unwrap_or(cmd)),
    };
    let opened = cx.open_window(
        WindowOptions {
            window_bounds: Some(bounds),
            titlebar: Some(TitlebarOptions {
                title: Some(title.into()),
                appears_transparent: true,
                // the lights on the bar's centre line, LIGHTS_X in: the
                // sidebar's card goes round them as far from them above as
                // beside them (`card_top`, `card_radius`)
                traffic_light_position: Some(gpui::point(px(LIGHTS_X), px(main_lights_y()))),
            }),
            // the title bar is ours: AppKit must not take a drag there as a
            // window move (a tab dragged reorders the tabs); the strip's
            // own handler moves the window (`start_window_move`)
            app_owns_titlebar_drag: true,
            ..Default::default()
        },
        move |window, cx| {
            let view = cx.new(|cx| match target {
                Target::Local(files) => {
                    let (mut acme, mut rx) = Acme::new(cx, files);
                    acme.tab = pool::Pool::open(cx, &acme.url.clone());
                    cx.spawn(async move |this, cx| {
                        use futures::StreamExt;
                        while let Some(ev) = rx.next().await {
                            let r = this.update(cx, |acme: &mut Acme, cx| {
                                acme.pump(ev);
                                cx.notify();
                            });
                            if r.is_err() {
                                break;
                            }
                        }
                    })
                    .detach();
                    acme
                }
                Target::Url { .. } | Target::Via { .. } | Target::Choose(_) => {
                    // the reader thread pokes this channel; the task polls
                    // the link on the UI thread
                    let (wake_tx, mut wake_rx) = futures::channel::mpsc::unbounded::<()>();
                    let wake: apex_server::remote::Wake = std::sync::Arc::new(move || {
                        let _ = wake_tx.unbounded_send(());
                    });
                    let acme = match target {
                        Target::Via { cmd, session, files } => match Acme::attach_via(cx, &cmd, &session, files, wake.clone()) {
                            Ok(a) => a,
                            Err(e) => {
                                eprintln!("apex-ui: attach via {cmd}: {e}");
                                std::process::exit(1);
                            }
                        },
                        Target::Choose(why) => {
                            // on no session: the default's tab, not attached
                            let url = SessionUrl::local(apex_server::providers::DEFAULT_SESSION);
                            let mut a = offline_window(cx, &url, Vec::new(), wake.clone());
                            a.choosing = true;
                            a.wait(&why);
                            a
                        }
                        Target::Url { url, .. } if !url.is_local() => {
                            // a session elsewhere: the window opens now on a
                            // blank page and says so, and the pool makes the
                            // link (a binary to upload, a daemon to start
                            // there) as it makes every other -- `start`, once
                            // this window is open and can be found waiting
                            let mut a = offline_window(cx, &url, Vec::new(), wake.clone());
                            a.wait(&pool::Why::Attaching.sentence(&url));
                            a
                        }
                        Target::Url { url, files } => match Acme::attach(cx, &url, files.clone(), wake.clone()) {
                            Ok(a) => a,
                            Err(e) => offline(cx, &url, files, wake.clone(), &e),
                        },
                        Target::Local(_) => unreachable!(),
                    };
                    cx.spawn_in(window, async move |this, cx| {
                        use futures::StreamExt;
                        while wake_rx.next().await.is_some() {
                            let r = this.update_in(cx, |acme: &mut Acme, window, cx| {
                                if !acme.poll_remote(cx) {
                                    eprintln!("apex-ui: server went away");
                                }
                                // a place in another session, from a tool or
                                // a Back: switched here, drawn or not
                                if let Some(loc) = acme.pending_switch.take() {
                                    acme.switch_for(loc, window, cx);
                                }
                                if acme.connected {
                                    pool::Pool::note_open(cx, acme.tab, &acme.url.clone());
                                }
                                // settled here, unless ctrl-tab is passing
                                // through -- a tab still connecting too: it is
                                // where the user went, and ctrl-tab comes back
                                if acme.switcher.is_none() {
                                    pool::Pool::note_settled(cx, acme.tab);
                                }
                                acme.settle_snarf(cx);
                                if acme.leave_requested {
                                    acme.leave(window, cx);
                                }
                                if acme.close_requested {
                                    acme.close_now(cx);
                                }
                                cx.notify();
                            });
                            if r.is_err() {
                                break;
                            }
                        }
                    })
                    .detach();
                    acme
                }
            });
            let focus = view.read(cx).focus.clone();
            window.focus(&focus, cx);
            // the system's appearance, for the System theme: as it is now,
            // and as it changes
            // (the window's link was made before the appearance was known,
            // and told light's colours: told again now)
            let dark = matches!(window.appearance(), gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark);
            theme::set_system_dark(dark);
            if theme::mode() == theme::Mode::System && dark {
                shell::apply_theme(cx);
            }
            window.observe_window_appearance(|window, cx| {
                theme::set_system_dark(matches!(window.appearance(), gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark));
                shell::apply_theme(cx);
            }).detach();
            // back into this window (macOS's ⌘`, a click): the pointer
            // where it was
            view.update(cx, |_, cx| {
                cx.observe_window_activation(window, |acme: &mut Acme, window, cx| {
                    let active = window.is_window_active();
                    acme.window_activated(active, window, cx);
                    cx.notify();
                })
                .detach();
                // where the window is, remembered as it moves: after this
                // update, since save_open reads every window, this one too
                cx.observe_window_bounds(window, |_, _, cx| cx.defer(|cx| shell::save_open(cx))).detach();
            });
            view
        },
    );
    cx.spawn(async move |cx| {
        let h = match opened.await {
            Ok(h) => h,
            Err(e) => {
                eprintln!("apex-ui: open window: {e}");
                return None;
            }
        };
        // the red button too: the session stays, parked
        let _ = h.update(cx, |_, window, cx| {
            window.on_window_should_close(cx, move |_, cx| {
                let _ = h.update(cx, |acme, _, cx| acme.park_into_pool(cx));
                true
            });
        });
        Some(h)
    })
}

/// A window with nothing behind it when the local daemon cannot be
/// attached (another build, say): an in-process session showing the
/// error, pointed at `url` so Reconnect (⌘⇧R) tries again.
fn offline(cx: &mut gpui::Context<Acme>, url: &SessionUrl, files: Vec<String>, wake: apex_server::remote::Wake, e: &std::io::Error) -> Acme {
    eprintln!("apex-ui: attach {url}: {e}");
    let mut acme = offline_window(cx, url, files, wake);
    let msg = Acme::connect_error(url, e);
    acme.wait_failed(msg.trim_end());
    acme
}

/// An in-process window pointed at `url` but attached to nothing, that a
/// Reconnect or the picker attaches later.
fn offline_window(cx: &mut gpui::Context<Acme>, url: &SessionUrl, files: Vec<String>, wake: apex_server::remote::Wake) -> Acme {
    let (mut acme, mut rx) = Acme::new(cx, files);
    cx.spawn(async move |this, cx| {
        use futures::StreamExt;
        while let Some(ev) = rx.next().await {
            let r = this.update(cx, |acme: &mut Acme, cx| {
                acme.pump(ev);
                cx.notify();
            });
            if r.is_err() {
                break;
            }
        }
    })
    .detach();
    acme.url = url.clone();
    acme.session = url.session.clone();
    // its tab, which is the app's name for it however the attach goes
    acme.tab = pool::Pool::open(cx, url);
    acme.wake = Some(wake);
    acme.connected = false;
    // remembered like any window, on the session it is meant for
    acme.socket = Some(apex_server::daemon::default_socket());
    acme
}

/// How far in the window's buttons stand: the close button's left.
const LIGHTS_X: f32 = 14.;

/// How big a window's button is, as AppKit makes them (14 square on
/// macOS 26; asked, not assumed, as it has changed).
fn lights_size() -> f32 {
    static SIZE: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *SIZE.get_or_init(|| {
        use objc::runtime::Object;
        use objc::{class, msg_send, sel, sel_impl};
        #[repr(C)]
        #[derive(Clone, Copy)]
        struct Rect {
            x: f64,
            y: f64,
            w: f64,
            h: f64,
        }
        // NSWindowStyleMaskTitled | Closable | Miniaturizable | Resizable
        const MASK: u64 = 1 | 2 | 4 | 8;
        // SAFETY: a class method making a button not in any window, on the
        // main thread at launch; its frame read, then it goes
        unsafe {
            let b: *mut Object = msg_send![class!(NSWindow), standardWindowButton: 0u64 forStyleMask: MASK];
            if b.is_null() {
                return 14.;
            }
            let f: Rect = msg_send![b, frame];
            if f.h > 0. { f.h as f32 } else { 14. }
        }
    })
}

/// How far down the window's buttons stand on the title bar: centred on
/// it, as the sidebar's button and the top tag are.
pub(crate) fn main_lights_y() -> f32 {
    ((title_h() - lights_size()) / 2.).round()
}

/// The sidebar card's top: as far above the close button as its edge is
/// beside it (the card `sidebar::INSET` in from the window's side).
pub(crate) fn card_top() -> f32 {
    (main_lights_y() - (LIGHTS_X - sidebar::INSET)).max(2.)
}

/// The sidebar card's corners: round the window's buttons, the gap to
/// them and a button's half -- the corner and the close button one
/// curve, as a Mac sidebar's are.
pub(crate) fn card_radius() -> f32 {
    LIGHTS_X - sidebar::INSET + lights_size() / 2.
}

/// The title bar's height: a Mac title bar's with a toolbar's air, or the
/// top row's line and the border under it where that is taller. acme's
/// area starts below it (`Acme::top`); the window's buttons, the
/// sidebar's and the top tag are centred on it.
pub(crate) fn title_h() -> f32 {
    (f32::from(text_element::tag_line_height()) + apex_core::tiling::BORDER as f32).max(38.)
}

impl app::Acme {
    /// The title bar's height in this window: in apex's full screen on a
    /// screen with a notch, the band beside it (`fullscreen::Band`); else
    /// `title_h`.
    pub(crate) fn bar_h(&self) -> f32 {
        self.band.map_or_else(title_h, |b| b.h)
    }
}

/// The least room an empty column shows its hint in.
const EMPTY_W: i32 = 200;
const EMPTY_H: i32 = 142;

/// An empty column's hint, in the middle of it: the ways to put something
/// there, each key (or command) and what it does, faint -- in the
/// interface's face, as the sidebar's, not the text's.
fn empty_column(t: &theme::Theme, bunny: bool) -> gpui::AnyElement {
    use gpui::{div, prelude::*, px};
    // (the secondary ink, whole: faded further it was under 3:1, and a
    // hint not read is no hint; Acme's black, faded as it was)
    let (strong, weak) = if theme::palette() == theme::Palette::Acme { (0.75, 0.55) } else { (1., 1.) };
    let ink = gpui::Hsla::from(gpui::rgb(t.text_dim)).opacity(strong);
    let faint = gpui::Hsla::from(gpui::rgb(t.text_dim)).opacity(weak);
    let row = |key: &'static str, what: &'static str| {
        div()
            .flex()
            .flex_row()
            .gap(px(10.))
            .child(div().w(px(84.)).flex_none().text_right().font_weight(crate::fonts::weight(gpui::FontWeight::MEDIUM)).text_color(ink).child(key))
            .child(div().flex_none().text_color(faint).child(what))
    };
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .flex_col()
        .gap(px(22.))
        .when(bunny, |d| d.child(crate::bunny::bunny(text_element::ground(t), t.text)))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .font_family(crate::fonts::ui())
                .text_size(px(12.5))
                .child(row("⌘O", "open a file"))
                .child(row("⌘⇧A", "go to a window"))
                .child(row("⌘N", "a new window"))
                .child(row("⌥⌘N", "a terminal"))
                .child(row("⇧⌘N", "win, acme's shell"))
                .child(row("⌘P", "every command")),
        )
        .into_any_element()
}

/// How many rows an input box's `text` wraps to at `room` across, in
/// its window's face, as the text element will set it: each line at
/// least one, a tab as wide as the spaces it stands for.
fn input_rows(window: &mut gpui::Window, text: &str, mono: bool, room: gpui::Pixels) -> usize {
    let fs = text_element::font_for(mono);
    text.split('\n')
        .map(|line| {
            if line.is_empty() {
                return 1;
            }
            let line = line.replace('\t', "    ");
            let run = gpui::TextRun { len: line.len(), font: fs.font.clone(), color: gpui::black(), background_color: None, underline: None, strikethrough: None };
            window.text_system().shape_text(line.into(), fs.size, &[run], Some(room), None).map_or(1, |v| v.iter().map(|l| l.wrap_boundaries().len() + 1).sum::<usize>().max(1))
        })
        .sum()
}

/// Where the window's buttons end across the title bar, with air before
/// the sidebar's button after them.
const LIGHTS_W: f32 = 86.;
/// The sidebar's button in the title bar, across.
const TOGGLE_W: f32 = 24.;

/// The tools menu painted as the app's other menus are: a panel, its
/// hairline, corners and shadow; each row centred in the interface's
/// face, the one under the pointer in B2's colours (`Theme::sweep`, and
/// a bar of `exec_hl` at its left), as choosing it runs it -- or, a hit
/// list's, in B3's, as choosing it goes there, and these set from the
/// left, their chevrons in a line; and the
/// scrolling lane's thumb a slim scroller's. (The one chosen last is
/// where the menu opens, under the pointer: no mark says it.) Drawn at
/// `opacity`, and with no row highlighted while `blink_off`.
fn menu_element(m: &menu::Menu, mark: gpui::AnyElement, opacity: f32, blink_off: bool) -> gpui::AnyElement {
    use gpui::{div, px, rgb};
    let t = theme::theme();
    let fs = menu::face();
    let r = m.menur;
    // children are placed from the menu's corner, inside its hairline
    const EDGE: f32 = crate::shell::HAIRLINE;
    let mut el = crate::shell::popover()
        .absolute()
        .left(px(r.x0 as f32))
        .top(px(r.y0 as f32))
        .w(px(r.dx() as f32))
        .h(px(r.dy() as f32))
        .opacity(opacity)
        .font(fs.font.clone())
        .text_size(fs.size)
        .child(mark);
    for i in 0..m.nitemdrawn {
        let ir = m.item_rect(i);
        let at = (i + m.off) as usize;
        let Some(item) = m.items.get(at) else { continue };
        let hl = i == m.lasti && !blink_off;
        let row = div()
            .absolute()
            .left(px((ir.x0 - r.x0) as f32 - EDGE))
            .top(px((ir.y0 - r.y0) as f32 - EDGE))
            .w(px(ir.dx() as f32))
            .h(px(ir.dy() as f32))
            .rounded(px(crate::shell::POPOVER_ROW_R))
            .flex()
            .items_center()
            .gap(px(8.));
        let row = if item.go {
            let lead = div().flex_none().w(px(menu::CHEVRON_W as f32)).mr(px((menu::CHEVRON_GAP - 8) as f32)).children(item.icon.map(|i| icons::glyph(i, menu::CHEVRON_W as f32)));
            row.pl(px((menu::MARGIN - menu::INSET) as f32)).child(lead)
        } else {
            row.justify_center()
        };
        let act = if item.go { crate::shell::Act::Look } else { crate::shell::Act::Exec };
        let row = row.child(item.label().to_string()).children(item.note.clone().map(|n| div().text_color(crate::shell::palette_dim(hl, act)).child(n)));
        // the item under the pointer in B2's colours, as every list's
        // chosen row: running is what choosing does, or in B3's, going
        let row = if hl { crate::shell::chosen(row, true, act, crate::shell::BAR_INSET) } else { row.text_color(rgb(t.panel_text)) };
        // (nothing for it to do, under the pointer too)
        el = el.child(if item.dim { row.text_color(rgb(t.panel_dim)) } else { row });
    }
    if let Some(y) = m.rule() {
        el = el.child(div().absolute().left(px(m.textr.x0 as f32 - r.x0 as f32 - EDGE)).top(px((y - r.y0) as f32 - EDGE)).w(px(m.textr.dx() as f32)).h(px(EDGE)).bg(rgb(t.panel_border)));
    }
    if m.scrolling {
        let sr = m.scrollr;
        let th = m.thumb();
        el = el.child(
            div()
                .absolute()
                .left(px((sr.x0 - r.x0) as f32 - EDGE + 3.5))
                .top(px((th.y0 - r.y0) as f32 - EDGE))
                .w(px(5.))
                .h(px(th.dy() as f32))
                .rounded(px(2.5))
                .bg(rgb(t.panel_border)),
        );
    }
    el.into_any_element()
}

impl app::Acme {
    /// The title bar, as a Mac app's: the window's buttons (AppKit's, put
    /// there), the sidebar's button, a divider, and the top row -- acme's
    /// top tag, as editable as ever. Its bare parts move the window, and
    /// a double click there zooms it, as a title bar's do; past the top
    /// tag's text the tag's own click does (`mouse_down`).
    fn title_bar(&self, me: &gpui::Entity<app::Acme>, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> gpui::AnyElement {
        use gpui::{div, prelude::*, px, MouseButton};
        let t = theme::theme();
        let h = self.bar_h();
        let font = f32::from(text_element::tag_line_height());
        // the bar's bare stretches move the window, and a double-click
        // zooms it -- not in full screen, where it has the screen
        let fixed = self.fullscreen;
        let bare = |id: &'static str| {
            div().id(id).flex_none().h_full().on_mouse_down(MouseButton::Left, move |e: &gpui::MouseDownEvent, window, cx| {
                if fixed {
                } else if e.click_count == 2 {
                    window.zoom_window();
                } else {
                    window.start_window_move();
                }
                cx.stop_propagation();
            })
        };
        let side = self.sidebar_shown();
        // on the sidebar's card (its top, joined to the rest of it below
        // the bar) or on the bar's ground
        let under = if side { t.strip } else { text_element::ground(&t) };
        let toggle = div()
            .id("title-sidebar")
            .flex_none()
            .size(px(TOGGLE_W))
            .rounded(px(5.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_default()
            .hover(move |s| s.bg(gpui::rgb(theme::step(under, 1))))
            .relative()
            .child(sidebar::sidebar_glyph(t.text_dim))
            .children(sidebar::sidebar_badge(self.badge_shown.map(|b| b.2), under))
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                shell::toggle_sidebar(cx);
                cx.stop_propagation();
            });
        // the window's buttons' room; in full screen AppKit takes them
        // away, and the rest moves up to the edge
        let lights = if self.fullscreen { 8. } else { LIGHTS_W };
        // the session: its name (a click to rename it), the chevron for
        // the others, the mark of how its work stands -- not while
        // the sidebar is out, which says all that; then acme's top row,
        // and the stash's room at the right end
        // the session's host and directory, the crumbs to change it by;
        // its processes; the top row -- each as much as the room allows
        // (`titlefit`), fanning out under the pointer when short
        let fit = self.title_fit(window);
        let (path_fit, proc_fit) = (fit.path, fit.procs);
        let path = self.path_strip(path_fit, cx).map(|b| div().flex_shrink(1.).min_w(px(0.)).flex().flex_row().items_center().child(b).child(bare("title-gap3").w(px(3.))));
        let procs = self.procs_strip(proc_fit, window.viewport_size().width, cx);
        // (the arrow, and over a hint in the top row's text the hint's hand:
        // its badge is what says where a click there goes)
        let top_pointer = self.hint.filter(|h| h.0 == apex_core::ViewId::Top).and_then(|_| self.hint_hand()).unwrap_or(gpui::CursorStyle::Arrow);
        let top_row = || div().flex_1().min_w_0().h(px(font)).relative().child(text_element::TextElement { acme: me.clone(), view: apex_core::ViewId::Top }).cursor(top_pointer);
        // apex's full screen on a screen with a notch: the bar in the band
        // beside it, split round it -- nothing behind the camera; its parts
        // fill the left wing in order as far as they fit, the rest the
        // right (`choose_split`: `fit.left` of them on the left)
        let notch = self.band.and_then(|b| b.notch);
        let (path_here, path_right) = if fit.left >= 1 { (path, None) } else { (None, path) };
        let (procs_here, procs_right) = if fit.left >= 2 { (procs, None) } else { (None, procs) };
        let top_here = fit.left >= 3;
        let rest = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_row()
            .items_center()
            .border_b(px(0.5))
            .border_color(gpui::rgb(t.body_border))
            .when(!side, |d| d.child(bare("title-lights").w(px(lights))).child(toggle).child(bare("title-gap0").w(px(6.))))
            // the sidebar out, the session's name is in it: the chip
            // leads the bar
            .when(side, |d| d.child(div().relative().flex_none().ml(px(8.)).mr(px(6.)).children(self.standing_chip(cx)).children(self.standing_card_panel(cx))))
            // the sidebar out: the top row flush with it, as the columns
            // under it are, its square over their grips
            .when(!side, |d| {
                d.child(self.session_title(h, cx))
                    .child(div().relative().flex_none().ml(px(4.)).children(self.standing_chip(cx)).children(self.standing_card_panel(cx)))
                    .child(bare("title-gap").w(px(10.)))
                    .child(div().flex_none().w(px(1.)).h(px(16.)).bg(gpui::rgb(t.body_border)))
                    .child(bare("title-gap2").w(px(8.)))
            })
            // (round a notch, those of them in the left wing)
            .child(div().flex_1().min_w_0().h_full().relative().flex().flex_row().items_center().child(self.title_room_mark(me)).children(path_here).children(procs_here).when(top_here, |d| d.child(top_row())))
            .when(notch.is_none(), |d| d.child(bare("title-shelf").w(px(self.shelf_room(cx)))));
        // the sidebar shown: its card goes up round the window's buttons
        // and its own, one with them as a Mac app's sidebar is; the bar
        // is the rest's
        let card_top = side.then(|| {
            let inset = sidebar::INSET;
            let top = card_top();
            let toggle = div()
                .id("title-sidebar-card")
                .flex_none()
                .size(px(24.))
                .rounded(px(5.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_default()
                .hover(move |s| s.bg(gpui::rgb(theme::step(under, 1))))
                .relative()
                // no badge: the sidebar open, its sessions' rows say it
                .child(sidebar::sidebar_glyph(t.text_dim))
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    shell::toggle_sidebar(cx);
                    cx.stop_propagation();
                });
            div()
                .flex_none()
                .relative()
                .w(px(shell::SIDEBAR_W))
                .h_full()
                .child(
                    div()
                        .absolute()
                        .left(px(inset))
                        .top(px(top))
                        .w(px(shell::SIDEBAR_W - 2. * inset))
                        .h(px(h - top))
                        .rounded_t(px(card_radius()))
                        .bg(gpui::rgb(t.strip))
                        .border_t_1()
                        .border_l_1()
                        .border_r_1()
                        .border_color(gpui::rgb(t.border))
                        .flex()
                        .flex_row()
                        .items_center()
                        .child(bare("title-lights").w(px(lights - inset)))
                        // centred on the bar, as the window's buttons are,
                        // not on the card, which starts lower
                        .child(toggle.mt(px(-top)))
                        .child(bare("title-card-rest").flex_1()),
                )
                // the ground round the card's top, a title bar's too
                .child(bare("title-card-edge").absolute().top(px(0.)).left(px(0.)).w_full().h(px(top)))
        });
        div()
            .id("title-bar")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .w_full()
            .h(px(h))
            .flex()
            .flex_row()
            .items_center()
            .bg(gpui::rgb(text_element::ground(&t)))
            .map(|d| match notch {
                None => d.children(card_top).child(rest),
                // the left wing: the sidebar's card, the session, its
                // directory; behind the camera, only somewhere to drag the
                // window by; the right wing: the processes, the top row,
                // the stash's room
                Some((x0, x1)) => d
                    .child(div().absolute().top(px(0.)).left(px(0.)).w(px(x0)).h_full().flex().flex_row().items_center().overflow_hidden().children(card_top).child(rest))
                    .child(bare("title-notch").absolute().top(px(0.)).left(px(x0)).w(px(x1 - x0)))
                    .child(
                        div()
                            .absolute()
                            .top(px(0.))
                            .left(px(x1))
                            .right(px(0.))
                            .h_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .border_b(px(0.5))
                            .border_color(gpui::rgb(t.body_border))
                            .child(div().flex_1().min_w_0().h_full().relative().flex().flex_row().items_center().pl(px(8.)).child(self.title_room_mark_of(me, true)).children(path_right).children(procs_right).when(!top_here, |d| d.child(top_row())))
                            .child(bare("title-shelf").w(px(self.shelf_room(cx)))),
                    ),
            })
            .children(self.shelf(h, self.node.state.layout.r.dx() as f32 + self.left(), cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod geometry_tests {
    use super::parse_geometry;

    #[test]
    fn sizes_and_positions() {
        assert_eq!(parse_geometry("1100x760"), Some((1100., 760., None)));
        assert_eq!(parse_geometry("640x480+20+30"), Some((640., 480., Some((20., 30.)))));
        assert_eq!(parse_geometry("640x480-10-20"), Some((640., 480., Some((-10., -20.)))));
        assert_eq!(parse_geometry("640x480+20-30"), Some((640., 480., Some((20., -30.)))));
        assert_eq!(parse_geometry("0.5x0.5"), Some((0.5, 0.5, None)));
    }

    #[test]
    fn rejects_the_nonsense() {
        assert_eq!(parse_geometry(""), None);
        assert_eq!(parse_geometry("800"), None);
        assert_eq!(parse_geometry("800x"), None);
        assert_eq!(parse_geometry("x600"), None);
        assert_eq!(parse_geometry("axb"), None);
        assert_eq!(parse_geometry("0x600"), None);
        assert_eq!(parse_geometry("800x600+"), None);
        assert_eq!(parse_geometry("800x600+10"), None);
        assert_eq!(parse_geometry("800x600+10+20+30"), None);
        assert_eq!(parse_geometry("800x600+10x20"), None);
    }
}
