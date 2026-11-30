//! ⌘P: go to anything. Every open window of the session (files,
//! directories, terminals, win, errors) and the windows closed lately
//! (the last fifty, each once, kept per session on this machine: `Closed`
//! -- a file, a directory, a page, a terminal, a transcript, and how each
//! is opened again, `Reopen`), ranked
//! the way Zed's file finder ranks: with nothing typed, what is open in
//! layout order, then the closed ones by recency; with a query, a fuzzy
//! score over the whole path that likes the file name best, matches at
//! word starts and after `/` next, runs of consecutive matches, and pays
//! for gaps and for the wrong case; open windows before closed files at
//! equal scores. A path that matches nothing can still be opened as
//! typed. A window's label (its own, or Errors and Preview, as its tag
//! has it) is beside its name in its row, a chip, and is matched too, on
//! its own as a name; windows under a lens are listed after it.
//!
//! Sections too: each open window's outline (`apex_server::outline`, as
//! its scrollbar shows it -- a file's symbols, a terminal's commands, a
//! page's headings or an agent's turns). With nothing typed, the window
//! the keys are in has its outline under it, and the list starts on the
//! entry it is showing, so ↑↩ goes to the section before and ↓↩ to the
//! one after; with a query, every window's entries are matched with the
//! windows (by their titles, or the window's name and the title). Picked,
//! the window is shown at the entry.
//!
//! The rows are ranked once a keystroke, not a frame, and only those in
//! view are made.
//!
//! ⌘⇧P is the same across every tab of the window: the windows open in
//! each session the tabs hold (this one's and the parked ones', from
//! each one's replica), and each one's files closed lately; each row
//! says which tab it is in, this one marked so, and a pick in another
//! tab switches there first.
//!
//! The sidebar's foot has the same finder as a menu (its chevron, ⌘⇧A),
//! a browser's tab search: a popover over the foot, its field at the top,
//! then this session's open windows, the latest used first, a handful
//! and the rest behind "Show all"; the windows closed lately, the same
//! way; and rows that lead on -- every session's windows (⌘⇧O), files
//! (⌘O), what waits (⌘⇧J). Typed in, it is the finder over the open and
//! the closed. ⌘⇧T opens the last one closed again.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{deferred, div, prelude::*, px, rgb, Context, MouseButton};

use apex_core::*;
use apex_server::providers::SessionUrl;

use crate::app::Acme;
use crate::shell::BLINK;

/// How many closed files a session remembers.
const KEEP: usize = 50;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// The window's path (a file's, `dir/`, a terminal's directory, a URL).
    pub name: String,
    /// Its label, shown for it where it has one (a terminal's, a tool's
    /// pane's).
    pub label: Option<String>,
    /// The window, when one is open on it.
    pub window: Option<WindowId>,
    pub kind: WinKind,
    /// The tab it is in, across the tabs (⌘⇧P): the tab and its label;
    /// none for this session in the plain finder.
    pub tab: Option<(crate::pool::TabId, String)>,
    /// A window closed lately, not open now: what is opened again.
    pub closed: Option<Closed>,
}

impl Entry {
    /// `query`'s score against the entry: the best of its path, its label
    /// alone (a name of its own: `rust-analyzer`, `$EDITOR for git`), and
    /// the two together (a query that is some of each).
    fn score(&self, query: &str) -> Option<f64> {
        let path = score(query, &self.name);
        let Some(l) = self.label.as_deref().filter(|l| !l.is_empty()) else { return path };
        [path, score(query, l), score(query, &format!("{} {l}", self.name))].into_iter().flatten().reduce(f64::max)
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
}

/// One of an open window's outline's entries: a section to go to.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub window: WindowId,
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

/// A choice: a window or a file, or a section of a window; and, in the
/// sidebar's menu, a part's heading (never chosen), the row that shows
/// the rest of a part, and a row that leads on to another list.
#[derive(Clone, Debug)]
pub enum Pick {
    Entry(Entry),
    Section(Rc<Section>),
    Head(Part),
    More(Part),
    Lead(Lead),
}

/// The sidebar's menu's parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Open,
    Closed,
}

impl Part {
    fn heading(self) -> &'static str {
        match self {
            Part::Open => "Open windows",
            Part::Closed => "Recently closed",
        }
    }
    fn more(self) -> &'static str {
        match self {
            Part::Open => "Show all",
            Part::Closed => "Show more",
        }
    }
}

/// Where the sidebar's menu leads on: the lists there already are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lead {
    /// Every session's windows (⌘⇧O).
    Sessions,
    /// Files, by name (⌘O).
    Files,
    /// What waits for the user (⌘⇧J), and how many do.
    Waiting(usize),
}

impl Lead {
    fn says(self) -> (&'static str, &'static str) {
        match self {
            Lead::Sessions => ("All sessions' windows", "⌘⇧O"),
            Lead::Files => ("Files", "⌘O"),
            Lead::Waiting(_) => ("Waiting", "⌘⇧J"),
        }
    }
}

/// The sidebar's menu, as the finder holds it: which of its parts show
/// all they have, and how many windows wait.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Menu {
    pub all_open: bool,
    pub all_closed: bool,
    pub waiting: usize,
}

/// The rows shown at once; in the sidebar's menu, which shows its parts
/// whole.
pub const ROWS: usize = 10;
const MENU_ROWS: usize = 18;
/// How many of a part the sidebar's menu shows before "Show all".
pub const FEW: usize = 5;

pub struct Finder {
    pub filter: crate::field::LineEdit,
    pub cursor: usize,
    /// The first row in view.
    pub top: usize,
    /// Open windows in layout order, then closed files by recency.
    entries: Vec<Entry>,
    /// The open windows' outlines' entries, a window's together, the
    /// windows in layout order.
    sections: Vec<Rc<Section>>,
    /// The window the keys were in, and the one of its sections it was
    /// showing (into `sections`).
    within: Option<WindowId>,
    current: Option<usize>,
    /// What the list shows, ranked for the query as it is.
    picked: Vec<Pick>,
    pub caret_since: std::time::Instant,
    /// Across every tab (⌘⇧P), not this session alone.
    pub all: bool,
    /// This window's session, whose windows come first at equal scores.
    here: Option<crate::pool::TabId>,
    /// The wheel's turn not yet a whole row.
    pub wheel: f32,
    /// The sidebar's menu, not the palette: its parts and where it leads.
    pub menu: Option<Menu>,
}

impl Finder {
    pub fn new(entries: Vec<Entry>, sections: Vec<Rc<Section>>, within: Option<WindowId>, current: Option<usize>, all: bool, here: Option<crate::pool::TabId>) -> Finder {
        let mut f = Finder { filter: crate::field::LineEdit::new(), cursor: 0, top: 0, entries, sections, within, current, picked: Vec::new(), caret_since: std::time::Instant::now(), all, here, wheel: 0., menu: None };
        f.changed();
        f
    }

