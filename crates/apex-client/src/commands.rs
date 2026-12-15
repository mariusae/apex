//! ⌘P: a palette of commands to run in the window under the pointer
//! (where it was when the palette came up) -- the words in its tag, the
//! tools that apply to it (the B4 menu's), the commands run lately
//! anywhere in the session, and apex's own -- fuzzy-matched as typed, by
//! the scorer the other pickers match with (`apex_core::fuzzy`), apex's
//! own by the words people look for them by too (`save` finds `Put`),
//! each saying what it does. Return runs the one chosen as B2 would run
//! it there; the last row, and ⇧↩ from any, what was typed. Every match
//! is listed and its rows are gone through as every picker's are
//! (`list`), a view at a time.
//!
//! What a word of apex's says, its other names and whether it destroys
//! something are its row's in the table of apex's words
//! (`apex_core::words`); a tool's verb says what its rule says. The
//! rows are `Acme::rows_for`'s, which the B4 menu lists from too.
//!
//! A word that destroys something (Del, End, Kill) says so after what
//! it does, and is never what Return runs by default: unless what is
//! typed is its name whole, or another name of it whole, it is listed
//! after every match that destroys nothing, and where it is the first
//! row all the same no row is chosen until the cursor goes to one.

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
    /// A word the user has in the window's tag.
    Tag,
    /// A tool's verb, offered by a rule.
    Tool,
    /// One of the window's own words, which its tag draws as icons
    /// (`Node::window_verbs`).
    Own,
    Recent,
    /// One of apex's words (`apex_core::words`).
    Apex,
}

impl Origin {
    /// Its icon's name in `icons::ICONS`: a chevron for a word of the
    /// tag, a gear for a tool's, the clock run back for one run lately,
    /// the bolt for apex's own.
    fn glyph(self) -> &'static str {
        match self {
            Origin::Tag | Origin::Own => crate::icons::CHEVRON,
            Origin::Tool => "gear",
            Origin::Recent => "recent",
            Origin::Apex => "bolt",
        }
    }
    fn word(self) -> &'static str {
        match self {
            Origin::Tag | Origin::Own => "in its tag",
            Origin::Tool => "tool",
            Origin::Recent => "run lately",
            Origin::Apex => "apex",
        }
    }
}

