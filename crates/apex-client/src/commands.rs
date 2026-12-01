//! ⌘⇧P: a palette of commands to run in the window under the pointer
//! (where it was when the palette came up) -- the words in its tag, the
//! tools that apply to it (the B4 menu's), the commands run lately
//! anywhere in the session, and apex's own -- fuzzy-matched as typed, by
//! the scorer the other pickers match with (`apex_core::fuzzy`), apex's
//! own by the words people look for them by too (`save` finds `Put`),
//! each saying what it does. Return runs the one chosen as B2 would run
//! it there; the last row, and ⇧↩ from any, what was typed. Every match
//! is listed and its rows are gone through as every picker's are
//! (`list`), a view at a time.

use std::time::Instant;

use gpui::prelude::*;
use gpui::{deferred, div, px, AnyElement, Context, MouseButton};

use apex_core::*;

use crate::app::Acme;
use crate::field::{Edited, LineEdit};
use crate::list::{List, Move, Which, ROWS};

/// Where a command in the palette comes from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Origin {
    Tag,
    Tool,
    Recent,
    Apex,
}

impl Origin {
    fn glyph(self) -> &'static str {
        match self {
            Origin::Tag => "›",
            Origin::Tool => "⚙",
            Origin::Recent => "↺",
            Origin::Apex => "▸",
        }
    }
    fn word(self) -> &'static str {
        match self {
            Origin::Tag => "in its tag",
            Origin::Tool => "tool",
            Origin::Recent => "run lately",
            Origin::Apex => "apex",
        }
    }
}

/// What apex's own commands do, and the words they are looked for by
/// besides their names: the name, what it says, its other names.
pub const ABOUT: &[(&str, &str, &[&str])] = &[
    ("Put", "Save this window's file", &["save", "write"]),
    ("Putall", "Save every changed file", &["save all", "write all"]),
    ("Get", "Read the file again from disk", &["reload", "revert", "refresh"]),
    ("Del", "Close this window", &["close"]),
    ("Delete", "Close this window, changed or not", &["force close"]),
    ("Delcol", "Close this column", &["close column"]),
    ("Snarf", "Copy the selection", &["copy"]),
    ("Cut", "Cut the selection", &[]),
    ("Paste", "Paste over the selection", &[]),
    ("Undo", "Undo the last change", &[]),
    ("Redo", "Do again what was undone", &[]),
    ("Look", "Find the selection, or the word given", &["find", "search"]),
    ("Edit", "Run an Edit command", &["sam", "replace", "substitute"]),
    ("New", "A new window", &["open", "create"]),
    ("Newcol", "A new column", &["split", "column"]),
    ("Newterm", "A new terminal", &["shell", "terminal"]),
    ("Win", "A new terminal", &["shell", "terminal"]),
    ("Zerox", "Another window on this text", &["duplicate", "clone"]),
    ("Stash", "Put this window in the stash", &["minimize", "hide"]),
    ("Kill", "Stop a running command", &["stop", "cancel"]),
    ("Sort", "Sort the column's windows by name", &[]),
    ("Font", "Switch between the proportional and fixed faces", &["monospace"]),
    ("Indent", "Autoindent on or off", &["autoindent"]),
    ("Tab", "The tab's width", &["tab width"]),
    ("ID", "Say this window's number", &["window id"]),
    ("Dump", "Write the session's layout to a file", &[]),
    ("Load", "Read a session's layout from a file", &[]),
    ("View", "Show this window another way, where a tool offers one", &["preview"]),
    ("Send", "Send what is in the input strip", &["submit"]),
    ("Back", "Go back to where the last jump left from", &["previous", "return"]),
    ("Fwd", "Go forward again after going back", &["forward", "next"]),
    ("Exit", "Close apex's window; the session stays", &["quit"]),
    ("Addr", "Copy the address of this place, for B3 anywhere", &["address", "link", "copy link"]),
    ("Reopen", "Open again the window closed last", &["undo close", "restore", "recently closed"]),
    ("Open", "Open this page in the Mac's browser", &["browser", "safari", "open in browser", "external"]),
    ("Inspect", "Open the Web Inspector on this page", &["devtools", "developer tools", "web inspector", "console", "debug"]),
    ("Seen", "Mark all seen: what is done or failed, in every session", &["mark all seen", "mark all read", "read", "dismiss"]),
];

