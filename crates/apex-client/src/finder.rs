//! Going to a window: the windows' menu (⌘⇧A; the chevron at the
//! sidebar's foot) and the finder over every session (⌘⇧O).
//!
//! The menu is a browser's tab search: a popover over the foot, its field
//! at the top, then this session's open windows (files, directories,
//! terminals, win, pages), the latest used first, a handful and the rest
//! behind "Show all"; the other sessions, a row each by name, to switch
//! to -- the ones open in the app, the latest settled on first, then
//! those known on their hosts and not open, fainter, as the sidebar has
//! them; the windows closed lately in this session (the last fifty, each
//! once, kept per session on this machine: `Closed` -- a file, a
//! directory, a page, a terminal, a transcript, and how each is opened
//! again, `Reopen`); and rows that lead on -- every session's windows
//! (⌘⇧O), files (⌘O). What is here comes before what
//! is elsewhere, and what is open before what would have to be opened
//! again. An open window is its name, and where it is when the name
//! does not say which it is (two Outputs, two `mod.rs`: `sidebar::
//! apart`). A session is its name alone: its windows are not listed and
//! not found from the menu, which is what ⌘⇧O is for.
//!
//! Typed in, the menu is one list over this session's windows, the
//! sessions' names and what was closed, ranked the way Zed's file finder
//! ranks: a fuzzy score over the whole path that likes the file name
//! best, matches at word starts and after `/` next, runs of consecutive
//! matches, and pays for gaps and for the wrong case; a window before a
//! session and a session before what was closed at equal scores. A
//! window's label (its own, or Errors and Preview, as its tag has it) is
//! matched too, on its own as a name. After those, the sections it
//! matches of the window the keys were in when the menu opened: its
//! outline (`apex_server::outline`, as its scrollbar shows it -- a
//! file's symbols, a terminal's commands, a page's headings or an
//! agent's turns), by title, or the window's name and the title. Picked,
//! the window is shown at the entry. With nothing typed they are not
//! listed: the Outline command and the scrollbar's stops show an outline.
//!
//! ⌘P was a list of its own once, the finder over this session alone: the
//! menu has its place, and the key is the command palette's now.
//!
//! ⌘⇧O is the finder, a palette, across every tab of the window: the
//! windows open in each session the tabs hold (this one's and the parked
//! ones', from each one's replica), and each one's files closed lately;
//! each row says which tab it is in, this one marked so, and a pick in
//! another tab switches there first. With nothing typed, what is open in
//! layout order, the window the keys are in with its outline under it,
//! and the list starts on the entry it is showing, so ↑↩ goes to the
//! section before and ↓↩ to the one after; with a query, the windows,
//! the closed, and the sections of every window of this session, ranked
//! together, open windows before closed files and this tab before the
//! others at equal scores.
//!
//! Typed in, both end with what was typed itself, as ⌘P's list does:
//! "Open “x”", which plumbs the text as B3 on it would in the window the
//! keys were in -- a path opens, an address goes, a word is looked for
//! -- so Return with nothing matching does something, and ⇧↩ is that row
//! from any other. It is always there and always last: a match does not
//! take its place, and End is one key to it. In the menu a name that
//! could be a session's and is none's on this session's host has "New
//! session “x”" after it, which is ⌘T's making of one (`shell::Row::
//! Create`); a name the picker would refuse is not offered.
//!
//! The rows of both are gone through as every picker's are (`list`): the
//! cursor stops at the ends, over the menu's headings, and is kept in
//! view; the wheel moves the rows; the pointer chooses a row once it has
//! moved; and the key that brought either up puts it away. A foot says
//! what Return does to the row chosen.
//!
//! What either lists is gathered when it opens (the menu's sessions
//! again as the caret blinks, from what the sidebar already has in
//! hand); the rows are ranked once a keystroke, not a frame, and no
//! session is walked for one. Only the rows in view are made.
//! ⌘⇧T opens the last window closed again.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{deferred, div, prelude::*, px, rgb, Context, MouseButton};

use apex_core::*;
use apex_server::providers::SessionUrl;

use crate::activity::Look;
use crate::app::Acme;
use crate::list::{List, Move, Which};
use crate::pool::TabId;
use crate::shell::BLINK;

/// How many closed windows a session remembers.
const KEEP: usize = 50;
/// How long what a closed window held, and no file does, is kept.
const KEPT_FOR: u64 = 24 * 60 * 60;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// The window's path (a file's, `dir/`, a terminal's directory, a URL).
    pub name: String,
    /// Its label, shown for it where it has one (a terminal's, a tool's
    /// pane's).
    pub label: Option<String>,
    /// What the menu's row calls it (`sidebar::title`, a closed one's
    /// `Closed::title`), where that is neither of those: a terminal by
    /// what its program calls its work (an agent's conversation), a page
    /// by its own title. What is shown is what is found by.
    pub title: Option<String>,
    /// The window, when one is open on it.
    pub window: Option<WindowId>,
    pub kind: WinKind,
    /// The tab it is in, across the tabs (⌘⇧O): the tab and its label;
    /// none in the menu, which lists this session's alone.
    pub tab: Option<(TabId, String)>,
    /// A window closed lately, not open now: what is opened again.
    pub closed: Option<Closed>,
}

/// What picking an entry does.
#[derive(Clone, Debug, PartialEq)]
pub enum Goes {
    /// One closed in this session: opened again as its kind is.
    Reopen(Closed),
    /// A place gone to -- an open window by its id (its path may be
    /// another's too: a file's and its preview's), a file or a directory
    /// closed in another session by its path -- in tab `tab` first, when
    /// that is another: that session is switched to, and the place gone
    /// to once it is shown.
    Place { tab: Option<TabId>, name: String },
}

impl Entry {
    /// `query`'s score against the entry: the best of its path, its label
    /// alone (a name of its own: `rust-analyzer`, `$EDITOR for git`), the
    /// two together (a query that is some of each), and what its row
    /// calls it, when that is something else again.
    fn score(&self, query: &str) -> Option<f64> {
        let path = score(query, &self.name);
        let title = self.title.as_deref().filter(|t| !t.is_empty()).and_then(|t| score(query, t));
        let Some(l) = self.label.as_deref().filter(|l| !l.is_empty()) else { return [path, title].into_iter().flatten().reduce(f64::max) };
        [path, title, score(query, l), score(query, &format!("{} {l}", self.name))].into_iter().flatten().reduce(f64::max)
    }

    /// The path as a row shows it: its last part (a folder's with its
    /// slash) and the folder it is in.
    fn split(&self) -> (String, String) {
        let trimmed = self.name.trim_end_matches('/');
        match trimmed.rfind('/') {
            Some(k) if k + 1 < trimmed.len() => (self.name[k + 1..].to_string(), self.name[..=k].to_string()),
            _ => (self.name.clone(), String::new()),
        }
    }

    /// What picking it does (`Goes`), in a window showing tab `here`.
    pub fn goes(&self, here: TabId) -> Goes {
        let tab = self.tab.as_ref().map(|(id, _)| *id).filter(|id| *id != here);
        match (&self.closed, self.window, tab) {
            (Some(c), None, None) => Goes::Reopen(c.clone()),
            _ => Goes::Place { tab, name: self.window.map(|w| w.0.to_string()).unwrap_or_else(|| self.name.clone()) },
        }
    }
}

/// One of an open window's outline's entries: a section to go to.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    /// The body whose outline it is of: what its window showed.
    pub window: FaceRef,
    pub level: u8,
    pub title: String,
    /// A command's when and how long.
    pub detail: Option<String>,
    pub failed: bool,
    pub at: apex_server::outline::At,
    /// The window, as a row names it: its file's last part, or its label.
    pub file: String,
    /// Its place among its window's outline's entries: a command's, for
    /// its dot (`runs`).
    pub entry: usize,
}

/// Another session, as its row in the menu has it: its name, to switch
/// to. Nothing of what is in it.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionRow {
    pub name: String,
    /// Its host, when it is not on this Mac.
    pub host: Option<String>,
    /// How picking it gets there.
    pub to: Switch,
    /// How its work stands (`activity::session_look`), for one attached
    /// here: its one mark.
    pub look: Option<Look>,
}

/// How a session's row gets to its session.
#[derive(Clone, Debug, PartialEq)]
pub enum Switch {
    /// One of the app's tabs: shown, as a click on its row in the
    /// sidebar shows it.
    Tab(TabId),
    /// One known on its host and not open in the app: opened, as a click
    /// on its fainter row in the sidebar opens it.
    Open(SessionUrl),
}

impl SessionRow {
    /// `query`'s score against it: its name, or its name and its host.
    fn score(&self, query: &str) -> Option<f64> {
        let name = score(query, &self.name);
        let Some(h) = self.host.as_deref() else { return name };
        [name, score(query, &format!("{} {h}", self.name))].into_iter().flatten().reduce(f64::max)
    }
}

/// A choice: a window or a file, or a section of a window; what was
/// typed, to be opened as it stands; and, in the menu, another session,
/// a session to make by the name typed, a part's heading (never chosen),
/// the row that shows the rest of a part, and a row that leads on to
/// another list.
#[derive(Clone, Debug)]
pub enum Pick {
    Entry(Entry),
    Section(Rc<Section>),
    Session(SessionRow),
    Head(Part),
    More(Part),
    Lead(Lead),
    /// What was typed: plumbed, as B3 on it would be.
    Typed(String),
    /// A session to make, named by what was typed.
    Create(SessionUrl),
}

impl Pick {
    /// What Return on it does, as the foot says it.
    fn does(&self) -> &'static str {
        match self {
            Pick::Entry(e) if e.window.is_none() && e.closed.is_some() => "open again",
            Pick::Entry(_) | Pick::Section(_) => "go to",
            Pick::Session(s) if matches!(s.to, Switch::Open(_)) => "open",
            Pick::Session(_) => "switch to",
            Pick::More(part) => part.more(),
            Pick::Lead(_) | Pick::Typed(_) => "open",
            Pick::Create(_) => "create",
            Pick::Head(_) => "",
        }
    }
}

/// The menu's parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Open,
    Sessions,
    Closed,
}

impl Part {
    fn heading(self) -> &'static str {
        match self {
            Part::Open => "Open windows",
            Part::Sessions => "Sessions",
            Part::Closed => "Recently closed",
        }
    }
    fn more(self) -> &'static str {
        match self {
            Part::Open | Part::Sessions => "Show all",
            Part::Closed => "Show more",
        }
    }
}

/// Where the menu leads on: the lists there already are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lead {
    /// Every session's windows (⌘⇧O).
    Sessions,
    /// Files, by name (⌘O).
    Files,
}

impl Lead {
    fn says(self) -> (&'static str, &'static str) {
        match self {
            Lead::Sessions => ("All sessions' windows", "⌘⇧O"),
            Lead::Files => ("Files", "⌘O"),
        }
    }
}

/// The menu, as the finder holds it: which of its parts show all they
/// have.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Menu {
    pub all_open: bool,
    pub all_sessions: bool,
    pub all_closed: bool,
}

impl Menu {
    fn all(&self, part: Part) -> bool {
        match part {
            Part::Open => self.all_open,
            Part::Sessions => self.all_sessions,
            Part::Closed => self.all_closed,
        }
    }
}

/// The rows the menu shows at once: a popover's, which shows its parts
/// whole. (The finder across the tabs is a palette, with a palette's:
/// `list::ROWS`.)
const MENU_ROWS: usize = 18;
/// How many of a part the menu shows before "Show all".
pub const FEW: usize = 5;

pub struct Finder {
    pub filter: crate::field::LineEdit,
    /// The cursor and the rows in view (`List`: every picker's).
    pub list: List,
    /// Open windows in layout order (in the menu, the latest used
    /// first), then closed files by recency.
    entries: Vec<Entry>,
    /// The other sessions, in the menu: as they are to be listed.
    sessions: Vec<SessionRow>,
    /// Outlines' entries, a window's together, the windows in layout
    /// order: this session's open windows' (⌘⇧O), or those of the window
    /// the keys were in alone (the menu).
    sections: Vec<Rc<Section>>,
    /// The window the keys were in, and the one of its sections it was
    /// showing (into `sections`): where ⌘⇧O's list starts.
    within: Option<WindowId>,
    current: Option<usize>,
    /// What the list shows, ranked for the query as it is.
    picked: Vec<Pick>,
    pub caret_since: std::time::Instant,
    /// This window's session, whose windows come first at equal scores.
    here: Option<TabId>,
    /// The windows' menu, not the palette: its parts and where it leads.
    pub menu: Option<Menu>,
    /// The window the keys were in when it opened: where what is typed
    /// is plumbed from, as B3 there would (`Pick::Typed`).
    pub from: Option<WindowId>,
    /// In the menu, the session shown: a session made by the name typed
    /// is made on its host (`Pick::Create`). None offers none.
    pub shown: Option<SessionUrl>,
}

impl Finder {
    /// The finder across the tabs (⌘⇧O) over `entries`, with this
    /// session's windows' `sections`.
    pub fn new(entries: Vec<Entry>, sections: Vec<Rc<Section>>, within: Option<WindowId>, current: Option<usize>, here: Option<TabId>) -> Finder {
        let mut f = Finder { filter: crate::field::LineEdit::new(), list: List::new(crate::list::ROWS), entries, sessions: Vec::new(), sections, within, current, picked: Vec::new(), caret_since: std::time::Instant::now(), here, menu: None, from: None, shown: None };
        f.changed();
        f
    }

    /// The windows' menu over `entries` -- this session's open windows
    /// as they are to be listed (the latest used first), then the closed
    /// -- the other `sessions`, and the `sections` of the window the keys
    /// are in.
    pub fn menu(entries: Vec<Entry>, sessions: Vec<SessionRow>, sections: Vec<Rc<Section>>, menu: Menu) -> Finder {
        let mut f = Finder::new(entries, sections, None, None, None);
        f.sessions = sessions;
        f.menu = Some(menu);
        f.list = List::new(MENU_ROWS);
        f.changed();
        f
    }

    /// The cursor's row.
    pub fn cursor(&self) -> usize {
        self.list.cursor
    }

    /// The row the cursor is on, when there is one.
    pub fn chosen(&self) -> Option<&Pick> {
        self.picked.get(self.list.cursor)
    }

    /// "Show all" of `part` taken: the rest of it in place, the cursor on
    /// the first of what came.
    pub fn show_all(&mut self, part: Part) {
        let Some(m) = self.menu.as_mut() else { return };
        match part {
            Part::Open => m.all_open = true,
            Part::Sessions => m.all_sessions = true,
            Part::Closed => m.all_closed = true,
        }
        self.again();
    }

    /// The sessions are not as they were when the menu last looked (one
    /// came or went, or its work stands otherwise): its rows of them
    /// anew, what is typed and the cursor's place as they were.
    pub fn sessions_now(&mut self, sessions: Vec<SessionRow>) {
        if self.sessions != sessions {
            self.sessions = sessions;
            self.again();
        }
    }

    /// The list ranked again where it stands, not from its start: the
    /// cursor on the row it was on, or the last there is, and in view.
    fn again(&mut self) {
        self.picked = self.rank();
        self.settle();
    }

    /// The cursor off a heading, on a row that can be chosen, and in
    /// view.
    fn settle(&mut self) {
        let picked = &self.picked;
        self.list.settle(picked.len(), |i| !matches!(picked.get(i), Some(Pick::Head(_))));
    }

    pub fn caret_visible(&self) -> bool {
        (self.caret_since.elapsed().as_millis() / BLINK.as_millis()) % 2 == 0
    }

    /// What the list shows for the query, ranked (`changed`).
    pub fn picks(&self) -> &[Pick] {
        &self.picked
    }

    /// The query changed (or the finder opened): the list ranked anew,
    /// the cursor at its start -- across the tabs with nothing typed, on
    /// the section the window the keys were in is showing, the rows
    /// before it in view.
    pub fn changed(&mut self) {
        self.picked = self.rank();
        self.list.start();
        if self.filter.trim().is_empty() {
            let at = self.current.and_then(|c| self.picked.iter().position(|p| matches!(p, Pick::Section(s) if Rc::ptr_eq(s, &self.sections[c]))));
            let at = at.or_else(|| self.picked.iter().position(|p| matches!(p, Pick::Entry(e) if e.window.is_some() && e.window == self.within)));
            if let Some(i) = at {
                self.list.open_at(i, self.picked.len());
            }
        }
        self.settle();
    }

