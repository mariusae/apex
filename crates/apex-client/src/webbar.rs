//! A web window's header: the handle (so the window moves, grows and
//! is stashed as any other does), back and forward, the address, and
//! the tag's × (Del) -- no tag text. The address is drawn and answers
//! as a path does in any other tag (MODERN.md, "The path is a
//! breadcrumb"), its parts the other way about: a path's name is what
//! matters and its folders are dim, an address's host is what matters
//! and what follows it is dim. Its scheme is not drawn.
//! The window's tag is still there underneath, the core's: its first
//! word is the address the page follows, as ever (`web_place`), and
//! Back, Fwd and Get in it are what the buttons do. A web window made
//! with no address is a blank page whose address is being typed.

use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{anchored, deferred, div, point, px, rgb, AnyElement, Context, MouseButton, Pixels, Point};

use apex_core::{FaceRef, WindowId};

use crate::app::Acme;
use crate::field::{Edited, LineEdit};
use crate::web::Nav;

/// The address being typed into a web window's header.
pub struct UrlEdit {
    pub window: WindowId,
    pub field: LineEdit,
    pub caret_since: Instant,
}

impl UrlEdit {
    fn caret_on(&self) -> bool {
        (self.caret_since.elapsed().as_millis() / 530) % 2 == 0
    }
}

/// What was typed, as an address: one with a scheme stands; a path is
/// the host's file; anything else is taken for a host on the web.
pub fn address(typed: &str) -> String {
    let t = typed.trim();
    if t.is_empty() {
        return String::new();
    }
    if t.contains("://") || t.starts_with("about:") || t.starts_with("data:") {
        return t.to_string();
    }
    if t.starts_with('/') || t.starts_with('~') {
        return format!("file://{t}");
    }
    if t.starts_with("localhost") || t.starts_with("127.0.0.1") {
        return format!("http://{t}");
    }
    format!("https://{t}")
}

/// What `Open` hands the Mac for the page at `url`, or why it cannot:
/// a page this Mac's browser could not reach is not sent there to fail.
/// `client` is a page this machine fetches itself (`Via::Client`);
/// `local`, a session whose host is this Mac. A loopback address on
/// another host is that host's own, which only apex reaches (through the
/// session's proxy); a file there is the host's file; and a tool's page
/// is served to apex alone.
pub fn outside(url: &str, client: bool, local: bool) -> Result<String, String> {
    if url.is_empty() {
        return Err("Open: this page has no address yet".into());
    }
    let Some((scheme, rest)) = url.split_once("://") else { return Err(format!("Open: {url} is no address a browser can be sent to")) };
    match scheme {
        "http" | "https" => {
            let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
            if !client && !local && apex_server::plane::alias_loopback_url(url) != url {
                return Err(format!("Open: {host} is the session's host's own address, reached through apex; this Mac's browser cannot reach it"));
            }
            Ok(url.to_string())
        }
        "apexfile" | "file" => {
            let path = rest.strip_prefix("localhost").unwrap_or(rest);
            if !local {
                return Err(format!("Open: {path} is a file on the session's host; this Mac's browser cannot read it"));
            }
            Ok(format!("file://{path}"))
        }
        "tool" => Err(format!("Open: {url} is a tool's page, served to apex alone")),
        _ => Err(format!("Open: {url} is no address a browser can be sent to")),
    }
}

/// One part of an address as its header draws it: the words, whether
/// they are the bright ones (the host; a file's name), and the address
/// that part stands for -- where B3 on it goes: the site, the page so
/// far down its path, the whole address.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Part {
    pub text: String,
    pub bright: bool,
    pub to: String,
}

/// An icon after the address: as wide as this.
const ICON: f32 = 22.;
/// The most rows the address's list shows at once, and how wide it is.
const ROWS: usize = 12;
const ROW_H: f32 = crate::shell::POPOVER_ROW_H;
const PICKER_W: f32 = 420.;

/// What is down under a web window's address when it is clicked: the
/// way up from the page (its address a step shorter each, to its site),
/// then where the view has been and could go on to, the latest first --
/// narrowed as a query is typed after the address, where its title was.
/// Return goes to the one chosen; with nothing matching, to what was
/// typed, as an address.
pub struct WebPicker {
    pub window: WindowId,
    pub filter: LineEdit,
    pub cursor: usize,
    /// Where its top left is: under the address, at the click.
    pub at: Point<Pixels>,
    pub caret_since: Instant,
    /// The way up: each as its header would say it, and its address.
    pub up: Vec<(String, String)>,
    pub past: Vec<crate::web::Past>,
}

/// A row of the address's list.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Pick {
    Up(String, String),
    Past(crate::web::Past),
    /// What was typed, as an address, nothing else matching it.
    Typed(String),
}

impl WebPicker {
    pub fn picks(&self) -> Vec<Pick> {
        picks(&self.up, &self.past, self.filter.trim())
    }
}