/// The commands that are this client's own to run, beside the session's
/// (`plumb::BUILTINS`).
pub const OWN: &[&str] = &["Addr", "Reopen", "Seen", "Open", "Inspect"];

/// Those of them that are a page's: offered only there -- Open on a page
/// at an address, Inspect on any page.
pub const PAGE: &[&str] = &["Open", "Inspect"];

/// What a command says it does and its other names, if it is apex's own
/// (by its first word: `Edit ,d` is `Edit`).
pub fn about(command: &str) -> Option<(&'static str, &'static [&'static str])> {
    let word = command.split_whitespace().next()?;
    ABOUT.iter().find(|(n, _, _)| *n == word).map(|(_, says, also)| (*says, *also))
}

/// A row of the palette: a command gathered (and the other name of it
/// that what is typed matched, when its own did not), or what was typed
/// itself, to be run as it stands.
#[derive(Clone, PartialEq, Debug)]
pub enum Row {
    Command(String, Origin, Option<&'static str>),
    Typed(String),
}

impl Row {
    /// What Return on it runs.
    pub fn text(&self) -> &str {
        match self {
            Row::Command(t, _, _) | Row::Typed(t) => t,
        }
    }
}

/// The whole commands in a tag's text: its words taken together between
/// bars standing alone (acme's `Del Snarf | Look`) and between gaps of
/// two spaces or more, where there are two words or more -- `git diff`,
/// not `git` and `diff`. (A bar hard against a word is that command's
/// own, a pipe: `|fmt`.)
pub fn tag_commands(tag: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in tag.lines() {
        for gap in line.split("  ") {
            let words: Vec<&str> = gap.split_whitespace().collect();
            for run in words.split(|w| *w == "|") {
                if run.len() >= 2 {
                    out.push(run.join(" "));
                }
            }
        }
    }
    out
}

/// What one of apex's own commands found by another of its names gives
/// up to one found by its own: a little, so `Put` typed is Put before it
/// is anything `put` is another word for.
const BY_ANOTHER_NAME: f64 = 0.15;
/// And one found by what it says: all that a name has over a path's
/// folders in the scorer, which is more than any match can make up -- it
/// comes after every command found by a name.
const BY_WHAT_IT_SAYS: f64 = 1.0;

/// A command as the scorer is to read it. The scorer reads paths, and
/// likes a match in what follows the last `/` a whole step over one
/// before it; a command is no path -- `cargo test -p crates/apex-core`
/// is not named `apex-core` -- so its slashes are read as spaces, in the
/// command and in what is typed alike, and all of it is its name.
fn flat(s: &str) -> String {
    s.replace('/', " ")
}

/// The rows for `q` typed over `items`: every command matching, best
/// first (ties in the order they were gathered: the tag's, the tools',
/// those run lately, apex's own), and then what was typed, unless it is
/// one of them as it stands. With nothing typed, all of them as
/// gathered. Matched by `apex_core::fuzzy`, as every picker matches. A
/// command of apex's own is matched by its name, by its other names a
/// little behind (`BY_ANOTHER_NAME`), and by what it says behind all of
/// those (`BY_WHAT_IT_SAYS`; and only by three letters or more, which a
/// sentence matches too easily).
pub fn rows(items: &[(String, Origin)], q: &str) -> Vec<Row> {
    let q = q.trim();
    if q.is_empty() {
        return items.iter().map(|(text, from)| Row::Command(text.clone(), *from, None)).collect();
    }
    let query = apex_core::fuzzy::Query::new(&flat(q));
    let mut scorer = apex_core::fuzzy::Scorer::default();
    let mut m: Vec<(f64, usize, Row)> = Vec::new();
    for (i, (text, from)) in items.iter().enumerate() {
        let mut best = scorer.score(&query, &flat(text)).map(|s| (s, None));
        if let Some((says, also)) = about(text) {
            for a in also {
                if let Some(s) = scorer.score(&query, a).map(|s| s - BY_ANOTHER_NAME) {
                    if best.is_none_or(|(b, _)| s > b) {
                        best = Some((s, Some(*a)));
                    }
                }
            }
            if q.chars().count() >= 3 {
                if let Some(s) = scorer.score(&query, says).map(|s| s - BY_WHAT_IT_SAYS) {
                    if best.is_none_or(|(b, _)| s > b) {
                        best = Some((s, None));
                    }
                }
            }
        }
        if let Some((s, by)) = best {
            m.push((s, i, Row::Command(text.clone(), *from, by)));
        }
    }
    m.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal).then(a.1.cmp(&b.1)));
    let mut out: Vec<Row> = m.into_iter().map(|(_, _, r)| r).collect();
    if !out.iter().any(|r| r.text() == q) {
        out.push(Row::Typed(q.to_string()));
    }
    out
}

