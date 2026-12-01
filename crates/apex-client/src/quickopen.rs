//! ⌘O: open a file or folder in the session's directory. The host lists
//! everything under it and matches what is typed (`apex_server::find`):
//! the list fills in as the walk goes, never waits for it, and only the
//! best page crosses the wire -- a larger page asked for as the cursor
//! nears the end of what came. A key typed is a new query at once (the
//! host leaves an older one part way); an answer to an older one is shown
//! only while the newest has not come. Closing it (escape, a pick, a
//! click elsewhere, another ⌘O) stops the walk and the matching on the
//! host. Return opens the one chosen; a folder opens as its window. Its
//! rows are gone through as every picker's are (`list`): Tab is ↓ here
//! as in the others, and completes nothing.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{deferred, div, px, AnyElement, Context, MouseButton};

use apex_core::{Loc, Pos};
use apex_server::proto::{ClientMsg, ServerMsg};

use crate::app::{Acme, Backend};
use crate::field::{Edited, LineEdit};
use crate::list::{List, Move, Which, ROWS};

/// A page: how many matches are asked for at a time.
const PAGE: usize = 200;
/// How often what has come is taken in while it is up.
const POLL: Duration = Duration::from_millis(40);

pub struct QuickOpen {
    /// The request, as the host knows it.
    pub id: u64,
    /// The directory listed, with its slash.
    pub root: String,
    pub filter: LineEdit,
    /// The newest query sent, and how many it asked for.
    pub gen: u64,
    pub limit: usize,
    /// The newest answer taken in: its generation, its matches (paths
    /// relative to `root`, and whether each is a folder), and its counts.
    pub shown: u64,
    pub items: Vec<(String, bool)>,
    pub matched: u64,
    pub indexed: u64,
    pub done: bool,
    pub capped: bool,
    pub error: Option<String>,
    /// The cursor and the rows in view (`List`: every picker's).
    pub list: List,
    pub caret_since: Instant,
    /// The caret as last drawn (on or off in its blink).
    blinked: bool,
    /// In-process, the listing itself and what it sends.
    local: Option<(apex_server::find::Job, Arc<Mutex<Vec<ServerMsg>>>)>,
}

/// A count with its thousands set apart: 1,234,567.
fn count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

impl QuickOpen {
    /// The cursor moved as `m` says (`List::go`).
    pub fn go(&mut self, m: Move) {
        self.list.go(m, self.items.len(), |_| true);
    }

    /// The wheel turned `rows` rows: the rows in view moved. Whether
    /// they did.
    pub fn wheel(&mut self, rows: f32) -> bool {
        self.list.wheel(rows, self.items.len())
    }

    /// The pointer at `at` over row `i`: chosen, once it has moved.
    pub fn pointer(&mut self, at: (f32, f32), i: usize) -> bool {
        i < self.items.len() && self.list.pointer(at, i)
    }
}