/// The rows for `q` typed: the way up and then the history, all of it
/// with nothing typed; else those of them it matches, best first; and
/// when it matches none, itself as an address to go to.
pub fn picks(up: &[(String, String)], past: &[crate::web::Past], q: &str) -> Vec<Pick> {
    let all = up.iter().map(|(s, u)| Pick::Up(s.clone(), u.clone())).chain(past.iter().cloned().map(Pick::Past));
    if q.is_empty() {
        return all.collect();
    }
    let said = |p: &Pick| match p {
        Pick::Up(shown, _) => shown.clone(),
        Pick::Past(h) => format!("{} {}", h.title, shown(&h.url).1),
        Pick::Typed(u) => u.clone(),
    };
    let mut v: Vec<(f64, Pick)> = all.filter_map(|p| crate::finder::score(q, &said(&p)).map(|s| (s, p))).collect();
    v.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    if v.is_empty() {
        return vec![Pick::Typed(address(q))];
    }
    v.into_iter().map(|(_, p)| p).collect()
}

/// An address as its header says it, and whether it is one of the web's
/// (drawn after the globe): its scheme left off -- but for plain
/// http to anywhere but this machine, which is said, being what a reader
/// should know; a file's is its path, with no mark.
pub fn shown(url: &str) -> (bool, String) {
    let Some((scheme, rest)) = url.split_once("://") else { return (false, url.to_string()) };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let local = host.starts_with("localhost") || host.starts_with("127.0.0.1") || host.starts_with("[::1]");
    match scheme {
        "file" | "apexfile" => (false, url.to_string()),
        "https" => (true, url.to_string()),
        "http" if local => (true, url.to_string()),
        _ => (false, url.to_string()),
    }
}

/// The way up from an address: itself a step of its path shorter each
/// time, the nearest first, to its site -- each as its header would say
/// it, and the address. None for one already at its site, or a file's.
pub fn way_up(url: &str) -> Vec<(String, String)> {
    let ps = parts(url);
    let Some(host) = ps.first().filter(|p| p.bright) else { return Vec::new() };
    let steps: Vec<&Part> = ps[1..].iter().filter(|p| p.text.starts_with('/') && p.text.len() > 1).collect();
    let mut out = Vec::new();
    // (the page itself is the last step: the way up starts a step short)
    for n in (0..steps.len()).rev() {
        let (said, to) = match n {
            0 => (host.text.clone(), host.to.clone()),
            _ => (format!("{}{}", host.text, steps[..n].iter().map(|p| p.text.trim_end_matches('/')).collect::<String>()), steps[n - 1].to.clone()),
        };
        if to.trim_end_matches('/') != url.trim_end_matches('/') {
            out.push((said, to));
        }
    }
    out
}

/// An address's parts cut to `room` runes: its host always whole; the
/// first steps of its path put away behind `/⋯` (which stands for the
/// last of them), as a path's leading folders are behind `⋯/`, the
/// fewest that make it fit; and what follows the path (a query) gone
/// before any step is.
pub fn fit(parts: Vec<Part>, room: usize) -> Vec<Part> {
    let len = |ps: &[Part]| ps.iter().map(|p| p.text.chars().count()).sum::<usize>();
    if len(&parts) <= room || parts.len() < 2 {
        return parts;
    }
    let mut ps = parts;
    // the query and fragment first: they are not a step of the path
    if ps.last().is_some_and(|p| !p.bright && p.text.starts_with(['?', '#'])) {
        ps.pop();
        if len(&ps) <= room {
            return ps;
        }
    }
    // then steps from the front, the last kept
    let head = usize::from(ps.first().is_some_and(|p| p.bright));
    let mut away: Option<Part> = None;
    while ps.len() > head + 1 && len(&ps) + 2 > room {
        away = Some(ps.remove(head));
    }
    if let Some(last) = away {
        ps.insert(head, Part { text: "/⋯".into(), bright: false, to: last.to });
    }
    ps
}

/// An address in parts, for its header (`Part`). The scheme is left out
/// of what is drawn. A site's address is its host, bright, then each
/// step of its path and at last its query and fragment, dim. A file's
/// (`file://`, `apexfile://`) is a path, drawn as one: its folders dim,
/// its name bright. Anything else (`about:blank`) is itself, dim.
pub fn parts(url: &str) -> Vec<Part> {
    let part = |text: &str, bright: bool, to: &str| Part { text: text.to_string(), bright, to: to.to_string() };
    let Some((scheme, rest)) = url.split_once("://") else { return vec![part(url, false, url)] };
    // plain http to somewhere else: its scheme said, before its host
    if scheme == "http" && !shown(url).0 {
        let mut ps = parts(&format!("https://{rest}"));
        for p in &mut ps {
            p.to = p.to.replacen("https://", "http://", 1);
        }
        ps.insert(0, part("http://", false, url));
        return ps;
    }
    let (host, tail) = match rest.find(['/', '?', '#']) {
        Some(i) => rest.split_at(i),
        None => (rest, ""),
    };
    // what is after the path: not a step of it
    let (path, extra) = match tail.find(['?', '#']) {
        Some(i) => tail.split_at(i),
        None => (tail, ""),
    };
    let file = matches!(scheme, "file" | "apexfile");
    let root = format!("{scheme}://{host}");
    let mut out = Vec::new();
    if !file {
        out.push(part(host, true, &format!("{root}/")));
    }
    // each step with the slash before it, a folder's with the one after
    // too: `/a`, `/b/`, as far as the address so far
    let steps: Vec<&str> = path.split('/').skip(1).collect();
    let mut so_far = root.clone();
    for (i, step) in steps.iter().enumerate() {
        let last = i + 1 == steps.len();
        if step.is_empty() && last {
            // a path ending in a slash: said with the step before it
            match out.last_mut().filter(|_| i > 0 || !file) {
                Some(p) if !p.bright || file => p.text.push('/'),
                _ => out.push(part("/", false, &format!("{root}/"))),
            }
            so_far.push('/');
            continue;
        }
        so_far.push('/');
        so_far.push_str(step);
        out.push(part(&format!("/{step}"), file && last, &so_far));
    }
    if !extra.is_empty() {
        out.push(part(extra, false, url));
    }
    if out.is_empty() {
        out.push(part(url, false, url));
    }
    out
}