pub struct Commands {
    /// Where the command runs.
    pub ctx: ExecCtx,
    /// What that is called, for the field's hint.
    pub target: String,
    pub items: Vec<(String, Origin)>,
    pub filter: LineEdit,
    /// The cursor and the rows in view (`List`: every picker's).
    pub list: List,
    /// A row has been chosen: something typed, or the cursor moved. Until
    /// then Return runs nothing -- the palette opened and Return pressed
    /// is not a wish for whatever happens to be first.
    pub chosen: bool,
    pub caret_since: Instant,
}

impl Commands {
    /// The palette's rows for what is typed (`rows`).
    pub fn matches(&self) -> Vec<Row> {
        rows(&self.items, self.filter.trim())
    }

    fn caret_on(&self) -> bool {
        (self.caret_since.elapsed().as_millis() / 530) % 2 == 0
    }

    /// The cursor moved as `m` says (`List::go`) -- but the first move
    /// of any kind only chooses the row the cursor is on: until then no
    /// row was chosen.
    pub fn go(&mut self, m: Move) {
        if std::mem::replace(&mut self.chosen, true) {
            self.list.go(m, self.matches().len(), |_| true);
        }
    }

    /// The wheel turned `rows` rows: the rows in view moved. Whether
    /// they did.
    pub fn wheel(&mut self, rows: f32) -> bool {
        self.list.wheel(rows, self.matches().len())
    }

    /// The pointer at `at` over row `i`: chosen, once it has moved --
    /// the row the cursor was on too, which until then was not. Whether
    /// anything changed.
    pub fn pointer(&mut self, at: (f32, f32), i: usize) -> bool {
        let was = (self.list.cursor, self.chosen);
        if self.list.heeds(at) {
            self.list.cursor = i;
            self.chosen = true;
        }
        (self.list.cursor, self.chosen) != was
    }
}