    /// The sidebar's menu over `entries` -- the open windows as they are
    /// to be listed (the latest used first), then the closed.
    pub fn menu(entries: Vec<Entry>, menu: Menu, here: Option<crate::pool::TabId>) -> Finder {
        let mut f = Finder::new(entries, Vec::new(), None, None, false, here);
        f.menu = Some(menu);
        f.changed();
        f
    }

    /// The rows shown at once.
    pub fn rows(&self) -> usize {
        if self.menu.is_some() { MENU_ROWS } else { ROWS }
    }

    /// "Show all" of `part` taken: the rest of it in place, the cursor on
    /// the first of what came.
    pub fn show_all(&mut self, part: Part) {
        let Some(m) = self.menu.as_mut() else { return };
        match part {
            Part::Open => m.all_open = true,
            Part::Closed => m.all_closed = true,
        }
        let at = self.cursor;
        self.picked = self.rank();
        self.cursor = at.min(self.picked.len().saturating_sub(1));
        self.settle(1);
        let rows = self.rows();
        if self.cursor >= self.top + rows {
            self.top = self.cursor + 1 - rows;
        }
        self.clamp_top();
    }

    /// The cursor off a heading: on from it (`by` 1) or back, to a row
    /// that can be chosen.
    fn settle(&mut self, by: i32) {
        let n = self.picked.len() as i32;
        for _ in 0..n {
            if !matches!(self.picked.get(self.cursor), Some(Pick::Head(_))) {
                break;
            }
            self.cursor = (self.cursor as i32 + by).rem_euclid(n) as usize;
        }
    }

    pub fn caret_visible(&self) -> bool {
        (self.caret_since.elapsed().as_millis() / BLINK.as_millis()) % 2 == 0
    }

    /// What the list shows for the query, ranked (`changed`).
    pub fn picks(&self) -> &[Pick] {
        &self.picked
    }

    /// The query changed (or the finder opened): the list ranked anew,
    /// the cursor at its start -- with nothing typed, on the section the
    /// window the keys were in is showing, the rows before it in view.
    pub fn changed(&mut self) {
        self.picked = self.rank();
        self.cursor = 0;
        self.top = 0;
        if self.filter.trim().is_empty() {
            let at = self.current.and_then(|c| self.picked.iter().position(|p| matches!(p, Pick::Section(s) if Rc::ptr_eq(s, &self.sections[c]))));
            let at = at.or_else(|| self.picked.iter().position(|p| matches!(p, Pick::Entry(e) if e.window.is_some() && e.window == self.within)));
            if let Some(i) = at {
                self.cursor = i;
                self.top = i.saturating_sub(ROWS / 2);
            }
        }
        self.settle(1);
        self.clamp_top();
    }

    /// The sidebar's menu with nothing typed: its parts under their
    /// headings, a few of each and the row that shows the rest, then
    /// where it leads on. A part with nothing in it is left out.
    fn parts(&self, m: Menu) -> Vec<Pick> {
        let mut out = Vec::new();
        for (part, all) in [(Part::Open, m.all_open), (Part::Closed, m.all_closed)] {
            let of: Vec<&Entry> = self.entries.iter().filter(|e| e.window.is_some() == (part == Part::Open)).collect();
            if of.is_empty() {
                continue;
            }
            out.push(Pick::Head(part));
            let shown = if all { of.len() } else { of.len().min(FEW) };
            out.extend(of[..shown].iter().map(|e| Pick::Entry((*e).clone())));
            if shown < of.len() {
                out.push(Pick::More(part));
            }
        }
        out.extend([Lead::Sessions, Lead::Files, Lead::Waiting(m.waiting)].map(Pick::Lead));
        out
    }