    /// The menu with nothing typed: its parts under their headings --
    /// this session's open windows, the other sessions, what was closed
    /// -- a few of each and the row that shows the rest, then where it
    /// leads on. A part with nothing in it is left out.
    fn parts(&self, m: Menu) -> Vec<Pick> {
        let mut out = Vec::new();
        for part in [Part::Open, Part::Sessions, Part::Closed] {
            let of: Vec<Pick> = match part {
                Part::Sessions => self.sessions.iter().cloned().map(Pick::Session).collect(),
                _ => self.entries.iter().filter(|e| e.window.is_some() == (part == Part::Open)).cloned().map(Pick::Entry).collect(),
            };
            if of.is_empty() {
                continue;
            }
            out.push(Pick::Head(part));
            let n = of.len();
            let shown = if m.all(part) { n } else { n.min(FEW) };
            out.extend(of.into_iter().take(shown));
            if shown < n {
                out.push(Pick::More(part));
            }
        }
        out.extend([Lead::Sessions, Lead::Files].map(Pick::Lead));
        out
    }

    /// The menu with a query: this session's windows, the sessions and
    /// the closed it matches, best first -- a window before a session and
    /// a session before what was closed at equal scores, then the order
    /// they were in; after them the sections it matches of the window the
    /// keys were in, best first.
    fn found(&self, q: &str) -> Vec<Pick> {
        // (score, a window's 0, a session's 1, a closed one's 2, order, pick)
        let mut scored: Vec<(f64, u8, usize, Pick)> = Vec::new();
        for (i, e) in self.entries.iter().enumerate() {
            if let Some(s) = e.score(q) {
                scored.push((s, if e.window.is_some() { 0 } else { 2 }, i, Pick::Entry(e.clone())));
            }
        }
        for (i, r) in self.sessions.iter().enumerate() {
            if let Some(s) = r.score(q) {
                scored.push((s, 1, i, Pick::Session(r.clone())));
            }
        }
        scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
        let mut sections = self.sections_found(q);
        sections.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal).then(a.1.cmp(&b.1)));
        scored.into_iter().map(|x| x.3).chain(sections.into_iter().map(|x| Pick::Section(x.2))).collect()
    }

    /// The sections `q` matches, each with its score and its place: by
    /// the title, or the window's name and the title ("lib parse").
    fn sections_found(&self, q: &str) -> Vec<(f64, usize, Rc<Section>)> {
        let query = apex_core::fuzzy::Query::new(q);
        let mut scorer = apex_core::fuzzy::Scorer::default();
        let mut both = String::new();
        let mut out = Vec::new();
        for (i, s) in self.sections.iter().enumerate() {
            let title = scorer.score(&query, &s.title);
            both.clear();
            both.push_str(&s.file);
            both.push(' ');
            both.push_str(&s.title);
            let with_file = scorer.score(&query, &both);
            if let Some(v) = [title, with_file].into_iter().flatten().reduce(f64::max) {
                out.push((v, i, s.clone()));
            }
        }
        out
    }

    /// What was typed, as the rows a list typed in ends with: itself, to
    /// be opened as it stands; and in the menu, when it could be a
    /// session's name (`valid_label`, as ⌘T's picker asks) and no
    /// session on the host of the one shown has it, that session to
    /// make.
    fn typed(&self, q: &str) -> Vec<Pick> {
        let mut out = vec![Pick::Typed(q.to_string())];
        if let Some(u) = self.shown.as_ref().filter(|_| self.menu.is_some() && apex_server::providers::valid_label(q).is_ok()) {
            let host = (!u.is_local()).then(|| u.arg.clone());
            if u.session != q && !self.sessions.iter().any(|r| r.name == q && r.host == host) {
                out.push(Pick::Create(crate::shell::Host::of(u).url(q)));
            }
        }
        out
    }

    /// The rows the list shows (`ranked`), and, with something typed,
    /// what was typed after them (`typed`).
    fn rank(&self) -> Vec<Pick> {
        let mut out = self.ranked();
        let q = self.filter.trim();
        if !q.is_empty() {
            out.extend(self.typed(q));
        }
        out
    }

    /// The menu: its parts with nothing typed (`parts`), what is found
    /// with a query (`found`). Across the tabs: with nothing typed, the
    /// open windows, the one the keys were in with its sections under
    /// it: the files closed lately are there to be found by name, and
    /// other windows' sections by title, not to be scrolled through.
    /// With a query, the windows, files and sections it matches, best
    /// first.
    fn ranked(&self) -> Vec<Pick> {
        let q = self.filter.trim();
        if let Some(m) = self.menu {
            return if q.is_empty() { self.parts(m) } else { self.found(q) };
        }
        if q.is_empty() {
            let mut out = Vec::new();
            for e in self.entries.iter().filter(|e| e.window.is_some()) {
                out.push(Pick::Entry(e.clone()));
                if e.window == self.within && e.tab.as_ref().is_none_or(|(id, _)| Some(*id) == self.here) {
                    out.extend(self.sections.iter().filter(|s| Some(s.window.window) == self.within).cloned().map(Pick::Section));
                }
            }
            return out;
        }
        // (score, a window's or file's, this tab's, open, order, pick)
        let mut scored: Vec<(f64, bool, bool, bool, usize, Pick)> = Vec::new();
        let here = |e: &Entry| e.tab.as_ref().map(|(id, _)| Some(*id) == self.here).unwrap_or(true);
        for (i, e) in self.entries.iter().enumerate() {
            if let Some(s) = e.score(q) {
                scored.push((s, true, here(e), e.window.is_some(), i, Pick::Entry(e.clone())));
            }
        }
        for (v, i, s) in self.sections_found(q) {
            scored.push((v, false, true, true, self.entries.len() + i, Pick::Section(s)));
        }
        // best first; windows and files before sections, open before
        // closed, this tab before others, at equal scores; then the order
        // they were in
        scored.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(b.1.cmp(&a.1))
                .then(b.3.cmp(&a.3))
                .then(b.2.cmp(&a.2))
                .then(a.4.cmp(&b.4))
        });
        scored.into_iter().map(|x| x.5).collect()
    }

    /// The cursor moved as `m` says (`List::go`): over the headings,
    /// and no further than the ends.
    pub fn go(&mut self, m: Move) {
        let picked = &self.picked;
        self.list.go(m, picked.len(), |i| !matches!(picked.get(i), Some(Pick::Head(_))));
    }

    /// The wheel turned `rows` rows: the rows in view moved, the cursor
    /// where it is. Whether they did.
    pub fn wheel(&mut self, rows: f32) -> bool {
        self.list.wheel(rows, self.picked.len())
    }

    /// The pointer at `at` over row `i`: chosen, once the pointer has
    /// moved (`List::pointer`). Whether the cursor moved.
    pub fn pointer(&mut self, at: (f32, f32), i: usize) -> bool {
        !matches!(self.picked.get(i), None | Some(Pick::Head(_))) && self.list.pointer(at, i)
    }
}

/// A fuzzy score for `query` against `path`, in Zed's spirit: each query
/// character must appear in order; a character scores 1.0 when it starts
/// the file name, 0.9 right after `/`, 0.8 at a word start (after `-`,
/// `_`, `.`, a digit, or a case change), 1.0 when it continues the
/// previous match, 0.55 otherwise; a capital typed that falls on a small
/// letter costs half, and a small one typed is either. A name alone that
/// holds the query is a whole step over a path that does. The best
/// alignment is taken, and the score is the mean per query character,
/// nudged up for matches inside the file name.
pub fn score(query: &str, path: &str) -> Option<f64> {
    // the core's, which ⌘O's listing on the host uses too
    apex_core::fuzzy::score(query, path)
}

// ---- the windows closed, per session, on this machine ----------------------

/// A window closed, as it is remembered: what it was, and what of it is
/// needed to open it again. Any window, but an empty one nobody named;
/// and not a face, which is no window: one taken away is its window
/// shown plain again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Closed {
    /// A file, and the line at the top of what it showed (1 the first; 0
    /// when it is not known).
    File { path: String, line: usize },
    Dir { path: String },
    /// A page: its address, and what it called itself.
    Web { url: String, title: Option<String> },
    /// A terminal: where it was, its label, the last command its shell
    /// marked, and how its program said it is brought back (OSC 7577: an
    /// agent's conversation), when one had.
    Term { dir: String, label: Option<String>, last: Option<String>, resume: Option<apex_core::dump::DumpResume> },
    /// A shell's transcript (win's), and where it was.
    Win { dir: String },
    /// A window whose text was nowhere else -- a file's not saved, one of
    /// no name, a scratch window, errors, a tool's: the text is kept
    /// (`keep`, under `id`) for `KEPT_FOR` from `at`.
    Kept { id: String, at: u64, kind: WinKind, path: String, title: String, what: What, line: usize },
}

/// What a kept window was, for its row to say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    /// A file's text, changed and not put: the file itself is at its path
    /// when this is kept no longer.
    File,
    /// Text of no name.
    Untitled,
    /// A tool's, errors, a scratch window: called by a name of its own.
    Scratch,
}

impl What {
    fn name(self) -> &'static str {
        match self {
            What::File => "file",
            What::Untitled => "untitled",
            What::Scratch => "scratch",
        }
    }
    fn parse(s: &str) -> Option<What> {
        [What::File, What::Untitled, What::Scratch].into_iter().find(|w| w.name() == s)
    }
}

/// What opening a closed window again does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reopen {
    /// The file, at the line it showed.
    File { path: String, line: usize },
    Dir { path: String },
    Web { url: String },
    /// A new terminal in `dir`, its program resumed by `cmd` as a
    /// restored terminal's is.
    Resume { dir: String, cmd: Vec<String> },
    /// A new terminal in `dir`: a shell, and nothing run in it.
    Shell { dir: String },
    /// Win in `dir`.
    Win { dir: String },
    /// The window with the text it had, as kept under `id`.
    Kept { id: String },
}

impl Closed {
    /// What opening it again does. A terminal's last command is never
    /// run again: one whose program said how it resumes is resumed, any
    /// other is a new shell where it was.
    pub fn reopen(&self) -> Reopen {
        match self {
            Closed::File { path, line } => Reopen::File { path: path.clone(), line: *line },
            Closed::Dir { path } => Reopen::Dir { path: path.clone() },
            Closed::Web { url, .. } => Reopen::Web { url: url.clone() },
            Closed::Term { dir, resume: Some(r), .. } if !r.argv.is_empty() => Reopen::Resume { dir: r.cwd.clone().unwrap_or_else(|| dir.clone()), cmd: r.argv.clone() },
            Closed::Term { dir, .. } => Reopen::Shell { dir: dir.clone() },
            Closed::Win { dir } => Reopen::Win { dir: dir.clone() },
            Closed::Kept { id, .. } => Reopen::Kept { id: id.clone() },
        }
    }

    /// What tells it from another: what would be opened, whatever line a
    /// file showed.
    pub fn key(&self) -> Reopen {
        match self.reopen() {
            Reopen::File { path, .. } => Reopen::File { path, line: 0 },
            r => r,
        }
    }

    /// Where it was, as an entry's name: a file's or a directory's path,
    /// a page's address, a terminal's directory.
    pub fn name(&self) -> &str {
        match self {
            Closed::File { path, .. } | Closed::Dir { path } | Closed::Kept { path, .. } => path,
            Closed::Web { url, .. } => url,
            Closed::Term { dir, .. } | Closed::Win { dir } => dir,
        }
    }

    /// What it went by beside its path: a terminal's label (else its
    /// last command), a page's title.
    pub fn label(&self) -> Option<String> {
        match self {
            Closed::Web { title, .. } => title.clone(),
            Closed::Term { label, last, .. } => label.clone().or_else(|| last.clone()),
            Closed::Win { .. } => Some("win".to_string()),
            Closed::Kept { what: What::Untitled | What::Scratch, title, .. } => Some(title.clone()),
            _ => None,
        }
    }

    pub fn kind(&self) -> WinKind {
        match self {
            Closed::File { .. } | Closed::Win { .. } => WinKind::File,
            Closed::Dir { .. } => WinKind::Dir,
            Closed::Web { .. } => WinKind::Page,
            Closed::Term { .. } => WinKind::Term,
            Closed::Kept { kind, .. } => *kind,
        }
    }

    /// Its icon: its kind's, a conversation's for a terminal that resumes.
    pub fn icon(&self) -> crate::card::Kind {
        use crate::card::Kind;
        match self {
            Closed::File { .. } => Kind::Text,
            Closed::Dir { .. } => Kind::Dir,
            Closed::Web { .. } => Kind::Page,
            Closed::Term { .. } if matches!(self.reopen(), Reopen::Resume { .. }) => Kind::Agent,
            Closed::Term { .. } | Closed::Win { .. } => Kind::Term,
            Closed::Kept { kind, .. } => crate::card::kind_as(*kind),
        }
    }

    /// What a terminal's row says opening it does, since it is not what
    /// was closed: "resumes", or "new shell"; and what its name does not
    /// say of text that was kept: that it is "unsaved", or "untitled".
    pub fn hint(&self) -> Option<&'static str> {
        match self {
            Closed::Kept { what: What::File, .. } => return Some("unsaved"),
            Closed::Kept { what: What::Untitled, .. } => return Some("untitled"),
            _ => {}
        }
        match self.reopen() {
            Reopen::Resume { .. } => Some("resumes"),
            Reopen::Shell { .. } => Some("new shell"),
            _ => None,
        }
    }

    /// What its row names it: a file's or a directory's last part, a
    /// page's own name (else its address), a terminal's label (else its
    /// last command).
    pub fn title(&self) -> String {
        match self {
            Closed::File { path, .. } | Closed::Dir { path } => crate::sidebar::split_name(path).0,
            Closed::Web { url, title } => title.clone().unwrap_or_else(|| url.split_once("://").map_or(url.as_str(), |(_, rest)| rest).to_string()),
            Closed::Term { label, last, .. } => label.clone().or_else(|| last.clone()).unwrap_or_else(|| "Terminal".to_string()),
            Closed::Win { .. } => "win".to_string(),
            Closed::Kept { title, .. } => title.clone(),
        }
    }

    /// Where it was, as its row says it at the right: a file's folder
    /// and a terminal's directory (from the session's directory `cwd`
    /// when inside it, `sidebar::shown`), a page's site.
    pub fn was(&self, cwd: &str) -> String {
        match self {
            // (a window that lives in a directory, and is no file there)
            Closed::Kept { path, .. } if path.ends_with('/') => crate::sidebar::shown(path, cwd),
            Closed::File { path, .. } | Closed::Dir { path } | Closed::Kept { path, .. } => {
                let dir = crate::sidebar::split_name(path).1;
                if dir.is_empty() { dir } else { crate::sidebar::shown(&format!("{dir}/"), cwd) }
            }
            Closed::Web { url, .. } => crate::card::site(url).unwrap_or_default(),
            Closed::Term { dir, .. } | Closed::Win { dir } => crate::sidebar::shown(dir, cwd),
        }
    }

    /// Its line in the store, after its session: its kind's word, then
    /// its fields, tabs between (`esc`).
    fn line(&self) -> String {
        let opt = |o: &Option<String>| esc(o.as_deref().unwrap_or(""));
        match self {
            Closed::File { path, line } => format!("file\t{}\t{line}", esc(path)),
            Closed::Dir { path } => format!("dir\t{}", esc(path)),
            Closed::Web { url, title } => format!("web\t{}\t{}", esc(url), opt(title)),
            Closed::Term { dir, label, last, resume } => {
                let mut out = format!("term\t{}\t{}\t{}", esc(dir), opt(label), opt(last));
                if let Some(r) = resume {
                    out.push_str(&format!("\t{}", opt(&r.cwd)));
                    for a in &r.argv {
                        out.push('\t');
                        out.push_str(&esc(a));
                    }
                }
                out
            }
            Closed::Win { dir } => format!("win\t{}", esc(dir)),
            Closed::Kept { id, at, kind, path, title, what, line } => format!("kept\t{}\t{at}\t{}\t{}\t{line}\t{}\t{}", esc(id), kind.name(), what.name(), esc(path), esc(title)),
        }
    }

    /// A store's line read (`line`). One that begins with a path is a
    /// file's as the store first had them, with no line known.
    fn parse(rest: &str) -> Option<Closed> {
        if rest.starts_with('/') {
            return Some(Closed::File { path: rest.to_string(), line: 0 });
        }
        let f: Vec<String> = rest.split('\t').map(unesc).collect();
        let opt = |i: usize| f.get(i).filter(|s| !s.is_empty()).cloned();
        Some(match f.first()?.as_str() {
            "file" => Closed::File { path: opt(1)?, line: f.get(2).and_then(|n| n.parse().ok()).unwrap_or(0) },
            "dir" => Closed::Dir { path: opt(1)? },
            "web" => Closed::Web { url: opt(1)?, title: opt(2) },
            "term" => Closed::Term { dir: opt(1)?, label: opt(2), last: opt(3), resume: (f.len() > 5).then(|| apex_core::dump::DumpResume { cwd: opt(4), argv: f[5..].to_vec() }) },
            "win" => Closed::Win { dir: opt(1)? },
            "kept" => Closed::Kept {
                // (a file's name in the store, and nothing else)
                id: opt(1).filter(|id| id.bytes().all(|b| b.is_ascii_hexdigit()))?,
                at: opt(2)?.parse().ok()?,
                kind: WinKind::parse(&opt(3)?)?,
                what: What::parse(&opt(4)?)?,
                line: opt(5)?.parse().ok()?,
                path: opt(6).unwrap_or_default(),
                title: opt(7).unwrap_or_default(),
            },
            _ => return None,
        })
    }

    /// What there is of it at `now`: itself; or, its text kept as long as
    /// it is, the file it was of, as it is on disk, and nothing when it
    /// was no file's.
    fn by(self, now: u64) -> Option<Closed> {
        match self {
            Closed::Kept { at, what, path, line, .. } if at + KEPT_FOR <= now => (what == What::File).then_some(Closed::File { path, line }),
            c => Some(c),
        }
    }
}