impl Acme {
    /// ⌘O: the listing of the session's directory, begun; or, when it is
    /// up, put away.
    pub fn open_quick(&mut self, cx: &mut Context<Self>) {
        if self.again(Which::Files, cx) {
            return;
        }
        let root = self.node.state.meta.cwd.clone();
        if root.is_empty() {
            self.notice("Open: the session has no directory yet\n");
            return;
        }
        self.next_find += 1;
        let id = self.next_find;
        let local = match &mut self.backend {
            Backend::Remote(link) => {
                // what an earlier listing left is no one's now
                link.found.clear();
                link.send(&ClientMsg::FindStart { id, dir: root.clone() });
                None
            }
            Backend::Local(_) => {
                let queue: Arc<Mutex<Vec<ServerMsg>>> = Arc::default();
                let q = queue.clone();
                let job = apex_server::find::Job::start(id, root.clone().into(), move |m| q.lock().unwrap().push(m));
                Some((job, queue))
            }
        };
        self.quick = Some(QuickOpen { id, root, filter: LineEdit::new(), gen: 0, limit: PAGE, shown: 0, items: Vec::new(), matched: 0, indexed: 0, done: false, capped: false, error: None, list: List::new(ROWS), caret_since: Instant::now(), blinked: true, local });
        self.quick_query(false);
        // what comes taken in while it is up, and drawn when it changed
        // or the caret blinks
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(POLL).await;
            let open = this.update(cx, |acme, cx| {
                if acme.quick.as_ref().is_none_or(|q| q.id != id) {
                    return false;
                }
                let blink = acme.quick.as_mut().is_some_and(|q| {
                    let on = crate::tagedit::caret_on(q.caret_since);
                    std::mem::replace(&mut q.blinked, on) != on
                });
                if acme.quick_take() || blink {
                    cx.notify();
                }
                true
            });
            if !matches!(open, Ok(true)) {
                break;
            }
        })
        .detach();
        cx.notify();
    }

    /// Ask for the query as it is now: anew from the top (`fresh`), or a
    /// larger page of the same.
    fn quick_query(&mut self, fresh: bool) {
        let Some(q) = self.quick.as_mut() else { return };
        q.gen += 1;
        if fresh {
            q.limit = PAGE;
            q.list.start();
        }
        let (id, gen, query, limit) = (q.id, q.gen, q.filter.trim().to_string(), q.limit);
        match (&mut self.backend, &q.local) {
            (_, Some((job, _))) => job.query(gen, &query, limit),
            (Backend::Remote(link), None) => link.send(&ClientMsg::FindQuery { id, gen, query, limit: limit as u32 }),
            _ => {}
        }
    }

    /// Take in what has come: the newest answer, if newer than shown.
    /// Whether anything did. (An answer from the host is taken as it
    /// comes, `Acme::sync`; the timer is for one made in this process,
    /// which wakes nothing, and for the caret.)
    pub(crate) fn quick_take(&mut self) -> bool {
        let Some(q) = self.quick.as_mut() else { return false };
        let mut took = false;
        let came: Vec<ServerMsg> = match (&mut self.backend, &q.local) {
            (_, Some((_, queue))) => std::mem::take(&mut *queue.lock().unwrap()),
            (Backend::Remote(link), None) => std::mem::take(&mut link.found),
            _ => Vec::new(),
        };
        for m in came {
            if let ServerMsg::Found { id, gen, items, matched, indexed, done, capped, error } = m {
                if id != q.id || gen < q.shown || gen > q.gen {
                    continue;
                }
                // the same query, a larger page: the cursor stays
                q.shown = gen;
                q.items = items;
                q.matched = matched;
                q.indexed = indexed;
                q.done = done;
                q.capped = capped;
                q.error = error;
                q.list.settle(q.items.len(), |_| true);
                took = true;
            }
        }
        took
    }

    pub fn close_quick(&mut self, cx: &mut Context<Self>) {
        if let Some(q) = self.quick.take() {
            if let (Backend::Remote(link), None) = (&mut self.backend, &q.local) {
                link.send(&ClientMsg::FindStop { id: q.id });
            }
            // in-process, the job ends as it is dropped
        }
        cx.notify();
    }

    /// The cursor moved, or the rows under the wheel: when either nears
    /// the end of what came and more match, the next page is asked for.
    fn quick_moved(&mut self) {
        let Some(q) = self.quick.as_mut() else { return };
        let more = (q.matched as usize) > q.items.len();
        if more && q.list.cursor.max(q.list.top) + ROWS >= q.items.len() && q.limit <= q.items.len() {
            q.limit += PAGE;
            self.quick_query(false);
        }
    }

    /// The field changed: the query anew.
    pub fn quick_changed(&mut self) {
        self.quick_query(true);
    }

    pub fn quick_key(&mut self, key: &str, ch: Option<&str>, mods: &gpui::Modifiers, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let _ = window;
        let Some(q) = self.quick.as_mut() else { return };
        q.caret_since = Instant::now();
        let cursor = q.list.cursor;
        match key {
            "escape" => {
                self.close_quick(cx);
                return;
            }
            "enter" => {
                self.quick_pick(cursor, cx);
                return;
            }
            _ => match Move::of(key, mods.control, mods.platform, mods.shift) {
                Some(m) => q.go(m),
                None => {
                    match q.filter.key(key, ch, mods) {
                        Edited::Changed => self.quick_changed(),
                        Edited::Moved => {}
                        Edited::No => return,
                    }
                    cx.notify();
                    return;
                }
            },
        }
        self.quick_moved();
        cx.notify();
    }

    /// Open match `i`: the file, or the folder as its window.
    fn quick_pick(&mut self, i: usize, cx: &mut Context<Self>) {
        // the rows shown are an older query's until this one is answered:
        // Return then would open what was matched before the last key
        if self.quick.as_ref().is_some_and(|q| q.shown != q.gen && q.error.is_none()) {
            crate::attention::beep();
            return;
        }
        let Some((rel, dir)) = self.quick.as_ref().and_then(|q| q.items.get(i).cloned()) else { return };
        let root = self.quick.as_ref().map(|q| q.root.clone()).unwrap_or_default();
        self.close_quick(cx);
        let name = if dir { format!("{root}{rel}/") } else { format!("{root}{rel}") };
        self.goto(Loc { session: None, name, pos: Pos::Keep });
        self.after();
        cx.notify();
    }

    /// The panel, when up.
    pub fn quick_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let q = self.quick.as_ref()?;
        let hint = format!("Open in {}", crate::sidebar::shown(&q.root, "").trim_end_matches('/'));
        let field = crate::shell::palette_field(crate::field::field_view(&q.filter, crate::tagedit::caret_on(q.caret_since), &hint, true));
        let mut list = div().id("quick-rows").flex().flex_col().px(px(crate::shell::POPOVER_PAD)).pb(px(crate::shell::POPOVER_PAD)).on_scroll_wheel(cx.listener(|this, e: &gpui::ScrollWheelEvent, _, cx| {
            if this.quick.as_mut().is_some_and(|q| q.wheel(crate::shell::wheel_rows(e))) {
                this.quick_moved();
                cx.notify();
            }
            cx.stop_propagation();
        }));
        let view = q.list.view(q.items.len());
        for (i, (rel, is_dir)) in q.items.iter().enumerate().skip(view.start).take(view.len()) {
            let picked = i == q.list.cursor;
            let dim = crate::shell::palette_dim(picked, crate::shell::Act::Look);
            let (dir, name) = match rel.rfind('/') {
                Some(k) => (rel[..=k].to_string(), rel[k + 1..].to_string()),
                None => (String::new(), rel.clone()),
            };
            let name = if *is_dir { format!("{name}/") } else { name };
            let row = crate::shell::palette_row(picked, crate::shell::Act::Look)
                .id(("quick", i))
                .cursor_default()
                .child(div().flex_none().w(px(16.)).flex().justify_center().text_color(dim).child(crate::icons::glyph(if *is_dir { "kind:dir" } else { "file" }, 12.)))
                .child(div().flex_none().max_w(gpui::relative(0.6)).overflow_hidden().text_ellipsis().whitespace_nowrap().child(name))
                .child(div().flex_1().min_w_0().whitespace_nowrap().overflow_hidden().text_ellipsis().text_size(px(12.)).text_color(dim).child(dir))
                // the pointer on a row chooses it, once it has moved
                .on_mouse_move(cx.listener(move |this, e: &gpui::MouseMoveEvent, _, cx| {
                    if this.quick.as_mut().is_some_and(|q| q.pointer(crate::shell::pointer_at(e), i)) {
                        cx.notify();
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.quick_pick(i, cx);
                        cx.stop_propagation();
                    }),
                );
            list = list.child(row);
        }
        if q.items.is_empty() {
            let why = match (&q.error, q.done, q.filter.trim().is_empty()) {
                (Some(e), _, _) => e.clone(),
                (None, false, _) => "Looking…".into(),
                (None, true, true) => "Nothing here".into(),
                (None, true, false) => crate::shell::NOTHING.into(),
            };
            list = list.child(crate::shell::empty(why));
        }
        // how far the walk has got, and how many match
        let status = {
            let walked = if q.done { format!("{} entries", count(q.indexed)) } else { format!("Indexing… {}", count(q.indexed)) };
            let capped = if q.capped { " (stopped there: type more of the path)" } else { "" };
            if q.filter.trim().is_empty() {
                format!("{walked}{capped}")
            } else {
                format!("{} matching · {walked}{capped}", count(q.matched))
            }
        };
        let does = (!q.items.is_empty()).then_some("open");
        let foot = crate::shell::foot(Some(status.into_any_element()), &crate::shell::foot_keys(does, None));
        let panel = crate::shell::palette_panel()
            .child(self.overlay_mark())
            .child(field)
            .child(list)
            .child(foot)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        Some(deferred(crate::shell::palette_place(panel)).with_priority(2).into_any_element())
    }
}