impl Acme {
    /// The address field taken for typing: what is there, all selected.
    pub fn url_edit_start(&mut self, w: WindowId, cx: &mut Context<Self>) {
        let mut field = LineEdit::new();
        field.set(&self.node.window_path(w));
        field.select_all();
        self.url_edit = Some(UrlEdit { window: w, field, caret_since: Instant::now() });
        cx.notify();
    }

    /// A key while the address is being typed: return goes there,
    /// escape leaves it as it was, the rest edit it.
    pub fn url_edit_key(&mut self, key: &str, ch: Option<&str>, mods: &gpui::Modifiers, cx: &mut Context<Self>) {
        let Some(e) = self.url_edit.as_mut() else { return };
        e.caret_since = Instant::now();
        match key {
            "escape" => self.url_edit = None,
            "enter" => {
                let Some(e) = self.url_edit.take() else { return };
                let url = address(&e.field);
                if !url.is_empty() {
                    let _ = self.node.web_navigate(&mut self.log, self.node.shown(e.window), &url);
                    self.after();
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

    /// A web window's header in its tag's place, `h` high and `wide`
    /// across: its handle, its address as a path is drawn, what the page
    /// calls itself after it, and then -- flowed on after them, as a tag's
    /// icons are after its name -- Del, and back and forward where there
    /// is a page to go to.
    pub fn web_header(&self, w: WindowId, h: f32, wide: f32, cx: &mut Context<Self>) -> AnyElement {
        let t = crate::theme::theme();
        let bg = t.tag_bg;
        // the page is the body the window shows: its own, or a face's
        let at = self.node.shown(w);
        let d = crate::text_element::dot(&t, false, self.node.window_uncommitted(w), self.webs.loading(at), None);
        let lane = crate::text_element::SCROLLWID;
        let handle = div()
            .id(("web-handle", w.0))
            .flex_none()
            .w(px(lane))
            .h_full()
            .cursor(gpui::CursorStyle::OpenHand)
            .child(gpui::canvas(|_, _, _| {}, move |b, _, window, _| crate::text_element::paint_dot(window, &d, gpui::point(b.left() + px(crate::text_element::SPINE), b.top() + b.size.height / 2.))).size_full())
            // the handle's buttons as any window's: acme's box
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| this.press_handle(w, MouseButton::Left, e.position, e.modifiers.shift, cx)))
            .on_mouse_down(MouseButton::Middle, cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| this.press_handle(w, MouseButton::Middle, e.position, e.modifiers.shift, cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| this.press_handle(w, MouseButton::Right, e.position, e.modifiers.shift, cx)))
            .on_mouse_down(MouseButton::Navigate(gpui::NavigationDirection::Back), cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| this.press_handle(w, MouseButton::Navigate(gpui::NavigationDirection::Back), e.position, false, cx)));
        // an icon after the address, as a tag's verbs': Del, back, forward
        let icon = |id: &'static str, name: &'static str| {
            div()
                .id((id, w.0))
                .flex_none()
                .w(px(ICON))
                .h(px((h - 4.).max(12.)))
                .rounded(px(5.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_default()
                .hover(|s| s.bg(rgb(crate::theme::step(t.tag_bg, 1))))
                // (as a tag's verbs are: the 12 drawing, as drawn)
                .child(crate::icons::element(name, 12., t.tag_inks(t.tag_bg, false).0))
        };
        let nav = |id: &'static str, name: &'static str, nav: Nav| {
            icon(id, name).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.page_nav(at, nav);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
        };
        let editing = self.url_edit.as_ref().filter(|e| e.window == w);
        let picking = self.web_picker.as_ref().filter(|p| p.window == w);
        let name = self.node.window_path(w);
        let (back, fwd) = self.webs.can_go(at);
        // as a tag's path is set: in the text's face and size, on the
        // tag's own paper, no box round it until it is being typed
        let face = crate::text_element::font_for(false);
        // the room the address may take, in runes of the face (about):
        // the header less its handle, its icons and a little air
        // Open only where the Mac's browser could reach the page
        let out = self.outside_of(at).is_ok();
        let icons = 1 + usize::from(back) + usize::from(fwd) + usize::from(out);
        let room = ((wide - lane - icons as f32 * (ICON + 2.) - 24.) / (f32::from(face.size) * 0.52)).max(8.) as usize;
        // a part of it: one click brings down where the page has been
        // and the way up from it (`open_web_picker`); B3 (⌘-click) goes
        // to what the part stands for, as B3 on a folder of a path opens
        // the folder; a double click makes the address a field
        let part = |i: usize, p: Part| {
            let to = p.to.clone();
            div()
                .id(gpui::ElementId::from(gpui::SharedString::from(format!("web-url-{}-{i}", w.0))))
                .flex_none()
                .rounded(px(3.))
                .hover(|s| s.bg(rgb(crate::theme::step(t.tag_bg, 1))))
                .text_color(rgb(if p.bright { t.text } else { t.text_dim }))
                .child(p.text)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        if crate::app::laptop_button(e) == MouseButton::Right {
                            this.web_picker = None;
                            let _ = this.node.web_navigate(&mut this.log, at, &to);
                            this.after();
                        } else if e.click_count >= 2 {
                            this.web_picker = None;
                            this.url_edit_start(w, cx);
                        } else if this.web_picker.take().is_none() {
                            this.open_web_picker(w, e.position, cx);
                        }
                        cx.notify();
                    }),
                )
                .on_mouse_down(MouseButton::Right, {
                    let to = p.to;
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.web_picker = None;
                        let _ = this.node.web_navigate(&mut this.log, at, &to);
                        this.after();
                        cx.notify();
                    })
                })
        };
        // the mark of an address, where a path in the session's directory
        // has its folder: a small globe, the folder's size and set as it
        // is -- its middle the capitals', a little over the row's, a hair
        // of room after it. (It was `//` drawn as one mark, what is left
        // of an address with its scheme gone, before the folder was.)
        let mark = |ink: u32| {
            let side = (f32::from(face.size) * 10. / 13.).round().max(6.);
            div().flex_none().mr(px(3.)).mb(px(2.)).child(crate::icons::element(crate::icons::WEB, side, ink))
        };
        let shown = shown(&name);
        let address: AnyElement = match editing {
            Some(e) => crate::field::field_view(&e.field, e.caret_on(), "Enter an address", true).into_any_element(),
            // no address yet: one click to type one, as on Untitled
            None if name.is_empty() => div()
                .id(("web-url-none", w.0))
                .text_color(rgb(t.text_dim))
                .child("Enter an address")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.url_edit_start(w, cx);
                        cx.stop_propagation();
                    }),
                )
                .into_any_element(),
            None => {
                let parts = fit(parts(&shown.1), room);
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_none()
                    .when(shown.0, |d| d.child(mark(t.text_dim)))
                    .children(parts.into_iter().enumerate().map(|(i, p)| part(i, p)))
                    .into_any_element()
            }
        };
        // what the page calls itself, after its address, as a window's
        // label is after its path: as much of it as there is room for, and none where there is
        // not -- or, its history down, what is typed to narrow it
        let after: Option<AnyElement> = match (editing, picking) {
            (Some(_), _) => None,
            (None, Some(p)) => Some(div().flex_none().min_w(px(40.)).pl(px(6.)).text_color(rgb(t.text)).child(crate::field::field_view(&p.filter, crate::tagedit::caret_on(p.caret_since), "", true)).into_any_element()),
            // (on a chip, as a window's label is in its tag: the same
            // tint, ink, height and room, after the same gap)
            (None, None) => self.webs.title(at).filter(|title| !title.trim().is_empty()).map(|title| {
                let (tall, space) = crate::text_element::label_chip(cx.text_system(), &face, 2.);
                let chip = div()
                    .flex_shrink(1.)
                    .min_w_0()
                    .h(tall.min(px(h - 3.)))
                    .px(space)
                    .rounded(tall / 2.)
                    .bg(rgb(t.chip(t.tag_bg, crate::text_element::LABEL_CHIP)))
                    .text_color(rgb(t.chip_ink()))
                    .flex()
                    .items_center()
                    .child(div().min_w_0().truncate().child(title.trim().to_string()));
                div().flex().flex_shrink(1.).min_w_0().pl(space * 1.2).child(chip).into_any_element()
            }),
        };
        let pill = div()
            .id(("web-url", w.0))
            .flex_shrink(1.)
            .min_w_0()
            .h(px((h - 4.).max(12.)))
            .px(px(if editing.is_some() { 6. } else { 2. }))
            .rounded(px(6.))
            .flex()
            .flex_row()
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .when(editing.is_some(), |d| d.flex_1().bg(rgb(t.body_bg)).border_1().border_color(rgb(t.accent)))
            .font(face.font.clone())
            .text_size(face.size)
            // (the arrow, as over any text: MODERN.md, "Pointers")
            .cursor_default()
            .child(address)
            // its zoom, just changed (⌘+ ⌘− ⌘0 over the page): said dim
            // for a moment, where the eye is
            .children(self.webs.zoom_said(at).map(|pct| div().flex_none().pl(px(8.)).text_color(rgb(t.text_dim)).child(format!("{pct}%"))))
            .children(after);
        // Del, as any tag's × after its name (a face's saying what it goes
        // back to, a terminal or a page of text, as `tag_head` has it): B1
        // or B2 on it is Del in what the window shows -- the face taken
        // away, or the window closed
        let me = cx.entity();
        let close = icon("web-del", "Del");
        let close = [MouseButton::Left, MouseButton::Middle].into_iter().fold(close, |d, b| {
            d.on_mouse_down(
                b,
                cx.listener(move |this, _, _, cx| {
                    this.execute(this.node.ctx_of(w), "Del", cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
        });
        div()
            .size_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.))
            .pr(px(6.))
            .bg(rgb(bg))
            .border_b_1()
            .border_color(rgb(t.body_border))
            .font_family(crate::fonts::ui())
            .child(handle)
            .child(pill)
            .child(div().w(px(4.)).flex_none())
            .child(close)
            // back and forward only where there is a page to go to, as a
            // tag has Undo only with something to undo
            .when(back, |d| d.child(nav("web-back", "Back", Nav::Back)))
            .when(fwd, |d| d.child(nav("web-fwd", "Fwd", Nav::Fwd)))
            .when(out, |d| {
                d.child(icon("web-open", crate::text_element::OPEN_OUT).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.execute(this.node.ctx_of(w), "Open", cx);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                ))
            })
            // where it is, for the window under the pointer
            // (`window_at_pointer`): ^W here is this window's Del
            .child(gpui::canvas(move |b, _, cx| me.update(cx, |acme, _| acme.web_heads.insert(w, b)), |_, _, _, _| {}).absolute().size_full())
            .into_any_element()
    }

    /// Page `w` asked for a window of its own on `url` (a link
    /// with `target=_blank`, `window.open`): a web window beside it, in
    /// its column, fetched as the page is -- the proposal a plumbed
    /// address opens one by. Another program's address goes to the Mac.
    /// What is not done is said in +Errors: a window nobody pressed for,
    /// and a blank one for the page to write into, which apex has not.
    pub fn page_wants(&mut self, w: FaceRef, url: &str, pressed: bool) {
        use crate::web::Asked;
        let from = self.node.path_of(w);
        let asked = crate::web::asked(url);
        if !pressed {
            self.notice(&format!("{from}: asked for a window on {url} by itself; not opened\n"));
            return;
        }
        match asked {
            Asked::Window(to) => {
                let l = &self.node.state.layout;
                let col = l.cols.iter().find(|c| c.wins.iter().any(|s| s.window == w.window)).or(l.cols.first()).map(|c| c.id);
                let via = self.node.pane(w).map(|x| x.via.clone()).unwrap_or(apex_core::Via::Host);
                // (a tool's page's link out is no tool's page)
                let via = if matches!(via, apex_core::Via::Tool(_)) && !to.starts_with("tool://") { apex_core::Via::Host } else { via };
                let Some(col) = col else { return };
                crate::shell::log_line(&format!("{from}: a window on {to}"));
                let page = apex_core::NewPage { content: apex_core::NewContent::Url(to), via, base: String::new(), label: None };
                if let Some(new) = apex_server::perform(&mut self.node, &mut self.log, vec![apex_server::Proposal::OpenPage { col, page }]) {
                    self.want_visible.insert(self.node.body_view(new));
                }
                self.after();
            }
            Asked::Mac(to) => self.page_outside(w, &to, pressed),
            Asked::Blank => self.notice(&format!("{from}: asked for an empty window to write into; apex has none to give\n")),
        }
    }

    /// Page `w` went for an address no view loads (`mailto:`,
    /// an app's scheme): the Mac's to open, as a plumbed address of that
    /// scheme is -- when a press in the page asked for it.
    pub fn page_outside(&mut self, w: FaceRef, url: &str, pressed: bool) {
        let from = self.node.path_of(w);
        if !pressed {
            self.notice(&format!("{from}: went for {url} by itself; not opened\n"));
            return;
        }
        crate::shell::log_line(&format!("{from}: {url}: the Mac's"));
        if let Err(e) = crate::app::client_do("open", url) {
            self.notice(&format!("open {url}: {e}\n"));
        }
    }

    /// A page that did not come (`web::Failure`), said where the page
    /// would be: the address asked for, what went wrong in a line, and
    /// Get to ask again -- B1 or B2 on it, as on the word anywhere.
    /// Drawn by apex over the view's place, not a page of WebKit's: it
    /// is the window's to say, and it is not in the page's history.
    pub fn web_failure(&self, w: FaceRef, cx: &mut Context<Self>) -> Option<AnyElement> {
        let f = self.webs.failure(w)?;
        let t = crate::theme::theme();
        let said = if f.url.is_empty() { self.node.path_of(w) } else { f.url.clone() };
        let said = parts(&shown(&said).1).into_iter().map(|p| p.text).collect::<String>();
        let get = [MouseButton::Left, MouseButton::Middle].into_iter().fold(
            div().id(("web-failure-get", w.window.0)).h(px(26.)).px(px(12.)).rounded(px(6.)).flex().items_center().border_1().border_color(rgb(t.body_border)).text_color(rgb(t.text)).cursor_default().hover(|s| s.bg(rgb(crate::theme::step(t.column, 1)))).child("Get"),
            |d, b| {
                d.on_mouse_down(
                    b,
                    cx.listener(move |this, _, _, cx| {
                        this.execute(w.ctx(), "Get", cx);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
            },
        );
        Some(
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .px(px(24.))
                .font_family(crate::fonts::ui())
                .text_size(px(13.))
                .child(div().max_w_full().truncate().text_size(px(15.)).text_color(rgb(t.text)).child(said))
                .child(div().max_w_full().text_color(rgb(t.text_dim)).child(f.why.clone()))
                .child(div().pt(px(6.)).flex().flex_row().items_center().gap(px(8.)).child(get).child(div().text_color(rgb(t.text_dim)).child("to try again")))
                .into_any_element(),
        )
    }

    /// What `Open` would hand the Mac for page `w` (`outside`).
    fn outside_of(&self, w: FaceRef) -> Result<String, String> {
        let client = self.node.pane(w).is_some_and(|x| x.via == apex_core::Via::Client);
        let local = matches!(self.backend, crate::app::Backend::Local(_)) || self.url.is_local();
        outside(&self.node.path_of(w), client, local)
    }

    /// `Open` in a web window: its page in the Mac's browser, by the way
    /// a plumbed address goes there (`client_do`). One the browser could
    /// not reach is said in +Errors instead.
    pub fn open_outside(&mut self, w: FaceRef) {
        match self.outside_of(w).and_then(|url| crate::app::client_do("open", &url).map(|_| url)) {
            Ok(url) => crate::shell::log_line(&format!("Open {url}: the system's browser")),
            Err(e) => self.notice(&format!("{e}\n")),
        }
    }

    /// ⌘+ ⌘− ⌘0 with the pointer over a page at an address: that page a
    /// step bigger or smaller, or its own size again (`zoom`), said in
    /// its header for a moment. False when the pointer is on no such
    /// page: the keys are the text's then, as everywhere else.
    pub fn zoom_page(&mut self, by: i8, window: &gpui::Window, cx: &mut Context<Self>) -> bool {
        // an image under the pointer: its own scale
        if let Some(p) = crate::web::native_mouse(window) {
            if self.zoom_image(p, by) {
                cx.notify();
                return true;
            }
        }
        // a PDF under the pointer: a step about where the pointer is
        if let Some((at, p)) = crate::web::native_mouse(window).and_then(|p| Some((self.pdfs.at_point(p)?, p))) {
            if self.pdfs.zoom(at, by, p) {
                cx.notify();
                return true;
            }
        }
        let Some(w) = crate::web::native_mouse(window).and_then(|p| self.webs.window_at(p)) else { return false };
        if self.webs.zoom(w, by).is_none() {
            return false;
        }
        cx.notify();
        // and drawn again when what the header says of it is over
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(crate::web::ZOOM_SAID + Duration::from_millis(50)).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        true
    }

    /// The address clicked: where its page has been and could go on to,
    /// and the way up from it, down under it (`WebPicker`).
    fn open_web_picker(&mut self, w: WindowId, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.picker = None;
        self.cwd_picker = None;
        self.tag_edit_commit();
        let url = self.node.window_path(w);
        let past = self.webs.history(self.node.shown(w));
        let top = self.web_heads.get(&w).map_or(at.y + px(12.), |b| b.bottom() + px(2.));
        let p = WebPicker { window: w, filter: LineEdit::new(), cursor: 0, at: point(at.x - px(13.), top), caret_since: Instant::now(), up: way_up(&url), past };
        let cursor = p.picks().iter().position(|x| matches!(x, Pick::Past(h) if h.rel == 0)).unwrap_or(0);
        self.web_picker = Some(WebPicker { cursor, ..p });
        // blinking while it is up
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(530)).await;
            let open = this.update(cx, |acme, cx| {
                let open = acme.web_picker.is_some();
                if open {
                    cx.notify();
                }
                open
            });
            if !matches!(open, Ok(true)) {
                break;
            }
        })
        .detach();
        cx.notify();
    }

    pub fn web_picker_key(&mut self, key: &str, ch: Option<&str>, mods: &gpui::Modifiers, cx: &mut Context<Self>) {
        let Some(p) = self.web_picker.as_mut() else { return };
        p.caret_since = Instant::now();
        let n = p.picks().len();
        match key {
            "escape" => self.web_picker = None,
            "up" => p.cursor = p.cursor.saturating_sub(1),
            "down" => p.cursor = (p.cursor + 1).min(n.saturating_sub(1)),
            "enter" => {
                if let Some(pick) = p.picks().get(p.cursor.min(n.saturating_sub(1))).cloned() {
                    self.web_pick(pick, cx);
                }
            }
            _ => {
                if p.filter.key(key, ch, mods) == Edited::No {
                    return;
                }
                p.cursor = 0;
            }
        }
        cx.notify();
    }

    /// A row chosen: the page goes there.
    fn web_pick(&mut self, pick: Pick, cx: &mut Context<Self>) {
        let Some(p) = self.web_picker.take() else { return };
        match pick {
            // a page of its history: there, by the view's own going (the
            // window's name follows, as for Back and Forward)
            Pick::Past(h) => self.webs.go_rel(self.node.shown(p.window), h.rel),
            Pick::Up(_, url) | Pick::Typed(url) => {
                let _ = self.node.web_navigate(&mut self.log, self.node.shown(p.window), &url);
                self.after();
            }
        }
        cx.notify();
    }

    /// The address's list, when down: set as the lists under a path are.
    pub fn web_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.web_picker.as_ref()?;
        let t = crate::theme::theme();
        let picks = p.picks();
        let bottom = self.node.state.layout.r.y1 as f32 + self.top();
        let rows = (((bottom - f32::from(p.at.y) - 80.) / ROW_H).floor().max(3.) as usize).min(ROWS);
        let cursor = p.cursor.min(picks.len().saturating_sub(1));
        let first = cursor.saturating_sub(rows - 1).min(picks.len().saturating_sub(rows));
        let mut list = div().flex().flex_col();
        for (i, pick) in picks.iter().enumerate().skip(first).take(rows) {
            let picked = i == cursor;
            let dim = move |d: gpui::Div| d.when(!picked, |d| d.text_color(rgb(t.panel_dim)));
            let mut row = crate::shell::popover_row(div().id(("web-pick", i)), picked, crate::shell::Act::Look);
            row = match pick {
                // the way up: the address that far, as its header says it
                Pick::Up(shown, _) => row.child(div().flex_shrink(1.).min_w_0().truncate().child(shown.clone())).child(div().flex_1()).child(dim(div().flex_none().pl(px(8.)).text_size(px(11.))).child("up")),
                // a page it has been to: what it called itself, and where
                Pick::Past(h) => {
                    let (_, addr) = crate::webbar::shown(&h.url);
                    let title = if h.title.trim().is_empty() { addr.clone() } else { h.title.clone() };
                    let note = match h.rel {
                        0 => "here".to_string(),
                        _ if h.title.trim().is_empty() => String::new(),
                        _ => addr,
                    };
                    row.child(div().flex_shrink(1.).min_w_0().truncate().child(title)).child(div().flex_1().min_w(px(8.))).child(dim(div().flex_shrink(1.).min_w_0().truncate().text_size(px(11.))).child(note))
                }
                Pick::Typed(url) => row.child(dim(div().flex_none().pr(px(6.)).text_size(px(11.))).child("go to")).child(div().flex_shrink(1.).min_w_0().truncate().child(crate::webbar::shown(url).1)),
            };
            let pick = pick.clone();
            list = list.child(row.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.web_pick(pick.clone(), cx);
                    cx.stop_propagation();
                }),
            ));
        }
        if picks.len() > first + rows {
            list = list.child(crate::shell::note(format!("{} more", picks.len() - first - rows)));
        }
        if picks.is_empty() {
            list = list.child(crate::shell::empty(crate::shell::NOTHING));
        }
        let panel = crate::shell::popover()
            .id("web-picker")
            .w(px(PICKER_W))
            .pt(px(crate::shell::POPOVER_PAD))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(self.overlay_mark())
            .child(div().px(px(crate::shell::POPOVER_PAD)).pb(px(crate::shell::POPOVER_PAD)).child(list))
            .child(crate::shell::foot(None, "↩ go there   type an address"))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let right = self.node.state.layout.r.x1 as f32 + self.left();
        let left = f32::from(p.at.x).min(right - PICKER_W - 8.).max(8.);
        Some(deferred(anchored().position(point(px(left), p.at.y)).child(crate::shell::fade_in("web-picker", panel))).with_priority(2).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::address;

    #[test]
    fn an_address_is_its_host_and_then_the_way_down_it() {
        use super::{parts, Part};
        let p = |text: &str, bright: bool, to: &str| Part { text: text.into(), bright, to: to.into() };
        // the scheme is not said; the host is what matters, the rest dim,
        // each step standing for the address as far as it
        assert_eq!(
            parts("https://docs.rs/gpui/latest/gpui/?search=div#top"),
            vec![p("docs.rs", true, "https://docs.rs/"), p("/gpui", false, "https://docs.rs/gpui"), p("/latest", false, "https://docs.rs/gpui/latest"), p("/gpui/", false, "https://docs.rs/gpui/latest/gpui"), p("?search=div#top", false, "https://docs.rs/gpui/latest/gpui/?search=div#top")]
        );
        assert_eq!(parts("https://example.com"), vec![p("example.com", true, "https://example.com/")]);
        assert_eq!(parts("https://example.com/"), vec![p("example.com", true, "https://example.com/"), p("/", false, "https://example.com/")]);
        assert_eq!(parts("http://localhost:3000/a?x=1"), vec![p("localhost:3000", true, "http://localhost:3000/"), p("/a", false, "http://localhost:3000/a"), p("?x=1", false, "http://localhost:3000/a?x=1")]);
        // a file's is a path, and drawn as one: its name bright
        assert_eq!(parts("file:///tmp/site/x.html"), vec![p("/tmp", false, "file:///tmp"), p("/site", false, "file:///tmp/site"), p("/x.html", true, "file:///tmp/site/x.html")]);
        // and what is no address of the kind is itself
        assert_eq!(parts("about:blank"), vec![p("about:blank", false, "about:blank")]);
    }

    #[test]
    fn an_address_is_cut_to_its_room_its_host_kept() {
        use super::{fit, parts};
        let said = |ps: Vec<super::Part>| ps.into_iter().map(|p| p.text).collect::<String>();
        let url = "https://docs.rs/gpui/latest/gpui/struct.Window.html?search=div";
        assert_eq!(said(fit(parts(url), 80)), "docs.rs/gpui/latest/gpui/struct.Window.html?search=div");
        // the query first, then steps from the front, the last kept
        assert_eq!(said(fit(parts(url), 45)), "docs.rs/gpui/latest/gpui/struct.Window.html");
        assert_eq!(said(fit(parts(url), 36)), "docs.rs/⋯/gpui/struct.Window.html");
        assert_eq!(said(fit(parts(url), 10)), "docs.rs/⋯/struct.Window.html");
        // what was put away is where `/⋯` goes
        let cut = fit(parts(url), 10);
        assert_eq!(cut[1].to, "https://docs.rs/gpui/latest/gpui");
    }

    #[test]
    fn the_way_up_is_the_address_a_step_shorter_each_time() {
        use super::way_up;
        assert_eq!(
            way_up("https://docs.rs/gpui/latest/gpui/"),
            vec![("docs.rs/gpui/latest".to_string(), "https://docs.rs/gpui/latest".to_string()), ("docs.rs/gpui".to_string(), "https://docs.rs/gpui".to_string()), ("docs.rs".to_string(), "https://docs.rs/".to_string())]
        );
        assert!(way_up("https://docs.rs/").is_empty() && way_up("https://docs.rs").is_empty());
        assert!(way_up("file:///tmp/x.html").is_empty() && way_up("about:blank").is_empty());
    }

    #[test]
    fn the_scheme_is_said_only_when_it_says_something() {
        use super::{parts, shown};
        assert_eq!(shown("https://a.b/c"), (true, "https://a.b/c".to_string()));
        assert!(shown("http://localhost:3000/").0 && !shown("http://example.com/").0 && !shown("file:///a").0);
        let said = |u: &str| parts(u).into_iter().map(|p| p.text).collect::<String>();
        assert_eq!(said("http://example.com/a"), "http://example.com/a");
        assert_eq!(said("https://example.com/a"), "example.com/a");
        assert_eq!(parts("http://example.com/a")[2].to, "http://example.com/a");
    }

    #[test]
    fn what_is_typed_narrows_the_list_or_is_gone_to() {
        use super::{picks, Pick};
        use crate::web::Past;
        let up = vec![("docs.rs".to_string(), "https://docs.rs/".to_string())];
        let past = vec![Past { title: "Window in gpui".into(), url: "https://docs.rs/gpui/w".into(), rel: 0 }, Past { title: "Rust".into(), url: "https://rust-lang.org/".into(), rel: -1 }];
        assert_eq!(picks(&up, &past, "").len(), 3);
        assert_eq!(picks(&up, &past, "rust"), vec![Pick::Past(past[1].clone())]);
        assert_eq!(picks(&up, &past, "zombo.com"), vec![Pick::Typed("https://zombo.com".into())]);
    }

    #[test]
    fn open_sends_the_mac_only_what_its_browser_can_reach() {
        use super::outside;
        // the web is the web from anywhere
        assert_eq!(outside("https://docs.rs/gpui", false, false).as_deref(), Ok("https://docs.rs/gpui"));
        // this Mac's own dev server: a local session's, or a page this
        // machine fetches itself
        assert_eq!(outside("http://localhost:3000/a", false, true).as_deref(), Ok("http://localhost:3000/a"));
        assert_eq!(outside("http://127.0.0.1:8080/", true, false).as_deref(), Ok("http://127.0.0.1:8080/"));
        // another host's loopback, come through the proxy: said, not opened
        for url in ["http://localhost:3000/a", "http://127.0.0.1:8080/", "https://localhost/x"] {
            let e = outside(url, false, false).unwrap_err();
            assert!(e.starts_with("Open: ") && e.contains("cannot reach"), "{url}: {e}");
        }
        assert!(outside("http://localhost:3000/a", false, false).unwrap_err().contains("localhost:3000 "));
        // a file is this Mac's only in a session here
        assert_eq!(outside("apexfile:///tmp/x.html", false, true).as_deref(), Ok("file:///tmp/x.html"));
        assert!(outside("apexfile:///tmp/x.html", false, false).unwrap_err().contains("/tmp/x.html is a file on the session's host"));
        // and what no browser has
        for url in ["tool://agent/run/3", "about:blank", ""] {
            assert!(outside(url, true, true).is_err(), "{url}");
        }
    }

    #[test]
    fn typed_addresses() {
        assert_eq!(address("example.com"), "https://example.com");
        assert_eq!(address(" https://a.b/c "), "https://a.b/c");
        assert_eq!(address("localhost:3000"), "http://localhost:3000");
        assert_eq!(address("/tmp/x.html"), "file:///tmp/x.html");
        assert_eq!(address(""), "");
    }
}