/// A field as the store's line holds it: no tab and no line end in it.
fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n").replace('\r', "")
}

fn unesc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut cs = s.chars();
    while let Some(c) = cs.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match cs.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some(x) => out.push(x),
            None => break,
        }
    }
    out
}

/// Window `w` of `node`'s session as it would be remembered were it
/// closed now (`title`: what a page calls itself, which the window
/// showing it knows), by where it was; none for one whose text is all
/// there is of it, which is kept (`Seen`). It is the
/// window that is remembered, by its own body: a face on it is its
/// tool's to put back (a conversation by its agent resumed), and one
/// taken away is no window closed.
pub fn closed_of(node: &Node, w: WindowId, title: Option<&str>) -> Option<Closed> {
    let win = node.state.window(w).ok()?;
    let path = node.path_of(w);
    match win.body {
        Body::Term(t) => {
            let term = node.state.terms.get(&t);
            // its last command that said what it was, from its outline
            let last = node.outline(w).and_then(|o| o.into_iter().rev().find(|it| !it.title.is_empty())).map(|it| crate::card::one_line(&it.title, crate::card::LINE)).filter(|c| !c.is_empty());
            Some(Closed::Term { dir: path, label: win.label().map(String::from).filter(|l| !l.is_empty()), last, resume: term.and_then(|t| t.resume.clone()) })
        }
        Body::Page(Source::Url) => Some(Closed::Web { url: path, title: title.map(str::to_string).or_else(|| win.label().map(String::from)).filter(|t| !t.trim().is_empty()) }).filter(|_| apex_core::is_url(&win.path)),
        Body::Page(Source::Buffer(_)) => None,
        Body::Text(b) => {
            let buf = node.state.buffer(b).ok()?;
            match buf.kind {
                // win's transcript: a scratch text named for a directory,
                // win's own (`win-PID`)
                WinKind::File if buf.scratch && path.ends_with('/') && node.owner_of(w).is_some_and(|o| o == "win" || o.starts_with("win-")) => Some(Closed::Win { dir: path }),
                WinKind::File if !buf.scratch && path.starts_with('/') && !path.ends_with('/') => {
                    let origin = buf.views.get(&ViewId::Body(w)).map_or(0, |v| v.origin);
                    Some(Closed::File { path, line: buf.text.line_of(origin) + 1 })
                }
                WinKind::Dir if path.starts_with('/') => Some(Closed::Dir { path }),
                _ => None,
            }
        }
    }
}

/// The session's windows as they were last looked at, to notice those
/// that go. Only within one session: when the app's window has switched
/// to another, the windows of the one left are not gone, and not this
/// one's; they are held, and looked at again when it is back, for what
/// went meanwhile.
#[derive(Default)]
pub struct Closings {
    windows: BTreeMap<WindowId, Seen>,
    /// The replica they were seen in: its session, its attachment -- one
    /// made anew, the session attached to again, starts with no windows,
    /// and none of them was closed -- and how far it had come.
    of: Option<(SessionUrl, AttachmentId)>,
    stamp: u64,
    away: HashMap<(SessionUrl, AttachmentId), BTreeMap<WindowId, Seen>>,
}

/// What a look found.
pub struct Found {
    /// This is another replica than the last look's.
    switched: bool,
    /// The windows gone, as they were.
    gone: Vec<Seen>,
    /// What is open that was not.
    came: Vec<Reopen>,
}

impl Closings {
    /// `node`'s windows now, against the last look; `title` is what a
    /// page calls itself. None when nothing in the session has changed.
    pub fn look(&mut self, url: &SessionUrl, node: &Node, title: impl Fn(WindowId) -> Option<String>) -> Option<Found> {
        let applied = &node.state.applied;
        let stamp = applied.values().sum::<u64>() + applied.len() as u64;
        let switched = self.of.as_ref().is_none_or(|(u, by)| u != url || *by != node.attachment);
        if !switched && stamp == self.stamp {
            // (a page's name is the app's to know, and comes when it does)
            for (w, c) in self.windows.iter_mut() {
                if let (Some(Closed::Web { title: was, .. }), Some(t)) = (&mut c.closed, title(*w)) {
                    if was.as_deref() != Some(&t) {
                        *was = Some(t);
                    }
                }
            }
            return None;
        }
        self.stamp = stamp;
        let now: BTreeMap<WindowId, Seen> = node.state.windows.keys().map(|w| (*w, Seen::of(node, *w, title(*w).as_deref()))).collect();
        if switched {
            let at = (url.clone(), node.attachment);
            let was = std::mem::take(&mut self.windows);
            if let Some(of) = self.of.replace(at.clone()).filter(|_| !was.is_empty()) {
                // (one replica of a session is enough to come back to)
                self.away.retain(|(u, _), _| *u != of.0);
                self.away.insert(of, was);
            }
            let Some(held) = self.away.remove(&at) else {
                self.windows = now;
                return Some(Found { switched, gone: Vec::new(), came: Vec::new() });
            };
            self.windows = held;
        }
        // open again: a file, a directory, a page, a program resumed (a
        // shell in a directory is not the shell that was closed there)
        let keys = |of: &BTreeMap<WindowId, Seen>| of.values().filter_map(|s| s.closed.as_ref()).map(Closed::key).collect::<Vec<Reopen>>();
        let before = keys(&self.windows);
        let came = keys(&now).into_iter().filter(|k| !matches!(k, Reopen::Shell { .. } | Reopen::Win { .. }) && !before.contains(k)).collect();
        let was = std::mem::replace(&mut self.windows, now);
        let gone = was.into_iter().filter(|(w, _)| !self.windows.contains_key(w)).map(|(_, c)| c).collect();
        Some(Found { switched, gone, came })
    }
}

/// A window as it was last seen: what it is remembered as, were it closed
/// now, by where it was; and what there is to keep of it, when its text
/// is nowhere else.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub closed: Option<Closed>,
    kept: Option<Keep>,
}

/// What there is to keep of a window, its text as the replica has it (no
/// copy); and its row: where it was, what it is called, the line it
/// showed.
#[derive(Clone, Debug)]
struct Keep {
    window: apex_core::dump::Kept,
    text: apex_core::text::Text,
    buffer: BufferId,
    path: String,
    title: String,
    what: What,
    line: usize,
}

impl Seen {
    /// Window `w` of `node`'s session (`title`: `closed_of`'s).
    pub fn of(node: &Node, w: WindowId, title: Option<&str>) -> Seen {
        let closed = closed_of(node, w, title);
        // (a transcript is win's to make again, as a terminal is)
        let kept = if matches!(closed, Some(Closed::Win { .. })) { None } else { Keep::of(node, w) };
        Seen { closed, kept }
    }

    /// Remembered, window `w` having gone from `node`: its text kept, when
    /// it went with it -- another window may show it still -- and can be.
    fn note(&self, url: &SessionUrl, node: &Node) {
        let gone = self.kept.as_ref().filter(|k| !node.state.buffers.contains_key(&k.buffer));
        match gone.map(|k| k.keep(&closed_dir(), now())) {
            Some(Ok(c)) => note_closed(url, &c),
            said => {
                if let Some(Err(e)) = said {
                    eprintln!("apex-ui: the text of a window closed was not kept: {e}");
                }
                if let Some(c) = &self.closed {
                    note_closed(url, c);
                }
            }
        }
    }
}

impl Keep {
    fn of(node: &Node, w: WindowId) -> Option<Keep> {
        let (window, text) = apex_core::dump::Kept::of(&node.state, w)?;
        let buffer = node.pane(w)?.body_buffer()?;
        let buf = node.state.buffer(buffer).ok()?;
        let path = node.where_of(w);
        let what = match window.file() {
            Some(_) => What::File,
            None if node.unnamed_of(w) => What::Untitled,
            None => What::Scratch,
        };
        let label = node.label_of(w).filter(|l| !l.trim().is_empty());
        // text of no name is told from other such text by how it starts
        let start = || (0..buf.text.line_count().min(20)).map(|n| crate::card::one_line(&buf.text.line(n), crate::card::LINE)).find(|l| !l.is_empty());
        let file = || Some(crate::sidebar::split_name(&path).0).filter(|n| !n.is_empty());
        let title = match (what, buf.kind) {
            (What::File, _) => file(),
            (What::Untitled, _) => start().or(label),
            (_, WinKind::Errors) => Some("Errors".into()),
            (_, WinKind::Output) => Some("Output".into()),
            _ => label.or_else(file).or_else(start),
        };
        let line = buf.text.line_of(buf.views.get(&ViewId::Body(w)).map_or(0, |v| v.origin)) + 1;
        Some(Keep { window, text, buffer, path, title: title.unwrap_or_else(|| "untitled".into()), what, line })
    }

    /// Its text kept in `dir` as of `at`, under the hash of it all: closed
    /// as two of the app's windows watch, it is kept once. The user's
    /// alone to read, and whole or not at all.
    fn keep(&self, dir: &std::path::Path, at: u64) -> Result<Closed, String> {
        let kept = self.window.clone().with(&self.text);
        // (a large text of a host not there to send the rest of it)
        if !self.text.is_here() {
            return Err("its host has not sent all of it".into());
        }
        let json = serde_json::to_vec(&kept).map_err(|e| e.to_string())?;
        let id = apex_blob::Hash::of(&json).hex();
        write_private(dir, &format!("{id}.json"), &json).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(Closed::Kept { id, at, kind: self.window.buffer.kind, path: self.path.clone(), title: self.title.clone(), what: self.what, line: self.line })
    }
}

impl PartialEq for Keep {
    fn eq(&self, o: &Keep) -> bool {
        self.buffer == o.buffer && self.window == o.window
    }
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_secs())
}

/// `bytes` written as `name` in `dir`, which is the user's alone.
fn write_private(dir: &std::path::Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let tmp = dir.join(format!(".{name}.tmp"));
    let _ = std::fs::remove_file(&tmp);
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?.write_all(bytes)?;
    std::fs::rename(&tmp, dir.join(name))
}

/// What was kept in `dir` and is older than it is kept for, gone.
fn sweep(dir: &std::path::Path) {
    let old = |e: &std::fs::DirEntry| e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|d| d.as_secs() >= KEPT_FOR));
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten().filter(old) {
        let _ = std::fs::remove_file(e.path());
    }
}

/// Where what is remembered of closed windows is, and what is kept of
/// those whose text was nowhere else.
fn closed_file() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
    PathBuf::from(home).join("Library/Application Support/apex/recent-files")
}

fn closed_dir() -> PathBuf {
    closed_file().with_file_name("closed")
}

/// The store read at `now`: each session's key and what was closed in
/// it, as the lines stand, less what has been kept as long as it is.
fn read_closed(text: &str, now: u64) -> Vec<(String, Closed)> {
    text.lines().filter_map(|l| l.split_once('\t')).filter_map(|(u, rest)| Some((u.to_string(), Closed::parse(rest)?.by(now)?))).collect()
}

/// `c` closed in the session `key`, in a store that reads `text`: the
/// store as it reads then -- `c` first of that session's, once (what
/// would open the same thing gone from behind it), `KEEP` of them kept,
/// the other sessions' as they were.
fn noted(text: &str, key: &str, c: &Closed, now: u64) -> String {
    let all = read_closed(text, now);
    let mut ours: Vec<&Closed> = all.iter().filter(|(u, x)| u == key && x.key() != c.key()).map(|(_, x)| x).collect();
    ours.insert(0, c);
    ours.truncate(KEEP);
    let others = all.iter().filter(|(u, _)| u != key);
    ours.iter().map(|x| format!("{key}\t{}\n", x.line())).chain(others.map(|(u, x)| format!("{u}\t{}\n", x.line()))).collect()
}

/// What `open` -- what is open again, by `Closed::key` -- takes out of
/// session `key`'s closed in a store that reads `text`: the store as it
/// reads then, or none when nothing of it was there.
fn forgotten(text: &str, key: &str, open: &[Reopen], now: u64) -> Option<String> {
    let all = read_closed(text, now);
    let gone = |(u, x): &(String, Closed)| u == key && open.contains(&x.key());
    all.iter().any(gone).then(|| all.iter().filter(|e| !gone(e)).map(|(u, x)| format!("{u}\t{}\n", x.line())).collect())
}

/// The windows closed lately in `url`'s session, latest first.
pub fn recently_closed(url: &SessionUrl) -> Vec<Closed> {
    let key = url.to_string();
    let text = std::fs::read_to_string(closed_file()).unwrap_or_default();
    sweep(&closed_dir());
    read_closed(&text, now()).into_iter().filter(|(u, _)| *u == key).map(|(_, c)| c).collect()
}

fn write_closed(text: String) {
    if let Some(d) = closed_file().parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(closed_file(), text);
}

/// A window closed: remembered, first, once.
pub fn note_closed(url: &SessionUrl, c: &Closed) {
    let text = std::fs::read_to_string(closed_file()).unwrap_or_default();
    write_closed(noted(&text, &url.to_string(), c, now()));
}

/// What is open again (`open`, by `Closed::key`) is no longer closed.
pub fn forget_closed(url: &SessionUrl, open: &[Reopen]) {
    let text = std::fs::read_to_string(closed_file()).unwrap_or_default();
    if let Some(text) = forgotten(&text, &url.to_string(), open, now()) {
        write_closed(text);
    }
}

// ---- the app side -------------------------------------------------------------

/// A session's entries: its open windows in layout order, then what was
/// closed in it lately (`closed`, the latest first) and is not open now;
/// each said to be in `tab` when given (the label it goes by in the
/// strip).
fn session_entries(node: &Node, closed: Vec<Closed>, id: TabId, label: Option<String>) -> Vec<Entry> {
    let tab = label.map(|l| (id, l));
    let mut out = Vec::new();
    let l = &node.state.layout;
    // stashed ones as well, where they stood (those whose column is gone
    // after): going to one brings it back
    let order = (0..l.cols.len()).flat_map(|ci| apex_core::tiling::stash_order(l, ci)).map(|(w, _)| w);
    let orphans = l.stash.iter().filter(|s| l.column(s.col).is_none()).map(|s| s.slot.window);
    // (a window once, as what it shows)
    for w in order.chain(orphans) {
        let (name, kind) = (node.window_path(w), node.window_kind(w));
        // the label its tag shows: its own, or what its kind says
        let label = node.window_label(w).or_else(|| match kind {
            WinKind::Errors => Some("Errors".into()),
            WinKind::Output => Some("Output".into()),
            WinKind::Page if node.is_buffer_page(w) => Some("Preview".into()),
            _ => None,
        });
        if name.is_empty() && label.is_none() {
            continue;
        }
        let title = Some(crate::sidebar::title(node, w, None, 44));
        out.push(Entry { name, label, title, window: Some(w), kind, tab: tab.clone(), closed: None });
    }
    let open = out.len();
    for c in closed {
        // (a file, a directory or a page open now is not closed, whatever
        // the store says; a terminal is never the one that was closed,
        // and a file open has not the text that was not saved)
        let again = !matches!(c, Closed::Term { .. } | Closed::Win { .. } | Closed::Kept { .. }) && out[..open].iter().any(|e| e.name == c.name() && e.kind == c.kind());
        if !again {
            out.push(Entry { name: c.name().to_string(), label: c.label(), title: Some(c.title()), window: None, kind: c.kind(), tab: tab.clone(), closed: Some(c) });
        }
    }
    out
}