#[cfg(test)]
impl QuickOpen {
    /// A listing with `n` matches come, no host behind it.
    pub(crate) fn with(n: usize) -> QuickOpen {
        let items = (0..n).map(|i| (format!("src/f{i}.rs"), false)).collect();
        QuickOpen { id: 1, root: "/x/".into(), filter: LineEdit::new(), gen: 1, limit: PAGE, shown: 1, items, matched: n as u64, indexed: n as u64, done: true, capped: false, error: None, list: List::new(ROWS), caret_since: Instant::now(), blinked: true, local: None }
    }
}

#[cfg(test)]
mod tests {
    use super::{count, QuickOpen};
    use crate::list::{Move, ROWS};

    #[test]
    fn what_came_is_gone_through_to_its_end_a_view_at_a_time() {
        let mut q = QuickOpen::with(30);
        q.go(Move::Up);
        assert_eq!((q.list.cursor, q.list.top), (0, 0));
        q.go(Move::PageDown);
        q.go(Move::PageDown);
        q.go(Move::PageDown);
        assert_eq!((q.list.cursor, q.list.view(30)), (29, 30 - ROWS..30));
        q.go(Move::Down);
        assert_eq!(q.list.cursor, 29, "the last is the end");
        // fewer came (a key typed): the cursor on the last there is
        q.items.truncate(4);
        q.list.settle(4, |_| true);
        assert_eq!((q.list.cursor, q.list.top), (3, 0));
    }

    #[test]
    fn counts_have_their_thousands_set_apart() {
        assert_eq!((count(0), count(999), count(1000), count(1234567)), ("0".into(), "999".into(), "1,000".into(), "1,234,567".into()));
    }
}