/// What a command says it does and its other names, if its first word is
/// a row of the table of apex's words (`Edit ,d` is `Edit`).
pub fn about(command: &str) -> Option<(&'static str, &'static [&'static str])> {
    apex_core::words::word_of(command).map(|w| (w.says, w.also))
}

/// Whether `command` destroys something and `q`, what is typed, does not
/// ask for it whole -- by all of it, or, for the bare word, by another
/// of its names -- case aside. Such a row is no list's default.
pub fn held_back(command: &str, q: &str) -> bool {
    let Some(w) = apex_core::words::word_of(command).filter(|w| w.destroys.is_some()) else { return false };
    let asked = |name: &str| name.eq_ignore_ascii_case(q.trim());
    !(asked(command) || (command == w.name && w.also.iter().any(|a| asked(a))))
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
/// sentence matches too easily). A command that destroys something is
/// after every one that does not, unless it was asked for whole
/// (`held_back`).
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
    // what destroys, and was not asked for whole, after all that does not
    let (kept, held): (Vec<Row>, Vec<Row>) = m.into_iter().map(|(_, _, r)| r).partition(|r| !held_back(r.text(), q));
    let mut out: Vec<Row> = kept.into_iter().chain(held).collect();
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
    /// What the tools' verbs among them say, by their rules
    /// (`plumb::says`).
    pub said: std::collections::HashMap<String, String>,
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

    /// Whether what is typed chooses the first row, for Return to run:
    /// it does, unless that row destroys something and was not asked
    /// for whole (`held_back`) -- then no row is chosen until the cursor
    /// goes to one.
    pub fn typed_chooses(&self) -> bool {
        let q = self.filter.trim();
        !q.is_empty() && !self.matches().first().is_some_and(|r| matches!(r, Row::Command(..)) && held_back(r.text(), q))
    }

    /// What row `row` says beside its command: what one of apex's words
    /// does and destroys (after the name it was found by, when not its
    /// own), what a tool's verb's rule says, else where it came from.
    pub fn says(&self, row: &Row) -> String {
        match row {
            Row::Command(text, from, by) => match (apex_core::words::word_of(text), by) {
                (Some(w), Some(by)) => format!("{by} — {}", apex_core::words::says(w)),
                (Some(w), None) => apex_core::words::says(w),
                (None, _) => self.said.get(text).cloned().unwrap_or_else(|| from.word().to_string()),
            },
            Row::Typed(_) => "run as typed  ⇧↩".to_string(),
        }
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

/// The B4 menu's items of a window's rows (`Acme::rows_for`): the tools'
/// verbs for it, or, where no tool offers one, the window's own words --
/// those that destroy nothing first.
pub fn menu_items(rows: &[(String, Origin)]) -> Vec<String> {
    let of = |o: Origin| rows.iter().filter(|(_, from)| *from == o).map(|(t, _)| t.clone()).collect::<Vec<_>>();
    let tools = of(Origin::Tool);
    if !tools.is_empty() {
        return tools;
    }
    let (kept, held): (Vec<String>, Vec<String>) = of(Origin::Own).into_iter().partition(|t| !held_back(t, ""));
    kept.into_iter().chain(held).collect()
}

/// The item the B4 menu opens with under the pointer, where a click
/// alone runs it: the one chosen last, unless that destroys something --
/// then, and with none chosen yet, the first, if that destroys nothing.
///
/// `last` is what was chosen, the latest first: one of the hit list's
/// items is there only while there is a list, and the verb chosen
/// before it is the one to come back to.
pub fn menu_start(items: &[String], last: &[&str]) -> Option<usize> {
    let safe = |i: &usize| !held_back(&items[*i], "");
    last.iter().find_map(|l| items.iter().position(|i| i == l)).filter(safe).or(Some(0).filter(|i| *i < items.len()).filter(safe))
}

impl Acme {
    /// The commands there are to run in window `w`, or in none, each
    /// with where it comes from: the words of its tag (its commands of
    /// several words whole, then its words), its tools' verbs, its own
    /// words, what was run lately anywhere in the session, and apex's
    /// words that apply to a window of its kind (`words::WORDS`). Once
    /// each, in that order. What ⌘P lists, and what the B4 menu lists
    /// from (`menu_items`).
    pub fn rows_for(&self, w: Option<WindowId>) -> Vec<(String, Origin)> {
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
                if let Ok(tag) = self.node.state.buffer(win.showing().tag) {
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
            for v in apex_core::plumb::verbs_for(&self.node.state.meta.rules, &self.node.window_path(w), self.node.window_kind(w), Some(self.node.shown(w)), self.node.window_says(w)) {
                add(&mut items, &v, Origin::Tool);
            }
            for v in self.node.window_verbs(w) {
                add(&mut items, v, Origin::Own);
            }
        }
        // what was run lately, anywhere: the newest first
        let mut recent: Vec<(Seq, String)> = self.node.state.windows.values().flat_map(|win| win.execs.iter().map(|(s, e)| (*s, e.text.clone()))).collect();
        recent.extend(self.node.state.layout.execs.iter().map(|(s, (_, e))| (*s, e.text.clone())));
        recent.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, t) in recent.into_iter().take(40) {
            add(&mut items, &t, Origin::Recent);
        }
        // apex's own that are for this kind of window, or for none
        let kind = w.map(|w| self.node.window_sort(w));
        for word in apex_core::words::WORDS.iter().filter(|word| word.own() && word.applies(kind)) {
            add(&mut items, word.name, Origin::Apex);
        }
        items
    }

    /// What the rule that offers each tool's verb among `items` in `w`
    /// says of it.
    fn rules_say(&self, w: Option<WindowId>, items: &[(String, Origin)]) -> std::collections::HashMap<String, String> {
        let Some(w) = w else { return Default::default() };
        let (path, kind, owner) = (self.node.window_path(w), self.node.window_kind(w), self.node.window_says(w));
        items
            .iter()
            .filter(|(_, from)| *from == Origin::Tool)
            .filter_map(|(verb, _)| apex_core::plumb::rule_of(&self.node.state.meta.rules, verb, &path, kind, Some(self.node.shown(w)), owner).map(|r| (verb.clone(), apex_core::plumb::says(r))))
            .collect()
    }

    /// ⌘P: the palette, for the subject's window -- the one ringed, a
    /// page the pointer is on among them; else the last selected in.
    pub fn open_commands(&mut self, cx: &mut Context<Self>) {
        if self.again(Which::Commands, cx) {
            return;
        }
        let w = self.subject.window;
        // (a word chosen is run in the body the window shows)
        let ctx = w.map(|w| self.node.ctx_of(w)).unwrap_or(ExecCtx::Top);
        let target = w.map(|w| crate::sidebar::names(&self.node, w).0).unwrap_or_else(|| "the session".into());
        let items = self.rows_for(w);
        let said = self.rules_say(w, &items);
        self.commands = Some(Commands { ctx, target, items, said, filter: LineEdit::new(), list: List::new(ROWS), chosen: false, caret_since: Instant::now() });
        cx.notify();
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
                        c.chosen = c.typed_chooses();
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
        if text.trim() == "Addr" && !c.ctx.at().is_some_and(|at| self.node.pane(at).is_some()) {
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
        let mut list = div().id("command-rows").flex().flex_col().px(px(crate::shell::POPOVER_PAD)).pb(px(crate::shell::POPOVER_PAD)).on_scroll(cx.listener(|this, e: &gpui::ScrollEvent, _, cx| {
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
            // its glyph, what it runs, and what that is (`says`)
            let says = c.says(row);
            let (glyph, text) = match row {
                Row::Command(text, from, _) => (from.glyph(), text.clone()),
                Row::Typed(text) => ("return", text.clone()),
            };
            list = list.child(
                crate::shell::palette_row(picked, crate::shell::Act::Exec)
                    .id(("command", i))
                    .cursor_default()
                    .child(div().flex_none().w(px(16.)).flex().justify_center().text_color(dim).child(crate::icons::glyph(glyph, 12.)))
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
        Commands { ctx: ExecCtx::Top, target: "the session".into(), items, said: Default::default(), filter: LineEdit::new(), list: List::new(ROWS), chosen: false, caret_since: Instant::now() }
    }
}

#[cfg(test)]
mod tests {
    use super::{about, held_back, menu_items, menu_start, rows, tag_commands, Commands, Origin, Row};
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
        v.extend(apex_core::words::WORDS.iter().filter(|w| w.own()).map(|w| (w.name.to_string(), Origin::Apex)));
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
        // every one of apex's own says what it does: its row's line in
        // the table of apex's words, which is where these come from
        for b in apex_core::plumb::BUILTINS {
            assert_eq!(about(b).map(|a| a.0), apex_core::words::word_of(b).map(|w| w.says), "{b}");
        }
        assert!(about("Edit ,d").is_some() && about("make").is_none());
        // End, which no list had: found by its name and by what it is
        // looked for by, and it says what it does
        assert_eq!(rows(&items(), "End")[0].text(), "End");
        assert_eq!(rows(&items(), "end session")[0].text(), "End");
        assert!(about("End").is_some_and(|(says, _)| says.contains("session")));
        // Send says it is not one thing, and a tool's verb what its rule
        // says, where the table has no row for it
        let mut c = palette(vec![("Send".into(), Origin::Own), ("Shout".into(), Origin::Tool), ("Hum".into(), Origin::Tool)], "");
        c.said.insert("Shout".into(), "the agent tool's".into());
        let says: Vec<String> = c.matches().iter().map(|r| c.says(r)).collect();
        assert!(says[0].contains("by where it is run"), "{says:?}");
        assert_eq!(&says[1..], ["the agent tool's", "tool"]);
    }

    #[test]
    fn a_word_that_destroys_says_so_and_is_never_what_return_runs_by_default() {
        let destroys = |r: &Row| apex_core::words::word_of(r.text()).is_some_and(|w| w.destroys.is_some());
        // a letter or two that begin End, Exit, Del and Kill: every
        // match that destroys nothing is before any that does
        for q in ["e", "en", "ex", "d", "de", "k", "ki", "dele", "g", "clos", "qui"] {
            let r = rows(&items(), q);
            let commands: Vec<&Row> = r.iter().filter(|r| matches!(r, Row::Command(..))).collect();
            let first = commands.iter().position(|r| destroys(r)).unwrap_or(commands.len());
            assert!(commands[first..].iter().all(|r| destroys(r)), "{q}: {commands:?}");
            // and Return, with nothing gone to, runs none of them
            let c = palette(items(), q);
            assert!(!c.typed_chooses() || !destroys(&r[0]), "{q}: {:?}", r[0]);
        }
        // its name whole, or another name of it whole, asks for it
        for (q, want) in [("End", "End"), ("end", "End"), ("del", "Del"), ("close", "Del"), ("quit", "Exit"), ("kill", "Kill"), ("Delcol", "Delcol"), ("reload", "Get")] {
            assert_eq!(rows(&items(), q)[0].text(), want, "{q}");
            assert!(palette(items(), q).typed_chooses(), "{q}");
        }
        // where only what destroys matches, it is the first row, and no
        // row is chosen until the cursor goes to one
        let mut c = palette(vec![("Del".into(), Origin::Own), ("Delcol".into(), Origin::Apex)], "delc");
        assert_eq!(c.matches(), [Row::Command("Delcol".into(), Origin::Apex, None), Row::Typed("delc".into())]);
        c.chosen = c.typed_chooses();
        assert!(!c.chosen);
        c.go(Move::Down);
        assert_eq!((c.chosen, c.list.cursor), (true, 0));
        // a command run lately that begins with such a word is one too,
        // and asked for by all of it
        assert!(held_back("Kill make", "kill") && !held_back("Kill make", "kill make") && !held_back("make", "m"));
        assert!(held_back("Del", "") && !held_back("Put", ""));
        // and it says what it destroys after what it does
        let c = palette(items(), "");
        let says = |name: &str| c.says(&Row::Command(name.into(), Origin::Apex, None));
        assert!(says("Del").starts_with("Close this window · destroys the window"), "{}", says("Del"));
        assert!(says("End").contains("destroys the session"));
        assert_eq!(says("Put"), "Save this window's file");
        assert!(c.says(&Row::Command("Del".into(), Origin::Apex, Some("close"))).starts_with("close — Close this window · destroys"));
    }

    #[test]
    fn the_b4_menu_is_a_windows_tools_verbs_or_else_its_own_words() {
        let from = |names: &[&str], o: Origin| names.iter().map(|n| (n.to_string(), o)).collect::<Vec<_>>();
        let mut rows = from(&["Look", "make"], Origin::Tag);
        rows.extend(from(&["Del", "Snarf", "Undo", "Put"], Origin::Own));
        rows.extend(from(&["New", "Exit"], Origin::Apex));
        // no tool offers a verb: its own words, what destroys last
        let own = menu_items(&rows);
        assert_eq!(own, ["Snarf", "Undo", "Put", "Del"]);
        // with tools' verbs, those alone, as it was
        let mut with = rows.clone();
        with.extend(from(&["Preview", "Outline"], Origin::Tool));
        assert_eq!(menu_items(&with), ["Preview", "Outline"]);
        assert!(menu_items(&from(&["Look"], Origin::Tag)).is_empty());
        // a click alone repeats the last choice, but never Del
        assert_eq!(menu_start(&own, &["Put"]), Some(2));
        assert_eq!(menu_start(&own, &["Del"]), Some(0));
        // the hit list's, while there is a list; then the verb before it
        let with = [own.clone(), vec!["Next".to_string(), "Prev".into(), "Hits".into()]].concat();
        assert_eq!(menu_start(&with, &["Next", "Put"]), Some(own.len()));
        assert_eq!(menu_start(&own, &["Next", "Put"]), Some(2));
        assert_eq!(menu_start(&own, &[]), Some(0));
        assert_eq!(menu_start(&["Del".to_string()], &[]), None, "nothing under the pointer");
        assert_eq!(menu_start(&[], &[]), None);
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