    /// With nothing typed, the open windows, the one the keys were in
    /// with its sections under it: the files closed lately are there to
    /// be found by name, and other windows' sections by title, not to be
    /// scrolled through. With a query, the windows, files and sections
    /// it matches, best first.
    fn rank(&self) -> Vec<Pick> {
        let q = self.filter.trim();
        if let Some(m) = self.menu.filter(|_| q.is_empty()) {
            return self.parts(m);
        }
        if q.is_empty() {
            let mut out = Vec::new();
            for e in self.entries.iter().filter(|e| e.window.is_some()) {
                out.push(Pick::Entry(e.clone()));
                if e.window == self.within && e.tab.as_ref().is_none_or(|(id, _)| Some(*id) == self.here) {
                    out.extend(self.sections.iter().filter(|s| Some(s.window) == self.within).cloned().map(Pick::Section));
                }
            }
            return out;
        }
        let query = apex_core::fuzzy::Query::new(q);
        let mut scorer = apex_core::fuzzy::Scorer::default();
        // (score, a window's or file's, this tab's, open, order, pick)
        let mut scored: Vec<(f64, bool, bool, bool, usize, Pick)> = Vec::new();
        let here = |e: &Entry| e.tab.as_ref().map(|(id, _)| Some(*id) == self.here).unwrap_or(true);
        for (i, e) in self.entries.iter().enumerate() {
            if let Some(s) = e.score(q) {
                scored.push((s, true, here(e), e.window.is_some(), i, Pick::Entry(e.clone())));
            }
        }
        let mut both = String::new();
        for (i, s) in self.sections.iter().enumerate() {
            // the title, or the window's name and the title ("lib parse")
            let title = scorer.score(&query, &s.title);
            both.clear();
            both.push_str(&s.file);
            both.push(' ');
            both.push_str(&s.title);
            let with_file = scorer.score(&query, &both);
            if let Some(v) = [title, with_file].into_iter().flatten().reduce(f64::max) {
                scored.push((v, false, true, true, self.entries.len() + i, Pick::Section(s.clone())));
            }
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

    pub fn move_cursor(&mut self, by: i32) {
        let n = self.picked.len();
        if n == 0 {
            return;
        }
        self.cursor = (self.cursor as i32 + by).rem_euclid(n as i32) as usize;
        self.settle(by.signum());
        // the cursor kept in view (the first row's heading with it)
        let rows = self.rows();
        if self.cursor < self.top {
            self.top = if self.cursor == 1 && matches!(self.picked.first(), Some(Pick::Head(_))) { 0 } else { self.cursor };
        } else if self.cursor >= self.top + rows {
            self.top = self.cursor + 1 - rows;
        }
    }

    /// The rows in view moved by `by` (the wheel), the cursor where it is.
    pub fn scroll(&mut self, by: i32) {
        self.top = (self.top as i64 + by as i64).max(0) as usize;
        self.clamp_top();
    }

    fn clamp_top(&mut self) {
        self.top = self.top.min(self.picked.len().saturating_sub(self.rows()));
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
/// needed to open it again. Never a scratch window, an errors window or a
/// lens: nothing is lost with those (a lens closing is its window shown
/// plain again).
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
            Closed::File { path, .. } | Closed::Dir { path } => path,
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
            _ => None,
        }
    }

    pub fn kind(&self) -> WinKind {
        match self {
            Closed::File { .. } | Closed::Win { .. } => WinKind::File,
            Closed::Dir { .. } => WinKind::Dir,
            Closed::Web { .. } => WinKind::Page,
            Closed::Term { .. } => WinKind::Term,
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
        }
    }

    /// What a terminal's row says opening it does, since it is not what
    /// was closed: "resumes", or "new shell".
    pub fn hint(&self) -> Option<&'static str> {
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
        }
    }

    /// Where it was, as its row says it at the right: a file's folder
    /// and a terminal's directory (from the session's directory `cwd`
    /// when inside it, `sidebar::shown`), a page's site.
    pub fn was(&self, cwd: &str) -> String {
        match self {
            Closed::File { path, .. } | Closed::Dir { path } => {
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
            _ => return None,
        })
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
/// showing it knows); none for what is not remembered -- a lens, a
/// scratch or an errors window, a tool's page, a file with no name.
pub fn closed_of(node: &Node, w: WindowId, title: Option<&str>) -> Option<Closed> {
    let win = node.state.window(w).ok()?;
    if node.state.layout.base_of(w).is_some() {
        return None;
    }
    let path = node.window_path(w);
    match win.body {
        Body::Term(t) => {
            let term = node.state.terms.get(&t);
            let last = term.and_then(|t| t.marks.iter().rev().find_map(|m| m.cmd.clone())).map(|c| crate::card::one_line(&c, crate::card::LINE)).filter(|c| !c.is_empty());
            Some(Closed::Term { dir: path, label: win.label.clone().filter(|l| !l.is_empty()), last, resume: term.and_then(|t| t.resume.clone()) })
        }
        Body::Page(Source::Url) => Some(Closed::Web { url: path, title: title.map(str::to_string).or_else(|| win.label.clone()).filter(|t| !t.trim().is_empty()) }).filter(|_| apex_core::is_url(&win.path)),
        Body::Page(Source::Buffer(_)) => None,
        Body::Text(b) => {
            let buf = node.state.buffer(b).ok()?;
            match buf.kind {
                // win's transcript: a scratch text named for a directory,
                // with its shell's commands for an outline
                WinKind::File if buf.scratch && path.ends_with('/') && (buf.outline.is_some() || win.label.is_some()) => Some(Closed::Win { dir: path }),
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

fn closed_file() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
    PathBuf::from(home).join("Library/Application Support/apex/recent-files")
}

/// The store read: each session's key and what was closed in it, as the
/// lines stand.
fn read_closed(text: &str) -> Vec<(String, Closed)> {
    text.lines().filter_map(|l| l.split_once('\t')).filter_map(|(u, rest)| Some((u.to_string(), Closed::parse(rest)?))).collect()
}

/// `c` closed in the session `key`, in a store that reads `text`: the
/// store as it reads then -- `c` first of that session's, once (what
/// would open the same thing gone from behind it), `KEEP` of them kept,
/// the other sessions' as they were.
fn noted(text: &str, key: &str, c: &Closed) -> String {
    let all = read_closed(text);
    let mut ours: Vec<&Closed> = all.iter().filter(|(u, x)| u == key && x.key() != c.key()).map(|(_, x)| x).collect();
    ours.insert(0, c);
    ours.truncate(KEEP);
    let others = all.iter().filter(|(u, _)| u != key);
    ours.iter().map(|x| format!("{key}\t{}\n", x.line())).chain(others.map(|(u, x)| format!("{u}\t{}\n", x.line()))).collect()
}

/// What `open` -- what is open again, by `Closed::key` -- takes out of
/// session `key`'s closed in a store that reads `text`: the store as it
/// reads then, or none when nothing of it was there.
fn forgotten(text: &str, key: &str, open: &[Reopen]) -> Option<String> {
    let all = read_closed(text);
    let gone = |(u, x): &(String, Closed)| u == key && open.contains(&x.key());
    all.iter().any(gone).then(|| all.iter().filter(|e| !gone(e)).map(|(u, x)| format!("{u}\t{}\n", x.line())).collect())
}

/// The windows closed lately in `url`'s session, latest first.
pub fn recently_closed(url: &SessionUrl) -> Vec<Closed> {
    let key = url.to_string();
    let text = std::fs::read_to_string(closed_file()).unwrap_or_default();
    read_closed(&text).into_iter().filter(|(u, _)| *u == key).map(|(_, c)| c).collect()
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
    write_closed(noted(&text, &url.to_string(), c));
}

/// What is open again (`open`, by `Closed::key`) is no longer closed.
pub fn forget_closed(url: &SessionUrl, open: &[Reopen]) {
    let text = std::fs::read_to_string(closed_file()).unwrap_or_default();
    if let Some(text) = forgotten(&text, &url.to_string(), open) {
        write_closed(text);
    }
}

// ---- the app side -------------------------------------------------------------

/// A session's entries: its open windows in layout order, then what was
/// closed in it lately (`closed`, the latest first) and is not open now;
/// each said to be in `tab` when given (the label it goes by in the
/// strip).
fn session_entries(node: &Node, closed: Vec<Closed>, id: crate::pool::TabId, label: Option<String>) -> Vec<Entry> {
    let tab = label.map(|l| (id, l));
    let mut out = Vec::new();
    let l = &node.state.layout;
    // stashed ones as well, where they stood (those whose column is gone
    // after): going to one brings it back
    let order = (0..l.cols.len()).flat_map(|ci| apex_core::tiling::stash_order(l, ci)).map(|(w, _)| w);
    let orphans = l.stash.iter().filter(|s| l.column(s.col).is_none()).map(|s| s.slot.window);
    // each with the windows under it after it (`Lens`): going to one
    // shows their place
    for w in order.chain(orphans).flat_map(|w| l.chain(w)) {
        let (name, kind) = (node.window_path(w), node.window_kind(w));
        // the label its tag shows: its own, or what its kind says
        let label = node.window_label(w).or_else(|| match kind {
            WinKind::Errors => Some("Errors".into()),
            WinKind::Page if node.is_buffer_page(w) => Some("Preview".into()),
            _ => None,
        });
        if name.is_empty() && label.is_none() {
            continue;
        }
        out.push(Entry { name, label, window: Some(w), kind, tab: tab.clone(), closed: None });
    }
    let open = out.len();
    for c in closed {
        // (a file, a directory or a page open now is not closed, whatever
        // the store says; a terminal is never the one that was closed)
        let again = !matches!(c, Closed::Term { .. } | Closed::Win { .. }) && out[..open].iter().any(|e| e.name == c.name() && e.kind == c.kind());
        if !again {
            out.push(Entry { name: c.name().to_string(), label: c.label(), window: None, kind: c.kind(), tab: tab.clone(), closed: Some(c) });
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

impl Acme {
    /// The entries as things stand: open windows in layout order, then
    /// the closed files not open now; across every tab, each tab's in the
    /// tabs' order, all of them said to be in it.
    fn finder_entries(&self, all: bool, cx: &Context<Self>) -> Vec<Entry> {
        if !all {
            return session_entries(&self.node, recently_closed(&self.url), self.tab, None);
        }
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

    pub fn open_finder(&mut self, all: bool, cx: &mut Context<Self>) {
        self.selector = None;
        let entries = self.finder_entries(all, cx);
        // this session's open windows' sections, in the windows' order,
        // and which the window the keys are in is showing
        let within = self.key_window().or(self.win_under_pointer);
        let mut sections = Vec::new();
        let mut current = None;
        let tab = self.tab;
        for e in entries.iter().filter(|e| e.tab.as_ref().is_none_or(|(id, _)| *id == tab)) {
            let Some(w) = e.window else { continue };
            // one under a lens is not where its sections would show
            if self.node.state.layout.lens_of(w).is_some() {
                continue;
            }
            let (name, _) = e.split();
            let file = e.label.clone().filter(|l| !l.is_empty() && name.is_empty()).unwrap_or(name);
            let Some((heads, now_at)) = self.sections_of(w) else { continue };
            if Some(w) == within {
                current = now_at.map(|i| sections.len() + i);
            }
            sections.extend(heads.into_iter().enumerate().map(|(entry, (level, title, detail, failed, at))| Rc::new(Section { window: w, level, title, detail, failed, at, file: file.clone(), entry })));
        }
        self.finder = Some(Finder::new(entries, sections, within, current, all, Some(self.tab)));
        self.finder_blink(cx);
    }

    /// The sidebar's menu (its foot's chevron, ⌘⇧A): this session's open
    /// windows, the latest used first, and those closed lately; or away
    /// with it, when it is up.
    pub fn open_windows_menu(&mut self, cx: &mut Context<Self>) {
        if self.finder.as_ref().is_some_and(|f| f.menu.is_some()) {
            return self.close_finder(cx);
        }
        self.selector = None;
        let entries = session_entries(&self.node, recently_closed(&self.url), self.tab, None);
        let (open, closed): (Vec<Entry>, Vec<Entry>) = entries.into_iter().partition(|e| e.window.is_some());
        // (a window under a lens is its lens's row)
        let open: Vec<Entry> = open.into_iter().filter(|e| e.window.is_some_and(|w| self.node.state.layout.lens_of(w).is_none())).collect();
        let entries = by_recency(open, &self.win_recent).into_iter().chain(closed).collect();
        let menu = Menu { waiting: self.waits_rows(cx).len(), ..Default::default() };
        self.finder = Some(Finder::menu(entries, menu, Some(self.tab)));
        self.finder_blink(cx);
    }

    /// The finder's caret blinking while it is open.
    fn finder_blink(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(BLINK).await;
            let open = cx
                .update(|cx| {
                    this.update(cx, |acme, cx| {
                        let open = acme.finder.is_some();
                        if open {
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
                let pick = f.picks().get(f.cursor).cloned();
                if let Some(p) = pick {
                    self.pick(p, window, cx);
                }
            }
            "up" => {
                f.move_cursor(-1);
                cx.notify();
            }
            "down" => {
                f.move_cursor(1);
                cx.notify();
            }
            "pageup" => {
                f.move_cursor(-(f.rows() as i32));
                cx.notify();
            }
            "pagedown" => {
                f.move_cursor(f.rows() as i32);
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

    /// Go there: an open window is shown and the pointer warped to it (as
    /// acme warps to what it opens); a closed file is opened in the first
    /// column, which warps to the new window. In another tab: that tab
    /// first, and there once it is shown.
    pub fn pick(&mut self, p: Pick, window: &mut gpui::Window, cx: &mut Context<Self>) {
        // the menu's own rows: the rest of a part shown in place, a
        // heading nothing, and where it leads the list that is there
        match p {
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
                    Lead::Sessions => self.open_finder(true, cx),
                    Lead::Files => self.open_quick(cx),
                    Lead::Waiting(_) => self.open_waits(cx),
                };
            }
            _ => {}
        }
        self.finder = None;
        let Entry { name, tab, window: open, closed, .. } = match p {
            Pick::Entry(e) => e,
            Pick::Section(s) => return self.go_to_section(&s, cx),
            Pick::Head(_) | Pick::More(_) | Pick::Lead(_) => return,
        };
        // one closed in this session: opened again as its kind is
        if let Some(c) = closed.filter(|_| open.is_none() && tab.as_ref().is_none_or(|(id, _)| *id == self.tab)) {
            return self.reopen(&c, cx);
        }
        // an open window by its id: its path may be another's too (a
        // file's and its preview's)
        let name = open.map(|w| w.0.to_string()).unwrap_or(name);
        let loc = Loc { session: None, name, pos: Pos::Keep };
        self.go_in_tab(tab.map(|(id, _)| id), loc, window, cx);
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

    /// Window `w`'s outline, as the finder lists it -- (level, title,
    /// detail, failed, where) an entry -- and which entry it is showing.
    /// A page shown has its outline from the page itself (and so which
    /// entry it is at); one not shown, parsed from its HTML, once a
    /// version (`page_outlines`); anything else as `apex_server::outline`
    /// says.
    #[allow(clippy::type_complexity)]
    fn sections_of(&mut self, w: WindowId) -> Option<(Vec<(u8, String, Option<String>, bool, apex_server::outline::At)>, Option<usize>)> {
        use apex_server::outline::At;
        if let Some((toc, current)) = self.webs.toc(w) {
            let heads = toc.heads.iter().enumerate().map(|(i, h)| (h.level, h.title.clone(), h.detail.clone(), h.failed, At::Page(i as u32))).collect();
            return Some((heads, current));
        }
        let win = self.node.state.window(w).ok()?;
        if let Body::Page(src) = win.body {
            let Source::Buffer(b) = src else { return None };
            let buf = self.node.state.buffer(b).ok()?;
            let parsed = match self.page_outlines.get(&b) {
                Some((v, o)) if *v == buf.version => o.clone(),
                _ => {
                    let o = Rc::new(apex_server::outline::page(&buf.text.to_string()));
                    self.page_outlines.insert(b, (buf.version, o.clone()));
                    o
                }
            };
            let heads: Vec<_> = parsed.iter().enumerate().map(|(i, (l, t))| (*l, t.clone(), None, false, At::Page(i as u32))).collect();
            return (!heads.is_empty()).then_some((heads, None));
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        let entries = apex_server::outline::of(&self.node, w, now)?;
        let current = apex_server::outline::current(&self.node, w, &entries);
        Some((entries.into_iter().map(|e| (e.level, e.title, e.detail, e.failed, e.at)).collect(), current))
    }

    /// A section picked: its window shown (a jump, as any pick is), and
    /// shown at the section -- a text with its line at the top and dot
    /// there, a terminal scrolled to the command, a page to the entry.
    fn go_to_section(&mut self, s: &Section, cx: &mut Context<Self>) {
        use apex_server::outline::At;
        let loc = Loc { session: None, name: s.window.0.to_string(), pos: Pos::Keep };
        let _ = apex_server::proposal::apply(&mut self.node, &mut self.log, apex_server::Proposal::Goto { loc });
        match (self.node.state.window(s.window).map(|x| x.body), s.at) {
            (Ok(Body::Text(_)), At::Text(a)) => {
                let v = ViewId::Body(s.window);
                if let Some(t) = self.text_of(v) {
                    let a = a.min(t.len());
                    let start = t.line_start(t.line_of(a));
                    let _ = self.node.set_origin(&mut self.log, v, start);
                    let _ = self.node.select(&mut self.log, v, a, a);
                }
            }
            (Ok(Body::Term(t)), At::Term(line)) => {
                let top = self.node.state.terms.get(&t).map(|x| x.top).unwrap_or(0);
                self.term_scroll(t, line as isize - top as isize);
            }
            (Ok(Body::Page(_)), At::Page(i)) => {
                let _ = apex_server::proposal::apply(&mut self.node, &mut self.log, apex_server::Proposal::PageScroll { window: s.window, scroll: Some(Scroll::Outline(i)) });
            }
            _ => {}
        }
        self.sync();
        self.after();
        cx.notify();
    }

    /// Windows that went since the last look: each goes on the list, as
    /// it was when last seen (`closed_of`) -- and what has come that the
    /// list holds as closed comes off it. Only within one session: when
    /// the window has switched to another, the windows of the one left
    /// are not gone, and not this one's. Looked at only when the session
    /// has changed: this runs every frame.
    pub fn track_closed(&mut self) {
        // the window with the keys is the one used latest (the menu's order)
        if let Some(w) = self.key_window().map(|w| self.node.state.layout.top_of(w)) {
            if self.win_recent.first() != Some(&w) {
                self.win_recent.retain(|x| *x != w);
                self.win_recent.insert(0, w);
                self.win_recent.truncate(64);
            }
        }
        let applied = &self.node.state.applied;
        let stamp = applied.values().sum::<u64>() + applied.len() as u64;
        // (a replica made anew -- the session attached to again -- is no
        // window closed either, though it starts with none)
        let switched = self.last_windows_of.as_ref() != Some(&self.url) || self.last_attachment != Some(self.node.attachment);
        if !switched && stamp == self.last_stamp {
            // (a page's name is this window's to know, and comes when it does)
            for (w, c) in self.last_windows.iter_mut() {
                if let (Closed::Web { title, .. }, Some(t)) = (c, self.webs.title(*w)) {
                    if title.as_deref() != Some(t) {
                        *title = Some(t.to_string());
                    }
                }
            }
            return;
        }
        self.last_stamp = stamp;
        let now: BTreeMap<WindowId, Closed> = self.node.state.windows.keys().filter_map(|w| Some((*w, closed_of(&self.node, *w, self.webs.title(*w))?))).collect();
        if switched {
            self.last_windows = now;
            self.last_windows_of = Some(self.url.clone());
            self.last_attachment = Some(self.node.attachment);
            self.win_recent.clear();
            return;
        }
        for (w, c) in &self.last_windows {
            if !now.contains_key(w) && self.node.state.windows.get(w).is_none() {
                note_closed(&self.url, c);
            }
        }
        // open again: a file, a directory, a page, a program resumed (a
        // shell in a directory is not the shell that was closed there)
        let before: Vec<Reopen> = self.last_windows.values().map(Closed::key).collect();
        let came: Vec<Reopen> = now.values().map(Closed::key).filter(|k| !matches!(k, Reopen::Shell { .. } | Reopen::Win { .. }) && !before.contains(k)).collect();
        if !came.is_empty() {
            forget_closed(&self.url, &came);
        }
        self.last_windows = now;
    }

    /// `c`, closed lately, opened again (`Closed::reopen`), in the column
    /// worked in last: a file at the line it showed, a directory, a page
    /// at its address -- each a place gone to, as a closed file always
    /// was; a terminal a new one where it was, its program resumed when
    /// it said how (the daemon starts it as it does a restored
    /// terminal's, `Server::term_again`); a transcript Win there. It is
    /// closed no longer.
    pub fn reopen(&mut self, c: &Closed, cx: &mut Context<Self>) {
        forget_closed(&self.url, &[c.key()]);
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

    /// The finder, when open: Zed's file finder in acme's colours.
    pub fn finder_panel(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let f = self.finder.as_ref()?;
        let picks = f.picks();
        let t = crate::theme::theme();
        let menu = f.menu.is_some();
        let hint = match (menu, f.all) {
            (true, _) => "Search windows, open and closed…",
            (false, true) => "Go to a window or section in any tab, or a file closed lately…",
            (false, false) => "Go to a window, a section, or one closed lately…",
        };
        let field = crate::shell::palette_field(crate::field::field_view(&f.filter, f.caret_visible(), hint, true));
        // the menu is a popover: its field and its rows a popover's size
        let field = if menu { field.h(px(38.)).px(px(12.)).text_size(px(crate::shell::POPOVER_TEXT)) } else { field };
        let row = |picked: bool| {
            if menu {
                crate::shell::popover_row(div(), picked, crate::shell::Act::Look).gap(px(8.))
            } else {
                crate::shell::palette_row(picked, crate::shell::Act::Look)
            }
        };
        let cwd = self.node.state.meta.cwd.clone();
        let typed = !f.filter.trim().is_empty();
        // the rows in view alone, however many there are; the wheel moves
        // them, the keys the cursor
        let mut list = div()
            .id("finder-list")
            .flex()
            .flex_col()
            .px(px(6.))
            .pb(px(6.))
            .on_scroll_wheel(cx.listener(|this, e: &gpui::ScrollWheelEvent, _, cx| {
                let dy = match e.delta {
                    gpui::ScrollDelta::Lines(p) => -f32::from(p.y),
                    gpui::ScrollDelta::Pixels(p) => -f32::from(p.y) / 34.,
                };
                if let Some(f) = this.finder.as_mut() {
                    f.wheel += dy;
                    let rows = f.wheel.trunc() as i32;
                    if rows != 0 {
                        f.wheel -= rows as f32;
                        f.scroll(rows);
                        cx.notify();
                    }
                }
                cx.stop_propagation();
            }));
        for (i, pick) in picks.iter().enumerate().skip(f.top).take(f.rows()) {
            let picked = i == f.cursor;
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
                    list = list.child(row(picked).id(("goto", i)).child(div().flex_none().w(px(14.))).child(div().text_color(dim).child(part.more())).on_mouse_down(MouseButton::Left, go(pick.clone())));
                    continue;
                }
                Pick::Lead(to) => {
                    let (says, key) = to.says();
                    if !matches!(i.checked_sub(1).and_then(|k| picks.get(k)), Some(Pick::Lead(_))) && i > 0 {
                        list = list.child(crate::shell::divider());
                    }
                    let count = match to {
                        Lead::Waiting(n) if *n > 0 => Some(n.to_string()),
                        _ => None,
                    };
                    list = list.child(
                        row(picked)
                            .id(("goto", i))
                            .child(div().flex_none().w(px(14.)).flex().justify_center().text_color(dim).child("›"))
                            .child(div().flex_none().child(says))
                            .children(count.map(|n| div().flex_none().px(px(5.)).rounded(px(4.)).text_size(px(11.5)).bg(rgb(crate::theme::step(t.panel_bg, 1))).text_color(rgb(t.panel_text)).child(n)))
                            .child(div().flex_1())
                            .child(div().flex_none().text_size(px(11.5)).text_color(dim).child(key))
                            .on_mouse_down(MouseButton::Left, go(pick.clone())),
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
                        .child(div().flex_none().w(px(16.)).flex().justify_center().text_size(px(12.)).text_color(dim).child("›"))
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
            // in the menu: its kind's icon, its name, and for one closed
            // where it was at the right, and what opening it does when
            // that is not what was closed
            if menu {
                let (icon, name, was, says) = match (&e.closed, e.window) {
                    (Some(c), None) => (c.icon(), c.title(), c.was(&cwd), c.hint()),
                    (_, Some(w)) => (crate::card::kind(&self.node, w), crate::sidebar::title(&self.node, w, self.webs.title(w), 44), String::new(), None),
                    (None, None) => (crate::card::Kind::Text, e.split().0, e.split().1, None),
                };
                let ink = if picked { t.sweep(false).1 } else { t.panel_dim };
                list = list.child(
                    row(picked)
                        .id(("goto", i))
                        .child(crate::sidebar::icon_element(crate::text_element::icon_index(icon.icon()), 14., ink))
                        .child(div().flex_1().min_w_0().truncate().child(name))
                        .children(says.map(|h| div().flex_none().text_size(px(11.5)).italic().text_color(dim).child(h)))
                        .when(!was.is_empty(), |d| d.child(div().flex_none().max_w(px(150.)).truncate().text_size(px(11.5)).text_color(dim).child(was)))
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
                .child(div().flex_1().min_w_0().whitespace_nowrap().overflow_hidden().text_ellipsis().text_size(px(12.)).text_color(dim).child(dir))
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
                        .child(if here { format!("{} {label}", crate::shell::HERE) } else { label });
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
        if menu {
            // over the sidebar's foot, where its chevron is (the window's
            // corner, the sidebar hidden); a press off it puts it away
            let foot = if self.sidebar_shown() { crate::sidebar::INSET + crate::sidebar::FOOT_H + 6. } else { 12. };
            let panel = crate::shell::popover()
                .id("windows-menu")
                .absolute()
                .left(px(crate::sidebar::INSET + 6.))
                .bottom(px(foot))
                .w(px(360.))
                .max_w(gpui::relative(0.92))
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(self.overlay_mark())
                .child(field)
                .child(list.px(px(crate::shell::POPOVER_PAD)).pb(px(crate::shell::POPOVER_PAD)))
                .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.stop_propagation()));
            let off = cx.listener(|this: &mut Acme, _: &gpui::MouseDownEvent, _, cx| {
                this.close_finder(cx);
                cx.stop_propagation();
            });
            let place = div().id("windows-menu-off").absolute().top(px(0.)).left(px(0.)).size_full().on_mouse_down(MouseButton::Left, off).child(panel);
            return Some(deferred(crate::shell::fade_in("windows-menu", place)).with_priority(2));
        }
        let panel = crate::shell::palette_panel()
            .child(self.overlay_mark())
            .child(field)
            .child(list)
            .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.stop_propagation()));
        // Manifold's palette, as the picker is
        Some(deferred(crate::shell::palette_place(panel)).with_priority(2))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_core::{AttachmentKind, Cell, ColumnId, Log, PromptMark, Rect, Shard, TermId};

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
        let mut f = Finder::new(vec![
                Entry { name: "/x/closed.rs".into(), label: None, window: None, kind: WinKind::File, tab: None, closed: None },
                Entry { name: "/x/open.rs".into(), label: None, window: Some(WindowId(1)), kind: WinKind::File, tab: None, closed: None },
            ], Vec::new(), None, None, false, None);
        f.filter = "rs".into();
        f.changed();
        let picks = f.picks();
        assert!(matches!(&picks[0], Pick::Entry(e) if e.name == "/x/open.rs"), "{picks:?}");
        assert_eq!(picks.len(), 2);
    }

    #[test]
    fn a_window_is_found_by_its_label_and_shows_its_name_and_folder() {
        let e = |name: &str, label: Option<&str>, w: u64| Entry { name: name.into(), label: label.map(String::from), window: Some(WindowId(w)), kind: WinKind::File, tab: None, closed: None };
        let mut f = Finder::new(vec![e("/src/apex/notes.md", None, 1), e("/src/apex/", Some("rust-analyzer"), 2), e("/src/apex/a/x.rs", None, 3)], Vec::new(), None, None, false, None);
        f.filter = "analyzer".into();
        f.changed();
        let picks = f.picks();
        assert_eq!(picks.len(), 1, "{picks:?}");
        assert!(matches!(&picks[0], Pick::Entry(e) if e.window == Some(WindowId(2))));
        // a folder's last part with its slash, and the folder it is in
        assert_eq!(e("/src/apex/", None, 1).split(), ("apex/".to_string(), "/src/".to_string()));
        assert_eq!(e("/src/apex/notes.md", None, 1).split(), ("notes.md".to_string(), "/src/apex/".to_string()));
        assert_eq!(e("/", None, 1).split(), ("/".to_string(), String::new()));
    }

    /// A row, said: a window's or a file's name, a section's title, and
    /// the menu's own rows by what they read.
    fn said(p: &Pick) -> String {
        match p {
            Pick::Entry(e) => e.name.clone(),
            Pick::Section(s) => format!("§{}", s.title),
            Pick::Head(part) => format!("# {}", part.heading()),
            Pick::More(part) => format!("… {}", part.more()),
            Pick::Lead(to) => format!("› {}", to.says().0),
        }
    }

    fn section(w: u64, level: u8, title: &str, at: usize, file: &str) -> Rc<Section> {
        Rc::new(Section { window: WindowId(w), level, title: title.into(), detail: None, failed: false, at: apex_server::outline::At::Text(at), file: file.into(), entry: 0 })
    }

    /// Nothing typed: the windows, the one the keys are in with its
    /// sections under it, the cursor on the section it is showing -- so
    /// ↑↩ is the section before.
    #[test]
    fn it_starts_at_the_section_the_window_is_showing() {
        let e = |name: &str, w: u64| Entry { name: name.into(), label: None, window: Some(WindowId(w)), kind: WinKind::File, tab: None, closed: None };
        let sections = vec![section(1, 1, "intro", 0, "a.md"), section(2, 1, "fn one", 0, "b.rs"), section(2, 1, "fn two", 10, "b.rs"), section(2, 2, "fn three", 20, "b.rs")];
        let mut f = Finder::new(vec![e("/x/a.md", 1), e("/x/b.rs", 2), e("/x/c.rs", 3)], sections, Some(WindowId(2)), Some(2), false, None);
        let names: Vec<String> = f.picks().iter().map(said).collect();
        // a.md's sections are not listed: it is not the window the keys are in
        assert_eq!(names, vec!["/x/a.md", "/x/b.rs", "§fn one", "§fn two", "§fn three", "/x/c.rs"]);
        assert!(matches!(&f.picks()[f.cursor], Pick::Section(s) if s.title == "fn two"));
        f.move_cursor(-1);
        assert!(matches!(&f.picks()[f.cursor], Pick::Section(s) if s.title == "fn one"));
    }

    /// Typed: sections of every window are found by title, or by the
    /// window's name and the title, a window first at equal scores.
    #[test]
    fn a_query_finds_any_windows_sections() {
        let e = |name: &str, w: u64| Entry { name: name.into(), label: None, window: Some(WindowId(w)), kind: WinKind::File, tab: None, closed: None };
        let sections = vec![section(1, 1, "Install", 0, "README.md"), section(2, 1, "fn parse", 0, "lib.rs"), section(3, 1, "fn parse", 0, "main.rs")];
        let mut f = Finder::new(vec![e("/x/README.md", 1), e("/x/lib.rs", 2), e("/x/main.rs", 3)], sections, None, None, false, None);
        f.filter = "install".into();
        f.changed();
        assert!(matches!(&f.picks()[0], Pick::Section(s) if s.title == "Install"), "{:?}", f.picks());
        f.filter = "main parse".into();
        f.changed();
        assert!(matches!(&f.picks()[0], Pick::Section(s) if s.window == WindowId(3)), "{:?}", f.picks());
        assert_eq!(f.cursor, 0);
    }

    /// Fast: twenty thousand sections ranked for a keystroke.
    #[test]
    fn ranking_many_sections_is_quick() {
        let sections: Vec<Rc<Section>> = (0..20_000).map(|i| section(1 + i % 40, 1 + (i % 3) as u8, &format!("fn handle_event_{i}"), i as usize, "server.rs")).collect();
        let mut f = Finder::new(Vec::new(), sections, None, None, false, None);
        let t = std::time::Instant::now();
        f.filter = "hev12".into();
        f.changed();
        let took = t.elapsed();
        assert!(!f.picks().is_empty());
        eprintln!("ranked 20000 sections in {took:?}");
        assert!(took < std::time::Duration::from_millis(250), "{took:?}");
    }

    #[test]
    fn across_the_tabs_this_tab_comes_first_at_equal_scores() {
        let here = SessionUrl::local("main").with_id("aaaa");
        let there = SessionUrl::local("work").with_id("bbbb");
        let (t_here, t_there) = (crate::pool::TabId(1), crate::pool::TabId(2));
        let e = |name: &str, w: u64, id: crate::pool::TabId, l: &str| Entry { name: name.into(), label: None, window: Some(WindowId(w)), kind: WinKind::File, tab: Some((id, l.into())), closed: None };
        let mut f = Finder::new(vec![e("/w/src/lib.rs", 1, t_there, "work"), e("/m/src/lib.rs", 2, t_here, "main")], Vec::new(), None, None, true, Some(t_here));
        f.filter = "lib".into();
        f.changed();
        let picks = f.picks();
        assert!(matches!(&picks[0], Pick::Entry(e) if e.tab.as_ref().is_some_and(|(id, _)| *id == t_here)), "{picks:?}");
        assert_eq!(picks.len(), 2);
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
        let marks = cmds.iter().map(|c| PromptMark { prompt: 0, output: Some(1), end: Some(2), exit: Some(0), cmd: Some(c.to_string()), started: Some(1), ended: Some(2) }).collect();
        node.state.terms.insert(t, Term { cols: 20, rows: 4, grid: vec![vec![blank; 20]; 4], links: Vec::new(), cursor: (0, 0), cursor_visible: true, exit: None, top: 0, total: 4, working: false, progress: None, marks, alt: false, status: Vec::new(), resume });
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
        assert_eq!(closed_of(&node, win, None).map(|c| c.reopen()), Some(Reopen::Win { dir: "/tmp/proj/".into() }));
    }

    #[test]
    fn a_scratch_window_an_errors_window_and_a_lens_are_not_remembered() {
        let (mut log, mut node, col) = session();
        let errors = node.new_window_as(&mut log, col, "/tmp/proj/+Errors", "make: error\n", &apex_core::node::Spec { kind: WinKind::Errors, ..Default::default() }).unwrap();
        apex_server::perform(&mut node, &mut log, vec![apex_server::Proposal::NewWindow { col, name: "/tmp/proj/+notes".into(), label: None, scratch: true, diagnostic: false }]);
        let scratch = *node.state.windows.keys().max().unwrap();
        let unnamed = node.new_window(&mut log, col, "", "").unwrap();
        for w in [errors, scratch, unnamed] {
            assert_eq!(closed_of(&node, w, None), None);
        }
        // a lens closing is not a window closed; the chain closed (⌘W)
        // is its base's closing
        let base = term(&mut log, &mut node, col, "claude", &["claude"], Some(resumes(&["claude", "--resume", "0b1c"], None)));
        let by = node.attachment;
        let b = node.create_buffer_as(&mut log, "/tmp/proj/+claude", "", None, WinKind::File, true).unwrap();
        let lens = node.lens_text(&mut log, base, b, by).unwrap();
        assert_eq!(closed_of(&node, lens, None), None);
        let foot = crate::app::first_base(&node, lens);
        assert_eq!(closed_of(&node, foot, None).map(|c| c.reopen()), Some(Reopen::Resume { dir: "/tmp/proj/".into(), cmd: vec!["claude".into(), "--resume".into(), "0b1c".into()] }));
        // a file opened as a lens (apex editor) is a lens all the same
        let fb = node.create_buffer_as(&mut log, "/tmp/proj/COMMIT_EDITMSG", "", None, WinKind::File, false).unwrap();
        let shell = term(&mut log, &mut node, col, "zsh", &[], None);
        let edit = node.lens_text(&mut log, shell, fb, by).unwrap();
        assert_eq!(closed_of(&node, edit, None), None);
    }

    #[test]
    fn the_closed_are_kept_latest_first_each_once_fifty_of_them_and_gone_when_open_again() {
        let file = |p: &str, line: usize| Closed::File { path: p.into(), line };
        let mut text = String::new();
        for c in [file("/x/a.rs", 3), Closed::Dir { path: "/x/".into() }, Closed::Web { url: "https://example.com/".into(), title: Some("Example\tDomain".into()) }, file("/x/b.rs", 1)] {
            text = noted(&text, "here", &c);
        }
        text = noted(&text, "there", &file("/y/c.rs", 9));
        let of = |text: &str, key: &str| read_closed(text).into_iter().filter(|(u, _)| u == key).map(|(_, c)| c).collect::<Vec<_>>();
        // latest first, and what a field holds comes back as it went
        assert_eq!(of(&text, "here"), vec![file("/x/b.rs", 1), Closed::Web { url: "https://example.com/".into(), title: Some("Example\tDomain".into()) }, Closed::Dir { path: "/x/".into() }, file("/x/a.rs", 3)]);
        // closed again: once, first, at the line it showed this time
        text = noted(&text, "here", &file("/x/a.rs", 40));
        assert_eq!(of(&text, "here").iter().map(|c| c.name().to_string()).collect::<Vec<_>>(), ["/x/a.rs", "/x/b.rs", "https://example.com/", "/x/"]);
        assert_eq!(of(&text, "here")[0], file("/x/a.rs", 40));
        // a terminal by what would be opened: two shells in one place are
        // one; one that resumes is another, and each conversation its own
        let term = |resume: Option<apex_core::dump::DumpResume>, last: &str| Closed::Term { dir: "/x/".into(), label: Some("zsh".into()), last: Some(last.into()), resume };
        for c in [term(None, "ls"), term(Some(resumes(&["claude", "--resume", "a b"], Some("/x"))), "claude"), term(None, "make"), term(Some(resumes(&["claude", "--resume", "c"], None)), "claude")] {
            text = noted(&text, "here", &c);
        }
        let terms: Vec<Closed> = of(&text, "here").into_iter().filter(|c| matches!(c, Closed::Term { .. })).collect();
        assert_eq!(terms, vec![term(Some(resumes(&["claude", "--resume", "c"], None)), "claude"), term(None, "make"), term(Some(resumes(&["claude", "--resume", "a b"], Some("/x"))), "claude")]);
        // the other session's are its own
        assert_eq!(of(&text, "there"), vec![file("/y/c.rs", 9)]);
        // open again: gone, whatever line it shows now; nothing else is
        let after = forgotten(&text, "here", &[file("/x/a.rs", 7).key(), Closed::Web { url: "https://example.com/".into(), title: None }.key()]).unwrap();
        assert_eq!(of(&after, "here").iter().filter(|c| !matches!(c, Closed::Term { .. })).map(|c| c.name().to_string()).collect::<Vec<_>>(), ["/x/b.rs", "/x/"]);
        assert_eq!(of(&after, "there"), vec![file("/y/c.rs", 9)]);
        assert_eq!(forgotten(&after, "here", &[file("/x/a.rs", 0).key()]), None, "nothing of it there: nothing written");
        // fifty kept, the oldest going
        let mut text = String::new();
        for i in 0..60 {
            text = noted(&text, "here", &file(&format!("/x/{i}.rs"), 1));
        }
        let kept = of(&text, "here");
        assert_eq!((kept.len(), kept[0].name(), kept[49].name()), (KEEP, "/x/59.rs", "/x/10.rs"));
        // a store as it first was, a file's path a line: read as a file
        assert_eq!(of("here\t/x/old.rs\nhere\tjunk\n", "here"), vec![file("/x/old.rs", 0)]);
    }

    fn open(name: &str, w: u64) -> Entry {
        Entry { name: name.into(), label: None, window: Some(WindowId(w)), kind: WinKind::File, tab: None, closed: None }
    }

    fn gone(c: Closed) -> Entry {
        Entry { name: c.name().to_string(), label: c.label(), window: None, kind: c.kind(), tab: None, closed: Some(c) }
    }

    #[test]
    fn the_menu_has_the_open_windows_then_the_closed_a_few_of_each_and_where_it_leads() {
        let opened: Vec<Entry> = (1..=7).map(|i| open(&format!("/x/w{i}.rs"), i)).collect();
        // the latest used first, the rest as they stood
        let opened = by_recency(opened, &[WindowId(6), WindowId(2), WindowId(99)]);
        assert_eq!(opened.iter().map(|e| e.window.unwrap().0).collect::<Vec<_>>(), [6, 2, 1, 3, 4, 5, 7]);
        let closed = vec![gone(Closed::File { path: "/x/gone.rs".into(), line: 4 }), gone(Closed::Term { dir: "/x/".into(), label: Some("claude".into()), last: None, resume: Some(resumes(&["claude", "--resume", "a"], None)) })];
        let mut f = Finder::menu(opened.into_iter().chain(closed).collect(), Menu { waiting: 2, ..Default::default() }, None);
        let rows = |f: &Finder| f.picks().iter().map(said).collect::<Vec<_>>();
        assert_eq!(
            rows(&f),
            ["# Open windows", "/x/w6.rs", "/x/w2.rs", "/x/w1.rs", "/x/w3.rs", "/x/w4.rs", "… Show all", "# Recently closed", "/x/gone.rs", "/x/", "› All sessions' windows", "› Files", "› Waiting"]
        );
        assert!(matches!(f.picks().last(), Some(Pick::Lead(Lead::Waiting(2)))));
        // the cursor is never on a heading: it starts on the first window,
        // and goes round past the headings
        assert_eq!(f.cursor, 1);
        f.move_cursor(-1);
        assert_eq!(said(&f.picks()[f.cursor]), "› Waiting");
        f.move_cursor(1);
        assert_eq!(f.cursor, 1);
        for _ in 0..6 {
            f.move_cursor(1);
        }
        assert_eq!(said(&f.picks()[f.cursor]), "/x/gone.rs", "past Show all and the heading after it");
        // Show all: the rest in place, the cursor on the first that came
        f.move_cursor(-1);
        assert_eq!(said(&f.picks()[f.cursor]), "… Show all");
        f.show_all(Part::Open);
        assert_eq!(said(&f.picks()[f.cursor]), "/x/w5.rs");
        assert_eq!(rows(&f)[..9], ["# Open windows", "/x/w6.rs", "/x/w2.rs", "/x/w1.rs", "/x/w3.rs", "/x/w4.rs", "/x/w5.rs", "/x/w7.rs", "# Recently closed"]);
        // a part with nothing in it is left out
        let f = Finder::menu(vec![open("/x/a.rs", 1)], Menu::default(), None);
        assert_eq!(rows(&f), ["# Open windows", "/x/a.rs", "› All sessions' windows", "› Files", "› Waiting"]);
    }

    #[test]
    fn typing_in_the_menu_finds_among_the_open_and_the_closed() {
        let entries = vec![open("/x/main.rs", 1), open("/x/lib.rs", 2), gone(Closed::File { path: "/x/old/main.rs".into(), line: 1 }), gone(Closed::Term { dir: "/x/".into(), label: Some("claude: fix main".into()), last: None, resume: None }), gone(Closed::Web { url: "https://example.com/".into(), title: Some("Example".into()) })];
        let mut f = Finder::menu(entries, Menu::default(), None);
        f.filter = "main".into();
        f.changed();
        // no headings and nowhere to lead: what matches, the open first
        let picks = f.picks();
        assert!(picks.iter().all(|p| matches!(p, Pick::Entry(_))), "{picks:?}");
        assert_eq!(picks.len(), 3, "{picks:?}");
        assert!(matches!(&picks[0], Pick::Entry(e) if e.window == Some(WindowId(1))), "{picks:?}");
        assert_eq!(f.cursor, 0);
        // a terminal by its label, a page by its name
        f.filter = "example".into();
        f.changed();
        assert!(matches!(f.picks(), [Pick::Entry(e)] if matches!(e.closed, Some(Closed::Web { .. }))), "{:?}", f.picks());
        // nothing typed again: the parts
        f.filter = "".into();
        f.changed();
        assert!(matches!(f.picks()[0], Pick::Head(Part::Open)));
    }
}