impl Acme {
    /// ⌘⇧P: the palette, for the window under the pointer.
    pub fn open_commands(&mut self, cx: &mut Context<Self>) {
        if self.again(Which::Commands, cx) {
            return;
        }
        let w = self.command_target();
        let ctx = w.map(ExecCtx::Window).unwrap_or(ExecCtx::Top);
        let target = w.map(|w| crate::sidebar::names(&self.node, w).0).unwrap_or_else(|| "the session".into());
        let mut items: Vec<(String, Origin)> = Vec::new();
        let add = |items: &mut Vec<(String, Origin)>, s: &str, f: Origin| {
            let s = s.trim();
            if !s.is_empty() && s != "|" && !items.iter().any(|(t, _)| t == s) {
                items.push((s.to_string(), f));
            }
        };
        if let Some(w) = w {
            // its tag's words, the user's, then apex's verbs for it -- Del
            // among them, which is not what a list should begin with
            if let Ok(win) = self.node.state.window(w) {
                if let Ok(tag) = self.node.state.buffer(win.tag) {
                    // its commands of several words whole, then its words
                    let tag = tag.text.to_string();
                    for whole in tag_commands(&tag) {
                        add(&mut items, &whole, Origin::Tag);
                    }
                    for word in tag.split_whitespace() {
                        add(&mut items, word, Origin::Tag);
                    }
                }
            }
            for v in apex_core::plumb::verbs_for(&self.node.state.meta.rules, &self.node.window_path(w), self.node.window_kind(w), Some(w), self.node.window_owner(w)) {
                add(&mut items, &v, Origin::Tool);
            }
            for v in self.node.window_verbs(w) {
                add(&mut items, v, Origin::Tag);
            }
        }
        // what was run lately, anywhere: the newest first
        let mut recent: Vec<(Seq, String)> = self.node.state.windows.values().flat_map(|win| win.execs.iter().map(|(s, e)| (*s, e.text.clone()))).collect();
        recent.extend(self.node.state.layout.execs.iter().map(|(s, (_, e))| (*s, e.text.clone())));
        recent.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, t) in recent.into_iter().take(40) {
            add(&mut items, &t, Origin::Recent);
        }
        let (at_address, page) = w.map_or((false, false), |w| (self.node.is_url_page(w), self.node.is_url_page(w) || self.node.is_buffer_page(w)));
        for b in apex_core::plumb::BUILTINS.iter().chain(OWN).filter(|b| !PAGE.contains(b) || at_address || (page && **b == "Inspect")) {
            add(&mut items, b, Origin::Apex);
        }
        self.commands = Some(Commands { ctx, target, items, filter: LineEdit::new(), list: List::new(ROWS), chosen: false, caret_since: Instant::now() });
        cx.notify();
    }

    /// The window under the pointer, else the one last selected in.
    fn command_target(&self) -> Option<WindowId> {
        // the window with the keys, which is the one ringed -- a page the
        // pointer is on, which gpui last saw somewhere else, among them
        if let Some(w) = self.key_window() {
            return Some(w);
        }
        let (x, y) = self.row_pt(self.last_mouse);
        let l = &self.node.state.layout;
        l.cols.iter().enumerate().filter(|(ci, _)| l.shows(*ci)).flat_map(|(_, c)| c.wins.iter().filter(move |s| !c.hides(s.window))).find(|s| s.r.contains(x, y)).map(|s| s.window).or_else(|| self.node.seltext.and_then(|v| v.window()))
    }

    pub fn commands_key(&mut self, key: &str, ch: Option<&str>, mods: &gpui::Modifiers, cx: &mut Context<Self>) {
        let Some(c) = self.commands.as_mut() else { return };
        c.caret_since = Instant::now();
        match key {
            "escape" => self.commands = None,
            "enter" => {
                // nothing typed and no row gone to: nothing is asked for
                if !c.chosen {
                    cx.notify();
                    return;
                }
                // ⇧↩: what was typed, whatever is chosen
                let typed = c.filter.trim().to_string();
                let text = if mods.shift { typed } else { c.matches().get(c.list.cursor).map(|r| r.text().to_string()).unwrap_or(typed) };
                self.run_command(text, cx);
                return;
            }
            _ => match Move::of(key, mods.control, mods.platform, mods.shift) {
                // (the first of these chooses the row the cursor is on)
                Some(m) => c.go(m),
                None => match c.filter.key(key, ch, mods) {
                    Edited::Changed => {
                        c.list.start();
                        c.chosen = !c.filter.trim().is_empty();
                    }
                    Edited::Moved => {}
                    Edited::No => return,
                },
            },
        }
        cx.notify();
    }

    fn run_command(&mut self, text: String, cx: &mut Context<Self>) {
        let Some(c) = self.commands.take() else { return };
        // Addr chosen where there is no window to name: the palette's key
        // found nothing to do, and beeps (the word typed and run there
        // says so in +Errors)
        if text.trim() == "Addr" && self.address_of(c.ctx).is_none() {
            crate::attention::beep();
        } else if !text.is_empty() {
            self.execute(c.ctx, &text, cx);
            self.after();
        }
        cx.notify();
    }

    /// The palette, centred over the window as the picker is.
    pub fn commands_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = self.commands.as_ref()?;
        let hint = format!("Run a command in {}…", c.target);
        let field = crate::shell::palette_field(crate::field::field_view(&c.filter, c.caret_on(), &hint, true));
        let mut list = div().id("command-rows").flex().flex_col().px(px(6.)).pb(px(6.)).on_scroll_wheel(cx.listener(|this, e: &gpui::ScrollWheelEvent, _, cx| {
            if this.commands.as_mut().is_some_and(|c| c.wheel(crate::shell::wheel_rows(e))) {
                cx.notify();
            }
            cx.stop_propagation();
        }));
        let matches = c.matches();
        // the rows in view alone: the keys and the wheel reach the rest
        let view = c.list.view(matches.len());
        for (i, row) in matches.iter().enumerate().skip(view.start).take(view.len()) {
            // (no row is chosen until something is typed or the cursor moved)
            let picked = c.chosen && i == c.list.cursor;
            let dim = crate::shell::palette_dim(picked, crate::shell::Act::Exec);
            let t = row.text().to_string();
            // its glyph, what it runs, and what that is: what one of apex's
            // own does (after the name it was found by, when not its own),
            // else where it came from
            let (glyph, text, says) = match row {
                Row::Command(text, from, by) => {
                    let says = match (about(text), by) {
                        (Some((says, _)), Some(by)) => format!("{by} — {says}"),
                        (Some((says, _)), None) => says.to_string(),
                        (None, _) => from.word().to_string(),
                    };
                    (from.glyph(), text.clone(), says)
                }
                Row::Typed(text) => ("↩", text.clone(), "run as typed  ⇧↩".to_string()),
            };
            list = list.child(
                crate::shell::palette_row(picked, crate::shell::Act::Exec)
                    .id(("command", i))
                    .cursor_default()
                    .child(div().flex_none().w(px(16.)).flex().justify_center().text_size(px(12.)).text_color(dim).child(glyph))
                    .child(div().flex_none().max_w(px(360.)).truncate().child(text))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(dim).child(says))
                    // the pointer on a row chooses it, once it has moved
                    .on_mouse_move(cx.listener(move |this, e: &gpui::MouseMoveEvent, _, cx| {
                        if this.commands.as_mut().is_some_and(|c| c.pointer(crate::shell::pointer_at(e), i)) {
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.run_command(t.clone(), cx);
                            cx.stop_propagation();
                        }),
                    ),
            );
        }
        // nothing typed and nothing gathered
        if matches.is_empty() {
            list = list.child(crate::shell::empty(crate::shell::NOTHING));
        }
        // how many there are, when not all are in view, and what the
        // keys do here
        let commands = matches.iter().filter(|r| matches!(r, Row::Command(..))).count();
        let left = (matches.len() > view.len()).then(|| div().child(if c.filter.trim().is_empty() { format!("{commands} commands") } else { format!("{commands} matching") }).into_any_element());
        let foot = crate::shell::foot(left, &crate::shell::foot_keys((!matches.is_empty()).then_some("run"), Some("⇧↩ run as typed")));
        // (a press in the panel, off its rows, is not a press off it)
        let panel = crate::shell::palette_panel().child(self.overlay_mark()).child(field).child(list).child(foot).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        Some(deferred(crate::shell::palette_place(panel)).with_priority(2).into_any_element())
    }
}