/// `open`, a session's windows in layout order, the latest used first:
/// those in `recent` (the latest first) in its order, then the rest as
/// they stood.
pub fn by_recency(open: Vec<Entry>, recent: &[WindowId]) -> Vec<Entry> {
    let place = |e: &Entry| e.window.and_then(|w| recent.iter().position(|r| *r == w)).unwrap_or(usize::MAX);
    let mut out = open;
    out.sort_by_key(place);
    out
}

/// A tab's name as the strip gives it: the session's label (this
/// window's as it knows it, `here`), and the host for one elsewhere.
fn tab_label(u: &SessionUrl, here: Option<&str>) -> String {
    let name = here.filter(|s| !s.is_empty()).map(String::from).unwrap_or_else(|| u.session.clone());
    if u.is_local() { name } else { format!("{name} @ {}", u.arg) }
}

/// The other sessions as the menu lists them, from the sidebar's rows
/// (`side`: the app's tabs, and the sessions known on their hosts and
/// not open): the tabs but the one shown (`here`), those settled on
/// lately first (`recent`, the latest first: `Pool::by_recency`) and the
/// rest as the strip has them, each with how its work stands (`look`);
/// then the known ones, in the sidebar's order.
pub fn session_rows(side: &[crate::sidebar::Entry], here: TabId, recent: &[TabId], look: impl Fn(TabId) -> Option<Look>) -> Vec<SessionRow> {
    use crate::sidebar::Entry as Side;
    let host = |u: &SessionUrl| (!u.is_local()).then(|| u.arg.clone());
    let mut tabs: Vec<&crate::pool::Tab> = side.iter().filter_map(|e| if let Side::Tab(_, t) = e { Some(t) } else { None }).filter(|t| t.id != here).collect();
    // (stable: those never settled on keep the strip's order)
    tabs.sort_by_key(|t| recent.iter().position(|r| *r == t.id).unwrap_or(usize::MAX));
    let open = tabs.into_iter().map(|t| SessionRow { name: t.url.session.clone(), host: host(&t.url), to: Switch::Tab(t.id), look: look(t.id) });
    let known = side.iter().filter_map(|e| if let Side::Known(_, u) = e { Some(u) } else { None }).map(|u| SessionRow { name: u.session.clone(), host: host(u), to: Switch::Open(u.clone()), look: None });
    open.chain(known).collect()
}

impl Acme {
    /// The entries across the tabs, as things stand: each tab's open
    /// windows in layout order, then its closed files not open now, in
    /// the tabs' order, all of them said to be in their tab.
    fn finder_entries(&self, cx: &Context<Self>) -> Vec<Entry> {
        // another tab's closed: its files and directories, which a place
        // names (`go_in_tab`); a terminal or a page is opened again from
        // its own session
        let placed = |url: &SessionUrl| recently_closed(url).into_iter().filter(|c| matches!(c, Closed::File { .. } | Closed::Dir { .. })).collect::<Vec<_>>();
        let mut out = Vec::new();
        let parked = crate::pool::Pool::parked_nodes(cx);
        for t in crate::pool::Pool::tabs(cx) {
            let label = tab_label(&t.url, (t.id == self.tab).then_some(self.session.as_str()));
            if t.id == self.tab {
                out.extend(session_entries(&self.node, recently_closed(&t.url), t.id, Some(label)));
            } else if let Some((_, _, node)) = parked.iter().find(|(id, _, _)| *id == t.id) {
                out.extend(session_entries(node, placed(&t.url), t.id, Some(label)));
            }
        }
        out
    }

    /// The entries of the outline of what window `w` shows as sections,
    /// and which of them it is showing; none for one with no outline.
    fn window_sections(&mut self, w: WindowId, file: &str) -> Option<(Vec<Rc<Section>>, Option<usize>)> {
        let w = self.node.shown(w);
        let (heads, now_at) = self.sections_of(w)?;
        Some((heads.into_iter().enumerate().map(|(entry, (level, title, detail, failed, at))| Rc::new(Section { window: w, level, title, detail, failed, at, file: file.to_string(), entry })).collect(), now_at))
    }

    /// ⌘⇧O: the finder across the tabs.
    pub fn open_finder(&mut self, cx: &mut Context<Self>) {
        if self.again(Which::Finder, cx) {
            return;
        }
        let entries = self.finder_entries(cx);
        // this session's open windows' sections, in the windows' order,
        // and which the subject's window is showing (the one ringed, else
        // the last selected in: `subject`)
        let within = self.subject.window;
        let mut sections = Vec::new();
        let mut current = None;
        let tab = self.tab;
        for e in entries.iter().filter(|e| e.tab.as_ref().is_none_or(|(id, _)| *id == tab)) {
            let Some(w) = e.window else { continue };
            let (name, _) = e.split();
            let file = e.label.clone().filter(|l| !l.is_empty() && name.is_empty()).unwrap_or(name);
            let Some((of, now_at)) = self.window_sections(w, &file) else { continue };
            if Some(w) == within {
                current = now_at.map(|i| sections.len() + i);
            }
            sections.extend(of);
        }
        let mut f = Finder::new(entries, sections, within, current, Some(self.tab));
        f.from = within;
        self.finder = Some(f);
        self.finder_blink(cx);
    }

    /// The other sessions as the menu lists them now (`session_rows`),
    /// from what the sidebar has in hand: its rows, and each attached
    /// session's look as it last read it from its replica. No host is
    /// asked and no session walked.
    fn menu_sessions(&self, cx: &gpui::App) -> Vec<SessionRow> {
        let others = self.other_sessions(cx);
        session_rows(&self.sidebar_entries(cx), self.tab, &crate::pool::Pool::by_recency(cx), |id| others.get(&id).and_then(|o| o.0))
    }

    /// The windows' menu (the sidebar's foot's chevron, ⌘⇧A): this
    /// session's open windows, the latest used first, the other
    /// sessions, and the windows closed lately; or away with it, when it
    /// is up.
    pub fn open_windows_menu(&mut self, cx: &mut Context<Self>) {
        if self.again(Which::Menu, cx) {
            return;
        }
        let mut entries = session_entries(&self.node, recently_closed(&self.url), self.tab, None);
        // (a page by what it calls itself, which the app knows)
        for e in &mut entries {
            if let Some(w) = e.window {
                e.title = Some(crate::sidebar::title(&self.node, w, self.webs.title(self.node.shown(w)), 44));
            }
        }
        let (open, closed): (Vec<Entry>, Vec<Entry>) = entries.into_iter().partition(|e| e.window.is_some());
        // the sections of the subject's window, named as its row names it
        let within = self.subject.window;
        let named = within.and_then(|w| open.iter().find(|e| e.window == Some(w))).map(|e| {
            let (name, _) = e.split();
            e.label.clone().filter(|l| !l.is_empty() && name.is_empty()).unwrap_or(name)
        });
        let sections = within.zip(named).and_then(|(w, file)| self.window_sections(w, &file)).map(|(s, _)| s).unwrap_or_default();
        let entries = by_recency(open, &self.win_recent).into_iter().chain(closed).collect();
        let mut f = Finder::menu(entries, self.menu_sessions(cx), sections, Menu::default());
        f.from = within;
        f.shown = Some(self.url.clone());
        self.finder = Some(f);
        self.finder_blink(cx);
    }