#[cfg(test)]
impl Commands {
    /// The palette over `items`, for no window, as it opens.
    pub(crate) fn with(items: Vec<(String, Origin)>) -> Commands {
        Commands { ctx: ExecCtx::Top, target: "the session".into(), items, filter: LineEdit::new(), list: List::new(ROWS), chosen: false, caret_since: Instant::now() }
    }
}

#[cfg(test)]
mod tests {
    use super::{about, rows, tag_commands, Commands, Origin, Row, ABOUT};
    use crate::list::{Move, ROWS};

    /// The palette over `items` with `q` typed, in no window.
    fn palette(items: Vec<(String, Origin)>, q: &str) -> Commands {
        let mut c = Commands::with(items);
        c.filter = q.into();
        c.chosen = !q.is_empty();
        c
    }

    fn items() -> Vec<(String, Origin)> {
        let mut v = vec![("make".to_string(), Origin::Recent)];
        v.extend(apex_core::plumb::BUILTINS.iter().map(|b| (b.to_string(), Origin::Apex)));
        v
    }

    #[test]
    fn apexs_commands_are_found_by_the_words_people_use() {
        // the name it goes by elsewhere: the acme one first, and said
        for (typed, want) in [("save", "Put"), ("close", "Del"), ("copy", "Snarf"), ("reload", "Get"), ("find", "Look"), ("quit", "Exit")] {
            let r = rows(&items(), typed);
            assert_eq!(r[0].text(), want, "{typed}");
            assert!(matches!(&r[0], Row::Command(_, _, Some(by)) if by.starts_with(typed)), "{typed}: {:?}", r[0]);
        }
        // its own name beats another's other name
        assert_eq!(rows(&items(), "Put")[0], Row::Command("Put".into(), Origin::Apex, None));
        // and what it says finds it, behind names
        assert!(rows(&items(), "changed").iter().any(|r| r.text() == "Putall"));
        // every one of apex's own says what it does, and only they do
        for b in apex_core::plumb::BUILTINS {
            assert!(about(b).is_some(), "{b}");
        }
        for (n, _, _) in ABOUT {
            assert!(apex_core::plumb::is_builtin(n) || super::OWN.contains(n), "{n}");
        }
        assert!(about("Edit ,d").is_some() && about("make").is_none());
    }

    #[test]
    fn what_was_typed_can_always_be_run() {
        // a match on screen does not take its place: it is the last row
        let r = rows(&items(), "make test");
        assert_eq!(r.last(), Some(&Row::Typed("make test".into())));
        let r = rows(&items(), "mak");
        assert_eq!(r[0].text(), "make");
        assert_eq!(r.last(), Some(&Row::Typed("mak".into())));
        // but not beside the same thing as a command, nor with nothing typed
        assert!(!rows(&items(), "make").iter().any(|r| matches!(r, Row::Typed(_))));
        assert!(!rows(&items(), " ").iter().any(|r| matches!(r, Row::Typed(_))));
        // nothing matching: it is the only row
        assert_eq!(rows(&items(), "zzqx"), vec![Row::Typed("zzqx".into())]);
    }

    #[test]
    fn every_match_is_listed_and_the_fortieth_of_sixty_is_come_to() {
        let many: Vec<(String, Origin)> = (0..60).map(|i| (format!("cmd{i}"), Origin::Recent)).collect();
        // nothing typed: all of them, as gathered
        assert_eq!(rows(&many, "").len(), 60);
        // typed: all sixty match, and what was typed after them
        let mut c = palette(many.clone(), "cmd");
        assert_eq!((c.matches().len(), c.matches().last().cloned()), (61, Some(Row::Typed("cmd".into()))));
        // twelve in view, and the keys go through the rest: the first
        // press chooses the row the cursor is on, each after moves it
        assert_eq!(c.list.view(61), 0..ROWS);
        c.chosen = false;
        c.go(Move::Down);
        assert_eq!((c.chosen, c.list.cursor), (true, 0));
        for _ in 0..39 {
            c.go(Move::Down);
        }
        assert_eq!(c.list.cursor, 39);
        assert!(c.list.view(61).contains(&39), "{:?}", c.list.view(61));
        assert!(matches!(&c.matches()[39], Row::Command(t, _, _) if t.starts_with("cmd")));
        // by pages, to the end: what was typed, which is the last row
        for _ in 0..3 {
            c.go(Move::PageDown);
        }
        assert_eq!((c.list.cursor, c.list.view(61)), (60, 61 - ROWS..61));
        c.go(Move::Down);
        assert_eq!(c.list.cursor, 60);
        // the wheel moves the rows and not the cursor
        assert!(c.wheel(-20.));
        assert_eq!((c.list.cursor, c.list.top), (60, 29));
        // the pointer, moved onto a row, chooses it -- and before any
        // key, the row the cursor is already on
        let mut c = palette(many, "");
        assert!(!c.chosen);
        assert!(!c.pointer((10., 10.), 0), "the palette came up under it");
        assert!(c.pointer((10., 14.), 0));
        assert!(c.chosen && c.list.cursor == 0);
        assert!(c.pointer((10., 80.), 2) && c.list.cursor == 2);
    }