    /// The finder's caret blinking while it is open; and with each
    /// blink, not each frame or keystroke, the menu's sessions as they
    /// are now (`menu_sessions`).
    fn finder_blink(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(BLINK).await;
            let open = cx
                .update(|cx| {
                    this.update(cx, |acme, cx| {
                        let open = acme.finder.is_some();
                        if open {
                            if acme.finder.as_ref().is_some_and(|f| f.menu.is_some()) {
                                let sessions = acme.menu_sessions(cx);
                                if let Some(f) = acme.finder.as_mut() {
                                    f.sessions_now(sessions);
                                }
                            }
                            cx.notify();
                        }
                        open
                    })
                    .unwrap_or(false)
                });
            if !open {
                break;
            }
        })
        .detach();
        cx.notify();
    }

    pub fn close_finder(&mut self, cx: &mut Context<Self>) {
        self.finder = None;
        cx.notify();
    }

    /// Keys while the finder is open.
    pub fn finder_key(&mut self, key: &str, ch: Option<&str>, mods: &gpui::Modifiers, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let Some(f) = self.finder.as_mut() else { return };
        f.caret_since = std::time::Instant::now();
        match key {
            "escape" => self.close_finder(cx),
            "enter" => {
                // ⇧↩: what was typed, whatever is chosen
                let typed = Some(f.filter.trim()).filter(|q| mods.shift && !q.is_empty()).map(|q| Pick::Typed(q.to_string()));
                let pick = typed.or_else(|| f.chosen().cloned());
                if let Some(p) = pick {
                    self.pick(p, window, cx);
                }
            }
            _ if Move::of(key, mods.control, mods.platform, mods.shift).is_some() => {
                if let Some(m) = Move::of(key, mods.control, mods.platform, mods.shift) {
                    f.go(m);
                }
                cx.notify();
            }
            _ => match f.filter.key(key, ch, mods) {
                crate::field::Edited::Changed => {
                    f.changed();
                    cx.notify();
                }
                crate::field::Edited::Moved => cx.notify(),
                crate::field::Edited::No => {}
            },
        }
    }

    /// Go there (`Entry::goes`): an open window is shown and the pointer
    /// warped to it (as acme warps to what it opens); one closed here is
    /// opened again as its kind is. In another tab: that tab first, and
    /// there once it is shown. A session's row: that session, as its row
    /// in the sidebar goes to it.
    pub fn pick(&mut self, p: Pick, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let e = match p {
            // the menu's own rows: a heading nothing, the rest of a part
            // shown in place, and where it leads the list that is there
            Pick::Head(_) => return,
            Pick::More(part) => {
                if let Some(f) = self.finder.as_mut() {
                    f.show_all(part);
                }
                return cx.notify();
            }
            Pick::Lead(to) => {
                self.finder = None;
                return match to {
                    Lead::Sessions => self.open_finder(cx),
                    Lead::Files => self.open_quick(cx),
                };
            }
            Pick::Session(s) => {
                self.finder = None;
                match s.to {
                    Switch::Tab(id) => self.switch_to(id, window, cx),
                    Switch::Open(url) => {
                        self.switch_to_url(&url, window, cx);
                        cx.defer(|cx| crate::shell::save_open(cx));
                    }
                }
                return cx.notify();
            }
            Pick::Section(s) => {
                self.finder = None;
                return self.go_to_section(&s, cx);
            }
            // what was typed: plumbed from the window the keys were in
            // when the list came up, as B3 on it there would be
            Pick::Typed(text) => {
                let from = self.finder.take().and_then(|f| f.from).filter(|w| self.node.state.window(*w).is_ok());
                self.look(from.map(ExecCtx::Window).unwrap_or(ExecCtx::Top), &text);
                return cx.notify();
            }
            // a session by the name typed: made as ⌘T's picker makes one
            Pick::Create(url) => {
                self.finder = None;
                let host = crate::shell::Host::of(&url);
                return self.choose(crate::shell::Row::Create(url, host), window, cx);
            }
            Pick::Entry(e) => e,
        };
        self.finder = None;
        match e.goes(self.tab) {
            Goes::Reopen(c) => self.reopen(&c, cx),
            Goes::Place { tab, name } => self.go_in_tab(tab, Loc { session: None, name, pos: Pos::Keep }, window, cx),
        }
    }

    /// Go to `loc` in tab `tab` (none, this one): that tab first, when it
    /// is another, and there once it is shown.
    pub fn go_in_tab(&mut self, tab: Option<crate::pool::TabId>, loc: Loc, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if let Some(id) = tab.filter(|id| *id != self.tab) {
            self.switch_to(id, window, cx);
            // a parked tab is here at once, and the pick is made in it as
            // in any; one still attaching lands there once its window is
            if !self.connected || self.node.state.meta.id.is_empty() {
                self.pending_goto = Some(loc);
                self.sync();
                self.after();
                cx.notify();
                return;
            }
        }
        // a jump: the origin goes on the back stack, and we land there
        let _ = apex_server::proposal::apply(&mut self.node, &mut self.log, apex_server::Proposal::Goto { loc });
        self.sync();
        self.after();
        cx.notify();
    }

    /// Body `w`'s outline, as the finder lists it -- (level, title,
    /// detail, failed, where) an entry -- and which entry it is showing:
    /// as the session says it (`apex_server::outline`), whatever the
    /// body is. Which entry a page is at is its client's to know, the
    /// page being scrolled here.
    #[allow(clippy::type_complexity)]
    fn sections_of(&mut self, w: FaceRef) -> Option<(Vec<(u8, String, Option<String>, bool, apex_server::outline::At)>, Option<usize>)> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        let entries = apex_server::outline::of(&self.node, w, now)?;
        let current = match self.node.pane(w)?.body {
            Body::Page(_) => self.webs.said(w).filter(|t| t.heads.len() == entries.len()).and_then(|t| t.current(self.webs.page_scroll(w))),
            _ => apex_server::outline::current(&self.node, w, &entries),
        };
        Some((entries.into_iter().map(|e| (e.level, e.title, e.detail, e.failed, e.at)).collect(), current))
    }

    /// A section picked: its window shown (a jump, as any pick is), and
    /// shown at the section -- a text with its line at the top and dot
    /// there, a terminal scrolled to the command, a page to the entry.
    fn go_to_section(&mut self, s: &Section, cx: &mut Context<Self>) {
        use apex_server::outline::At;
        let loc = Loc { session: None, name: s.window.window.0.to_string(), pos: Pos::Keep };
        let _ = apex_server::proposal::apply(&mut self.node, &mut self.log, apex_server::Proposal::Goto { loc });
        match (self.node.pane(s.window).map(|x| x.body), s.at) {
            (Some(Body::Text(_)), At::Text(a)) => {
                let v = s.window.view();
                if let Some(t) = self.text_of(v) {
                    let a = a.min(t.len());
                    let start = t.line_start(t.line_of(a));
                    let _ = self.node.set_origin(&mut self.log, v, start);
                    let _ = self.node.select(&mut self.log, v, a, a);
                }
            }
            (Some(Body::Term(t)), At::Term(line)) => {
                let top = self.node.state.terms.get(&t).map(|x| x.top).unwrap_or(0);
                self.term_scroll(t, line as isize - top as isize);
            }
            (Some(Body::Page(_)), At::Page(i)) => {
                let _ = apex_server::proposal::apply(&mut self.node, &mut self.log, apex_server::Proposal::PageScroll { window: s.window, scroll: Some(Scroll::Outline(i)) });
            }
            // a PDF's entry: its page
            (Some(Body::Text(_)), At::Sheet(n)) => {
                let _ = apex_server::proposal::apply(&mut self.node, &mut self.log, apex_server::Proposal::PageScroll { window: s.window, scroll: Some(Scroll::Line(n)) });
            }
            _ => {}
        }
        self.sync();
        self.after();
        cx.notify();
    }

    /// Windows that went since the last look: each goes on the list, as
    /// it was when last seen (`Closings`) -- and what has come that the
    /// list holds as closed comes off it. This runs every frame.
    pub fn track_closed(&mut self) {
        // the window with the keys is the one used latest (the menu's order)
        if let Some(w) = self.key_window() {
            if self.win_recent.first() != Some(&w) {
                self.win_recent.retain(|x| *x != w);
                self.win_recent.insert(0, w);
                self.win_recent.truncate(64);
            }
        }
        // (a session on its way: what is here is not its windows)
        if self.waiting.is_some() {
            return;
        }
        let webs = &self.webs;
        let Some(found) = self.closings.look(&self.url, &self.node, |w| webs.title(FaceRef::body(w)).map(String::from)) else { return };
        if found.switched {
            self.win_recent.clear();
            sweep(&closed_dir());
        }
        for c in &found.gone {
            c.note(&self.url, &self.node);
        }
        if !found.came.is_empty() {
            forget_closed(&self.url, &found.came);
        }
    }

    /// `c`, closed lately, opened again (`Closed::reopen`), in the column
    /// worked in last: a file at the line it showed, a directory, a page
    /// at its address -- each a place gone to, as a closed file always
    /// was; a terminal a new one where it was, its program resumed when
    /// it said how (the daemon starts it as it does a restored
    /// terminal's, `Server::term_again`); a transcript Win there; one
    /// whose text was kept the window it was, with that text
    /// (`Server::window_again`). It is closed no longer -- unless the
    /// host is not there to make it again.
    pub fn reopen(&mut self, c: &Closed, cx: &mut Context<Self>) {
        if self.refuses_input() {
            return;
        }
        // (its text gone from under it: the file it was of, if any)
        let kept = match c {
            Closed::Kept { id, .. } => std::fs::read_to_string(closed_dir().join(format!("{id}.json"))).ok(),
            _ => None,
        };
        let lost = match c {
            Closed::Kept { at, .. } if kept.is_none() => Some(c.clone().by(at + KEPT_FOR)),
            _ => None,
        };
        forget_closed(&self.url, &[c.key()]);
        let c = match &lost {
            Some(None) => {
                let _ = self.node.errors(&mut self.log, None, &format!("Reopen: what was kept of {} is gone\n", c.title()));
                self.sync();
                self.after();
                return cx.notify();
            }
            Some(Some(file)) => file,
            None => c,
        };
        let l = &self.node.state.layout;
        let col = self.node.activecol.filter(|c| l.column(*c).is_some()).or_else(|| l.cols.last().map(|c| c.id));
        let go = |this: &mut Self, name: String, pos: Pos| {
            let _ = apex_server::proposal::apply(&mut this.node, &mut this.log, apex_server::Proposal::Goto { loc: Loc { session: None, name, pos } });
        };
        match c.reopen() {
            Reopen::File { path, line } => go(self, path, if line > 0 { Pos::Line(line) } else { Pos::Keep }),
            Reopen::Dir { path } => go(self, path, Pos::Keep),
            Reopen::Web { url } => go(self, url, Pos::Keep),
            Reopen::Resume { dir, cmd } => self.term_again(col, &dir, Some(apex_core::dump::DumpResume { argv: cmd, cwd: Some(dir.clone()) })),
            Reopen::Shell { dir } => self.term_again(col, &dir, None),
            Reopen::Win { dir } => match &mut self.backend {
                crate::app::Backend::Remote(link) => link.send(&apex_server::proto::ClientMsg::WinAgain { dir }),
                crate::app::Backend::Local(server) => server.win_again(&self.node, &dir),
            },
            Reopen::Kept { .. } => {
                let col = col.or_else(|| self.node.new_column(&mut self.log, None).ok());
                if let (Some(col), Some(window)) = (col, kept) {
                    match &mut self.backend {
                        crate::app::Backend::Remote(link) => link.send(&apex_server::proto::ClientMsg::WindowAgain { col, window }),
                        crate::app::Backend::Local(server) => {
                            if let Ok(p) = server.window_again(&self.node, col, &window) {
                                apex_server::perform(&mut self.node, &mut self.log, vec![p]);
                            }
                        }
                    }
                }
            }
        }
        self.sync();
        self.after();
        cx.notify();
    }

    /// A terminal in `dir` again, in column `col`, its program resumed by
    /// `resume` when given: the daemon's to make (`ClientMsg::TermAgain`).
    fn term_again(&mut self, col: Option<ColumnId>, dir: &str, resume: Option<apex_core::dump::DumpResume>) {
        let Some(col) = col else { return };
        match &mut self.backend {
            crate::app::Backend::Remote(link) => link.send(&apex_server::proto::ClientMsg::TermAgain { col, dir: dir.to_string(), resume }),
            crate::app::Backend::Local(server) => {
                if let Ok(p) = server.term_again(&mut self.log, &self.node, col, dir, resume.as_ref()) {
                    apex_server::perform(&mut self.node, &mut self.log, vec![p]);
                }
            }
        }
    }

    /// ⌘⇧T: the window closed last in this session, opened again; a beep
    /// when none is remembered.
    pub fn reopen_last(&mut self, cx: &mut Context<Self>) {
        match recently_closed(&self.url).into_iter().next() {
            Some(c) => self.reopen(&c, cx),
            None => crate::attention::beep(),
        }
    }

    /// The finder, when open: Zed's file finder in acme's colours across
    /// the tabs; the menu a popover over the sidebar's foot, where its
    /// chevron is -- or, the sidebar hidden and no foot to be over, where
    /// the palettes come, in the middle of the window under their veil.
    pub fn finder_panel(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let f = self.finder.as_ref()?;
        let picks = f.picks();
        let t = crate::theme::theme();
        let menu = f.menu.is_some();
        let hint = if menu { "Search windows and sessions…" } else { "Go to a window or section in any tab, or a file closed lately…" };
        let field = crate::shell::palette_field(crate::field::field_view(&f.filter, f.caret_visible(), hint, true));
        // the pointer on a row chooses it, once the pointer has moved
        let over = |i: usize| {
            cx.listener(move |this: &mut Acme, e: &gpui::MouseMoveEvent, _, cx| {
                if this.finder.as_mut().is_some_and(|f| f.pointer(crate::shell::pointer_at(e), i)) {
                    cx.notify();
                }
            })
        };
        let row = |picked: bool, i: usize| {
            let row = crate::shell::palette_row(picked, crate::shell::Act::Look);
            row.on_mouse_move(over(i))
        };
        let cwd = self.node.state.meta.cwd.clone();
        let typed = !f.filter.trim().is_empty();
        // in the menu, where a window is, for one its name does not tell
        // from the rest (`sidebar::apart`): of all the menu holds, open
        // and closed, whatever is listed of it now
        let places = if menu {
            let closed: Vec<crate::sidebar::Named> = f.entries.iter().filter(|e| e.window.is_none()).filter_map(|e| e.closed.as_ref()).map(|c| crate::sidebar::Named { name: c.title(), place: c.was(&cwd), ..Default::default() }).collect();
            crate::sidebar::wheres(&self.node, |w| self.webs.title(self.node.shown(w)).map(String::from), &closed, crate::sidebar::PLACE_ROOM)
        } else {
            Default::default()
        };
        // the rows in view alone, however many there are; the wheel moves
        // them, the keys the cursor
        let mut list = div()
            .id("finder-list")
            .flex()
            .flex_col()
            .px(px(crate::shell::POPOVER_PAD))
            .pb(px(crate::shell::POPOVER_PAD))
            .on_scroll(cx.listener(|this, e: &gpui::ScrollEvent, _, cx| {
                if this.finder.as_mut().is_some_and(|f| f.wheel(crate::shell::wheel_rows(e))) {
                    cx.notify();
                }
                cx.stop_propagation();
            }));
        let view = f.list.view(picks.len());
        for (i, pick) in picks.iter().enumerate().skip(view.start).take(view.len()) {
            let picked = i == f.cursor();
            let dim = crate::shell::palette_dim(picked, crate::shell::Act::Look);
            let go = |p: Pick| {
                cx.listener(move |this: &mut Acme, _: &gpui::MouseDownEvent, window, cx| {
                    this.pick(p.clone(), window, cx);
                    cx.stop_propagation();
                })
            };
            let e = match pick {
                Pick::Entry(e) => e,
                // the menu's own rows: a part's heading, the rest of a
                // part, and where it leads on (a line before the first)
                Pick::Head(part) => {
                    list = list.child(crate::shell::note(part.heading()).when(i > 0, |d| d.mt(px(4.))));
                    continue;
                }
                Pick::More(part) => {
                    list = list.child(row(picked, i).id(("goto", i)).child(div().flex_none().w(px(14.))).child(div().text_color(dim).child(part.more())).on_mouse_down(MouseButton::Left, go(pick.clone())));
                    continue;
                }
                Pick::Lead(to) => {
                    let (says, key) = to.says();
                    if !matches!(i.checked_sub(1).and_then(|k| picks.get(k)), Some(Pick::Lead(_))) && i > 0 {
                        list = list.child(crate::shell::divider());
                    }
                    list = list.child(
                        row(picked, i)
                            .id(("goto", i))
                            .child(div().flex_none().w(px(16.)).flex().justify_center().text_color(dim).child(crate::icons::glyph(crate::icons::CHEVRON, 12.)))
                            .child(div().flex_none().child(says))
                            .child(div().flex_1())
                            .child(div().flex_none().text_size(px(11.5)).text_color(dim).child(key))
                            .on_mouse_down(MouseButton::Left, go(pick.clone())),
                    );
                    continue;
                }
                // what was typed, and a session to make of it: a line
                // before them, as before where the menu leads
                Pick::Typed(_) | Pick::Create(_) => {
                    let (glyph, says, right) = match pick {
                        Pick::Create(u) => ("plus", format!("New session “{}”", u.session), (!u.is_local()).then(|| u.arg.clone()).unwrap_or_default()),
                        Pick::Typed(text) => ("return", format!("Open “{text}”"), "as typed  ⇧↩".to_string()),
                        _ => unreachable!(),
                    };
                    if matches!(pick, Pick::Typed(_)) && i > 0 {
                        list = list.child(crate::shell::divider());
                    }
                    list = list.child(
                        row(picked, i)
                            .id(("goto", i))
                            .child(div().flex_none().w(px(16.)).flex().justify_center().text_color(dim).child(crate::icons::glyph(glyph, 12.)))
                            .child(div().flex_1().min_w_0().truncate().child(says))
                            .child(div().flex_none().max_w(px(150.)).truncate().text_size(px(11.5)).text_color(dim).child(right))
                            .on_mouse_down(MouseButton::Left, go(pick.clone())),
                    );
                    continue;
                }
                // another session: its disc and initial as the sidebar
                // draws them, small (a ring for one not open, and its
                // name fainter), its one mark over the disc, its name,
                // and its host at the right when it is elsewhere
                Pick::Session(s) => {
                    const DISC: f32 = 16.;
                    let known = matches!(s.to, Switch::Open(_));
                    let idle = crate::sidebar::avatar_idle(crate::theme::is_dark());
                    let initial = s.name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "·".into());
                    let disc = div().size(px(DISC)).rounded_full().flex().items_center().justify_center().text_size(px(9.5)).font_weight(crate::fonts::weight(gpui::FontWeight::BOLD));
                    let disc = if known { disc.border(px(1.25)).border_color(rgb(idle)).text_color(dim) } else { disc.bg(rgb(idle)).text_color(rgb(t.initial_ink(idle))) };
                    let under = if picked { crate::theme::step(t.panel_bg, 1) } else { t.panel_bg };
                    let avatar = div().flex_none().relative().size(px(DISC)).child(disc.child(initial)).children(crate::activity::corner(s.look, DISC, under, t.panel_text, &t));
                    list = list.child(
                        row(picked, i)
                            .id(("goto", i))
                            .child(avatar)
                            .child(div().flex_1().min_w_0().truncate().when(known && !picked, |d| d.text_color(dim)).child(s.name.clone()))
                            .children(s.host.clone().map(|h| div().flex_none().max_w(px(150.)).truncate().text_size(px(11.5)).text_color(dim).child(h)))
                            .on_mouse_down(MouseButton::Left, go(pick.clone())),
                    );
                    continue;
                }
                // in the menu, a section of the window the keys were
                // in: a popover's row, its window named at the right
                Pick::Section(s) if menu => {
                    let p = pick.clone();
                    list = list.child(
                        row(picked, i)
                            .id(("goto", i))
                            .child(div().flex_none().w(px(16.)).flex().justify_center().text_color(dim).child(crate::icons::glyph(crate::icons::CHEVRON, 12.)))
                            .child(div().flex_none().w(px(10. * (s.level.saturating_sub(1)) as f32)))
                            .child(div().min_w_0().truncate().child(if s.failed { format!("✗ {}", s.title) } else { s.title.clone() }))
                            .child(div().flex_1().min_w_0().truncate().text_size(px(11.5)).text_color(dim).child(s.detail.clone().unwrap_or_default()))
                            .child(div().flex_none().max_w(px(120.)).truncate().text_size(px(11.5)).text_color(dim).child(s.file.clone()))
                            // a command's dot: its own buttons, as by its prompt
                            .children(self.dot_view(s.window, s.entry, cx))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    this.pick(p.clone(), window, cx);
                                    cx.stop_propagation();
                                }),
                            ),
                    );
                    continue;
                }
                Pick::Section(s) => {
                    let p = pick.clone();
                    // a section: indented by depth under its window; its
                    // window named when found by a query
                    let row = crate::shell::palette_row(picked, crate::shell::Act::Look)
                        .id(("goto", i))
                        .cursor_default()
                        .on_mouse_move(over(i))
                        .child(div().flex_none().w(px(16.)).flex().justify_center().text_color(dim).child(crate::icons::glyph(crate::icons::CHEVRON, 12.)))
                        .child(div().flex_none().w(px(12. * (s.level.saturating_sub(1)) as f32)))
                        .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(if s.failed { format!("✗ {}", s.title) } else { s.title.clone() }))
                        .child(div().flex_1().min_w_0().whitespace_nowrap().overflow_hidden().text_ellipsis().text_size(px(12.)).text_color(dim).child(s.detail.clone().unwrap_or_default()))
                        .when(typed, |d| d.child(div().flex_none().max_w(px(220.)).overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(px(11.5)).text_color(dim).child(s.file.clone())))
                        // a command's dot: its own buttons, as by its prompt
                        .children(self.dot_view(s.window, s.entry, cx))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                this.pick(p.clone(), window, cx);
                                cx.stop_propagation();
                            }),
                        );
                    list = list.child(row);
                    continue;
                }
            };
            // in the menu: its kind's icon, its name, and at the right
            // where one closed was, and where an open one is when its
            // name does not say which it is (`places`); and what opening
            // one closed does when that is not what was closed
            if menu {
                let (icon, name, was, says) = match (&e.closed, e.window) {
                    (Some(c), None) => (c.icon(), c.title(), crate::sidebar::cut(&c.was(&cwd), crate::sidebar::PLACE_ROOM), c.hint()),
                    (_, Some(w)) => (crate::card::kind(&self.node, w), crate::sidebar::title(&self.node, w, self.webs.title(self.node.shown(w)), 44), places.get(&w).cloned().unwrap_or_default(), None),
                    (None, None) => (crate::card::Kind::Text, e.split().0, e.split().1, None),
                };
                let ink = if picked { t.sweep(false).1 } else { t.panel_dim };
                list = list.child(
                    row(picked, i)
                        .id(("goto", i))
                        .child(crate::icons::element(icon.icon(), 16., ink))
                        .child(div().flex_1().min_w_0().truncate().child(crate::text_element::said(name, 13.)))
                        .children(says.map(|h| div().flex_none().text_size(px(11.5)).italic().text_color(dim).child(h)))
                        .when(!was.is_empty(), |d| d.child(div().flex_none().max_w(px(190.)).truncate().text_size(px(11.5)).text_color(dim).child(crate::text_element::said(was, 11.5))))
                        .on_mouse_down(MouseButton::Left, go(pick.clone())),
                );
                continue;
            }
            // the name, its label beside it as the tag has it, the folder
            let (name, dir) = e.split();
            let open = e.window.is_some();
            let mark = match (open, e.kind) {
                (true, WinKind::Term) => "▶",
                (true, _) => "●",
                (false, _) => "○",
            };
            let p = pick.clone();
            let row = crate::shell::palette_row(picked, crate::shell::Act::Look)
                .id(("goto", i))
                .cursor_default()
                .on_mouse_move(over(i))
                .child(div().flex_none().w(px(16.)).flex().justify_center().text_size(px(12.)).text_color(dim).child(mark))
                // one line, whatever the lengths: the name and the badges
                // keep theirs, the directory gives way and is cut short
                .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().when(!open && !picked, |d| d.text_color(dim)).child(name))
                .when_some(e.label.clone().filter(|l| !l.is_empty()), |d, l| {
                    d.child(
                        div()
                            .flex_none()
                            .max_w(px(220.))
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .px(px(6.))
                            .rounded(px(4.))
                            .text_size(px(11.5))
                            .bg(rgb(crate::theme::step(t.panel_bg, 1)))
                            .text_color(rgb(t.panel_text))
                            .child(l),
                    )
                })
                .child(div().flex_1().min_w_0().whitespace_nowrap().overflow_hidden().text_ellipsis().text_size(px(12.)).text_color(dim).child(crate::text_element::said(dir, 12.)))
                .when(!open, |d| d.child(div().flex_none().whitespace_nowrap().text_size(px(11.)).text_color(dim).child("closed")))
                // the tab it is in: this one's marked so, the others named
                .when_some(e.tab.clone(), |d, (id, label)| {
                    let here = id == self.tab;
                    let badge = div()
                        .flex_none()
                        .max_w(px(200.))
                        .overflow_hidden()
                        .text_ellipsis()
                        .px(px(6.))
                        .rounded(px(4.))
                        .border_1()
                        .text_size(px(11.))
                        .whitespace_nowrap()
                        .border_color(rgb(t.panel_border))
                        .text_color(dim)
                        // this tab: the quiet mark every list has for where it is
                        .flex()
                        .items_center()
                        .gap(px(3.))
                        .children(here.then(crate::shell::here))
                        .child(div().min_w_0().overflow_hidden().text_ellipsis().child(label));
                    d.child(badge)
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.pick(p.clone(), window, cx);
                        cx.stop_propagation();
                    }),
                );
            list = list.child(row);
        }
        if picks.is_empty() {
            list = list.child(crate::shell::empty(crate::shell::NOTHING));
        }
        // the foot every picker has: what Return does to the row chosen,
        // and the way out
        let does = f.chosen().map(|p| p.does().to_lowercase()).filter(|d| !d.is_empty());
        let foot = crate::shell::foot(None, &crate::shell::foot_keys(does.as_deref(), typed.then_some("⇧↩ open as typed")));
        if menu {
            let panel = crate::shell::palette_panel()
                .id("windows-menu")
                .child(self.overlay_mark())
                .child(field)
                .child(list.px(px(crate::shell::POPOVER_PAD)).pb(px(crate::shell::POPOVER_PAD)))
                .child(foot)
                .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.stop_propagation()));
            if !self.sidebar_shown() {
                // (a press off it puts it away, as it does the palettes)
                return Some(deferred(crate::shell::palette_place(panel).into_any_element()).with_priority(2));
            }
            // over the foot; a press off it puts it away
            let panel = panel.absolute().left(px(crate::sidebar::INSET + 6.)).bottom(px(crate::sidebar::INSET + crate::sidebar::FOOT_H + 6.));
            let off = cx.listener(|this: &mut Acme, _: &gpui::MouseDownEvent, _, cx| {
                this.close_finder(cx);
                cx.stop_propagation();
            });
            let place = div().id("windows-menu-off").absolute().top(px(0.)).left(px(0.)).size_full().on_mouse_down(MouseButton::Left, off).child(panel);
            return Some(deferred(crate::shell::fade_in("windows-menu", place).into_any_element()).with_priority(2));
        }
        let panel = crate::shell::palette_panel()
            .child(self.overlay_mark())
            .child(field)
            .child(list)
            .child(foot)
            .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.stop_propagation()));
        // Manifold's palette, as the picker is
        Some(deferred(crate::shell::palette_place(panel).into_any_element()).with_priority(2))
    }
}