    #[test]
    fn a_tags_commands_of_several_words_stay_whole() {
        assert_eq!(tag_commands("Look | git diff | cargo test"), vec!["git diff", "cargo test"]);
        assert_eq!(tag_commands("Look  git diff  Edit ,d"), vec!["git diff", "Edit ,d"]);
        // a pipe is its command's own, and single-spaced words say nothing
        assert_eq!(tag_commands("Edit , |fmt"), vec!["Edit , |fmt"]);
        assert!(tag_commands("Look\nPut").is_empty());
    }

    #[test]
    fn commands_are_matched_as_every_picker_matches_with_their_own_order_at_equal_scores() {
        let from = |names: &[&str], o: Origin| names.iter().map(|n| (n.to_string(), o)).collect::<Vec<_>>();
        let texts = |r: Vec<Row>| r.iter().filter(|r| matches!(r, Row::Command(..))).map(|r| r.text().to_string()).collect::<Vec<_>>();
        // letters in order, case aside; what holds none of them is not listed
        assert_eq!(texts(rows(&from(&["Putall", "Put", "Snarf"], Origin::Apex), "pa")), ["Putall"]);
        // the start of a word beats the middle of one, a run beats
        // scattered letters, and the whole of a name beats a part
        assert_eq!(texts(rows(&from(&["Snarf|Up", "Put"], Origin::Tag), "p")), ["Put", "Snarf|Up"]);
        assert_eq!(texts(rows(&from(&["N e w", "Newcol", "New"], Origin::Tag), "new")), ["New", "Newcol", "N e w"]);
        // equal scores: as gathered, so one run lately is before apex's own
        let mut items = from(&["Look"], Origin::Tag);
        items.extend(from(&["make test"], Origin::Recent));
        items.extend(from(&["make test"], Origin::Apex));
        let r = rows(&items, "test");
        assert!(matches!(&r[0], Row::Command(t, Origin::Recent, None) if t == "make test"), "{r:?}");
        // a command is no path: one with a slash in it is found by its
        // first word as well as by its last, and by a slash typed
        let items = from(&["cargo test -p crates/apex-core", "Cut"], Origin::Recent);
        assert_eq!(texts(rows(&items, "cargo")), ["cargo test -p crates/apex-core"]);
        assert_eq!(texts(rows(&items, "c")), ["Cut", "cargo test -p crates/apex-core"], "the more of the name the better, not the last part's");
        assert_eq!(texts(rows(&items, "crates/apex")), ["cargo test -p crates/apex-core"]);
        // what apex's own says finds it after every name that matches
        let mut items = from(&["Putall"], Origin::Apex);
        items.extend(from(&["exchanged"], Origin::Recent));
        assert_eq!(texts(rows(&items, "changed")), ["exchanged", "Putall"]);
        // and never by fewer than three letters
        assert_eq!(texts(rows(&from(&["Putall"], Origin::Apex), "ch")), Vec::<String>::new());
    }
}