#[cfg(test)]
impl Finder {
    /// The finder across the tabs over `n` open windows, in no tab.
    pub(crate) fn with(n: usize) -> Finder {
        let entries = (0..n).map(|i| Entry { name: format!("/x/w{i}.rs"), label: None, title: None, window: Some(WindowId(i as u64 + 1)), kind: WinKind::File, tab: None, closed: None }).collect();
        Finder::new(entries, Vec::new(), None, None, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_core::{AttachmentKind, Cell, ColumnId, Log, PromptMark, Rect, Shard, TermId};

    /// An open window of this session, as the menu has it.
    fn open(name: &str, w: u64) -> Entry {
        Entry { name: name.into(), label: None, title: None, window: Some(WindowId(w)), kind: WinKind::File, tab: None, closed: None }
    }

    /// An open window in tab `tab`, as the finder across the tabs has it.
    fn in_tab(name: &str, w: u64, tab: u64, label: &str) -> Entry {
        Entry { tab: Some((TabId(tab), label.into())), ..open(name, w) }
    }

    /// One closed in this session.
    fn gone(c: Closed) -> Entry {
        Entry { name: c.name().to_string(), label: c.label(), title: None, window: None, kind: c.kind(), tab: None, closed: Some(c) }
    }

    fn file(path: &str) -> Closed {
        Closed::File { path: path.into(), line: 1 }
    }

    /// A session open in the app, in tab `tab`; and one known on its
    /// host and not open.
    fn tabbed(name: &str, tab: u64) -> SessionRow {
        SessionRow { name: name.into(), host: None, to: Switch::Tab(TabId(tab)), look: None }
    }

    fn known(name: &str) -> SessionRow {
        SessionRow { name: name.into(), host: None, to: Switch::Open(SessionUrl::local(name)), look: None }
    }

    /// A row, said: a window's or a file's name, a section's title, a
    /// session's name, and the menu's own rows by what they read.
    fn said(p: &Pick) -> String {
        match p {
            Pick::Entry(e) => e.name.clone(),
            Pick::Section(s) => format!("§{}", s.title),
            Pick::Session(s) => format!("@{}", s.name),
            Pick::Head(part) => format!("# {}", part.heading()),
            Pick::More(part) => format!("… {}", part.more()),
            Pick::Lead(to) => format!("› {}", to.says().0),
            Pick::Typed(text) => format!("↩ {text}"),
            Pick::Create(u) => format!("+ {u}"),
        }
    }

    /// The rows found or listed: all but what was typed itself, which
    /// every list typed in ends with (`all` has those too).
    fn rows(f: &Finder) -> Vec<String> {
        f.picks().iter().filter(|p| !matches!(p, Pick::Typed(_) | Pick::Create(_))).map(said).collect()
    }

    fn all(f: &Finder) -> Vec<String> {
        f.picks().iter().map(said).collect()
    }

    fn typed(f: &mut Finder, q: &str) {
        f.filter = q.into();
        f.changed();
    }

    fn section(w: u64, level: u8, title: &str, at: usize, file: &str) -> Rc<Section> {
        Rc::new(Section { window: FaceRef::body(WindowId(w)), level, title: title.into(), detail: None, failed: false, at: apex_server::outline::At::Text(at), file: file.into(), entry: 0 })
    }

    #[test]
    fn the_file_name_beats_the_directory_and_open_beats_closed() {
        let a = score("main", "/src/apex/crates/apex-client/src/main.rs").unwrap();
        let b = score("main", "/src/main-things/other/file.rs").unwrap();
        assert!(a > b, "{a} vs {b}");
        assert!(score("zzz", "/src/main.rs").is_none());
        // consecutive letters in the name beat scattered ones
        let c = score("app", "/x/app.rs").unwrap();
        let d = score("app", "/a/p/p.rs").unwrap();
        assert!(c > d, "{c} vs {d}");
        let mut f = Finder::new(vec![gone(file("/x/closed.rs")), open("/x/open.rs", 1)], Vec::new(), None, None, None);
        typed(&mut f, "rs");
        assert_eq!(rows(&f), ["/x/open.rs", "/x/closed.rs"]);
    }

    #[test]
    fn a_window_is_found_by_its_label_and_shows_its_name_and_folder() {
        let e = |name: &str, label: Option<&str>, w: u64| Entry { label: label.map(String::from), ..open(name, w) };
        let mut f = Finder::new(vec![e("/src/apex/notes.md", None, 1), e("/src/apex/", Some("rust-analyzer"), 2), e("/src/apex/a/x.rs", None, 3)], Vec::new(), None, None, None);
        typed(&mut f, "analyzer");
        let picks = f.picks();
        assert_eq!(rows(&f).len(), 1, "{picks:?}");
        assert!(matches!(&picks[0], Pick::Entry(e) if e.window == Some(WindowId(2))));
        // what its row calls it, when that is neither: a terminal by its
        // program's name for its work (an agent's conversation)
        let agent = Entry { title: Some("update-del-lens-behaviour".into()), kind: WinKind::Term, ..e("/src/apex/", Some("claude"), 4) };
        let mut f = Finder::menu(vec![e("/src/apex/notes.md", None, 1), agent, e("/src/apex/a/x.rs", None, 3)], Vec::new(), Vec::new(), Menu::default());
        typed(&mut f, "update");
        assert!(matches!(f.picks().first(), Some(Pick::Entry(e)) if e.window == Some(WindowId(4))), "{:?}", f.picks());
        // a folder's last part with its slash, and the folder it is in
        assert_eq!(e("/src/apex/", None, 1).split(), ("apex/".to_string(), "/src/".to_string()));
        assert_eq!(e("/src/apex/notes.md", None, 1).split(), ("notes.md".to_string(), "/src/apex/".to_string()));
        assert_eq!(e("/", None, 1).split(), ("/".to_string(), String::new()));
    }

    // ---- across the tabs (⌘⇧O) ----------------------------------------------

    /// Nothing typed: the windows, the one the keys are in with its
    /// sections under it, the cursor on the section it is showing -- so
    /// ↑↩ is the section before.
    #[test]
    fn across_the_tabs_it_starts_at_the_section_the_window_is_showing() {
        let sections = vec![section(1, 1, "intro", 0, "a.md"), section(2, 1, "fn one", 0, "b.rs"), section(2, 1, "fn two", 10, "b.rs"), section(2, 2, "fn three", 20, "b.rs")];
        let mut f = Finder::new(vec![open("/x/a.md", 1), open("/x/b.rs", 2), open("/x/c.rs", 3)], sections, Some(WindowId(2)), Some(2), None);
        // a.md's sections are not listed: it is not the window the keys are in
        assert_eq!(rows(&f), ["/x/a.md", "/x/b.rs", "§fn one", "§fn two", "§fn three", "/x/c.rs"]);
        assert!(matches!(&f.picks()[f.cursor()], Pick::Section(s) if s.title == "fn two"));
        f.go(Move::Up);
        assert!(matches!(&f.picks()[f.cursor()], Pick::Section(s) if s.title == "fn one"));
    }

    /// Typed: sections of every window are found by title, or by the
    /// window's name and the title, a window first at equal scores.
    #[test]
    fn across_the_tabs_a_query_finds_any_windows_sections() {
        let sections = vec![section(1, 1, "Install", 0, "README.md"), section(2, 1, "fn parse", 0, "lib.rs"), section(3, 1, "fn parse", 0, "main.rs")];
        let mut f = Finder::new(vec![open("/x/README.md", 1), open("/x/lib.rs", 2), open("/x/main.rs", 3)], sections, None, None, None);
        typed(&mut f, "install");
        assert!(matches!(&f.picks()[0], Pick::Section(s) if s.title == "Install"), "{:?}", f.picks());
        typed(&mut f, "main parse");
        assert!(matches!(&f.picks()[0], Pick::Section(s) if s.window == FaceRef::body(WindowId(3))), "{:?}", f.picks());
        assert_eq!(f.cursor(), 0);
    }

    /// Fast: twenty thousand sections ranked for a keystroke.
    #[test]
    fn ranking_many_sections_is_quick() {
        let sections: Vec<Rc<Section>> = (0..20_000).map(|i| section(1 + i % 40, 1 + (i % 3) as u8, &format!("fn handle_event_{i}"), i as usize, "server.rs")).collect();
        let mut f = Finder::new(Vec::new(), sections, None, None, None);
        let t = std::time::Instant::now();
        typed(&mut f, "hev12");
        let took = t.elapsed();
        assert!(!f.picks().is_empty());
        eprintln!("ranked 20000 sections in {took:?}");
        assert!(took < std::time::Duration::from_millis(250), "{took:?}");
    }

    #[test]
    fn across_the_tabs_this_tab_comes_first_at_equal_scores_and_a_pick_in_another_switches_there_and_lands() {
        let here = SessionUrl::local("main").with_id("aaaa");
        let there = SessionUrl::local("work").with_id("bbbb");
        let (t_here, t_there) = (TabId(1), TabId(2));
        let mut f = Finder::new(vec![in_tab("/w/src/lib.rs", 1, 2, "work"), in_tab("/m/src/lib.rs", 2, 1, "main")], Vec::new(), None, None, Some(t_here));
        // no sessions' rows and no headings here: windows, every tab's
        assert_eq!(rows(&f), ["/w/src/lib.rs", "/m/src/lib.rs"]);
        typed(&mut f, "lib");
        assert_eq!(rows(&f), ["/m/src/lib.rs", "/w/src/lib.rs"]);
        // this tab's: the window, by its id. Another's: its tab first
        let goes: Vec<Goes> = f.picks().iter().filter_map(|p| if let Pick::Entry(e) = p { Some(e.goes(t_here)) } else { None }).collect();
        assert_eq!(goes, [Goes::Place { tab: None, name: "2".into() }, Goes::Place { tab: Some(t_there), name: "1".into() }]);
        // one closed in this tab is opened again as its kind is; a file
        // closed in another is a place there
        let closed_in = |tab: u64| Entry { tab: Some((TabId(tab), "x".into())), ..gone(file("/x/gone.rs")) };
        assert_eq!(closed_in(1).goes(t_here), Goes::Reopen(file("/x/gone.rs")));
        assert_eq!(closed_in(2).goes(t_here), Goes::Place { tab: Some(t_there), name: "/x/gone.rs".into() });
        assert_eq!(gone(file("/x/gone.rs")).goes(t_here), Goes::Reopen(file("/x/gone.rs")));
        // a remote tab is named with its host
        assert_eq!(super::tab_label(&here, Some("main")), "main");
        assert_eq!(super::tab_label(&there, None), "work");
    }

    // ---- closed windows ------------------------------------------------------

    fn session() -> (Log, Node, ColumnId) {
        let mut log = Log::new();
        let (a, _) = log.attach(AttachmentKind::Ui, "ui");
        let mut node = Node::new(a);
        node.catch_up(&log).unwrap();
        let col = node.init_session(&mut log).unwrap();
        node.resize_layout(&mut log, Rect::new(0, 0, 1000, 600)).unwrap();
        (log, node, col)
    }

    /// A terminal in `/tmp/proj/` labelled `label`, the commands its
    /// shell marked `cmds`, its program resumed by `resume`. (Its shard
    /// is its server's to write: its state is put here as the server's
    /// entries would leave it.)
    fn term(log: &mut Log, node: &mut Node, col: ColumnId, label: &str, cmds: &[&str], resume: Option<apex_core::dump::DumpResume>) -> WindowId {
        use apex_core::state::Term;
        let t = TermId(node.state.terms.len() as u64 + 1);
        node.create_shard(log, Shard::Term(t)).unwrap();
        let blank = Cell { ch: ' ', fg: 0, bg: 0, flags: 0, link: 0 };
        let marks = cmds.iter().map(|c| PromptMark { prompt: 0, output: Some(1), end: Some(2), exit: Some(0), cmd: Some(c.to_string()), started: Some(1), ended: Some(2), seq: 0 }).collect();
        node.state.terms.insert(t, Term { cols: 20, rows: 4, grid: vec![vec![blank; 20]; 4], links: Vec::new(), cursor: (0, 0), cursor_visible: true, exit: None, top: 0, total: 4, working: false, progress: None, marks, hits: None, alt: false, status: Vec::new(), resume });
        node.open_term_window(log, col, "/tmp/proj/", Some(label.into()), t).unwrap()
    }

    fn resumes(argv: &[&str], cwd: Option<&str>) -> apex_core::dump::DumpResume {
        apex_core::dump::DumpResume { argv: argv.iter().map(|a| a.to_string()).collect(), cwd: cwd.map(String::from) }
    }

    #[test]
    fn a_window_closed_is_remembered_by_its_kind_and_opened_again_as_its_kind_is() {
        let (mut log, mut node, col) = session();
        // a file, scrolled: its path and the line it showed
        let text = "one\ntwo\nthree\nfour\n";
        let file = node.new_window(&mut log, col, "/tmp/proj/src/main.rs", text).unwrap();
        node.set_origin(&mut log, ViewId::Body(file), text.find("three").unwrap()).unwrap();
        let c = closed_of(&node, file, None).unwrap();
        assert_eq!(c, Closed::File { path: "/tmp/proj/src/main.rs".into(), line: 3 });
        assert_eq!(c.reopen(), Reopen::File { path: "/tmp/proj/src/main.rs".into(), line: 3 });
        // a directory
        let dir = node.new_window_as(&mut log, col, "/tmp/proj/", "src/\n", &apex_core::node::Spec { kind: WinKind::Dir, ..Default::default() }).unwrap();
        assert_eq!(closed_of(&node, dir, None).map(|c| c.reopen()), Some(Reopen::Dir { path: "/tmp/proj/".into() }));
        // a page: its address, and its name where the window showing it knows
        let web = node.open_web_window(&mut log, col, "https://example.com/docs").unwrap();
        let c = closed_of(&node, web, Some("Example Domain")).unwrap();
        assert_eq!(c, Closed::Web { url: "https://example.com/docs".into(), title: Some("Example Domain".into()) });
        assert_eq!((c.reopen(), c.title(), c.was("")), (Reopen::Web { url: "https://example.com/docs".into() }, "Example Domain".to_string(), "example.com".to_string()));
        // a terminal: where it was, its label, its last command -- which
        // is never run again: a new shell there
        let shell = term(&mut log, &mut node, col, "zsh", &["ls", "make test"], None);
        let c = closed_of(&node, shell, None).unwrap();
        assert_eq!(c, Closed::Term { dir: "/tmp/proj/".into(), label: Some("zsh".into()), last: Some("make test".into()), resume: None });
        assert_eq!((c.reopen(), c.hint()), (Reopen::Shell { dir: "/tmp/proj/".into() }, Some("new shell")));
        // one whose program said how it is brought back: resumed, where
        // the program said (else where the terminal was)
        let agent = term(&mut log, &mut node, col, "claude", &["claude"], Some(resumes(&["claude", "--resume", "0b1c"], Some("/tmp/proj/sub"))));
        let c = closed_of(&node, agent, None).unwrap();
        assert_eq!((c.reopen(), c.hint(), c.icon()), (Reopen::Resume { dir: "/tmp/proj/sub".into(), cmd: vec!["claude".into(), "--resume".into(), "0b1c".into()] }, Some("resumes"), crate::card::Kind::Agent));
        let c = Closed::Term { dir: "/tmp/proj/".into(), label: None, last: None, resume: Some(resumes(&["codex", "resume", "x"], None)) };
        assert_eq!(c.reopen(), Reopen::Resume { dir: "/tmp/proj/".into(), cmd: vec!["codex".into(), "resume".into(), "x".into()] });
        // win's transcript: Win there
        apex_server::perform(&mut node, &mut log, vec![apex_server::Proposal::NewWindow { col, name: "/tmp/proj/".into(), label: Some("airy".into()), scratch: true, diagnostic: false }]);
        let win = *node.state.windows.keys().max().unwrap();
        let (tool, _) = log.attach(AttachmentKind::Tool, "win-12");
        node.catch_up(&log).unwrap();
        node.set_owner(&mut log, win, Some(tool)).unwrap();
        assert!(Seen::of(&node, win, None).kept.is_none());
        assert_eq!(closed_of(&node, win, None).map(|c| c.reopen()), Some(Reopen::Win { dir: "/tmp/proj/".into() }));
    }

    #[test]
    fn a_window_whose_text_is_nowhere_else_is_remembered_with_it_for_a_day() {
        let dir = std::env::temp_dir().join(format!("apex-closed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (mut log, mut node, col) = session();
        // one of no name, called by how it starts; errors; a labelled
        // scratch window; a file changed and not put, with its line
        node.run_builtin(&mut log, ExecCtx::Column(col), "New").unwrap();
        let untitled = *node.state.windows.keys().max().unwrap();
        assert_eq!(Seen::of(&node, untitled, None), Seen { closed: None, kept: None }, "nothing in it, and no name");
        node.insert(&mut log, ViewId::Body(untitled), "\n  buy milk\nand eggs\n").unwrap();
        let errors = node.errors(&mut log, Some("/tmp/proj"), "make: error\n").unwrap();
        let notes = node.new_window_as(&mut log, col, "/tmp/proj/", "noted\n", &apex_core::node::Spec::scratch(Some("mine".into()))).unwrap();
        let file = node.new_window(&mut log, col, "/tmp/proj/a.rs", "one\ntwo\n").unwrap();
        node.set_origin(&mut log, ViewId::Body(file), 4).unwrap();
        let mut lines = String::new();
        for (w, title, what, hint, was) in [(untitled, "buy milk", What::Untitled, Some("untitled"), None), (errors, "Errors", What::Scratch, None, Some("/tmp/proj/")), (notes, "mine", What::Scratch, None, Some("/tmp/proj/")), (file, "a.rs", What::File, Some("unsaved"), Some("/tmp/proj/"))] {
            let c = Seen::of(&node, w, None).kept.unwrap_or_else(|| panic!("{title}")).keep(&dir, 1000).unwrap();
            assert_eq!((c.title().as_str(), c.hint()), (title, hint));
            if let Some(was) = was {
                assert_eq!(c.was(""), crate::sidebar::shown(was, ""), "{title}");
            }
            let Closed::Kept { what: is, ref id, .. } = c else { panic!("{c:?}") };
            assert_eq!(is, what);
            // what is kept is the window, text and all, and the user's alone
            let at = dir.join(format!("{id}.json"));
            let k: apex_core::dump::Kept = serde_json::from_slice(&std::fs::read(&at).unwrap()).unwrap();
            let b = node.state.buffer(node.state.window(w).unwrap().body_buffer().unwrap()).unwrap();
            assert_eq!(k.buffer.text, Some(b.text.to_string()));
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&at).unwrap().permissions().mode() & 0o777, 0o600);
            lines = noted(&lines, "here", &c, 1000);
            assert_eq!(read_closed(&lines, 1000)[0].1, c, "as it went into the store");
        }
        // closed, with the same seen twice: once
        let c = Seen::of(&node, notes, None).kept.unwrap().keep(&dir, 1001).unwrap();
        lines = noted(&lines, "here", &c, 1001);
        assert_eq!(read_closed(&lines, 1001).len(), 4);
        // a day on, the file is remembered, as it is on disk; the others
        // are not
        assert_eq!(read_closed(&lines, 1000 + KEPT_FOR - 1).len(), 4);
        assert_eq!(read_closed(&lines, 1001 + KEPT_FOR), vec![("here".to_string(), Closed::File { path: "/tmp/proj/a.rs".into(), line: 2 })]);
        // nor is their text there
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 4);
        sweep(&dir);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 4, "not yet");
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(KEPT_FOR + 1);
        for e in std::fs::read_dir(&dir).unwrap().flatten().skip(1) {
            std::fs::File::options().write(true).open(e.path()).unwrap().set_modified(old).unwrap();
        }
        sweep(&dir);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
        // an id is a name in the store, and no path out of it
        assert_eq!(Closed::parse("kept\t../../x\t1\tfile\tfile\t1\t/x\tx"), None);
    }

    #[test]
    fn a_files_unsaved_text_is_listed_though_the_file_is_open_again() {
        let (mut log, mut node, col) = session();
        node.new_window(&mut log, col, "/tmp/proj/a.rs", "one\n").unwrap();
        let kept = Closed::Kept { id: "ab".into(), at: 1, kind: WinKind::File, path: "/tmp/proj/a.rs".into(), title: "a.rs".into(), what: What::File, line: 1 };
        let rows = session_entries(&node, vec![Closed::File { path: "/tmp/proj/a.rs".into(), line: 1 }, kept.clone()], TabId(1), None);
        assert_eq!(rows.iter().filter_map(|e| e.closed.clone()).collect::<Vec<_>>(), vec![kept.clone()]);
        assert_eq!(rows.last().unwrap().goes(TabId(1)), Goes::Reopen(kept));
    }

    #[test]
    fn a_window_gone_is_noticed_once_and_one_gone_while_another_session_was_shown_too() {
        let (mut log, mut node, col) = session();
        let (here, other) = (SessionUrl::local("here"), SessionUrl::local("other"));
        let a = node.new_window(&mut log, col, "/x/a.rs", "").unwrap();
        let b = node.new_window_as(&mut log, col, "/x/+b", "only here\n", &apex_core::node::Spec::scratch(Some("b".into()))).unwrap();
        let mut c = Closings::default();
        let look = |c: &mut Closings, url: &SessionUrl, node: &Node| c.look(url, node, |_| None).map(|f| (f.gone.iter().map(|s| (s.closed.clone(), s.kept.as_ref().map(|k| k.title.clone()))).collect::<Vec<_>>(), f.came));
        // the first look: nothing is gone, nor is it news
        assert_eq!(look(&mut c, &here, &node), Some((vec![], vec![])));
        assert_eq!(look(&mut c, &here, &node), None, "nothing changed");
        node.delete_window(&mut log, a).unwrap();
        assert_eq!(look(&mut c, &here, &node), Some((vec![(Some(Closed::File { path: "/x/a.rs".into(), line: 1 }), None)], vec![])));
        assert_eq!(look(&mut c, &here, &node), None);
        // another session shown, with windows of its own: none is gone;
        // one closed here meanwhile is, once this is shown again
        let (mut log2, mut node2, col2) = session();
        node2.new_window(&mut log2, col2, "/y/c.rs", "").unwrap();
        assert_eq!(look(&mut c, &other, &node2), Some((vec![], vec![])));
        node.delete_window(&mut log, b).unwrap();
        node.new_window(&mut log, col, "/x/a.rs", "").unwrap();
        let came = Closed::File { path: "/x/a.rs".into(), line: 1 }.key();
        assert_eq!(look(&mut c, &here, &node), Some((vec![(None, Some("b".into()))], vec![came])));
        // the session attached to again, its windows not here yet: the
        // replica is another, and nothing was closed
        let mut log3 = Log::new();
        log3.attach(AttachmentKind::Ui, "x");
        let mut fresh = Node::new(log3.attach(AttachmentKind::Ui, "ui").0);
        fresh.catch_up(&log3).unwrap();
        assert_eq!(look(&mut c, &here, &fresh), Some((vec![], vec![])));
        // a twin of a window that shows its text still took nothing away
        let d = node2.new_window_as(&mut log2, col2, "/y/+d", "here twice\n", &apex_core::node::Spec::scratch(None)).unwrap();
        let twin = node2.zerox(&mut log2, d).unwrap();
        let kept = Seen::of(&node2, twin, None).kept.unwrap();
        node2.delete_window(&mut log2, twin).unwrap();
        assert!(node2.state.buffers.contains_key(&kept.buffer));
        node2.delete_window(&mut log2, d).unwrap();
        assert!(!node2.state.buffers.contains_key(&kept.buffer));
    }

    #[test]
    fn a_face_is_no_window_closed() {
        let (mut log, mut node, col) = session();
        // a face is no window, and one taken away is no window closed:
        // the window is remembered by its own body whatever it shows,
        // and closed (⌘W) it is that which is closed
        let base = term(&mut log, &mut node, col, "claude", &["claude"], Some(resumes(&["claude", "--resume", "0b1c"], None)));
        let by = node.attachment;
        let b = node.create_buffer_as(&mut log, "/tmp/proj/+claude", "", None, WinKind::File, true).unwrap();
        let resumed = Some(Reopen::Resume { dir: "/tmp/proj/".into(), cmd: vec!["claude".into(), "--resume".into(), "0b1c".into()] });
        let windows = node.state.windows.len();
        let face = node.face_text(&mut log, base, "conversation", b, by).unwrap();
        assert_eq!((face.window, node.state.windows.len()), (base, windows), "no window more");
        assert_eq!(closed_of(&node, base, None).map(|c| c.reopen()), resumed);
        node.take_face(&mut log, face).unwrap();
        assert_eq!(closed_of(&node, base, None).map(|c| c.reopen()), resumed);
        // a file put on as a face (apex editor) is a face all the same:
        // its window is the shell it is on
        let fb = node.create_buffer_as(&mut log, "/tmp/proj/COMMIT_EDITMSG", "", None, WinKind::File, false).unwrap();
        let shell = term(&mut log, &mut node, col, "zsh", &[], None);
        node.face_text(&mut log, shell, "editor", fb, by).unwrap();
        assert_eq!(closed_of(&node, shell, None).map(|c| c.reopen()), Some(Reopen::Shell { dir: "/tmp/proj/".into() }));
    }

    #[test]
    fn the_closed_are_kept_latest_first_each_once_fifty_of_them_and_gone_when_open_again() {
        let file = |p: &str, line: usize| Closed::File { path: p.into(), line };
        let mut text = String::new();
        for c in [file("/x/a.rs", 3), Closed::Dir { path: "/x/".into() }, Closed::Web { url: "https://example.com/".into(), title: Some("Example\tDomain".into()) }, file("/x/b.rs", 1)] {
            text = noted(&text, "here", &c, 0);
        }
        text = noted(&text, "there", &file("/y/c.rs", 9), 0);
        let of = |text: &str, key: &str| read_closed(text, 0).into_iter().filter(|(u, _)| u == key).map(|(_, c)| c).collect::<Vec<_>>();
        // latest first, and what a field holds comes back as it went
        assert_eq!(of(&text, "here"), vec![file("/x/b.rs", 1), Closed::Web { url: "https://example.com/".into(), title: Some("Example\tDomain".into()) }, Closed::Dir { path: "/x/".into() }, file("/x/a.rs", 3)]);
        // closed again: once, first, at the line it showed this time
        text = noted(&text, "here", &file("/x/a.rs", 40), 0);
        assert_eq!(of(&text, "here").iter().map(|c| c.name().to_string()).collect::<Vec<_>>(), ["/x/a.rs", "/x/b.rs", "https://example.com/", "/x/"]);
        assert_eq!(of(&text, "here")[0], file("/x/a.rs", 40));
        // a terminal by what would be opened: two shells in one place are
        // one; one that resumes is another, and each conversation its own
        let term = |resume: Option<apex_core::dump::DumpResume>, last: &str| Closed::Term { dir: "/x/".into(), label: Some("zsh".into()), last: Some(last.into()), resume };
        for c in [term(None, "ls"), term(Some(resumes(&["claude", "--resume", "a b"], Some("/x"))), "claude"), term(None, "make"), term(Some(resumes(&["claude", "--resume", "c"], None)), "claude")] {
            text = noted(&text, "here", &c, 0);
        }
        let terms: Vec<Closed> = of(&text, "here").into_iter().filter(|c| matches!(c, Closed::Term { .. })).collect();
        assert_eq!(terms, vec![term(Some(resumes(&["claude", "--resume", "c"], None)), "claude"), term(None, "make"), term(Some(resumes(&["claude", "--resume", "a b"], Some("/x"))), "claude")]);
        // the other session's are its own
        assert_eq!(of(&text, "there"), vec![file("/y/c.rs", 9)]);
        // open again: gone, whatever line it shows now; nothing else is
        let after = forgotten(&text, "here", &[file("/x/a.rs", 7).key(), Closed::Web { url: "https://example.com/".into(), title: None }.key()], 0).unwrap();
        assert_eq!(of(&after, "here").iter().filter(|c| !matches!(c, Closed::Term { .. })).map(|c| c.name().to_string()).collect::<Vec<_>>(), ["/x/b.rs", "/x/"]);
        assert_eq!(of(&after, "there"), vec![file("/y/c.rs", 9)]);
        assert_eq!(forgotten(&after, "here", &[file("/x/a.rs", 0).key()], 0), None, "nothing of it there: nothing written");
        // fifty kept, the oldest going
        let mut text = String::new();
        for i in 0..60 {
            text = noted(&text, "here", &file(&format!("/x/{i}.rs"), 1), 0);
        }
        let kept = of(&text, "here");
        assert_eq!((kept.len(), kept[0].name(), kept[49].name()), (KEEP, "/x/59.rs", "/x/10.rs"));
        // a store as it first was, a file's path a line: read as a file
        assert_eq!(of("here\t/x/old.rs\nhere\tjunk\n", "here"), vec![file("/x/old.rs", 0)]);
    }

    // ---- the menu ------------------------------------------------------------

    #[test]
    fn with_one_session_the_menu_has_its_open_windows_then_the_closed_a_few_of_each_and_where_it_leads() {
        let opened: Vec<Entry> = (1..=7).map(|i| open(&format!("/x/w{i}.rs"), i)).collect();
        // the latest used first, the rest as they stood
        let opened = by_recency(opened, &[WindowId(6), WindowId(2), WindowId(99)]);
        assert_eq!(opened.iter().map(|e| e.window.unwrap().0).collect::<Vec<_>>(), [6, 2, 1, 3, 4, 5, 7]);
        let closed = vec![gone(Closed::File { path: "/x/gone.rs".into(), line: 4 }), gone(Closed::Term { dir: "/x/".into(), label: Some("claude".into()), last: None, resume: Some(resumes(&["claude", "--resume", "a"], None)) })];
        let mut f = Finder::menu(opened.into_iter().chain(closed).collect(), Vec::new(), Vec::new(), Menu::default());
        // no other session, no Sessions; it leads on to every session's
        // windows and to the files, and to no list of what waits
        assert_eq!(rows(&f), ["# Open windows", "/x/w6.rs", "/x/w2.rs", "/x/w1.rs", "/x/w3.rs", "/x/w4.rs", "… Show all", "# Recently closed", "/x/gone.rs", "/x/", "› All sessions' windows", "› Files"]);
        // the cursor is never on a heading: it starts on the first window,
        // which is as far up as it goes, and the last row is the end
        assert_eq!(f.cursor(), 1);
        f.go(Move::Up);
        assert_eq!(f.cursor(), 1);
        f.go(Move::Last);
        assert_eq!(said(&f.picks()[f.cursor()]), "› Files");
        f.go(Move::Down);
        assert_eq!(said(&f.picks()[f.cursor()]), "› Files");
        f.go(Move::First);
        assert_eq!(f.cursor(), 1);
        for _ in 0..6 {
            f.go(Move::Down);
        }
        assert_eq!(said(&f.picks()[f.cursor()]), "/x/gone.rs", "past Show all and the heading after it");
        // Show all: the rest in place, the cursor on the first that came
        f.go(Move::Up);
        assert_eq!(said(&f.picks()[f.cursor()]), "… Show all");
        f.show_all(Part::Open);
        assert_eq!(said(&f.picks()[f.cursor()]), "/x/w5.rs");
        assert_eq!(rows(&f)[..9], ["# Open windows", "/x/w6.rs", "/x/w2.rs", "/x/w1.rs", "/x/w3.rs", "/x/w4.rs", "/x/w5.rs", "/x/w7.rs", "# Recently closed"]);
        // a part with nothing in it is left out
        let f = Finder::menu(vec![open("/x/a.rs", 1)], Vec::new(), Vec::new(), Menu::default());
        assert_eq!(rows(&f), ["# Open windows", "/x/a.rs", "› All sessions' windows", "› Files"]);
    }

    #[test]
    fn with_several_sessions_the_others_are_a_row_each_by_name_after_this_ones_windows_and_before_the_closed() {
        let entries = vec![open("/x/a.rs", 1), open("/x/b.rs", 2), gone(file("/x/gone.rs"))];
        let sessions = vec![tabbed("work", 2), tabbed("play", 3), known("old")];
        let mut f = Finder::menu(entries, sessions, Vec::new(), Menu::default());
        // a session is its name: nothing of its windows
        assert_eq!(rows(&f), ["# Open windows", "/x/a.rs", "/x/b.rs", "# Sessions", "@work", "@play", "@old", "# Recently closed", "/x/gone.rs", "› All sessions' windows", "› Files"]);
        // picked, it is that session to switch to; one not open, to open
        assert!(matches!(&f.picks()[4], Pick::Session(s) if s.to == Switch::Tab(TabId(2))));
        assert!(matches!(&f.picks()[6], Pick::Session(s) if s.to == Switch::Open(SessionUrl::local("old"))));
        // many: a few, and the rest behind Show all
        let many: Vec<SessionRow> = (1..=7).map(|i| tabbed(&format!("s{i}"), i + 1)).collect();
        f.sessions_now(many);
        assert_eq!(rows(&f)[3..11], ["# Sessions", "@s1", "@s2", "@s3", "@s4", "@s5", "… Show all", "# Recently closed"]);
        f.show_all(Part::Sessions);
        assert_eq!(rows(&f)[9..12], ["@s6", "@s7", "# Recently closed"]);
        // with no window open here the sessions are there still
        let f = Finder::menu(Vec::new(), vec![tabbed("work", 2)], Vec::new(), Menu::default());
        assert_eq!(rows(&f), ["# Sessions", "@work", "› All sessions' windows", "› Files"]);
        assert_eq!(f.cursor(), 1);
    }

    fn tab(id: u64, url: SessionUrl) -> crate::pool::Tab {
        crate::pool::Tab { id: TabId(id), url, state: crate::pool::State::Up }
    }

    #[test]
    fn the_sessions_listed_are_the_other_tabs_the_latest_settled_on_first_then_those_known_and_not_open() {
        use crate::shell::Host;
        let dev = Host { provider: "ssh".into(), arg: "dev".into() };
        let tabs = vec![tab(1, SessionUrl::local("main")), tab(2, SessionUrl::local("notes")), tab(3, dev.url("api")), tab(4, SessionUrl::local("play"))];
        let hosts = vec![(Host::local(), vec![SessionUrl::local("main"), SessionUrl::local("old")], false), (dev.clone(), vec![dev.url("api"), dev.url("web")], false)];
        let side = crate::sidebar::entries(&hosts, &tabs);
        let look = |id: TabId| (id == TabId(3)).then_some(Look::Working(None));
        // this session (tab 1) is not among them; api was settled on
        // last, then play; notes never, and keeps its place in the strip
        let rows = session_rows(&side, TabId(1), &[TabId(1), TabId(3), TabId(4)], look);
        assert_eq!(rows.iter().map(|r| (r.name.as_str(), r.host.as_deref())).collect::<Vec<_>>(), [("api", Some("dev")), ("play", None), ("notes", None), ("old", None), ("web", Some("dev"))]);
        assert_eq!(rows.iter().map(|r| r.to.clone()).collect::<Vec<_>>(), [Switch::Tab(TabId(3)), Switch::Tab(TabId(4)), Switch::Tab(TabId(2)), Switch::Open(SessionUrl::local("old")), Switch::Open(dev.url("web"))]);
        // how an attached one's work stands is its one mark
        assert_eq!(rows.iter().map(|r| r.look).collect::<Vec<_>>(), [Some(Look::Working(None)), None, None, None, None]);
    }

    #[test]
    fn typing_in_the_menu_finds_this_sessions_windows_the_sessions_names_and_the_closed_and_no_other_sessions_window() {
        let entries = vec![open("/x/main.rs", 1), open("/x/lib.rs", 2), gone(file("/x/old/main.rs")), gone(Closed::Term { dir: "/x/".into(), label: Some("claude: fix main".into()), last: None, resume: None }), gone(Closed::Web { url: "https://example.com/".into(), title: Some("Example".into()) })];
        // (work has a window /w/parser.rs open: the menu was never told)
        let sessions = vec![tabbed("work", 2), SessionRow { host: Some("dev".into()), ..tabbed("main", 3) }, known("mainline")];
        let mut f = Finder::menu(entries, sessions, Vec::new(), Menu::default());
        typed(&mut f, "main");
        // no headings and nowhere to lead: what matches, best first
        assert!(f.picks().iter().all(|p| matches!(p, Pick::Entry(_) | Pick::Session(_) | Pick::Typed(_))), "{:?}", f.picks());
        let mut found = rows(&f);
        assert_eq!(f.cursor(), 0);
        found.sort();
        assert_eq!(found, ["/x/", "/x/main.rs", "/x/old/main.rs", "@main", "@mainline"]);
        // at equal scores a window is before a session, and a session
        // before what was closed
        let mut same = Finder::menu(vec![gone(file("notes")), open("notes", 1)], vec![tabbed("notes", 2)], Vec::new(), Menu::default());
        typed(&mut same, "notes");
        assert!(matches!(same.picks(), [Pick::Entry(a), Pick::Session(_), Pick::Entry(b), Pick::Typed(_)] if a.window.is_some() && b.closed.is_some()), "{:?}", same.picks());
        // a session by its name, or its name and its host
        typed(&mut f, "work");
        assert_eq!(rows(&f), ["@work"]);
        typed(&mut f, "main dev");
        assert_eq!(rows(&f), ["@main"]);
        // a window of another session's is not found
        typed(&mut f, "parser");
        assert!(rows(&f).is_empty(), "{:?}", f.picks());
        // a terminal by its label, a page by its name
        typed(&mut f, "example");
        assert!(matches!(f.picks(), [Pick::Entry(e), Pick::Typed(_)] if matches!(e.closed, Some(Closed::Web { .. }))), "{:?}", f.picks());
        // nothing typed again: the parts
        typed(&mut f, "");
        assert!(matches!(f.picks()[0], Pick::Head(Part::Open)));
    }

    /// The outline of the window the keys were in is found, not listed:
    /// nothing typed, no sections; typed, those that match, by title or
    /// by the window's name and the title, after the windows.
    #[test]
    fn in_the_menu_sections_are_offered_only_when_something_is_typed_and_after_the_windows() {
        let sections = vec![section(2, 1, "fn parse", 0, "lib.rs"), section(2, 2, "fn print", 10, "lib.rs"), section(2, 1, "struct Tree", 20, "lib.rs")];
        let mut f = Finder::menu(vec![open("/x/lib.rs", 2), open("/x/parse.rs", 3), gone(file("/x/old/parse.rs"))], vec![tabbed("parsers", 2)], sections, Menu::default());
        assert!(!f.picks().iter().any(|p| matches!(p, Pick::Section(_))), "{:?}", f.picks());
        // the menu opens on its first window, not on a section
        assert_eq!(f.cursor(), 1);
        typed(&mut f, "parse");
        assert_eq!(rows(&f).last().map(String::as_str), Some("§fn parse"));
        assert_eq!(rows(&f).len(), 4);
        typed(&mut f, "fn p");
        assert_eq!(rows(&f), ["§fn parse", "§fn print"]);
        typed(&mut f, "lib tree");
        assert_eq!(rows(&f), ["§struct Tree"]);
        // picked, it is a section still (⌘C on a command's copies it)
        assert!(matches!(&f.picks()[f.cursor()], Pick::Section(s) if s.window == FaceRef::body(WindowId(2))));
    }

    /// The sessions changed under the menu: its rows of them anew, and
    /// what was typed, what was shown whole and where the cursor was
    /// stay.
    #[test]
    fn the_sessions_looked_at_again_the_menu_keeps_its_query_and_its_place() {
        let windows: Vec<Entry> = (1..=7).map(|i| open(&format!("/x/w{i}.rs"), i)).collect();
        let mut f = Finder::menu(windows, vec![tabbed("work", 2)], Vec::new(), Menu::default());
        f.show_all(Part::Open);
        for _ in 0..5 {
            f.go(Move::Down);
        }
        assert_eq!(said(&f.picks()[f.cursor()]), "/x/w6.rs");
        f.sessions_now(vec![SessionRow { look: Some(Look::Working(None)), ..tabbed("work", 2) }, tabbed("play", 3)]);
        assert_eq!(said(&f.picks()[f.cursor()]), "/x/w6.rs");
        assert_eq!(rows(&f)[7..11], ["/x/w7.rs", "# Sessions", "@work", "@play"], "the part shown whole is whole still");
        assert!(matches!(&f.picks()[9], Pick::Session(s) if s.look == Some(Look::Working(None))));
        // fewer than there were: the cursor on the last there is
        typed(&mut f, "p");
        assert_eq!(rows(&f), ["@play"]);
        f.sessions_now(Vec::new());
        assert_eq!((f.filter.trim().to_string(), f.cursor(), all(&f)), ("p".to_string(), 0, vec!["↩ p".to_string()]));
    }

    // ---- what was typed --------------------------------------------------------

    #[test]
    fn what_was_typed_is_always_the_last_row_to_be_opened_as_it_stands() {
        // across the tabs: after what matches, and alone when nothing does
        let mut f = Finder::new(vec![open("/x/main.rs", 1), open("/x/lib.rs", 2)], Vec::new(), None, None, None);
        assert!(!f.picks().iter().any(|p| matches!(p, Pick::Typed(_))), "nothing typed, nothing to open");
        typed(&mut f, "main");
        assert_eq!(all(&f), ["/x/main.rs", "↩ main"]);
        assert_eq!(f.cursor(), 0, "a match is what Return takes");
        f.go(Move::Last);
        assert!(matches!(f.chosen(), Some(Pick::Typed(t)) if t == "main"));
        // nothing matching: Return has it, which had nothing
        typed(&mut f, "  ~/notes/todo.md:12 ");
        assert_eq!(all(&f), ["↩ ~/notes/todo.md:12"]);
        assert!(matches!(f.chosen(), Some(Pick::Typed(t)) if t == "~/notes/todo.md:12"));
        assert_eq!(f.chosen().map(|p| p.does()), Some("open"));
        // no session is made from the finder across the tabs
        f.shown = Some(SessionUrl::local("here"));
        typed(&mut f, "scratch");
        assert_eq!(all(&f), ["↩ scratch"]);
        // in the menu: after the windows, the sessions, the closed and
        // the sections
        let sections = vec![section(1, 1, "fn main", 0, "main.rs")];
        let mut f = Finder::menu(vec![open("/x/main.rs", 1), gone(file("/x/old/main.rs"))], vec![tabbed("mainline", 2)], sections, Menu::default());
        typed(&mut f, "main");
        assert_eq!(all(&f).last().map(String::as_str), Some("↩ main"));
        assert_eq!(all(&f).len(), 5);
        typed(&mut f, "");
        assert!(matches!(f.picks().last(), Some(Pick::Lead(Lead::Files))));
    }

    #[test]
    fn in_the_menu_a_name_typed_that_no_session_has_is_a_session_to_make_as_the_picker_makes_one() {
        let dev = crate::shell::Host { provider: "ssh".into(), arg: "dev".into() };
        let sessions = vec![tabbed("work", 2), SessionRow { host: Some("dev".into()), ..tabbed("api", 3) }, known("old")];
        let mut f = Finder::menu(vec![open("/x/a.rs", 1)], sessions.clone(), Vec::new(), Menu::default());
        // the menu not told what session it is in offers none
        typed(&mut f, "scratch");
        assert_eq!(all(&f), ["↩ scratch"]);
        // told: after what was typed, on the host of the session shown
        f.shown = Some(SessionUrl::local("main"));
        typed(&mut f, "scratch");
        assert_eq!(all(&f), ["↩ scratch", "+ local:///scratch"]);
        assert!(matches!(f.picks().last(), Some(p @ Pick::Create(u)) if *u == SessionUrl::local("scratch") && p.does() == "create"));
        // a name a session has there, open or only known, or this one's
        // own, is that session's row and nothing to make
        for name in ["work", "old", "main"] {
            typed(&mut f, name);
            assert!(!f.picks().iter().any(|p| matches!(p, Pick::Create(_))), "{name}: {:?}", all(&f));
        }
        // one that is another host's alone can be made here
        typed(&mut f, "api");
        assert_eq!(all(&f), ["@api", "↩ api", "+ local:///api"]);
        // what the picker refuses as a name is not offered: it is still
        // there to open
        for no in ["Not A Label", "two words", "9lives", "x/y", "ends-"] {
            typed(&mut f, no);
            assert_eq!(all(&f).last().cloned(), Some(format!("↩ {no}")), "{no}");
        }
        // shown on another host, it is made there, and a name that host
        // has is not
        let mut f = Finder::menu(Vec::new(), sessions, Vec::new(), Menu::default());
        f.shown = Some(dev.url("main"));
        typed(&mut f, "work");
        assert!(matches!(f.picks().last(), Some(Pick::Create(u)) if *u == dev.url("work")), "{:?}", all(&f));
        typed(&mut f, "api");
        assert!(!f.picks().iter().any(|p| matches!(p, Pick::Create(_))));
    }
}
