//! The apex client: acme's interaction model (three-button mouse, chords,
//! keyboard to the text under the pointer) over the core's state. Every
//! change goes through the leader node as log entries. The server either
//! runs in-process and shares the log, or sits behind a socket: the
//! client's code path is the same, only the [`Backend`] differs.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::{
    point, px, Bounds, ClipboardItem, TouchPhase, Context, FocusHandle, KeyDownEvent, Keystroke, Modifiers, ModifiersChangedEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollDelta, ScrollEvent, Window,
};

use std::path::{Path, PathBuf};

use apex_core::node::Erase;
use apex_core::tiling::{self, Info, SCROLLWID};
use apex_core::words::ClientWord;
use apex_core::*;
use apex_server::proto::{ClientMsg, WindowEvent as PageEvent};
use apex_server::providers::SessionUrl;
use apex_server::remote::{Link, Wake};
use apex_server::{PlumbReq, PlumbStep, Proposal, perform, Server, ServerEvent, TermKey};

use crate::shell::Selector;
use crate::subject::{self, Place, Subject};
use crate::menu;
use crate::text_element::font_for;

use crate::term_element::TermLayout;
use crate::web::{Nav, WebEvent, Webs};
use crate::pool::{Parked, Pool, TabId, WakeTarget};
use crate::text_element::{Atom, Head, Source, TextLayout};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Top,
    ColTag,
    WinTag,
    Body,
}

impl Kind {
    pub fn of(v: ViewId) -> Kind {
        match v {
            ViewId::Top => Kind::Top,
            ViewId::ColTag(_) => Kind::ColTag,
            ViewId::Tag(_) => Kind::WinTag,
            // an input strip is text as a body is (DESIGN.md "Lenses")
            ViewId::Body(_) | ViewId::Input(_) | ViewId::Face(..) | ViewId::FaceInput(..) => Kind::Body,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HlKind {
    Exec,
    Look,
}

#[derive(Clone, Copy)]
struct Drag {
    view: ViewId,
    anchor: usize,
}

/// A link followed from a document to a file of the host
/// (`Acme::follow_doc_link`), while the file's window is still to come: what
/// is wanted of it once it has (`Acme::follow_tick`).
#[derive(Clone, Debug)]
struct Followed {
    /// The file, as the link's path was reckoned.
    path: String,
    /// It is to be shown as its document: `View` on its window, which is
    /// asked once (`viewed`).
    view: bool,
    viewed: bool,
    /// The heading in it the link's fragment names.
    heading: Option<String>,
    since: std::time::Instant,
}

/// How long a link's file is waited for: after that, whatever opens is
/// left as it opens.
const FOLLOW_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// A layout box being dragged: a window's or a column's.
#[derive(Clone, Copy, Debug)]
enum BoxTarget {
    Win(WindowId),
    Col(ColumnId),
    /// The line on a column's left, dragged to make the columns wider
    /// or narrower.
    Edge(ColumnId),
    /// The line above a window, dragged to make it and the window above
    /// taller or shorter.
    WinEdge(WindowId),
}

#[derive(Default)]
struct Mouse {
    b1: Option<Drag>,
    b2: Option<Drag>,
    b3: Option<Drag>,
    chorded: bool,
    /// B1 was pressed while B2 was down: the command gets an argument.
    chord_arg: bool,
    /// The wheel's fraction of a line not yet scrolled, per target: a
    /// trackpad's small deltas add up instead of being dropped.
    wheel_rest: Option<(Target, f32)>,
    /// acme's `coldragwin`/`rowdragcol`: the box, the button, where it was pressed.
    box_drag: Option<(BoxTarget, MouseButton, Point<Pixels>)>,
    /// acme's `textscroll`: a scrollbar button held, and the pointer's height.
    scrolling: Option<(Target, MouseButton, Pixels)>,
    /// acme's `framescroll`: B1 dragged past the top or bottom of the text.
    autoscroll: Option<(ViewId, i64)>,
    /// B1 held in a terminal: the selection follows the pointer.
    term_drag: Option<WindowId>,
    /// B1 double-clicked in a terminal, the cell pressed: the word or
    /// line it selected stands until the pointer leaves that cell, and
    /// then a sweep from it replaces them, as in acme's `textselect`.
    term_dbl: Option<(usize, u64)>,
    /// The terminal sweep has copied (B2): the B3 after it is acme's
    /// paste back of what was cut, which leaves the shell alone.
    term_copied: bool,
    /// The chord under way has cut its text (B2): the B3 after it
    /// pastes it back, and the two are a copy (`chord_paste`).
    cut_chord: bool,
    /// This sweep's B2 was made with shift held: it took a reference to
    /// what is swept and cut nothing, and its B3 is nothing (`chord`).
    ref_chord: bool,
    /// B3 went down with shift: the Look runs backwards.
    b3_reverse: bool,
    /// B3 with command held: `Def` at the pointer (with shift, `Back`).
    b3_cmd: bool,
    /// B2 or B3 held in a terminal (acme's `textselect23`): the window,
    /// the button, the cell pressed and its position.
    term_sweep: Option<(WindowId, MouseButton, (usize, usize), (usize, u64))>,
    left_as: Option<MouseButton>,
    mods: Modifiers,
}

/// A mouse move acme wants, resolved once the screen shows the new layout.
#[derive(Clone, Copy, Debug)]
enum Pending {
    Warp(Warp),
    Restore(Point<Pixels>),
}

/// What acme's tiling asks about text, measured off the last frame.
struct ClientInfo {
    font: i32,
    row: i32,
    prop: i32,
    mono: i32,
    /// wrapped tag lines and whether the tag ends with a newline
    tags: HashMap<WindowId, (i32, bool)>,
    /// (mono?, lines of text from the origin on, a terminal?)
    bodies: HashMap<WindowId, (bool, i32, bool)>,
    /// what measures a directory's names (`columnate`)
    text: std::sync::Arc<gpui::TextSystem>,
}

impl ClientInfo {
    /// How wide `s` is drawn in a body's font: its characters' advances
    /// (a character the font lacks, as laid out with the fallback).
    fn width(&self, s: &str, f: &crate::text_element::FontSpec) -> f32 {
        let id = self.text.resolve_font(&f.font);
        s.chars().map(|c| f32::from(self.text.advance(id, f.size, c).map(|a| a.width).unwrap_or_else(|_| self.text.layout_width(id, f.size, c)))).sum()
    }
}

impl Info for ClientInfo {
    fn font_height(&self) -> i32 {
        self.font
    }
    // a tag's further lines a body's line each: its pad is once, the tag's
    fn tag_row(&self) -> i32 {
        self.row
    }
    fn taglines(&self, w: WindowId, _width: i32, maxlines: i32) -> i32 {
        let (n, nl) = self.tags.get(&w).copied().unwrap_or((1, false));
        tiling::taglines_rule(n, nl, maxlines)
    }
    fn body_font_height(&self, w: WindowId) -> i32 {
        match self.bodies.get(&w) {
            Some((true, _, _)) => self.mono,
            Some((false, _, false)) => self.prop,
            _ => self.mono,
        }
    }
    fn body_nlines(&self, w: WindowId, _width: i32, maxlines: i32) -> i32 {
        match self.bodies.get(&w) {
            Some((_, _, true)) => maxlines,
            Some((_, lines, false)) => (*lines).min(maxlines),
            None => maxlines,
        }
    }
    // the room a body's text has (`text_element`'s: past its margin, a
    // little short of the edge), and a pixel's give
    fn columnate(&self, text: &str, width: i32, mono: bool, tabstop: u32) -> Option<String> {
        let f = font_for(mono);
        let room = width as f32 - crate::text_element::MARGIN - 4. - tiling::BORDER as f32 - 1.;
        let measure = |s: &str| self.width(s, &f);
        let m = apex_core::listing::Measures { width: &measure, zero: self.width("0", &f), space: self.width(" ", &f), tabstop };
        Some(apex_core::listing::columnate(text, room, &m))
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Region {
    Text(usize),
    /// A part of a window tag's head: its path's, its label, a verb.
    Atom(Atom),
    Scrollbar,
    LayoutBox,
    Term(usize, usize),
    TermScrollbar,
    /// The scrollbar drawn beside a page (a web window, a preview).
    WebScrollbar,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    View(ViewId),
    Term(WindowId, TermId),
    /// A page, where apex draws on it: its scrollbar.
    Web(FaceRef),
}

/// A body's scroll between whole rows, and past its ends (`Acme::smooth`).
/// It steps across rows, not lines: a line that wraps to a screen of them
/// scrolls through as any other text does. (`scroll` is written in lines
/// of any height; it is given rows, each a line of one height.)
#[derive(Clone, Copy, Debug)]
struct Smooth {
    /// The origin this is about: the session's, at the top row. When that
    /// moves by anything else (the scrollbar, a key, a jump, another
    /// client), this is dropped and the body is at its row again.
    origin: usize,
    /// Pixels scrolled down into the top row, less than its height.
    px: f32,
    /// How far past an end the text is pulled: down past the start when
    /// positive, up past the last line when negative. Springs back to 0
    /// once no finger holds it.
    over: f32,
    /// How fast the pull is changing, in pixels of pull (before the rubber
    /// band) a second: the spring's, once no finger holds it.
    vel: f32,
    /// The view's height, which the rubber band never reaches.
    h: f32,
    /// A finger is on the trackpad: what it pulls past an end stays pulled.
    finger: bool,
    /// The momentum since the finger lifted met an end, down past the
    /// last line when negative, up past the start when positive: what more
    /// of it comes that way is spent, even once the bounce is over. (A
    /// scroll the other way is not momentum, and moves the text.)
    spent: f32,
}

/// What a hint was asked about: a text's view, its range, and its
/// buffer's version -- changed, it is another text; or a terminal's
/// window and the words themselves, which are all that is sent of them.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum HintKey {
    Text(ViewId, usize, usize, Version),
    Term(WindowId, String),
}

/// ⌘ or ⌥ held over a terminal's screen: what a click would take there
/// (`Acme::term_take`) -- its cells, from the first to just past the
/// last, by column and line of the terminal's history, and its words.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TermHint {
    pub window: WindowId,
    pub from: (usize, u64),
    pub to: (usize, u64),
    pub kind: HlKind,
    pub text: String,
}

/// What a click would do, as the last line of the host's account of
/// its rules says it (a dry plumb's trace: `Server::plumb_advance`):
/// read once here, for the hint's words and the pointer's badge both.
#[derive(Debug, PartialEq)]
enum Would<'a> {
    /// A window of another session, by its number.
    GoWindow(&'a str, &'a str),
    /// A place in another session: its path, its line, the session.
    GoTo(&'a str, Option<&'a str>, &'a str),
    /// A window of this session, or a face of one, by its name: the
    /// address in it, if one was written, and what the window is called.
    Named(&'a str, Option<&'a str>, &'a str),
    /// A file or a directory opened in this session, and the line.
    Open(&'a str, Option<&'a str>),
    Run(&'a str),
    /// What this machine does for the session: a verb and what it is given.
    Client(&'a str, &'a str),
    /// A tool asked.
    Ask(&'a str),
}

impl<'a> Would<'a> {
    /// None for a line that says nothing would be done: no rule took
    /// the text (a Look), or a rule passed it by.
    fn read(last: &'a str) -> Option<Would<'a>> {
        // an address's line, when it ends in one
        let lined = |s: &'a str| match s.rsplit_once(':') {
            Some((p, l)) if !l.is_empty() && l.chars().all(|c| c.is_ascii_digit()) => (p, Some(l)),
            _ => (s, None),
        };
        let (_, what) = last.split_once(": would ")?;
        if let Some(place) = what.strip_prefix("go to ") {
            // a window here, by its name: `%12:3,5 (what it is called)`
            if place.starts_with('%') && !place.contains(" in session ") {
                let (to, said) = match place.strip_suffix(')').and_then(|p| p.rsplit_once(" (")) {
                    Some((to, said)) => (to, said),
                    None => (place, ""),
                };
                let (name, addr) = apex_core::names::split(to);
                return Some(Would::Named(name, addr, said));
            }
            let (place, session) = place.rsplit_once(" in session ").unwrap_or((place, ""));
            return Some(match place.strip_prefix("window ") {
                Some(n) => Would::GoWindow(n, session),
                None => {
                    let (path, line) = lined(place);
                    Would::GoTo(path, line, session)
                }
            });
        }
        if let Some(target) = what.strip_prefix("open ") {
            let (path, line) = lined(target);
            return Some(Would::Open(path, line));
        }
        if let Some(cmd) = what.strip_prefix("run ") {
            return Some(Would::Run(cmd));
        }
        if let Some(rest) = what.strip_prefix("ask the client to ") {
            let (verb, args) = rest.split_once(' ').unwrap_or((rest, ""));
            return Some(Would::Client(verb, args));
        }
        what.strip_prefix("ask ").map(Would::Ask)
    }
}

/// What a window is called, for a hint: a face of one (`the
/// conversation of zsh`, as `Node::called` says it) by its window's
/// name alone -- which face is in the reference, and the hint is short.
fn called(said: &str) -> &str {
    said.strip_prefix("the ").and_then(|s| s.split_once(" of ")).map_or(said, |(_, of)| of)
}

/// A path's last name: what a reader knows a file by.
fn last_name(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or(path)
}

/// What a click would do, from the last line of the host's account of
/// its rules, in a few words for the hint -- or nothing, when it is the
/// plain thing (no rule takes it: a Look) or says nothing a reader could
/// use. Where the pointer's badge says as much (`hint_badge`), the badge
/// is shown and not the words (`words_drawn`).
pub fn hint_words(last: &str) -> Option<String> {
    let short = |s: &str, n: usize| {
        let s = s.trim();
        if s.chars().count() > n { format!("{}…", s.chars().take(n).collect::<String>()) } else { s.to_string() }
    };
    // (a session by the start of its name, which is long)
    let brief = |session: &str| session.chars().take(8).collect::<String>();
    Some(match Would::read(last)? {
        Would::GoWindow(n, session) if n.starts_with('%') => format!("Go to {n} in session {}", brief(session)),
        Would::GoWindow(n, session) => format!("Go to window {n} in session {}", brief(session)),
        // a window here: what it is called, where it is called
        // anything, and its name as written where it is not; and the
        // address in it. No more than that: the pointer's badge says it
        // is a window gone to (a section is said by its title where the
        // session knows it: `Acme::hint_section`)
        Would::Named(name, addr, said) => {
            let to = if said.is_empty() { name } else { called(said) };
            match addr {
                Some(a) => format!("{}:{}", short(to, 40), short(a, 20)),
                None => short(to, 40),
            }
        }
        Would::GoTo(path, Some(l), session) => format!("Go to {} at line {l} in session {}", short(last_name(path), 40), brief(session)),
        Would::GoTo(path, None, session) => format!("Go to {} in session {}", short(last_name(path), 40), brief(session)),
        // a file, by its last name, and the line if it says one
        Would::Open(path, Some(l)) => format!("Open {} at line {l}", short(last_name(path), 40)),
        Would::Open(path, None) => format!("Open {}", short(last_name(path), 40)),
        Would::Run(cmd) => format!("Run {}", short(cmd, 40)),
        // open, as the Finder would
        Would::Client("open", args) if args.starts_with("http://") || args.starts_with("https://") => "Open in browser".to_string(),
        Would::Client("open", _) => "Open on this Mac".to_string(),
        Would::Client(v, args) => short(&format!("{v} {args}"), 40),
        Would::Ask(tool) => format!("Ask {}", short(tool, 30)),
    })
}

/// What the pointer's hand is badged with over a hint (`cursor::wear`):
/// where a click goes, as Manifold's link cursor says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Badge {
    /// A file of text: code, prose, anything not one of the rest.
    Text,
    /// Markdown, which opens as a document.
    Markdown,
    Picture,
    Pdf,
    Folder,
    /// A window or a place in another session.
    Elsewhere,
    /// A window of this session, or a face of one, by its name (`%12`).
    Window,
    /// A page, in the browser.
    Browser,
    /// Whatever this Mac opens it with.
    Mac,
    /// A command run.
    Run,
    /// A tool asked: its rule takes the click.
    Tool,
}

impl Badge {
    /// The SF Symbol in the badge: Manifold's for the same things.
    pub fn symbol(self) -> &'static str {
        match self {
            Badge::Text => "doc.text",
            Badge::Markdown => "doc.plaintext",
            Badge::Picture => "photo",
            Badge::Pdf => "doc.richtext",
            Badge::Folder => "folder",
            Badge::Elsewhere => "square.on.square",
            Badge::Window => "macwindow",
            Badge::Browser => "globe",
            Badge::Mac => "arrow.up.forward.app",
            Badge::Run => "terminal",
            Badge::Tool => "wrench.and.screwdriver",
        }
    }

    /// Whether the badge says all the hint's words would: that it opens,
    /// or goes somewhere, and what kind of thing. A command run is not
    /// said by a badge -- which command is the news -- nor is a window
    /// gone to by its name, `%12` saying nothing of which window it is.
    pub fn says_it(self) -> bool {
        !matches!(self, Badge::Run | Badge::Window)
    }

    /// A file's badge, by its name: the kinds that open as something
    /// other than text told apart, and no more.
    fn of_file(path: &str) -> Badge {
        if path.ends_with('/') {
            return Badge::Folder;
        }
        let name = last_name(path).to_ascii_lowercase();
        match name.rsplit_once('.').map_or("", |(_, ext)| ext) {
            "md" | "markdown" => Badge::Markdown,
            "pdf" => Badge::Pdf,
            "png" | "jpg" | "jpeg" | "gif" | "heic" | "webp" | "svg" | "ico" | "tiff" | "bmp" => Badge::Picture,
            _ => Badge::Text,
        }
    }
}

/// The badge for what a click would do, from the same line `hint_words`
/// reads: a file by its kind (the line it opens at needs no badge of its
/// own), a directory, another session's place, the browser, this Mac, a
/// command, a tool asked. None where there is nothing to say.
pub fn hint_badge(last: &str) -> Option<Badge> {
    Some(match Would::read(last)? {
        Would::GoWindow(..) | Would::GoTo(..) => Badge::Elsewhere,
        Would::Named(..) => Badge::Window,
        Would::Open(path, _) => Badge::of_file(path),
        Would::Run(_) => Badge::Run,
        Would::Client("open", args) if args.starts_with("http://") || args.starts_with("https://") => Badge::Browser,
        Would::Client("open", _) => Badge::Mac,
        Would::Ask(_) => Badge::Tool,
        Would::Client(..) => return None,
    })
}

/// The words drawn by the hint's pill: none where the pointer wears a
/// badge that says them (`badged`: the hand could be made with it), all
/// of them otherwise -- a command, or no badge to show.
pub fn words_drawn(says: Option<&str>, badge: Option<Badge>, badged: bool) -> Option<&str> {
    says.filter(|_| !(badged && badge.is_some_and(Badge::says_it)))
}


/// The spring that brings a body back past an end: critically damped, so
/// that it goes out and back once and never rings; at this rate a bounce
/// is back in about half a second.
const SPRING: f32 = 13.;

impl Smooth {
    fn at(origin: usize) -> Smooth {
        Smooth { origin, px: 0., over: 0., vel: 0., h: 1., finger: false, spent: 0. }
    }

    /// Scrolled `dy` pixels down (up when negative), `dt` seconds after the
    /// last scroll, `phase` saying what the finger is doing, from `line` of
    /// `total`: the new scroll and the new first line. `below` are the
    /// heights of the lines from the first down, `above` of those above it
    /// nearest first (either short, a line is `lh`); `h` is the view's
    /// height.
    ///
    /// The end is where a native view's is: the text's last line at the
    /// bottom of the view (or, text shorter than the view, at its start),
    /// not acme's last line at the top. `below` reaching the last line
    /// says where that is; a body already past it (the scrollbar takes it
    /// further) goes no further down, and bounces.
    ///
    /// Past an end, a finger pulls against the rubber band. Without one,
    /// the pull is the spring's alone: the system's momentum carries on
    /// sending scrolls after the finger lifts, and the spring and they
    /// taking turns at the pull (at whatever rates each comes, which
    /// differ from display to display) shakes the text. So momentum that
    /// reaches an end is handed to the spring as its speed, and what more
    /// of it comes is spent until a finger is down again.
    #[allow(clippy::too_many_arguments)]
    fn scroll(mut self, dy: f32, phase: TouchPhase, dt: f32, mut line: usize, total: usize, below: &[f32], above: &[f32], lh: f32, h: f32) -> (Smooth, usize) {
        self.h = h;
        match phase {
            TouchPhase::Started => {
                self.finger = true;
                self.spent = 0.;
                self.vel = 0.;
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                self.finger = false;
                // let go past an end: the spring has it from here
                self.spent = if self.over != 0. { self.over.signum() } else { 0. };
            }
            TouchPhase::Moved => {}
        }
        if !self.finger && (self.over != 0. || self.vel != 0. || self.spent * dy < 0.) {
            return (self, line);
        }
        let mut d = dy;
        // moving back towards the text: the pull goes first
        if self.over > 0. && d > 0. || self.over < 0. && d < 0. {
            let raw = unrubber(self.over, h);
            let left = raw - d;
            if left.signum() == raw.signum() && left != 0. {
                self.over = rubber(left, h);
                d = 0.;
            } else {
                self.over = 0.;
                d = -left;
            }
        }
        // past an end by `past` (down past the start when positive)
        let mut past = 0.;
        // down: no further than the end of the text at the bottom
        if d > 0. && line + below.len() >= total {
            let rest: f32 = below.iter().sum();
            let room = (rest - self.px - h).max(0.);
            if d > room {
                past -= d - room;
                d = room;
            }
        }
        self.px += d;
        // down, across whole lines, to the last line at the top
        let mut k = 0;
        while self.px > 0. && line + 1 < total {
            let hk = below.get(k).copied().unwrap_or(lh).max(1.);
            if self.px < hk {
                break;
            }
            self.px -= hk;
            line += 1;
            k += 1;
        }
        if line + 1 >= total && self.px > 0. {
            past -= self.px;
            self.px = 0.;
        }
        // up, across the lines above, to the start
        let mut k = 0;
        while self.px < 0. && line > 0 {
            self.px += above.get(k).copied().unwrap_or(lh).max(1.);
            line -= 1;
            k += 1;
        }
        if self.px < 0. {
            past -= self.px;
            self.px = 0.;
        }
        if past != 0. {
            if self.finger {
                self.over = rubber(unrubber(self.over, h) + past, h);
            } else {
                // momentum: its speed, the scroll over the time it took
                self.vel = (-dy / dt.clamp(1. / 240., 1. / 30.)).clamp(-6000., 6000.);
                self.spent = past.signum();
            }
        }
        (self, line)
    }

    /// `dt` seconds of the spring: what no finger holds goes out as far as
    /// its speed takes it and comes back. False once it is back.
    fn settle(&mut self, dt: f32) -> bool {
        if self.finger || self.over == 0. && self.vel == 0. {
            return false;
        }
        let h = self.h.max(1.);
        let mut x = unrubber(self.over, h);
        let mut v = self.vel;
        let from = if x != 0. { x.signum() } else { v.signum() };
        // in steps of a millisecond, however long the frame was
        let mut left = dt.clamp(0., 0.1);
        while left > 0. {
            let step = left.min(0.001);
            v += (-SPRING * SPRING * x - 2. * SPRING * v) * step;
            x += v * step;
            left -= step;
        }
        if (x.abs() < 0.5 && v.abs() < 20.) || x.signum() == -from {
            self.over = 0.;
            self.vel = 0.;
            return false;
        }
        self.over = rubber(x, h);
        self.vel = v;
        true
    }
}

/// Where B2 on a body's scrollbar `frac` of the way down takes it, as
/// acme's does: as far into the text as the pointer is down the bar, by
/// the rune, moved on to the start of the next line when one is near,
/// and else left where it is, in the middle of a line.
fn bar_origin(t: &Text, frac: f32) -> usize {
    let len = t.len();
    let p = ((len as f64 * frac.clamp(0., 1.) as f64) as usize).min(len);
    if p == 0 || t.char_at(p - 1) == '\n' {
        return p;
    }
    (p..(p + 256).min(len)).find(|&q| t.char_at(q) == '\n').map_or(p, |nl| nl + 1)
}

/// The rubber band past an end, as AppKit's: `raw` pixels of pull show as
/// ever less the further it goes, never as much as `h`, the view's height.
fn rubber(raw: f32, h: f32) -> f32 {
    (1. - 1. / (raw.abs() * 0.55 / h + 1.)) * h * raw.signum()
}

/// `rubber`'s inverse: the pull an overscroll stands for.
fn unrubber(over: f32, h: f32) -> f32 {
    let x = (over.abs() / h).min(0.999);
    (1. / (1. - x) - 1.) * h / 0.55 * over.signum()
}

impl Target {
    /// The window this is part of, if any (not the session's own row).
    pub(crate) fn window(self) -> Option<WindowId> {
        match self {
            Target::View(v) => v.window(),
            Target::Term(w, _) => Some(w),
            Target::Web(at) => Some(at.window),
        }
    }
}

/// Where the server is.
pub enum Backend {
    /// In this process, sharing the log.
    Local(Server),
    /// Behind a socket; the log is a mirror.
    Remote(Link),
}

pub struct Acme {
    pub log: Log,
    pub node: Node,
    pub backend: Backend,
    /// The session this window shows.
    pub session: String,
    /// The local daemon's socket, when the session can be switched from here.
    pub socket: Option<std::path::PathBuf>,
    /// Where this window's session is, as a URL.
    pub url: SessionUrl,
    /// The tab this window shows. The app's own name for it: the session
    /// behind it can turn out to be another one (`pool::Pool::open`),
    /// and the tab is still this tab.
    pub tab: TabId,
    pub wake: Option<Wake>,
    /// Where the current link's wake goes: this window, until the
    /// session is parked.
    pub wake_target: Option<WakeTarget>,
    pub selector: Option<Selector>,
    /// The view the keys go to, whose caret is the blue one that blinks
    /// (none when apex is not in front, or the keys go to a terminal or
    /// a page); whether that caret shows just now; and since when it has
    /// been left alone -- a key, a click or the pointer coming to it
    /// start it again from solid.
    pub caret_view: Option<ViewId>,
    /// The terminal the keys go to, whose cursor blinks with the caret.
    pub caret_term: Option<TermId>,
    pub caret_on: bool,
    /// The modifiers as the keyboard last said they were, and whether
    /// Alt went down alone since (`alt_tapped`).
    pub key_mods: Modifiers,
    pub alt_tap: bool,
    /// Where a selection being stretched with ⇧ and the arrows was begun
    /// (`move_caret`): the end that stays.
    shift_anchor: Option<(ViewId, usize)>,
    /// When it went down: held longer than a tap (to read what a click
    /// would do, `hint_says`), its coming up starts no compose sequence.
    alt_down: Option<std::time::Instant>,
    /// A compose sequence pending (`crate::compose`): the keys typed
    /// since Alt was tapped.
    pub compose: Option<Vec<Keystroke>>,
    /// The keys' caret on its way to where it moved (View ▸ Smooth Cursor).
    pub caret_glide: Option<crate::text_element::CaretGlide>,
    pub caret_since: std::time::Instant,
    /// Where the overlays (the picker, the finder, the tools menu) were
    /// drawn this frame: holes cut in the web views,
    /// which are native views above everything gpui paints, so the
    /// overlays show through them and the pages stay live around them.
    /// Each overlay's bounds this frame, and how far past them its hole
    /// in the pages reaches (its shadow's room).
    pub overlay_bounds: std::rc::Rc<std::cell::RefCell<Vec<(gpui::Bounds<Pixels>, Pixels)>>>,
    /// When each notification shown came, as this client first saw it
    /// (`sync_notes`): a raised one again is a new ping.
    pub noted: std::collections::HashMap<(WindowId, Seq), std::time::Instant>,
    /// A look going on in a tag (`look.rs`), and each window's Look word's
    /// places, found once a version.
    /// The trackpad's chord under way (`Trackpad`), and where it is:
    /// what a key that follows would undo, or the terminal it waits in.
    trackpad: Trackpad,
    chord_at: Option<ChordAt>,
    pub looking: Option<crate::look::Live>,
    /// The window a look was just ended in by Escape (`look_done`), until
    /// a click or any other key: Escape again there empties the Look's
    /// argument (`look_clear`).
    pub look_ended: Option<WindowId>,
    /// The terminal window ⌘G last asked its host to look in, until the
    /// answer comes (`term_found`): nothing found there, the key beeps.
    pub(crate) look_key: Option<WindowId>,
    pub look_cache: std::collections::HashMap<FaceRef, (String, Version, std::rc::Rc<Vec<(usize, usize)>>)>,
    /// Those places as ticks down each window's scrollbar
    /// (`look_ticks`), kept as the places are.
    pub look_ticks: std::collections::HashMap<FaceRef, crate::lane::Ticks>,
    /// What a terminal's Look last found (`term_found`): its selection
    /// then. While it is still the selection, it is a tick in the
    /// terminal's scrollbar.
    pub term_hit: Option<(WindowId, (usize, u64), (usize, u64))>,
    /// Each document's body as read (`doc.rs`), once a version of its
    /// buffer; its folds that are open (this client's own: each by its
    /// place among its document's folds, `doc::toggle`); and B1 gone
    /// down on a fold's summary, with the selection there was, to toggle
    /// it if it comes up there with nothing swept.
    pub doc_cache: std::collections::HashMap<FaceRef, (BufferId, Version, std::rc::Rc<crate::doc::Cached>)>,
    /// The files of diffs that are shut, each by its name: drawn as
    /// its header alone, till its chevron is pressed again.
    pub diff_shut: HashSet<(FaceRef, String)>,
    /// The files read for a diff's pills (`diffs::Reads`).
    pub diff_reads: crate::diffs::Reads,
    /// A body drawn as a diff, as read (`diff_of`).
    pub diff_cache: std::collections::HashMap<FaceRef, (BufferId, Version, std::rc::Rc<apex_diff::view::View>)>,
    /// The commits' messages of such a body, read as markdown, as of
    /// the same version (`diff_messages`).
    pub diff_said: std::collections::HashMap<FaceRef, (BufferId, Version, std::rc::Rc<Vec<crate::text_element::DiffMessage>>)>,
    pub doc_open: HashSet<(FaceRef, usize)>,
    /// The documents set as wide as their windows (`Wide`), and not to
    /// their measure.
    pub doc_wide: HashSet<FaceRef>,
    /// The images its documents draw, as read from the host (`pictures`).
    pub pictures: crate::pictures::Pictures,
    /// Files shown as themselves, as read from the host (`media`), and
    /// those drawn this frame.
    pub medias: std::cell::RefCell<crate::media::Medias>,
    pub media_drawn: std::cell::RefCell<std::collections::HashSet<String>>,
    /// PDFs' views (`pdf`), and the bodies drawn as one this frame.
    pub pdfs: crate::pdf::Pdfs,
    /// PDFs with changes made on them, as they are shown (`pdf_shown`).
    pub pdf_shows: HashMap<WindowId, PdfShown>,
    /// PDFs being put, the part a client does of it (`pdf_put`).
    pub pdf_puts: HashMap<WindowId, PdfPut>,
    /// What their threads have said (`pdf_landed`).
    pub pdf_events: std::sync::Arc<std::sync::Mutex<Vec<PdfEvent>>>,
    /// Each PDF's `%notes` as it was last written from the PDF: of which
    /// version, and what was written. A lens still so is written again
    /// when the PDF changes; one typed in is the user's.
    pub notes_made: HashMap<WindowId, (String, String)>,
    pub pdf_drawn: std::cell::RefCell<std::collections::HashSet<FaceRef>>,
    /// Images zoomed (⌘+ ⌘−), each at its scale of its own size (none:
    /// fitted to its window), and where each image's body was drawn and
    /// the scale it was fitted at there (`media::zoom_image`).
    pub image_zoom: std::cell::RefCell<HashMap<FaceRef, f32>>,
    pub image_bodies: std::cell::RefCell<HashMap<FaceRef, (Bounds<Pixels>, f32)>>,
    /// Each SVG's picture, drawn of its text at that version
    /// (`picture_body`): None for a text that draws nothing.
    pub svgs: std::cell::RefCell<HashMap<BufferId, (Version, Option<crate::pictures::Picture>)>>,
    fold_press: Option<(FaceRef, usize, (usize, usize))>,
    /// The code block of a document the pointer is on (which of its
    /// `codes`), and whether it is on the block's copy handle: the handle
    /// is drawn while it is. And the block whose handle last copied, and
    /// when: it says so for a moment (`text_element::HANDLE_SAYS`).
    code_hover: Option<(FaceRef, u32, bool)>,
    code_copied: Option<(FaceRef, u32, std::time::Instant)>,
    /// A link of a document just followed to a file not yet shown as the
    /// link wants it.
    followed: Option<Followed>,
    /// Each stashed window's card: out of the bunch (working or notified)
    /// or not, and since when -- what its sliding runs from (`sync_pulls`).
    pub pulled: std::collections::HashMap<WindowId, (bool, std::time::Instant)>,
    /// Holes in the web views for what is drawn over a page but is no
    /// overlay -- the pointer over it still is the page's for hovering,
    /// the caret and the wheel: the outline of where a dragged window
    /// would land.
    pub web_cuts: std::rc::Rc<std::cell::RefCell<Vec<(gpui::Bounds<Pixels>, Pixels)>>>,
    /// ctrl-tab, control still held: the walk through the sessions (its
    /// cards up once it has been held a moment), and how many walks
    /// there have been, which tells one's timer from the next's.
    pub switcher: Option<crate::switcher::Switcher>,
    pub switcher_serial: u64,
    /// The card of the session whose row the pointer is on, as last
    /// made: its sketch is kept while its session has not changed.
    pub preview_card: std::cell::RefCell<Option<crate::switcher::Card>>,
    /// The card of the window whose row the pointer rests on, as last
    /// made: whose, and of what state of the session (`window_preview`).
    pub row_card: std::cell::RefCell<Option<(WindowId, u64, std::rc::Rc<crate::sketch::Sketch>)>>,
    /// A session sliding in (ctrl-tab), and the overview up (⌘⇧\).
    pub switch_slide: Option<crate::switcher::SwitchSlide>,
    pub overview: Option<crate::switcher::Overview>,
    /// The sidebar's session row under the pointer: its × shows, and its
    /// session's card stands beside it.
    pub sidebar_hover: Option<crate::pool::TabId>,
    /// B1 is down on this session's row in the sidebar
    /// (`sidebar::SessionDrag`): picked up, it follows the pointer; let
    /// go where it went down, the session is shown.
    pub session_drag: Option<crate::sidebar::SessionDrag>,
    /// The sidebar's host row under the pointer (its place in the list).
    pub host_hover: Option<usize>,
    /// The sessions not shown as the sidebar last read them from their
    /// replicas, each with what told that state of it from the next: its
    /// row's mark, and its windows that wait (`other_sessions`).
    pub others_seen: std::cell::RefCell<HashMap<crate::pool::TabId, (u64, (Option<crate::activity::Look>, std::rc::Rc<Vec<crate::sidebar::WinRow>>))>>,
    /// The sidebar's window row under the pointer, and since when: its ×
    /// shows, and its card once the pointer has rested.
    pub win_hover: Option<WindowId>,
    /// A window closed from its row in the sidebar's list, and when: its
    /// going moves no mouse (`take_warp`) -- the pointer is on the list,
    /// where the next row is, and not in the windows.
    pub closed_from_list: Option<(WindowId, std::time::Instant)>,
    pub win_hover_since: std::time::Instant,
    /// Where each session's row was drawn in the sidebar, and each
    /// window's.
    pub sidebar_rows: std::rc::Rc<std::cell::RefCell<HashMap<crate::pool::TabId, gpui::Bounds<Pixels>>>>,
    pub win_rows: std::rc::Rc<std::cell::RefCell<HashMap<WindowId, gpui::Bounds<Pixels>>>>,
    /// Errors just written, shown as toasts by their columns.
    pub toasts: Vec<crate::toasts::Toast>,
    /// Where the toasts were drawn last: a click anywhere else puts
    /// them away.
    pub toasts_at: std::rc::Rc<std::cell::RefCell<Vec<gpui::Bounds<Pixels>>>>,
    /// Each diagnostic window's text as this client last saw it: what is
    /// new against it is a toast (`diagnostic_news`).
    pub diag_seen: std::collections::HashMap<WindowId, String>,
    /// The diagnostic windows there at the start have been seen.
    pub diag_primed: bool,
    /// Windows on their way to where the tiling put them.
    pub glide: crate::glide::Glide,
    /// ^F's list under the caret (`completion.rs`), and the candidates
    /// that came in for it, to be shown.
    pub completion: Option<crate::completion::Completion>,
    pub candidates: Vec<apex_server::proto::Candidates>,
    /// ⌘P: the palette of commands to run.
    pub commands: Option<crate::commands::Commands>,
    /// A web window's address being typed in its header.
    pub url_edit: Option<crate::webbar::UrlEdit>,
    /// The title bar's session name being typed, and its sessions
    /// dropped down (`titlebar.rs`).
    pub session_edit: Option<crate::titlebar::SessionEdit>,
    /// ⌘O's panel (`quickopen.rs`), and the last listing asked for.
    pub quick: Option<crate::quickopen::QuickOpen>,
    pub next_find: u64,
    /// A bunny is drawn in an empty column (`bunny.rs`): the mouse
    /// moving draws again, for her eyes.
    pub bunnies: bool,
    /// A tag's path or label being typed (`tagedit.rs`).
    pub tag_edit: Option<crate::tagedit::TagEdit>,
    /// The picker under a tag's path, and a click on the path waiting to
    /// be a double-click before it comes down.
    pub picker: Option<crate::tagedit::Picker>,
    /// The folders under a crumb of the title bar's directory (`cwdbar.rs`).
    pub cwd_picker: Option<crate::cwdbar::CwdPicker>,
    /// A web window's address clicked: its history and the way up, down
    /// under it (`webbar`).
    pub web_picker: Option<crate::webbar::WebPicker>,
    pub picker_due: Option<(WindowId, Atom, std::time::Instant)>,
    /// The window whose path's picker a click just brought down, and
    /// when: a second click on its tag soon after is a double-click.
    pub picker_opened: Option<(WindowId, std::time::Instant, Atom)>,
    /// A verb in a tag's head pressed: it runs if the button comes up on it.
    pub atom_down: Option<(WindowId, Atom, MouseButton)>,
    /// B1 pressed on a folder of a tag's path or its name, and still
    /// held: B2 now is the 1-2 chord, which snarfs the path to there.
    pub head_b1: Option<(WindowId, Atom)>,
    /// B2 with B1 held on a tag's path has snarfed it, and B1 is still
    /// down: B3 now is the end of 1-2-3, which only copies (`chord`).
    pub head_snarfed: bool,
    /// B2 pressed on a folder of a tag's path or its name, and still
    /// held: the path runs if it comes up on the path (`release_head`),
    /// with the selection after it if B1 went down meanwhile.
    pub head_b2: Option<(WindowId, Atom)>,
    /// The window whose path B2 just ran: drawn swept a moment more, as
    /// `ran` draws text.
    pub head_ran: Option<(WindowId, std::time::Instant)>,
    /// The terminals whose host has been asked for a reference (`addr`),
    /// each until its answer comes.
    pub addr_asked: Vec<WindowId>,
    /// The process pill the pointer is on, and where it is drawn: its
    /// card goes under it (`procs.rs`).
    pub proc_hover: Option<(apex_core::Seq, gpui::Bounds<Pixels>)>,
    /// Where the title bar's parts were drawn (`titlefit`), and what of
    /// it is fanned out under the pointer.
    pub title_marks: std::rc::Rc<std::cell::RefCell<crate::titlefit::Marks>>,
    pub title_fan: Option<crate::titlefit::Fan>,
    pub session_menu: bool,
    /// Every known host and its sessions, for the sidebar: as last seen,
    /// then as each host answers (`sidebar_refresh`), and when it was
    /// last asked.
    pub sidebar_hosts: Vec<(crate::shell::Host, crate::shell::Loading)>,
    pub sidebar_asked: Option<std::time::Instant>,
    /// Blank web windows already given their address field.
    pub url_asked: std::collections::HashSet<WindowId>,
    /// Measured by the tag elements each frame: wrapped lines, trailing newline.
    pub tag_need: HashMap<ViewId, (usize, bool)>,
    /// How far the top row and the column tags, which do not wrap, are
    /// scrolled across: kept so that their caret shows.
    pub tag_scroll: HashMap<ViewId, f32>,
    /// The tab shown has nothing of its own yet -- its link is being
    /// made, or could not be -- and the window is a blank page saying
    /// this instead of acme. Tabs are the app's own state: the link
    /// goes on coming whether or not the window is on it.
    pub waiting: Option<String>,
    /// `Exit`: the next frame closes this window.
    pub close_requested: bool,
    /// The terminal under the pointer, and whether the app is in front:
    /// the terminal with the keyboard, in acme's model, told of focus
    /// gained and lost (`TermFocus`) as either changes.
    term_under_pointer: Option<TermId>,
    app_active: bool,
    /// The session shown is over (ended here or under us): the window
    /// moves to the session parked last, or closes when there is none.
    pub leave_requested: bool,
    pending: Option<Pending>,
    /// The title last given to the OS window.
    pub title_shown: String,
    /// The link to the daemon is up (a socket, or a provider's bridge).
    pub connected: bool,
    /// A selection in a terminal, client-side: the window, and two
    /// positions (column, history line), the end exclusive.
    pub term_sel: Option<(WindowId, (usize, u64), (usize, u64))>,
    /// Texts for the clipboard (OSC 52, a tool's snarf, a terminal copy
    /// this UI asked for), to be written once there is a context to
    /// write with.
    pub(crate) clips: Vec<String>,
    /// A B2/B3 sweep in a terminal, shown in the button's colour.
    pub term_hl: Option<(WindowId, MouseButton, (usize, u64), (usize, u64))>,
    /// What B2 ran in a terminal, just let go (`ran`'s, for its cells).
    pub term_ran: Option<(WindowId, (usize, u64), (usize, u64), std::time::Instant)>,
    /// The window is full screen: no title bar, acme's area from the top.
    pub fullscreen: bool,
    /// In apex's own full screen (`fullscreen`): the band at the top of
    /// its screen the bar takes, when the screen has a notch; and the
    /// window's frame before, to come back to.
    pub band: Option<crate::fullscreen::Band>,
    pub full_restore: Option<gpui::Bounds<Pixels>>,
    /// Another app took the front with this window in apex's full
    /// screen, which it is to leave (`theme::full_in_front`): left on
    /// the timer, once that app is in front (`full_leave_tick`).
    pub full_leave: bool,
    /// The strip (a column put away) whose slice is out, by the pointer on
    /// it, and when the pointer left it and its slice (`strips.rs`).
    pub strip_open: Option<ColumnId>,
    pub strip_leaving: Option<std::time::Instant>,
    /// The stash in the title bar, fanned out under the pointer.
    pub shelf: crate::shelf::Shelf,
    /// Whether AppKit's title bar container is hidden (full screen).
    pub native_bar_hidden: bool,
    /// Positions to bring on screen (new errors text), by view.
    pub(crate) show_at: HashMap<ViewId, (usize, usize)>,
    /// Windows held while what was dropped on them goes to the host
    /// (`drops`): their keys thrown away, Escape stopping it.
    pub(crate) held: HashMap<WindowId, crate::drops::Held>,
    /// Something was dropped here: the cursor the drag left is put right
    /// once the window is active (`dragdata::cursor_again`).
    pub(crate) dropped: bool,
    /// A place to go once its file is open (asked of the server).
    pub pending_goto: Option<Loc>,
    /// The place pending is a file's in a session just switched to: not
    /// open there, it is to be opened once the session is up.
    pending_open: bool,
    /// A notification in a tab still attaching (⌘J): taken once it is
    /// here and its window with it.
    pending_note: Option<WindowId>,
    /// A place in another session to go to: the next render switches.
    pub pending_switch: Option<Loc>,
    /// What the Mac handed the app to open (`opens`), kept until this
    /// window has a session up to open it in.
    pub opens: crate::opens::Waiting,
    /// A page reported a cursor: apply it on the next tick.
    page_cursor_now: bool,
    /// The app's shortcuts a page passed on (`WebEvent::Key`): the next
    /// render dispatches them.
    pub page_keys: Vec<gpui::Keystroke>,
    /// The windows' menu (⌘⇧A) or the finder across the tabs (⌘⇧O),
    /// when open.
    pub finder: Option<crate::finder::Finder>,
    /// Pages' outlines as the finder parsed them from their HTML, by buffer, with
    /// the version they were parsed at: a page not shown has no outline
    /// from the page itself.
    /// The windows as of the last look, to notice closings.
    pub closings: crate::finder::Closings,
    /// The session's windows by when the keys were last in them, the
    /// latest first: the order the sidebar's menu lists them in.
    pub win_recent: Vec<WindowId>,
    /// A new window with the picker open and nothing attached yet: it
    /// closes if the picker is dismissed, and is not remembered.
    /// The tools menu while B4 is held.
    pub menu: Option<menu::Menu>,
    /// When the menu opened: it fades in from then.
    pub menu_opened: Option<std::time::Instant>,
    /// The menu just let go, as it goes: when, and whether an item was
    /// chosen (what was run blinks, then the menu fades out; a place
    /// gone to only fades, and sooner).
    pub menu_closing: Option<(menu::Menu, std::time::Instant, bool)>,
    /// What the menu ran last: it opens on that item.
    menu_last: Option<String>,
    /// The last chosen that is no hit list's: what it opens on when
    /// there is no list any more.
    menu_verb: Option<String>,
    /// The tabs as the strip last drew them -- which they are, which
    /// want the user, and what each is doing (`tabs_tick`).
    tabs_shown: Vec<(TabId, String, bool, Option<String>)>,
    /// The sessions' windows' statuses as the sidebar last drew them, and
    /// the minute it was then (their ages counted in minutes).
    statuses_shown: (u64, Vec<(TabId, WindowId, String)>),
    /// The sidebar button's badge as last drawn (`other_badge`).
    pub badge_shown: Option<(TabId, WindowId, Option<crate::activity::Tone>)>,
    /// Bodies scrolled by the trackpad, as a native view scrolls: by the
    /// pixel between whole lines, and past either end. Only this client's;
    /// the origin line is what the session has.
    smooth: HashMap<ViewId, Smooth>,
    /// When each body was last scrolled by the trackpad.
    wheel_at: HashMap<ViewId, std::time::Instant>,
    /// The spring pulling overscrolled bodies back is running.
    springing: bool,
    /// What the keys act on (`subject::decide`), as `settle` last found
    /// it: the ring and the carets are drawn from this, and every key
    /// and command asks it, so what is ringed is what acts.
    pub(crate) subject: Subject,
    /// The notification the active window had when it became active, by
    /// the entry that raised it: it was there first, and stays.
    entered: Option<apex_core::Seq>,
    /// Notifications that came to the active window, dismissed as they
    /// came and never drawn, until the dismissal comes back.
    suppressed: std::collections::HashSet<apex_core::Seq>,
    /// Snarfouts waiting for a terminal's text: (ask id, terminal).
    /// Snarfout's asks waiting for a terminal's text: the ask, the
    /// terminal, and its place in the order asked (`read_seq`).
    snarfouts: Vec<(u64, TermId, u64)>,
    /// A command's text asked of a terminal (`runs`), and the count both
    /// these and Snarfout's asks take their order from: a terminal's
    /// text comes back in the order asked.
    pub run_reads: Vec<crate::runs::RunRead>,
    pub read_seq: u64,
    /// B1 held from a command's dot (`runs::RunDot`): its window and
    /// entry, for B2's chord; and whether that chord was made.
    pub dot_held: Option<(FaceRef, usize)>,
    pub dot_chorded: bool,
    /// Previews of remote files waiting for their first bytes.
    previews: Vec<Previewing>,
    /// Remote files being previewed: subscribed, their copies kept current.
    live: std::collections::HashMap<String, Live>,
    /// How long the daemon's last answer to a ping took (the link's
    /// watch is the pool's: `watch`, `standing::link_tick`).
    pub ping_ms: Option<u64>,
    /// The link said it is gone (not just quiet): offline, not stalled.
    pub link_closed: bool,
    /// When a lost link is next attached again by itself (`standing`).
    pub retry: Option<crate::standing::Retry>,
    /// The countdown to it as last drawn ("in 4 s"): drawn again only
    /// when that changes.
    pub retry_shown: Option<String>,
    /// Reconnect asked while edits are still on their way: the banner
    /// asks whether to drop them.
    pub confirm_drop: bool,
    /// What a reconnect dropped, said for a while.
    pub lost_note: Option<(String, std::time::Instant)>,
    /// Typing while watching, when: the banner flashes.
    pub fence_flash: Option<std::time::Instant>,
    /// The standing chip's card is open.
    pub standing_card: bool,
    /// Links asked of their pages' owners, by the question's id: the
    /// page, and where the link was going.
    pub page_asks: HashMap<u64, (FaceRef, String)>,
    /// The source line each page last said is at its top (`Scrolled`).
    pub page_lines: HashMap<FaceRef, (u32, bool)>,
    /// A remote daemon is being restarted for this window: the page
    /// says so, with nothing to press meanwhile.
    pub restarting: bool,
    /// Opened on no session, nothing reopened (`shell::reopen_refused`):
    /// the page says why while the picker chooses one.
    pub choosing: bool,
    /// The frame after a layout change has the geometry the warp needs.
    warp_wait: bool,
    /// acme's savemouse/restoremouse: the window whose creation moved the
    /// mouse, and where it was.
    mouse_saved: Option<(WindowId, Point<Pixels>)>,
    /// Where the pointer was put by a warp, until the next real mouse event.
    pointer: Option<Point<Pixels>>,
    pub(crate) last_mouse: Point<Pixels>,
    pub focus: FocusHandle,
    pub layouts: HashMap<ViewId, TextLayout>,
    pub term_layouts: HashMap<WindowId, TermLayout>,
    /// Where each page's scrollbar was drawn this frame, beside its view.
    pub web_bars: HashMap<FaceRef, Bounds<Pixels>>,
    /// Where each web window's header was drawn this frame, in its tag's
    /// place (`web_header`): no tag's text is laid out there to say whose
    /// it is.
    pub web_heads: HashMap<WindowId, Bounds<Pixels>>,
    /// Where each window's status's pill was drawn this frame: a click on
    /// it clears the status (`clear_status`).
    pub status_pills: std::rc::Rc<std::cell::RefCell<HashMap<WindowId, Bounds<Pixels>>>>,
    /// The native views of web windows (WEB.md §2).
    pub webs: Webs,
    pub hl: Option<(ViewId, usize, usize, HlKind)>,
    /// What B2 ran, just let go: drawn a moment more as B2's sweep, as
    /// the B4 menu's choice is -- on, a blink, then fading (`RAN`) -- so
    /// that it is seen that it ran, and what.
    pub ran: Option<(ViewId, usize, usize, std::time::Instant)>,
    /// What was just copied, and when: a band of light crosses it
    /// (`shimmer`, `copied_at`).
    pub copied: Option<crate::shimmer::Copied>,
    /// The tag, column tag or top row the pointer is on.
    pub hover_view: Option<ViewId>,
    /// The scroller lane the pointer is in: a text's, or a terminal's or
    /// page's (by its window's body).
    lane_hover: Option<ViewId>,
    /// A window's outline out beside its scrollbar (`outline`): the
    /// scrub list, or the whole of it.
    pub outline: crate::outline::Outline,
    /// Each window's outline as its lane draws it, kept
    /// (`lane_marks`): made when the outline changes, not at a frame.
    pub outline_kept: std::collections::HashMap<FaceRef, crate::outline::Kept>,
    /// Each scrollbar's last position and when it last moved: its bar is
    /// in the full ink while it moves (`lane::in_use`).
    scroll_pos: HashMap<ViewId, u64>,
    scrolled_at: HashMap<ViewId, std::time::Instant>,
    /// ⌘ or ⌥ held over text: what a click would take there.
    pub hint: Option<(ViewId, usize, usize, HlKind)>,
    /// The same over a terminal's screen, which is no text with offsets.
    pub term_hint: Option<TermHint>,
    /// What a click on the hint would do, in a few words, when that is
    /// more than the plain thing (a Look, a command run): drawn by the
    /// pill (`hint_says_element`) unless the pointer's badge says it.
    /// For B3 the host says, asked as the pill comes (`hint_ask`) and
    /// filled in when it answers.
    pub hint_says: Option<String>,
    /// And as a badge on the pointer's hand: where the click opens or
    /// goes to (`hint_pointer`). The host's answer, with the words.
    pub hint_badge: Option<Badge>,
    /// The badge the pointer wore in the last frame, to know when it
    /// comes or changes: the cursor is set then, not at the next move.
    hint_wore: Option<Badge>,
    /// The room each window's input strip takes at its body's foot, the
    /// margins round it with it, as this frame's render laid it out: what
    /// a document keeps clear after its last line (`DocSrc::under`).
    pub strip_room: HashMap<WindowId, f32>,
    /// The documents scrolled up from an end they follow, as of the last
    /// frame, and whether more has come to each since (`note_ends`).
    ends_up: HashMap<FaceRef, bool>,
    /// How long each such document's text was when its end was last in
    /// sight.
    end_seen: HashMap<FaceRef, usize>,
    /// What the host has been asked and has not yet answered, in the
    /// order asked (its answers come in that order, and say nothing of
    /// which they are): the text each was for.
    hint_asked: std::collections::VecDeque<HintKey>,
    /// What it said of each, kept while the text is as it was.
    hint_known: HashMap<HintKey, (Option<String>, Option<Badge>)>,
    /// Where the words go: under the hint's first rune, as the last
    /// frame laid it out, and its line's height.
    hint_at: Option<(Point<Pixels>, Pixels)>,
    mouse: Mouse,
    /// Which B1 autoscroll's timer is the live one: a loop started
    /// before it stops at its next tick, so recrossing the edge
    /// does not leave two scrolling at once. (Not in `Mouse`,
    /// which is reset while a loop may be running.)
    autoscroll_gen: u64,
    pub(crate) want_visible: HashSet<ViewId>,
    typed_start: HashMap<ViewId, usize>,
    /// acme's `iq1`: where the last typing in each view ended, shifted
    /// by a program's output before it; Home and End go back to it.
    iq1: HashMap<ViewId, usize>,
}

/// acme's `isalnum` (text.c): anything but space, controls and ASCII
/// punctuation (so `_` counts).
/// Where ⌥← takes the caret from `i`: back over what is not a word's,
/// then to that word's start.
fn word_back(t: &Text, i: usize) -> usize {
    let mut i = i.min(t.len());
    while i > 0 && !is_alnum(t.char_at(i - 1)) {
        i -= 1;
    }
    while i > 0 && is_alnum(t.char_at(i - 1)) {
        i -= 1;
    }
    i
}

/// Where ⌥→ takes it: on over what is not a word's, then to that word's
/// end.
fn word_ahead(t: &Text, i: usize) -> usize {
    let n = t.len();
    let mut i = i.min(n);
    while i < n && !is_alnum(t.char_at(i)) {
        i += 1;
    }
    while i < n && is_alnum(t.char_at(i)) {
        i += 1;
    }
    i
}

fn is_alnum(c: char) -> bool {
    let u = c as u32;
    u > 0x20 && !(0x7F..=0xA0).contains(&u) && !".!\"#$%&'()*+,-./:;<=>?@[\\]^`{|}~".contains(c)
}
/// acme's `isfilec` (look.c): alnum, and `.-+/:@`; and `~`, as apex-core's
/// (`expand::isfilec`): `~/x` is a name, which plumbing expands.
pub(crate) fn is_file_char(c: char) -> bool {
    is_alnum(c) || ".-+/:@~".contains(c)
}
pub(crate) fn is_exec_char(c: char) -> bool {
    is_file_char(c) || "<|>".contains(c)
}

/// What B2 ran, on the B4 menu's clock (`main.rs`): shown, off for a
/// blink, shown again, then fading out; how strongly it is drawn so long
/// after, 0 while blinked off, and None once it is gone.
pub const RAN: (f32, f32, f32, f32) = (30., 60., 90., 210.);

/// The button a press means, plan9port's mapping for laptops: option-click
/// is B2, command-click B3, shift-click B4 (the tools menu). Elements that
/// take their own presses (the outline's rows, a command's dot in a list)
/// ask it too, or a laptop has only B1 there.
pub(crate) fn laptop_button(e: &MouseDownEvent) -> MouseButton {
    if e.button != MouseButton::Left {
        return e.button;
    }
    if e.modifiers.alt {
        MouseButton::Middle
    } else if e.modifiers.platform {
        MouseButton::Right
    } else if e.modifiers.shift {
        MouseButton::Navigate(gpui::NavigationDirection::Back)
    } else {
        MouseButton::Left
    }
}

pub(crate) fn ran_fade(since: std::time::Duration) -> Option<f32> {
    let ms = since.as_secs_f32() * 1000.;
    let (off, on, fade, gone) = RAN;
    match ms {
        ms if ms >= gone => None,
        ms if ms >= fade => Some(1. - (ms - fade) / (gone - fade)),
        ms if ms >= off && ms < on => Some(0.),
        _ => Some(1.),
    }
}

/// Expand outward from `i` over runes satisfying `pred`.
/// What B3 at `i` takes with nothing swept: a place's address whole
/// (`apex://…`, which has runes a file's name has not), else the run of
/// a file name's runes -- as the host reads it from the same place.
fn look_range(t: &Text, i: usize) -> (usize, usize) {
    let n = t.line_of(i.min(t.len()));
    if let Some((s, e)) = t.line_range(n) {
        let line: Vec<char> = t.slice(s, e).chars().collect();
        if let Some((a, z)) = apex_server::address_at(&line, i.saturating_sub(s)) {
            return (s + a, s + z);
        }
    }
    expand(t, i, is_file_char)
}

fn expand(t: &Text, i: usize, pred: impl Fn(char) -> bool) -> (usize, usize) {
    let n = t.len();
    let i = i.min(n);
    let mut a = i;
    while a > 0 && pred(t.char_at(a - 1)) {
        a -= 1;
    }
    let mut b = i;
    while b < n && pred(t.char_at(b)) {
        b += 1;
    }
    (a, b)
}



impl Acme {
    /// A session with the server in-process.
    pub fn new(cx: &mut Context<Self>, files: Vec<String>) -> (Acme, futures::channel::mpsc::UnboundedReceiver<ServerEvent>) {
        let mut log = Log::new();
        let (a, _) = log.attach(AttachmentKind::Ui, "apex");
        let mut node = Node::new(a);
        node.catch_up(&log).expect("fresh log");
        let col = node.init_session(&mut log).expect("init session");
        let (mut server, rx) = Server::new(&log);
        // (files' bytes in the app's own store: the host is this process)
        server.blobs = crate::hostfiles::store();
        server.install_default_rules(&mut log);
        node.catch_up(&log).expect("rules");
        let cwd = server.cwd.clone();
        let names: Vec<&str> = if files.is_empty() { vec!["."] } else { files.iter().map(|s| s.as_str()).collect() };
        for f in names {
            match server.open_file(col, None, &cwd, f, None) {
                Ok(p) => {
                    perform(&mut node, &mut log, vec![p]);
                }
                Err(e) => {
                    let _ = node.errors(&mut log, Some(&cwd.to_string_lossy()), &format!("{e}\n"));
                }
            }
        }
        (Self::over(cx, log, node, Backend::Local(server), "local"), rx)
    }

    /// Attach to the session at `url`: this machine's daemon (started if
    /// it must be) or a destination through its provider. `wake` is
    /// called from the reader thread when there is something to poll.
    pub fn attach(cx: &mut Context<Self>, url: &SessionUrl, files: Vec<String>, wake: Wake) -> std::io::Result<Acme> {
        let tab = Pool::open(cx, url);
        // parked here (a window closed on it, say): shown at once
        if let Some(p) = Pool::take(cx, tab) {
            let mut acme = Self::from_parked(cx, tab, p, wake.clone());
            acme.open_initial(acme.node.state.layout.cols.first().map(|c| c.id).unwrap_or(ColumnId(0)), files);
            return Ok(acme);
        }
        let (link, mut log, mut node, target) = Self::connect_targeted(url, wake.clone())?;
        // files given open in the last column, as acme's do
        let col = match node.state.layout.cols.last() {
            Some(c) => c.id,
            None => node.init_session(&mut log).map_err(std::io::Error::other)?,
        };
        let url = &identified(url, &node);
        let mut acme = Self::over(cx, log, node, Backend::Remote(link), &url.session);
        acme.socket = Some(apex_server::daemon::default_socket());
        acme.url = url.clone();
        acme.tab = tab;
        acme.wake = Some(wake);
        acme.wake_target = Some(target);
        crate::shell::note_recent(url);
        Pool::note_open(cx, tab, url);
        acme.open_initial(col, files);
        Ok(acme)
    }

    /// A window on a parked session: its state as it was left, its wake
    /// pointed here.
    fn from_parked(cx: &mut Context<Self>, tab: TabId, p: Parked, wake: Wake) -> Acme {
        p.target.set(wake.clone());
        let mut acme = Self::over(cx, p.log, p.node, Backend::Remote(p.link), &p.url.session);
        acme.socket = Some(apex_server::daemon::default_socket());
        acme.url = p.url.clone();
        acme.tab = tab;
        acme.wake = Some(wake);
        acme.wake_target = Some(p.target);
        acme.previews = p.previews;
        acme.live = p.live;
        acme.snarfouts = p.snarfouts;
        acme.pending_goto = p.pending_goto;
        crate::shell::note_recent(&acme.url.clone());
        Pool::note_open(cx, tab, &acme.url.clone());
        acme
    }

    /// Take this window's session off it, still attached, for the pool:
    /// what a switch or a close does. The window is left on nothing (a
    /// blank in-process log) until it shows something else. None when
    /// there is no link to keep.
    pub fn park(&mut self) -> Option<Parked> {
        self.leave_session_ui();
        if !matches!(self.backend, Backend::Remote(_)) || !self.connected {
            return None;
        }
        let target = self.wake_target.take()?;
        // a blank stand-in, as an offline window has
        let mut log = Log::new();
        let (a, _) = log.attach(AttachmentKind::Ui, "apex");
        let mut node = Node::new(a);
        let _ = node.catch_up(&log);
        let _ = node.init_session(&mut log);
        let (server, _rx) = Server::new(&log);
        let Backend::Remote(link) = std::mem::replace(&mut self.backend, Backend::Local(server)) else { unreachable!() };
        let log = std::mem::replace(&mut self.log, log);
        let node = std::mem::replace(&mut self.node, node);
        self.connected = false;
        self.webs = Webs::new(None, None);
        self.layouts.clear();
        self.term_layouts.clear();
        self.web_bars.clear();
        self.web_heads.clear();
        self.hl = None;
        self.mouse = Mouse::default();
        self.want_visible.clear();
        self.typed_start.clear();
        // the toasts are its, and go; what it had seen goes with it
        self.toasts.clear();
        self.pulled.clear();
        let seen = crate::pool::Seen { diag: std::mem::take(&mut self.diag_seen), noted: std::mem::take(&mut self.noted) };
        self.diag_primed = false;
        Some(Parked {
            link,
            log,
            node,
            url: self.url.clone(),
            target,
            previews: std::mem::take(&mut self.previews),
            live: std::mem::take(&mut self.live),
            snarfouts: std::mem::take(&mut self.snarfouts),
            pending_goto: self.pending_goto.take(),
            parked_at: std::time::Instant::now(),
            seen: Some(seen),
        })
    }

    /// The session at `url` has been ended: it is nowhere to go any
    /// more, at once -- not a recent session, not among those its host
    /// last said it had (here, and in what is kept of that), which
    /// would leave it in the sidebar as one to open until the host was
    /// next asked. The host is asked again, for what it has now.
    pub(crate) fn session_ended(&mut self, url: &SessionUrl, cx: &mut Context<Self>) {
        use crate::shell::{Host, Loading};
        let same = |a: &SessionUrl| a.provider == url.provider && a.arg == url.arg && a.session == url.session;
        crate::shell::write_recent(&crate::shell::recent().into_iter().filter(|u| !same(u)).collect::<Vec<_>>());
        let host = Host::of(url);
        if let Some((h, l)) = self.sidebar_hosts.iter_mut().find(|(h, _)| *h == host) {
            let left: Vec<_> = l.sessions().iter().filter(|s| !same(&h.url_of(s))).cloned().collect();
            crate::shell::note_sessions(h, &left);
            *l = Loading::Seeded(left);
        }
        self.sidebar_refresh(cx);
        cx.notify();
    }

    /// `End`: end this window's session on its host, off the UI thread,
    /// then close the window; a refusal (unsaved windows) is reported.
    fn end_session(&mut self, force: bool, cx: &mut Context<Self>) {
        let Backend::Remote(_) = &self.backend else {
            self.notice("End: an in-process session has no daemon to end\n");
            return;
        };
        let url = self.url.clone();
        let socket = apex_server::daemon::default_socket();
        let ending = cx.background_executor().spawn(async move {
            if url.is_local() {
                apex_server::remote::end_session(&socket, url.session_ref(), force).map_err(|e| e.to_string())
            } else {
                let dest = url.dest().unwrap_or_default();
                let f = if force { " -f" } else { "" };
                apex_server::providers::run(&dest, &format!("{} end-session{f} {}", apex_server::providers::REMOTE_BIN, url.session_ref()), None).map(|_| ()).map_err(|e| e.to_string())
            }
        });
        let url = self.url.clone();
        cx.spawn(async move |this, cx| {
            let r = ending.await;
            let _ = cx.update(|cx| {
                let _ = this.update(cx, |acme, cx| {
                    if r.is_ok() {
                        acme.session_ended(&url, cx);
                    }
                    match r {
                        Ok(()) if acme.url == url => {
                            crate::shell::log_line(&format!("ended {url}: leaving it"));
                            acme.connected = false; // nothing to park
                            acme.leave_requested = true;
                        }
                        Ok(()) => {}
                        Err(e) => acme.notice(&format!("End: {e}\n")),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    /// Park this window's session in the pool (the window is closing).
    pub fn park_into_pool(&mut self, cx: &mut gpui::App) {
        // (a link that is not up is not parked: `switch_to`)
        if !self.connected {
            self.keep_unsent(cx);
        }
        if let Some(p) = self.park() {
            Pool::park(cx, self.tab, p);
        }
    }

    /// The session shown is over: its tab goes, and the window shows the
    /// session parked last, or closes when no other is connected.
    pub fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_requested = false;
        let (gone, tab) = (self.url.clone(), self.tab);
        let next = self.next_tab(cx);
        Pool::let_go(cx, tab);
        match next {
            Some(prev) => {
                crate::shell::log_line(&format!("{gone} over: the window shows {prev}"));
                self.switch_to(prev, window, cx);
            }
            None => {
                crate::shell::log_line(&format!("{gone} over, nothing else connected: closing the window"));
                self.close_now(cx);
            }
        }
    }

    /// Close this window now: the session parked, the window gone, without
    /// waiting for a frame (a window nobody can see never draws one).
    pub fn close_now(&mut self, cx: &mut Context<Self>) {
        self.park_into_pool(cx);
        let mine = cx.entity_id();
        cx.defer(move |cx| {
            for h in cx.windows() {
                if let Some(h) = h.downcast::<Acme>() {
                    let _ = h.update(cx, |_, window, cx| {
                        if cx.entity_id() == mine {
                            window.remove_window();
                        }
                    });
                }
            }
        });
    }

    /// Show the session at `url` in this window: parked, it is back at
    /// once; local, it is attached now; elsewhere, the window says it is
    /// attaching and the attach comes back from a thread. What this
    /// window showed is parked first.
    /// The current tab's ×: this session let go (its link closes, its
    /// tab goes), the window showing the session parked most recently.
    pub fn close_current_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let leaving = self.tab;
        match self.next_tab(cx) {
            Some(prev) => {
                self.switch_to(prev, window, cx);
                Pool::let_go(cx, leaving);
            }
            // the last tab: the window goes with it, as a browser's does
            // (the session stays, parked, for a window asking later)
            None => self.close_requested = true,
        }
        cx.notify();
    }

    /// Where the window goes when the tab it shows is closed or over:
    /// the session parked most recently, else the tab beside this one
    /// (which may be one still coming up, or down -- a tab is a tab).
    fn next_tab(&self, cx: &gpui::App) -> Option<TabId> {
        if let Some(id) = Pool::most_recent(cx).filter(|id| *id != self.tab) {
            return Some(id);
        }
        let tabs = Pool::tabs(cx);
        let at = tabs.iter().position(|t| t.id == self.tab)?;
        tabs.get(at + 1).or_else(|| at.checked_sub(1).and_then(|i| tabs.get(i))).map(|t| t.id)
    }

    /// A place in another session (a Goto or Switch named it): switch
    /// to that session, then land there once it is up. The session is
    /// named by identity; its label is what we knew, or a stub the
    /// attach corrects.
    pub fn switch_for(&mut self, loc: Loc, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = loc.session.clone() else { return };
        if !self.node.elsewhere(&loc) {
            self.goto(Loc { session: None, ..loc });
            return;
        }
        // the session as we know it: by id, a prefix of it, or its label
        // -- on this host first, then on any other the app has seen (an
        // address names a session by its id alone, wherever it is)
        let here = crate::shell::Host::of(&self.url);
        let all = crate::shell::known_sessions();
        let named = |s: &&apex_server::proto::SessionInfo| s.id == id || s.id.starts_with(&id) || s.label == id;
        let known = all.get(&here).and_then(|v| v.iter().find(named)).map(|s| (here.clone(), s.clone())).or_else(|| {
            all.iter().filter(|(h, _)| **h != here).find_map(|(h, v)| v.iter().find(|s| s.id == id || s.id.starts_with(&id)).map(|s| (h.clone(), s.clone())))
        });
        let url = match known {
            Some((host, s)) => host.url_of(&s),
            None if apex_server::providers::valid_label(&id).is_ok() => here.url(&id),
            None => here.url(&id.chars().take(8).collect::<String>()).with_id(&id),
        };
        self.switch_to_url(&url, window, cx);
        if !loc.name.is_empty() {
            // a file not open there yet is opened there, once the session
            // is up (`sync`); a window by its number is only waited for
            self.pending_open = !loc.name.chars().all(|c| c.is_ascii_digit()) && !apex_core::names::parse(&loc.name).is_ok_and(|r| r.is_window());
            self.pending_goto = Some(Loc { session: None, ..loc });
        }
        cx.notify();
    }

    /// A file's place to open in the session this window was just turned
    /// to, once that session is up (`sync`), as an address followed from
    /// another session is.
    pub fn goto_once_up(&mut self, loc: Loc) {
        self.pending_open = true;
        self.pending_goto = Some(loc);
    }

    /// This window has a session up: there is somewhere to open things.
    pub fn session_up(&self) -> bool {
        self.connected && self.waiting.is_none() && !self.node.state.layout.cols.is_empty()
    }

    /// Show the session at `url`: its tab, which is the one the app has
    /// for that session or a new one (`Pool::open` -- the one place a
    /// url becomes a tab).
    pub fn switch_to_url(&mut self, url: &SessionUrl, window: &mut Window, cx: &mut Context<Self>) {
        let id = Pool::open(cx, url);
        self.switch_to(id, window, cx);
    }

    /// Show a tab. Attached already (parked here), it is back at once;
    /// otherwise the window is a blank page saying what is happening
    /// while the pool makes the link. Nothing waits on the UI thread,
    /// and nothing is lost by moving on: the link goes on being made,
    /// and lands in its tab whether or not that tab is the one shown.
    pub fn switch_to(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if id == self.tab && self.connected {
            return;
        }
        // a link that is not up is not parked, and goes: what was typed
        // on it and never confirmed is kept for +Recovered
        if !self.connected {
            self.keep_unsent(cx);
        }
        if let Some(p) = self.park() {
            Pool::park(cx, self.tab, p);
        }
        self.tab = id;
        self.choosing = false;
        // where the user went, connecting or not: ctrl-tab comes back to
        // it (a ctrl-tab walk settles where it ends)
        if self.switcher.is_none() {
            Pool::note_settled(cx, id);
        }
        if let Some(p) = Pool::take(cx, id) {
            self.adopt_parked(p, window);
            Pool::note_open(cx, id, &self.url.clone());
            return;
        }
        let Some(url) = Pool::url_of(cx, id) else { return };
        self.url = url.clone();
        self.session = url.session.clone();
        self.connected = false;
        // a tab already coming up says what it is doing, not what this
        // switch would have said
        let why = match Pool::state(cx, id) {
            crate::pool::State::Coming(why) => why,
            _ => crate::pool::Why::Attaching,
        };
        self.wait(&why.sentence(&url));
        window.set_window_title(&self.current_title());
        Pool::start(cx, id, why, false, Vec::new());
    }

    /// The window has no session to show: the blank page says why. What
    /// is being waited for (or what went wrong) is the only thing on it.
    pub fn wait(&mut self, what: &str) {
        self.waiting = Some(what.to_string());
    }

    /// The link this window was waiting for did not come.
    pub fn wait_failed(&mut self, why: &str) {
        crate::shell::log_line(&format!("{}: {why}", self.url));
        self.connected = false;
        self.waiting = Some(why.to_string());
    }

    /// A parked session back in this window.
    fn adopt_parked(&mut self, p: Parked, window: &mut Window) {
        if let Some(wake) = &self.wake {
            p.target.set(wake.clone());
        }
        self.backend = Backend::Remote(p.link);
        self.connected = true;
        self.link_closed = false;
        self.waiting = None;
        self.log = p.log;
        self.node = p.node;
        self.session = p.url.session.clone();
        self.url = p.url.clone();
        self.wake_target = Some(p.target);
        self.previews = p.previews;
        self.live = p.live;
        self.snarfouts = p.snarfouts;
        self.pending_goto = p.pending_goto;
        // what this window had seen of it, so only what came meanwhile is
        // news; a session never shown here holds none yet
        match p.seen {
            Some(s) => {
                self.diag_seen = s.diag;
                self.noted = s.noted;
                self.diag_primed = true;
            }
            None => self.forget_seen(),
        }
        self.subject = Subject::default();
        self.entered = None;
        self.suppressed.clear();
        self.socket = Some(apex_server::daemon::default_socket());
        self.webs = Webs::new(self.io_plane(), self.wake.clone());
        self.selector = None;
        window.set_window_title(&Self::title(&p.url));
        crate::shell::note_recent(&p.url);
        self.sync();
    }

    /// A mark for an overlay's panel: records the panel's bounds this
    /// frame (`overlay_bounds`), for the holes in the web views. Zero
    /// size, so it takes no clicks.
    pub fn overlay_mark(&self) -> gpui::AnyElement {
        self.overlay_mark_by(px(18.))
    }

    /// An overlay's mark whose hole reaches `margin` past it: the panels'
    /// shadows want room; a card flush against a page wants none, or the
    /// page beside it would show a band of bare paper.
    pub fn overlay_mark_by(&self, margin: Pixels) -> gpui::AnyElement {
        use gpui::prelude::*;
        let rc = self.overlay_bounds.clone();
        gpui::div()
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .child(gpui::canvas(
                move |b, _, _| rc.borrow_mut().push((b, margin)),
                |_, _, _, _| {},
            ).size_full())
            .into_any_element()
    }

    /// A hole in the web views where this element lands (`web_cuts`),
    /// `margin` past it, which is no overlay.
    pub fn web_cut_by(&self, margin: Pixels) -> gpui::AnyElement {
        use gpui::prelude::*;
        let rc = self.web_cuts.clone();
        gpui::div()
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .child(gpui::canvas(move |b, _, _| rc.borrow_mut().push((b, margin)), |_, _, _, _| {}).size_full())
            .into_any_element()
    }

    /// What the daemon must know of this client beyond presentation:
    /// the terminal colours programs are told (the theme's). Sent when
    /// a link is made and again when the theme changes; then the
    /// terminal with the keyboard loses and regains focus, so a program
    /// that asks its colours on focus asks again.
    pub fn send_config(&mut self) {
        if let Backend::Remote(link) = &mut self.backend {
            link.send(&ClientMsg::ClientConfig { term: crate::theme::term_colors() });
            if let (true, Some(t)) = (self.app_active, self.term_under_pointer) {
                link.send(&ClientMsg::TermFocus { term: t, focused: false });
                link.send(&ClientMsg::TermFocus { term: t, focused: true });
            }
        }
    }

    /// The keyboard's terminal, as the pointer and the app's activation
    /// have it: the one that had it is told it lost it, the one that
    /// has it now that it gained it.
    fn term_focus_now(&mut self, under: Option<TermId>, active: bool) {
        let was = if self.app_active { self.term_under_pointer } else { None };
        let now = if active { under } else { None };
        self.term_under_pointer = under;
        self.app_active = active;
        if was == now {
            return;
        }
        if let Backend::Remote(link) = &mut self.backend {
            if let Some(t) = was {
                link.send(&ClientMsg::TermFocus { term: t, focused: false });
            }
            if let Some(t) = now {
                link.send(&ClientMsg::TermFocus { term: t, focused: true });
            }
        }
    }

    /// What this client does for the rules, and the rules it brings: it
    /// can `open` things the way the platform does, and URLs go there.
    /// The rules are its own, gone when it detaches.
    pub(crate) fn arm(link: &mut Link) {
        link.send(&ClientMsg::ClientConfig { term: crate::theme::term_colors() });
        // a PDF's lens `text`: what is read of it (`pdf_text`)
        let text = PlumbRule { says: Vec::new(), start: None, lens: Some("text".into()),
            verb: "Text".into(),
            owner: None,
            unlisted: false,
            tag: false,
            text: None,
            file: Some(r"(?i)\.pdf$".into()),
            kind: Some(WinKind::File),
            isfile: None,
            isdir: None,
            action: RuleAction::Client { verb: "pdftext".into(), args: "$win".into() },
            win: None, to: None,
        };
        link.send(&ClientMsg::RuleAdd { rule: text, priority: -10, mine: true });
        // an SVG's lens `source`: its own text, to write in, the window
        // being the picture it draws (`svg_source`)
        let source = PlumbRule { says: Vec::new(), start: None, lens: Some("source".into()),
            verb: "Source".into(),
            owner: None,
            unlisted: false,
            tag: true,
            text: None,
            file: Some(r"(?i)\.svg$".into()),
            kind: Some(WinKind::File),
            isfile: None,
            isdir: None,
            action: RuleAction::Client { verb: "svgsource".into(), args: "$win".into() },
            win: None, to: None,
        };
        link.send(&ClientMsg::RuleAdd { rule: source, priority: -10, mine: true });
        // and its marks: Highlight and Note in its tag, `notes` its lens
        // on what is written on it (`pdf_mark`, `pdf_notes`)
        for (verb, client, lens, tag) in [("Highlight", "pdfhighlight", None, true), ("Note", "pdfnote", None, true), ("Notes", "pdfnotes", Some("notes"), false)] {
            let rule = PlumbRule { says: Vec::new(), start: None, lens: lens.map(String::from),
                verb: verb.into(),
                owner: None,
                unlisted: false,
                tag,
                text: None,
                file: Some(r"(?i)\.pdf$".into()),
                kind: Some(WinKind::File),
                isfile: None,
                isdir: None,
                action: RuleAction::Client { verb: client.into(), args: "$win".into() },
                win: None, to: None,
            };
            link.send(&ClientMsg::RuleAdd { rule, priority: -10, mine: true });
        }
        let urls = PlumbRule { says: Vec::new(), start: None, lens: None,
            verb: "plumb".into(),
            owner: None,
            unlisted: false,
            tag: false,
            text: Some(r"https?://\S+".into()),
            file: None,
            kind: None,
            isfile: None,
            isdir: None,
            action: RuleAction::Client { verb: "open".into(), args: "$0".into() },
            win: None, to: None,
        };
        link.send(&ClientMsg::RuleAdd { rule: urls, priority: -10, mine: true });
        // Snarfout in terminals and win windows: the last command's
        // output. A win window says it is win's (`Own`); it is not
        // guessed at by the shape of its name
        for (kind, owner) in [(WinKind::Term, None), (WinKind::File, Some("win-.*".to_string()))] {
            let rule = PlumbRule { says: Vec::new(), start: None, lens: None,
                verb: "Snarfout".into(),
                owner,
                unlisted: false,
                tag: false,
                text: None,
                file: None,
                kind: Some(kind),
                isfile: None,
                isdir: None,
                action: RuleAction::Client { verb: "snarfout".into(), args: "$win".into() },
                win: None, to: None,
            };
            link.send(&ClientMsg::RuleAdd { rule, priority: -10, mine: true });
            // and Snarfcmd: the command the pointer is in and its output,
            // copied as its dot copies them (`runs`)
            let rule = PlumbRule { says: Vec::new(), start: None, lens: None,
                verb: "Snarfcmd".into(),
                owner: if kind == WinKind::File { Some("win-.*".to_string()) } else { None },
                unlisted: false,
                tag: false,
                text: None,
                file: None,
                kind: Some(kind),
                isfile: None,
                isdir: None,
                action: RuleAction::Client { verb: "snarfcmd".into(), args: "$win".into() },
                win: None, to: None,
            };
            link.send(&ClientMsg::RuleAdd { rule, priority: -10, mine: true });
        }
    }

    /// `Text` on a PDF: the lens `text`, its text as it is read,
    /// page after page with a form feed between, in a scratch buffer
    /// (DESIGN.md "Files shown as themselves"). Read from the bytes shown
    /// here: a PDF not come yet has none to give.
    /// `Source` in an SVG's window: its own text, seen again, to write
    /// in (`FaceBody::Own`), the picture drawn of it as it changes.
    fn svg_source(&mut self, id: u64, w: WindowId) {
        let on = self.node.state.window(w).is_ok_and(|x| x.faces.iter().any(|f| f.name == "source"));
        let result = if on {
            Ok(Some(w))
        } else {
            let by = self.node.attachment;
            apex_server::proposal::apply(&mut self.node, &mut self.log, Proposal::Face { window: w, by, body: apex_server::proposal::FaceBody::Own, name: "source".into() }).map_err(|e| e.to_string())
        };
        self.sync();
        self.send(ClientMsg::Applied { id, result });
    }

    fn pdf_text(&mut self, id: u64, w: WindowId) {
        let own = FaceRef::from(w);
        let path = self.node.path_of(own);
        let result = match self.medias.borrow().read(&path) {
            None => Err(format!("Text: {path}: not read yet")),
            Some(r) => crate::pdf::text(&r.bytes).ok_or_else(|| format!("Text: {path}: no text to read")),
        };
        let result = result.and_then(|text| {
            let by = self.node.attachment;
            // (named as the PDF is, scratch: what is relative in it is
            // so beside the PDF, and nothing in it is put over the PDF)
            let name = path.clone();
            apex_server::proposal::apply(&mut self.node, &mut self.log, Proposal::Face { window: w, by, body: apex_server::proposal::FaceBody::Scratch { name, text }, name: "text".into() }).map_err(|e| e.to_string())
        });
        self.sync();
        self.send(ClientMsg::Applied { id, result });
    }

    /// `Snarfout`: the last command's output in a terminal (its text read
    /// from the host, scrollback and all) or a win window (its buffer),
    /// found by the transcript heuristic, into the snarf buffer and the
    /// clipboard.
    fn snarfout(&mut self, id: u64, w: WindowId) {
        // (in what the window shows)
        let at = self.node.shown(w);
        match self.node.pane(at).map(|x| x.body).ok_or_else(|| format!("no window {w}")) {
            Ok(Body::Term(t)) => {
                let Some(term) = self.node.state.terms.get(&t) else {
                    self.send(ClientMsg::Applied { id, result: Err("no such terminal".into()) });
                    return;
                };
                let to = term.top + term.rows as u64;
                self.read_seq += 1;
                self.snarfouts.push((id, t, self.read_seq));
                self.send(ClientMsg::TermRead { term: t, from: 0, to });
            }
            Ok(_) => {
                let text = self.view_text(at.view());
                let result = self.snarf_output(&text);
                self.send(ClientMsg::Applied { id, result });
            }
            Err(e) => self.send(ClientMsg::Applied { id, result: Err(e.to_string()) }),
        }
    }

    fn snarf_output(&mut self, transcript: &str) -> Result<Option<WindowId>, String> {
        let Some(out) = apex_core::transcript::last_output(transcript) else { return Err("Snarfout: no earlier prompt to tell the output by".into()) };
        // into the snarf buffer, and the clipboard however the snarf
        // buffer stood
        let _ = self.node.append(&mut self.log, Shard::Layout, Op::Layout(LayoutOp::Snarf { text: out.clone() }));
        self.clips.push(out);
        self.sync();
        Ok(None)
    }


    /// What rules asked this client to do since the last poll: `open`
    /// and `preview`, answered when done. A preview of a remote file
    /// first asks the host for its bytes.
    fn answer_asks(&mut self) {
        let Backend::Remote(link) = &mut self.backend else { return };
        let asks = std::mem::take(&mut link.client_asks);
        let me = link.attachment;
        for (id, verb, args) in asks {
            match verb.as_str() {
                "open" => {
                    let result = client_do("open", &args).map(|_| None);
                    self.send(ClientMsg::Applied { id, result });
                }
                "preview" => {
                    let app = self.preview_app(me, &args);
                    if self.url.is_local() {
                        let result = open_preview(app.as_deref(), Path::new(&args)).map(|_| None);
                        self.send(ClientMsg::Applied { id, result });
                    } else if let Some(live) = self.live.get_mut(&args) {
                        // already previewing: show it again
                        let result = open_preview(app.as_deref(), &live.copy).map(|child| {
                            live.child = child;
                        });
                        self.send(ClientMsg::Applied { id, result: result.map(|_| None) });
                    } else {
                        // the file is on the host: watched, and the copy
                        // shown as it arrives and kept as it changes
                        let p = Previewing::start(id, args.clone(), app, self.io_plane(), self.url.clone(), self.wake.clone());
                        self.previews.push(p);
                    }
                }
                "pdfhighlight" | "pdfnote" => match args.trim().parse::<u64>() {
                    Ok(n) => self.pdf_mark(Some(id), WindowId(n), verb == "pdfnote"),
                    Err(_) => self.send(ClientMsg::Applied { id, result: Err(format!("{verb}: {args}: not a window")) }),
                },
                // Put of a PDF with changes made on it, which only a
                // client can make into bytes: made, sent, and put
                "pdfput" => {
                    let (n, arg) = args.trim().split_once(' ').unwrap_or((args.trim(), ""));
                    match n.parse::<u64>() {
                        Ok(n) => self.pdf_put(WindowId(n), Some(id), arg),
                        Err(_) => self.send(ClientMsg::Applied { id, result: Err(format!("pdfput: {args}: not a window")) }),
                    }
                }
                "pdfnotes" => match args.trim().parse::<u64>() {
                    Ok(n) => self.pdf_notes(Some(id), WindowId(n)),
                    Err(_) => self.send(ClientMsg::Applied { id, result: Err(format!("pdfnotes: {args}: not a window")) }),
                },
                "svgsource" => match args.trim().parse::<u64>() {
                    Ok(n) => self.svg_source(id, WindowId(n)),
                    Err(_) => self.send(ClientMsg::Applied { id, result: Err(format!("svgsource: {args}: not a window")) }),
                },
                "pdftext" => match args.trim().parse::<u64>() {
                    Ok(n) => self.pdf_text(id, WindowId(n)),
                    Err(_) => self.send(ClientMsg::Applied { id, result: Err(format!("pdftext: {args}: not a window")) }),
                },
                "snarfout" => match args.trim().parse::<u64>() {
                    Ok(n) => self.snarfout(id, WindowId(n)),
                    Err(_) => self.send(ClientMsg::Applied { id, result: Err(format!("snarfout: {args}: not a window")) }),
                },
                "snarfcmd" => match args.trim().parse::<u64>() {
                    Ok(n) => self.snarfcmd(id, WindowId(n)),
                    Err(_) => self.send(ClientMsg::Applied { id, result: Err(format!("snarfcmd: {args}: not a window")) }),
                },
                other => {
                    self.send(ClientMsg::Applied { id, result: Err(format!("apex-ui cannot {other}")) });
                }
            }
        }
        // terminals' text read for Snarfout
        let lines: Vec<(TermId, String)> = match &mut self.backend {
            Backend::Remote(link) => std::mem::take(&mut link.term_lines),
            _ => Vec::new(),
        };
        for (t, text) in lines {
            // whoever asked this terminal first: Snarfout, or a command's copy
            let snarf = self.snarfouts.iter().position(|(_, st, _)| *st == t);
            let run = self.run_reads.iter().filter(|r| r.term == t).map(|r| r.seq).min();
            match (snarf, run) {
                (Some(i), r) if r.is_none_or(|r| self.snarfouts[i].2 < r) => {
                    let (id, _, _) = self.snarfouts.remove(i);
                    let result = self.snarf_output(&text);
                    self.send(ClientMsg::Applied { id, result });
                }
                (_, Some(_)) => {
                    self.run_read(t, &text);
                }
                _ => {}
            }
        }
        self.preview_frames();
        self.end_stale_previews();
    }

    /// The previews whose first copy has come (or could not): opened,
    /// and kept from then on by their watch; a refusal answers the ask.
    fn preview_frames(&mut self) {
        // (what comes on a stream no thread waits on any longer -- the
        // tail of a watch let go of -- is no one's)
        if let Backend::Remote(link) = &mut self.backend {
            link.io.clear();
        }
        let mut i = 0;
        while i < self.previews.len() {
            let Some(landed) = self.previews[i].landed.lock().unwrap().take() else {
                i += 1;
                continue;
            };
            let p = self.previews.remove(i);
            let result = landed.and_then(|copy| {
                let child = open_preview(p.app.as_deref(), &copy)?;
                self.live.insert(p.path.clone(), Live { copy, stop: p.stop.clone(), child });
                Ok(())
            });
            if result.is_err() {
                p.stop.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            self.send(ClientMsg::Applied { id: p.id, result: result.map(|_| None) });
        }
    }

    /// A live preview ends with its previewer (Quick Look's process),
    /// with the file's window, or with our lead; its subscription with it.
    fn end_stale_previews(&mut self) {
        let fenced = self.fenced();
        let mut done = Vec::new();
        for (path, live) in self.live.iter_mut() {
            let exited = live.child.as_mut().is_some_and(|c| c.try_wait().map(|s| s.is_some()).unwrap_or(true));
            let window_gone = !self.node.state.buffers.values().any(|b| b.name == *path);
            if exited || window_gone || fenced {
                done.push(path.clone());
            }
        }
        for path in done {
            if let Some(live) = self.live.remove(&path) {
                live.stop.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }

    /// The app that previews `path`, from the settings: this attachment's
    /// then the session's `Preview.EXT`, then `Preview`; none means the
    /// platform's own previewer.
    fn preview_app(&self, me: AttachmentId, path: &str) -> Option<String> {
        let meta = &self.node.state.meta;
        let ext = Path::new(path).extension().map(|e| e.to_string_lossy().to_lowercase());
        ext.and_then(|e| meta.setting(me, &format!("Preview.{e}")).map(String::from)).or_else(|| meta.setting(me, "Preview").map(String::from))
    }

    /// A link to the session at `url`, made if it does not exist, its
    /// wake behind a target that can move: to this window now, to the
    /// pool when the session is parked. The pool makes every link
    /// (`pool::connect`).
    fn connect_targeted(url: &SessionUrl, wake: Wake) -> std::io::Result<(Link, Log, Node, WakeTarget)> {
        crate::pool::connect(url, wake, false, false)
    }

    /// Attach through a command's stdin and stdout (`--via`), armed with
    /// the client's rules as every link is; what the command says on its
    /// stderr is kept, for the failure to say.
    pub fn connect_via(cmd: &str, session: &str, label: &str, wake: Wake) -> std::io::Result<(Link, Log, Node)> {
        let how = apex_server::remote::Attach { session, create: Some(label), name: "apex", kind: AttachmentKind::Ui, wake: Some(wake), lead: false, client: crate::pool::client_id() };
        let (mut link, log, node) = Link::attach_via(cmd, how)?;
        Self::arm(&mut link);
        Ok((link, log, node))
    }

    /// Attach through an arbitrary command (`--via`).
    pub fn attach_via(cx: &mut Context<Self>, cmd: &str, session: &str, files: Vec<String>, wake: Wake) -> std::io::Result<Acme> {
        let (link, mut log, mut node) = Self::connect_via(cmd, session, session, wake.clone())?;
        // files given open in the last column, as acme's do
        let col = match node.state.layout.cols.last() {
            Some(c) => c.id,
            None => node.init_session(&mut log).map_err(std::io::Error::other)?,
        };
        let mut acme = Self::over(cx, log, node, Backend::Remote(link), session);
        acme.socket = Some(apex_server::daemon::default_socket());
        acme.url = SessionUrl { provider: "via".into(), arg: cmd.split_whitespace().nth(1).unwrap_or("?").to_string(), session: session.to_string(), id: None };
        acme.tab = Pool::open(cx, &acme.url.clone());
        acme.wake = Some(wake);
        acme.open_initial(col, files);
        Ok(acme)
    }

    /// Take a fresh link (made by `connect`, on any thread) as this
    /// window's: the second half of `reattach`, and what an attach made
    /// in the background comes back to.
    pub fn adopt(&mut self, link: Link, mut log: Log, mut node: Node, target: WakeTarget, url: &SessionUrl, files: Vec<String>, window: &mut Window) -> std::io::Result<()> {
        // the link was made elsewhere (the pool makes them all): its wake
        // comes here from now on, or nothing would poll it
        if let Some(wake) = &self.wake {
            target.set(wake.clone());
        }
        // another link: what the hints asked on the last is not answered
        // on this one
        self.hint_asked.clear();
        self.hint_known.clear();
        if let Some(old) = self.wake_target.replace(target) {
            drop(old);
        }
        // files given open in the last column, as acme's do
        let col = match node.state.layout.cols.last() {
            Some(c) => c.id,
            None => node.init_session(&mut log).map_err(std::io::Error::other)?,
        };
        self.backend = Backend::Remote(link);
        self.connected = true;
        self.link_closed = false;
        self.waiting = None;
        self.log = log;
        self.node = node;
        let url = &identified(url, &self.node);
        self.session = url.session.clone();
        self.url = url.clone();
        // a window that started offline is one to remember now
        self.socket = Some(apex_server::daemon::default_socket());
        self.layouts.clear();
        self.term_layouts.clear();
        self.web_bars.clear();
        self.web_heads.clear();
        self.webs = Webs::new(self.io_plane(), self.wake.clone());
        self.hl = None;
        self.mouse = Mouse::default();
        self.want_visible.clear();
        self.typed_start.clear();
        self.selector = None;
        // a new attachment: its rules are installed afresh, and previews
        // of the old session are over
        for p in self.previews.drain(..) {
            p.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        for (_, l) in self.live.drain() {
            l.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        // and nothing it holds already is news
        self.forget_seen();
        window.set_window_title(&Self::title(url));
        crate::shell::note_recent(url);
        self.open_initial(col, files);
        Ok(())
    }

    /// Attach to this window's session again: a fresh link and snapshot,
    /// taking the leases back. What acme cannot tell from a stuck link,
    /// the user can.
    /// End this window's link now (the app is quitting): the bridge
    /// behind it goes with it, so the far end sees us leave.
    pub fn close_link(&mut self) {
        if let Backend::Remote(link) = &mut self.backend {
            link.close();
        }
    }

    pub fn reconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.wake.is_none() {
            return; // an in-process session has nothing to reconnect to
        }
        let url = self.url.clone();
        // the link it has (a stuck one, or none) goes; the pool makes
        // another, and the tab says so meanwhile. What was typed on it
        // and never confirmed is kept for +Recovered
        self.keep_unsent(cx);
        if let Some(mut p) = self.park() {
            p.link.close();
        }
        self.connected = false;
        self.wait(&crate::pool::Why::Attaching.sentence(&url));
        window.set_window_title(&self.current_title());
        Pool::start(cx, self.tab, crate::pool::Why::Attaching, false, Vec::new());
    }

    /// What to tell the user when a session could not be attached: the
    /// error, and for a daemon of another build, how to get going again.
    pub fn connect_error(url: &SessionUrl, e: &std::io::Error) -> String {
        if e.kind() == std::io::ErrorKind::Unsupported {
            format!("{}: {e}: Reconnect (⌘⇧R)\n", url.describe())
        } else {
            format!("{}: {e}\n", url.describe())
        }
    }

    /// Rename this window's session on its daemon.
    pub fn rename_session(&mut self, to: &str, window: &mut Window) {
        let from = self.url.session_ref().to_string();
        if to.is_empty() || to == self.session {
            return;
        }
        self.send(ClientMsg::RenameSession { from, to: to.to_string() });
        let old = self.url.clone();
        self.session = to.to_string();
        self.url = self.url.with_session(to);
        window.set_window_title(&Self::title(&self.url));
        crate::shell::renamed_recent(&old, &self.url);
    }

    pub fn title(url: &SessionUrl) -> String {
        format!("{} — apex", url.describe())
    }

    /// The window's title, with the connection and fenced states.
    pub fn current_title(&self) -> String {
        if self.waiting.is_some() {
            format!("{} — attaching — apex", self.url)
        } else if !self.connected {
            format!("{} — disconnected — apex", self.url)
        } else if self.fenced() {
            format!("{} — watching (another client leads) — apex", self.url)
        } else {
            Self::title(&self.url)
        }
    }

    /// Open the files named on the command line; a fresh session with
    /// nothing named shows the working directory, as acme does.
    fn open_initial(&mut self, col: ColumnId, files: Vec<String>) {
        if files.is_empty() && self.node.state.windows.is_empty() {
            self.send(ClientMsg::OpenFile { col, ctx: ExecCtx::Top, name: ".".into() });
        }
        for f in files {
            self.send(ClientMsg::OpenFile { col, ctx: ExecCtx::Top, name: f });
        }
        self.after();
    }


    fn over(cx: &mut Context<Self>, log: Log, node: Node, backend: Backend, session: &str) -> Acme {
        // keys follow the pointer over pages too: a native view keeps the
        // pointer's moves to itself, so the system is asked -- as the
        // pointer comes onto a page or leaves one (`web::crossings`: the
        // keys and the ring go with it at once), and often besides, for
        // what no event says
        let mut crossed = crate::web::crossings();
        cx.spawn(async move |this, cx| loop {
            {
                use futures::StreamExt;
                let tick = cx.background_executor().timer(std::time::Duration::from_millis(100));
                futures::future::select(tick, crossed.next()).await;
                // (one look for however many crossings there were)
                while crossed.try_recv().is_ok() {}
            }
            let alive = cx.update(|cx| {
                let mine = this.entity_id();
                let mut alive = false;
                for h in cx.windows() {
                    if let Some(h) = h.downcast::<Acme>() {
                        let _ = h.update(cx, |acme, window, cx| {
                            if cx.entity_id() == mine {
                                alive = true;
                                // a spinner turning: the working handles. The
                                // page a tab shows while it comes up turns its
                                // own (`paint_spinner`), and one that has
                                // stopped, or never had one, is left alone
                                if acme.web_focus_tick(window) || acme.any_working() {
                                    cx.notify();
                                }
                                // a walk whose key came up where gpui did not
                                // hear it (a page had the keys): ended as the
                                // key coming up ends it
                                let (_, ctrl) = crate::web::modifiers_down();
                                if acme.switcher.is_some() && !ctrl {
                                    acme.switcher_commit(window, cx);
                                }
                                // the cards up: one whose session has
                                // changed drawn again
                                if acme.switcher_refresh(cx) {
                                    cx.notify();
                                }
                                // apex's full screen: the menu bar only for the
                                // pointer at the very top (`fullscreen`)
                                acme.full_leave_tick(window, cx);
                                crate::fullscreen::bars_tick(window, acme.band, acme.app_active);
                                if acme.caret_tick(window) {
                                    cx.notify();
                                }
                                // images dragged in with no file: written
                                // out, and dropped where they landed
                                crate::dragdata::register(window);
                                for (path, at) in crate::dragdata::take(window) {
                                    acme.drop_paths(&[path], at, cx);
                                }
                                // the strips, from where the pointer is, asked
                                // of the system (a page keeps its moves to
                                // itself, and it may have left): resting is
                                // no move
                                if let Some(p) = crate::web::native_mouse(window) {
                                    let held = acme.held_any();
                                    if acme.strip_tick(p, held) {
                                        cx.notify();
                                    }
                                }
                                if acme.tabs_tick(cx) {
                                    cx.notify();
                                }
                                // what finished in the window with the
                                // keys: read, the user being there
                                if acme.attend_finished() {
                                    cx.notify();
                                }
                                // a lost link attached again, a wake noticed
                                if acme.link_tick(window, cx) {
                                    cx.notify();
                                }
                                // toasts go by themselves after a while
                                if !acme.toasts.is_empty() {
                                    cx.notify();
                                }
                            }
                        });
                    }
                }
                crate::attention::tick(cx);
                alive || this.upgrade().is_some()
            });
            if !alive {
                break;
            }
        })
        .detach();
        Acme {
            log,
            node,
            backend,
            session: session.to_string(),
            socket: None,
            url: SessionUrl::local(session),
            tab: TabId(0),
            wake: None,
            wake_target: None,
            selector: None,
            caret_view: None,
            caret_term: None,
            caret_on: true,
            key_mods: Modifiers::default(),
            alt_tap: false,
            shift_anchor: None,
            alt_down: None,
            compose: None,
            caret_glide: None,
            caret_since: std::time::Instant::now(),
            shelf: Default::default(),
            strip_open: None,
            strip_leaving: None,
            native_bar_hidden: false,
            overlay_bounds: Default::default(),
            noted: Default::default(),
            trackpad: Trackpad::Idle,
            chord_at: None,
            looking: None,
            look_ended: None,
            look_key: None,
            look_cache: Default::default(),
            look_ticks: Default::default(),
            term_hit: None,
            doc_cache: Default::default(),
            diff_cache: Default::default(),
            diff_said: Default::default(),
            diff_reads: Default::default(),
            diff_shut: Default::default(),
            doc_open: Default::default(),
            doc_wide: Default::default(),
            pictures: Default::default(),
            medias: Default::default(),
            media_drawn: Default::default(),
            pdfs: Default::default(),
            pdf_shows: Default::default(),
            pdf_puts: Default::default(),
            pdf_events: Default::default(),
            notes_made: HashMap::new(),
            pdf_drawn: Default::default(),
            image_zoom: Default::default(),
            image_bodies: Default::default(),
            svgs: Default::default(),
            fold_press: None,
            code_hover: None,
            code_copied: None,
            followed: None,
            pulled: Default::default(),
            web_cuts: Default::default(),
            switcher: None,
            switcher_serial: 0,
            preview_card: Default::default(),
            row_card: Default::default(),
            switch_slide: None,
            overview: None,
            url_edit: None,
            session_edit: None,
            quick: None,
            next_find: 0,
            bunnies: false,
            tag_edit: None,
            picker: None,
            cwd_picker: None,
            web_picker: None,
            picker_due: None,
            picker_opened: None,
            atom_down: None,
            head_b1: None,
            head_snarfed: false,
            head_b2: None,
            head_ran: None,
            addr_asked: Vec::new(),
            proc_hover: None,
            title_marks: crate::titlefit::new_marks(),
            title_fan: None,
            session_menu: false,
            sidebar_hosts: Vec::new(),
            sidebar_asked: None,
            commands: None,
            completion: None,
            candidates: Vec::new(),
            glide: Default::default(),
            toasts: Vec::new(),
            toasts_at: Default::default(),
            diag_seen: Default::default(),
            diag_primed: false,
            sidebar_hover: None,
            session_drag: None,
            host_hover: None,
            others_seen: Default::default(),
            win_hover: None,
            closed_from_list: None,
            win_hover_since: std::time::Instant::now(),
            sidebar_rows: Default::default(),
            win_rows: Default::default(),
            url_asked: std::collections::HashSet::new(),
            tag_need: HashMap::new(),
            tag_scroll: HashMap::new(),
            waiting: None,
            close_requested: false,
            term_under_pointer: None,
            app_active: true,
            leave_requested: false,
            pending: None,
            title_shown: String::new(),
            connected: true,
            ping_ms: None,
            link_closed: false,
            retry: None,
            retry_shown: None,
            confirm_drop: false,
            lost_note: None,
            fence_flash: None,
            standing_card: false,
            page_asks: HashMap::new(),
            page_lines: HashMap::new(),
            restarting: false,
            choosing: false,
            term_sel: None,
            clips: Vec::new(),
            term_hl: None,
            term_ran: None,
            fullscreen: false,
            band: None,
            full_restore: None,
            full_leave: false,
            show_at: HashMap::new(),
            held: HashMap::new(),
            dropped: false,
            pending_goto: None,
            pending_open: false,
            pending_note: None,
            pending_switch: None,
            opens: Default::default(),
            page_cursor_now: false,
            page_keys: Vec::new(),
            finder: None,
            closings: Default::default(),
            win_recent: Vec::new(),
            menu: None,
            menu_last: None,
            menu_verb: None,
            menu_opened: None,
            menu_closing: None,
            tabs_shown: Vec::new(),
            statuses_shown: (0, Vec::new()),
            badge_shown: None,
            smooth: HashMap::new(),
            wheel_at: HashMap::new(),
            springing: false,
            subject: Subject::default(),
            entered: None,
            suppressed: std::collections::HashSet::new(),
            snarfouts: Vec::new(),
            run_reads: Vec::new(),
            read_seq: 0,
            dot_held: None,
            dot_chorded: false,
            previews: Vec::new(),
            live: std::collections::HashMap::new(),
            warp_wait: false,
            mouse_saved: None,
            pointer: None,
            last_mouse: Point::default(),
            focus: cx.focus_handle(),
            layouts: HashMap::new(),
            term_layouts: HashMap::new(),
            web_bars: HashMap::new(),
            web_heads: HashMap::new(),
            status_pills: Default::default(),
            webs: Webs::new(None, None),
            hl: None,
            ran: None,
            copied: None,
            hint: None,
            term_hint: None,
            hover_view: None,
            lane_hover: None,
            hint_says: None,
            hint_badge: None,
            hint_wore: None,
            strip_room: HashMap::new(),
            ends_up: HashMap::new(),
            end_seen: HashMap::new(),
            hint_asked: Default::default(),
            hint_known: HashMap::new(),
            hint_at: None,
            outline: Default::default(),
            outline_kept: Default::default(),
            scroll_pos: HashMap::new(),
            scrolled_at: HashMap::new(),
            mouse: Mouse::default(),
            autoscroll_gen: 0,
            want_visible: HashSet::new(),
            typed_start: HashMap::new(),
            iq1: HashMap::new(),
        }
    }

    /// Bring the client node up to date with the log (the server appends
    /// terminal rows and metalog entries).
    /// Also ships whatever this node sequenced since the last call: this
    /// runs after every input handler and on every frame, so nothing the
    /// user typed is ever more than a frame away from the daemon.
    pub fn sync(&mut self) {
        self.web_events();
        self.track_closed();
        // ^F's candidates, as they come: typed in, or listed
        for c in std::mem::take(&mut self.candidates) {
            if c.at == crate::tagedit::LISTING {
                self.got_listing(c);
            } else if c.at == crate::cwdbar::CWD_LISTING {
                self.got_cwd_listing(c);
            } else {
                self.got_candidates(c);
            }
        }
        // what the daemon refused (a rename, a directory, an edit it would
        // not take): said where errors are said, not only in a log
        let refused = match &mut self.backend {
            Backend::Remote(link) => link.error.take(),
            Backend::Local(_) => None,
        };
        if let Some(e) = refused {
            let _ = self.node.errors(&mut self.log, None, &format!("apex: the session's daemon refused: {}\n", e.trim()));
        }
        // ⌘O's matches, as the host sends them: the frame its message
        // woke draws them
        self.quick_take();
        // and what it says a click on the hint would do
        self.hint_answers();
        // what is new in the diagnostic windows: toasts
        self.diagnostic_news();
        for (v, q) in self.node.take_shows() {
            // errors just written to a diagnostic window not open: its
            // toast says them, and it is not brought out
            if let Some(w) = v.window().filter(|_| v.is_body()) {
                if self.node.window_diagnostic(w) && !self.diagnostic_seen(w) {
                    continue;
                }
            }
            self.show_at.insert(v, (q, 1));
        }
        // a PDF's table of contents, read as it came: its outline, said
        // to the session as a page's headings are (`WebEvent::Toc`)
        // PDFs changed here, their new versions at the host: the
        // buffers' (`pdf_edit`), then what was to follow
        self.pdf_tick();
        self.notes_follow();
        for (at, items) in self.pdfs.take_outlines() {
            let by = self.node.attachment;
            let items = (!items.is_empty()).then_some(items);
            perform(&mut self.node, &mut self.log, vec![Proposal::PageOutline { window: at, by, items, show: Default::default() }]);
        }
        // Looks in pages, found in their views, and in terminals, by the
        // host in their history
        for (w, text, reverse) in self.node.take_client_finds() {
            if self.term_of(w).is_some() {
                self.term_look(w, &text, reverse, None);
            } else if self.node.is_bytes(self.node.shown(w)) {
                // a PDF's text; an image has none
                let at = self.node.shown(w);
                if !self.pdfs.find(at, &text, reverse) {
                    self.notice(&format!("Look: {} not found\n", if text.is_empty() { "nothing selected" } else { &text }));
                }
            } else {
                self.webs.find(self.node.shown(w), &text, reverse);
            }
        }
        let found: Vec<(TermId, Option<((u16, u64), (u16, u64))>)> = match &mut self.backend {
            Backend::Remote(link) => std::mem::take(&mut link.term_found),
            Backend::Local(_) => Vec::new(),
        };
        for (t, at) in found {
            self.term_found(t, at);
        }
        // what a terminal's host said of an Addr asked there
        let edited: Vec<(WindowId, Result<String, String>)> = match &mut self.backend {
            Backend::Remote(link) => std::mem::take(&mut link.term_edited),
            Backend::Local(_) => Vec::new(),
        };
        for (w, said) in edited {
            if let Some(i) = self.addr_asked.iter().position(|a| *a == w) {
                self.addr_asked.remove(i);
                self.addr_answered(said);
            }
        }
        for loc in self.node.take_gotos() {
            self.goto(loc);
        }
        // places in other sessions: the render switches (it has the window)
        if let Some(loc) = self.node.take_switches().pop() {
            self.pending_switch = Some(loc);
        }
        // a place whose file was being opened: land once it is
        if let Some(loc) = self.pending_goto.clone() {
            if let Some(at) = self.node.named(&loc.name) {
                self.pending_goto = None;
                self.pending_open = false;
                let _ = self.node.land(&mut self.log, &loc);
                self.want_visible.insert(at.view());
            } else if self.pending_open && self.connected && self.waiting.is_none() && !self.node.state.layout.cols.is_empty() {
                // a file's place in a session just come to (an address
                // followed from another): opened here, as B3 on its path
                self.pending_open = false;
                self.pending_goto = None;
                self.goto(loc);
            }
        }
        // a link followed to a file: shown as the link wants, once it is there
        self.follow_tick();
        // a notification taken in a tab that was still attaching (⌘J)
        if let Some(w) = self.pending_note {
            if self.node.state.window(w).is_ok() {
                self.pending_note = None;
                let _ = self.dismiss(w);
                self.show(w);
                self.node.warp = Some(Warp::NewWindow(w));
            }
        }
        if let Backend::Remote(link) = &mut self.backend {
            link.flush(&self.log);
        }
        if let Err(e) = self.node.catch_up(&self.log) {
            eprintln!("catch up: {e}");
        }
        self.suppress_arrivals();
        self.take_warp();
    }

    /// Has this client lost its leases (another UI attached and took
    /// them)? The mirror log follows the metalog, so it knows.
    /// The oldest notification in this session, which the top left square
    /// is showing and a click on it takes.
    pub fn notification_head(&self) -> Option<apex_core::state::Notification> {
        self.shown_notifications().next().copied()
    }

    /// Whether the session a tab names has notifications waiting: this
    /// window's own, or a parked one's.
    pub fn tab_notified(&self, id: TabId, cx: &gpui::App) -> bool {
        if id == self.tab {
            return self.notification_head().is_some();
        }
        Pool::notified(cx, id)
    }

    /// How the work of the session a tab names stands
    /// (`activity::session_look`), asked of its replica: this window's
    /// own, or a parked one's. None for one the app holds no replica of.
    pub fn tab_look(&self, id: TabId, cx: &gpui::App) -> Option<crate::activity::Look> {
        if id == self.tab {
            return (self.connected && self.waiting.is_none()).then(|| crate::activity::session_look(&self.node)).flatten();
        }
        Pool::parked_nodes(cx).into_iter().find(|(p, _, _)| *p == id).and_then(|(_, _, node)| crate::activity::session_look(node))
    }

    /// Window `w`'s status cleared, as the user does by clicking its pill,
    /// and as apex status clear does: none at all (and so its
    /// notification lowered). The next status said for it, by its program
    /// or its tool, is shown again.
    pub fn clear_status(&mut self, w: WindowId) {
        // (the window's status is the most pressing of its bodies': none
        // at all is none of theirs)
        let said: Vec<FaceRef> = self.node.state.window(w).map(|x| x.bodies().filter(|(_, p)| p.status.is_some()).map(|(at, _)| at).collect()).unwrap_or_default();
        apex_server::perform(&mut self.node, &mut self.log, said.into_iter().map(|at| apex_server::Proposal::SetStatus { window: at, status: None }).collect());
        self.after();
    }

    /// Every tick: the strip as it would be drawn now -- the tabs, which
    /// want the user, and what each is doing -- when that has changed
    /// since the last look. A parked session's entries arrive off this
    /// window, and so does a tab coming up, so nothing else would draw
    /// the strip again.
    pub fn tabs_tick(&mut self, cx: &gpui::App) -> bool {
        let now: Vec<(TabId, String, bool, Option<String>)> =
            Pool::tabs(cx).into_iter().map(|t| (t.id, t.url.to_string(), self.tab_notified(t.id, cx), self.tab_word(&t, cx))).collect();
        // and the windows' statuses, every session's, and their ages
        let mut statuses: Vec<(TabId, WindowId, String)> = Vec::new();
        let nodes = Pool::parked_nodes(cx).into_iter().filter(|(id, _, _)| *id != self.tab).map(|(id, _, n)| (id, n));
        for (id, node) in std::iter::once((self.tab, &self.node)).chain(nodes) {
            statuses.extend(crate::sidebar::status_windows(node).into_iter().map(|w| (id, w, node.window_status(w).and_then(|s| s.text()).unwrap_or_default())));
            // and how each session's work stands, which a status seen
            // changes though its words do not (`activity`)
            let looks: Vec<(WindowId, crate::activity::Look)> = crate::activity::places(node).filter_map(|w| Some((w, crate::activity::look(node, w)?))).collect();
            if !looks.is_empty() {
                statuses.push((id, WindowId(u64::MAX), format!("{looks:?}")));
            }
        }
        let minute = if statuses.is_empty() { 0 } else { crate::sidebar::now_secs() / 60 };
        let statuses = (minute, statuses);
        // and what wants the user most in the other sessions, the
        // sidebar button's badge
        let badge = self.other_badge(cx);
        if now == self.tabs_shown && statuses == self.statuses_shown && badge == self.badge_shown {
            return false;
        }
        self.tabs_shown = now;
        self.statuses_shown = statuses;
        self.badge_shown = badge;
        true
    }

    /// What wants the user (`attention::wanting`), in every session the
    /// app holds: this one's replica and the parked ones'.
    pub fn wants(&self, cx: &gpui::App) -> Vec<crate::attention::Want> {
        let mut sessions: Vec<(TabId, &Node)> = Vec::new();
        if self.connected && self.waiting.is_none() {
            sessions.push((self.tab, &self.node));
        }
        sessions.extend(Pool::parked_nodes(cx).into_iter().filter(|(id, _, _)| *id != self.tab).map(|(id, _, n)| (id, n)));
        crate::attention::wanting(&sessions, &crate::attention::queue(cx))
    }

    /// What wants the user most in another session, for the sidebar
    /// button's badge (the first of `wants` not here, as the Dock's is
    /// the first of all): its tab, its window, and the tone of its look
    /// -- none for a tool's bare notification.
    pub fn other_badge(&self, cx: &gpui::App) -> Option<(TabId, WindowId, Option<crate::activity::Tone>)> {
        let w = self.wants(cx).into_iter().find(|w| w.tab != self.tab)?;
        Some((w.tab, w.window, w.look.and_then(crate::activity::Look::tone)))
    }

    /// The word after a tab's name: what it is doing, when that is
    /// anything but simply being up -- "connecting…", "restoring…",
    /// "watching", "stalled", "offline" (`standing`).
    pub fn tab_word(&self, tab: &crate::pool::Tab, cx: &gpui::App) -> Option<String> {
        use crate::pool::State;
        if tab.id == self.tab {
            // this window knows its own session better than the pool does
            return match &tab.state {
                State::Coming(why) if self.waiting.is_some() => Some(why.word().to_string()),
                _ => self.standing(cx).word().map(str::to_string),
            };
        }
        match &tab.state {
            State::Up => Pool::fenced(cx, tab.id).then(|| "watching".to_string()),
            s => s.word().map(str::to_string),
        }
    }

    /// The session's square clicked while a tool wants the user: the
    /// oldest notified window is brought on screen and the pointer taken
    /// to it, as a new window is landed on, and its notification is
    /// dismissed. The next click takes the next; once there are none the
    /// square is the tag's colour again.
    /// ⌘J: the next place that wants the user, wherever it is
    /// (`attention::wanting`: what needs the user first) -- the one
    /// after the place with the keys when that is one of them, so the
    /// key pressed again goes round them all, what is blocked among them
    /// though it has been looked at. The tab it is in comes forward if
    /// it is not this one, the window is shown and the pointer lands on
    /// it, and its notification is taken. A beep when nothing wants the
    /// user.
    pub fn next_notification(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.key_window().map(|w| (self.tab, w));
        let Some(to) = crate::attention::next_after(&self.wants(cx), here) else {
            crate::attention::beep();
            return;
        };
        self.go_to_waiting(to.tab, to.window, window, cx);
    }

    /// Window `w` of tab `tab`, which waits for the user, gone to: its
    /// tab forward if it is not this one, the window shown and the
    /// pointer on it, its notification taken.
    pub fn go_to_waiting(&mut self, tab: TabId, w: WindowId, window: &mut Window, cx: &mut Context<Self>) {
        if tab != self.tab {
            self.switch_to(tab, window, cx);
            // a parked tab is here at once; one still attaching takes it
            // when it lands
            if !self.connected {
                self.pending_note = Some(w);
                cx.notify();
                return;
            }
        }
        self.take_note(w, cx);
    }

    /// Take a notification here: it is lowered, its window shown, and
    /// the pointer warped to it, as taking one from the square does.
    fn take_note(&mut self, w: WindowId, cx: &mut Context<Self>) {
        if self.node.state.window(w).is_err() {
            return;
        }
        let _ = self.dismiss(w);
        self.show(w);
        self.node.warp = Some(Warp::NewWindow(w));
        self.after();
        cx.notify();
    }

    /// A window picked in the sidebar: shown and landed on, as a
    /// notification's window is; picking it is attending to it.
    pub fn reveal_window(&mut self, w: WindowId, cx: &mut Context<Self>) {
        let _ = self.dismiss(w);
        // gone to, not looked for in: the window is where it was left --
        // its text is not brought to its dot (`show`'s doing, right for a
        // Look and wrong here: a conversation's dot is wherever it was
        // last set, and going to one by its row put it at its top)
        self.node.seltext = Some(self.node.body_view(w));
        if self.shelf.peeking() != Some(w) {
            let _ = self.node.reveal(&mut self.log, w);
        }
        self.node.warp = Some(Warp::NewWindow(w));
        self.after();
        cx.notify();
    }

    /// Does the window carry a notification this client shows?
    pub fn window_notified(&self, w: WindowId) -> bool {
        self.shown_notifications().any(|n| n.window == w)
    }

    /// A session shown here for the first time: what it already holds is
    /// not news -- no toast for its diagnostic windows' text (primed when
    /// next looked at), no ping for its notifications -- and the other
    /// session's toasts are gone.
    fn forget_seen(&mut self) {
        self.toasts.clear();
        self.pulled.clear();
        self.diag_seen.clear();
        self.diag_primed = false;
        let long_ago = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(60)).unwrap_or_else(std::time::Instant::now);
        self.noted = self.shown_notifications().map(|n| ((n.window, n.at), long_ago)).collect();
    }

    /// When this client first saw each notification it shows, kept as
    /// they come and go (each frame): what its handle's ping runs from.
    pub fn sync_notes(&mut self) {
        let now: Vec<(WindowId, Seq)> = self.shown_notifications().map(|n| (n.window, n.at)).collect();
        self.noted.retain(|k, _| now.contains(k));
        for k in now {
            self.noted.entry(k).or_insert_with(std::time::Instant::now);
        }
    }

    /// How long ago window `w`'s notification came, if it has one shown.
    pub fn note_age(&self, w: WindowId) -> Option<f32> {
        self.shown_notifications().filter(|n| n.window == w).map(|n| self.noted.get(&(n.window, n.at)).map_or(f32::MAX, |t| t.elapsed().as_secs_f32())).reduce(f32::min)
    }

    fn take_notification(&mut self, cx: &mut Context<Self>) {
        let Some(n) = self.notification_head() else { return };
        let _ = self.dismiss(n.window);
        self.show(n.window);
        self.node.warp = Some(Warp::NewWindow(n.window));
        self.after();
        cx.notify();
    }

    /// The user has attended to a window: its notification, if it has
    /// one, is lowered. Taking it from the session's square does, and so
    /// does a click or a key in the window.
    fn dismiss(&mut self, w: WindowId) -> bool {
        if !self.node.window_notified(w) {
            return false;
        }
        match &mut self.backend {
            Backend::Remote(link) => link.send(&ClientMsg::Unnotify { window: w }),
            Backend::Local(_) => {
                self.log.unnotify(w);
                let _ = self.node.catch_up(&self.log);
            }
        }
        true
    }

    /// Anything done in a window -- a click, a key, the wheel: its
    /// notification, if any, dismissed. A Done status goes with it,
    /// whichever of its bodies said it (an agent done under its
    /// conversation is attended to there), its news taken; one failed
    /// stays, seen now
    /// and said plainly (its pill no longer asks, and no row, disc or
    /// list marks it: `activity`); one blocked wants the user still,
    /// whatever is looked at.
    pub(crate) fn attend(&mut self, w: WindowId) {
        // worked in in the stash's preview: first among its cards after
        self.touch_stashed(w);
        if self.read(w) {
            self.after();
        }
    }

    /// Window `w` read, as attending to it reads it: its notification
    /// taken and a Done status with it, of any of its bodies. True when
    /// anything was.
    fn read(&mut self, w: WindowId) -> bool {
        let mut any = self.dismiss(w);
        let bodies: Vec<FaceRef> = self.node.state.window(w).map(|x| x.bodies().map(|(at, _)| at).collect()).unwrap_or_default();
        for at in bodies {
            if self.node.status_of(at).is_some_and(|s| s.state == apex_core::status::State::Done) {
                apex_server::perform(&mut self.node, &mut self.log, vec![apex_server::Proposal::SetStatus { window: at, status: None }]);
                any = true;
            }
        }
        any
    }

    /// Mark All Seen (the Go menu's, and the word `Seen`): every place
    /// that is done or has failed and has not been seen, in every
    /// session the app holds, is read as attending to it reads it --
    /// here, and in the parked sessions by their notifications taken
    /// (`Pool::mark_seen`). What is blocked is left: it wants the user
    /// until its program goes on. A beep when there was nothing to mark.
    pub fn mark_all_seen(&mut self, cx: &mut Context<Self>) {
        let mut any = false;
        for w in crate::attention::unseen(&self.node) {
            any |= self.read(w);
        }
        if any {
            self.after();
        }
        any |= Pool::mark_seen(cx, self.tab);
        if !any {
            crate::attention::beep();
        }
        cx.notify();
    }

    /// What finishes under the user's eyes is read as it does (Manifold's
    /// way, `activity::finished`): the window with the keys, the app in
    /// front, its place done or failed and its notification standing --
    /// attended to at once, as a key in it would. Not until the
    /// notification has stood a moment here: whoever said the status (a
    /// tool following its notification, `apex tool agent`) is to see it
    /// raised before it is taken. Each tick; true when anything was read.
    pub fn attend_finished(&mut self) -> bool {
        const GRACE: f32 = 0.25;
        if !self.app_active {
            return false;
        }
        let Some(w) = self.key_window().filter(|w| crate::activity::finished(&self.node, *w)) else { return false };
        // (a notification not shown here was taken as it came)
        if self.note_age(w).is_some_and(|age| age < GRACE) {
            return false;
        }
        self.attend(w);
        true
    }

    /// Is this window in front?
    pub fn app_active(&self) -> bool {
        self.app_active
    }

    /// The window with the keys (its card ringed): the subject's, while
    /// apex is in front.
    pub fn key_window(&self) -> Option<WindowId> {
        self.subject.ringed().filter(|_| self.app_active)
    }

    /// What a quiet tag calls window `w` in place of `untitled`, the
    /// window folded to it (`Source::alias`): how its text starts
    /// (`card::start_of`), which is what tells one such window from the
    /// next. Only text nobody
    /// has named, a file's or a label's: a name given is the name.
    fn tag_alias(&self, w: WindowId) -> Option<gpui::SharedString> {
        let n = &self.node;
        let at = n.named_by(w);
        if !n.unnamed_of(at) || n.label_of(at).is_some_and(|l| l != apex_core::UNTITLED) || self.picker.as_ref().is_some_and(|p| p.window == w) {
            return None;
        }
        let buf = n.state.buffer(n.pane(at)?.body_buffer()?).ok()?;
        // (no more of it than a title has: a sentence is not a name)
        crate::card::start_of(&buf.text).map(|s| crate::card::one_line(&s, crate::card::TITLE).into())
    }

    /// Is window `w` to be quiet (`theme::quiet_windows`): asked for,
    /// and not the window with the keys.
    pub fn quiet(&self, w: WindowId) -> bool {
        crate::theme::quiet_windows() && self.key_window() != Some(w)
    }

    /// Is body `w`'s scrollbar to be its bar alone -- no Look's ticks
    /// on it: its window quiet, and the pointer not in its lane nor
    /// its outline's list out. (The outline's own marks, a failed
    /// command's among them: `lane_marks`.)
    pub fn hushed(&self, w: FaceRef) -> bool {
        self.quiet(w.window) && !self.lane_open(w.view()) && self.outline.open != Some(w)
    }

    /// Where the pointer is, by what is there (`subject::Place`): `pos`
    /// as gpui has it, and `page`, the page the system says the pointer
    /// is over -- a page keeps the pointer's moves to itself.
    pub(crate) fn place_at(&self, pos: Point<Pixels>, page: Option<WindowId>) -> Place {
        if let Some(w) = page {
            return Place::Page(w);
        }
        if self.over_overlay(pos) {
            return Place::Overlay;
        }
        // (the stash's preview lies over everything: under it, only the
        // window it shows is there, as `locate` has it)
        let only = self.shelf.peeking().filter(|_| self.shelf.preview_at.get().is_some_and(|b| b.contains(&pos)));
        if let Some((w, _)) = self.web_heads.iter().find(|(w, b)| only.is_none_or(|o| o == **w) && b.contains(&pos)) {
            return Place::PageEdge(*w);
        }
        match self.locate(pos) {
            Some((Target::View(v), _)) => Place::Text { view: v, strip: self.strip_of(v) },
            Some((Target::Term(w, t), _)) => Place::Term(w, t),
            Some((Target::Web(w), _)) => Place::PageEdge(w.window),
            None => Place::Ground,
        }
    }

    /// The place that is view `v`, wherever it is drawn: where a warp to
    /// it lands.
    fn place_of(&self, v: ViewId) -> Place {
        let Some(w) = v.window() else { return Place::Text { view: v, strip: None } };
        let Ok(win) = self.node.state.window(w) else { return Place::Ground };
        // a body of the window's is where the window is, and what is
        // there is the body it shows
        let v = if v.is_body() { win.shown().view() } else { v };
        match (v, &win.showing().body) {
            (v, Body::Term(t)) if v.is_body() => Place::Term(w, *t),
            (v, Body::Page(_)) if v.is_body() => Place::Page(w),
            // a page's header is drawn in its tag's place
            (ViewId::Tag(_), Body::Page(_)) if !self.layouts.contains_key(&v) => Place::PageEdge(w),
            _ => Place::Text { view: v, strip: self.strip_of(v) },
        }
    }

    /// Where a warp is taking the pointer: from the moment it is asked
    /// for until it has landed (`resolve_warp`) -- the frames it waits
    /// for the new layout, and the glide it rides. The pointer is still
    /// where it was, or passing over whatever lies between.
    fn heading(&self) -> Option<Place> {
        let v = match self.pending? {
            Pending::Restore(at) => return Some(self.place_at(at, None)),
            Pending::Warp(Warp::NewWindow(w)) => self.node.body_view(w),
            // onto its box, or its Del: both in its tag
            Pending::Warp(Warp::WinButton(w) | Warp::Closed { next: Some(w), .. }) => ViewId::Tag(w),
            Pending::Warp(Warp::ColButton(c)) => ViewId::ColTag(c),
            Pending::Warp(Warp::Sel(v)) => v,
            Pending::Warp(Warp::Closed { next: None, .. }) => return None,
        };
        Some(self.place_of(v))
    }

    /// The subject as things are now (`subject::decide`), from what
    /// this window knows: where the pointer is (where a warp put it,
    /// until the mouse really moves; over a page, where the system says),
    /// where a warp is headed, whether a field has the keyboard, the
    /// subject until now and the last text selected in.
    fn subject_now(&self, window: &Window) -> Subject {
        let pos = self.pointer.unwrap_or_else(|| window.mouse_position());
        let page = if self.webs.is_empty() { None } else { crate::web::native_mouse(window).and_then(|p| self.webs.window_at(p)).or_else(|| self.pointer.and_then(|p| self.webs.window_at(p))).map(|at| at.window) };
        // a PDF is a native view too, with no text of apex's laid out
        // under it: the pointer over one is on its window, as over a page
        // (and not on the ground, the keys some other window's)
        let pdf = |p: Point<Pixels>| self.pdfs.at_point(p).filter(|_| !self.over_overlay(p));
        let page = page.or_else(|| crate::web::native_mouse(window).and_then(pdf).or_else(|| self.pointer.and_then(pdf)).map(|at| at.window));
        // a window gone since the last frame drew it is no place, nor is
        // a face taken away since: its text is no longer there to type in
        let body = |v: ViewId| v.face().is_none_or(|at| self.node.pane(at).is_some());
        let there = |p: Place| {
            p.window().is_none_or(|w| self.node.state.window(w).is_ok())
                && match p {
                    Place::Text { view, strip } => body(view) && strip.is_none_or(body),
                    _ => true,
                }
        };
        let place = Some(self.place_at(pos, page)).filter(|p| there(*p)).unwrap_or(Place::Ground);
        let s = self.subject;
        let was = if s.window.is_none_or(|w| self.node.state.window(w).is_ok()) && s.view.is_none_or(body) && s.over.is_none_or(body) { s } else { Subject::default() };
        subject::decide(subject::Inputs { place, heading: self.heading().filter(|p| there(*p)), field: self.has_field(), was, last: self.node.seltext })
    }

    /// The subject brought up to now, and with it what follows the
    /// subject: the ring, the carets, the window that is active (whose
    /// notifications are attended to) and the terminal told it has the
    /// keys. True when the ring or a caret moved. Called when the
    /// pointer moves, on the tick (a page keeps the pointer's moves to
    /// itself), as a warp goes, and by every key before it acts.
    pub(crate) fn settle(&mut self, window: &Window) -> bool {
        let s = self.subject_now(window);
        let active = self.app_active;
        let ring = s.ringed() != self.subject.ringed();
        self.note_active(s.ringed(), active);
        self.subject = s;
        self.term_focus_now(s.term, active);
        let (view, term) = (s.view.filter(|_| active), s.term.filter(|_| active));
        if view != self.caret_view || term != self.caret_term {
            self.caret_view = view;
            self.caret_term = term;
            self.caret_since = std::time::Instant::now();
            self.caret_on = true;
            return true;
        }
        ring
    }

    /// What the keys act on, now: the one answer every key and command
    /// goes by (MODEL.md, "the ring is the subject"). Settled first, so
    /// the ring drawn next is round what the key was done to.
    pub(crate) fn subject(&mut self, window: &Window, cx: &mut Context<Self>) -> Subject {
        if self.settle(window) {
            cx.notify();
        }
        self.subject
    }

    /// The input strip that takes the keys typed in `v`: a body that is
    /// read-only (`Node::read_only`) for its own strip, while the strip
    /// is shown.
    fn strip_of(&self, v: ViewId) -> Option<ViewId> {
        let strip = v.face().filter(|_| v.is_body())?.input();
        (self.node.read_only(v) && self.layouts.contains_key(&strip)).then_some(strip)
    }

    /// The keys a read-only body keeps when its strip takes the rest: the
    /// ones that move through it or copy from it -- ↑ ↓, page up and down,
    /// home and end, ⌘↑ ⌘↓ (its outline), ⌘C, ⌘A.
    fn body_keeps(ks: &Keystroke) -> bool {
        let m = ks.modifiers;
        if m.platform {
            return !m.control && !m.alt && matches!(ks.key.as_str(), "c" | "a" | "up" | "down");
        }
        !m.control && !m.alt && !m.shift && matches!(ks.key.as_str(), "up" | "down" | "pageup" | "pagedown" | "home" | "end")
    }

    /// The blue caret's state brought up to now: which view has it, and
    /// whether it shows -- solid for half a second after it was last
    /// started, then on and off every 530 ms, as the system's blinks.
    /// True when either changed, so the window is drawn again only when
    /// the caret does.
    pub fn caret_tick(&mut self, window: &Window) -> bool {
        if self.settle(window) {
            return true;
        }
        let (view, term) = (self.caret_view, self.caret_term);
        let t = self.caret_since.elapsed().as_millis();
        // steady when blinking is off (Settings ▸ Behaviour)
        let on = !crate::theme::blink() || t < 500 || ((t - 500) / 530) % 2 == 1;
        if on != self.caret_on {
            self.caret_on = on;
            return view.is_some() || term.is_some();
        }
        false
    }

    /// The window the user is in: the one under the pointer, which has
    /// the keyboard, while this window is in front.
    fn active_window(&self) -> Option<WindowId> {
        self.key_window()
    }

    /// The pointer or the app's activation moved: a window that becomes
    /// active keeps the notification it had, since coming to a window is
    /// not attending to it. (Before the subject is replaced, and before
    /// `term_focus_now`, which takes the activation: `settle`.)
    fn note_active(&mut self, under: Option<WindowId>, active: bool) {
        let now = under.filter(|_| active);
        if now != self.active_window() {
            self.entered = now.and_then(|w| self.node.notifications().find(|n| n.window == w)).map(|n| n.at);
        }
    }

    /// After catching up: a notification that has come to the active
    /// window is attended to already, so it is dismissed at once and never
    /// drawn.
    fn suppress_arrivals(&mut self) {
        self.suppressed.retain(|at| self.node.state.meta.notifications.iter().any(|n| n.at == *at));
        let Some(w) = self.active_window() else { return };
        let Some(n) = self.node.notifications().find(|n| n.window == w).copied() else { return };
        if Some(n.at) == self.entered || !self.suppressed.insert(n.at) {
            return;
        }
        let _ = self.dismiss(w);
    }

    /// The notifications this window shows: the session's, less those
    /// dismissed as they came.
    fn shown_notifications(&self) -> impl Iterator<Item = &apex_core::state::Notification> {
        self.node.notifications().filter(|n| !self.suppressed.contains(&n.at))
    }

    /// The server is in this process (`--local`), which is a session of
    /// its own -- not the blank stand-in a window holds while its tab
    /// has no link.
    pub fn in_process(&self) -> bool {
        matches!(self.backend, Backend::Local(_)) && self.wake.is_none()
    }

    pub fn fenced(&self) -> bool {
        matches!(self.backend, Backend::Remote(_))
            && self.log.lease(Shard::Layout).is_some_and(|l| l.holder != self.node.attachment || l.released.is_some())
    }

    /// A layout box is held: acme shows the box cursor.
    pub fn dragging_box(&self) -> bool {
        self.mouse.box_drag.is_some()
    }

    /// The line between two columns is held.
    pub fn dragging_edge(&self) -> bool {
        matches!(self.mouse.box_drag, Some((BoxTarget::Edge(_), _, _)))
    }

    /// The line between two windows is held.
    pub fn dragging_win_edge(&self) -> bool {
        matches!(self.mouse.box_drag, Some((BoxTarget::WinEdge(_), _, _)))
    }

    /// A strip pressed: its column's box, as the column tag's box is.
    pub fn press_col_box(&mut self, c: ColumnId, button: MouseButton, pos: Point<Pixels>, shift: bool, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if self.fold_box(BoxTarget::Col(c), button, shift, cx) {
            return;
        }
        if self.mouse.b1.is_none() {
            self.mouse.box_drag = Some((BoxTarget::Col(c), button, pos));
        }
        cx.notify();
    }

    /// Column `c` (a strip) brought back, as B1 on its box brings it.
    pub fn bring_back_column(&mut self, c: ColumnId, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let p = self.row_pt(pos);
        let at = self.node.state.layout.column(c).map(|col| ((col.r.x0 + col.r.x1) / 2, p.1)).unwrap_or(p);
        let _ = self.node.drag_column(&mut self.log, c, 1, at, at);
        self.after();
        cx.notify();
    }

    /// Any button or box held: nothing slides out under a drag.
    pub(crate) fn held_any(&self) -> bool {
        let m = &self.mouse;
        m.b1.is_some() || m.b2.is_some() || m.b3.is_some() || m.box_drag.is_some() || m.scrolling.is_some() || m.term_drag.is_some() || m.term_sweep.is_some()
    }

    /// The line on column `c`'s left pressed: to be dragged; pressed
    /// twice, the columns are made as wide as each other.
    pub fn press_edge(&mut self, c: ColumnId, pos: Point<Pixels>, clicks: usize, cx: &mut Context<Self>) {
        if clicks >= 2 {
            self.mouse.box_drag = None;
            if let Err(err) = self.node.even_columns(&mut self.log) {
                eprintln!("layout: {err}");
            }
            self.after();
        } else if self.mouse.b1.is_none() {
            self.mouse.box_drag = Some((BoxTarget::Edge(c), MouseButton::Left, pos));
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The line above window `w` pressed: to be dragged; pressed twice,
    /// its column's windows are made as high as each other.
    pub fn press_win_edge(&mut self, w: WindowId, pos: Point<Pixels>, clicks: usize, cx: &mut Context<Self>) {
        if clicks >= 2 {
            self.mouse.box_drag = None;
            if let Err(err) = self.node.even_windows(&mut self.log, w) {
                eprintln!("layout: {err}");
            }
            self.after();
        } else if self.mouse.b1.is_none() {
            self.mouse.box_drag = Some((BoxTarget::WinEdge(w), MouseButton::Left, pos));
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Where what is being dragged would land were it let go now, in the
    /// area's coordinates: a window, a column, or the column right of a
    /// line (Manifold's placement preview).
    pub fn drag_preview(&self) -> Option<tiling::Rect> {
        let (bt, b, start) = self.mouse.box_drag?;
        let but = match b {
            MouseButton::Left => 1,
            MouseButton::Middle => 2,
            MouseButton::Navigate(_) => return None,
            _ => 3,
        };
        let (op, p) = (self.row_pt(start), self.row_pt(self.last_mouse));
        match bt {
            BoxTarget::Win(w) => self.node.drag_window_preview(w, but, op, p),
            BoxTarget::Col(c) => self.node.drag_column_preview(c, but, op, p),
            BoxTarget::Edge(c) => self.node.column_edge_preview(c, p.0),
            BoxTarget::WinEdge(w) => self.node.window_edge_preview(w, p.1),
        }
    }

    /// The mouse move acme would make after the last layout change.
    fn take_warp(&mut self) {
        let Some(w) = self.node.warp.take() else { return };
        // a window closed from the sidebar's list: the pointer stays on
        // the list (a close asked for there and refused -- unsaved text,
        // warned of -- is forgotten in a moment, so that a later one from
        // its tag goes on as any does)
        if let Warp::Closed { window, .. } = w {
            if self.closed_from_list.take().is_some_and(|(c, at)| c == window && at.elapsed() < std::time::Duration::from_secs(5)) {
                // (nor is there a mouse to put back where it was)
                self.mouse_saved = self.mouse_saved.filter(|(s, _)| *s != window);
                return;
            }
        }
        // taken to a window in a collapsed or hidden column: the column comes
        // back first, and the warp lands on the frame that shows it
        let onto = match w {
            Warp::NewWindow(x) | Warp::WinButton(x) => Some(x),
            Warp::Sel(v) => v.window(),
            Warp::Closed { next, .. } => next,
            Warp::ColButton(_) => None,
        };
        if let Some(x) = onto {
            let _ = self.node.uncover(&mut self.log, x);
        }
        let p = match w {
            Warp::NewWindow(win) => {
                // savemouse: coming back is possible if this window closes
                self.mouse_saved = Some((win, self.last_mouse));
                Pending::Warp(w)
            }
            Warp::Closed { window, next } => {
                // restoremouse
                let saved = self.mouse_saved.take();
                match saved {
                    Some((sw, at)) if sw == window => Pending::Restore(at),
                    _ => match next {
                        Some(n) => Pending::Warp(Warp::Closed { window, next: Some(n) }),
                        None => return,
                    },
                }
            }
            other => Pending::Warp(other),
        };
        self.pending = Some(p);
        self.warp_wait = true;
    }

    /// Called at the start of a frame: the previous frame's layouts show
    /// where things are now, so the pending warp can be placed.
    pub fn resolve_warp(&mut self, window: &mut Window, _cx: &mut Context<Self>) {
        let Some(p) = self.pending else { return };
        if self.warp_wait {
            // the frame after this one has the layouts to use; the
            // subject is where the pointer is headed meanwhile (`heading`)
            self.settle(window);
            return;
        }
        // the window gone to still on its way (`glide.rs`): its drawing is
        // not where it lands yet, and the pointer goes where it lands
        let onto = match p {
            Pending::Warp(Warp::NewWindow(x) | Warp::WinButton(x) | Warp::Closed { next: Some(x), .. }) => Some(x),
            Pending::Warp(Warp::Sel(v)) => v.window(),
            _ => None,
        };
        // on its way, the pointer rides along with it, each frame where it
        // is drawn, so it is where it lands the moment it lands: its box,
        // the next Del after a close, a selection
        let gliding = onto.is_some_and(|x| self.glide.gliding(x));
        let font = crate::text_element::tag_line_height();
        let fonti = f32::from(font) as i32;
        let l = &self.node.state.layout;
        let (top, left) = (self.top(), self.left());
        let row = |x: i32, y: i32| point(px(x as f32 + left), px(y as f32 + top));
        // where window `w` is drawn: on its way, where it has got to
        let drawn = |w: WindowId| l.slot(w).map(|s| (self.glide.drawn_at(w).filter(|_| gliding).unwrap_or(s.r), s));
        let target = match p {
            Pending::Restore(at) => Some(at),
            Pending::Warp(Warp::NewWindow(w)) => drawn(w).map(|(r, s)| row(r.x0 + SCROLLWID + 3, r.y0 + (s.tag_y1() - s.r.y0) + 3)),
            Pending::Warp(Warp::WinButton(w)) => drawn(w).map(|(r, _)| row(r.x0 + SCROLLWID / 2, r.y0 + fonti / 2)),
            Pending::Warp(Warp::ColButton(c)) => l.column(c).map(|c| row(c.r.x0 + SCROLLWID / 2, c.r.y0 + fonti / 2)),
            Pending::Warp(Warp::Closed { next: Some(w), .. }) => {
                // movetodel: onto the next window's Del icon, so a click
                // closes that one too -- as the last frame drew it
                let del = crate::text_element::icon_index("Del");
                self.layouts.get(&ViewId::Tag(w)).and_then(|tl| tl.atom_bounds(Atom::Verb(del))).map(|b| b.center())
            }
            Pending::Warp(Warp::Closed { next: None, .. }) => None,
            Pending::Warp(Warp::Sel(v)) => {
                let q0 = self.node.selection(v).map(|s| s.0).unwrap_or(0);
                // on the selection's first rune, halfway down its own line
                // (a body's line, not a tag's), so a click there takes it
                // again: B3 on, B3 on, through the matches
                match self.layouts.get(&v).and_then(|tl| tl.point_of(q0).map(|q| (q, tl.line_height))) {
                    Some((q, lh)) => Some(point(q.x + px(4.), q.y + lh / 2.)),
                    // a body that is not text (a terminal, a page) has no
                    // layout to find the selection in: the top of it, where
                    // a new window is landed on, so a Goto to a terminal
                    // still arrives
                    None => v.window().and_then(drawn).map(|(r, s)| row(r.x0 + SCROLLWID + 3, r.y0 + (s.tag_y1() - s.r.y0) + 3)),
                }
            }
        };
        // on its way, the pointer's destination has the keys and the
        // ring, whatever it passes over (`heading`)
        if gliding {
            if let Some(at) = target {
                crate::warp::move_to(window, at);
                self.pointer = Some(at);
                self.last_mouse = at;
                // no event says the pointer moved: the ⌘/⌥ pill goes with it
                self.update_hint(at);
            }
            self.settle(window);
            window.request_animation_frame();
            return;
        }
        self.pending = None;
        if std::env::var_os("APEX_DEBUG_WARP").is_some() {
            let slot = match p {
                Pending::Warp(Warp::NewWindow(w)) | Pending::Warp(Warp::WinButton(w)) => self.node.state.layout.slot(w).copied(),
                Pending::Warp(Warp::Sel(v)) => v.window().and_then(|w| self.node.state.layout.slot(w).copied()),
                Pending::Warp(Warp::Closed { next: Some(w), .. }) => self.node.state.layout.slot(w).copied(),
                _ => None,
            };
            eprintln!("warp {p:?} -> {target:?} (window bounds {:?}) slot {slot:?}", window.bounds());
        }
        if let Some(at) = target {
            crate::warp::move_to(window, at);
            self.pointer = Some(at);
            self.last_mouse = at;
            // no event says the pointer moved: the ⌘/⌥ pill goes with it,
            // off what was clicked and onto what it now is over
            self.update_hint(at);
        }
        // no event says the pointer is on another window now: the subject
        // is what it landed on -- that window is ringed and the active
        // one, and a terminal there is told it has the keys, as a move
        // onto it would tell it
        self.settle(window);
    }

    /// At the end of a render: a warp queued by what this frame applied
    /// needs one more frame, whose layouts will show the new geometry.
    pub fn schedule_warp(&mut self, window: &mut Window) {
        if self.pending.is_some() && self.warp_wait {
            self.warp_wait = false;
            window.request_animation_frame();
        }
    }

    /// Where the pointer is for acme's purposes: where a warp put it, until
    /// the mouse really moves.
    pub(crate) fn pointer(&self, window: &Window) -> Point<Pixels> {
        // over a page the pointer's moves never reach gpui: ask the system
        if !self.webs.is_empty() {
            if let Some(p) = crate::web::native_mouse(window) {
                if self.webs.window_at(p).is_some() {
                    return p;
                }
            }
        }
        self.pointer.unwrap_or_else(|| window.mouse_position())
    }

    /// Is a tool working behind any window? Their handles pulse, so the
    /// window is drawn again while it lasts.
    pub fn any_working(&self) -> bool {
        self.node.state.windows.keys().any(|w| self.node.window_working(*w))
    }

    /// Keys follow the pointer between pages and the rest (WEB.md §2.2);
    /// what the pages reported is taken; true when something should be
    /// drawn again (a page is loading: its handle pulses).
    pub fn web_focus_tick(&mut self, window: &Window) -> bool {
        if self.webs.is_empty() {
            return false;
        }
        // a click in a page puts the toasts away: drawn again without them
        let toasted = !self.toasts.is_empty();
        // the window with the keys (its card ringed) before this tick: the
        // pointer onto a page or off it moves them with no event of gpui's
        // (the page keeps the pointer's moves), so nothing else draws the
        // ring where they went
        let keys_were = self.key_window();
        // (a page that stopped loading, come or not, is drawn once more:
        // its pulse stops, and what it says in the view's place changes)
        let pages_were = (self.webs.any_loading(), self.webs.failures());
        self.web_events();
        let dismissed = toasted && self.toasts.is_empty();
        // the pages whose keys are their input strips' (`strip_of`)
        if self.overlay_up() {
            self.webs.unfocus(window);
        } else {
            self.webs.focus_tick(window);
        }
        // a page keeps the pointer's moves to itself: the window it is in
        // is the subject while the pointer is over it
        self.settle(window);
        self.page_cursor(window);
        self.webs.any_loading() || pages_were != (self.webs.any_loading(), self.webs.failures()) || dismissed || !self.page_keys.is_empty() || self.key_window() != keys_were
    }

    /// The pointer over a page: the page's cursor, set by us (WebKit's
    /// own never shows inside this window), when the page has said a new
    /// one -- as it says it (the frame its message woke), and at each tick.
    pub fn page_cursor(&mut self, window: &Window) {
        if !std::mem::take(&mut self.page_cursor_now) {
            return;
        }
        if let Some(w) = crate::web::native_mouse(window).and_then(|p| self.webs.window_at(p)) {
            crate::cursor::apply(self.webs.cursor(w));
        }
    }

    /// Is the pointer over a page? Then gpui's cursor rect must say
    /// nothing, and the page's cursor stands.
    pub fn over_page(&self, window: &Window) -> bool {
        !self.webs.is_empty() && crate::web::native_mouse(window).is_some_and(|p| self.webs.window_at(p).is_some())
    }

    /// Give the tiling this frame's measurements, refit any window whose
    /// tag changed shape (acme's winsettag), and follow the OS window's
    /// size (rowresize).
    pub fn measure(&mut self, viewport: gpui::Size<Pixels>, text: std::sync::Arc<gpui::TextSystem>) {
        // a tag's line (the tiling's font height) a little taller than a
        // body's
        let prop = f32::from(font_for(false).line_height) as i32;
        let font = f32::from(crate::text_element::tag_line_height()) as i32;
        let mono = f32::from(font_for(true).line_height) as i32;
        let mut tags = HashMap::new();
        let mut bodies = HashMap::new();
        for (w, win) in &self.node.state.windows {
            // (what it shows: a face's body is measured in its place)
            let (at, pane) = (win.shown(), win.showing());
            if pane.body == Body::Page(apex_core::Source::Url) {
                tags.insert(*w, (1, false)); // a page's header is one line
            } else if !win.tagexpand {
                tags.insert(*w, (1, false)); // acme: Up in the tag shrank it to one line
            } else if let Some((n, nl)) = self.tag_need.get(&ViewId::Tag(*w)) {
                tags.insert(*w, (*n as i32, *nl));
            }
            let term = matches!(pane.body, Body::Term(_));
            let lines = match self.layouts.get(&at.view()) {
                // (a document says how many lines it is as high as)
                Some(tl) => tl.span.unwrap_or(tl.total_lines.saturating_sub(tl.first_line)) as i32,
                None => pane.body_buffer().and_then(|b| self.node.state.buffer(b).ok()).map(|b| b.text.line_count() as i32).unwrap_or(1),
            };
            bodies.insert(*w, (win.mono, lines, term));
        }
        let row = f32::from(crate::text_element::tag_row_height()) as i32;
        self.node.tiling = Box::new(ClientInfo { font, row, prop, mono, tags, bodies, text });
        // the OS window
        // the row's top tag is drawn in the title bar (`title_bar`): its
        // line in the tiling is above the area, the columns start at its top
        let r = tiling::Rect::new(0, -(font + tiling::BORDER), (f32::from(viewport.width) - self.left()) as i32, (f32::from(viewport.height) - self.top()) as i32);
        if r.dx() > 0 && r.dy() > 0 && r != self.node.state.layout.r {
            let _ = self.node.resize_layout(&mut self.log, r);
        }
        // tags that wrap differently than their slot allows for
        let refit: Vec<WindowId> = self
            .node
            .state
            .layout
            .cols
            .iter()
            // those hidden behind a window grown to the whole column are
            // not drawn to be measured
            .flat_map(|c| c.wins.iter().filter(move |s| !c.hides(s.window)))
            .filter(|s| {
                self.tag_need.get(&ViewId::Tag(s.window)).is_some_and(|(n, nl)| {
                    let fit = tiling::tag_lines_fit(&*self.node.tiling, s.r.dy()).max(0);
                    tiling::taglines_rule(*n as i32, *nl, fit.max(s.taglines)) != s.taglines
                })
            })
            .map(|s| s.window)
            .collect();
        for w in refit {
            let before = self.node.state.layout.slot(w).copied();
            let _ = self.node.refit_window(&mut self.log, w);
            let after = self.node.state.layout.slot(w).copied();
            // acme's winresize: pull the mouse up as a tag closes under it,
            // push it down as a tag expands over it
            if let (Some(b), Some(a)) = (before, after) {
                let m = self.row_pt(self.last_mouse);
                let in_tag = |s: &apex_core::state::Slot, y: i32| s.r.x0 <= m.0 && m.0 < s.r.x1 && s.r.y0 <= y && y < s.tag_y1();
                let in_body = |s: &apex_core::state::Slot, y: i32| s.r.x0 <= m.0 && m.0 < s.r.x1 && s.body.y0 <= y && y < s.body.y1;
                let mut to = None;
                if in_tag(&b, m.1) && !in_tag(&a, m.1) {
                    to = Some(a.tag_y1() - 3);
                } else if in_body(&b, m.1) && in_tag(&a, m.1) {
                    to = Some(a.tag_y1() + 3);
                }
                if let Some(y) = to {
                    let at = point(self.last_mouse.x, px(y as f32 + self.top()));
                    self.pending = Some(Pending::Restore(at));
                    self.warp_wait = false;
                }
            }
        }
    }

    /// The column a view belongs to, for acme's activecol.
    fn column_of_view(&self, v: ViewId) -> Option<ColumnId> {
        match v {
            ViewId::ColTag(c) => Some(c),
            ViewId::Top => None,
            v => v.window().and_then(|w| self.node.state.layout.column_of(w)),
        }
    }

    /// Where acme's area starts: the top of the window, always. There is
    /// no title bar (the window's buttons are the sidebar's), so full
    /// screen is the whole screen.
    pub fn top(&self) -> f32 {
        self.bar_h()
    }

    /// Where acme's area starts across: right of the sidebar, while it
    /// is pinned. acme's layout is in its own coordinates, from the
    /// area's corner; the pointer and the pages are in the window's.
    pub fn left(&self) -> f32 {
        if self.sidebar_shown() {
            crate::shell::SIDEBAR_W
        } else {
            0.
        }
    }

    /// The sidebar is pinned: beside the content, which is laid out
    /// right of it. Unpinned it floats over the content when brought.
    pub fn sidebar_shown(&self) -> bool {
        crate::theme::sidebar()
    }

    pub(crate) fn row_pt(&self, p: Point<Pixels>) -> (i32, i32) {
        ((f32::from(p.x) - self.left()) as i32, (f32::from(p.y) - self.top()) as i32)
    }

    /// An event from the in-process server.
    pub fn pump(&mut self, ev: ServerEvent) {
        if let Backend::Local(server) = &mut self.backend {
            let props = server.pump(&mut self.log, &self.node, ev);
            self.clips.extend(server.take_clips());
            if let Some(w) = perform(&mut self.node, &mut self.log, props) {
                self.show(w);
            }
        }
        self.sync();
    }

    /// Everything the socket has queued from the server. Returns false
    /// when the connection is gone.
    pub fn poll_remote(&mut self, cx: &mut Context<Self>) -> bool {
        let Backend::Remote(link) = &mut self.backend else { return true };
        let alive = link.poll(&mut self.node, &mut self.log);
        let ended = link.ended.take();
        // (each said in the log, Help ▸ Show Logs: which session's
        // programs had the clipboard, and when)
        for text in &link.clips {
            crate::shell::log_line(&format!("{}: text put on the clipboard from the session ({} bytes)", self.url, text.len()));
        }
        self.clips.append(&mut link.clips);
        self.candidates.append(&mut link.candidates);
        // programs in the session's terminals reading the clipboard, or
        // putting an image there (`clipboard`)
        for (id, want) in std::mem::take(&mut link.clip_asks) {
            crate::shell::log_line(&format!("{}: a program asked for the clipboard ({want})", self.url));
            crate::clipboard::answer(link.io_plane(), id, &want, || cx.read_from_clipboard().and_then(|c| c.text()));
        }
        for (want, bytes) in std::mem::take(&mut link.clip_puts) {
            crate::shell::log_line(&format!("{}: a program put {want} on the clipboard ({} bytes)", self.url, bytes.len()));
            crate::clipboard::put(&want, &bytes);
        }
        if self.connected && !alive {
            crate::shell::log_line(&format!("link to {} ended", self.url));
        }
        if !alive {
            self.link_closed = true;
        }
        self.connected = alive;
        // a place in another session (a Goto or Switch just applied):
        // the tick switches, whether or not the window is being drawn
        if let Some(loc) = self.node.take_switches().pop() {
            self.pending_switch = Some(loc);
        }
        // the label follows a rename made anywhere (the metalog says)
        let (id, label) = (self.node.state.meta.id.clone(), self.node.state.meta.label.clone());
        if !id.is_empty() && self.url.id.as_deref() == Some(id.as_str()) && !label.is_empty() && self.url.session != label {
            self.url.session = label.clone();
            self.session = label;
            crate::shell::note_recent(&self.url);
        }
        let made = link.take_made();
        let outputs = link.take_outputs();
        // (a diagnostic window is made stashed, and stays there: its
        // news is a toast, its work its card's)
        for w in made {
            if !self.node.window_diagnostic(w) {
                self.show(w);
            }
        }
        // acme's rule for a program's output (xfidwrite's shouldscroll):
        // a window follows it when the point it went in at was on screen,
        // shown three quarters down as for a win; scrolled away, it stays
        for (b, at, end) in outputs {
            // (every body on the buffer, a face's as a window's own)
            let views: Vec<ViewId> = self.node.state.windows.values().flat_map(|x| x.bodies()).filter(|(_, p)| p.body_buffer() == Some(b)).map(|(at, _)| at.view()).collect();
            for v in views {
                // output before the insertion point moves it along
                if let Some(p) = self.iq1.get_mut(&v) {
                    if at < *p {
                        *p += end - at;
                    }
                }
                // on screen: from the origin, within the lines the window
                // holds, judged on the text as it is now (the last paint's
                // layout predates the newline just typed, and the chunk of
                // output before this one); or brought on screen by that
                // earlier chunk's show, still pending
                let origin = self.node.view_buffer(v).ok().and_then(|b| self.node.state.buffer(b).ok()).map(|b| b.view(v).origin).unwrap_or(0);
                let fits = self.layouts.get(&v).map(|l| (f32::from(l.bounds.size.height) / f32::from(l.line_height)).floor().max(1.) as usize).unwrap_or(0);
                // a document's lines are not each a row, nor all drawn (a
                // fold's are not, shut): it follows what comes when its end
                // was in sight -- scrolled to the bottom -- and not otherwise
                let doc = v.face().and_then(|at| self.node.pane(at)).is_some_and(|p| p.doc);
                let in_window = if doc {
                    let room = v.window().and_then(|w| self.strip_room.get(&w).copied()).unwrap_or(0.);
                    self.layouts.get(&v).is_some_and(|l| l.end_over(px(room)))
                } else {
                    self.text_of(v).is_some_and(|t| at >= origin && t.line_of(at.min(t.len())) < t.line_of(origin) + fits)
                };
                let pending = self.show_at.get(&v).is_some_and(|(q, _)| at <= *q);
                if in_window || pending {
                    // (a document's end at the foot of what shows, over its
                    // strip, as a conversation's is kept: four quarters)
                    let end = if doc { self.text_of(v).map_or(end, |t| t.len()) } else { end };
                    self.show_at.insert(v, (end, if doc { 4 } else { 3 }));
                }
            }
        }
        if let Some(name) = ended {
            // the session was ended under us: on to another tab, or the
            // window says so, offline
            self.connected = false;
            self.notice(&format!("session {name} ended\n"));
            self.leave_requested = true;
        }
        self.answer_asks();
        // where links in pages tools own go, as the owners said
        self.page_answers();
        // what the proposals just applied left to do: places to go (a
        // tool's Goto opens a file), tags to refit, the warp
        self.sync();
        // an Exit proposed from outside (apex exec Exit) closes the window
        if std::mem::take(&mut self.node.quit_requested) {
            crate::shell::log_line(&format!("Exit from outside: closing the window on {}", self.url));
            self.close_requested = true;
        }
        alive
    }

    pub fn show(&mut self, w: WindowId) {
        let v = self.node.body_view(w);
        self.node.seltext = Some(v);
        self.want_visible.insert(v);
        // the stashed window being worked in, in the stash's preview: shown
        // there, and left stashed
        if self.shelf.peeking() == Some(w) {
            return;
        }
        let _ = self.node.reveal(&mut self.log, w); // textshow: a window with no lines grows
    }

    pub(crate) fn send(&self, m: ClientMsg) {
        if let Backend::Remote(link) = &self.backend {
            link.send(&m);
        }
    }

    /// After a command: in-process, let the server perform what it was
    /// handed and close terminals whose windows are gone; over a socket,
    /// ship what we sequenced. Then catch up.
    pub fn after(&mut self) {
        match &mut self.backend {
            Backend::Local(server) => {
                let props = server.poll_execs(&mut self.log, &self.node);
                if let Some(w) = perform(&mut self.node, &mut self.log, props) {
                    self.show(w);
                }
                let mut shown = Vec::new();
                if let Backend::Local(server) = &mut self.backend {
                    // a rule's verb, B2'd: walk the rules here and now
                    for req in server.take_plumb_starts() {
                        shown.extend(plumb_local(server, &mut self.node, &mut self.log, req));
                    }
                }
                for w in shown {
                    self.show(w);
                }
                if let Backend::Local(server) = &mut self.backend {
                    server.close_orphan_terms(&mut self.log, &self.node);
                }
            }
            Backend::Remote(link) => link.flush(&self.log),
        }
        self.sync();
    }

    /// Input going to terminal `t`: while a full-screen program has it
    /// (the alternate screen), what is on it is the program's to redraw
    /// as the input may have it do, so a selection over it no longer
    /// says what it did -- it goes. (A shell's screen keeps it: the text
    /// stays where it was.)
    fn input_to(&mut self, t: TermId) {
        if !self.node.state.terms.get(&t).is_some_and(|x| x.alt) {
            return;
        }
        let w = self.node.state.windows.values().find(|w| w.body == Body::Term(t)).map(|w| w.id);
        if w.is_some() && self.term_sel.is_some_and(|(sw, _, _)| Some(sw) == w) {
            self.term_sel = None;
        }
    }

    fn term_key(&mut self, t: TermId, key: TermKey) {
        if self.refuses_input() {
            return;
        }
        self.input_to(t);
        match &mut self.backend {
            Backend::Local(server) => server.term_key(&mut self.log, t, &key),
            Backend::Remote(link) => link.send(&ClientMsg::TermKey { term: t, key }),
        }
    }

    /// Type text into a terminal: what is sent runs, where a paste would
    /// be held on the line by a shell that asked for bracketed paste.
    pub(crate) fn term_type(&mut self, t: TermId, text: String) {
        if self.refuses_input() {
            return;
        }
        self.input_to(t);
        match &mut self.backend {
            Backend::Local(server) => server.term_type(&mut self.log, t, &text),
            Backend::Remote(link) => link.send(&ClientMsg::TermType { term: t, text }),
        }
    }

    pub(crate) fn term_paste(&mut self, t: TermId, text: String) {
        if self.refuses_input() {
            return;
        }
        self.input_to(t);
        match &mut self.backend {
            Backend::Local(server) => server.term_paste(&mut self.log, t, &text),
            Backend::Remote(link) => link.send(&ClientMsg::TermPaste { term: t, text }),
        }
    }

    pub(crate) fn term_scroll(&mut self, t: TermId, delta: isize) {
        self.term_wheel(t, delta, None)
    }

    /// The wheel at a cell (`at`), which the program may be reading.
    fn term_wheel(&mut self, t: TermId, delta: isize, at: Option<(u16, u16)>) {
        self.input_to(t);
        match &mut self.backend {
            Backend::Local(server) => server.term_wheel(&mut self.log, t, delta, at),
            Backend::Remote(link) => link.send(&ClientMsg::TermScroll { term: t, delta: delta as i64, at }),
        }
        self.sync();
    }

    // ---- what the elements read ------------------------------------------

    pub fn source(&mut self, view: ViewId) -> Option<Source> {
        let b = self.node.view_buffer(view).ok()?;
        // a body's scrollbar, in the full ink as it moves
        let scroller = if view.is_body() {
            let at = self.node.state.buffer(b).ok()?.view(view).origin as u64;
            self.scroller(view, at)
        } else {
            (false, None)
        };
        // a body drawn as a document: read once a version, with its folds
        // that are open, its status for its foot, and the room its input
        // strip takes over its foot
        // (not of a body in a strip, which is not drawn: what it is to
        // show is still wanted when its column is wide)
        let stripped = {
            let layout = &self.node.state.layout;
            let column = match view {
                ViewId::ColTag(c) => layout.column(c),
                ViewId::Top => None,
                v => v.window().and_then(|w| layout.place_of(w)).map(|(ci, _)| &layout.cols[ci]),
            };
            column.is_some_and(|c| tiling::is_strip(c.r))
        };
        let want_visible = !stripped && !view.window().is_some_and(|w| self.glide.gliding(w)) && self.want_visible.remove(&view);
        let diff = view.face().filter(|_| view.is_body() && !stripped).and_then(|at| Some((at, self.diff_of(at)?))).map(|(at, view)| {
            let shut = view.files.iter().enumerate().filter(|(_, f)| self.diff_shut.contains(&(at, f.name().to_string()))).map(|(i, _)| i).collect();
            let messages = self.diff_messages(at, &view);
            crate::text_element::DiffSrc { view, shut, messages }
        });
        let doc = match view.face().filter(|_| view.is_body() && !stripped) {
            Some(at) => self.doc_of(at).map(|doc| {
                // a selection to be shown in a closed fold (Look found it
                // there) opens it
                if want_visible {
                    let q = self.node.selection(view).map_or(0, |s| s.0);
                    if let Some(f) = doc.doc.fold_of(q) {
                        self.doc_open.insert((at, f));
                    }
                }
                let mut open: Vec<usize> = self.doc_open.iter().filter(|o| o.0 == at).map(|o| o.1).collect();
                open.sort_unstable();
                // (its window's: the terminal's under a conversation)
                let foot = self.node.window_status(at.window).as_ref().and_then(crate::text_element::Foot::of);
                // (as this frame's render reckoned it: the layouts of the
                // last frame are gone by now, and said nothing here)
                let under = self.strip_room.get(&at.window).copied().unwrap_or(0.);
                let pictures = self.pictures_of(at, &doc.doc);
                // a conversation (what was asked is in it) at the
                // measure; any other document a wider one, or, made
                // Wide, as wide as its window
                let measure = if self.doc_wide.contains(&at) {
                    f32::INFINITY
                } else if doc.doc.prompts.is_empty() {
                    crate::doc::MEASURE_PAGE
                } else {
                    crate::doc::MEASURE
                };
                crate::text_element::DocSrc { doc, open, foot, under, pictures, measure }
            }),
            None => None,
        };
        let buf = self.node.state.buffer(b).ok()?;
        let v = buf.view(view);
        let tabstop = view.window().and_then(|w| self.node.state.window(w).ok()).map_or(crate::text_element::TABSTOP, |w| w.tabstop.max(1) as usize);
        let (mono, dirty, stale, working) = match view.window().filter(|_| view.is_body() || matches!(view, ViewId::Tag(_))) {
            Some(w) => {
                let win = self.node.state.window(w).ok()?;
                // a body's own; a tag's are of the body its window shows
                let at = view.face().unwrap_or_else(|| win.shown());
                let pane = win.pane_of(at.face)?;
                let body = pane.body_buffer().and_then(|b| self.node.state.buffer(b).ok());
                // dirty as Del asks about it: a transcript (a live, owned
                // or scratch window's) is never unsaved, however it changed
                // a directory typed in is dirty too, as acme's is: its
                // handle says so, and no more -- there is nothing of
                // it to put, and Del does not ask
                let typed_dir = body.is_some_and(|b| b.kind == WinKind::Dir && b.dirty());
                let dirty = self.node.window_uncommitted(w) || typed_dir;
                // changed on disk under what is not saved: of any
                // of its bodies, shown or not, as the fill is (a
                // directory's only once typed in: clean, it is listed
                // again itself)
                let stale = dirty && (win.bodies().any(|(b, p)| self.node.unsaved_of(b) && p.body_buffer().and_then(|b| self.node.state.buffer(b).ok()).is_some_and(|b| b.stale())) || (typed_dir && body.is_some_and(|b| b.stale())));
                // at work: a tool behind the window, or its page
                // loading -- its tag's name shimmers
                let web = pane.body == Body::Page(apex_core::Source::Url);
                // (not while its name is being typed in)
                let editing = self.tag_edit.as_ref().is_some_and(|e| e.window == w);
                let working = !editing && ((web && self.webs.loading(at)) || self.node.window_working(w));
                (win.mono, dirty, stale, working)
            }
            None => (false, false, false, false),
        };
        // a window's handle while it is notified (the session's square
        // says nothing of it: the tab's face does)
        let progress = match view {
            ViewId::Tag(w) => self.node.window_progress(w),
            _ => None,
        };
        // its icon in its handle's place, where the user has asked
        let icon = match view {
            ViewId::Tag(w) if crate::theme::tag_icons() => crate::icons::of_window(&self.node, w, dirty),
            _ => None,
        };
        let hl = self.hl.and_then(|(hv, lo, hi, k)| if hv == view { Some((lo, hi, k)) } else { None });
        // what B2 just ran, drawn as its sweep a moment more (none over
        // a sweep under way)
        let ran = match (hl, self.ran) {
            (None, Some((rv, lo, hi, at))) if rv == view => ran_fade(at.elapsed()).map(|f| (lo, hi, f)),
            _ => None,
        };
        // a tag's path held by B2, or just run by it: swept the same way
        let head_swept = match (view, self.head_b2, self.head_ran) {
            (ViewId::Tag(w), Some((hw, _)), _) if hw == w => Some(1.),
            (ViewId::Tag(w), None, Some((hw, at))) if hw == w => ran_fade(at.elapsed()),
            _ => None,
        };
        // what was just copied here, the band of light how far across it
        let lit = self.copied.and_then(|c| crate::shimmer::phase(c.since.elapsed()).map(|t| (c.at, t)));
        let copied = match lit {
            Some((crate::shimmer::Where::Text(cv, a, b), t)) if cv == view => Some((a, b, t)),
            _ => None,
        };
        let head_copied = match (view, lit) {
            (ViewId::Tag(w), Some((crate::shimmer::Where::Head(hw), t))) if hw == w => Some(t),
            _ => None,
        };
        // (a window taken by reference pulses whole, over its card:
        // `main.rs`)
        let bar_copied = None;
        // what a click would do, shown while ⌘ is held: not while a
        // copy is being said here (⌘C has ⌘ down, and the pointer may
        // be on the selection: it is the selection that is seen
        // crossed, and the hint is back when the band has gone)
        let hint = self.hint.filter(|_| lit.is_none()).and_then(|(hv, lo, hi, k)| if hv == view { Some((lo, hi, k)) } else { None });
        // a body scrolled by the pixel: moved up by its scroll into the top
        // row, and down by any pull past the start; forgotten once the
        // session's origin is not the one it was scrolled from
        let shift = match self.smooth.get(&view).copied() {
            Some(s) if s.origin == v.origin => s.px - s.over,
            Some(_) => {
                self.smooth.remove(&view);
                0.
            }
            None => 0.,
        };
        // a tag in a strip (a column folded or stashed) is its
        // box alone: no text laid out in no width, and nothing it would
        // scroll to is taken, so it is still wanted when the column is wide
        let layout = &self.node.state.layout;
        let column = match view {
            ViewId::ColTag(c) => layout.column(c),
            // a stashed window (in the stash's preview) is in none
            ViewId::Top => None,
            v => v.window().and_then(|w| layout.place_of(w)).map(|(ci, _)| &layout.cols[ci]),
        };
        if column.is_some_and(|c| tiling::is_strip(c.r)) {
            return Some(Source {
                shift: 0.,
                kind: Kind::of(view),
                head: None,
                mono,
                tabstop,
                dirty,
                stale,
                working,
                icon: icon.clone(),
                progress,
                fenced: false,
                hovered: false,
                calm: false,
                keyed: false,
                alias: None,
                round: (false, false),
                scroller: (false, None),
                hiding: false,
                key_caret: None,
                bare: false,
                text: apex_core::text::Text::new(""),
                sel: (0, 0),
                origin: 0,
                hl: None,
                ran: None,
                copied: None,
                head_copied: None,
                bar_copied: None,
                head_swept: None,
            hint: None,
                marks: Default::default(),
                strike: None,
                want_visible: false,
                show_at: None,
                doc: None,
                diff: None,
            });
        }
        Some(Source {
            shift,
            kind: Kind::of(view),
            head: match view {
                ViewId::Tag(w) => Some(self.tag_head(w)),
                ViewId::Top => Some(self.top_head()),
                _ => None,
            },
            mono,
            tabstop,
            dirty,
            stale,
            working,
            icon,
            progress,
            fenced: self.read_only(),
            scroller,
            // a tag with the pointer on it shows its commands plainly
            hovered: self.hover_view == Some(view),
            // its commands and its text kept for where the user is,
            // where that is asked for (`quiet`): the window with the
            // keys, and a tag the pointer is on
            calm: matches!(view, ViewId::Tag(w) if self.quiet(w)) && self.hover_view != Some(view),
            // the tag of the window with the keys: where a name glows
            keyed: matches!(view, ViewId::Tag(w) if self.key_window() == Some(w)),
            // and a quiet tag's text of no name called by how it starts,
            // where the window is folded to its tag: open, its text is
            // under the tag to be read, and the tag would say it twice
            alias: match view {
                ViewId::Tag(w) if self.quiet(w) && self.hover_view != Some(view) && layout.slot(w).is_none_or(|s| s.body.dy() <= 0) && !layout.is_stashed(w) => self.tag_alias(w),
                _ => None,
            },
            // a card's outer corners: a tag's top (and foot, folded to its
            // tag), a body's foot
            round: match view {
                // (a window that is its column too: a card as the rest)
                ViewId::Tag(w) => (true, layout.slot(w).is_none_or(|s| s.body.dy() <= 0) && !layout.is_stashed(w)),
                v if v.is_body() => (false, true),
                _ => (false, false),
            },
            // a window grown to the whole column with others behind it:
            // its handle square
            hiding: match view {
                // a column given the whole row, the others hidden
                ViewId::ColTag(c) => layout.full == Some(c) && layout.cols.len() > 1,
                _ => false,
            },
            // the keys' view: its caret the blue one, blinking
            // (not a tag's whose path is being picked: the caret is there)
            key_caret: (self.caret_view == Some(view) && !self.picker.as_ref().is_some_and(|p| view == ViewId::Tag(p.window))).then_some(self.caret_on),
            bare: view == ViewId::Top && self.top_bare(),
            text: buf.text.clone(),
            sel: (v.q0, v.q1),
            origin: v.origin,
            hl,
            ran,
            copied,
            head_copied,
            bar_copied,
            head_swept,
            hint,
            marks: match view.face().filter(|_| view.is_body()) {
                Some(at) => self.look_marks(at),
                None => Default::default(),
            },
            strike: match view {
                ViewId::Tag(w) => self.look_strike(w),
                _ => None,
            },
            // a window on its way scrolls to what it must show once it lands
            want_visible,
            show_at: if view.window().is_some_and(|w| self.glide.gliding(w)) { None } else { self.show_at.remove(&view) },
            doc,
            diff,
        })
    }

    /// What a window's tag shows before the user's words: its path, its
    /// label (an errors window's or a preview's kind when it has none),
    /// and apex's verbs for it.
    pub fn tag_head(&self, w: WindowId) -> Head {
        let n = &self.node;
        // what the tag names: the window's own body, whatever lens is on
        // it (`Node::named_by`); the lens is said after the path
        let (shown, at) = (n.shown(w), n.named_by(w));
        let kind = n.kind_of(at);
        let verbs = n.window_verbs(w);
        // and the tools' words for it, which the user cannot erase
        let words = apex_core::plumb::tag_words(&n.state.meta.rules, &n.window_path(w), n.window_kind(w), Some(shown), n.window_says(w));
        // (a diff nobody has named says which file it is showing)
        let label = crate::diffs::title(n, at).or_else(|| n.label_of(at)).or_else(|| match kind {
            WinKind::Errors => Some("Errors".into()),
            WinKind::Output => Some("Output".into()),
            _ => None,
        });
        // the lenses it has, on it or not (`Node::window_lenses`): each
        // its icon -- a tool's own set for it, else apex's for the
        // lenses it knows -- or its name; a preview in a window of its
        // own is said the same, on and not to be changed (Del closes it)
        let mut lenses: Vec<crate::text_element::LensChip> = n.window_lenses(w).into_iter().map(|l| {
                let (on, icon) = (l.on.is_some(), crate::icons::of_lens(n, &l.name, l.on.is_some()));
                crate::text_element::LensChip { filled: icon.as_ref().is_some_and(|i| i.1), mark: icon.map(|i| i.0), on, toggles: true, name: l.name }
            })
            .collect();
        if lenses.is_empty() && shown.face.is_none() && n.is_buffer_page(w) {
            let icon = crate::icons::of_lens(n, "preview", true);
            lenses.push(crate::text_element::LensChip { filled: icon.as_ref().is_some_and(|i| i.1), mark: icon.map(|i| i.0), name: "preview".into(), on: true, toggles: false });
        }
        let lensed = |h: Head| h.with_lenses(&lenses);
        // its status, for its pill at the row's right (cut short there
        // as the room it has asks)
        // how its work stands before its words (`activity`): wanting the
        // user while blocked, or done or failed and not yet seen; seen,
        // said plainly
        let chip = n.window_status(w).and_then(|s| Some(crate::text_element::StatusChip::of(s.text()?, crate::activity::look(n, w))));
        // work that says nothing of itself has a pill all the same: the
        // pill is what moves while a window works
        let chip = chip.or_else(|| n.window_working(w).then(|| crate::text_element::StatusChip { text: "Working".into(), asks: false, icon: None, tone: None }));
        // a notification with no status behind it (a tool that only
        // raised one) wants the user all the same, and has its pill:
        // nothing else in the tag says it
        let chip = chip.or_else(|| n.window_notified(w).then(|| crate::text_element::StatusChip { text: "Notified".into(), asks: false, icon: None, tone: Some(crate::activity::Tone::Done) }));
        // the path's picker down: the path being chosen, typed in place
        if let Some(p) = self.picker.as_ref().filter(|p| p.window == w) {
            return lensed(Head::picking_in(&p.dir, &p.filter, p.filter.cursor, crate::tagedit::caret_on(p.caret_since), label.as_deref(), chip, &verbs, &n.state.meta.cwd)).with_words(&words);
        }
        // a path in the session's directory from there on (only drawn so)
        lensed(Head::build_in(&n.where_of(at), label.as_deref(), chip, &verbs, !self.url_named(w), kind == WinKind::File && !n.scratch_of(at), &n.state.meta.cwd)).with_words(&words)
    }

    /// Body `at` as a diff, when it is drawn as one (`Pane::diff`): read
    /// from its text once a version of its buffer.
    pub fn diff_of(&mut self, at: FaceRef) -> Option<std::rc::Rc<apex_diff::view::View>> {
        let b = self.node.pane(at).filter(|p| p.diff)?.body_buffer()?;
        let buf = self.node.state.buffer(b).ok()?;
        match self.diff_cache.get(&at) {
            Some((cb, v, d)) if *cb == b && *v == buf.version => Some(d.clone()),
            _ => {
                let d = std::rc::Rc::new(apex_diff::view::view(&buf.text.to_string()));
                self.diff_cache.insert(at, (b, buf.version, d.clone()));
                Some(d)
            }
        }
    }

    /// The commits' messages in body `at`, a diff read as `view`: read
    /// once a version of its buffer.
    fn diff_messages(&mut self, at: FaceRef, view: &apex_diff::view::View) -> std::rc::Rc<Vec<crate::text_element::DiffMessage>> {
        let Some(buf) = self.node.pane(at).and_then(|p| p.body_buffer()).and_then(|b| self.node.state.buffer(b).ok().map(|x| (b, x))) else { return Default::default() };
        let (b, buf) = buf;
        match self.diff_said.get(&at) {
            Some((cb, v, m)) if *cb == b && *v == buf.version => m.clone(),
            _ => {
                let m = std::rc::Rc::new(crate::text_element::DiffMessage::read(&buf.text.to_string(), view));
                self.diff_said.insert(at, (b, buf.version, m.clone()));
                m
            }
        }
    }

    /// Body `at` as a document, when it is drawn as one (`Pane::doc`):
    /// read from its text once a version of its buffer.
    pub fn doc_of(&mut self, at: FaceRef) -> Option<std::rc::Rc<crate::doc::Cached>> {
        let b = self.node.pane(at).filter(|p| p.doc)?.body_buffer()?;
        let buf = self.node.state.buffer(b).ok()?;
        match self.doc_cache.get(&at) {
            Some((cb, v, d)) if *cb == b && *v == buf.version => Some(d.clone()),
            _ => {
                let d = std::rc::Rc::new(crate::doc::Cached::new(crate::doc::Doc::parse(&buf.text.to_string())));
                self.doc_cache.insert(at, (b, buf.version, d.clone()));
                Some(d)
            }
        }
    }

    /// A document's images as read so far, one of its figures each
    /// (`DocSrc::pictures`); those not yet asked for are asked for now,
    /// of the session's host, from the document's directory -- its
    /// file's, or the one a conversation is called by. Nothing where it
    /// has no image that is a figure, which is most.
    fn pictures_of(&mut self, at: FaceRef, doc: &crate::doc::Doc) -> Vec<Option<crate::pictures::Picture>> {
        use crate::doc::What;
        if !doc.figures.iter().any(|f| matches!(f.what, What::Image { .. })) {
            return Vec::new();
        }
        let dir = apex_core::node::base_of(&self.node.path_of(at));
        let Acme { pictures, backend, wake, .. } = self;
        doc.figures
            .iter()
            .map(|f| match &f.what {
                What::Image { path, .. } => pictures.get(&dir, path, |path, mark, landed, watch| {
                    // read and decoded on a thread of its own, now and as
                    // its file changes; the UI is woken to draw it
                    let plane = match backend {
                        Backend::Remote(link) => Some(link.io_plane()),
                        Backend::Local(_) => None,
                    };
                    let wake = wake.clone();
                    std::thread::spawn(move || {
                        crate::pictures::follow(plane, &path, mark, &watch, &mut |read| {
                            landed.lock().unwrap().push((path.clone(), read));
                            if let Some(wake) = &wake {
                                wake();
                            }
                        });
                    });
                }),
                What::Diagram(_) => None,
            })
            .collect()
    }

    /// What B3 at `i` in `view` takes with nothing swept (`look_range`);
    /// in a document, on a link, where the link goes -- its destination
    /// in the source, not its label -- and elsewhere no more than is
    /// drawn together there (a name in `**`, without them).
    fn look_range_in(&mut self, view: ViewId, t: &Text, i: usize) -> (usize, usize) {
        let doc = view.face().filter(|_| view.is_body()).and_then(|at| self.doc_of(at));
        // a window's name, `%12%conversation:3`, whole, as the host
        // takes it (`Node::reference_at`)
        let named = self.body_of(view).and_then(|at| {
            let n = t.line_of(i.min(t.len()));
            let (s, e) = t.line_range(n)?;
            let line: Vec<char> = t.slice(s, e).chars().collect();
            let dir = apex_core::node::base_of(&self.node.path_of(at));
            self.node.reference_at(&line, i.saturating_sub(s), &|p| if p.starts_with('/') { p.to_string() } else { format!("{dir}{p}") }).map(|(a, z)| (s + a, s + z))
        });
        let Some(doc) = doc else { return named.unwrap_or_else(|| look_range(t, i)) };
        // an image that is all of its line: where it is from, wherever
        // on it; a diagram's line has no text, and nothing to take
        if doc.doc.figure_at(i).is_some() {
            return doc.doc.image_at(i).unwrap_or((i, i));
        }
        if let Some(dest) = doc.doc.link_at(i) {
            return dest;
        }
        if let Some(named) = named {
            return named;
        }
        Self::drawn_run(&doc.doc, t, i, look_range)
    }

    /// A click's word in a document, as `run` finds it in what is drawn:
    /// on past an escape's backslash, which is not (`ref\_.rs`, as a
    /// prompt's `ref_.rs` is written), and otherwise no more than is
    /// drawn together about `i`.
    fn drawn_run(doc: &crate::doc::Doc, t: &Text, i: usize, run: impl Fn(&Text, usize) -> (usize, usize)) -> (usize, usize) {
        if let Some(d) = doc.escapes_at(i).then(|| apex_core::expand::drawn(t, i)).flatten() {
            let (a, z) = run(&d.text, d.to(i));
            let (from, to) = d.from(a, z);
            if to - from > z - a {
                return (from, to);
            }
        }
        Self::drawn_part(doc, i, run(t, i))
    }

    /// The words of `(a, z)` in `view`, as B2 and B3 send them: in a
    /// document, as they are drawn.
    fn words_in(&mut self, view: ViewId, t: &Text, (a, z): (usize, usize)) -> String {
        let doc = view.face().filter(|_| view.is_body()).and_then(|at| self.doc_of(at));
        match doc.filter(|d| d.doc.escapes_at(a)).and_then(|_| apex_core::expand::drawn(t, a)) {
            Some(d) if t.line_of(z) == t.line_of(a) => d.text.slice(d.to(a), d.to(z)),
            _ => t.slice(a, z),
        }
    }

    /// A click's word `r` in a document, kept to what is drawn together
    /// about `i`.
    fn drawn_part(doc: &crate::doc::Doc, i: usize, r: (usize, usize)) -> (usize, usize) {
        // a figure: nothing, its line's words being no text there
        if doc.figure_at(i).is_some() {
            return (i, i);
        }
        match doc.drawn_about(i) {
            Some((a, z)) => (r.0.clamp(a, z), r.1.clamp(a, z)),
            None => r,
        }
    }

    /// Where B3 let go at `off` in `view` goes, when that is a link of a
    /// document clicked (`Doc::follows`): reckoned from the document's
    /// directory -- its file's, or the one a conversation is called by,
    /// where its images are read from (`pictures_of`). None for a sweep,
    /// for a click in what is selected, and off any link.
    fn link_dest(&mut self, view: ViewId, off: usize) -> Option<crate::doc::Dest> {
        let at = view.face().filter(|_| view.is_body())?;
        let doc = self.doc_of(at)?;
        let swept = self.explicit_range_at(Drag { view, anchor: off }).is_some();
        let dir = apex_core::node::base_of(&self.node.path_of(at));
        doc.doc.follows(off, swept, &dir)
    }

    /// B3 on a link of the document in `view`: gone to where it goes. A
    /// heading of the document itself is gone to here. Anything else is
    /// plumbed, as B3 on the same text written out would be -- a file's
    /// path (and its line), a URL, a place's address -- so the session's
    /// rules say what opens it; with no place in a buffer said, since the
    /// text is not what is under the pointer. A markdown file linked
    /// from a file's document is to come up as its own document, and a
    /// fragment names a heading in it: both are seen to when its window
    /// is there (`follow_tick`). From a conversation a markdown file
    /// opens as any file does.
    fn follow_doc_link(&mut self, view: ViewId, dest: crate::doc::Dest) {
        use crate::doc::Dest;
        let Some(at) = view.face().filter(|_| view.is_body()) else { return };
        if let Dest::Heading(name) = &dest {
            self.goto_heading(at, name);
            self.after();
            return;
        }
        let Some(text) = dest.text() else { return };
        if let Dest::File { path, heading, .. } = &dest {
            let of_file = self.node.kind_of(at) == WinKind::File && !self.node.live_of(at);
            let view = dest.markdown() && of_file;
            self.followed = (view || heading.is_some()).then(|| Followed { path: path.clone(), view, viewed: false, heading: heading.clone(), since: std::time::Instant::now() });
        }
        self.look_at(self.ctx_of(view), &text, None, None, None, false, None);
    }

    /// The file a link was followed to (`followed`), once a window is on
    /// it: `View` run there, where it is to be a document, as ⌘↩ on it
    /// would be -- asked once, and not of a window shown another way
    /// already; and, shown as the link wants it, the heading its fragment
    /// names gone to. Given up after `FOLLOW_WAIT`: a file that does not
    /// open, or opens under another name, is left alone.
    fn follow_tick(&mut self) {
        let Some(f) = self.followed.clone() else { return };
        if f.since.elapsed() > FOLLOW_WAIT {
            self.followed = None;
            return;
        }
        // (a body on the file, a window's own or a face's: its document
        // is a face on its text)
        let on = |a: &Self, doc: bool| a.node.state.windows.values().flat_map(|x| x.bodies()).find(|(at, p)| p.doc == doc && !p.is_page() && p.body_buffer().is_some() && a.node.path_of(*at) == f.path).map(|(at, _)| at);
        let (as_doc, as_text) = (on(self, true), on(self, false));
        let shown = match (as_doc, as_text) {
            (Some(d), _) => Some(d),
            // (its window showing something else already)
            (None, Some(at)) if !f.view || self.node.shown(at.window) != at => Some(at),
            (None, Some(at)) => {
                if !f.viewed {
                    let _ = self.node.exec(&mut self.log, at.ctx(), "View");
                    if let Some(f) = self.followed.as_mut() {
                        f.viewed = true;
                    }
                }
                None
            }
            (None, None) => None,
        };
        if let Some(at) = shown {
            self.followed = None;
            if let Some(name) = &f.heading {
                self.goto_heading(at, name);
            }
        }
    }

    /// The heading a fragment names (`Doc::heading_named`: GitHub's names
    /// for them) in body `at`'s text: its line selected and put at the
    /// top, as an outline's entry takes one there. A name no heading has:
    /// the text's top, and nothing said.
    fn goto_heading(&mut self, at: FaceRef, name: &str) {
        let v = at.view();
        let text = self.view_text(v);
        let line = |d: &crate::doc::Doc| d.heading_named(&text, name).and_then(|h| d.lines.get(d.headings[h].line)).map(|l| (l.start, l.end));
        let found = match self.doc_of(at) {
            Some(d) => line(&d.doc),
            // (a file's own window: read here for its headings alone)
            None => line(&crate::doc::Doc::parse_by(&text, &|_| false)),
        };
        let (q0, q1) = found.unwrap_or((0, 0));
        let _ = self.node.select(&mut self.log, v, q0, q1);
        // in a fold that is closed: opened, as Look opens one it lands in
        if let Some(fold) = self.doc_of(at).and_then(|d| d.doc.fold_of(q0)) {
            self.doc_open.insert((at, fold));
        }
        self.forget_smooth(v);
        self.set_origin(v, q0);
    }

    /// The code block of a document under `pos`, and whether `pos` is on
    /// its copy handle (`TextLayout::code_at`): none under an overlay, or
    /// off a document's body.
    fn code_at(&self, pos: Point<Pixels>) -> Option<(FaceRef, u32, bool)> {
        let Some((Target::View(v), Region::Text(_))) = self.locate(pos) else { return None };
        let at = v.face().filter(|_| v.is_body())?;
        self.layouts.get(&v)?.code_at(pos).map(|(code, on)| (at, code, on))
    }

    /// What the copy handle of body `w`'s document is drawn by, while
    /// the pointer is on a code block of it: where the pointer is (the
    /// block under it is found again as the lines are drawn), and the
    /// block whose handle says it has copied, until when.
    pub fn code_handle(&self, w: FaceRef) -> Option<(Point<Pixels>, Option<(u32, std::time::Instant)>)> {
        self.code_hover.filter(|h| h.0 == w)?;
        let says = self.code_copied.filter(|c| c.0 == w).map(|c| (c.1, c.2 + crate::text_element::HANDLE_SAYS)).filter(|c| c.1 > std::time::Instant::now());
        Some((self.pointer.unwrap_or(self.last_mouse), says))
    }

    /// B1 on a code block's copy handle: the block's code (`Doc::code`:
    /// what it draws, no fence and no indent of what it is in) into the
    /// snarf buffer and the clipboard, as a page's handle put it there
    /// (`snarf_text`), and the handle says so for a moment.
    fn copy_code(&mut self, w: FaceRef, code: u32) {
        let text = self.view_text(w.view());
        let Some(code_text) = self.doc_of(w).and_then(|d| d.doc.code(&text, code as usize)) else { return };
        // the block's lines crossed by the band, as any text copied is
        if let Some((q0, q1)) = self.doc_of(w).and_then(|d| {
            let (a, z) = d.doc.codes.get(code as usize)?.lines;
            Some((d.doc.lines.get(a)?.start, d.doc.lines.get(z.checked_sub(1)?)?.end))
        }) {
            self.copied_at(crate::shimmer::Where::Text(w.view(), q0, q1));
        }
        self.code_copied = Some((w, code, std::time::Instant::now()));
        self.snarf_text(code_text);
    }

    /// `text` into the session's snarf buffer, and the clipboard with it.
    /// Something was copied, there: the band of light crosses it.
    /// (A window's tag and an outline's row are taken by reference:
    /// pulsed, not crossed.)
    pub(crate) fn copied_at(&mut self, at: crate::shimmer::Where) {
        use crate::shimmer::Where;
        self.copied = Some(crate::shimmer::Copied { at, since: std::time::Instant::now() });
        crate::shimmer::set_pulsed(matches!(at, Where::Bar(_) | Where::Row(..)));
    }

    /// The selection of view `v` was taken by a reference to it (`Addr`):
    /// it pulses.
    pub(crate) fn referred_sel(&mut self, v: ViewId) {
        self.copied_sel(v);
        crate::shimmer::set_pulsed(true);
    }

    /// The selection of view `v` was copied: said over it, if there is
    /// any of it.
    pub(crate) fn copied_sel(&mut self, v: ViewId) {
        if let Ok((q0, q1)) = self.node.selection(v) {
            if q0 < q1 {
                self.copied_at(crate::shimmer::Where::Text(v, q0, q1));
            }
        }
    }

    pub(crate) fn snarf_text(&mut self, text: String) {
        let _ = self.node.append(&mut self.log, Shard::Layout, Op::Layout(LayoutOp::Snarf { text: text.clone() }));
        self.clips.push(text);
        self.after();
    }

    /// The body a view is of: its own, or, a tag's, the one its window
    /// shows.
    pub(crate) fn body_of(&self, view: ViewId) -> Option<FaceRef> {
        view.face().or_else(|| view.window().map(|w| self.node.shown(w)))
    }

    pub fn view_text(&self, view: ViewId) -> String {
        self.node
            .view_buffer(view)
            .ok()
            .and_then(|b| self.node.state.buffer(b).ok())
            .map(|b| b.text.to_string())
            .unwrap_or_default()
    }

    /// The view is at a whole line again, not scrolled between two.
    pub fn forget_smooth(&mut self, view: ViewId) {
        self.smooth.remove(&view);
    }

    pub fn set_origin(&mut self, view: ViewId, origin: usize) {
        let _ = self.node.set_origin(&mut self.log, view, origin);
    }

    pub fn term_resize(&mut self, term: TermId, cols: u16, rows: u16) {
        // a window on its way keeps its terminal's size until it lands
        let w = self.node.state.windows.values().find(|w| w.body == Body::Term(term)).map(|w| w.id);
        if w.is_some_and(|w| self.glide.gliding(w)) {
            return;
        }
        let same = self.node.state.terms.get(&term).is_some_and(|t| t.cols == cols && t.rows == rows);
        match &mut self.backend {
            // (told even so: a size it was holding for later is let go)
            Backend::Local(server) => server.term_resize(&mut self.log, term, cols, rows),
            Backend::Remote(_) if same => {}
            Backend::Remote(link) => link.send(&ClientMsg::TermResize { term, cols, rows }),
        }
        // the size it has (every frame asks): nothing was said, and there
        // is nothing to bring up to date
        if same {
            return;
        }
        self.sync();
    }

    // ---- hit testing ---------------------------------------------------------

    pub(crate) fn locate(&self, pos: Point<Pixels>) -> Option<(Target, Region)> {
        // the stash's preview lies over everything: over it, only the
        // window it shows is there
        let only = self.shelf.peeking().filter(|_| self.shelf.preview_at.get().is_some_and(|b| b.contains(&pos)));
        // any other overlay (a toast, a panel, a list) hides what is under
        // it: the pointer there is on none of acme's texts -- no ⌘/⌥ pill
        // on the window behind a toast
        if only.is_none() && self.over_overlay(pos) {
            return None;
        }
        let mine = |w: WindowId| only.is_none_or(|o| o == w);
        if let Some((w, _)) = self.web_bars.iter().find(|(w, b)| mine(w.window) && b.contains(&pos)) {
            return Some((Target::Web(*w), Region::WebScrollbar));
        }
        for (w, l) in &self.term_layouts {
            if !mine(*w) || !l.bounds.contains(&pos) {
                continue;
            }
            let t = match self.node.state.window(*w).ok()?.body {
                Body::Term(t) => t,
                _ => continue,
            };
            if l.scrollbar.contains(&pos) {
                return Some((Target::Term(*w, t), Region::TermScrollbar));
            }
            let (c, r) = l.cell_at(pos);
            return Some((Target::Term(*w, t), Region::Term(c, r)));
        }
        // an input strip floats over its window's body: it first
        let strips = self.layouts.iter().filter(|(v, _)| v.is_input());
        for (v, l) in strips.chain(self.layouts.iter().filter(|(v, _)| !v.is_input())) {
            if (only.is_some() && v.window() != only) || !l.bounds.contains(&pos) {
                continue;
            }
            if l.scrollbar.is_some_and(|b| b.contains(&pos)) {
                return Some((Target::View(*v), Region::Scrollbar));
            }
            if l.layout_box.is_some_and(|b| b.contains(&pos)) {
                return Some((Target::View(*v), Region::LayoutBox));
            }
            if let Some(a) = l.atom_at(pos) {
                return Some((Target::View(*v), Region::Atom(a)));
            }
            return Some((Target::View(*v), Region::Text(l.offset_at(pos))));
        }
        None
    }

    /// Is `pos` on an overlay (a toast, a panel, a list) other than the
    /// stash's preview, which is a window to work in? The pointer there
    /// leaves the keys and the ring where they were (`Place::Overlay`).
    pub(crate) fn over_overlay(&self, pos: Point<Pixels>) -> bool {
        let peeked = self.shelf.peeking().is_some() && self.shelf.preview_at.get().is_some_and(|b| b.contains(&pos));
        !peeked && self.overlay_bounds.borrow().iter().any(|(b, _)| b.contains(&pos))
    }

    fn ctx_of(&self, view: ViewId) -> ExecCtx {
        match view {
            // a word in a window's tag is run in the body it shows
            ViewId::Tag(w) => self.node.ctx_of(w),
            ViewId::ColTag(c) => ExecCtx::Column(c),
            ViewId::Top => ExecCtx::Top,
            // in a body or its strip, there
            v => v.face().map_or(ExecCtx::Top, |at| at.ctx()),
        }
    }

    pub(crate) fn text_of(&self, view: ViewId) -> Option<Text> {
        let b = self.node.view_buffer(view).ok()?;
        Some(self.node.state.buffer(b).ok()?.text.clone())
    }

    /// A body scrolled `dy` pixels down (up when negative) under the
    /// trackpad, as a native view scrolls: by the pixel, whole lines crossed
    /// becoming the session's first line; carried on by the system's
    /// momentum, which arrives as more of the same after the finger lifts;
    /// and past either end -- the start, or the last line at the top, acme's
    /// end -- against a rubber band that a finger holds and that springs back
    /// once none does. A gesture moving back towards the text gives back
    /// what it pulled first.
    fn smooth_scroll(&mut self, v: ViewId, dy: f32, phase: TouchPhase, cx: &mut Context<Self>) {
        let Ok(b) = self.node.view_buffer(v) else { return };
        let origin = self.node.state.buffer(b).map(|b| b.view(v).origin).unwrap_or(0);
        let Some(l) = self.layouts.get(&v) else { return };
        if l.rows.is_empty() {
            return;
        }
        let lh = f32::from(l.line_height).max(1.);
        let h = f32::from(l.bounds.size.height).max(lh);
        // the rows as the scroll counts them, each a line of one height:
        // the one the origin is on, those laid out below it and a screen of
        // them above; and, where the rows laid out do not reach the start
        // or the end of the text, that far from it as the scroll can tell
        let at = l.rows.partition_point(|&r| r <= origin).saturating_sub(1);
        let base = if l.rows[0] == 0 { 0 } else { 1 << 20 };
        let line = base + at;
        let total = if l.rows_end { base + l.rows.len() } else { usize::MAX / 2 };
        // (a document's rows are each as high as they are)
        let px_of = |i: usize| l.row_px.get(i).copied().unwrap_or(lh).max(1.);
        let below: Vec<f32> = (at..l.rows.len()).map(px_of).collect();
        let above: Vec<f32> = (0..at).rev().map(px_of).collect();
        let s = match self.smooth.get(&v).copied() {
            Some(s) if s.origin == origin => s,
            _ => Smooth::at(origin),
        };
        // how long since this body's last scroll, for momentum's speed
        let now = std::time::Instant::now();
        let dt = self.wheel_at.insert(v, now).map(|t| now.duration_since(t).as_secs_f32()).unwrap_or(1. / 60.);
        let (mut s, new) = s.scroll(dy, phase, dt, line, total, &below, &above, lh, h);
        let to = if new == line { origin } else { l.rows[new.saturating_sub(base).min(l.rows.len() - 1)] };
        if to != origin {
            self.set_origin(v, to);
        }
        s.origin = to;
        let loose = !s.finger && (s.over != 0. || s.vel != 0.);
        self.smooth.insert(v, s);
        if loose {
            self.spring(cx);
        }
        cx.notify();
    }

    /// Bodies pulled past an end with no finger on them go back, as a
    /// native view's do: a little each frame, quickly at first.
    fn spring(&mut self, cx: &mut Context<Self>) {
        if self.springing {
            return;
        }
        self.springing = true;
        let mut last = std::time::Instant::now();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(std::time::Duration::from_millis(8)).await;
            // the spring runs on the time that passed, not on the ticks
            let now = std::time::Instant::now();
            let dt = now.duration_since(last).as_secs_f32();
            last = now;
            let going = cx
                .update(|cx| {
                    this.update(cx, |acme, cx| {
                        let mut any = false;
                        for s in acme.smooth.values_mut() {
                            any |= s.settle(dt);
                        }
                        cx.notify();
                        if !any {
                            acme.springing = false;
                        }
                        any
                    })
                    .unwrap_or(false)
                });
            if !going {
                break;
            }
        })
        .detach();
    }

    /// Scrolled by `delta` rows, as acme scrolls by the rows of its frame
    /// (a long line is many of them): the last row can come to the top.
    fn scroll_by(&mut self, view: ViewId, delta: i64) {
        let Ok(b) = self.node.view_buffer(view) else { return };
        let origin = self.node.state.buffer(b).map(|b| b.view(view).origin).unwrap_or(0);
        let Some(l) = self.layouts.get(&view) else { return };
        let to = l.row_from(origin, delta);
        if to != origin {
            self.set_origin(view, to);
        }
    }

    // ---- mouse ---------------------------------------------------------------

    /// plan9port mapping for laptops: option-click is B2, command-click is B3.
    fn logical_button(&mut self, e: &MouseDownEvent) -> MouseButton {
        let b = laptop_button(e);
        if e.button == MouseButton::Left {
            self.mouse.left_as = Some(b);
        }
        b
    }

    pub fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // a press: the trackpad's chord before it stands as it is
        self.trackpad_chord(ChordEvent::ButtonDown, cx);
        // looking under a lens: what shows takes no clicks
        if self.peeked().is_some() {
            return;
        }
        // a window held while a drop goes to the host takes no clicks
        // (its panel's Stop is its own)
        if self.locate(e.position).and_then(|(t, _)| t.window()).is_some_and(|w| self.held.contains_key(&w)) {
            return;
        }
        // B1 on a window's status's pill: the status cleared
        if e.button == MouseButton::Left {
            let on = self.status_pills.borrow().iter().find(|(_, b)| b.contains(&e.position)).map(|(w, _)| *w);
            if let Some(w) = on {
                self.clear_status(w);
                cx.notify();
                return;
            }
        }
        self.flash_watching(cx);
        self.standing_card = false;
        // a click: the caret solid again, wherever it lands
        self.caret_since = std::time::Instant::now();
        self.caret_on = true;
        // and any look as you type over (typing in the argument again
        // begins another, from where the selection is then)
        self.looking = None;
        self.look_ended = None;
        // a click in acme's part of the window takes the keyboard back
        // from any page that had it, and from the window itself when a
        // view that had it went and left it there: not only while pages
        // are up, since the loss outlives them
        crate::web::focus_ui(window);
        // a click off the address being typed leaves it as it was, and
        // so does one off the session's name; one off the sessions
        // dropped down puts them away
        self.url_edit = None;
        self.session_edit = None;
        self.session_menu = false;
        // one off the whole outline, pinned by its lane, puts it away
        // (a row's press is the row's, and does not come here)
        if self.outline.whole && !self.outline.panel_at.get().is_some_and(|b| b.contains(&e.position)) {
            self.outline_close();
        }
        // and one off a tag's field puts it away, what was typed taken
        // (`tag_edit_commit`), the click then going on to what it is on;
        // one off the path's picker puts it away
        self.tag_edit_commit();
        self.picker_due = None;
        self.atom_down = None;
        if self.picker.take().is_some() || self.cwd_picker.take().is_some() || self.web_picker.take().is_some() {
            cx.notify();
        }
        // and one off ^F's list puts it away (its rows take their own)
        if self.completion.take().is_some() {
            cx.notify();
        }
        // and one off the command palette puts it away
        if self.commands.take().is_some() {
            cx.notify();
            return;
        }
        if self.finder.is_some() {
            self.close_finder(cx); // a click anywhere else dismisses it
            return;
        }
        if self.quick.is_some() {
            self.close_quick(cx); // as the finder: a click elsewhere
            return;
        }
        if self.selector.is_some() {
            // a click anywhere else dismisses the dropdown
            self.close_selector(cx);
            return;
        }
        if self.menu.is_some() {
            return; // held open by its button; nothing else until it closes
        }
        if matches!(self.logical_button_peek(e), MouseButton::Navigate(_)) {
            let button = self.logical_button(e);
            // B4 on a layout box (shift-B1 on a laptop): the window down to
            // its tag, the column a strip -- folded where they stand
            let boxed = match self.locate(e.position) {
                Some((Target::View(ViewId::Tag(w)), Region::LayoutBox)) => Some(BoxTarget::Win(w)),
                Some((Target::View(ViewId::ColTag(c)), Region::LayoutBox)) => Some(BoxTarget::Col(c)),
                _ => None,
            };
            if let Some(bt) = boxed {
                self.fold_box(bt, button, false, cx);
                return;
            }
            let at = match self.locate(e.position) {
                Some((Target::View(v), _)) => v.window(),
                Some((Target::Term(w, _), _)) => Some(w),
                Some((Target::Web(w), _)) => Some(w.window),
                None => None,
            };
            if let Some(w) = at {
                self.attend(w);
                self.menu_open(w, e.position, window);
            }
            cx.notify();
            return;
        }
        self.pointer = None;
        self.last_mouse = e.position;
        // B1 on a code block's copy handle, in a document: its code
        // copied, and nothing selected by the click
        if self.logical_button_peek(e) == MouseButton::Left && !self.held_any() {
            // on the pill between a diff's hunks: what it hides, shown
            if self.diff_press(e.position) {
                cx.notify();
                return;
            }
            if let Some((w, code, true)) = self.code_at(e.position) {
                self.code_hover = Some((w, code, true));
                self.copy_code(w, code);
                cx.notify();
                return;
            }
        }
        // a command's dot by its prompt: the buttons on the command
        if self.run_dot_down(e.position, self.logical_button_peek(e), cx) {
            return;
        }
        // a stop beside its line, in a lane: B1 selects what it is of,
        // and has a row's chords
        if self.outline_dot_down(e.position, self.logical_button_peek(e), cx) {
            return;
        }
        // the left button going down cannot already be down: a sweep still
        // held from it is one whose release never came, and it would keep
        // this press off a layout box and make B2 or B3 a chord
        if e.button == MouseButton::Left {
            self.mouse.b1 = None;
            self.mouse.autoscroll = None;
            self.mouse.term_drag = None;
            self.head_b1 = None;
            self.head_snarfed = false;
        }
        let button = self.logical_button(e);
        self.mouse.mods = e.modifiers;
        if button == MouseButton::Middle {
            self.head_b2 = None;
        }
        if self.chord(button, cx) {
            cx.notify();
            return;
        }
        let Some((target, region)) = self.locate(e.position) else { return };
        // a click in a window attends to it: its notification goes
        if let Some(w) = target.window() {
            self.attend(w);
        }
        // the session's own square, while a tool wants the user: the oldest
        // notification is taken, and the pointer goes where it points
        if let (Target::View(ViewId::Top), Region::LayoutBox, MouseButton::Left) = (target, region, button) {
            if self.notification_head().is_some() {
                self.take_notification(cx);
                return;
            }
        }
        // the top row past its text, bare ground: B1 there puts the caret
        // at the end, as in any tag, and a drag from there moves the Mac
        // window, as a title bar does
        if let (Target::View(ViewId::Top), Region::Text(q), MouseButton::Left) = (target, region, button) {
            let plain = !(e.modifiers.platform || e.modifiers.alt || e.modifiers.control || e.modifiers.shift);
            let at_end = self.text_of(ViewId::Top).is_some_and(|t| q >= t.len() || t.char_at(q) == '\n');
            let past = self.layouts.get(&ViewId::Top).and_then(|l| l.point_of(q)).is_some_and(|p| e.position.x > p.x + px(6.));
            if plain && e.click_count == 1 && at_end && past {
                let _ = self.node.select(&mut self.log, ViewId::Top, q, q);
                self.after();
                cx.notify();
                window.start_window_move();
                return;
            }
        }
        // the second click of a double-click on a tag whose picker the
        // first brought down: the path a field, wherever it lands (the
        // tag shows the folder being typed in by now, not the name)
        if let Some((pw, at, on)) = self.picker_opened.take() {
            if e.click_count >= 2 && button == MouseButton::Left && at.elapsed() < crate::tagedit::DOUBLE && target == Target::View(ViewId::Tag(pw)) {
                let _ = on;
                self.picker = None;
                self.tag_edit_start(pw, crate::tagedit::Part::Path, cx);
                return;
            }
        }
        // a process's pill in the session's tag
        if let (Target::View(ViewId::Top), Region::Atom(a)) = (target, region) {
            self.press_proc(a, button, cx);
            return;
        }
        // the head of a window's tag: its path, label and verbs
        if let (Target::View(ViewId::Tag(w)), Region::Atom(a)) = (target, region) {
            if self.mouse.b1.is_none() && self.mouse.b2.is_none() {
                self.press_atom(w, a, button, e.click_count, window, cx);
                return;
            }
        }
        // a layout box: acme's coldragwin/rowdragcol wait for the release
        if let (Target::View(v), Region::LayoutBox) = (target, region) {
            if self.mouse.b1.is_none() {
                let bt = match v {
                    ViewId::Tag(w) => Some(BoxTarget::Win(w)),
                    ViewId::ColTag(c) => Some(BoxTarget::Col(c)),
                    _ => None,
                };
                if let Some(bt) = bt {
                    self.mouse.box_drag = Some((bt, button, e.position));
                    cx.notify(); // the pointer becomes the box
                    return;
                }
            }
        }
        match (target, button) {
            (Target::Web(w), b @ (MouseButton::Left | MouseButton::Middle | MouseButton::Right)) => self.start_scrolling(Target::Web(w), b, e.position, window, cx),
            (Target::Web(_), _) => {}
            (Target::View(_), MouseButton::Left) if self.mouse.b2.is_some() => {
                // acme's textselect2: button 1 while 2 is down makes the
                // last selection the command's argument
                self.mouse.chord_arg = true;
            }
            (Target::View(v), MouseButton::Left) => match region {
                Region::Text(off) => {
                    self.typed_start.remove(&v);
                    self.node.activecol = self.column_of_view(v); // button 1 only
                    // double-clicked on a command's prompt (win's): the
                    // command and its output, delimited by the prompts
                    let run = v.face().filter(|_| v.is_body() && e.click_count >= 2).and_then(|at| self.run_at_prompt_text(at, off).map(|i| (at, i)));
                    if let Some((w, i)) = run {
                        self.run_select(w, i);
                    } else if e.click_count >= 2 {
                        if let Some(t) = self.text_of(v) {
                            let (a, z) = apex_core::node::double_click(&t, off);
                            let _ = self.node.select(&mut self.log, v, a, z);
                        }
                    } else {
                        // on a fold's summary in a document: let go there
                        // with nothing swept, it opens or closes
                        // (`mouse_up`), and the selection is as it was
                        self.fold_press = v.face().filter(|_| v.is_body()).and_then(|at| self.doc_of(at).and_then(|d| d.doc.summary_at(off)).map(|f| (at, f, self.node.selection(v).unwrap_or((off, off)))));
                        let _ = self.node.select(&mut self.log, v, off, off);
                    }
                    self.mouse.b1 = Some(Drag { view: v, anchor: off });
                    self.mouse.chorded = false;
                    self.mouse.cut_chord = false;
                    self.mouse.ref_chord = false;
                }
                Region::Scrollbar => self.start_scrolling(Target::View(v), MouseButton::Left, e.position, window, cx),
                _ => {}
            },
            (Target::View(v), MouseButton::Middle) => match region {
                Region::Text(off) => {
                    self.mouse.b2 = Some(Drag { view: v, anchor: off });
                    self.hl = None;
                }
                Region::Scrollbar => self.start_scrolling(Target::View(v), MouseButton::Middle, e.position, window, cx),
                _ => {}
            },
            (Target::View(v), MouseButton::Right) => match region {
                // a line's number in a diff: the file, at that line
                Region::Text(_) if self.diff_goto(e.position) => {}
                Region::Text(off) => {
                    self.mouse.b3 = Some(Drag { view: v, anchor: off });
                    self.mouse.b3_reverse = e.modifiers.shift;
                    self.mouse.b3_cmd = Self::b3_cmd(e);
                    self.hl = None;
                }
                Region::Scrollbar => self.start_scrolling(Target::View(v), MouseButton::Right, e.position, window, cx),
                _ => {}
            },
            (Target::Term(w, t), button) => match (region, button) {
                (Region::Term(c, r), MouseButton::Left) => {
                    let top = self.term_top(w);
                    let p = (c, top + r as u64);
                    self.mouse.term_dbl = None;
                    // double-clicked on a command's prompt: the command
                    // and its output, delimited by the prompts
                    let run = (e.click_count >= 2).then(|| self.run_at_prompt_term(w, c, r)).flatten();
                    if let Some(i) = run {
                        self.run_select(FaceRef::body(w), i);
                        self.mouse.term_dbl = Some(p);
                    } else if let Some(l) = self.term_layouts.get(&w).filter(|_| e.click_count >= 2) {
                        // double-clicked: what acme's text windows select,
                        // over the rows on screen -- the word, the line at
                        // either end of it, what brackets or quotes enclose.
                        // It expands from the boundary nearest the pointer, as
                        // in a text window, not from the start of the cell
                        // under it: just before a `)` is the place between it
                        // and the character before, and takes the brackets.
                        let ((c0, r0), (c1, r1)) = term_double_click(&l.rows, &l.wrapped, l.boundary_at(e.position), r);
                        self.term_sel = Some((w, (c0, top + r0 as u64), (c1, top + r1 as u64)));
                        self.mouse.term_dbl = Some(p);
                    } else {
                        self.term_sel = Some((w, p, p));
                    }
                    self.mouse.term_drag = Some(w);
                    self.mouse.term_copied = false;
                    self.node.activecol = self.column_of_view(ViewId::Tag(w));
                }
                (Region::Term(c, r), MouseButton::Middle | MouseButton::Right) => {
                    // acme's textselect23: sweep, then act on what was swept
                    // (or on the word under a plain click)
                    let p = (c, self.term_top(w) + r as u64);
                    self.mouse.term_sweep = Some((w, button, (c, r), p));
                    self.term_hl = Some((w, button, p, p));
                }
                (Region::TermScrollbar, MouseButton::Left) => self.start_scrolling(Target::Term(w, t), MouseButton::Left, e.position, window, cx),
                (Region::TermScrollbar, MouseButton::Middle) => self.start_scrolling(Target::Term(w, t), MouseButton::Middle, e.position, window, cx),
                (Region::TermScrollbar, MouseButton::Right) => self.start_scrolling(Target::Term(w, t), MouseButton::Right, e.position, window, cx),
                _ => {}
            },
            _ => {}
        }
        cx.notify();
    }

    /// B2 or B3 while B1 sweeps: the sweep's chord, in the window the
    /// sweep is in, wherever the pointer has gone since -- another window,
    /// a page, a box, off the window altogether -- as in acme, whose
    /// textselect acts on its text for as long as a button is held.
    /// True if it was one.
    fn chord(&mut self, button: MouseButton, cx: &mut Context<Self>) -> bool {
        // B1 held on a tag's path: B2 snarfs it, B3 renames the window
        // to the snarf buffer
        // With shift held B2 takes a reference and not the text
        // (`Addr`), wherever the chord copies: to the window whose path
        // it is, to what is swept in a text or a terminal. It pulses,
        // nothing is cut, and the B3 after it does nothing.
        let shift = self.mouse.mods.shift;
        if let Some((w, atom)) = self.head_b1 {
            match button {
                MouseButton::Middle if shift => {
                    self.head_b1 = None;
                    self.head_snarfed = true;
                    if self.addr(w.into()) {
                        self.copied_at(crate::shimmer::Where::Bar(w));
                    }
                    return true;
                }
                MouseButton::Middle => {
                    self.head_b1 = None;
                    self.head_snarfed = true;
                    self.snarf_head(w, atom, cx);
                    return true;
                }
                MouseButton::Right => {
                    self.head_b1 = None;
                    self.paste_head(w, cx);
                    return true;
                }
                _ => {}
            }
        }
        // B3 after that B2, B1 still down: 1-2-3, acme's copy -- the
        // path is copied already, and B3 neither renames nor plumbs
        if self.head_snarfed && button == MouseButton::Right {
            return true;
        }
        // B2 held on a tag's path: B1 gives it the selection, as in text
        if self.head_b2.is_some() && button == MouseButton::Left {
            self.mouse.chord_arg = true;
            return true;
        }
        if let Some(d) = self.mouse.b1 {
            match button {
                MouseButton::Middle if shift && d.view.is_body() && d.view.face().is_some() => {
                    self.mouse.chorded = true;
                    self.mouse.ref_chord = true;
                    let swept = self.node.selection(d.view).is_ok_and(|(q0, q1)| q0 < q1);
                    if let Some(at) = d.view.face().filter(|_| swept) {
                        if self.addr(at) {
                            self.referred_sel(d.view);
                        }
                    }
                    return true;
                }
                MouseButton::Right if self.mouse.ref_chord => {
                    self.mouse.chorded = true;
                    return true;
                }
                MouseButton::Middle => {
                    self.mouse.chorded = true;
                    let _ = self.node.mark(&mut self.log, d.view);
                    self.chord_cut(d.view, cx);
                    return true;
                }
                MouseButton::Right => {
                    self.mouse.chorded = true;
                    let _ = self.node.mark(&mut self.log, d.view);
                    self.chord_paste(d.view, cx);
                    return true;
                }
                _ => {}
            }
        }
        if let Some(w) = self.mouse.term_drag {
            match button {
                // B1+B2 in a terminal: copy (there is nothing to cut)
                MouseButton::Middle if shift => {
                    self.mouse.chorded = true;
                    self.mouse.term_copied = true;
                    if let Some((_, a, b)) = self.term_sel.filter(|(sw, a, b)| *sw == w && a != b) {
                        if self.addr(w.into()) {
                            self.copied_at(crate::shimmer::Where::Term(w, a, b));
                            crate::shimmer::set_pulsed(true);
                        }
                    }
                    return true;
                }
                MouseButton::Middle => {
                    self.mouse.chorded = true;
                    self.mouse.term_copied = true;
                    self.term_copy(w, cx);
                    return true;
                }
                // B1+B3 in a terminal: the clipboard typed into the shell,
                // unless B2 copied first: 1-2-3, acme's copy, only copies
                MouseButton::Right => {
                    self.mouse.chorded = true;
                    if !self.mouse.term_copied {
                        self.term_paste_clipboard(w, cx);
                    }
                    return true;
                }
                _ => {}
            }
        }
        false
    }

    /// B5, a mouse's forward button (the fifth, past B4's back): `Back`
    /// in the subject's window, what ⌘[ and ⇧⌘-B3 issue, on the press;
    /// with shift, `Fwd`, what ⌘] issues -- a mouse has no sixth button
    /// gpui hears, and its fourth is the tools menu's. Nothing while
    /// that menu is up, which B4 holds.
    pub fn b5_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.is_some() {
            return;
        }
        self.menu_command(b5_word(e.modifiers.shift), window, cx);
    }

    /// A button pressed off the window (AppKit sends it here while another
    /// is held from a press in it): only a chord means anything.
    pub fn mouse_down_out(&mut self, e: &MouseDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.mouse.b1.is_none() && self.mouse.term_drag.is_none() && self.head_b1.is_none() {
            return;
        }
        let button = self.logical_button_peek(e);
        self.mouse.mods = e.modifiers;
        if self.chord(button, cx) {
            cx.notify();
        }
    }

    pub fn mouse_move(&mut self, e: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let pos = e.position;
        // a session's row held in the sidebar: it is the pointer's
        self.session_dragged(pos, e.pressed_button, cx);
        // onto a prompt's row, or off one, or onto its dot: drawn again
        let dot = |a: &Self, p| a.run_dot_near(p).map(|d| (d.window, d.entry, d.hit(p)));
        if dot(self, self.last_mouse) != dot(self, pos) {
            cx.notify();
        }
        self.last_mouse = pos;
        // a sweep in a tag's field
        if self.tag_edit_drag(pos, window) {
            cx.notify();
        }
        self.hint_mods(e.modifiers);
        if self.shelf.pointer_at(pos) {
            cx.notify();
        }
        let held = self.held_any();
        if self.strip_tick(pos, held) {
            cx.notify();
        }
        if self.update_hint(pos) {
            cx.notify();
        }
        // a bunny watching the mouse
        if self.bunnies {
            cx.notify();
        }
        // a scrollbar's lane under the pointer: its bar in the full ink
        let lane = match self.locate(pos) {
            Some((Target::View(v), Region::Scrollbar)) => Some(v),
            Some((Target::Term(w, _), Region::TermScrollbar)) => Some(ViewId::Body(w)),
            Some((Target::Web(w), Region::WebScrollbar)) => Some(w.view()),
            _ => None,
        };
        if lane != self.lane_hover {
            self.lane_hover = lane;
            cx.notify();
        }
        // a window's outline: the scrub list out while the pointer is in
        // its lane or on the list, and a moment after
        self.outline_hover(pos, window, cx);
        // the tag under the pointer: its commands come up
        let over = match self.locate(pos) {
            Some((Target::View(v @ (ViewId::Tag(_) | ViewId::ColTag(_) | ViewId::Top)), _)) => Some(v),
            _ => None,
        };
        if over != self.hover_view {
            self.hover_view = over;
            cx.notify();
        }
        // a document's code block under the pointer: its copy handle
        // shows, and is lit with the pointer on it (drawn again only as
        // the pointer comes onto a block or a handle, or goes off one)
        let code = if held { None } else { self.code_at(pos) };
        if code != self.code_hover {
            self.code_hover = code;
            cx.notify();
        }
        // a process's pill under the pointer: its card
        // the title bar's short parts fanned out under the pointer
        let fan = self.title_fan_at(pos);
        if fan != self.title_fan {
            self.title_fan = fan;
            cx.notify();
        }
        let pill = self.pill_at(pos);
        if pill.map(|p| p.0) != self.proc_hover.map(|p| p.0) {
            self.proc_hover = pill;
            cx.notify();
        }
        // a box held: where it would land follows the pointer
        if self.mouse.box_drag.is_some() {
            cx.notify();
        }
        if self.menu.is_some() {
            self.menu_track(pos);
            self.last_mouse = pos;
            cx.notify();
            return;
        }
        if self.pointer.is_some_and(|p| (p.x - pos.x).abs() > px(1.) || (p.y - pos.y).abs() > px(1.)) {
            self.pointer = None;
            // the mouse really moved: the keys follow it again
        }
        self.last_mouse = pos;
        // the subject follows the pointer: the ring, the caret, the
        // terminal that has the keyboard (on a toast or a panel,
        // whichever had them keeps them)
        if self.caret_tick(window) {
            cx.notify();
        }
        let mut changed = false;
        if let Some((_, _, y)) = self.mouse.scrolling.as_mut() {
            *y = pos.y; // the bar follows the pointer's height
        }
        if let Some((w, _, _, anchor)) = self.mouse.term_sweep {
            if let Some(l) = self.term_layouts.get(&w) {
                let (c, r) = l.cell_at(pos);
                let (cols, top) = (l.cols as usize, self.term_top(w));
                let line = top + r as u64;
                let end = if (line, c) >= (anchor.1, anchor.0) { ((c + 1).min(cols), line) } else { (c, line) };
                if let Some(hl) = self.term_hl.as_mut() {
                    hl.3 = end;
                }
                changed = true;
            }
        }
        if let Some(w) = self.mouse.term_drag {
            if let (Some(l), Some((sw, anchor, _))) = (self.term_layouts.get(&w), self.term_sel) {
                if sw == w {
                    let (c, r) = l.cell_at(pos);
                    let (cols, top) = (l.cols as usize, self.term_top(w));
                    let line = top + r as u64;
                    let anchor = match self.mouse.term_dbl {
                        Some(p) if p == (c, line) => None,
                        Some(p) => {
                            self.mouse.term_dbl = None;
                            Some(p)
                        }
                        None => Some(anchor),
                    };
                    if let Some(anchor) = anchor {
                        // the end is exclusive: past the pointed-at cell when dragging forward
                        let end = if (line, c) >= (anchor.1, anchor.0) { ((c + 1).min(cols), line) } else { (c, line) };
                        self.term_sel = Some((w, anchor, end));
                        changed = true;
                    }
                }
            }
        }
        // acme: a chord ends the sweep; the cut's insertion point (or the
        // paste's selection) stays, whatever the pointer does before release
        if let Some(d) = self.mouse.b1.filter(|_| !self.mouse.chorded) {
            if let Some(l) = self.layouts.get(&d.view) {
                let off = l.sweep_offset_at(pos);
                let above = pos.y < l.bounds.top();
                let below = pos.y > l.bounds.bottom();
                let _ = self.node.select(&mut self.log, d.view, d.anchor.min(off), d.anchor.max(off));
                // acme's framescroll: keep scrolling while the pointer is outside
                let want = if above { Some(-1) } else if below { Some(1) } else { None };
                match want {
                    Some(dir) => {
                        let fresh = self.mouse.autoscroll.is_none();
                        self.mouse.autoscroll = Some((d.view, dir));
                        if fresh {
                            self.autoscroll_gen += 1;
                            let gen = self.autoscroll_gen;
                            self.autoscroll_step();
                            cx.spawn(async move |this, cx| loop {
                                cx.background_executor().timer(std::time::Duration::from_millis(80)).await;
                                let going = cx.update(|cx| {
                                    this.update(cx, |acme, cx| {
                                        if acme.autoscroll_gen != gen {
                                            return false;
                                        }
                                        let r = acme.autoscroll_step();
                                        cx.notify();
                                        r
                                    })
                                    .unwrap_or(false)
                                });
                                if !going {
                                    break;
                                }
                            })
                            .detach();
                        }
                    }
                    None => self.mouse.autoscroll = None,
                }
                changed = true;
            }
        }
        for (drag, kind) in [(self.mouse.b2, HlKind::Exec), (self.mouse.b3, HlKind::Look)] {
            if let Some(d) = drag {
                if let Some(l) = self.layouts.get(&d.view) {
                    let off = l.sweep_offset_at(pos);
                    self.hl = Some((d.view, d.anchor.min(off), d.anchor.max(off), kind));
                    changed = true;
                }
            }
        }
        if changed {
            cx.notify();
        }
    }

    pub fn mouse_up(&mut self, e: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let button = if e.button == MouseButton::Left { self.mouse.left_as.take().unwrap_or(MouseButton::Left) } else { e.button };
        self.last_mouse = e.position;
        if e.button == MouseButton::Left {
            // the finger up: a terminal's chord, waiting, is made
            self.trackpad_chord(ChordEvent::ButtonUp, cx);
            self.head_b1 = None;
            self.tag_edit_release();
        }
        // a button let go anywhere but on the outline's row it went down
        // on (which takes it first): that row done with it, B2 not sent
        // (B2 as option-click lets go as B1)
        match e.button {
            MouseButton::Left | MouseButton::Middle => {
                if e.button == MouseButton::Left {
                    self.outline.b1 = None;
                    self.outline.b12 = false;
                    self.head_snarfed = false;
                }
                if self.outline.b2.take().is_some() {
                    cx.notify();
                }
            }
            _ => {}
        }
        if self.outline_dot_up(e.position, cx) {
            return;
        }
        if self.outline.dot.is_some() {
            if button == MouseButton::Left {
                (self.outline.dot, self.outline.dot12) = (None, false);
            }
            cx.notify();
            return;
        }
        // B1 up after a dot's press: done with it (its chord's B2 too)
        if self.dot_held.is_some() {
            if button == MouseButton::Left {
                self.dot_held = None;
            }
            cx.notify();
            return;
        }
        if self.release_atom(e.position, button, cx) || self.release_head(e.position, button, cx) {
            return;
        }
        if self.mouse.scrolling.is_some_and(|(_, b, _)| b == button) {
            self.mouse.scrolling = None;
        }
        if let Some((bt, b, start)) = self.mouse.box_drag {
            if b == button {
                self.mouse.box_drag = None;
                let but = match button {
                    MouseButton::Left => 1,
                    MouseButton::Middle => 2,
                    MouseButton::Navigate(_) => 4,
                    _ => 3,
                };
                let (op, p) = (self.row_pt(start), self.row_pt(e.position));
                // B4 is a click wherever it is let go: it never drags
                let p = if but == 4 { op } else { p };
                let r = match bt {
                    BoxTarget::Win(w) => self.node.drag_window(&mut self.log, w, but, op, p),
                    BoxTarget::Col(c) => self.node.drag_column(&mut self.log, c, but, op, p),
                    // the line goes where it is let go; a click moves nothing
                    BoxTarget::Edge(c) if (p.0 - op.0).abs() >= 2 => self.node.move_column_edge(&mut self.log, c, p.0),
                    BoxTarget::WinEdge(w) if (p.1 - op.1).abs() >= 2 => self.node.move_window_edge(&mut self.log, w, p.1),
                    BoxTarget::Edge(_) | BoxTarget::WinEdge(_) => Ok(()),
                };
                if let Err(err) = r {
                    eprintln!("layout: {err}");
                }
                self.after();
                cx.notify();
                return;
            }
        }
        if let Some((w, b, cell, press)) = self.mouse.term_sweep {
            if b == button {
                self.mouse.term_sweep = None;
                let hl = self.term_hl.take();
                let swept = hl.filter(|(_, _, p0, p1)| p0 != p1).and_then(|(_, _, p0, p1)| self.term_grid_text(w, p0, p1));
                // acme's execute: B2 inside the selection takes the
                // selection, not the word under the pointer
                let selected = match (button, self.term_sel) {
                    (MouseButton::Middle, Some((sw, a, b))) if sw == w && in_selection(a, b, press) => self.term_grid_text(w, a, b),
                    _ => None,
                };
                // what B2 runs, and where, to be drawn a moment more
                // (`term_ran`): the sweep, the selection, or the word
                if button == MouseButton::Middle {
                    let top = self.term_top(w);
                    let span = match (hl.filter(|(_, _, p0, p1)| p0 != p1), self.term_sel) {
                        (Some((_, _, p0, p1)), _) => Some((p0, p1)),
                        (None, Some((sw, a, b))) if sw == w && in_selection(a, b, press) => Some((a, b)),
                        _ => self.term_word_at(w, cell.0, cell.1, is_exec_char).map(|(_, (a, b))| ((a.0, top + a.1 as u64), (b.0, top + b.1 as u64))),
                    };
                    self.term_ran = span.map(|(p0, p1)| (w, p0, p1, std::time::Instant::now()));
                }
                // (a plain click: the word under it, or for B3 what is
                // more than a word there -- `term_look_at`)
                let text = match (swept.or(selected), button) {
                    (Some(t), _) => Some(t),
                    (None, MouseButton::Middle) => self.term_word(w, cell.0, cell.1, is_exec_char),
                    (None, _) => self.term_look_at(w, cell.0, cell.1).map(|(t, _)| t),
                };
                if let Some(text) = text {
                    match button {
                        MouseButton::Middle => self.execute(ExecCtx::Window(w), &text, cx),
                        _ => {
                            // (on a hit its command printed, that is the
                            // current list)
                            if let Some(l) = self.term_line(w, cell.0, cell.1) {
                                let row = self.term_top(w) + l.first as u64;
                                self.term_hit_looked_at(w, &l.chars, l.at, row);
                            }
                            self.look(ExecCtx::Window(w), &text)
                        }
                    }
                }
                cx.notify();
                return;
            }
        }
        match button {
            MouseButton::Left => {
                // a click on a fold's summary: the fold opened or closed,
                // and no selection left there
                if let Some((w, f, was)) = self.fold_press.take() {
                    let v = w.view();
                    let caret = self.node.selection(v).ok().filter(|s| s.0 == s.1).map(|s| s.0);
                    let still = caret.is_some_and(|q| self.doc_of(w).is_some_and(|d| d.doc.summary_at(q) == Some(f)));
                    if still && self.mouse.b1.is_some() && !self.mouse.chorded {
                        crate::doc::toggle(&mut self.doc_open, w, f);
                        let _ = self.node.select(&mut self.log, v, was.0, was.1);
                        self.sync();
                        cx.notify();
                    }
                }
                self.mouse.b1 = None;
                self.mouse.autoscroll = None;
                self.mouse.term_drag = None;
            }
            MouseButton::Middle => {
                if let Some(d) = self.mouse.b2.take() {
                    let taken = self.take_range_at(d, HlKind::Exec);
                    self.hl = None;
                    let arg = if self.mouse.chord_arg { self.node.seltext.and_then(|v| self.node.selected_text(v).ok()) } else { None };
                    self.mouse.chord_arg = false;
                    if let Some((mut text, (lo, hi))) = taken {
                        self.ran = Some((d.view, lo, hi, std::time::Instant::now()));
                        if let Some(a) = arg.filter(|a| !a.is_empty()) {
                            text.push(' ');
                            text.push_str(&a);
                        }
                        let from = self.node.view_buffer(d.view).ok().map(|buffer| Span { buffer, q0: lo, q1: hi });
                        self.execute_from(self.ctx_of(d.view), &text, from, cx);
                    }
                }
            }
            MouseButton::Right => {
                if let Some(d) = self.mouse.b3.take() {
                    // what was swept or selected under the pointer, else a
                    // click: the server expands from the pointer as acme's
                    // look3 does, where the files are (`sel` says which)
                    let explicit = self.explicit_range_at(d).or_else(|| self.diff_name_at(d));
                    // a document's link, clicked: where it goes, not the
                    // words it shows (⌘-B3 is still Def at the pointer)
                    let link = if self.mouse.b3_cmd { None } else { self.link_dest(d.view, d.anchor) };
                    let found = explicit.clone().or_else(|| self.take_range_at(d, HlKind::Look));
                    self.hl = None;
                    if let Some(dest) = link {
                        self.follow_doc_link(d.view, dest);
                    } else if let Some((text, (lo, hi))) = found {
                        let b = self.node.view_buffer(d.view).ok();
                        let at = b.map(|b| Span { buffer: b, q0: d.anchor, q1: d.anchor });
                        let sel = b.filter(|_| explicit.is_some()).map(|b| Span { buffer: b, q0: lo, q1: hi });
                        let alt = None;
                        let reverse = self.mouse.b3_reverse;
                        let ctx = self.ctx_of(d.view);
                        if self.mouse.b3_cmd && reverse {
                            // shift-cmd-B3: Back, as cmd-[ issues it --
                            // and with nowhere to go back to a beep, as
                            // the key's, not a word run to fail
                            if self.idle_here(ctx, "Back") {
                                crate::attention::beep();
                            } else {
                                self.execute(ctx, "Back", cx);
                            }
                        } else if self.mouse.b3_cmd {
                            // cmd-B3: Def at the pointer (the lsp's rule)
                            self.look_at(ctx, &text, at, sel, alt, false, Some("Def"));
                        } else {
                            // B3 looks; shift-B3 looks backwards
                            self.look_at(ctx, &text, at, sel, alt, reverse, None);
                        }
                    }
                }
            }
            MouseButton::Navigate(_) => self.menu_up(cx),
        }
        cx.notify();
    }

    /// B2 come up on the tag's path it went down on: the window's name
    /// run, as acme's B2 on the name at the start of its tag runs it --
    /// the whole of it from a folder too, as acme's word expands over
    /// the `/`s -- with the selection after it for the 2-1 chord.
    fn release_head(&mut self, pos: Point<Pixels>, button: MouseButton, cx: &mut Context<Self>) -> bool {
        if button != MouseButton::Middle {
            return false;
        }
        let Some((w, _)) = self.head_b2.take() else { return false };
        let arg = if self.mouse.chord_arg { self.node.seltext.and_then(|v| self.node.selected_text(v).ok()) } else { None };
        self.mouse.chord_arg = false;
        let here = self.layouts.get(&ViewId::Tag(w)).and_then(|l| l.atom_at(pos));
        let mut text = self.node.window_path(w);
        if matches!(here, Some(Atom::Dir(_) | Atom::Name)) && !text.is_empty() {
            self.head_ran = Some((w, std::time::Instant::now()));
            if let Some(a) = arg.filter(|a| !a.is_empty()) {
                text.push(' ');
                text.push_str(&a);
            }
            self.execute(self.node.ctx_of(w), &text, cx);
        }
        cx.notify();
        true
    }

    /// plan9port chords: while B1 is held, option cuts and command pastes
    /// (`modifiers_changed`, and `Trackpad` for the accident they had).
    /// ⌃⌥ held with the pointer on a window that shows a face: the body
    /// under it is looked at -- drawn in the window's place for as long
    /// (`main.rs`), and nothing more: the faces are as they were, the
    /// face's tool hears nothing, and no key or click goes to what shows
    /// (`key_down`, `mouse_down`), so looking under is never typing into
    /// it. The face that shows and the body under it, of one window.
    pub fn peeked(&self) -> Option<(FaceRef, FaceRef)> {
        let m = self.mouse.mods;
        if !(m.control && m.alt && !m.platform && !m.shift && self.app_active) {
            return None;
        }
        let top = self.node.shown(self.subject.ringed()?);
        Some((top, self.node.under(top)?))
    }

    pub fn modifiers_changed(&mut self, e: &ModifiersChangedEvent, window: &mut Window, cx: &mut Context<Self>) {
        let prev = self.mouse.mods;
        let peeked = self.peeked();
        self.mouse.mods = e.modifiers;
        if self.peeked() != peeked {
            cx.notify();
        }
        self.alt_tapped(e.modifiers);
        // gpui takes ctrl-tab for typing (tab has a character, control or
        // not) and hides the pointer for it; while control is down, no key
        // is typing, so none hides it
        if e.modifiers.control != prev.control {
            cx.set_cursor_hide_mode(if e.modifiers.control { gpui::CursorHideMode::Never } else { gpui::CursorHideMode::OnTyping });
        }
        // ⌘ or ⌥ pressed or let go over text: the underline follows
        let at = self.last_mouse;
        if self.update_hint(at) {
            cx.notify();
        }
        // control let go: the ctrl-tab walk ends, the window gone to the
        // session it chose
        if self.switcher.is_some() && !e.modifiers.control {
            self.switcher_commit(window, cx);
            return;
        }
        // the trackpad's chord (`Trackpad`): its modifier let go, which
        // ends the time a key could take a text's chord back, and is when
        // a terminal's is made
        if (prev.alt && !e.modifiers.alt) || (prev.platform && !e.modifiers.platform) {
            self.trackpad_chord(ChordEvent::Released { alt: e.modifiers.alt, platform: e.modifiers.platform }, cx);
            cx.notify();
        }
        let pressed = if e.modifiers.alt && !prev.alt {
            Some(Chord::Cut)
        } else if e.modifiers.platform && !prev.platform {
            Some(Chord::Paste)
        } else {
            None
        };
        if let Some(w) = self.mouse.term_drag {
            // in a terminal: option copies (nothing to cut), command
            // pastes -- once the modifier comes up, or the button: what
            // is typed into a shell cannot be taken back, so a key first
            // (⌘C with the finger still down) is the key's and no chord
            if let Some(chord) = pressed {
                self.chord_at = Some(ChordAt::Term(w));
                self.trackpad_chord(ChordEvent::Pressed { chord, term: true }, cx);
                cx.notify();
            }
            return;
        }
        // B1 held on a tag's path: option snarfs it, as B2 would;
        // command renames the window to the snarf buffer, as B3 would
        if let Some((w, atom)) = self.head_b1 {
            if e.modifiers.alt && !prev.alt {
                self.head_b1 = None;
                self.snarf_head(w, atom, cx);
                cx.notify();
            } else if e.modifiers.platform && !prev.platform {
                self.head_b1 = None;
                self.paste_head(w, cx);
                cx.notify();
            }
            return;
        }
        // in a text: made as the modifier goes down, and taken back by
        // a key that comes while it is still held
        let Some(d) = self.mouse.b1 else { return };
        if let Some(chord) = pressed {
            self.chord_at = Some(ChordAt::Text { view: d.view, sel: (0, 0), edited: false, clip: None });
            self.trackpad_chord(ChordEvent::Pressed { chord, term: false }, cx);
            cx.notify();
        }
    }

    /// Something happened to the trackpad's chord: the machine stepped
    /// (`Trackpad::step`), and what it says done -- the chord made, or
    /// one made in a text taken back.
    fn trackpad_chord(&mut self, e: ChordEvent, cx: &mut Context<Self>) {
        let (next, does) = self.trackpad.step(e);
        self.trackpad = next;
        match does {
            ChordDoes::Nothing => {}
            ChordDoes::Make(chord) => self.chord_make(chord, cx),
            ChordDoes::Undo => self.chord_undo(cx),
        }
        if next == Trackpad::Idle {
            self.chord_at = None;
        }
    }

    /// The chord made where it is (`chord_at`). In a text, what a key
    /// would need to take it back is kept: whether it changed the text
    /// (a cut of no selection, a paste of nothing, a window only watched
    /// change nothing, and an undo then would take back something else),
    /// and for a cut what the clipboard held before it.
    fn chord_make(&mut self, chord: Chord, cx: &mut Context<Self>) {
        match self.chord_at.take() {
            Some(ChordAt::Term(w)) => {
                self.mouse.chorded = true;
                match chord {
                    Chord::Cut => {
                        self.mouse.term_copied = true;
                        self.term_copy(w, cx);
                    }
                    // (after a copy it is acme's paste back of what was
                    // cut, which leaves the shell alone)
                    Chord::Paste if !self.mouse.term_copied => self.term_paste_clipboard(w, cx),
                    Chord::Paste => {}
                }
                self.chord_at = Some(ChordAt::Term(w));
            }
            Some(ChordAt::Text { view, .. }) => {
                self.mouse.chorded = true;
                let version = |a: &Self| a.node.view_buffer(view).ok().and_then(|b| a.node.state.buffer(b).ok()).map(|b| b.version);
                let sel = self.node.selection(view).unwrap_or((0, 0));
                let _ = self.node.mark(&mut self.log, view);
                let before = version(self);
                let clip = match chord {
                    Chord::Cut => {
                        let clip = cx.read_from_clipboard();
                        self.chord_cut(view, cx);
                        clip
                    }
                    Chord::Paste => {
                        self.chord_paste(view, cx);
                        None
                    }
                };
                self.chord_at = Some(ChordAt::Text { view, sel, edited: version(self) != before, clip });
            }
            None => {}
        }
    }

    /// A key came with the chord's modifier still held: it was a
    /// shortcut being pressed (⌘C before the finger lifted), not a chord.
    /// What the chord did in the text is undone -- one undo, which puts
    /// the selection back as it was -- and the clipboard a cut wrote is
    /// what it was. The key then does what it does.
    fn chord_undo(&mut self, cx: &mut Context<Self>) {
        let Some(ChordAt::Text { view, sel, edited, clip }) = self.chord_at.take() else { return };
        if edited {
            let _ = self.node.undo(&mut self.log, view);
            let _ = self.node.select(&mut self.log, view, sel.0, sel.1);
        }
        if let Some(clip) = clip {
            cx.write_to_clipboard(clip);
        }
        self.want_visible.insert(view);
        self.after();
        cx.notify();
    }

    /// A key, seen before it is anyone's (`main.rs` has it from gpui
    /// ahead of the bindings, which take ⌘C and its like before
    /// `key_down` hears of them): the trackpad's chord is told.
    pub fn key_before(&mut self, ks: &Keystroke, cx: &mut Context<Self>) {
        if self.trackpad != Trackpad::Idle {
            self.trackpad_chord(ChordEvent::Key { alt: ks.modifiers.alt, platform: ks.modifiers.platform }, cx);
        }
    }

    /// Alt pressed and let go alone -- nothing else held, no key, button
    /// or other modifier in between -- starts a compose sequence, or
    /// ends one pending, as acme's Kalt does. Alt with a button is the
    /// chord's, and with a key or another modifier the shortcut's.
    fn alt_tapped(&mut self, m: Modifiers) {
        let alt_only = |m: Modifiers| m.alt && !(m.shift || m.control || m.platform || m.function);
        let none = |m: Modifiers| !(m.alt || m.shift || m.control || m.platform || m.function);
        let held = self.mouse.b1.is_some() || self.mouse.b2.is_some() || self.mouse.b3.is_some() || self.mouse.box_drag.is_some() || self.mouse.term_drag.is_some() || self.head_b1.is_some();
        let prev = std::mem::replace(&mut self.key_mods, m);
        if alt_only(m) && none(prev) && !held {
            self.alt_tap = true;
            self.alt_down = Some(std::time::Instant::now());
        } else if none(m) && alt_only(prev) && self.alt_tap {
            self.alt_tap = false;
            // a tap, not a hold: ⌥ held a moment to see what a click would
            // do, and let go, would else hold back the next keys typed for
            // a compose sequence nothing on screen speaks of
            if self.alt_down.take().is_some_and(|t| t.elapsed() > std::time::Duration::from_millis(300)) {
                return;
            }
            self.compose = match self.compose {
                Some(_) => None,
                None => Some(Vec::new()),
            };
        } else {
            self.alt_tap = false;
        }
    }

    /// A button pressed: Alt held is the chord's, not a tap, and a
    /// compose sequence pending is dropped (plan9port's abortcompose).
    pub fn compose_abort(&mut self) {
        self.alt_tap = false;
        self.compose = None;
    }

    /// The clipboard typed into a terminal (the B1+B3 chord there, as
    /// pasting into text): the snarf buffer gets it too.
    fn term_paste_clipboard(&mut self, w: WindowId, cx: &mut Context<Self>) {
        let Some(t) = self.term_of(w) else { return };
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else { return };
        if text.is_empty() {
            return;
        }
        let _ = self.node.append(&mut self.log, Shard::Layout, Op::Layout(LayoutOp::Snarf { text: text.clone() }));
        self.term_paste(t, text);
        self.after();
    }

    /// A click on a file's name in a diff's header: the name, as if it
    /// had been swept (`diffs::head_name`). The word about the pointer
    /// is the line's, `b/src/a.rs`, which names no file.
    fn diff_name_at(&mut self, d: Drag) -> Option<(String, (usize, usize))> {
        let at = d.view.face().filter(|_| d.view.is_body())?;
        let view = self.diff_of(at)?;
        let t = self.text_of(d.view)?;
        crate::text_element::diffs::head_name(&view, |a, b| t.slice(a, b), d.anchor)
    }

    /// What a button took on purpose: the sweep, or the selection the
    /// pointer is in. None for a plain click.
    fn explicit_range_at(&self, d: Drag) -> Option<(String, (usize, usize))> {
        let t = self.text_of(d.view)?;
        if let Some((hv, lo, hi, _)) = self.hl {
            if hv == d.view && lo < hi {
                return Some((t.slice(lo, hi), (lo, hi)));
            }
        }
        let (q0, q1) = self.node.selection(d.view).ok()?;
        if q0 < q1 && q0 <= d.anchor && d.anchor <= q1 {
            return Some((t.slice(q0, q1), (q0, q1)));
        }
        None
    }

    /// What B2 clicked at `at` in `view` runs: in a tag, the whole of a
    /// `Look/two words/` it is in, spaces and all; else the word there.
    fn exec_word(&self, view: ViewId, t: &Text, at: usize) -> (usize, usize) {
        if let ViewId::Tag(w) = view {
            if let Some((a, z)) = self.node.look_arg(w).filter(|l| l.closed).map(|l| l.span()) {
                if (a..z).contains(&at) {
                    return (a, z);
                }
            }
        }
        expand(t, at, is_exec_char)
    }

    /// What a button let go takes, and where it is: what it took on
    /// purpose, else what its click expands to.
    fn take_range_at(&mut self, d: Drag, kind: HlKind) -> Option<(String, (usize, usize))> {
        if let Some(r) = self.explicit_range_at(d) {
            return Some(r);
        }
        let t = self.text_of(d.view)?;
        let (a, z) = match kind {
            HlKind::Exec => {
                let doc = d.view.face().filter(|_| d.view.is_body()).and_then(|at| self.doc_of(at));
                match doc {
                    Some(doc) => Self::drawn_run(&doc.doc, &t, d.anchor, |t, i| expand(t, i, is_exec_char)),
                    None => self.exec_word(d.view, &t, d.anchor),
                }
            }
            HlKind::Look => self.look_range_in(d.view, &t, d.anchor),
        };
        if a == z {
            return None;
        }
        Some((self.words_in(d.view, &t, (a, z)), (a, z)))
    }

    /// The text between two `(column, history line)` positions, from the
    /// rows on screen (a sweep is on screen); lines joined by newlines,
    /// trailing blanks dropped. A row the terminal soft-wrapped runs on
    /// into the next one, blanks and all, as the line the program wrote.
    pub(crate) fn term_grid_text(&self, w: WindowId, a: (usize, u64), b: (usize, u64)) -> Option<String> {
        let t = self.term_of(w)?;
        let term = self.node.state.terms.get(&t)?;
        let (p0, p1) = if (a.1, a.0) <= (b.1, b.0) { (a, b) } else { (b, a) };
        let mut out = String::new();
        let mut joined = false;
        for (i, row) in term.grid.iter().enumerate() {
            let line = term.top + i as u64;
            if line < p0.1 || line > p1.1 {
                continue;
            }
            let from = if line == p0.1 { p0.0.min(row.len()) } else { 0 };
            let to = if line == p1.1 { p1.0.min(row.len()) } else { row.len() };
            let s: String = row[from.min(to)..to].iter().map(|c| if c.ch == '\0' { ' ' } else { c.ch }).collect();
            if !out.is_empty() && !joined {
                out.push('\n');
            }
            joined = line < p1.1 && row.last().is_some_and(|c| c.flags & apex_server::term::FLAG_WRAP != 0);
            out.push_str(if joined { &s } else { s.trim_end() });
        }
        Some(out).filter(|s| !s.trim().is_empty())
    }

    /// The OSC 8 hyperlink under a terminal cell, if any.
    fn term_link(&self, w: WindowId, c: usize, r: usize) -> Option<String> {
        let t = self.node.state.terms.get(&self.term_of(w)?)?;
        let cell = t.grid.get(r)?.get(c)?;
        if cell.link == 0 {
            return None;
        }
        t.links.get(cell.link as usize - 1).cloned()
    }

    fn term_word(&self, w: WindowId, c: usize, r: usize, pred: fn(char) -> bool) -> Option<String> {
        self.term_word_at(w, c, r, pred).map(|(t, _)| t)
    }

    /// What a plain B3 at cell `c` of row `r` plumbs, and the cells it
    /// spans (as `term_word_at` says them): an OSC 8 link plumbs the
    /// link, not its text; a URL, the whole URL (a file word stops at
    /// `?`); a window's name, `%12:3,5`, all of it; a manual page's
    /// name, `cat(1)` whole; else the word, as a file's name is one.
    fn term_look_at(&self, w: WindowId, c: usize, r: usize) -> Option<(String, ((usize, usize), (usize, usize)))> {
        if let Some(link) = self.term_link(w, c, r) {
            // (the cells of the link on this row)
            let row = self.node.state.terms.get(&self.term_of(w)?)?.grid.get(r)?;
            let id = row.get(c)?.link;
            let a = (0..c).rev().take_while(|&x| row[x].link == id).last().unwrap_or(c);
            let b = (c..row.len()).take_while(|&x| row[x].link == id).last().map_or(c + 1, |x| x + 1);
            return Some((link, ((a, r), (b, r))));
        }
        let line = self.term_line(w, c, r)?;
        let part = |a: usize, b: usize| (line.chars[a..b].iter().collect::<String>(), (line.cell(a), line.cell(b)));
        if let Some((a, b)) = term_url_in(&line.chars, line.at) {
            return Some(part(a, b));
        }
        let dir = apex_core::node::base_of(&self.node.window_path(w));
        let root = |p: &str| if p.starts_with('/') { p.to_string() } else { format!("{dir}{p}") };
        if let Some((a, b)) = self.node.reference_at(&line.chars, line.at, &root).or_else(|| apex_core::expand::man_ref_at(&line.chars, line.at)) {
            return Some(part(a, b));
        }
        line.word(is_file_char)
    }

    /// What a plain click at cell `c` of row `r` of terminal `w` would
    /// take, B2's (`Exec`) or B3's (`Look`), and the cells it spans: for
    /// B2 the selection when the click is in it, as acme's execute has
    /// it, else the word; for B3 `term_look_at`.
    fn term_take(&self, w: WindowId, c: usize, r: usize, kind: HlKind) -> Option<(String, ((usize, usize), (usize, usize)))> {
        if kind == HlKind::Look {
            return self.term_look_at(w, c, r);
        }
        let top = self.term_top(w);
        if let Some((_, a, b)) = self.term_sel.filter(|(sw, a, b)| *sw == w && in_selection(*a, *b, (c, top + r as u64))) {
            let (lo, hi) = if (a.1, a.0) <= (b.1, b.0) { (a, b) } else { (b, a) };
            // (as much of it as is on the screen is what is drawn)
            let row = |p: (usize, u64)| (p.0, p.1.saturating_sub(top) as usize);
            return Some((self.term_grid_text(w, a, b)?, (row(lo), row(hi))));
        }
        self.term_word_at(w, c, r, is_exec_char)
    }

    /// `term_word`, and the cells, (column, row), it spans: from its
    /// first to just past its last, which may be on another row when the
    /// terminal soft-wrapped it.
    fn term_word_at(&self, w: WindowId, c: usize, r: usize, pred: fn(char) -> bool) -> Option<(String, ((usize, usize), (usize, usize)))> {
        self.term_line(w, c, r)?.word(pred)
    }

    /// The line through cell `c` of row `r` on a terminal's screen
    /// (`TermLine::of`).
    fn term_line(&self, w: WindowId, c: usize, r: usize) -> Option<TermLine> {
        let l = self.term_layouts.get(&w)?;
        TermLine::of(&l.rows, &l.wrapped, c, r)
    }

    /// acme's `textscroll`: a button on the scrollbar keeps scrolling while
    /// it is held, by an amount that follows the pointer's height in the
    /// bar; the pointer is kept on the bar. Returns false once released.
    pub fn scroll_step(&mut self, window: &mut Window) -> bool {
        let Some((target, button, y)) = self.mouse.scrolling else { return false };
        let dir = match button {
            MouseButton::Left => -1,
            MouseButton::Middle => 0,
            _ => 1,
        };
        let (bounds, pos) = match target {
            // down the lane's middle, under the handle
            Target::View(v) => {
                let Some(l) = self.layouts.get(&v) else { return false };
                (l.bounds, point(l.bounds.left() + px(crate::text_element::SPINE), y))
            }
            Target::Term(w, _) => {
                let Some(l) = self.term_layouts.get(&w) else { return false };
                (l.bounds, point(l.bounds.left() + px(crate::text_element::SPINE), y))
            }
            Target::Web(w) => {
                let Some(b) = self.web_bars.get(&w).copied() else { return false };
                (b, point(b.left() + px(crate::text_element::SPINE), y))
            }
        };
        let y = y.clamp(bounds.top(), bounds.bottom());
        match target {
            Target::View(v) => self.scrollbar_click(v, point(pos.x, y), dir),
            Target::Term(w, t) => self.term_scrollbar_click(w, t, point(pos.x, y), dir),
            Target::Web(w) => self.web_scrollbar_click(w, point(pos.x, y), dir),
        }
        let at = point(pos.x, y);
        crate::warp::move_to(window, at);
        self.pointer = Some(at);
        self.update_hint(at);
        self.sync();
        true
    }

    fn start_scrolling(&mut self, target: Target, button: MouseButton, pos: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.mouse.scrolling = Some((target, button, pos.y));
        // the press is the scrollbar's: the outline's lists are not
        // what the pointer came to the lane for, and go
        self.outline_scrolled();
        self.scroll_step(window);
        // debounce, then repeat while the button is down (acme: 200 ms, then 80 ms)
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(200)).await;
            loop {
                let going = cx.update(|cx| {
                    this.update(cx, |acme, cx| {
                        let r = acme.mouse.scrolling.is_some() && acme.with_window(cx, |acme, window| acme.scroll_step(window));
                        cx.notify();
                        r
                    })
                    .unwrap_or(false)
                });
                if !going {
                    break;
                }
                cx.background_executor().timer(std::time::Duration::from_millis(80)).await;
            }
        })
        .detach();
    }

    /// Run `f` with this view's window, if it is open.
    fn with_window(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Self, &mut Window) -> bool) -> bool {
        let Some(handle) = cx.active_window().or_else(|| cx.windows().into_iter().next()) else { return false };
        let mut result = false;
        let _ = handle.update(cx, |_, window, _| {
            result = f(self, window);
        });
        result
    }

    /// One tick of acme's `framescroll`: scroll by how far the pointer is
    /// past the edge, and extend the selection to the text at the edge.
    fn autoscroll_step(&mut self) -> bool {
        let Some((v, dir)) = self.mouse.autoscroll else { return false };
        let Some(d) = self.mouse.b1.filter(|_| !self.mouse.chorded) else { return false };
        let Some(l) = self.layouts.get(&v) else { return false };
        let (top, bottom, lh) = (l.bounds.top(), l.bounds.bottom(), l.line_height);
        let pos = self.last_mouse;
        let dist = if dir < 0 { top - pos.y } else { pos.y - bottom };
        if dist <= px(0.) {
            self.mouse.autoscroll = None;
            return false;
        }
        // acme's framescroll goes no further down once the end of the
        // text is in the frame
        if dir < 0 || !l.end_shown() {
            let lines = ((f32::from(dist) / f32::from(lh)) as i64).max(1);
            self.scroll_by(v, dir * lines);
            self.sync();
        }
        if let Some(l) = self.layouts.get(&v) {
            let edge = point(pos.x, if dir < 0 { l.bounds.top() } else { l.bounds.bottom() - px(1.) });
            // a tag's pad is inside its edge: the pointer, off the card,
            // takes the sweep to the text's start or end
            let off = if l.padded { l.sweep_offset_at(pos) } else { l.offset_at(edge) };
            let _ = self.node.select(&mut self.log, v, d.anchor.min(off), d.anchor.max(off));
        }
        true
    }

    /// The terminal window `w` shows, when what it shows is one (not
    /// one under a face).
    pub(crate) fn term_of(&self, w: WindowId) -> Option<TermId> {
        match self.node.state.window(w).ok()?.showing().body {
            Body::Term(t) => Some(t),
            _ => None,
        }
    }

    /// The history line in a terminal window's first row.
    fn term_top(&self, w: WindowId) -> u64 {
        self.term_of(w).and_then(|t| self.node.state.terms.get(&t)).map(|t| t.top).unwrap_or(0)
    }

    /// Copy a terminal's selection: the server, which has the scrollback,
    /// snarfs its text; the clipboard follows the snarf buffer.
    pub fn term_copy(&mut self, w: WindowId, cx: &mut Context<Self>) {
        let Some((sw, a, b)) = self.term_sel else { return };
        if sw != w || a == b {
            return;
        }
        let Some(t) = self.term_of(w) else { return };
        let (p0, p1) = ((a.0 as u16, a.1), (b.0 as u16, b.1));
        self.term_snarf(t, p0, p1, cx);
        self.copied_at(crate::shimmer::Where::Term(w, a, b));
    }

    /// The text of terminal `t` from `p0` to `p1` (column, history line;
    /// the end exclusive) to the snarf buffer and the clipboard: the
    /// server has the scrollback. A daemon answers with the snarf and,
    /// to this UI alone, a `Clipboard`, so the clipboard is written even
    /// when the snarf buffer already held the text.
    fn term_snarf(&mut self, t: TermId, p0: (u16, u64), p1: (u16, u64), cx: &mut Context<Self>) {
        match &mut self.backend {
            Backend::Local(server) => {
                if let Some(p) = server.term_text(t, p0, p1) {
                    if let Proposal::Snarf { text } = &p {
                        self.clips.push(text.clone());
                    }
                    perform(&mut self.node, &mut self.log, vec![p]);
                }
            }
            Backend::Remote(link) => link.send(&ClientMsg::TermText { term: t, p0, p1 }),
        }
        self.after();
        self.settle_snarf(cx);
    }

    /// ⌘⌥C in a terminal: the output of the last command the shell marked as ended, to
    /// the snarf buffer and the clipboard.
    fn term_copy_last(&mut self, t: TermId, cx: &mut Context<Self>) {
        // (its rows are not on the alternate screen, nor to be read there)
        if self.node.state.terms.get(&t).is_some_and(|t| t.alt) {
            return;
        }
        // (the terminal's window: its outline has its commands)
        let Some(w) = self.node.state.windows.iter().find(|(_, x)| x.body == Body::Term(t)).map(|(w, _)| *w) else { return };
        let last = self.node.outline(FaceRef::body(w)).unwrap_or_default().into_iter().rev().find_map(|it| match it.output {
            Some((a, Some(b))) if b > a => Some((a as u64, b as u64)),
            _ => None,
        });
        if let Some((a, b)) = last {
            self.term_snarf(t, (0, a), (0, b), cx);
            self.copied_at(crate::shimmer::Where::Term(w, (0, a), (0, b)));
        }
    }

    /// Texts that came for the clipboard (`clips`) to the clipboard:
    /// the last one set wins.
    pub fn settle_snarf(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.clips.drain(..).last() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Go to a place: land if its window is open; else have the server
    /// open the file, and land when it arrives.
    pub fn goto(&mut self, loc: Loc) {
        if self.node.elsewhere(&loc) {
            self.pending_switch = Some(loc);
            return;
        }
        match self.node.land(&mut self.log, &loc) {
            Ok(Some(w)) => {
                // (the body it named, which is the one selected in)
                self.want_visible.insert(self.node.named(&loc.name).map_or(self.node.body_view(w), |at| at.view()));
            }
            _ => {
                let Some(col) = self.node.state.layout.cols.first().map(|c| c.id) else { return };
                if apex_core::is_url(&loc.name) {
                    // a page: a web window, here and now (we lead)
                    perform(&mut self.node, &mut self.log, vec![Proposal::open_url(col, &loc.name)]);
                    if let Ok(Some(w)) = self.node.land(&mut self.log, &loc) {
                        self.want_visible.insert(self.node.body_view(w));
                    }
                    return;
                }
                self.pending_goto = Some(loc.clone());
                match &mut self.backend {
                    Backend::Remote(link) => link.send(&ClientMsg::OpenFile { col, ctx: ExecCtx::Top, name: loc.name.clone() }),
                    Backend::Local(server) => {
                        let dir = std::path::Path::new(&loc.name).parent().map(|d| d.to_path_buf()).unwrap_or_default();
                        if let Ok(p) = server.open_file(col, None, &dir, &loc.name, None) {
                            perform(&mut self.node, &mut self.log, vec![p]);
                        }
                    }
                }
            }
        }
    }

    /// A page landed at `bounds` -- a web window's body, or a face that
    /// is a page, each with a view of its own: its native view goes there
    /// (built on the body's path, the URL, the first time), hidden
    /// while a gpui overlay would be under it.
    pub fn web_place(&mut self, w: FaceRef, bounds: gpui::Bounds<Pixels>, window: &Window) {
        let name = self.node.path_of(w);
        if name.is_empty() {
            return;
        }
        if self.webs.is_empty() && !self.webs.armed() {
            // the first view: the plane and the proxy come from the link now
            self.webs = Webs::new(self.io_plane(), self.wake.clone());
        }
        // shown under an overlay too: a hole is cut where the overlay is
        // (`Webs::set_holes`), the page live around it -- but not a page
        // that did not come, whose window says so in the view's place
        let visible = self.webs.failure(w).is_none();
        if std::env::var_os("APEX_WEB_DEBUG").is_some() {
            eprintln!("web: place {w} {name} at {bounds:?} body {:?}", self.node.pane(w).map(|x| x.body));
        }
        let Some(win) = self.node.pane(w).cloned() else { return };
        match win.body {
            Body::Page(apex_core::Source::Buffer(b)) => {
                // the buffer's HTML as a page, following its every version
                let Ok(buf) = self.node.state.buffer(b) else { return };
                let (text, version) = (buf.text.to_string(), buf.version);
                // its relative links from the window's base (a preview's
                // file's folder); else its name's
                let dir = if !win.base.is_empty() {
                    win.base.trim_end_matches('/').to_string()
                } else {
                    match name.strip_suffix('/') {
                        Some(d) => d.to_string(),
                        None => std::path::Path::new(&name).parent().map(|d| d.display().to_string()).unwrap_or_default(),
                    }
                };
                self.webs.place_html(w, &text, version, &dir, win.via == apex_core::Via::Client, bounds, window, visible);
                // scrolled where the log says (a preview following its
                // file's caret: the preview tool proposes it)
                if let Some(s) = win.scroll {
                    self.webs.follow(w, s, win.scrolls);
                }
            }
            _ => {
                // a tool's page with its tool gone: the placeholder, not a page
                if self.page_orphaned(w).is_some() {
                    return;
                }
                self.webs.place(w, &name, win.via == apex_core::Via::Client, bounds, window, visible);
                // gone to an entry of its outline (`%N:@id`), as the log
                // says: the one scroll of an address's page that is there
                if let Some(s @ apex_core::Scroll::Outline(_)) = win.scroll {
                    self.webs.follow(w, s, win.scrolls);
                }
                // its links asked of its owner, when a tool owns it
                let owned = self.page_owned(w);
                self.webs.set_owned(w, owned);
            }
        }
        // loaded again when the log's count moves (Get, on any client)
        self.webs.reloads(w, win.reload);
        // asked for again, a page that had not come: its view is back in
        // its place at the next frame
        if !visible && self.webs.failure(w).is_none() {
            window.request_animation_frame();
        }
    }

    /// A page's Back, Fwd or Get: the first two the view's own history
    /// (until the Web tool keeps it, ARCHITECTURE.md §5); Get a reload in
    /// the log, so every client showing the page loads it again.
    pub fn page_nav(&mut self, w: FaceRef, nav: crate::web::Nav) {
        // a page a tool owns: the word, run in it, for the tool to answer
        if self.node.pane(w).is_some_and(|x| x.owner.is_some()) {
            let word = match nav {
                crate::web::Nav::Back => "Back",
                crate::web::Nav::Fwd => "Fwd",
                crate::web::Nav::Reload => "Get",
            };
            perform(&mut self.node, &mut self.log, vec![Proposal::Exec { ctx: w.ctx(), text: word.into() }]);
            self.after();
            return;
        }
        match nav {
            crate::web::Nav::Reload => {
                perform(&mut self.node, &mut self.log, vec![Proposal::Reload { window: w }]);
                self.after();
            }
            nav => self.webs.go(w, nav),
        }
    }

    /// A page served by a tool that is not attached: it shows a
    /// placeholder saying so (ARCHITECTURE.md §5), and the tool's name.
    pub fn page_orphaned(&self, w: FaceRef) -> Option<String> {
        let win = self.node.pane(w)?;
        let apex_core::Via::Tool(name) = &win.via else { return None };
        (!self.node.state.meta.attachments.values().any(|a| a.name == *name)).then(|| name.clone())
    }

    /// The session's I/O plane for the web views' threads, when a link
    /// carries one.
    fn io_plane(&self) -> Option<apex_server::plane::IoPlane> {
        match &self.backend {
            Backend::Remote(link) => Some(link.io_plane()),
            Backend::Local(_) => None,
        }
    }

    /// Is a gpui overlay up that a native view would hide?
    fn overlay_up(&self) -> bool {
        // an address being typed keeps the keys from the pages too
        // and a walk's cards, held up by a modifier: the key coming up
        // ends it (a walk not yet shown takes nothing from a page: let
        // go quickly, it is over before anything was seen)
        self.menu.is_some() || self.finder.is_some() || self.selector.is_some() || self.url_edit.is_some() || self.commands.is_some() || self.switcher.as_ref().is_some_and(|s| s.shown()) || self.overview.is_some() || self.session_edit.is_some() || self.session_menu || self.tag_edit.is_some() || self.picker.is_some() || self.cwd_picker.is_some() || self.web_picker.is_some() || self.quick.is_some()
    }

    /// A web window's handle pressed (its header draws it, not a tag):
    /// acme's box, as any window's.
    /// B4 on a layout box -- shift-B1 on a laptop, as everywhere -- the
    /// window folded, down to its tag where it stands, or the column, a
    /// strip where it stands. True when it was. (`shift`: a press heard
    /// by its own element, as B1, before the mapping to B4.)
    fn fold_box(&mut self, bt: BoxTarget, button: MouseButton, shift: bool, cx: &mut Context<Self>) -> bool {
        let b4 = matches!(button, MouseButton::Navigate(_)) || (shift && button == MouseButton::Left);
        if !b4 || self.mouse.b1.is_some() {
            return false;
        }
        let r = match bt {
            BoxTarget::Win(w) => self.node.fold_window(&mut self.log, w),
            BoxTarget::Col(c) => self.node.fold_column(&mut self.log, c),
            BoxTarget::Edge(_) | BoxTarget::WinEdge(_) => return false,
        };
        if let Err(err) = r {
            eprintln!("layout: {err}");
        }
        self.after();
        cx.notify();
        true
    }

    pub fn press_handle(&mut self, w: WindowId, button: MouseButton, pos: Point<Pixels>, shift: bool, cx: &mut Context<Self>) {
        if self.fold_box(BoxTarget::Win(w), button, shift, cx) {
            cx.stop_propagation();
            return;
        }
        self.url_edit = None;
        if self.mouse.b1.is_none() {
            self.mouse.box_drag = Some((BoxTarget::Win(w), button, pos));
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// What the pages did: a navigation moves the window's path and the
    /// navigation stack (`Navigate`); titles are not kept yet.
    fn web_events(&mut self) {
        if self.webs.is_empty() {
            return;
        }
        for (w, ev) in self.webs.drain() {
            match ev {
                WebEvent::Navigated(url) => {
                    self.webs.navigated(w, &url);
                    self.tell_owner(w, PageEvent::Navigated { url: url.clone() });
                    if self.node.path_of(w) != url {
                        perform(&mut self.node, &mut self.log, vec![Proposal::Navigate { window: w, url }]);
                    }
                }
                WebEvent::Title(title) => {
                    // said after its address in its header, too
                    self.webs.set_title(w, &title);
                    self.tell_owner(w, PageEvent::Title { title })
                }
                // a link in a page a tool owns: the owner says where it goes
                WebEvent::Ask(url) => self.ask_owner(w, url),
                // the page's script to its owner, from a page the bridge is
                // for: a buffer page, or one a tool serves
                WebEvent::Message(json) if self.bridged(w) => self.tell_owner(w, PageEvent::Message { json }),
                WebEvent::Message(_) => {}
                WebEvent::Link(url) if self.page_owned(w) => self.ask_owner(w, url),
                WebEvent::Reload => self.webs.reload(w),
                // a link followed in a page of ours that leaves the host:
                // the system's browser, as a link in a document is; one
                // to the host's files, or its loopback (which only the
                // host reaches, through Web's proxy), a window on it
                WebEvent::Link(url) => self.follow_link(url),
                // a file link with a line: the file, at that line
                WebEvent::Open(path, line) => self.goto(Loc { session: None, name: path, pos: line.map(Pos::Line).unwrap_or(Pos::Keep) }),
                WebEvent::Wants(url, pressed) => self.page_wants(w, &url, pressed),
                WebEvent::Outside(url, pressed) => self.page_outside(w, &url, pressed),
                // the page did not come: its window says so where the
                // page would be (`web_failure`), and pulses no more
                WebEvent::Failed(f) => {
                    crate::shell::log_line(&format!("page {}: {}", f.url, f.why));
                    self.webs.set_failed(w, f);
                    self.tell_owner(w, PageEvent::Loading { started: false });
                }
                WebEvent::Loading(on) => {
                    self.webs.set_loading(w, on);
                    // another document: the last one's ticks are not its
                    if on {
                        self.webs.set_looks(w, "");
                    }
                    // a document anew: the room at its foot, and where the
                    // log says it is scrolled, said again
                    if !on {
                        self.webs.loaded(w);
                    }
                    self.tell_owner(w, PageEvent::Loading { started: on });
                }
                // a click in a page: the toasts go, and the window is
                // attended to, as a click in a text is
                WebEvent::Down => {
                    self.toasts.clear();
                    self.attend(w.window);
                }
                // a code block's copy handle: into the snarf buffer, and
                // the clipboard with it
                WebEvent::Copy(text) => self.snarf_text(text),
                // a page with diagrams to draw: mermaid for it
                WebEvent::Mermaid => self.webs.give_mermaid(w),
                // where the page is scrolled, for its scrollbar
                WebEvent::Scroll { top, height, view, line } => {
                    self.webs.set_scroll(w, top, height, view);
                    // the line at its top, to its owner as it changes (a
                    // preview, to put its file there as its face goes)
                    let end = top + view >= height - 4.;
                    if let Some(line) = line.filter(|l| self.page_lines.get(&w) != Some(&(*l, end))) {
                        self.page_lines.insert(w, (line, end));
                        self.tell_owner(w, PageEvent::Scrolled { line, end });
                    }
                }
                // its outline: where its headings are kept here, for the
                // lane; what they are said to the session, as a tool
                // says a text's, where every reader of outlines finds
                // it. A page says this at every change to its layout:
                // the session is told only of another outline
                // (`Node::set_page_outline`)
                WebEvent::Toc(text) => {
                    if let Some((items, show)) = self.webs.set_toc(w, &text) {
                        let by = self.node.attachment;
                        if self.node.pane(w).is_some_and(|x| x.is_page()) {
                            perform(&mut self.node, &mut self.log, vec![Proposal::PageOutline { window: w, by, items, show }]);
                        }
                    }
                }
                // where its Look's word is, for the ticks there
                WebEvent::Looks(text) => self.webs.set_looks(w, &text),
                // the page's cursor: set now, if the pointer is on that page
                WebEvent::Cursor(css) => {
                    self.webs.set_cursor(w, &css);
                    self.page_cursor_now = true;
                }
                WebEvent::Key(k) => self.page_keys.push(k),
                // the host's loopback, by its bare name: through the proxy
                WebEvent::Reroute(url) => {
                    self.webs.load(w, &url);
                    if self.node.path_of(w) != url {
                        perform(&mut self.node, &mut self.log, vec![Proposal::Navigate { window: w, url }]);
                    }
                }
            }
        }
    }

    /// A link followed in a page of ours that no owner speaks for: one
    /// that leaves the host, the system's browser, as a link in a
    /// document is; one to the host's files, or its loopback (which only
    /// the host reaches, through Web's proxy), a window on it.
    fn follow_link(&mut self, url: String) {
        // a file link with a line, or to a file a view does not show
        // (source, text): the file in a text window, there
        if let Some((path, line)) = apex_server::plane::host_file(&url).filter(|(p, line)| line.is_some() || !crate::web::shown_as_page(p)) {
            self.goto(Loc { session: None, name: path, pos: line.map(Pos::Line).unwrap_or(Pos::Keep) });
            return;
        }
        // another program's address (mailto:, an app's scheme): the Mac's
        if !crate::web::page_scheme(&url) {
            if let Err(e) = client_do("open", &url) {
                self.notice(&format!("open {url}: {e}\n"));
            }
            return;
        }
        if (url.starts_with("http://") || url.starts_with("https://")) && apex_server::plane::alias_loopback_url(&url) == url {
            crate::shell::log_line(&format!("link {url}: the system's browser"));
            if let Err(e) = std::process::Command::new("/usr/bin/open").arg(&url).spawn() {
                self.notice(&format!("open {url}: {e}\n"));
            }
        } else {
            crate::shell::log_line(&format!("link {url}: a window on it"));
            self.goto(Loc { session: None, name: url, pos: Pos::Keep });
        }
    }

    /// Body `w` is a page some tool owns, and we lead: what happens in
    /// it is the owner's to hear, and where its links go its to say.
    fn page_owned(&self, w: FaceRef) -> bool {
        matches!(self.backend, Backend::Remote(_)) && !self.fenced() && self.node.pane(w).is_some_and(|x| x.is_page() && x.owner.is_some_and(|o| o != self.node.attachment))
    }

    /// Page `w` has the script bridge: its document a buffer, or served by
    /// its tool -- never a page fetched from the web.
    fn bridged(&self, w: FaceRef) -> bool {
        let Some(win) = self.node.pane(w) else { return false };
        match win.body {
            Body::Page(apex_core::Source::Buffer(_)) => true,
            Body::Page(apex_core::Source::Url) => matches!(win.via, apex_core::Via::Tool(_)) && win.path.starts_with("tool://"),
            _ => false,
        }
    }

    /// Tell page `w`'s owner what happened in it.
    fn tell_owner(&mut self, w: FaceRef, event: PageEvent) {
        if self.page_owned(w) {
            if let Backend::Remote(link) = &self.backend {
                link.window_event(w, event);
            }
        }
    }

    /// Ask page `w`'s owner where the link to `url` goes; the answer is
    /// carried out when it comes (`page_answers`).
    fn ask_owner(&mut self, w: FaceRef, url: String) {
        let Backend::Remote(link) = &mut self.backend else { return };
        let id = link.ask(apex_server::proto::Request::Navigate { window: w, url: url.clone() });
        crate::shell::log_line(&format!("link {url} in window {w}: its owner asked"));
        self.page_asks.insert(id, (w, url));
    }

    /// The owners' answers to where links go, carried out: there (the
    /// page navigates, in the log), somewhere else, nowhere (the owner
    /// did what it means); or, unanswered, what the link would do with
    /// no owner. A buffer page does not navigate: its link is followed.
    pub fn page_answers(&mut self) {
        use apex_server::proto::{Answer, NavAnswer};
        let Backend::Remote(link) = &mut self.backend else { return };
        // owners' messages for their pages' scripts: handed over
        for (w, json) in std::mem::take(&mut link.page_posts) {
            self.webs.post(w, &json);
        }
        let Backend::Remote(link) = &mut self.backend else { return };
        let answered = std::mem::take(&mut link.answered);
        for (id, answer) in answered {
            let Some((w, url)) = self.page_asks.remove(&id) else { continue };
            crate::shell::log_line(&format!("link {url} in window {w}: the owner answered {answer:?}"));
            let to = match answer {
                Some(Answer::Navigate(NavAnswer::Handled)) => continue,
                Some(Answer::Navigate(NavAnswer::Redirect(u))) => u,
                _ => url,
            };
            // a page navigates on the web and the host's files; a link of
            // another kind (mailto:) is the system's, as anywhere
            let web = ["http://", "https://", "apexfile://", "file://", "tool://"].iter().any(|s| to.starts_with(s));
            let url_page = self.node.pane(w).is_some_and(|x| x.body == Body::Page(apex_core::Source::Url));
            if url_page && web {
                perform(&mut self.node, &mut self.log, vec![Proposal::Navigate { window: w, url: to }]);
                self.after();
            } else if url_page {
                if let Err(e) = std::process::Command::new("/usr/bin/open").arg(&to).spawn() {
                    self.notice(&format!("open {to}: {e}\n"));
                }
            } else {
                self.follow_link(to);
            }
        }
    }

    /// `logical_button` without recording it.
    /// ⌘ held (⌘-click is B3) or ⌥ (⌥-click is B2), no button down:
    /// what a click at `pos` would take is underlined, as an editor
    /// underlines a link under ⌘ -- the selection when the pointer is in
    /// it, else the word B3 would look for or open, or the one B2 would
    /// run. True when it changed.
    /// ⌘ and ⌥ as an event says they are now. Their release can go
    /// where gpui never hears it -- to a page with the keys, another
    /// window, another app -- and the pill (and the hand with it) would
    /// stay on every move after, until a click; the pointer's own events
    /// say what is held. (Control is left to `modifiers_changed`, which
    /// ends the ctrl-tab walk on its release.)
    pub fn hint_mods(&mut self, m: gpui::Modifiers) {
        // all of them, as they are now: one let go where it was not heard
        // (another app in front) would else stay held here -- control,
        // which with ⌥ looks under a lens (`peeked`), as much as ⌘ and ⌥
        self.mouse.mods = m;
    }

    pub fn update_hint(&mut self, pos: Point<Pixels>) -> bool {
        let m = self.mouse.mods;
        let held = self.mouse.b1.is_some() || self.mouse.b2.is_some() || self.mouse.b3.is_some() || self.mouse.box_drag.is_some();
        let kind = if held || m.shift || m.control {
            None
        } else if m.platform && !m.alt {
            Some(HlKind::Look)
        } else if m.alt && !m.platform {
            Some(HlKind::Exec)
        } else {
            None
        };
        let new = kind.and_then(|k| match self.locate(pos) {
            Some((Target::View(v), Region::Text(off))) => {
                let d = Drag { view: v, anchor: off };
                let (a, z) = match self.explicit_range_at(d) {
                    Some((_, r)) => r,
                    None => {
                        let t = self.text_of(v)?;
                        match (k, v) {
                            (HlKind::Look, _) => self.look_range_in(v, &t, off),
                            (HlKind::Exec, v) if v.is_body() => {
                                let doc = v.face().and_then(|at| self.doc_of(at));
                                doc.map_or_else(|| self.exec_word(v, &t, off), |doc| Self::drawn_run(&doc.doc, &t, off, |t, i| expand(t, i, is_exec_char)))
                            }
                            (HlKind::Exec, _) => self.exec_word(v, &t, off),
                        }
                    }
                };
                (a < z).then_some((v, a, z, k))
            }
            _ => None,
        });
        // a terminal's screen: what the click would take of it
        let term = kind.and_then(|k| match self.locate(pos) {
            Some((Target::Term(w, _), Region::Term(c, r))) => {
                let (text, (a, b)) = self.term_take(w, c, r, k)?;
                let top = self.term_top(w);
                Some(TermHint { window: w, from: (a.0, top + a.1 as u64), to: (b.0, top + b.1 as u64), kind: k, text })
            }
            _ => None,
        });
        let changed = new != self.hint || term != self.term_hint;
        self.hint = new;
        self.term_hint = term;
        if changed {
            self.hint_ask();
        }
        changed
    }

    /// The hint has changed: what a click on it would do, said when that
    /// is more than the plain thing -- by a badge on the pointer's hand
    /// where it opens something or goes somewhere, in words beside the
    /// pill otherwise. ⌥ on one of apex's own commands: what the command
    /// does, known here, in words. ⌘: what the session's rules would do
    /// with the text -- asked of the host without doing it (a dry plumb,
    /// as B3 would send it), once for a text as it stands; the pill is
    /// drawn meanwhile under the plain hand, and the badge or the words
    /// come when the answer does (`hint_answers`). Nothing waits on it.
    fn hint_ask(&mut self) {
        self.hint_says = None;
        self.hint_badge = None;
        // a terminal's: its words are what a click sends, with no place
        // to expand at (`mouse_up`'s `look`)
        if let Some(h) = self.term_hint.clone() {
            if h.kind == HlKind::Exec {
                self.hint_says = crate::commands::about(&h.text).map(|(says, _)| says.to_string());
                return;
            }
            let key = HintKey::Term(h.window, h.text.clone());
            if let Some((says, badge)) = self.hint_known.get(&key) {
                (self.hint_says, self.hint_badge) = (says.clone(), *badge);
                return;
            }
            if self.hint_asked.contains(&key) {
                return;
            }
            let Backend::Remote(link) = &mut self.backend else { return };
            link.send(&ClientMsg::Plumb { ctx: ExecCtx::Window(h.window), text: h.text.trim().to_string(), dir: None, edit_only: false, dry: true, at: None, sel: None, alt: None, reverse: false, verb: None });
            self.hint_asked.push_back(key);
            return;
        }
        let Some((v, a, z, kind)) = self.hint else { return };
        let Some(text) = self.text_of(v).map(|t| self.words_in(v, &t, (a, z))) else { return };
        if kind == HlKind::Exec {
            self.hint_says = crate::commands::about(&text).map(|(says, _)| says.to_string());
            return;
        }
        // where the pointer is, as a click there says it
        let at = self.locate(self.pointer.unwrap_or(self.last_mouse)).and_then(|(_, r)| match r {
            Region::Text(off) => Some(off),
            _ => None,
        });
        // a document's link: what B3 would do with where it goes, which is
        // what is asked about, not the words under the pointer. A heading
        // of the document itself no rule is asked about: said here, when
        // there is one of the name
        let link = self.link_dest(v, at.unwrap_or(a));
        if let (Some(crate::doc::Dest::Heading(name)), Some(w)) = (&link, v.face().filter(|_| v.is_body())) {
            let text = self.view_text(v);
            let found = self.doc_of(w).is_some_and(|d| d.doc.heading_named(&text, name).is_some());
            self.hint_says = found.then(|| format!("Go to #{name}"));
            return;
        }
        let link = link.and_then(|d| d.text());
        let Ok(buffer) = self.node.view_buffer(v) else { return };
        let version = self.node.state.buffer(buffer).map(|b| b.version).unwrap_or(0);
        let key = HintKey::Text(v, a, z, version);
        if let Some((says, badge)) = self.hint_known.get(&key) {
            (self.hint_says, self.hint_badge) = (says.clone(), *badge);
            return;
        }
        if self.hint_asked.contains(&key) {
            return;
        }
        if !matches!(self.backend, Backend::Remote(_)) {
            return;
        }
        // the host expands from the pointer as it would for the click; a
        // link's destination is sent as it is, with no place to expand at
        let (text, at) = match link {
            Some(to) => (to, None),
            None => (text, Some(Span { buffer, q0: at.unwrap_or(a), q1: at.unwrap_or(a) })),
        };
        let ctx = self.ctx_of(v);
        let Backend::Remote(link) = &mut self.backend else { return };
        link.send(&ClientMsg::Plumb { ctx, text, dir: None, edit_only: false, dry: true, at, sel: None, alt: None, reverse: false, verb: None });
        self.hint_asked.push_back(key);
    }

    /// Everything that is of the session shown and not of the next: put
    /// away as the session is changed (`park`, `adopt`), so that nothing
    /// asked of one is answered, typed into or run in another -- a palette
    /// or a field left up, and what the hints were asked and told (their
    /// answers come in the order asked, on the link they were asked on).
    pub fn leave_session_ui(&mut self) {
        self.commands = None;
        self.finder = None;
        self.quick = None;
        self.completion = None;
        self.tag_edit = None;
        self.picker = None;
        self.cwd_picker = None;
        self.web_picker = None;
        self.url_edit = None;
        self.session_edit = None;
        self.session_menu = false;
        self.win_hover = None;
        self.menu = None;
        self.hint = None;
        self.term_hint = None;
        self.hint_says = None;
        self.hint_badge = None;
        self.hint_at = None;
        self.hint_asked.clear();
        self.hint_known.clear();
        self.code_hover = None;
        self.code_copied = None;
        self.followed = None;
    }

    /// What the host has said its rules would do, each for the text
    /// asked about in its turn: kept, and shown if the hint is still
    /// that text.
    /// The words for a click that would go to a section of a window
    /// here (`%12:@34`): the window's name and the section's title, as
    /// its outline has it -- a command's line, a heading's words --
    /// which the reference itself does not say. None for anything else,
    /// or a section the outline does not have.
    fn hint_section(&self, last: &str) -> Option<String> {
        let Would::Named(name, Some(addr), said) = Would::read(last)? else { return None };
        let id = addr.strip_prefix('@')?;
        let at = self.node.named(name)?;
        let entries = apex_server::outline::of(&self.node, at, 0)?;
        let title = entries.iter().find(|e| e.id.as_deref() == Some(id)).map(|e| e.title.trim())?;
        let short = |s: &str, n: usize| if s.chars().count() > n { format!("{}…", s.chars().take(n).collect::<String>()) } else { s.to_string() };
        Some(format!("{} › {}", short(if said.is_empty() { name } else { called(said) }, 30), short(title, 50)))
    }

    fn hint_answers(&mut self) {
        let Backend::Remote(link) = &mut self.backend else { return };
        if link.traces.is_empty() {
            return;
        }
        for lines in std::mem::take(&mut link.traces) {
            let Some(key) = self.hint_asked.pop_front() else { continue };
            let says = lines.last().and_then(|l| self.hint_section(l).or_else(|| hint_words(l)));
            let badge = lines.last().and_then(|l| hint_badge(l));
            // (kept while it is not many: a text changed is another key)
            if self.hint_known.len() > 512 {
                self.hint_known.clear();
            }
            self.hint_known.insert(key.clone(), (says.clone(), badge));
            let current = match &key {
                HintKey::Text(kv, ka, kz, _) => self.hint.is_some_and(|(v, a, z, k)| k == HlKind::Look && (v, a, z) == (*kv, *ka, *kz)),
                HintKey::Term(w, text) => self.term_hint.as_ref().is_some_and(|h| h.kind == HlKind::Look && h.window == *w && h.text == *text),
            };
            if current {
                (self.hint_says, self.hint_badge) = (says, badge);
            }
        }
    }

    /// Which documents that follow their end (a conversation) are
    /// scrolled up from it, from the frame just drawn: each gets a pill
    /// at its foot to go back by (`end_pill`). And how much text each
    /// had when its end was last in sight, which is how the pill knows
    /// that more has come since.
    pub fn note_ends(&mut self) {
        let mut up = HashMap::new();
        for (v, l) in &self.layouts {
            let Some(w) = v.face().filter(|_| v.is_body()) else { continue };
            if !(self.node.pane(w).is_some_and(|p| p.doc) && self.node.live_of(w)) {
                continue;
            }
            if l.end_over(px(self.strip_room.get(&w.window).copied().unwrap_or(0.))) {
                self.end_seen.insert(w, l.text_len);
            } else {
                let fresh = self.end_seen.get(&w).is_some_and(|seen| l.text_len > *seen);
                up.insert(w, fresh);
            }
        }
        self.end_seen.retain(|w, _| self.node.pane(*w).is_some());
        // what is kept for a document goes with its body, or when the
        // body is drawn as a text again: its lines as read, which of
        // its folds are open
        if !(self.doc_cache.is_empty() && self.doc_open.is_empty() && self.doc_wide.is_empty()) {
            let docs: HashSet<FaceRef> = self.node.state.windows.values().flat_map(|x| x.bodies()).filter(|(_, p)| p.doc).map(|(at, _)| at).collect();
            self.doc_cache.retain(|w, _| docs.contains(w));
            self.doc_open.retain(|(w, _)| docs.contains(w));
            self.doc_wide.retain(|w| docs.contains(w));
        }
        self.diff_land();
        if !self.diff_cache.is_empty() {
            let diffs: HashSet<FaceRef> = self.node.state.windows.values().flat_map(|x| x.bodies()).filter(|(_, p)| p.diff).map(|(at, _)| at).collect();
            self.diff_cache.retain(|w, _| diffs.contains(w));
            self.diff_said.retain(|w, _| diffs.contains(w));
            self.diff_shut.retain(|(w, _)| diffs.contains(w));
        }
        self.ends_up = up;
    }

    /// The pill at the foot of a conversation scrolled up from its end,
    /// as Manifold's has: an arrow down, and a click on it shows the end
    /// again, where what comes is followed. While the work behind the
    /// window goes on, the spinner is in it in the arrow's place; and
    /// what has come since the end was last in sight puts a dot at its
    /// corner. None for a window at its end, or not such a document.
    pub fn end_pill(&self, w: FaceRef, cx: &mut Context<Self>) -> Option<gpui::Div> {
        use gpui::{div, prelude::*};
        const SIDE: f32 = 30.;
        let fresh = *self.ends_up.get(&w)?;
        let t = crate::theme::theme();
        let working = self.node.window_status(w.window).is_some_and(|s| s.state == apex_core::status::State::Working);
        let ink = crate::text_element::rgb(t.text);
        let mark = if working {
            gpui::canvas(|_, _, _| {}, move |b, _, window, _| crate::text_element::paint_spinner(window, b.center(), 6., 1.5, ink)).size(px(16.)).into_any_element()
        } else {
            crate::icons::element("down", 16., t.text).into_any_element()
        };
        let shadow = gpui::BoxShadow { color: gpui::hsla(0., 0., 0., 0.18), offset: point(px(0.), px(1.)), blur_radius: px(5.), spread_radius: px(0.), inset: false };
        let pill = div()
            .id(("end-pill", w.window.0))
            .relative()
            .size(px(SIDE))
            .rounded(px(SIDE / 2.))
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::rgb(t.body_bg))
            .border_1()
            .border_color(gpui::rgb(t.body_border))
            .shadow(vec![shadow])
            .cursor(gpui::CursorStyle::PointingHand)
            .child(mark)
            // what has come since the end was last seen: a dot, the accent's,
            // ringed in the paper so it stands off the pill's edge
            .children(fresh.then(|| div().absolute().top(px(-2.)).right(px(-2.)).size(px(10.)).rounded(px(5.)).bg(gpui::rgb(t.accent)).border(px(1.5)).border_color(gpui::rgb(t.body_bg))))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |acme, _, _, cx| {
                    cx.stop_propagation();
                    let v = w.view();
                    if let Some(len) = acme.text_of(v).map(|t| t.len()) {
                        // (at the foot of what shows, over the strip:
                        // four quarters, `lay_doc`)
                        acme.show_at.insert(v, (len, 4));
                    }
                    cx.notify();
                }),
            );
        Some(div().size_full().flex().items_center().justify_center().child(pill))
    }

    /// The pointer over a hint: the link's hand, badged with where the
    /// click opens or goes to once the host has said (`hint_badge`), the
    /// plain hand until then and where there is nothing to badge it with.
    /// Called as a frame is made, with the hint as it now is; the texts
    /// then ask for `hint_hand`. gpui sets a cursor only when the style
    /// it wants changes, and the badged hand is one style whatever its
    /// badge (`cursor::BADGED_HAND`): so as a badge comes or changes the
    /// window's cursor rects are made again and the hand set at once --
    /// the answer comes when it comes, and the pointer need not move to
    /// show it. As the hint goes the style asked is another (the arrow),
    /// which gpui sets itself, as it did the plain hand's going.
    pub fn hint_pointer(&mut self, window: &Window) {
        let badge = self.hint_badge.filter(|_| self.hinted());
        let worn = badge.and_then(|b| crate::cursor::wear(b.symbol()).map(|another| (b, another)));
        let was = std::mem::replace(&mut self.hint_wore, worn.map(|(b, _)| b));
        if !window.is_window_active() {
            return;
        }
        match worn {
            Some((b, another)) if another || was != Some(b) => crate::dragdata::cursor_again(window, crate::cursor::BADGED_HAND),
            // the badge gone and the hint still there (another text, not
            // yet answered for): the plain hand, as promptly
            None if was.is_some() && self.hinted() => crate::dragdata::cursor_again(window, gpui::CursorStyle::PointingHand),
            _ => {}
        }
    }

    /// The style a text asks for while there is a hint: the hand, badged
    /// or plain, as `hint_pointer` found it for this frame.
    pub fn hint_hand(&self) -> Option<gpui::CursorStyle> {
        if !self.hinted() {
            return None;
        }
        Some(if self.hint_wore.is_some() { crate::cursor::BADGED_HAND } else { gpui::CursorStyle::PointingHand })
    }

    /// The words the pill draws: the hint's, unless the pointer's badge
    /// says them (`words_drawn`).
    fn hint_words_drawn(&self) -> Option<&str> {
        words_drawn(self.hint_says.as_deref(), self.hint_badge, self.hint_wore.is_some())
    }

    /// Where the hint's words go, from the frame just drawn (the layouts
    /// are made again in this one): under the hint's first rune.
    pub fn hint_anchor(&mut self) {
        if self.hint_words_drawn().is_none() {
            self.hint_at = None;
            return;
        }
        // (a terminal's: its first cell, where that is on the screen)
        if let Some(h) = &self.term_hint {
            let top = self.term_top(h.window);
            self.hint_at = self.term_layouts.get(&h.window).filter(|_| h.from.1 >= top).map(|l| (l.text_origin + point(l.cell_w * h.from.0 as f32, l.line_height * (h.from.1 - top) as f32), l.line_height));
            return;
        }
        self.hint_at = self.hint.and_then(|(v, a, _, _)| {
            let l = self.layouts.get(&v)?;
            Some((l.point_of(a)?, l.line_height))
        });
    }

    /// Is there a hint: ⌘ or ⌥ held over what a click would take, in a
    /// text or on a terminal's screen.
    pub fn hinted(&self) -> bool {
        self.hint.is_some() || self.term_hint.is_some()
    }

    /// The hint's words: a small label under the pill, in the sweep's own
    /// ink on the panel's paper -- never over the text the click takes.
    /// A command it would run, a tool it would ask; what it would open
    /// or go to is the pointer's badge to say (`hint_pointer`), and no
    /// words are drawn for it.
    pub fn hint_says_element(&self, viewport: gpui::Size<Pixels>) -> Option<gpui::AnyElement> {
        use gpui::{div, prelude::*};
        let kind = self.term_hint.as_ref().map(|h| h.kind).or(self.hint.map(|h| h.3))?;
        let (says, (at, lh)) = (self.hint_words_drawn()?.to_string(), self.hint_at?);
        let t = crate::theme::theme();
        let ink = t.sweep(kind == HlKind::Exec).1;
        // kept in the window: over the pill where there is no room under
        // it (the window's last line), and in from the right edge by as
        // much as its words take (about, at this size)
        const H: f32 = 20.;
        let wide = px(says.chars().count() as f32 * 6.6 + 16.);
        let under = at.y + lh + px(2.);
        let top = if under + px(H) > viewport.height { at.y - px(H + 2.) } else { under };
        let left = (at.x - px(3.)).min(viewport.width - wide - px(4.)).max(px(4.));
        let label = div()
            .absolute()
            .left(left)
            .top(top)
            .max_w(viewport.width - px(8.))
            .truncate()
            .px(px(6.))
            .py(px(1.5))
            .rounded(px(5.))
            .bg(gpui::rgb(t.panel_bg))
            .border_1()
            .border_color(gpui::rgb(t.body_border))
            .font_family(crate::fonts::ui())
            .text_size(px(11.5))
            .text_color(gpui::rgb(ink))
            .child(says);
        Some(gpui::deferred(label).with_priority(1).into_any_element())
    }

    /// Is the pointer in `key`'s scrollbar's lane: its bar in the full
    /// ink, and B1 B2 B3 acme's scrollbar there.
    pub fn lane_open(&self, key: ViewId) -> bool {
        self.lane_hover == Some(key)
    }

    /// Whether a scrollbar is in use, its bar in the full ink
    /// (`lane::in_use`): while its text (terminal, page) moves and a
    /// moment after, while the pointer is in its lane or a button
    /// scrolls there. `key` names the scrollbar (a text, or a window's
    /// body), `at` where it is now. And when it is to be drawn again, if
    /// it is: once, when it has stopped moving for long enough
    /// (`text_element::draw_again_at`). There is no fade: at rest
    /// nothing is asked for.
    pub fn scroller(&mut self, key: ViewId, at: u64) -> (bool, Option<std::time::Instant>) {
        if self.scroll_pos.insert(key, at).is_some_and(|was| was != at) {
            self.scrolled_at.insert(key, std::time::Instant::now());
        }
        let held = self.lane_hover == Some(key)
            || matches!(self.mouse.scrolling, Some((t, _, _)) if match t {
                Target::View(v) => v == key,
                Target::Term(w, _) => ViewId::Body(w) == key,
                Target::Web(w) => w.view() == key,
            });
        let moved = self.scrolled_at.get(&key).copied();
        let (used, wait) = crate::lane::in_use(held, moved.map(|m| m.elapsed()));
        // (the one time, however often it is asked: when the move's hold ends)
        (used, wait.and(moved).map(|m| m + crate::lane::MOVING))
    }

    /// A force click (a trackpad pressed hard, macOS's "look up"): B3.
    /// The press so far was B1's; at the deep press it becomes a B3 press
    /// where it is, and its release is B3's -- a Look, or what the
    /// plumber opens. Only a press that has not swept anything yet, and
    /// only once a press.
    pub fn mouse_pressure(&mut self, e: &gpui::MousePressureEvent, window: &mut Window, cx: &mut Context<Self>) {
        if e.stage != gpui::PressureStage::Force || self.mouse.left_as != Some(MouseButton::Left) {
            return;
        }
        let swept = match self.mouse.b1 {
            Some(Drag { view, anchor }) => self.node.state.buffer(match self.node.view_buffer(view) {
                Ok(b) => b,
                Err(_) => return,
            }).map(|b| {
                let v = b.view(view);
                v.q0 != anchor || v.q1 != anchor
            }).unwrap_or(false),
            None if self.mouse.term_drag.is_some() => self.term_sel.is_some_and(|(_, a, b)| a != b),
            None => return,
        };
        if swept {
            return;
        }
        // B1's press is let go of, unfinished; B3's is made in its place
        self.mouse.b1 = None;
        self.mouse.term_drag = None;
        self.term_sel = None;
        self.mouse.left_as = None;
        let down = MouseDownEvent { button: MouseButton::Left, position: e.position, modifiers: gpui::Modifiers { platform: true, ..Default::default() }, click_count: 1, first_mouse: false };
        self.mouse_down(&down, window, cx);
        cx.notify();
    }

    fn logical_button_peek(&self, e: &MouseDownEvent) -> MouseButton {
        if e.button != MouseButton::Left {
            return e.button;
        }
        if e.modifiers.alt {
            MouseButton::Middle
        } else if e.modifiers.platform {
            MouseButton::Right // control as well: cmd-B3
        } else if e.modifiers.shift {
            MouseButton::Navigate(gpui::NavigationDirection::Back)
        } else {
            MouseButton::Left
        }
    }

    /// Command held on B3 (a real one), or control on the click that
    /// stands in for it (cmd-click), so cmd-B3 can be typed on a laptop.
    fn b3_cmd(e: &MouseDownEvent) -> bool {
        if e.button == MouseButton::Left {
            e.modifiers.platform && e.modifiers.control
        } else {
            e.modifiers.platform
        }
    }

    /// B4 on a window: the tools menu (libdraw's `menuhit`, as the
    /// mariusae/plan9port acme uses it): the verbs the rules offer this
    /// window -- or, where no tool offers one, the window's own words
    /// (`commands::menu_items`, of the rows ⌘P lists from) -- popped up
    /// so the last one chosen is under the pointer, which is warped onto
    /// it; tracked while the button is held; the item under the pointer
    /// on release runs as B2 would, none if it is released outside. It
    /// never opens with a word that destroys something under the
    /// pointer (`commands::menu_start`): a click alone does not close a
    /// window.
    fn menu_open(&mut self, w: WindowId, at: Point<Pixels>, window: &mut Window) {
        let mut words = crate::commands::menu_items(&self.rows_for(Some(w)));
        // the current hit list's, under a hairline (`walk.rs`)
        let hits: Vec<menu::Item> = self.hit_items(w).into_iter().filter(|i| !words.contains(&i.word)).collect();
        let split = words.len();
        words.extend(hits.iter().map(|i| i.word.clone()));
        if words.is_empty() {
            return;
        }
        let items: Vec<menu::Item> = words[..split].iter().cloned().map(menu::Item::from).chain(hits).collect();
        // the items measured in the face the menu sets them in
        let fs = menu::face();
        let run = |len: usize| gpui::TextRun { len, font: fs.font.clone(), color: gpui::black(), background_color: None, underline: None, strikethrough: None };
        let maxwid = items.iter().map(|i| (i.lead(), i.text())).map(|(lead, i)| lead + f32::from(window.text_system().shape_line(i.clone().into(), fs.size, &[run(i.len())], None).width).ceil() as i32).max().unwrap_or(0);
        let last: Vec<&str> = self.menu_last.as_deref().into_iter().chain(self.menu_verb.as_deref()).collect();
        let checked = crate::commands::menu_start(&words, &last);
        // the screen, for menuhit, acme's area
        let mut m = menu::Menu::place(w, items, Some(split), checked, maxwid, menu::ROW_H, self.row_pt(at), self.node.state.layout.r);
        // moveto: the pointer onto the item, so a click alone repeats it
        // -- or, with no item it may open on, just above the rows, where
        // a click alone chooses nothing
        if checked.is_none() {
            m.lasti = -1;
        }
        let ir = if checked.is_some() { m.item_rect(m.lasti) } else { apex_core::tiling::Rect::new(m.textr.x0, m.menur.y0, m.textr.x1, m.textr.y0) };
        let center = point(px(((ir.x0 + ir.x1) / 2) as f32 + self.left()), px(((ir.y0 + ir.y1) / 2) as f32 + self.top()));
        crate::warp::move_to(window, center);
        self.pointer = Some(center);
        self.last_mouse = center;
        self.menu = Some(m);
        self.menu_opened = Some(std::time::Instant::now());
        self.menu_closing = None;
    }

    /// The pointer moved with the menu's button held: highlight what is
    /// under it, none outside; on the scroll bar, scroll.
    fn menu_track(&mut self, pos: Point<Pixels>) {
        let (x, y) = self.row_pt(pos);
        let Some(m) = self.menu.as_mut() else { return };
        let i = m.sel(x, y);
        if i >= 0 {
            m.lasti = i;
            return;
        }
        m.lasti = -1;
        if m.scrolling && m.scrollr.contains(x, y) {
            let nitem = m.items.len() as i32;
            let mut noff = ((y - m.scrollr.y0) * nitem) / m.scrollr.dy().max(1) - m.nitemdrawn / 2;
            noff = noff.clamp(0, (nitem - m.nitemdrawn).max(0));
            m.off = noff;
        }
    }

    /// The menu's button came up: the highlighted item runs.
    fn menu_up(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.menu.take() else { return };
        // drawn a moment more as it goes: what was run blinking, then fading
        let chosen = m.chosen().is_some();
        self.menu_closing = Some((m.clone(), std::time::Instant::now(), chosen));
        if m.lasti >= 0 {
            if let Some(item) = m.items.get((m.lasti + m.off) as usize).cloned() {
                // what a click next time repeats -- not `Hits`: the list
                // looked at, the next hit is what is wanted again
                if item.word != "Hits" {
                    self.menu_last = Some(item.word.clone());
                    if !matches!(item.word.as_str(), "Next" | "Prev") {
                        self.menu_verb = Some(item.word.clone());
                    }
                }
                self.execute(self.node.ctx_of(m.window), &item.word, cx);
            }
        }
    }

    /// acme's `textcomplete`, inline: the path fragment before `q0` goes
    /// to the server, which knows the file system; the names that complete
    /// it come back to be typed in or chosen from (`completion.rs`).
    pub fn complete(&mut self, v: ViewId, q0: usize) {
        let Some(t) = self.text_of(v) else { return };
        let mut q = q0;
        while q > 0 && is_file_char(t.char_at(q - 1)) {
            q -= 1;
        }
        let prefix = t.slice(q, q0);
        let ctx = self.ctx_of(v);
        match &mut self.backend {
            Backend::Local(server) => {
                let dir = server.dir_of(&self.node, ctx);
                let names = server.candidates(&dir, &prefix);
                self.candidates.push(apex_server::proto::Candidates { view: v, at: q0, prefix, names });
            }
            Backend::Remote(link) => link.send(&ClientMsg::Candidates { view: v, ctx, at: q0, prefix }),
        }
        self.after();
    }

    fn scrollbar_click(&mut self, view: ViewId, pos: Point<Pixels>, dir: i64) {
        let Some(l) = self.layouts.get(&view) else { return };
        let frac = ((pos.y - l.bounds.top()) / l.bounds.size.height).clamp(0., 1.);
        let fit = l.lines_that_fit() as f32;
        if dir == 0 {
            if let Some(t) = self.text_of(view) {
                self.set_origin(view, bar_origin(&t, frac));
            }
        } else {
            let n = ((fit * frac) as i64).max(1);
            self.scroll_by(view, n * dir);
        }
    }

    /// acme's scrollbar on a page: button 1 takes the page back by as
    /// far as the pointer is down the bar, button 3 forward by as much
    /// (what is at the pointer comes to the top), button 2 to the part of
    /// the page as far down as the pointer is down the bar.
    fn web_scrollbar_click(&mut self, w: FaceRef, pos: Point<Pixels>, dir: i64) {
        let Some(b) = self.web_bars.get(&w).copied() else { return };
        let down = f64::from(f32::from(pos.y - b.top()));
        // at least a line, as acme scrolls at least one
        let step = down.max(16.);
        // a PDF's lane: its view scrolled
        if self.pdfs.has(w) {
            match dir {
                -1 => self.pdfs.scroll_by(w, -step),
                1 => self.pdfs.scroll_by(w, step),
                _ => self.pdfs.scroll_to_fraction(w, (down / f64::from(f32::from(b.size.height)).max(1.)).clamp(0., 1.)),
            }
            return;
        }
        match dir {
            -1 => self.webs.scroll_by(w, -step),
            1 => self.webs.scroll_by(w, step),
            _ => self.webs.scroll_to_fraction(w, (down / f64::from(f32::from(b.size.height)).max(1.)).clamp(0., 1.)),
        }
    }

    fn term_scrollbar_click(&mut self, w: WindowId, t: TermId, pos: Point<Pixels>, dir: i64) {
        let Some(l) = self.term_layouts.get(&w) else { return };
        let frac = ((pos.y - l.bounds.top()) / l.bounds.size.height).clamp(0., 1.);
        let rows = l.rows.len();
        if dir == 0 {
            // B2: the line as far down the history and screen together as
            // the pointer is down the bar comes to the top, as a text's
            // does (the screen's last rows at most)
            let Some(term) = self.node.state.terms.get(&t) else { return };
            let last = term.total.saturating_sub(rows as u64);
            let to = ((term.total as f64 * frac as f64) as u64).min(last);
            let delta = to as i64 - term.top as i64;
            if delta != 0 {
                self.term_scroll(t, delta as isize);
            }
            return;
        }
        let n = ((rows as f32 * frac) as isize).max(1);
        self.term_scroll(t, n * dir as isize);
    }

    pub fn scroll_wheel(&mut self, e: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        // an overlay up has the wheel (its list scrolls itself)
        if self.selector.is_some() || self.finder.is_some() || self.quick.is_some() || self.commands.is_some() {
            return;
        }
        // over a PDF's pages: its view scrolled, down and across
        if let Some(at) = self.pdfs.at_point(e.position).filter(|_| !self.over_overlay(e.position)) {
            self.attend(at.window);
            let (dx, dy) = match e.delta {
                ScrollDelta::Lines(p) => (-f64::from(f32::from(p.x)) * 40., -f64::from(f32::from(p.y)) * 40.),
                ScrollDelta::Pixels(p) => (-f64::from(f32::from(p.x)), -f64::from(f32::from(p.y))),
            };
            self.pdfs.scroll_by2(at, dx, dy);
            cx.notify();
            return;
        }
        let Some((target, region)) = self.locate(e.position) else { return };
        // the wheel in a window attends to it, as a click or a key does
        if let Some(w) = target.window() {
            self.attend(w);
        }
        if let Target::Web(w) = target {
            let dy = match e.delta {
                ScrollDelta::Lines(p) => -f64::from(f32::from(p.y)) * 40.,
                ScrollDelta::Pixels(p) => -f64::from(f32::from(p.y)),
            };
            if self.pdfs.has(w) {
                self.pdfs.scroll_by(w, dy);
                cx.notify();
            } else {
                self.webs.scroll_by(w, dy);
            }
            return;
        }
        // a body under the trackpad (a device that says how far, in pixels):
        // scrolled as a native view is; a wheel that clicks by lines keeps
        // acme's steps
        if let (Target::View(v), ScrollDelta::Pixels(p)) = (target, e.delta) {
            if v.is_body() {
                self.smooth_scroll(v, -f32::from(p.y), e.touch_phase, cx);
                return;
            }
        }
        let lh = match target {
            Target::Term(w, _) => self.term_layouts.get(&w).map(|l| l.line_height),
            Target::View(v) => self.layouts.get(&v).map(|l| l.line_height),
            Target::Web(_) => None,
        };
        let Some(lh) = lh else { return };
        let lines = match e.delta {
            ScrollDelta::Lines(p) => p.y,
            ScrollDelta::Pixels(p) => p.y / lh,
        };
        let rest = match self.mouse.wheel_rest {
            Some((t, r)) if t == target => r,
            _ => 0.,
        };
        let total = -f32::from(lines) + rest;
        let n = total.round() as i64;
        self.mouse.wheel_rest = Some((target, total - n as f32));
        if n == 0 {
            return;
        }
        match target {
            Target::View(v) => self.scroll_by(v, n),
            Target::Term(_, t) => {
                // the cell under the pointer: a program reading the mouse
                // gets the wheel there
                let at = match region {
                    Region::Term(c, r) => Some((c as u16, r as u16)),
                    _ => None,
                };
                self.term_wheel(t, n as isize, at);
            }
            Target::Web(_) => {}
        }
        cx.notify();
    }

    // ---- keyboard ------------------------------------------------------------

    /// Keys go to the text under the pointer, as in acme: the subject's
    /// (`key_typed`).
    pub fn key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // looking under a lens: what shows takes no keys
        if self.peeked().is_some() {
            return;
        }
        // typing: the caret solid while it goes on
        self.caret_since = std::time::Instant::now();
        self.caret_on = true;
        // a look ended by Escape is emptied by the next Escape only
        if e.keystroke.key != "escape" {
            self.look_ended = None;
        }
        // ctrl-tab: the walk through the sessions, while control is held
        // (`switcher`); the keys are its own until control is let go
        {
            let ks = &e.keystroke;
            // the overview up: the keys are its (the arrows, return, escape)
            if self.overview.is_some() {
                let key = ks.key.clone();
                self.overview_key(&key, window, cx);
                return;
            }
            if ks.modifiers.control && ks.key == "tab" {
                self.switcher_step(ks.modifiers.shift, window, cx);
                return;
            }
            if self.switcher.is_some() {
                let key = ks.key.clone();
                self.switcher_key(&key, window, cx);
                return;
            }
        }
        // a key: Alt was not tapped alone
        self.alt_tap = false;
        // a compose sequence pending: the keys build it, and what it
        // makes is typed as one key wherever the keys go (plan9port's
        // devdraw); escape drops it, and a key no sequence goes on
        // with types the keys as they were, then itself
        if let Some(mut keys) = self.compose.take() {
            let ks = &e.keystroke;
            let m = ks.modifiers;
            if ks.key == "escape" {
                return;
            }
            let printable = ks.key_char.as_deref().is_some_and(|s| s.chars().count() == 1 && !s.starts_with(char::is_control));
            if printable && !(m.control || m.platform || m.alt || m.function) {
                keys.push(ks.clone());
                let seq: String = keys.iter().filter_map(|k| k.key_char.as_deref()).collect();
                match crate::compose::step(&seq) {
                    crate::compose::Step::More => self.compose = Some(keys),
                    crate::compose::Step::Done(c) => {
                        let k = Keystroke { key: c.to_string(), key_char: Some(c.to_string()), modifiers: Modifiers::default() };
                        self.key_typed(&KeyDownEvent { keystroke: k, is_held: false, prefer_character_input: false }, window, cx);
                    }
                    crate::compose::Step::Fail => {
                        for k in keys {
                            self.key_typed(&KeyDownEvent { keystroke: k, is_held: false, prefer_character_input: false }, window, cx);
                        }
                    }
                }
                return;
            }
            for k in keys {
                self.key_typed(&KeyDownEvent { keystroke: k, is_held: false, prefer_character_input: false }, window, cx);
            }
        }
        self.key_typed(e, window, cx);
    }

    /// A key typed (or made by a compose sequence), to what has the keys.
    fn key_typed(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // ^F's list: ↑ ↓ return tab escape are its; the rest go to the
        // text, and the list follows
        if self.completion.is_some() && !e.keystroke.modifiers.platform && self.completion_key(&e.keystroke.key, cx) {
            return;
        }
        if self.finder.is_some() {
            let ks = &e.keystroke;
            self.finder_key(&ks.key, ks.key_char.as_deref(), &ks.modifiers, window, cx);
            return;
        }
        if self.quick.is_some() && !(e.keystroke.modifiers.platform && e.keystroke.key == "o") {
            let ks = &e.keystroke;
            self.quick_key(&ks.key, ks.key_char.as_deref(), &ks.modifiers, window, cx);
            return;
        }
        if self.url_edit.is_some() {
            let ks = &e.keystroke;
            self.url_edit_key(&ks.key, ks.key_char.as_deref(), &ks.modifiers, cx);
            return;
        }
        if self.tag_edit.is_some() {
            let ks = &e.keystroke;
            self.tag_edit_key(&ks.key, ks.key_char.as_deref(), &ks.modifiers, cx);
            return;
        }
        if self.picker.is_some() {
            let ks = &e.keystroke;
            self.picker_key(&ks.key, ks.key_char.as_deref(), &ks.modifiers, cx);
            return;
        }
        if self.web_picker.is_some() {
            let ks = &e.keystroke;
            self.web_picker_key(&ks.key, ks.key_char.as_deref(), &ks.modifiers, cx);
            return;
        }
        if self.cwd_picker.is_some() {
            let ks = &e.keystroke;
            self.cwd_picker_key(&ks.key, ks.key_char.as_deref(), &ks.modifiers, cx);
            return;
        }
        if self.session_edit.is_some() {
            let ks = &e.keystroke;
            self.session_edit_key(&ks.key, ks.key_char.as_deref(), &ks.modifiers, window, cx);
            return;
        }
        if self.session_menu && e.keystroke.key == "escape" {
            self.session_menu = false;
            cx.notify();
            return;
        }
        if self.commands.is_some() {
            let ks = &e.keystroke;
            self.commands_key(&ks.key, ks.key_char.as_deref(), &ks.modifiers, cx);
            return;
        }
        if self.selector.is_some() {
            let ks = &e.keystroke;
            self.selector_key(&ks.key, ks.key_char.as_deref(), &ks.modifiers, window, cx);
            return;
        }
        // the whole outline out, pinned: the keys are its, as a
        // picker's -- its field's, and its list's
        if self.outline_keys() {
            let ks = &e.keystroke;
            self.outline_key(&ks.key, ks.key_char.as_deref(), &ks.modifiers, cx);
            return;
        }
        let s = self.subject(window, cx);
        // ⌃- and ⌃⇧-: back and forward through where the keys have been,
        // as ⌘[ and ⌘] (another editor's keys for it) -- but not in a
        // terminal, whose shell has ⌃- (it is ^_, undo in a line being
        // typed), so they are heard here and are no binding
        {
            let (ks, m) = (&e.keystroke, e.keystroke.modifiers);
            if m.control && !m.platform && !m.alt && !m.function && matches!(ks.key.as_str(), "-" | "_") && s.term.is_none() {
                let word = if m.shift || ks.key == "_" { "Fwd" } else { "Back" };
                self.run_word(&crate::keys::Run::word(word), window, cx);
                return;
            }
        }
        // the pointer on a PDF: the keys that move through a body move
        // through it, as acme's do a text -- ↑ ↓ a third of what shows,
        // Page Up, Page Down and the space bar two thirds, Home and End
        // its ends.
        if let Some(at) = s.window.map(|w| self.node.shown(w)).filter(|at| self.pdfs.has(*at) && s.view.is_none_or(|v| v.is_body())) {
            let (ks, m) = (&e.keystroke, e.keystroke.modifiers);
            let high = self.pdfs.high(at).unwrap_or(600.);
            let plain = !(m.platform || m.control || m.alt);
            let by = match ks.key.as_str() {
                "up" if plain => Some(-high / 3.),
                "down" if plain => Some(high / 3.),
                "pageup" if plain => Some(-high * 2. / 3.),
                "pagedown" if plain => Some(high * 2. / 3.),
                "space" if plain => Some(if m.shift { -high } else { high } * 2. / 3.),
                _ => None,
            };
            let end = match ks.key.as_str() {
                "home" if plain => Some(0.),
                "end" if plain => Some(1.),
                _ => None,
            };
            if let Some(dy) = by {
                self.pdfs.scroll_by(at, dy);
            } else if let Some(frac) = end {
                self.pdfs.scroll_to_fraction(at, frac);
            }
            if by.is_some() || end.is_some() {
                cx.notify();
                return;
            }
        }
        // the pointer on a page: the key was the page's, which let it go
        // (an arrow at its top or foot) and WebKit passed it up to us --
        // not the last selected text's, a window beside it
        if !e.keystroke.modifiers.platform && s.page {
            return;
        }
        // the terminal with the keys, or the text with the caret: over a
        // read-only body (an agent lens's transcript) its input strip's,
        // wherever in the window the pointer is, but for the keys that
        // move through the body or copy from it. With neither -- the
        // pointer on no window (the ground between them, a gap), on a
        // page's header or its scrollbar -- the key goes nowhere, as
        // acme's rowtype has it, and no caret says otherwise
        let term = s.term.zip(s.window).map(|(t, w)| Target::Term(w, t));
        let Some(target) = term.or(s.text(!Self::body_keeps(&e.keystroke)).map(Target::View)) else { return };
        // (an escape that is a terminal's is its program's, and no second
        // one of a look's)
        if matches!(target, Target::Term(..)) {
            self.look_ended = None;
        }
        // a window held while a drop goes to the host: its keys thrown
        // away, Escape stopping the drop (`drops`)
        if let Some(h) = target.window().and_then(|w| self.held.get(&w)) {
            if e.keystroke.key == "escape" {
                crate::transfers::stop(h.transfer);
                cx.notify();
            }
            return;
        }
        // a key in a window attends to it: its notification goes
        if let Some(w) = target.window() {
            self.attend(w);
        }
        let ks = &e.keystroke;
        let m = ks.modifiers;
        match target {
            Target::Term(w, t) => {
                // the shell's prompt marks (OSC 133): ⌘↑ ⌘↓ from prompt to
                // prompt (the outline's), ⌘⌥C the last command's output
                // (⌘⇧C is `Addr`, here as everywhere, and is not taken)
                if m.platform && !m.shift && (ks.key == "up" || ks.key == "down") {
                    self.outline_jump(FaceRef::body(w), ks.key == "up");
                } else if m.platform && m.alt && !m.shift && ks.key == "c" {
                    self.term_copy_last(t, cx);
                } else if m.platform && ks.key == "v" {
                    if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        self.term_paste(t, text);
                    }
                } else if !m.platform {
                    self.term_key(t, term_key(ks));
                }
            }
            Target::View(v) => {
                // typing makes this the active column (acme's rowtype), but
                // scrolling does not
                if !matches!(ks.key.as_str(), "up" | "down" | "left" | "right" | "pageup" | "pagedown") {
                    self.node.activecol = self.column_of_view(v);
                }
                // escape again, a look just ended in this window (the keys in
                // its text now, or in its tag still: a page's, a terminal's):
                // its argument emptied, and the places it marked gone
                if ks.key == "escape" && !(m.platform || m.control || m.alt || m.shift) {
                    if let Some(w) = self.look_ended.take().filter(|w| v.window() == Some(*w)) {
                        if self.look_clear(w) {
                            self.completion_follow(cx);
                            cx.notify();
                            return;
                        }
                    }
                }
                // escape in a look as you type: done looking, and editing
                // where it found
                if let ViewId::Tag(w) = v {
                    if ks.key == "escape" && self.looking.as_ref().is_some_and(|l| l.window == w) {
                        self.look_done(w);
                        self.completion_follow(cx);
                        cx.notify();
                        return;
                    }
                }
                // escape in a body on what a look found (⌘G's, B3's): done
                // looking, the selection a caret there -- not acme's cut of
                // it, which every other selection still gets
                if let Some(at) = v.face().filter(|_| v.is_body()) {
                    if ks.key == "escape" && !(m.platform || m.control || m.alt || m.shift) && self.look_found(at) {
                        self.look_done(at.window);
                        self.completion_follow(cx);
                        cx.notify();
                        return;
                    }
                }
                self.text_key(v, ks, cx);
                // in a tag: its Look's argument, looked for as it is typed;
                // in a body: any look there is over
                match v {
                    ViewId::Tag(w) => self.live_look(w),
                    v if v.is_body() && self.looking.as_ref().is_some_and(|l| Some(l.window) == v.window()) => self.looking = None,
                    _ => {}
                }
            }
            Target::Web(_) => {} // not reached: a page's scrollbar takes no keys
        }
        self.completion_follow(cx);
        cx.notify();
    }

    /// A key or a menu's item that runs a word of apex's (`keys::Run`;
    /// `keys::KEYS` says which key runs which): the word, in the
    /// subject's window, as B2 on it there would be (`menu_command`).
    /// The text's words are done to a field where a field has the keys
    /// (`menu_edit`); Look is looked for as it is typed (`find_start`);
    /// Stash asks the ring itself; and ⌘↩ in an input strip is the
    /// strip's word, not the window's (`strip_waiting`).
    pub fn run_word(&mut self, run: &crate::keys::Run, window: &mut Window, cx: &mut Context<Self>) {
        // ⌘↩ with the whole outline up: to its chosen row, as ⌘-click
        // on it would go (the key comes as View's action, not as a key
        // the outline's field would hear; ⌥↩ there sends the row)
        if run.strip == Some("Send") && self.outline.whole {
            let mods = gpui::Modifiers { platform: true, ..Default::default() };
            self.outline_key("enter", None, &mods, cx);
            return;
        }
        // ⌘⇧C with the whole outline up, or the pointer scrubbing one
        // (in its lane, on its scrub list): a reference to the row
        // chosen, the section it is (`NAME:@ID`), not to where the caret
        // is; ⌘C in the whole outline is the field's still
        if run.word == "Addr" && self.outline_points() {
            self.outline_addr();
            return;
        }
        if let Some(strip) = run.strip {
            if let Some(ctx) = self.strip_waiting(window, cx) {
                self.execute(ctx, strip, cx);
                cx.notify();
                return;
            }
        }
        match run.word {
            "Undo" => self.menu_edit("undo", window, cx),
            "Redo" => self.menu_edit("redo", window, cx),
            "Cut" => self.menu_edit("cut", window, cx),
            "Snarf" => self.menu_edit("copy", window, cx),
            "Paste" => self.menu_edit("paste", window, cx),
            "Look" => self.find_start(window, cx),
            "Stash" => self.stash_key(window, cx),
            // the client's own, which are of no window
            "Reopen" => self.reopen_last(cx),
            "Seen" => self.mark_all_seen(cx),
            word => self.menu_command(word, window, cx),
        }
    }

    /// The body whose input strip ⌘↩ sends, as where its word is run:
    /// `View`'s key is `Send` there -- the strip's text its tool's
    /// (DESIGN.md "Lenses").
    fn strip_waiting(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<ExecCtx> {
        // where the caret is, which is where the keys go (`subject`): a
        // strip has them with the pointer anywhere on its window, not only
        // on the strip, and ⌘↩ typed there sends what was typed
        // -- when there is something typed to send. With nothing in the
        // strip and the pointer off it, ⌘↩ is View still: it is how a
        // conversation is flipped back to its terminal, and the caret is
        // in the strip the whole time the pointer is on the window
        let s = self.subject(window, cx);
        let typed = |a: &Self, at: FaceRef| a.node.pane(at).and_then(|x| x.input).and_then(|b| a.node.state.buffer(b).ok()).is_some_and(|b| !b.text.to_string().trim().is_empty());
        let at = s.view.filter(|v| v.is_input())?.face()?;
        (s.on_strip().is_some() || typed(self, at)).then(|| at.ctx())
    }

    /// Session ▸ End Session…: the word `End`, asked first. The word
    /// typed, or chosen in the palette, asks nothing; a menu's item is a
    /// press away from its neighbours, and says what goes before it
    /// goes, as Apex ▸ Restart Daemon does.
    pub fn ask_end_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let message = format!("End the session “{}”?", self.session_label());
        let detail = "Its windows close and the commands running in it stop, on its host. Where a file is changed and not saved, End says so first and ends nothing. To leave the session running, close it instead.";
        let answer = window.prompt(gpui::PromptLevel::Warning, &message, Some(detail), &["End Session", "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.ok() == Some(0) {
                let _ = this.update_in(cx, |acme, _, cx| {
                    acme.execute(ExecCtx::Top, "End", cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// The × of a session's row in the sidebar, the session not the one
    /// shown: asked as `ask_end_session` asks, then ended on its host
    /// off the UI thread, as `apex end-session` ends one -- unforced,
    /// so the daemon refuses where a file is changed and not saved,
    /// and that is said here. Ended, its tab goes.
    pub fn ask_end_parked(&mut self, id: TabId, url: SessionUrl, window: &mut Window, cx: &mut Context<Self>) {
        let message = format!("End the session “{}”?", url.session);
        let detail = "Its windows close and the commands running in it stop, on its host. Where a file is changed and not saved, it says so and ends nothing. To leave the session running, put it away instead.";
        let answer = window.prompt(gpui::PromptLevel::Warning, &message, Some(detail), &["End Session", "Cancel"], cx);
        let socket = apex_server::daemon::default_socket();
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.ok() != Some(0) {
                return;
            }
            let u = url.clone();
            let ending = cx.background_executor().spawn(async move {
                if u.is_local() {
                    apex_server::remote::end_session(&socket, u.session_ref(), false).map_err(|e| e.to_string())
                } else {
                    let dest = u.dest().unwrap_or_default();
                    apex_server::providers::run(&dest, &format!("{} end-session {}", apex_server::providers::REMOTE_BIN, u.session_ref()), None).map(|_| ()).map_err(|e| e.to_string())
                }
            });
            let r = ending.await;
            let _ = this.update_in(cx, |acme, _, cx| {
                match r {
                    Ok(()) => {
                        crate::shell::log_line(&format!("ended {url}, from the sidebar"));
                        Pool::let_go(cx, id);
                        acme.session_ended(&url, cx);
                    }
                    Err(e) => acme.notice(&format!("End {}: {e}\n", url.session)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A menu item that is an acme command: `Put`, `Del`, `New` run in
    /// the subject's window (`subject`: the one ringed, which the pointer
    /// is in), as B2 there would. A key that finds
    /// nothing to do beeps (`key_idle`; no window for a word that wants
    /// one) and writes nothing: +Errors is for a word that was typed and
    /// failed, which says why. (Select All is
    /// not one of them: `Edit ,` is a window's body whatever the keys are
    /// in, so ⌘A is `menu_edit`'s, with Cut, Copy and Paste.)
    pub fn menu_command(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        // an overlay has the keyboard: no command runs under it
        if self.selector.is_some() || self.finder.is_some() || self.quick.is_some() || self.commands.is_some() {
            return;
        }
        // what cannot be taken back, or writes a file, is done to the
        // window that is ringed and to no other: ⌘W, ⌘S or ⌘R with the
        // pointer on no window (the ground between the cards, a column's
        // tag, the top row) beeps, and the last selected in is left be
        let s = self.subject(window, cx);
        if subject::wants_mark(text) && !s.marked {
            crate::attention::beep();
            return;
        }
        // a tag's field being typed in: what it says counts first, so a
        // Put writes to the name typed
        self.tag_edit_commit();
        let ctx = match s.window {
            // ⌘W: `Del` in the window itself, which closes it, all of it,
            // whatever face it shows; Del in the tag while a face shows
            // takes the face away and leaves the window
            Some(w) if text == "Del" => ExecCtx::Window(w),
            // any other word, in the body the window shows
            Some(w) => self.node.ctx_of(w),
            // a word that needs no window (the table says which: New,
            // Back, Putall, Exit) is the session's then
            None if apex_core::words::word_of(text).is_some_and(|w| w.on == apex_core::words::On::Anywhere) => ExecCtx::Top,
            None => {
                crate::attention::beep();
                return;
            }
        };
        if self.idle_here(ctx, text) {
            crate::attention::beep();
            return;
        }
        self.execute(ctx, text, cx);
        cx.notify();
    }

    /// Has the key (or the button) that says `word` nothing to do in
    /// `ctx` (`key_idle`)? What it finds there: a tool that has claimed
    /// the word, a page with a history of its own, the session's places
    /// to go back and forward to.
    fn idle_here(&self, ctx: ExecCtx, word: &str) -> bool {
        let l = &self.node.state.layout;
        let found = KeySubject {
            claimed: self.node.claimed(ctx, word),
            // a page nobody owns keeps its own history (`page_nav`)
            own_page: ctx.at().and_then(|at| self.node.pane(at)).is_some_and(|x| x.body == Body::Page(apex_core::Source::Url) && x.owner.is_none()),
            back: l.nav_back.len(),
            fwd: l.nav_forward.len(),
        };
        key_idle(word, found)
    }

    /// The window became active or inactive: the terminal under the
    /// pointer loses the keyboard with the app, and has it back with it.
    /// The pointer is left where it is: put back where it last was here,
    /// it jumped under the hand whenever the window came forward (a new
    /// window, the dock, cmd-tab).
    pub fn window_activated(&mut self, active: bool, window: &mut Window, cx: &mut Context<Self>) {
        // the keys gone elsewhere: control's letting go, which ends the
        // ctrl-tab walk, will not be heard here -- it ends now, not left
        // up to swallow every key when apex is back
        if !active {
            if self.switcher.is_some() {
                self.switcher_commit(window, cx);
            }
            // and a chord waiting in a terminal is none: its modifier's
            // letting go will not be heard here either
            self.trackpad_chord(ChordEvent::Away, cx);
        }
        // back in apex's full screen (a window manager's switch to it, as
        // well as a click): the menu bar hidden again, as macOS does not
        // always do of itself
        if active && window.is_simple_fullscreen() {
            crate::fullscreen::hide_bars_again();
        }
        // full screen only while in front, where that is chosen: a
        // window the user put in apex's full screen is back in its own
        // frame once another app has the front (not another of apex's
        // windows: Settings, a second session) -- and stays there when
        // apex comes back. Going away leaves it; only the user puts it
        // in again.
        // (not left here and now: `full_leave_tick` says why)
        if !active && crate::theme::full_in_front() && window.is_simple_fullscreen() && cx.active_window().is_none() {
            self.full_leave = true;
        }
        // ⌘ or ⌥ let go while another window (or app) had the keys: as
        // they are now, and the pill with them
        self.hint_mods(window.modifiers());
        let at = self.last_mouse;
        self.update_hint(at);
        let under = self.term_under_pointer;
        self.note_active(self.subject.ringed(), active);
        self.term_focus_now(under, active);
        // the carets go with the app: none while it is not in front
        self.settle(window);
    }

    /// The window out of apex's full screen, another app having taken
    /// the front (`full_leave`) -- once that app is in front, and not as
    /// this window is told it has lost the keys. Coming out, gpui gives
    /// the window its style back and then makes it the key window and
    /// brings it forward, as it must where the window is staying; told
    /// to while the other app was still on its way to the front, that
    /// could bring apex's window over the app switched to, which then
    /// never showed. An app that is not in front cannot put a window
    /// before the one that is, so it waits for that. One of apex's own
    /// windows come to the front meanwhile (Settings, a second
    /// session) is no leaving; apex itself back in front is: going away
    /// leaves full screen, however briefly.
    fn full_leave_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.full_leave {
            return;
        }
        if !window.is_simple_fullscreen() || !crate::theme::full_in_front() {
            self.full_leave = false;
            return;
        }
        let back = window.is_window_active();
        if !back && cx.active_window().is_some() {
            self.full_leave = false;
            return;
        }
        if back || crate::fullscreen::another_app_in_front() {
            self.full_leave = false;
            crate::fullscreen::toggle(self, window);
        }
    }

    /// What the Edit menu (and its shortcuts, which arrive as actions
    /// before any key event) does, to the subject's text (`subject`):
    /// the one with the caret. Select All is all of what
    /// the keys are in, whatever that is: a field's line, a page, a
    /// tag's text, a body, an input strip, a terminal's screen.
    pub fn menu_edit(&mut self, what: &str, window: &mut Window, cx: &mut Context<Self>) {
        // ⌘C in the finder with a command's section chosen (and nothing selected
        // in its field): the command and its output (`runs`)
        if what == "copy" {
            let chosen = self.finder.as_ref().filter(|f| f.filter.selection().is_none()).and_then(|f| match f.chosen() {
                Some(crate::finder::Pick::Section(s)) => Some((s.window, s.entry)),
                _ => None,
            });
            if let Some((w, i)) = chosen.filter(|&(w, i)| self.run_state(w, i).is_some()) {
                self.run_act(w, i, crate::runs::RunAct::Copy, cx);
                return;
            }
        }
        // ⌘C with the pointer on a window's path, in its tag: the path
        // to the part it is on, as the 1-2 chord there snarfs it
        if what == "copy" {
            let pos = self.pointer(window);
            if let Some((Target::View(ViewId::Tag(w)), _)) = self.locate(pos) {
                let atom = self.layouts.get(&ViewId::Tag(w)).and_then(|l| l.atom_at(pos)).filter(|a| matches!(a, Atom::Dir(_) | Atom::Name));
                if let Some(atom) = atom {
                    self.snarf_head(w, atom, cx);
                    cx.notify();
                    return;
                }
            }
        }
        // ⌘C with the pointer on a command's dot: the command and its
        // output, as the chord there copies them
        if what == "copy" {
            if let Some(d) = self.run_dot_at(self.pointer(window)) {
                self.run_act(d.window, d.entry, crate::runs::RunAct::Copy, cx);
                return;
            }
        }
        // ⌘C with the pointer on a command in an outline's list: the
        // command and its output (`runs`)
        if what == "copy" && self.outline.filter.selection().is_none() {
            if let (Some(w), Some(i)) = (self.outline.open, self.outline.pointed()) {
                if apex_server::outline::run_of(&self.node, w, i).is_some() {
                    self.run_act(w, i, crate::runs::RunAct::Copy, cx);
                    self.copied_at(crate::shimmer::Where::Row(w, i));
                    crate::shimmer::set_pulsed(false);
                    return;
                }
            }
        }
        // an overlay (the session picker, the finder) or a field (a tag's
        // path or label being renamed, a picker's query, the session's
        // name) has the keyboard: the Edit menu works on its field, not
        // on the text below
        if self.has_field() {
            self.overlay_edit(what, cx);
            return;
        }
        let s = self.subject(window, cx);
        // the pointer over a page: the page's selection is what Copy
        // means, and Paste goes into its field
        if let Some(w) = s.window.filter(|_| s.page) {
            if self.webs.edit(self.node.shown(w), what) {
                return;
            }
            // a PDF: what is selected in it is what Copy takes; there is
            // nothing in it to cut, paste over or undo
            if self.pdfs.has(self.node.shown(w)) {
                match self.pdfs.selection(self.node.shown(w)).filter(|_| what == "copy") {
                    Some(text) => {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                        // said as any copy is: the band crosses it
                        self.copied_at(crate::shimmer::Where::Pdf(self.node.shown(w)));
                        cx.notify();
                    }
                    None => crate::attention::beep(),
                }
                return;
            }
        }
        // what changes a text is done where the caret is (over a
        // read-only body, in its input strip, as the keys go); a copy or
        // a select all, which change nothing, are the body's own there
        // -- and with no caret anywhere (the pointer on the ground, on a
        // page's header) the last selected's. Nothing is cut from,
        // pasted into or undone in a text nothing marks.
        let looks = matches!(what, "copy" | "select-all");
        let term = s.term.zip(s.window).map(|(t, w)| Target::Term(w, t));
        let target = match term.or(s.text(!looks).map(Target::View)).or(s.last.filter(|_| looks).map(Target::View)) {
            Some(t) => t,
            None => {
                crate::attention::beep();
                return;
            }
        };
        // a window held while a drop goes to the host: nothing goes into
        // it or out of it meanwhile but a copy
        if what != "copy" && target.window().is_some_and(|w| self.held.contains_key(&w)) {
            return;
        }
        match target {
            Target::Term(w, t) => match what {
                "paste" => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        self.term_paste(t, text);
                    }
                }
                "copy" | "cut" => self.term_copy(w, cx),
                "select-all" => {
                    if let Some(l) = self.term_layouts.get(&w) {
                        let top = self.term_top(w);
                        self.term_sel = Some((w, (0, top), (l.cols as usize, top + l.rows.len().saturating_sub(1) as u64)));
                    }
                }
                _ => {}
            },
            Target::Web(_) => {} // not reached: a page's scrollbar holds no text
            Target::View(v) => {
                // nothing selected to cut or copy, nothing on the clipboard
                // to paste: the key has nothing to do
                let nothing = match what {
                    "cut" | "copy" => self.node.selection(v).is_ok_and(|(q0, q1)| q0 == q1),
                    "paste" => cx.read_from_clipboard().and_then(|c| c.text()).is_none(),
                    _ => false,
                };
                if nothing {
                    crate::attention::beep();
                    return;
                }
                match what {
                    // (nothing to take back, or to do again: a beep, as
                    // any key with nothing to do)
                    "undo" => {
                        if !self.node.undo(&mut self.log, v).unwrap_or(false) {
                            crate::attention::beep();
                        }
                    }
                    "redo" => {
                        if !self.node.redo(&mut self.log, v).unwrap_or(false) {
                            crate::attention::beep();
                        }
                    }
                    "cut" => self.cut(v, cx),
                    "copy" => self.copy(v, cx),
                    "paste" => self.paste(v, cx),
                    "select-all" => {
                        if let Some(t) = self.text_of(v) {
                            let n = t.len();
                            let _ = self.node.select(&mut self.log, v, 0, n);
                        }
                    }
                    _ => {}
                }
                self.want_visible.insert(v);
            }
        }
        self.sync();
        cx.notify();
    }

    fn text_key(&mut self, v: ViewId, ks: &Keystroke, cx: &mut Context<Self>) {
        // nothing typed takes while another client leads: said again
        self.typed_watching(ks, cx);
        let m = ks.modifiers;
        // a file shown as itself has no text to type in: what is written
        // on it is its own (its annotations), and the keys that are
        // words (⌘Z, ⌘W) are had before this
        if v.is_body() && v.face().is_some_and(|at| self.node.is_bytes(at)) {
            if m.platform && ks.key == "z" {
                let _ = if m.shift { self.node.redo(&mut self.log, v) } else { self.node.undo(&mut self.log, v) };
                cx.notify();
            }
            return;
        }
        // ⌘↑ ⌘↓ in a body with an outline (win's commands, a file's
        // symbols): from entry to entry, before the other ⌘ keys
        if let Some(at) = v.face().filter(|_| v.is_body()) {
            if m.platform && !m.shift && !m.control && (ks.key == "up" || ks.key == "down") && self.outline_jump(at, ks.key == "up") {
                cx.notify();
                return;
            }
        }
        if m.platform {
            match ks.key.as_str() {
                "z" if m.shift => {
                    let _ = self.node.redo(&mut self.log, v);
                }
                "z" => {
                    let _ = self.node.undo(&mut self.log, v);
                }
                "y" => {
                    let _ = self.node.redo(&mut self.log, v);
                }
                "x" => self.cut(v, cx),
                "c" => self.copy(v, cx),
                "v" => self.paste(v, cx),
                "a" => {
                    if let Some(t) = self.text_of(v) {
                        let n = t.len();
                        let _ = self.node.select(&mut self.log, v, 0, n);
                    }
                }
                // the Mac's: to the line's ends (⇧, selecting as far), and
                // what is before the caret on its line erased
                "left" | "right" => {
                    if let (Some(t), Ok((q0, q1))) = (self.text_of(v), self.node.selection(v)) {
                        let to = if ks.key == "left" { t.line_start(t.line_of(q0)) } else { t.line_range(t.line_of(q1)).map(|(_, e)| e).unwrap_or(t.len()) };
                        self.move_caret(v, (q0, q1), to, ks.key == "left", m.shift);
                    }
                }
                "backspace" => {
                    self.snarf(v, Snarfed::Lost, cx);
                    let _ = self.node.erase(&mut self.log, v, Erase::Line);
                }
                _ => {}
            }
            self.want_visible.insert(v);
            return;
        }
        let Some(t) = self.text_of(v) else { return };
        let Ok((q0, q1)) = self.node.selection(v) else { return };
        // acme: newline is ignored in column tags and the top row
        if ks.key == "enter" && matches!(v, ViewId::ColTag(_) | ViewId::Top) {
            return;
        }
        // an input strip (an agent's conversation's prompt): Enter sends
        // what is in it, as a chat's box does, and ⌘↩ still; shift-Enter is
        // a new line in it. `Send` is run in the strip's body
        if let Some(at) = v.face().filter(|_| v.is_input()) {
            if ks.key == "enter" && !m.shift && !m.alt && !m.control && !m.platform {
                self.execute(at.ctx(), "Send", cx);
                return;
            }
        }
        // acme's ^F / Insert: complete the file name before the cursor
        if (m.control && ks.key == "f") || ks.key == "insert" {
            self.complete(v, q0);
            return;
        }
        let fit = self.layouts.get(&v).map(|l| l.lines_that_fit()).unwrap_or(1) as i64;
        // acme's texttype in a tag: Up shrinks it to one line, Down expands it
        if let ViewId::Tag(w) = v {
            match ks.key.as_str() {
                "up" | "down" => {
                    let on = ks.key == "down";
                    if self.node.state.window(w).map(|x| x.tagexpand != on).unwrap_or(false) {
                        let _ = self.node.append(&mut self.log, Shard::Window(w), Op::Window(WindowOp::TagExpand { on }));
                        let _ = self.node.refit_window(&mut self.log, w);
                    }
                    return;
                }
                _ => {}
            }
        }
        // acme: up/down scroll by a third of the window, page up/down by two thirds
        let scroll = match ks.key.as_str() {
            "up" if !m.control => Some(-(fit / 3).max(1)),
            "down" if !m.control => Some((fit / 3).max(1)),
            "pageup" => Some(-(fit * 2 / 3).max(1)),
            "pagedown" => Some((fit * 2 / 3).max(1)),
            _ => None,
        };
        if let Some(n) = scroll {
            self.scroll_by(v, n);
            return;
        }
        // acme's texttype cuts a non-empty selection, with snarf, before
        // any key that is not a movement key. Here each editing key snarfs
        // it (into the session's snarf buffer, not the Mac's clipboard:
        // `Snarfed::Lost`) and then lets the edit delete it, so the
        // replacement stays in the key's typing group: one Undo brings
        // the selection back. (`cut` would start a new group.)
        let mut typed = true;
        if m.control {
            match ks.key.as_str() {
                // acme's textbswidth rules, exactly
                "u" => {
                    self.snarf(v, Snarfed::Lost, cx);
                    let _ = self.node.erase(&mut self.log, v, Erase::Line);
                }
                "w" => {
                    self.snarf(v, Snarfed::Lost, cx);
                    let _ = self.node.erase(&mut self.log, v, Erase::Word);
                }
                "h" => {
                    self.snarf(v, Snarfed::Lost, cx);
                    let _ = self.node.erase(&mut self.log, v, Erase::Char);
                }
                "a" => {
                    let s = t.line_start(t.line_of(q0));
                    let _ = self.node.select(&mut self.log, v, s, s);
                    typed = false;
                }
                "e" => {
                    let e = t.line_range(t.line_of(q1)).map(|(_, e)| e).unwrap_or(t.len());
                    let _ = self.node.select(&mut self.log, v, e, e);
                    typed = false;
                }
                // acme inserts any other control character as itself: win
                // reads ^D and ^C out of the text -- in a body a program
                // keeps. In a file's text a control character typed by a
                // habit of the hand (^K, ^D) is only damage, so there they
                // are what that habit means, as the palettes' fields have
                // them: ^K to the line's end, ^D the rune ahead, ^B back
                k if k.len() == 1 && k.as_bytes()[0].is_ascii_lowercase() && v.is_body() && v.face().is_some_and(|at| self.node.live_of(at)) => {
                    let c = (k.as_bytes()[0] - b'a' + 1) as char;
                    self.type_text(v, &c.to_string(), cx);
                }
                "k" => {
                    let e = t.line_range(t.line_of(q1)).map(|(_, e)| e).unwrap_or(t.len());
                    if e > q0 {
                        let _ = self.node.select(&mut self.log, v, q0, e);
                        self.snarf(v, Snarfed::Lost, cx);
                        let _ = self.node.erase(&mut self.log, v, Erase::Char);
                    }
                }
                "d" => {
                    self.snarf(v, Snarfed::Lost, cx);
                    let _ = self.node.delete_forward(&mut self.log, v);
                }
                "b" => {
                    self.move_caret(v, (q0, q1), q0.saturating_sub(1), true, false);
                    typed = false;
                }
                _ => typed = false,
            }
        } else {
            match ks.key.as_str() {
                // (⌥⌫: the word before the caret, as the Mac has it)
                "backspace" => {
                    self.snarf(v, Snarfed::Lost, cx);
                    let _ = self.node.erase(&mut self.log, v, if m.alt { Erase::Word } else { Erase::Char });
                }
                "delete" => {
                    // fn-backspace is plan9port's Kdel, DEL, which acme types
                    // like any key and win takes for the interrupt: in the
                    // body of a window a process keeps, typed as DEL, so
                    // win interrupts what runs; elsewhere the Mac's forward
                    // delete, since DEL typed into a file is only a hazard
                    if v.is_body() && v.face().is_some_and(|at| self.node.live_of(at)) {
                        self.type_text(v, "\u{7f}", cx);
                    } else {
                        self.snarf(v, Snarfed::Lost, cx);
                        let _ = self.node.delete_forward(&mut self.log, v);
                    }
                }
                "enter" => {
                    // acme -a, unless `Indent off` says otherwise: the new
                    // line starts with the whitespace the one before it
                    // starts with, up to dot
                    let auto = v.window().and_then(|w| self.node.state.window(w).ok()).is_some_and(|w| w.autoindent);
                    let indent: String = match v {
                        v if v.is_body() && auto => {
                            let start = t.line_start(t.line_of(q0.min(t.len())));
                            t.slice(start, q0).chars().take_while(|c| *c == ' ' || *c == '\t').collect()
                        }
                        _ => String::new(),
                    };
                    self.type_text(v, &format!("\n{indent}"), cx);
                }
                "tab" => self.type_text(v, "\t", cx),
                "escape" => {
                    // acme's texttype cuts a non-empty selection (with
                    // snarf) before Kesc, which then finds nothing typed;
                    // otherwise Esc selects what was typed
                    // (a cut asked for, as acme's is: the clipboard has it,
                    // which is where a paste would look for it)
                    if q0 < q1 {
                        self.typed_start.remove(&v);
                        self.cut(v, cx);
                    } else if let Some(s) = self.typed_start.remove(&v) {
                        let _ = self.node.select(&mut self.log, v, s.min(q1), q1);
                    }
                    typed = false;
                }
                // ← →: a rune; with ⌥ a word; with ⇧ selecting as far, from
                // where the selection was begun (`move_caret`). Plain, a
                // selection closes to the end the arrow points at
                "left" | "right" => {
                    let left = ks.key == "left";
                    if !m.shift && !m.alt && q0 < q1 {
                        let p = if left { q0 } else { q1 };
                        let _ = self.node.select(&mut self.log, v, p, p);
                        self.shift_anchor = None;
                    } else {
                        let head = self.caret_head(v, (q0, q1), left, m.shift);
                        let to = match (m.alt, left) {
                            (true, true) => word_back(&t, head),
                            (true, false) => word_ahead(&t, head),
                            (false, true) => head.saturating_sub(1),
                            (false, false) => (head + 1).min(t.len()),
                        };
                        self.move_caret(v, (q0, q1), to, left, m.shift);
                    }
                    typed = false;
                }
                "home" => {
                    // acme's Khome: the last insertion point scrolled off
                    // above (a win's output ran past the prompt typed at)
                    // comes back with its line at the top; else the top of
                    // the text. The selection stays where it is.
                    let iq1 = self.iq1.get(&v).copied().unwrap_or(0).min(t.len());
                    let org = self.node.state.buffer(self.node.view_buffer(v).unwrap_or(BufferId(0))).ok().and_then(|b| b.views.get(&v).map(|x| x.origin)).unwrap_or(0);
                    if org > iq1 {
                        self.set_origin(v, t.line_start(t.line_of(iq1.saturating_sub(1))));
                    } else {
                        self.set_origin(v, 0);
                    }
                    return;
                }
                "end" => {
                    // acme's Kend: the last insertion point scrolled off
                    // below comes back with its line at the top; else the
                    // end of the text is shown. The selection stays.
                    let iq1 = self.iq1.get(&v).copied().unwrap_or(0).min(t.len());
                    let shown_end = self.layouts.get(&v).and_then(|l| l.lines.last()).map(|l| l.end + l.has_newline as usize);
                    if shown_end.is_some_and(|e| iq1 > e) {
                        self.set_origin(v, t.line_start(t.line_of(iq1.saturating_sub(1))));
                    } else {
                        let quarters = if self.body_of(v).is_some_and(|at| self.node.live_of(at)) { 3 } else { 1 };
                        self.show_at.insert(v, (t.len(), quarters));
                    }
                    return;
                }
                _ => match &ks.key_char {
                    Some(s) if !s.is_empty() => self.type_text(v, s, cx),
                    _ => typed = false,
                },
            }
        }
        // typing and erasing leave the insertion point (acme's texttype
        // sets iq1 after each); moving about does not
        if typed || ks.key == "backspace" {
            if let Ok((q0, _)) = self.node.selection(v) {
                self.iq1.insert(v, q0);
            }
        }
        self.want_visible.insert(v);
    }

    /// The end of the selection an arrow moves: with ⇧, the end away from
    /// where the selection was begun (kept in `shift_anchor` while it is
    /// still one of the selection's ends; else the end the arrow points
    /// away from is where it begins); without, the end it points at.
    fn caret_head(&self, v: ViewId, (q0, q1): (usize, usize), left: bool, extend: bool) -> usize {
        if !extend {
            return if left { q0 } else { q1 };
        }
        match self.shift_anchor {
            Some((av, a)) if av == v && a == q0 && q0 != q1 => q1,
            Some((av, a)) if av == v && a == q1 && q0 != q1 => q0,
            _ if left => q0,
            _ => q1,
        }
    }

    /// The caret taken to `to`: alone, or (⇧) the selection stretched
    /// to it from where it was begun.
    fn move_caret(&mut self, v: ViewId, (q0, q1): (usize, usize), to: usize, left: bool, extend: bool) {
        if !extend {
            self.shift_anchor = None;
            let _ = self.node.select(&mut self.log, v, to, to);
            return;
        }
        let head = self.caret_head(v, (q0, q1), left, true);
        let anchor = if head == q0 { q1 } else { q0 };
        self.shift_anchor = Some((v, anchor));
        let _ = self.node.select(&mut self.log, v, anchor.min(to), anchor.max(to));
    }

    /// Type `s` over the selection, which is snarfed first (see text_key)
    /// -- and the clipboard left alone: what is typed over is not copied.
    fn type_text(&mut self, v: ViewId, s: &str, cx: &mut Context<Self>) {
        self.snarf(v, Snarfed::Lost, cx);
        if let Ok((q0, _)) = self.node.selection(v) {
            let e = self.typed_start.entry(v).or_insert(q0);
            if *e > q0 {
                *e = q0;
            }
        }
        let _ = self.node.insert(&mut self.log, v, s);
    }

    // ---- editing with the system clipboard as snarf --------------------------

    /// The selection into the session's snarf buffer, and `why` says
    /// whether the Mac's clipboard has it too: asked for -- Cut, Copy
    /// (acme's Snarf), a chord -- it has; lost to a key that types over
    /// it or erases it, as acme's texttype snarfs it, it has not, and
    /// what the user copied is still there (⌘F's old word typed over,
    /// most of all).
    fn snarf(&mut self, v: ViewId, why: Snarfed, cx: &mut Context<Self>) {
        if let Ok(text) = self.node.selected_text(v) {
            let _ = self.node.snarf(&mut self.log, v);
            if let Some(text) = why.clipboard(text) {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
        }
    }

    /// Copy, asked for: the selection snarfed, and said over it.
    fn copy(&mut self, v: ViewId, cx: &mut Context<Self>) {
        self.snarf(v, Snarfed::Asked, cx);
        self.copied_sel(v);
    }

    /// A chord's cut. Where nothing can be cut (a text that is only
    /// read: a lens, a document, a diff) it is a copy, and says so; a
    /// cut that took its text is the first half of 1-2-3 (`chord_paste`).
    pub(crate) fn chord_cut(&mut self, v: ViewId, cx: &mut Context<Self>) {
        let sel = self.node.selection(v).ok().filter(|(q0, q1)| q0 < q1);
        self.cut(v, cx);
        self.mouse.cut_chord = sel.is_some() && self.node.selection(v).ok() != sel;
        if sel.is_some() && !self.mouse.cut_chord {
            self.copied_sel(v);
        }
    }

    /// A chord's B2 where the text is to be kept though it could be
    /// cut: what is selected in `v` copied, and said so.
    pub(crate) fn chord_copy(&mut self, v: ViewId, cx: &mut Context<Self>) {
        let sel = self.node.selection(v).ok().filter(|(q0, q1)| q0 < q1);
        self.snarf(v, Snarfed::Asked, cx);
        self.mouse.cut_chord = false;
        if sel.is_some() {
            self.copied_sel(v);
        }
    }

    /// A chord's paste. After its cut it is acme's copy, 1-2-3: what was
    /// cut is back, selected. Nothing more is said of it: the text was
    /// seen to go and come back, which says it was taken.
    /// Is shift held, as the pointer's last event or the keys' had it.
    pub(crate) fn shift_held(&self) -> bool {
        self.mouse.mods.shift
    }

    /// Did the chord's B2 cut (and not copy): its B3 puts that back.
    pub(crate) fn cut_by_chord(&self) -> bool {
        self.mouse.cut_chord
    }

    pub(crate) fn chord_paste(&mut self, v: ViewId, cx: &mut Context<Self>) {
        self.paste(v, cx);
        self.mouse.cut_chord = false;
    }

    fn cut(&mut self, v: ViewId, cx: &mut Context<Self>) {
        self.snarf(v, Snarfed::Asked, cx);
        let _ = self.node.cut(&mut self.log, v);
        self.want_visible.insert(v);
    }

    fn paste(&mut self, v: ViewId, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else { return };
        let _ = self.node.append(&mut self.log, Shard::Layout, Op::Layout(LayoutOp::Snarf { text: text.clone() }));
        let _ = self.node.replace_selection(&mut self.log, v, &text);
        self.want_visible.insert(v);
    }

    // ---- execute (B2) and look (B3) ---------------------------------------------

    /// A line for the first column's errors: where the app tells the
    /// user things, since acme has no dialogs.
    pub fn notice(&mut self, msg: &str) {
        let _ = self.node.errors(&mut self.log, None, msg);
        self.after();
    }

    fn report(&mut self, ctx: ExecCtx, msg: &str) {
        let dir = ctx.at().and_then(|at| self.node.error_dir_of(Some(at)));
        let _ = self.node.errors(&mut self.log, dir.as_deref(), &format!("{msg}\n"));
    }

    pub fn execute(&mut self, ctx: ExecCtx, text: &str, cx: &mut Context<Self>) {
        self.execute_from(ctx, text, None, cx)
    }

    /// `execute`, B2 having taken `text` from `from` in a window's text.
    /// A word a page says it answers is the page's; a word the client
    /// has a hand in is done here first (`client_word`), and that may be
    /// all of it; the rest is the session's (`Node::exec_from`).
    pub fn execute_from(&mut self, ctx: ExecCtx, text: &str, from: Option<Span>, cx: &mut Context<Self>) {
        // Put, of a window still called `untitled`: what it is to be
        // called is asked first, in its tag, the word chosen to type
        // over -- Enter there puts it (`tag_edit_key`), under that name
        // or under `untitled` itself; Escape, and nothing is written
        if text.trim() == "Put" {
            if let Some(w) = ctx.at().map(|at| at.window) {
                let at = self.node.named_by(w);
                if self.node.unnamed_of(at) && self.node.label_of(at).as_deref() == Some(apex_core::UNTITLED) {
                    self.tag_edit_start(w, crate::tagedit::Part::Label, cx);
                    if let Some(e) = self.tag_edit.as_mut().filter(|e| e.window == w) {
                        e.then_put = true;
                    }
                    return;
                }
            }
        }
        // Put in a PDF's `%notes`: what is written there written into
        // the PDF, and it put (`notes_put`); in the PDF's own body, Put
        // is any file's
        if text.trim() == "Put" {
            if let Some(w) = ctx.at().filter(|at| self.is_notes(*at)).map(|at| at.window) {
                if let Err(e) = self.notes_put(w) {
                    self.notice(&format!("Put: {e}\n"));
                }
                cx.notify();
                return;
            }
        }
        // a PDF's own: Put after the changes made here on their way, and
        // merged over a change on disk (`pdf_put_any`); its marks made
        // here at once, not asked of the session and answered back
        if let Some(w) = ctx.at().filter(|at| at.face.is_none() && self.is_pdf(at.window)).map(|at| at.window) {
            match text.trim() {
                "Put" => self.pdf_put(w, None, ""),
                "Highlight" => self.pdf_mark(None, w, false),
                "Note" => self.pdf_mark(None, w, true),
                "Notes" => self.pdf_notes(None, w),
                _ => return self.execute_named(ctx, text, from, cx),
            }
            cx.notify();
            return;
        }
        self.execute_named(ctx, text, from, cx)
    }

    /// Whether window `w` is a PDF, its bytes drawn as one.
    pub fn is_pdf(&self, w: WindowId) -> bool {
        let own = FaceRef::from(w);
        self.node.is_bytes(own) && matches!(self.medias.borrow().read(&self.node.path_of(own)).map(|r| &r.content), Some(crate::media::Content::Pdf))
    }

    /// Whether body `at` is a PDF's `%notes`.
    fn is_notes(&self, at: FaceRef) -> bool {
        at.face.is_some() && self.notes_face(at.window) == Some(at) && self.is_pdf(at.window)
    }

    /// PDF `w`'s lens `notes`, if it has it on.
    fn notes_face(&self, w: WindowId) -> Option<FaceRef> {
        self.node.state.window(w).ok()?.faces.iter().find(|f| f.name == "notes").map(|f| FaceRef::of(w, f.id))
    }

    /// PDF `w` as its buffer holds it, read here: its buffer and the
    /// buffer's version, the PDF's bytes, and their version. An error
    /// while the version held has not come yet.
    fn pdf_now(&self, w: WindowId) -> Result<(BufferId, Version, std::sync::Arc<Vec<u8>>, apex_blob::Hash), String> {
        let own = FaceRef::from(w);
        let path = self.node.path_of(own);
        let b = self.node.pane(own).and_then(|p| p.body_buffer()).ok_or_else(|| format!("no window {w}"))?;
        let buf = self.node.state.buffer(b).map_err(|e| e.to_string())?;
        let id = buf.bytes.as_ref().and_then(|x| apex_blob::Hash::parse(&x.id)).ok_or_else(|| format!("{path}: not a file's bytes"))?;
        let medias = self.medias.borrow();
        let r = medias.read(&path).filter(|r| r.id == Some(id)).ok_or_else(|| format!("{path}: not read yet"))?;
        Ok((b, buf.version, r.bytes.clone(), id))
    }

    /// What PDF `w` is shown as, and put as: the bytes its buffer holds
    /// with the changes made on them (`Buffer::made`) made (`pdf::with_made`),
    /// here -- kept, and made again only when either is another. And a
    /// name for that, of the version and the changes.
    fn pdf_shown(&mut self, w: WindowId) -> Result<(Arc<Vec<u8>>, String), String> {
        let b = self.node.pane(FaceRef::from(w)).and_then(|p| p.body_buffer()).ok_or_else(|| format!("no window {w}"))?;
        let buf = self.node.state.buffer(b).map_err(|e| e.to_string())?;
        let held = buf.bytes.as_ref().map(|x| x.id.clone()).ok_or("not a file's bytes")?;
        if let Some(s) = self.pdf_shows.get(&w).filter(|s| s.id == held && s.made == buf.made) {
            return Ok((s.bytes.clone(), s.key()));
        }
        let made = buf.made.clone();
        let (_, _, bytes, _) = self.pdf_now(w)?;
        let out = if made.is_empty() { bytes } else { Arc::new(crate::pdf::with_made(&bytes, &made).ok_or("this PDF cannot be written to (it is encrypted, or its table is broken)")?) };
        let s = PdfShown { id: held, made, bytes: out.clone() };
        let key = s.key();
        self.pdf_shows.insert(w, s);
        Ok((out, key))
    }

    /// Whether PDF `w`'s bytes are here to be shown as changed: read,
    /// or made already.
    fn pdf_ready(&self, w: WindowId) -> bool {
        self.pdf_preview_of(w).is_some() || self.pdf_now(w).is_ok()
    }

    /// `change` made on PDF `w`: an entry of its buffer's log, there at
    /// once as an edit of a text is -- shown, undone, every client's --
    /// and no bytes until it is put (`pdf_put`). Not made if it
    /// cannot make it.
    fn pdf_make(&mut self, w: WindowId, change: apex_core::buffer::Made) -> Result<(), String> {
        let (on, _) = self.pdf_shown(w)?;
        let out = crate::pdf::with_made(&on, std::slice::from_ref(&change)).ok_or("this PDF cannot be written to (it is encrypted, or its table is broken)")?;
        let b = self.node.pane(FaceRef::from(w)).and_then(|p| p.body_buffer()).ok_or_else(|| format!("no window {w}"))?;
        self.node.make(&mut self.log, b, change).map_err(|e| e.to_string())?;
        let buf = self.node.state.buffer(b).map_err(|e| e.to_string())?;
        if let Some(id) = buf.bytes.as_ref().map(|x| x.id.clone()) {
            self.pdf_shows.insert(w, PdfShown { id, made: buf.made.clone(), bytes: Arc::new(out) });
        }
        Ok(())
    }

    /// Put PDF `w` (`arg`: what was said after Put): what only a client
    /// can do of it first, then the session's Put. Over a change on
    /// disk, the marks here merged with the file's (`pdf::merge`), so
    /// neither side's are lost; the changes made on the bytes made into
    /// a version (`Node::bake`), sent to the host as what changed.
    /// `ask`: the session's asking, when it did (Put of bytes it cannot
    /// make), answered when it is done.
    fn pdf_put(&mut self, w: WindowId, ask: Option<u64>, arg: &str) {
        let p = self.pdf_puts.entry(w).or_default();
        p.arg = arg.to_string();
        // (asked again while it was at it: the one Put answers both)
        let was = if ask.is_some() { std::mem::replace(&mut p.ask, ask) } else { None };
        if let Some(was) = was {
            self.send(ClientMsg::Applied { id: was, result: Ok(None) });
        }
        self.pdf_pump(w);
    }

    /// PDF `w`'s Put is over: said, to whoever asked.
    fn pdf_put_done(&mut self, w: WindowId, result: Result<(), String>) {
        let Some(p) = self.pdf_puts.remove(&w) else { return };
        match (p.ask, result) {
            (Some(id), r) => self.send(ClientMsg::Applied { id, result: r.map(|_| None) }),
            (None, Err(why)) => self.notice(&format!("{}: Put: {why}\n", self.node.path_of(FaceRef::from(w)))),
            (None, Ok(())) => {}
        }
    }

    /// The next step of PDF `w`'s Put, if none is on its way: the merge
    /// with the disk's version (read first, and the one both came
    /// from), the bytes made and sent, the Put.
    fn pdf_pump(&mut self, w: WindowId) {
        loop {
            let Some(p) = self.pdf_puts.get(&w) else { return };
            if p.busy {
                return;
            }
            let Some(b) = self.node.pane(FaceRef::from(w)).and_then(|p| p.body_buffer()) else { return self.pdf_put_done(w, Err("no such window".into())) };
            let Ok(buf) = self.node.state.buffer(b) else { return self.pdf_put_done(w, Err("no such buffer".into())) };
            let Some(held) = buf.bytes.as_ref().and_then(|x| apex_blob::Hash::parse(&x.id)) else { return self.pdf_put_done(w, Err("not a file's bytes".into())) };
            let version = buf.version;
            // over a change on disk (not a file gone: Put asks of that)
            let disk = buf.disk_hash.as_deref().and_then(apex_blob::Hash::parse).filter(|_| buf.stale());
            if let Some(d) = disk {
                if p.read.as_ref().is_none_or(|(at, _, _)| *at != d) {
                    let base = buf.clean_hash.as_deref().and_then(apex_blob::Hash::parse);
                    let (plane, events, wake) = (self.io_plane(), self.pdf_events.clone(), self.wake.clone());
                    self.pdf_puts.get_mut(&w).expect("here").busy = true;
                    std::thread::spawn(move || {
                        let host = crate::hostfiles::host(plane);
                        let store = crate::hostfiles::store();
                        let result = apex_server::blobs::fetch_id(&*host, &store, d, Some(held), &mut |_, _| {}).map(|t| {
                            let base = base.and_then(|b| apex_server::blobs::fetch_id(&*host, &store, b, Some(held), &mut |_, _| {}).ok());
                            (d, Arc::new(t), base.map(Arc::new))
                        });
                        events.lock().unwrap().push(PdfEvent::Read { window: w, result });
                        if let Some(wake) = wake {
                            wake();
                        }
                    });
                    return;
                }
                // (the bytes held not read yet: when they are, `pdf_tick`)
                if !self.pdf_ready(w) {
                    return;
                }
                let ours = match self.pdf_shown(w) {
                    Ok((ours, _)) => ours,
                    Err(why) => return self.pdf_put_done(w, Err(why)),
                };
                let (_, theirs, base) = self.pdf_puts.get_mut(&w).expect("here").read.take().expect("read");
                let merged = (|| {
                    let ours = crate::pdf::marks(&ours).ok_or("the PDF could not be read")?;
                    let base = base.as_ref().and_then(|b| crate::pdf::marks(b)).unwrap_or_default();
                    let now = crate::pdf::marks(&theirs).ok_or("the PDF on disk could not be read")?;
                    let merged = crate::pdf::merge(&base, &ours, &now);
                    Ok::<_, String>((merged != now).then_some(merged))
                })();
                // the disk's version, clean (as Get has it), and over
                // it what the merge makes of its marks, a change here
                let done = merged.and_then(|merged| {
                    let bytes = apex_core::buffer::Bytes { id: d.hex(), len: theirs.len() as u64 };
                    apex_server::proposal::apply(&mut self.node, &mut self.log, Proposal::Reread { buffer: b, version: None, read: apex_server::proposal::Read::Bytes(bytes) }).map_err(|e| e.to_string())?;
                    self.pdf_shows.insert(w, PdfShown { id: d.hex(), made: Vec::new(), bytes: theirs });
                    match merged {
                        Some(m) => self.pdf_make(w, apex_core::buffer::Made::Set(m)),
                        None => Ok(()),
                    }
                });
                if let Err(why) = done {
                    return self.pdf_put_done(w, Err(why));
                }
                continue;
            }
            // changes made on the bytes: made into a version the host has
            if !buf.made.is_empty() {
                if !self.pdf_ready(w) {
                    return;
                }
                let out = match self.pdf_shown(w) {
                    Ok((out, _)) => out,
                    Err(why) => return self.pdf_put_done(w, Err(why)),
                };
                let (plane, events, wake) = (self.io_plane(), self.pdf_events.clone(), self.wake.clone());
                self.pdf_puts.get_mut(&w).expect("here").busy = true;
                std::thread::spawn(move || {
                    let result = crate::hostfiles::push(plane, Some(held), &out).map(|id| apex_core::buffer::Bytes { id: id.hex(), len: out.len() as u64 });
                    events.lock().unwrap().push(PdfEvent::Pushed { window: w, buffer: b, version, result, bytes: out });
                    if let Some(wake) = wake {
                        wake();
                    }
                });
                return;
            }
            let arg = self.pdf_puts.get(&w).map(|p| p.arg.clone()).unwrap_or_default();
            let put = format!("Put {arg}");
            let r = self.node.exec_from(&mut self.log, ExecCtx::Window(w), put.trim(), None).map(|_| ()).map_err(|e| e.to_string());
            return self.pdf_put_done(w, r);
        }
    }

    /// The PDFs changed here, each frame: what their Puts' threads said
    /// (`pdf_landed`), and each one's bytes read and shown as changed,
    /// drawn or not -- a Put waits for neither a window to be seen.
    fn pdf_tick(&mut self) {
        self.pdf_landed();
        let gone: Vec<WindowId> = self.pdf_puts.keys().chain(self.pdf_shows.keys()).copied().filter(|w| self.node.state.window(*w).is_err()).collect();
        for w in gone {
            self.pdf_shows.remove(&w);
            self.pdf_put_done(w, Err("its window is gone".into()));
        }
        let made = |w: &WindowId| {
            let b = self.node.pane(FaceRef::from(*w)).and_then(|p| p.body_buffer()).and_then(|b| self.node.state.buffer(b).ok());
            b.is_some_and(|b| b.bytes.is_some() && !b.made.is_empty())
        };
        let ws: Vec<WindowId> = self.node.state.windows.keys().copied().filter(|w| self.pdf_puts.contains_key(w) || made(w)).collect();
        for w in ws {
            if !self.pdf_ready(w) {
                // the version held read, drawn or not (`media_drawn`
                // keeps the read while it is)
                let own = FaceRef::from(w);
                if let Some(want) = self.node.bytes_of(own).map(|b| b.id.clone()) {
                    let path = self.node.path_of(own);
                    let plane = self.io_plane();
                    let _ = self.medias.borrow_mut().shown(&path, &want, || plane, self.wake.clone());
                    self.media_drawn.borrow_mut().insert(path);
                }
            } else {
                let _ = self.pdf_shown(w);
            }
            self.pdf_pump(w);
        }
        // what was kept of one with nothing made on it, once it is read
        // as any file's bytes are (or is no longer what the buffer holds)
        let keep = |w: &WindowId, s: &PdfShown| {
            let own = FaceRef::from(*w);
            let Some(b) = self.node.pane(own).and_then(|p| p.body_buffer()).and_then(|b| self.node.state.buffer(b).ok()) else { return false };
            let held = b.bytes.as_ref().map(|x| x.id.as_str());
            if held != Some(s.id.as_str()) || b.made != s.made {
                return !b.made.is_empty() || self.pdf_puts.contains_key(w);
            }
            !s.made.is_empty() || self.medias.borrow().read(&self.node.path_of(own)).and_then(|r| r.id).map(|id| id.hex()) != Some(s.id.clone())
        };
        let drop: Vec<WindowId> = self.pdf_shows.iter().filter(|(w, s)| !keep(w, s)).map(|(w, _)| *w).collect();
        for w in drop {
            self.pdf_shows.remove(&w);
        }
    }

    /// What PDF `w` is drawn as instead of the bytes read for it: what
    /// its buffer holds with the changes made on them, when that is
    /// made (`pdf_shown`).
    pub fn pdf_preview_of(&self, w: WindowId) -> Option<Arc<Vec<u8>>> {
        let s = self.pdf_shows.get(&w)?;
        let b = self.node.pane(FaceRef::from(w)).and_then(|p| p.body_buffer()).and_then(|b| self.node.state.buffer(b).ok())?;
        (b.bytes.as_ref().map(|x| x.id.as_str()) == Some(s.id.as_str()) && b.made == s.made).then(|| s.bytes.clone())
    }

    /// What the PDFs' Puts' threads have said: a merge's versions read;
    /// the bytes made at the host, the buffer's version (`Node::bake`)
    /// if the buffer is as it was when they were made -- else made
    /// again of what it holds now, a few times.
    fn pdf_landed(&mut self) {
        let landed = std::mem::take(&mut *self.pdf_events.lock().unwrap());
        for e in landed {
            match e {
                PdfEvent::Read { window, result } => {
                    let Some(p) = self.pdf_puts.get_mut(&window) else { continue };
                    p.busy = false;
                    match result {
                        Ok(r) => p.read = Some(r),
                        Err(why) => self.pdf_put_done(window, Err(format!("the file on disk could not be read to merge with: {why}"))),
                    }
                }
                PdfEvent::Pushed { window, buffer, version, result, bytes } => {
                    let Some(p) = self.pdf_puts.get_mut(&window) else { continue };
                    p.busy = false;
                    let new = match result {
                        Ok(b) => b,
                        Err(why) => {
                            self.pdf_put_done(window, Err(why));
                            continue;
                        }
                    };
                    // the buffer moved meanwhile: made again of what it holds
                    if self.node.state.buffer(buffer).map(|b| b.version) != Ok(version) {
                        p.tries += 1;
                        if p.tries >= 3 {
                            self.pdf_put_done(window, Err("changed again and again while it was sent; Put again".into()));
                        }
                        continue;
                    }
                    let id = new.id.clone();
                    if let Err(why) = self.node.bake(&mut self.log, buffer, new) {
                        self.pdf_put_done(window, Err(why.to_string()));
                        continue;
                    }
                    // (its notes are of what it shows, which is as it was)
                    let was = self.pdf_shows.get(&window).map(|s| s.key());
                    let s = PdfShown { id, made: Vec::new(), bytes };
                    if let Some(n) = self.notes_made.get_mut(&window).filter(|n| Some(&n.0) == was.as_ref()) {
                        n.0 = s.key();
                    }
                    self.pdf_shows.insert(window, s);
                }
            }
        }
    }

    /// `Note` made on PDF `w` as `mark`: its notes written anew, and a
    /// line to write it on under its mark, the caret there.
    fn pdf_noted(&mut self, w: WindowId, mark: &crate::pdf::Mark) -> Result<(), String> {
        let (bytes, key) = self.pdf_shown(w)?;
        let text = crate::pdf::marks(&bytes).map(|m| crate::pdf::write(&m)).unwrap_or_default();
        self.notes_written(w, &key, &text)?;
        let head = crate::pdf::write(std::slice::from_ref(mark));
        let head = head.lines().next().unwrap_or_default();
        let Some(at) = self.notes_face(w) else { return Ok(()) };
        let Some(b) = self.node.pane(at).and_then(|p| p.body_buffer()) else { return Ok(()) };
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        let Some(i) = lines.iter().rposition(|l| l.trim_end() == head) else { return Ok(()) };
        let end = lines[..=i].iter().map(|l| l.chars().count()).sum::<usize>();
        let end = if lines[i].ends_with('\n') { end - 1 } else { end };
        if self.node.insert_text(&mut self.log, b, end, "\n\t").is_ok() {
            let q = end + 2;
            let _ = self.node.select(&mut self.log, at.view(), q, q);
            self.node.seltext = Some(at.view());
            self.want_visible.insert(at.view());
            // (the line to write on is not the notes typed in)
            if let Some(text) = self.node.state.buffer(b).ok().map(|b| b.text.to_string()) {
                self.notes_made.insert(w, (key, text));
            }
        }
        Ok(())
    }

    /// PDF `w`'s `%notes` written as `text`, of its version `id`: put on
    /// when it is not, written over when it is as it was last written
    /// (one typed in is left as it is).
    fn notes_written(&mut self, w: WindowId, id: &str, text: &str) -> Result<(), String> {
        match self.notes_face(w) {
            None => {
                let by = self.node.attachment;
                let name = self.node.path_of(FaceRef::from(w));
                // (named as the PDF is, scratch: what is relative in it is
                // so beside the PDF, and Del asks nothing of it)
                apex_server::proposal::apply(&mut self.node, &mut self.log, Proposal::Face { window: w, by, body: apex_server::proposal::FaceBody::Scratch { name, text: text.to_string() }, name: "notes".into() }).map_err(|e| e.to_string())?;
            }
            Some(at) => {
                let b = self.node.pane(at).and_then(|p| p.body_buffer()).ok_or("no notes")?;
                let now = self.node.state.buffer(b).map(|b| b.text.to_string()).map_err(|e| e.to_string())?;
                let typed = self.notes_made.get(&w).is_some_and(|(_, made)| *made != now);
                if typed {
                    if let Some(m) = self.notes_made.get_mut(&w) {
                        m.0 = id.to_string();
                    }
                    return Ok(());
                }
                if now != text {
                    self.node.set_content(&mut self.log, b, text).map_err(|e| e.to_string())?;
                }
            }
        }
        self.notes_made.insert(w, (id.to_string(), text.to_string()));
        Ok(())
    }

    /// The PDFs' `%notes` following their PDFs: a PDF shown as another
    /// than its notes were written from (Undo, Get, a change on disk, a
    /// Highlight) has them written anew, once its bytes have come.
    fn notes_follow(&mut self) {
        let ws: Vec<(WindowId, String)> = self.notes_made.iter().map(|(w, (id, _))| (*w, id.clone())).collect();
        for (w, made) in ws {
            if self.notes_face(w).is_none() {
                self.notes_made.remove(&w);
                continue;
            }
            let Ok((bytes, key)) = self.pdf_shown(w) else { continue };
            if key == made {
                continue;
            }
            let text = crate::pdf::marks(&bytes).map(|m| crate::pdf::write(&m)).unwrap_or_default();
            let _ = self.notes_written(w, &key, &text);
        }
    }

    /// Put in PDF `w`'s `%notes`: the marks written there are the PDF's
    /// and no others, a change made on it (`pdf_make`), and then it is
    /// put (`pdf_put`) -- over a change on disk, merged with it.
    fn notes_put(&mut self, w: WindowId) -> Result<(), String> {
        let (shown, _) = self.pdf_shown(w)?;
        let at = self.notes_face(w).ok_or("no notes")?;
        let text = self.node.pane(at).and_then(|p| p.body_buffer()).and_then(|b| self.node.state.buffer(b).ok()).map(|b| b.text.to_string()).unwrap_or_default();
        let marks = crate::pdf::parse(&text);
        // (as they are already: nothing to make)
        if crate::pdf::marks(&shown).as_ref() != Some(&marks) {
            self.pdf_make(w, apex_core::buffer::Made::Set(marks))?;
        }
        // the notes as they were put are those of the PDF now
        if let Ok((_, key)) = self.pdf_shown(w) {
            self.notes_made.insert(w, (key, text));
        }
        self.pdf_put(w, None, "");
        Ok(())
    }

    /// `Highlight` and `Note` in PDF `w`: a mark on what is selected in
    /// it (its page and words), a change made on the PDF
    /// (`pdf_make`); `Note` on nothing selected, on the page shown, and
    /// written in `%notes`, put on, the caret on a line under the mark.
    /// `id`: the session's ask, when it asked (a rule's verb), answered.
    fn pdf_mark(&mut self, id: Option<u64>, w: WindowId, note: bool) {
        let own = FaceRef::from(w);
        let mark = match (self.pdfs.selected(own), note) {
            (Some((page, quote)), _) => Some(crate::pdf::Mark { page, quote, note: String::new() }),
            (None, true) => self.pdfs.page(own).map(|page| crate::pdf::Mark { page, ..Default::default() }),
            (None, false) => None,
        };
        let result = (|| {
            let mark = mark.ok_or("Highlight: nothing selected in the PDF")?;
            // (a note with no words is the page's: one there is a mark too)
            let shown = if mark.quote.is_empty() { crate::pdf::Mark { note: " ".into(), ..mark.clone() } } else { mark.clone() };
            self.pdf_make(w, apex_core::buffer::Made::Add(shown))?;
            if note {
                self.pdf_noted(w, &mark).map_err(|why| format!("Note: {why}"))?;
            }
            Ok::<_, String>(())
        })();
        match id {
            Some(id) => self.send(ClientMsg::Applied { id, result: result.map(|_| None) }),
            None => {
                if let Err(why) = result {
                    self.notice(&format!("{why}\n"));
                }
            }
        }
    }

    /// `Notes` on a PDF: its lens `notes`, what is written on it, its
    /// marks a line each (`pdf::write`), to write in and Put.
    fn pdf_notes(&mut self, id: Option<u64>, w: WindowId) {
        let result = self.pdf_shown(w).and_then(|(bytes, key)| {
            let text = crate::pdf::marks(&bytes).map(|m| crate::pdf::write(&m)).unwrap_or_default();
            // (on already: as it is)
            if self.notes_face(w).is_some() {
                return Ok(());
            }
            self.notes_written(w, &key, &text)
        });
        self.sync();
        match id {
            Some(id) => self.send(ClientMsg::Applied { id, result: result.map(|_| Some(w)) }),
            None => {
                if let Err(why) = result {
                    self.notice(&format!("Notes: {why}\n"));
                }
            }
        }
    }

    /// Whether body `w` is a page from a buffer that says it answers
    /// `word` (`web::page_verbs`).
    pub fn page_has_verb(&self, w: FaceRef, word: &str) -> bool {
        let Some(Body::Page(apex_core::Source::Buffer(b))) = self.node.pane(w).map(|x| x.body) else { return false };
        // the head is at the top: no need of the rest of the page
        let html = self.node.state.buffer(b).map(|b| b.text.slice(0, b.text.len().min(8192))).unwrap_or_default();
        crate::web::page_verbs(&html).iter().any(|v| *v == word)
    }

    /// `execute_from`, nothing asked first.
    pub fn execute_named(&mut self, ctx: ExecCtx, text: &str, from: Option<Span>, cx: &mut Context<Self>) {
        let word = text.trim().split_whitespace().next().unwrap_or("").to_string();
        // a word a page from a buffer says it answers (apex diff's Prev and
        // Next): run in the page, not as a command
        if let Some(w) = ctx.at() {
            if self.page_has_verb(w, &word) {
                self.webs.verb(w, &word);
                return;
            }
        }
        let own = ClientWord::of(&word);
        if own.is_some_and(|own| self.client_word(own, ctx, text, cx)) {
            return;
        }
        // dot, where the command edits, as it was: shown after only if the
        // command moved it, as acme shows it after Undo or an Edit -- not
        // after every command, a tool's in its own window above all, which
        // would scroll a window read far down back to where dot was left
        let target = self.node.edit_target(ctx);
        let dot = target.and_then(|v| self.node.selection(v).ok());
        let ran_here = match self.node.exec_from(&mut self.log, ctx, text, from) {
            Ok(Executed::Quit(_)) => {
                match self.backend {
                    Backend::Local(_) => cx.quit(),
                    Backend::Remote(_) => self.close_now(cx), // Exit: the session lives on, parked
                }
                false
            }
            Ok(Executed::Failed(_, reason)) => {
                self.report(ctx, &reason);
                false
            }
            Ok(Executed::Done(_)) => true,
            Ok(Executed::Deferred(_)) => false,
            Err(e) => {
                self.report(ctx, &e.to_string());
                false
            }
        };
        // what the leader cut or copied, to the Mac's clipboard
        if matches!(own, Some(ClientWord::Cut | ClientWord::Snarf)) {
            let s = self.node.state.layout.snarf.clone();
            if !s.is_empty() {
                cx.write_to_clipboard(ClipboardItem::new_string(s));
            }
        }
        // copied, by the word or as a reference (`Addr`): said over
        // what was, where it is a selection
        // (`Addr` is the client's own word, and says it there)
        if matches!(own, Some(ClientWord::Snarf)) {
            if let Some(v) = self.node.edit_target(ctx) {
                self.copied_sel(v);
            }
        }
        if let Some(v) = self.node.edit_target(ctx).filter(|v| ran_here && (Some(*v) != target || self.node.selection(*v).ok() != dot)) {
            self.want_visible.insert(v);
        }
        self.after();
    }

    /// The client's hand in a word of apex's, before the session's:
    /// whether that was all of it. The words are `ClientWord`'s, and the
    /// match is over them all: a word the table of apex's words
    /// (`apex_core::words`) gives the client has an arm here, or this
    /// does not compile.
    fn client_word(&mut self, word: ClientWord, ctx: ExecCtx, text: &str, cx: &mut Context<Self>) -> bool {
        // the body the word is run in, and what it is
        let win = ctx.at();
        let body = win.and_then(|at| self.node.pane(at)).map(|x| x.body);
        match word {
            // End: the session ended (as apex end-session does), the window
            // closed -- as Del closes a window: a modified file warns first
            // (Del's rule, `Node::session_clean`), and End again with nothing
            // changed ends it all the same. -f ends it at once.
            ClientWord::End => {
                let force = text.split_whitespace().any(|w| w == "-f");
                if !force {
                    match self.node.session_clean(&mut self.log) {
                        Ok(true) => {}
                        Ok(false) => {
                            self.after();
                            cx.notify();
                            return true;
                        }
                        Err(e) => {
                            self.notice(&format!("End: {e}\n"));
                            return true;
                        }
                    }
                }
                // asked already: the daemon's own check (another rule) is not
                // asked again
                self.end_session(true, cx);
                true
            }
            // Addr: a reference to what is selected in this window, as
            // `Edit =@` prints it (`addr`), in the snarf buffer and on the
            // clipboard: the section where the selection is one, else its
            // range, under the window's name. B3 on it, pasted anywhere
            // in the session, comes back here, and `apex text read` reads
            // it. That it was taken is said as any copy is (`shimmer`).
            ClientWord::Addr => {
                match win {
                    Some(w) if self.addr(w) => {
                        // said where it was taken: over what is selected,
                        // or, a window named with nothing selected in it,
                        // across the whole of its tag (`shimmer`)
                        let swept = self.node.edit_target(ctx).filter(|v| self.node.selection(*v).is_ok_and(|(q0, q1)| q0 < q1));
                        match swept {
                            Some(v) => self.referred_sel(v),
                            None => self.copied_at(crate::shimmer::Where::Bar(w.window)),
                        }
                        cx.notify();
                    }
                    _ => self.notice("Addr: no window here to name\n"),
                }
                true
            }
            // Reopen: the window closed last in this session, opened again
            // (⌘⇧T; `finder::Closed`)
            ClientWord::Reopen => {
                self.reopen_last(cx);
                true
            }
            // Wide: the document here set as wide as its window, and
            // again to its measure (`DocSrc::measure`)
            ClientWord::Wide => {
                match win.filter(|w| self.node.pane(*w).is_some_and(|p| p.doc)) {
                    Some(w) => {
                        if !self.doc_wide.remove(&w) {
                            self.doc_wide.insert(w);
                        }
                        cx.notify();
                    }
                    None => self.notice("Wide: no document here\n"),
                }
                true
            }
            // Seen: everything done or failed, in every session, marked seen
            // (Go ▸ Mark All Seen)
            ClientWord::Seen => {
                self.mark_all_seen(cx);
                true
            }
            // Next, Prev: to the next hit of the current list, or the
            // one before (`walk.rs`; a diff's page answers them itself,
            // before this)
            ClientWord::Next | ClientWord::Prev => {
                self.walk(word == ClientWord::Prev, cx);
                true
            }
            // Hits: to the list itself
            ClientWord::Hits => {
                self.hits_go(cx);
                true
            }
            // Send in a terminal, as win's: the selection (swept with B1),
            // typed into the shell with a newline; without one, the server
            // sends the snarf buffer. (In a window of text it is the
            // leader's, and in an input strip the tool's that claims it.)
            ClientWord::Send => {
                let (Some(w), Some(Body::Term(t)), Some((sw, a, b))) = (win.map(|at| at.window), body, self.term_sel) else { return false };
                if sw != w || a == b {
                    return false;
                }
                let Some(mut text) = self.term_grid_text(w, a, b) else { return false };
                let _ = self.node.append(&mut self.log, Shard::Layout, Op::Layout(LayoutOp::Snarf { text: text.clone() }));
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                if !text.ends_with('\n') {
                    text.push('\n');
                }
                self.term_type(t, text);
                self.after();
                true
            }
            // Open in a page at an address: the page in the Mac's browser
            // (`webbar::outside`); anywhere else the word is whatever it is
            ClientWord::Open => match win.filter(|_| body == Some(Body::Page(apex_core::Source::Url))) {
                Some(w) => {
                    self.open_outside(w);
                    true
                }
                // a file shown as itself: to the app the Mac opens it with
                None => match win.filter(|w| self.node.is_bytes(*w)) {
                    Some(w) => {
                        let path = self.node.path_of(w);
                        if let Err(e) = self.media_open(&path) {
                            self.notice(&format!("Open: {e}\n"));
                        }
                        true
                    }
                    None => false,
                },
            },
            // Inspect in a page: WebKit's inspector on it (`Webs::inspect`)
            ClientWord::Inspect => match win.filter(|_| matches!(body, Some(Body::Page(_)))) {
                Some(w) => {
                    if let Err(e) = self.webs.inspect(w) {
                        self.notice(&format!("Inspect: {e}\n"));
                    }
                    true
                }
                None => false,
            },
            // a page's own history and reload: Back, Fwd, Get in a web
            // window. A page nobody owns keeps its history in the view; one
            // a tool owns (Web) has its words answered by that tool
            ClientWord::Back | ClientWord::Fwd | ClientWord::Get => {
                let own_page = |x: &apex_core::state::Pane| x.body == Body::Page(apex_core::Source::Url) && x.owner.is_none();
                match win.filter(|w| self.node.pane(*w).is_some_and(own_page)) {
                    Some(w) => {
                        let nav = match word {
                            ClientWord::Back => Nav::Back,
                            ClientWord::Fwd => Nav::Fwd,
                            _ => Nav::Reload,
                        };
                        self.page_nav(w, nav);
                        true
                    }
                    None => false,
                }
            }
            // Snarf in a terminal: what is swept on its screen
            ClientWord::Snarf => match win.filter(|_| matches!(body, Some(Body::Term(_)))) {
                Some(w) => {
                    self.term_copy(w.window, cx);
                    true
                }
                // a PDF: what is selected in it
                None => match win.filter(|w| self.node.is_bytes(*w)) {
                    Some(w) => {
                        if let Some(text) = self.pdfs.selection(w) {
                            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                            self.snarf_text(text);
                            self.copied_at(crate::shimmer::Where::Pdf(w));
                        }
                        true
                    }
                    None => false,
                },
            },
            // Paste: what the Mac's clipboard holds is the snarf buffer's
            // first, and the leader pastes that
            ClientWord::Paste => {
                if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    let _ = self.node.append(&mut self.log, Shard::Layout, Op::Layout(LayoutOp::Snarf { text: t }));
                }
                false
            }
            // Cut: the leader's; what it cut goes to the Mac's clipboard
            // after (`execute_from`)
            ClientWord::Cut => false,
        }
    }

    /// `Addr` in body `at` (the one its window shows, for the key): a
    /// reference to what is selected there, as `Edit =@` prints it (a
    /// face's by its name, `%12%conversation:3`), into the snarf buffer
    /// and onto the clipboard.
    ///
    /// A selection that is no section is marked first (`k`), and the
    /// reference is then the mark's (`notes.md:'m3`), which follows the
    /// text where a range written down would not: `Node::addr` decides
    /// and does it (`Node::addr_of` is the decision). `=@` itself only
    /// prints.
    /// A text's, and a page's name, are made here. A terminal's is its
    /// host's to say, which has its text, its commands and its marks:
    /// it is asked, with the selection there is here
    /// (`Server::term_addr`), and what it answers is copied when it
    /// comes (`addr_answered`).
    pub fn addr(&mut self, at: FaceRef) -> bool {
        let Some(pane) = self.node.pane(at) else { return false };
        let w = at.window;
        // a file shown as itself: its name, and the page shown, as a
        // line is of text (`paper.pdf:12`)
        if self.node.is_bytes(at) {
            let name = self.node.name_of(at);
            let r = match self.pdfs.page(at) {
                Some(n) => format!("{name}:{n}"),
                None => name,
            };
            self.snarf_text(r);
            return true;
        }
        if !matches!(pane.body, Body::Term(_)) {
            return match self.node.addr(&mut self.log, at) {
                Some(r) => {
                    self.snarf_text(r);
                    true
                }
                None => false,
            };
        }
        let dot = self.term_sel.filter(|(sw, _, _)| *sw == w).map(|(_, a, b)| ((a.0 as u16, a.1), (b.0 as u16, b.1)));
        let said = match &mut self.backend {
            Backend::Local(server) => Some(server.term_addr(&self.node, w, dot)),
            Backend::Remote(link) => {
                link.send(&ClientMsg::TermEdit { window: w, program: "=@".to_string(), dot, addr: true });
                self.addr_asked.push(w);
                None
            }
        };
        if let Some(said) = said {
            self.addr_answered(said);
        }
        true
    }

    /// What a terminal's host said its reference is (`addr`): copied,
    /// or why not said.
    fn addr_answered(&mut self, said: Result<String, String>) {
        match said {
            Ok(r) if !r.trim().is_empty() => self.snarf_text(r.trim_end().to_string()),
            Ok(_) => {}
            Err(why) => self.notice(&format!("Addr: {why}\n")),
        }
    }

    pub fn look(&mut self, ctx: ExecCtx, text: &str) {
        self.look_at(ctx, text, None, None, None, false, None);
    }

    /// B3: plumb `text` from `ctx`, saying where it came from when it
    /// came from a buffer (`at`: the pointer; `sel`: what was taken;
    /// `alt`: the word within it, tried when nothing takes the text).
    pub fn look_at(&mut self, ctx: ExecCtx, text: &str, at: Option<Span>, sel: Option<Span>, alt: Option<(String, Span)>, reverse: bool, verb: Option<&str>) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        // (B3 on a hit: its list is the current one; ⌘-B3 there is Def)
        if verb.is_none() {
            self.hit_looked_at(ctx, at, sel);
        }
        match &mut self.backend {
            Backend::Local(server) => {
                let req = PlumbReq { ctx, text: text.to_string(), dir: None, verb: verb.unwrap_or("plumb").into(), edit_only: false, dry: false, exec: None, at, sel, alt, reverse, word: None };
                if let Some(w) = plumb_local(server, &mut self.node, &mut self.log, req) {
                    self.show(w);
                }
            }
            Backend::Remote(link) => link.send(&ClientMsg::Plumb { ctx, text: text.to_string(), dir: None, edit_only: false, dry: false, at, sel, alt, reverse, verb: verb.map(String::from) }),
        }
        self.after();
    }

}

/// Run a program detached, for something the platform shows.
fn spawn_quiet(prog: &str, args: &[&str]) -> Result<std::process::Child, String> {
    std::process::Command::new(prog)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("{prog} {}: {e}", args.join(" ")))
}

/// What a PDF with changes made on it (`Buffer::made`) is shown and
/// put as: the bytes its buffer holds (`id`) with those changes made,
/// here. Kept while the buffer is as it was made from.
pub struct PdfShown {
    id: String,
    made: Vec<apex_core::buffer::Made>,
    bytes: Arc<Vec<u8>>,
}

impl PdfShown {
    /// A name for it: the version, and the changes made on it.
    fn key(&self) -> String {
        if self.made.is_empty() {
            return self.id.clone();
        }
        format!("{}+{}", self.id, apex_blob::Hash::of(format!("{:?}", self.made).as_bytes()).hex())
    }
}

/// A Put of a PDF, the part of it a client does (`pdf_put`), one step
/// on its way at a time.
#[derive(Default)]
pub struct PdfPut {
    /// A step on a thread: a merge's versions being read, or the bytes
    /// made being sent to the host.
    busy: bool,
    /// How often the buffer was found moved on as its bytes landed.
    tries: u32,
    /// The session's asking for it, to be answered.
    ask: Option<u64>,
    /// What was said after Put (a name to put it under).
    arg: String,
    /// A merge's versions as read: the disk's (by its id) and that of
    /// the version both came from, if the host still has it.
    read: Option<(apex_blob::Hash, Arc<Vec<u8>>, Option<Arc<Vec<u8>>>)>,
}

/// What a thread of a PDF's Put says, back on the app's.
pub enum PdfEvent {
    /// The bytes with the changes made on them, now the host's.
    Pushed {
        window: WindowId,
        buffer: BufferId,
        /// The buffer's version they were made at.
        version: Version,
        result: Result<apex_core::buffer::Bytes, String>,
        bytes: Arc<Vec<u8>>,
    },
    /// A merge's versions read.
    Read { window: WindowId, result: Result<(apex_blob::Hash, Arc<Vec<u8>>, Option<Arc<Vec<u8>>>), String> },
}

/// A remote file being previewed from a local copy.

pub struct Live {
    copy: PathBuf,
    /// Set, and its watch ends (`Previewing::start`): with the preview.
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// The previewer, when it is a process that lives as long as the
    /// preview (Quick Look); `open -a App` returns at once and is not.
    child: Option<std::process::Child>,
}

/// A Quick Look preview of a file on the host, its copy coming: the
/// file watched (`hostfiles`), its first version written to the copy
/// and said here (`landed`), each one after written over it, until
/// `stop`.
pub struct Previewing {
    id: u64,
    path: String,
    app: Option<String>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    landed: std::sync::Arc<std::sync::Mutex<Option<Result<PathBuf, String>>>>,
}

impl Previewing {
    fn start(id: u64, path: String, app: Option<String>, plane: Option<apex_server::plane::IoPlane>, url: SessionUrl, wake: Option<Wake>) -> Previewing {
        use std::sync::atomic::Ordering;
        let p = Previewing { id, path: path.clone(), app, stop: Default::default(), landed: Default::default() };
        let (stop, landed) = (p.stop.clone(), p.landed.clone());
        std::thread::spawn(move || {
            let host = crate::hostfiles::host(plane);
            let store = crate::hostfiles::store();
            let watch = host.watch(&path, None);
            let mut last: Option<apex_blob::Hash> = None;
            let mut copy: Option<PathBuf> = None;
            let say = |r: Result<PathBuf, String>| {
                *landed.lock().unwrap() = Some(r);
                if let Some(w) = &wake {
                    w();
                }
            };
            while !stop.load(Ordering::Relaxed) {
                let said = match watch.rx.recv_timeout(std::time::Duration::from_millis(500)) {
                    Ok(s) => s,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(_) => break,
                };
                let r = match said {
                    apex_blob::wire::Said::Version { id, .. } if Some(id) == last => continue,
                    apex_blob::wire::Said::Version { id, manifest } => apex_server::blobs::fetch(&*host, &store, id, &manifest, last, &mut |_, _| {}).map(|b| (id, b)),
                    apex_blob::wire::Said::Gone(why) => Err(why),
                };
                match (r, &copy) {
                    (Ok((id, bytes)), None) => {
                        last = Some(id);
                        let c = preview_copy(&url, &path, &bytes);
                        copy = c.as_ref().ok().cloned();
                        let failed = c.is_err();
                        say(c);
                        if failed {
                            return;
                        }
                    }
                    // a change: the copy follows, and the previewer sees it
                    (Ok((id, bytes)), Some(c)) => {
                        last = Some(id);
                        let _ = std::fs::write(c, bytes);
                    }
                    (Err(e), None) => return say(Err(format!("{path}: {e}"))),
                    (Err(_), Some(_)) => {}
                }
            }
        });
        p
    }
}

pub fn client_do(verb: &str, args: &str) -> Result<(), String> {
    match verb {
        "open" => spawn_quiet(if cfg!(target_os = "macos") { "open" } else { "xdg-open" }, &[args]).map(|_| ()),
        "preview" => open_preview(None, Path::new(args)).map(|_| ()),
        _ => Err(format!("apex-ui cannot {verb}")),
    }
}

/// A line of a terminal's screen as the program wrote it: the rows the
/// terminal soft-wrapped it into (`TermLayout::wrapped`), joined, so that
/// a word running across the wrap is one word. Rows are one character a
/// cell (`TermLayout::rows`).
struct TermLine {
    chars: Vec<char>,
    /// The screen row the line starts on.
    first: usize,
    /// Where each of its rows starts in `chars`.
    starts: Vec<usize>,
    /// The cell asked about, as a place in `chars`.
    at: usize,
}

impl TermLine {
    /// The line through cell `c` of row `r`.
    fn of(rows: &[String], wrapped: &[bool], c: usize, r: usize) -> Option<TermLine> {
        rows.get(r)?;
        let wraps = |i: usize| wrapped.get(i).copied().unwrap_or(false);
        let mut first = r;
        while first > 0 && wraps(first - 1) {
            first -= 1;
        }
        let mut last = r;
        while last + 1 < rows.len() && wraps(last) {
            last += 1;
        }
        let mut chars = Vec::new();
        let mut starts = Vec::with_capacity(last + 1 - first);
        for row in &rows[first..=last] {
            starts.push(chars.len());
            chars.extend(row.chars());
        }
        // a cell past the row's end is past the line, not on the next row
        let at = if c < rows[r].chars().count() { starts[r - first] + c } else { chars.len() };
        Some(TermLine { chars, first, starts, at })
    }

    /// The run of characters `pred` takes around the cell asked about,
    /// and the cells it spans, the end exclusive.
    fn word(&self, pred: fn(char) -> bool) -> Option<(String, ((usize, usize), (usize, usize)))> {
        let (chars, c) = (&self.chars, self.at);
        if c >= chars.len() || !pred(chars[c]) {
            return None;
        }
        let mut a = c;
        while a > 0 && pred(chars[a - 1]) {
            a -= 1;
        }
        let mut b = c + 1;
        while b < chars.len() && pred(chars[b]) {
            b += 1;
        }
        Some((chars[a..b].iter().collect(), (self.cell(a), self.cell(b))))
    }

    /// The cell, (column, row), at place `o` in the line.
    fn cell(&self, o: usize) -> (usize, usize) {
        let k = self.starts.iter().rposition(|&s| s <= o).unwrap_or(0);
        (o - self.starts[k], self.first + k)
    }
}

/// A URL at place `c` of a line's `chars`, from where to where: the run
/// of non-blank text there, from its `http://` or `https://` on, less
/// any punctuation that closes the sentence around it.
fn term_url_in(chars: &[char], c: usize) -> Option<(usize, usize)> {
    if c >= chars.len() || chars[c].is_whitespace() {
        return None;
    }
    let mut a = c;
    while a > 0 && !chars[a - 1].is_whitespace() {
        a -= 1;
    }
    let mut b = c + 1;
    while b < chars.len() && !chars[b].is_whitespace() {
        b += 1;
    }
    let run: String = chars[a..b].iter().collect();
    let start = ["https://", "http://"].iter().filter_map(|s| run.find(s)).min()?;
    let url = run[start..].trim_end_matches(|ch: char| ".,;:!?)>]}'\"".contains(ch));
    let ok = url.contains("://") && url.split("://").nth(1).is_some_and(|rest| !rest.is_empty());
    let from = a + run[..start].chars().count();
    ok.then(|| (from, from + url.chars().count()))
}

/// acme's double-click (`node::double_click`) on a terminal's screen, so
/// a terminal selects as a text window does: the rows as lines, each
/// without the blanks after its text, so that a click anywhere past the
/// end of a row is a click at the end of its line -- which takes the
/// line. The selection comes back as two (column, row) cells, the end
/// exclusive. Rows are one character a cell (`TermLayout::rows`), so a
/// character's place in its row is its column. The click is at `c`, the
/// boundary before column `c` (`TermLayout::boundary_at`), as a text
/// window's click is between characters. A row the terminal soft-wrapped
/// (`wrapped`) runs on into the next, blanks and all, as one line.
fn term_double_click(rows: &[String], wrapped: &[bool], c: usize, r: usize) -> ((usize, usize), (usize, usize)) {
    let wraps = |i: usize| wrapped.get(i).copied().unwrap_or(false);
    let lines: Vec<&str> = rows.iter().enumerate().map(|(i, s)| if wraps(i) { s.as_str() } else { s.trim_end() }).collect();
    let mut starts = Vec::with_capacity(lines.len());
    let mut text = String::new();
    let mut at = 0;
    for (i, l) in lines.iter().enumerate() {
        if i > 0 && !wraps(i - 1) {
            text.push('\n');
            at += 1;
        }
        starts.push(at);
        text.push_str(l);
        at += l.chars().count();
    }
    if lines.is_empty() {
        return ((c, r), (c, r));
    }
    let r = r.min(lines.len() - 1);
    let q = starts[r] + c.min(lines[r].chars().count());
    let (q0, q1) = apex_core::node::double_click(&apex_core::Text::new(&text), q);
    let cell = |o: usize| {
        let row = starts.iter().rposition(|&s| s <= o).unwrap_or(0);
        (o - starts[row], row)
    };
    (cell(q0), cell(q1))
}

/// Is the cell `p` within the selection `a`..`b` (either way round)?
/// Cells are (column, line), and lines order before columns.
fn in_selection(a: (usize, u64), b: (usize, u64), p: (usize, u64)) -> bool {
    if a == b {
        return false;
    }
    let (lo, hi) = if (a.1, a.0) <= (b.1, b.0) { (a, b) } else { (b, a) };
    (lo.1, lo.0) <= (p.1, p.0) && (p.1, p.0) <= (hi.1, hi.0)
}

fn open_preview(app: Option<&str>, path: &Path) -> Result<Option<std::process::Child>, String> {
    let p = path.to_string_lossy().to_string();
    match app {
        Some(app) if cfg!(target_os = "macos") => spawn_quiet("open", &["-a", app, &p]).map(|_| None),
        Some(app) => spawn_quiet(app, &[&p]).map(Some),
        None if cfg!(target_os = "macos") => spawn_quiet("qlmanage", &["-p", &p]).map(Some),
        None => spawn_quiet("xdg-open", &[&p]).map(|_| None),
    }
}

fn preview_copy(url: &SessionUrl, path: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let host: String = format!("{}-{}", url.provider, url.arg).chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '.' { c } else { '_' }).collect();
    let copy = std::env::temp_dir().join("apex-preview").join(host).join(path.trim_start_matches('/'));
    if let Some(d) = copy.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    std::fs::write(&copy, bytes).map_err(|e| format!("{}: {e}", copy.display()))?;
    Ok(copy)
}

fn plumb_local(server: &mut Server, node: &mut Node, log: &mut Log, req: PlumbReq) -> Option<WindowId> {
    let (id, mut step) = server.plumb_start(node, req);
    loop {
        match step {
            PlumbStep::Done(props) | PlumbStep::Refused { props, .. } => return perform(node, log, props),
            PlumbStep::Trace(_) => return None,
            PlumbStep::Ask(apex_server::Proposal::ClientDo { verb, args }) => {
                let r = client_do(&verb, &args);
                step = server.plumb_next(node, id, r);
            }
            PlumbStep::Ask(p) => {
                perform(node, log, vec![p]);
                step = server.plumb_next(node, id, Ok(()));
            }
            PlumbStep::AskTool { tool, .. } => step = server.plumb_failed(node, id, format!("no tool {tool} in-process")),
        }
    }
}

fn term_key(ks: &Keystroke) -> TermKey {
    TermKey {
        key: ks.key.clone(),
        text: ks.key_char.clone(),
        shift: ks.modifiers.shift,
        control: ks.modifiers.control,
        alt: ks.modifiers.alt,
    }
}

/// The URL with what the session's metalog says it is: its identity,
/// and its label as it is now.
pub(crate) fn identified(url: &SessionUrl, node: &Node) -> SessionUrl {
    let (id, label) = (&node.state.meta.id, &node.state.meta.label);
    if id.is_empty() {
        return url.clone();
    }
    let mut u = url.clone().with_id(id);
    if !label.is_empty() {
        u.session = label.clone();
    }
    u
}

/// Why a selection went to the snarf buffer, which says whether the
/// Mac's clipboard has it too. acme has one buffer, and everything cut
/// goes there, what a key typed over included; the clipboard is other
/// programs' as well, and there only what was asked for belongs.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Snarfed {
    /// Asked for: Cut, Copy, Snarf, a mouse chord.
    Asked,
    /// Lost to a key: typed over, or erased (⌫, ⌘⌫, ^U ^W ^H ^K ^D,
    /// forward delete).
    Lost,
}

impl Snarfed {
    /// What the clipboard is given of `text`, if anything: what was
    /// asked for, unless it is nothing (a copy of no selection leaves
    /// the clipboard as it was).
    fn clipboard(self, text: String) -> Option<String> {
        (self == Snarfed::Asked && !text.is_empty()).then_some(text)
    }
}

/// One of the trackpad's two chords: ⌥ pressed while B1 is held, which
/// is B1+B2 (cut; in a terminal, copy), or ⌘, which is B1+B3 (paste).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Chord {
    Cut,
    Paste,
}

/// What can happen to the trackpad's chord.
#[derive(Clone, Copy, Debug, PartialEq)]
enum ChordEvent {
    /// Its modifier pressed with B1 held, in a text or a terminal.
    Pressed { chord: Chord, term: bool },
    /// A modifier let go: which of the two are still held.
    Released { alt: bool, platform: bool },
    /// B1 let go.
    ButtonUp,
    /// A button pressed.
    ButtonDown,
    /// A key, with which of the two modifiers held.
    Key { alt: bool, platform: bool },
    /// The keys gone to another window or app.
    Away,
}

/// What the machine says to do.
#[derive(Clone, Copy, Debug, PartialEq)]
enum ChordDoes {
    Nothing,
    Make(Chord),
    /// Take back the chord made in a text.
    Undo,
}

/// The trackpad's chord and its accident (MODEL.md): ⌘ or ⌥ pressed
/// while B1 is down pastes or cuts, and the same modifier pressed for a
/// shortcut before the finger lifts -- a selection swept, then ⌘C --
/// did too. In a text the chord is made as the modifier goes down, as
/// ever, and nothing is slower; a key that comes while that modifier is
/// still held takes it back, and is then the shortcut. In a terminal,
/// where what was typed into the shell cannot be taken back, the chord
/// waits for the modifier to come up, or the button, and a key first is
/// no chord at all.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Trackpad {
    Idle,
    /// Made in a text; its modifier still held.
    Made(Chord),
    /// Waiting in a terminal.
    Waiting(Chord),
}

impl Trackpad {
    fn step(self, e: ChordEvent) -> (Trackpad, ChordDoes) {
        use ChordDoes::{Make, Nothing, Undo};
        use ChordEvent::*;
        use Trackpad::*;
        let held = |c: Chord, alt: bool, platform: bool| match c {
            Chord::Cut => alt,
            Chord::Paste => platform,
        };
        match (self, e) {
            (Idle, Pressed { chord, term: false }) => (Made(chord), Make(chord)),
            (Idle, Pressed { chord, term: true }) => (Waiting(chord), Nothing),
            (Idle, _) => (Idle, Nothing),
            // in a text. A key with the modifier still held: a shortcut
            (Made(c), Key { alt, platform }) if held(c, alt, platform) => (Idle, Undo),
            // the finger up, the modifier not yet: a key may still come
            (Made(c), ButtonUp) => (Made(c), Nothing),
            (Made(c), Released { alt, platform }) if held(c, alt, platform) => (Made(c), Nothing),
            // the other modifier after the first: two chords, and meant
            // (cut and paste back is acme's snarf)
            (Made(_), Pressed { chord, term: false }) => (Idle, Make(chord)),
            (Made(_), Pressed { chord, term: true }) => (Waiting(chord), Nothing),
            (Made(_), Key { .. } | Released { .. } | ButtonDown | Away) => (Idle, Nothing),
            // in a terminal. The modifier up, or the button: made
            (Waiting(c), Released { alt, platform }) if held(c, alt, platform) => (Waiting(c), Nothing),
            (Waiting(c), Released { .. } | ButtonUp) => (Idle, Make(c)),
            // a key first: no chord
            (Waiting(_), Key { .. } | ButtonDown | Away) => (Idle, Nothing),
            // the other modifier: the first is meant, and made. A copy
            // then a paste is acme's paste back, which types nothing
            (Waiting(Chord::Cut), Pressed { chord: Chord::Paste, .. }) => (Idle, Make(Chord::Cut)),
            (Waiting(Chord::Paste), Pressed { chord: Chord::Cut, .. }) => (Waiting(Chord::Cut), Make(Chord::Paste)),
            (Waiting(c), Pressed { .. }) => (Waiting(c), Nothing),
        }
    }
}

/// Where the trackpad's chord is.
enum ChordAt {
    /// A text's view, and what taking the chord back needs: the
    /// selection it was made on, whether it changed the text, and what
    /// the clipboard held before a cut.
    Text { view: ViewId, sel: (usize, usize), edited: bool, clip: Option<ClipboardItem> },
    /// A terminal's window.
    Term(WindowId),
}

#[cfg(test)]
mod trackpad_tests {
    use super::Chord::{Cut, Paste};
    use super::ChordDoes::{Make, Nothing, Undo};
    use super::ChordEvent::*;
    use super::Trackpad::{self, Idle, Made, Waiting};
    use super::{ChordDoes, ChordEvent};

    /// The events in turn from nothing: what was done at each, and
    /// where the machine is left.
    fn run(events: &[ChordEvent]) -> (Vec<ChordDoes>, Trackpad) {
        let mut at = Idle;
        let mut did = Vec::new();
        for e in events {
            let (next, does) = at.step(*e);
            at = next;
            did.push(does);
        }
        (did, at)
    }

    const CMD: ChordEvent = Key { alt: false, platform: true };
    const NONE: ChordEvent = Released { alt: false, platform: false };

    #[test]
    fn in_a_text_the_chord_is_made_as_the_modifier_goes_down() {
        let text = |chord| Pressed { chord, term: false };
        assert_eq!(run(&[text(Paste)]), (vec![Make(Paste)], Made(Paste)));
        assert_eq!(run(&[text(Cut)]), (vec![Make(Cut)], Made(Cut)));
        // and stands when the modifier comes up, before the button or after
        assert_eq!(run(&[text(Paste), NONE, ButtonUp]), (vec![Make(Paste), Nothing, Nothing], Idle));
        assert_eq!(run(&[text(Paste), ButtonUp, NONE]), (vec![Make(Paste), Nothing, Nothing], Idle));
    }

    #[test]
    fn a_shortcut_pressed_before_the_finger_lifts_takes_the_chord_back() {
        let text = |chord| Pressed { chord, term: false };
        // a selection swept, ⌘ down (pasted over), C: undone, then ⌘C's
        assert_eq!(run(&[text(Paste), CMD]), (vec![Make(Paste), Undo], Idle));
        // the finger up between ⌘ and C: the same accident
        assert_eq!(run(&[text(Paste), ButtonUp, CMD]), (vec![Make(Paste), Nothing, Undo], Idle));
        // ⌥ and a key (⌥⌫) too
        assert_eq!(run(&[text(Cut), Key { alt: true, platform: false }]), (vec![Make(Cut), Undo], Idle));
        // once only: the next key is only a key
        assert_eq!(run(&[text(Paste), CMD, CMD]).0, vec![Make(Paste), Undo, Nothing]);
    }

    #[test]
    fn a_key_after_the_modifier_is_let_go_undoes_nothing() {
        let text = |chord| Pressed { chord, term: false };
        assert_eq!(run(&[text(Paste), NONE, CMD]).0, vec![Make(Paste), Nothing, Nothing]);
        // nor a key without it (its letting go unheard), nor one after
        // another press of a button
        assert_eq!(run(&[text(Paste), Key { alt: false, platform: false }]), (vec![Make(Paste), Nothing], Idle));
        assert_eq!(run(&[text(Paste), ButtonUp, ButtonDown, CMD]).0, vec![Make(Paste), Nothing, Nothing, Nothing]);
        // shift let go with ⌘ still held is not ⌘ let go
        assert_eq!(run(&[text(Paste), Released { alt: false, platform: true }, CMD]).0, vec![Make(Paste), Nothing, Undo]);
    }

    #[test]
    fn cut_and_then_paste_in_a_text_are_two_chords_and_both_stand() {
        let text = |chord| Pressed { chord, term: false };
        // ⌥ then ⌘ with B1 held: acme's snarf
        let both = Key { alt: true, platform: true };
        assert_eq!(run(&[text(Cut), text(Paste), both]), (vec![Make(Cut), Make(Paste), Nothing], Idle));
    }

    #[test]
    fn in_a_terminal_the_chord_waits_for_the_modifier_or_the_button_to_come_up() {
        let term = |chord| Pressed { chord, term: true };
        assert_eq!(run(&[term(Paste)]), (vec![Nothing], Waiting(Paste)));
        assert_eq!(run(&[term(Paste), NONE]), (vec![Nothing, Make(Paste)], Idle));
        assert_eq!(run(&[term(Paste), ButtonUp]), (vec![Nothing, Make(Paste)], Idle));
        assert_eq!(run(&[term(Cut), NONE]), (vec![Nothing, Make(Cut)], Idle));
        // made once: the other of button and modifier coming up after
        assert_eq!(run(&[term(Paste), ButtonUp, NONE]).0, vec![Nothing, Make(Paste), Nothing]);
        // another modifier let go is not this one
        assert_eq!(run(&[term(Paste), Released { alt: false, platform: true }]), (vec![Nothing, Nothing], Waiting(Paste)));
    }

    #[test]
    fn in_a_terminal_a_key_first_is_no_chord() {
        let term = |chord| Pressed { chord, term: true };
        // swept, ⌘ down, C: nothing is typed into the shell, then or after
        assert_eq!(run(&[term(Paste), CMD, NONE, ButtonUp]), (vec![Nothing; 4], Idle));
        // nor when the keys go to another app with it waiting
        assert_eq!(run(&[term(Paste), Away, ButtonUp]), (vec![Nothing; 3], Idle));
    }

    #[test]
    fn in_a_terminal_copy_and_then_paste_is_the_copy_alone() {
        let term = |chord| Pressed { chord, term: true };
        // acme's 1-2-3: what was cut pasted back, the shell left alone
        assert_eq!(run(&[term(Cut), term(Paste), NONE, ButtonUp]), (vec![Nothing, Make(Cut), Nothing, Nothing], Idle));
        // the other way round both are done, the copy when it is let go
        assert_eq!(run(&[term(Paste), term(Cut), ButtonUp]), (vec![Nothing, Make(Paste), Make(Cut)], Idle));
    }
}

/// The word B5 runs: `Back`, and with shift held the other way.
fn b5_word(shift: bool) -> &'static str {
    if shift {
        "Fwd"
    } else {
        "Back"
    }
}

/// What a key that is a command finds where it is pressed
/// (`menu_command`): whether a tool has claimed its word there, whether
/// the window is a page with a history of its own, and how many places
/// the session has to go back and forward to.
#[derive(Clone, Copy, Default)]
struct KeySubject {
    claimed: bool,
    own_page: bool,
    back: usize,
    fwd: usize,
}

/// Has the key that says `word` nothing to do here? Then it beeps and
/// the word is not run: `View` where no tool shows the window another
/// way, `Back` and `Fwd` with nowhere to go. The same word typed and
/// run with B2 is run all the same, and what fails says so in +Errors;
/// a key pressed once too often is no error to write down.
fn key_idle(word: &str, s: KeySubject) -> bool {
    // a tool's word there: what it does with it is its own
    if s.claimed {
        return false;
    }
    match word {
        "View" => true,
        "Back" => !s.own_page && s.back == 0,
        "Fwd" => !s.own_page && s.fwd == 0,
        _ => false,
    }
}

#[cfg(test)]
mod key_idle_tests {
    use super::{key_idle, KeySubject};

    #[test]
    fn a_key_with_nothing_to_do_beeps_and_one_with_something_runs() {
        let none = KeySubject::default();
        // ⌘↩ where nothing claims View
        assert!(key_idle("View", none));
        assert!(!key_idle("View", KeySubject { claimed: true, ..none }), "a tool shows it another way");
        // ⌘[ and ⌘] with nowhere to go
        assert!(key_idle("Back", none));
        assert!(key_idle("Fwd", none));
        assert!(!key_idle("Back", KeySubject { back: 1, ..none }));
        assert!(key_idle("Fwd", KeySubject { back: 1, ..none }), "back is not forward");
        assert!(!key_idle("Fwd", KeySubject { fwd: 2, ..none }));
        // a page's history is its view's: only it knows
        assert!(!key_idle("Back", KeySubject { own_page: true, ..none }));
        assert!(!key_idle("Back", KeySubject { claimed: true, ..none }), "a tool's page answers");
        // the words that always have something to do, or say why not
        for word in ["Put", "Get", "Del", "New", "Win", "Newterm", "New ~/.apex/profile"] {
            assert!(!key_idle(word, none), "{word}");
        }
    }

    #[test]
    fn the_fifth_button_goes_back_and_shifted_forward() {
        assert_eq!(super::b5_word(false), "Back");
        assert_eq!(super::b5_word(true), "Fwd");
    }
}

#[cfg(test)]
mod snarfed_tests {
    use super::Snarfed;

    #[test]
    fn what_is_cut_or_copied_is_on_the_clipboard() {
        assert_eq!(Snarfed::Asked.clipboard("old query".into()).as_deref(), Some("old query"));
    }

    #[test]
    fn what_a_key_typed_over_or_erased_leaves_the_clipboard_alone() {
        assert_eq!(Snarfed::Lost.clipboard("old query".into()), None);
    }

    #[test]
    fn a_copy_of_nothing_leaves_the_clipboard_alone() {
        assert_eq!(Snarfed::Asked.clipboard(String::new()), None);
        assert_eq!(Snarfed::Lost.clipboard(String::new()), None);
    }
}

#[cfg(test)]
mod ran_tests {
    use super::ran_fade;
    use std::time::Duration;

    #[test]
    fn what_b2_ran_shows_blinks_shows_and_fades_as_the_menus_choice() {
        let at = |ms: u64| ran_fade(Duration::from_millis(ms));
        assert_eq!(at(0), Some(1.), "shown when let go");
        assert_eq!(at(45), Some(0.), "off for the blink");
        assert_eq!(at(75), Some(1.), "back");
        assert_eq!(at(150), Some(0.5), "half gone");
        assert_eq!(at(210), None, "gone");
    }
}

#[cfg(test)]
mod term_double_click_tests {
    use super::term_double_click;

    fn rows(lines: &[&str]) -> Vec<String> {
        // as the screen has them: every row the terminal's width
        lines.iter().map(|l| format!("{l:<40}")).collect()
    }

    #[test]
    fn a_double_click_in_a_terminal_selects_as_a_text_window_does() {
        let screen = rows(&["ls -l src/main.rs", "total 8", "f(a, b) and 'q'"]);
        // in a word: the word (acme's: `.` and `/` end it)
        assert_eq!(term_double_click(&screen, &[], 1, 0), ((0, 0), (2, 0)));
        assert_eq!(term_double_click(&screen, &[], 12, 0), ((10, 0), (14, 0)), "main");
        // at the end of a line, and anywhere in the blanks past it: the
        // line, and its newline with it, as a text window takes it
        assert_eq!(term_double_click(&screen, &[], 17, 0), ((0, 0), (0, 1)));
        assert_eq!(term_double_click(&screen, &[], 35, 0), ((0, 0), (0, 1)), "past the text is the line's end");
        // at the start of a line: the line
        assert_eq!(term_double_click(&screen, &[], 0, 1), ((0, 1), (0, 2)));
        // inside brackets and quotes: what they enclose
        assert_eq!(term_double_click(&screen, &[], 2, 2), ((2, 2), (6, 2)), "(a, b)");
        assert_eq!(term_double_click(&screen, &[], 13, 2), ((13, 2), (14, 2)), "'q'");
        // the last line has no newline after it, and still is a line
        assert_eq!(term_double_click(&screen, &[], 39, 2), ((0, 2), (15, 2)));
    }

    #[test]
    fn a_double_click_just_inside_either_bracket_selects_what_they_enclose() {
        let screen = rows(&["foo(bar baz) x", "f(a, g(b, c), d)", "'hi there' [one two]"]);
        // just after the opener and just before the closer alike
        assert_eq!(term_double_click(&screen, &[], 4, 0), ((4, 0), (11, 0)));
        assert_eq!(term_double_click(&screen, &[], 11, 0), ((4, 0), (11, 0)));
        assert_eq!(term_double_click(&screen, &[], 11, 1), ((7, 1), (11, 1)), "g(b, c)");
        assert_eq!(term_double_click(&screen, &[], 15, 1), ((2, 1), (15, 1)), "the outer pair");
        assert_eq!(term_double_click(&screen, &[], 9, 2), ((1, 2), (9, 2)), "'hi there'");
        assert_eq!(term_double_click(&screen, &[], 19, 2), ((12, 2), (19, 2)), "[one two]");
    }

    #[test]
    fn a_double_click_takes_a_soft_wrapped_line_whole() {
        // a 10-column terminal: "echo one two three" wrapped after "two "
        let screen: Vec<String> = ["echo one t", "wo three", "next"].iter().map(|l| format!("{l:<10}")).collect();
        let wrapped = [true, false, false];
        assert_eq!(term_double_click(&screen, &wrapped, 9, 0), ((9, 0), (2, 1)), "the word across the wrap");
        assert_eq!(term_double_click(&screen, &wrapped, 1, 1), ((9, 0), (2, 1)), "from its second row too");
        assert_eq!(term_double_click(&screen, &wrapped, 0, 0), ((0, 0), (0, 2)), "the line, both rows of it");
        // the newline after a row that is not wrapped still ends the word
        assert_eq!(term_double_click(&screen, &wrapped, 1, 2), ((0, 2), (4, 2)));
    }
}

#[cfg(test)]
mod term_line_tests {
    use super::{is_file_char, TermLine};

    fn word(rows: &[&str], wrapped: &[bool], c: usize, r: usize) -> Option<(String, ((usize, usize), (usize, usize)))> {
        let rows: Vec<String> = rows.iter().map(|l| format!("{l:<10}")).collect();
        TermLine::of(&rows, wrapped, c, r)?.word(is_file_char)
    }

    #[test]
    fn a_word_runs_across_a_soft_wrap_either_way() {
        // "ls dir/sub/file.go:3" in 10 columns, wrapped twice, then a
        // hard newline before "x.go"
        let rows = ["ls dir/sub", "/file.go:3", "x.go"];
        let wrapped = [true, false, false];
        let whole = Some(("dir/sub/file.go:3".to_string(), ((3, 0), (10, 1))));
        assert_eq!(word(&rows, &wrapped, 5, 0), whole, "from the first row");
        assert_eq!(word(&rows, &wrapped, 4, 1), whole, "from the second");
        // the hard newline still ends it
        assert_eq!(word(&rows, &wrapped, 1, 2), Some(("x.go".to_string(), ((0, 2), (4, 2)))));
        // unwrapped, each row is its own line
        assert_eq!(word(&rows, &[], 5, 0), Some(("dir/sub".to_string(), ((3, 0), (10, 0)))));
        assert_eq!(word(&rows, &[], 4, 1).map(|(t, _)| t), Some("/file.go:3".to_string()));
    }

    #[test]
    fn a_line_wrapped_over_many_rows_is_one() {
        let rows: Vec<String> = ["aaaaaaaaaa", "bbbbbbbbbb", "cccc"].iter().map(|l| format!("{l:<10}")).collect();
        let l = TermLine::of(&rows, &[true, true, false], 2, 2).unwrap();
        assert_eq!((l.first, l.at, l.chars.len()), (0, 22, 30));
        assert_eq!(l.cell(22), (2, 2));
        assert_eq!(l.cell(10), (0, 1));
        assert!(TermLine::of(&rows, &[], 0, 3).is_none(), "no such row");
    }
}

#[cfg(test)]
mod term_selection_tests {
    use super::in_selection;

    #[test]
    fn b2_lands_inside_a_terminal_selection_or_it_does_not() {
        // a selection over two lines: from line 3 column 5 to line 4 column 2
        let (a, b) = ((5, 3u64), (2, 4u64));
        assert!(in_selection(a, b, (5, 3)), "its first cell");
        assert!(in_selection(a, b, (9, 3)), "later on the first line");
        assert!(in_selection(a, b, (0, 4)), "the start of the last line");
        assert!(in_selection(a, b, (2, 4)), "its last cell");
        assert!(!in_selection(a, b, (4, 3)), "before it on the first line");
        assert!(!in_selection(a, b, (3, 4)), "after it on the last line");
        assert!(!in_selection(a, b, (7, 2)), "a line above");
        assert!(!in_selection(a, b, (7, 5)), "a line below");
        // swept the other way round, the same selection
        assert!(in_selection(b, a, (9, 3)));
        // nothing selected: a click is never inside it
        assert!(!in_selection(a, a, (5, 3)));
    }
}

#[cfg(test)]
mod bar_origin_tests {
    use super::bar_origin;
    use apex_core::text::Text;

    #[test]
    fn b2_on_the_scrollbar_goes_by_the_rune_into_a_long_line() {
        // one line of 10000 runes: half way down the bar is half way along it
        let t = Text::new(&"x".repeat(10000));
        assert_eq!(bar_origin(&t, 0.5), 5000);
        assert_eq!(bar_origin(&t, 0.), 0);
        assert_eq!(bar_origin(&t, 1.), 10000);
        // a line start near: moved on to it, as acme's textsetorigin does
        let t = Text::new(&format!("{}\n{}", "a".repeat(60), "b".repeat(40)));
        assert_eq!(bar_origin(&t, 0.5), 61);
        // already at one: left there
        assert_eq!(bar_origin(&Text::new("ab\ncd"), 0.6), 3);
    }
}

#[cfg(test)]
mod smooth_scroll_tests {
    use super::{rubber, unrubber, Smooth};
    use gpui::TouchPhase::{Ended, Moved, Started};

    const LH: f32 = 17.;
    const H: f32 = 600.;
    const DT: f32 = 1. / 60.;

    #[test]
    fn the_rubber_band_resists_more_the_further_it_goes_and_undoes_itself() {
        assert_eq!(rubber(0., H), 0.);
        let (a, b) = (rubber(100., H), rubber(200., H));
        assert!(a < 100. && b < 200. && b - a < a, "{a} {b}");
        assert!(rubber(1e6, H) < H);
        assert!(rubber(-100., H) == -a);
        for over in [1., 50., 200., 500.] {
            assert!((rubber(unrubber(over, H), H) - over).abs() < 0.01);
        }
    }

    #[test]
    fn scrolling_by_the_pixel_crosses_whole_lines_and_keeps_the_rest() {
        let s = Smooth::at(0);
        // 40 px down over lines of 17 and 34 (a wrapped one)
        let (s, line) = s.scroll(40., Moved, DT, 5, 100, &[17., 34.], &[], LH, H);
        assert_eq!((line, s.px), (6, 23.));
        // 30 px up: back across the line above, 17 high
        let (s, line) = s.scroll(-30., Moved, DT, line, 100, &[34.], &[17.], LH, H);
        assert_eq!((line, s.px), (5, 10.));
        assert_eq!(s.over, 0.);
    }

    #[test]
    fn a_finger_pulls_past_the_start_and_the_spring_brings_it_back_when_it_lifts() {
        let s = Smooth::at(0);
        let (s, line) = s.scroll(-80., Started, DT, 0, 100, &[], &[], LH, H);
        assert_eq!((line, s.px), (0, 0.));
        assert!(s.over > 0. && s.over < 80., "{}", s.over);
        // held: the spring leaves it
        let mut held = s;
        assert!(!held.settle(DT));
        assert_eq!(held.over, s.over);
        // let go: back to the start, frame by frame
        let (mut s, _) = s.scroll(0., Ended, DT, 0, 100, &[], &[], LH, H);
        let mut frames = 0;
        while s.settle(DT) {
            frames += 1;
            assert!(frames < 100);
        }
        assert_eq!(s.over, 0.);
        assert!(frames > 3, "it goes back over frames, not at once: {frames}");
    }

    #[test]
    fn moving_back_gives_back_the_pull_before_the_text_moves() {
        let s = Smooth::at(0);
        let (s, _) = s.scroll(-80., Started, DT, 0, 100, &[], &[], LH, H);
        let pulled = s.over;
        // a little back: only the pull shrinks
        let (s, line) = s.scroll(10., Moved, DT, 0, 100, &[17.], &[], LH, H);
        assert!(s.over < pulled && s.over > 0.);
        assert_eq!((line, s.px), (0, 0.));
        // far back: the pull is gone and the rest scrolls the text
        let (s, line) = s.scroll(400., Moved, DT, 0, 100, &[17.; 40], &[], LH, H);
        assert_eq!(s.over, 0.);
        assert!(line > 0, "{line} {}", s.px);
    }

    #[test]
    fn the_end_is_the_text_at_the_bottom_of_the_view() {
        // 40 lines of 17 left from line 60 of 100 is 680: 80 to go
        let (s, line) = Smooth::at(0).scroll(60., Started, DT, 60, 100, &[17.; 40], &[], LH, H);
        assert_eq!((line, s.px, s.over), (63, 9., 0.));
        // 60 more: 20 of it scrolls, the rest pulls past the end
        let (s, line) = s.scroll(60., Moved, DT, line, 100, &[17.; 37], &[], LH, H);
        assert_eq!((line, s.px), (64, 12.));
        assert!(s.over < 0. && s.over > -40., "{}", s.over);
        // back up: the pull goes first, then the text
        let (s, line) = s.scroll(-200., Moved, DT, line, 100, &[17.; 36], &[17.; 40], LH, H);
        assert_eq!(s.over, 0.);
        assert!(line < 64, "{line}");
        // text shorter than the view: it does not move down at all
        let (s, line) = Smooth::at(0).scroll(30., Started, DT, 0, 10, &[17.; 10], &[], LH, H);
        assert_eq!((line, s.px), (0, 0.));
        assert!(s.over < 0.);
        // one line wrapped to 100 rows, the last of the text: the trackpad
        // takes it down to its last row at the bottom of the view (the
        // view 600 high holds 35 rows and 5 pixels)
        let (s, line) = Smooth::at(0).scroll(5000., Started, DT, 0, 100, &[17.; 100], &[], LH, H);
        assert_eq!((line, s.px), (64, 12.), "the end: 100 rows less 600 px of them");
        assert!(s.over < 0.);
        // past the end already (the scrollbar put it there): only a bounce
        let (s, line) = Smooth::at(0).scroll(30., Started, DT, 90, 100, &[17.; 10], &[], LH, H);
        assert_eq!((line, s.px), (90, 0.));
        assert!(s.over < 0.);
    }

    #[test]
    fn momentum_at_an_end_bounces_out_and_back_once_whatever_the_rates() {
        // the same fling, its scrolls coming at 60 or 120 a second, the
        // spring ticked at 60 or 120: out and back, never shaking
        for (events, ticks) in [(60., 60.), (120., 60.), (60., 120.), (120., 120.)] {
            let (dt, tick) = (1. / events, 1. / ticks);
            let (mut s, line) = Smooth::at(0).scroll(1500. * dt, Moved, dt, 99, 100, &[17.], &[], LH, H);
            assert_eq!(line, 99);
            assert!(s.vel < 0., "the fling is the spring's now");
            let (mut outs, mut ins, mut last, mut frames) = (0, 0, 0f32, 0);
            let mut deepest = 0f32;
            let mut t = 0.;
            while frames < 200 {
                // momentum still coming, fading: spent
                t += tick;
                while t >= dt {
                    t -= dt;
                    let before = s.over;
                    (s, _) = s.scroll(300. * dt, Moved, dt, 99, 100, &[17.], &[], LH, H);
                    assert_eq!(s.over, before, "momentum after the end moves nothing");
                }
                let going = s.settle(tick);
                assert!(s.over <= 0., "never past the other way: {}", s.over);
                if s.over < last {
                    outs += 1;
                    assert_eq!(ins, 0, "out again after coming back: shaking ({events}/{ticks})");
                } else if s.over > last {
                    ins += 1;
                }
                deepest = deepest.min(s.over);
                last = s.over;
                frames += 1;
                if !going {
                    break;
                }
            }
            assert_eq!(s.over, 0., "back ({events}/{ticks})");
            // and the momentum that is still coming does not bounce it again
            (s, _) = s.scroll(200. * dt, Moved, dt, 99, 100, &[17.], &[], LH, H);
            assert!(!s.settle(tick) && s.over == 0. && s.vel == 0.);
            // a scroll the other way is no momentum: it moves the text
            let (_, back) = s.scroll(-40., Moved, dt, 99, 100, &[17.], &[17.; 40], LH, H);
            assert!(back < 99);
            assert!(outs > 0 && ins > 0 && deepest < -5., "a bounce: {outs} {ins} {deepest}");
            assert!((frames as f32) * tick < 1.5, "back in time: {frames} frames");
        }
    }

    #[test]
    fn a_finger_catches_a_bounce() {
        let (mut s, _) = Smooth::at(0).scroll(40., Moved, DT, 99, 100, &[17.], &[], LH, H);
        s.settle(0.05);
        assert!(s.over < 0.);
        let (s, _) = s.scroll(0., Started, DT, 99, 100, &[17.], &[], LH, H);
        let mut held = s;
        assert!(!held.settle(0.1));
        assert_eq!(held.over, s.over);
    }
}

/// What a UI attaches as: apex, and the machine it is on -- how the
/// banner of a window that only watches names the one that leads.
pub fn ui_name() -> String {
    format!("apex on {}", apex_server::term::sysname())
}

#[cfg(test)]
mod laptop_tests {
    use super::*;

    #[test]
    fn a_clicks_word_in_a_document_goes_on_past_an_escape() {
        let src = "see src/ref\\_.rs:@Once, **src/x.rs** and a\\*b\n\n```\nsrc/y\\_.rs\n```";
        let (t, doc) = (Text::new(src), crate::doc::Doc::parse(src));
        let took = |w: &str, run: fn(&Text, usize) -> (usize, usize)| {
            let (a, z) = Acme::drawn_run(&doc, &t, src.find(w).unwrap() + 1, run);
            t.slice(a, z)
        };
        for w in ["src/ref", "\\_", ".rs", "Once"] {
            assert_eq!(took(w, look_range), "src/ref\\_.rs:@Once", "at {w}");
        }
        assert_eq!(took("src/ref", |t, i| expand(t, i, is_exec_char)), "src/ref\\_.rs:@Once");
        // markup is the edge of a word yet, and a star is no name's
        assert_eq!(took("src/x", look_range), "src/x.rs");
        assert_eq!(took("a\\*b", look_range), "a");
        // in code a backslash is one
        assert_eq!(took("src/y", look_range), "src/y");
    }

    #[test]
    fn option_and_command_clicks_are_b2_and_b3() {
        let press = |button, alt, platform| MouseDownEvent { button, position: Default::default(), modifiers: Modifiers { alt, platform, ..Default::default() }, click_count: 1, first_mouse: false };
        assert_eq!(laptop_button(&press(MouseButton::Left, false, false)), MouseButton::Left);
        assert_eq!(laptop_button(&press(MouseButton::Left, true, false)), MouseButton::Middle);
        assert_eq!(laptop_button(&press(MouseButton::Left, false, true)), MouseButton::Right);
        // a real button is itself, whatever is held
        assert_eq!(laptop_button(&press(MouseButton::Middle, false, true)), MouseButton::Middle);
    }
}

#[cfg(test)]
mod hint_tests {
    use super::{hint_badge, hint_words, words_drawn, Badge};

    #[test]
    fn a_url_on_a_terminals_line_is_taken_whole_from_its_scheme_and_less_what_closes_the_sentence() {
        let at = |line: &str, c: usize| {
            let chars: Vec<char> = line.chars().collect();
            super::term_url_in(&chars, c).map(|(a, b)| chars[a..b].iter().collect::<String>())
        };
        let line = "see (https://example.org/a?b=1). and é http://x.y/z, then";
        // anywhere in the run, the scheme's own letters too; the bracket
        // before it and the stop after are not of it
        for c in [4, 5, 12, 30] {
            assert_eq!(at(line, c).as_deref(), Some("https://example.org/a?b=1"), "{c}");
        }
        // places are runes, not bytes
        assert_eq!(at(line, 41).as_deref(), Some("http://x.y/z"));
        // not on blank, not on a word that is no URL, not on a bare scheme
        assert_eq!((at(line, 3), at(line, 0), at("http:// x", 2)), (None, None, None));
    }

    #[test]
    fn a_hint_says_what_the_rules_would_do_in_words_and_as_a_badge() {
        // the host's account of its rules, its last line (who, and what):
        // the words for it, and the badge on the pointer's hand
        let table: &[(&str, Option<&str>, Option<Badge>)] = &[
            ("3 (session, p0): would open /src/apex/main.rs:42", Some("Open main.rs at line 42"), Some(Badge::Text)),
            ("3 (session, p0): would open /src/apex/docs/", Some("Open docs"), Some(Badge::Folder)),
            ("3 (session, p0): would open /src/apex/DESIGN.md", Some("Open DESIGN.md"), Some(Badge::Markdown)),
            ("3 (session, p0): would open notes.markdown:7", Some("Open notes.markdown at line 7"), Some(Badge::Markdown)),
            ("3 (session, p0): would open shots/Window.PNG", Some("Open Window.PNG"), Some(Badge::Picture)),
            ("3 (session, p0): would open /tmp/a.pdf", Some("Open a.pdf"), Some(Badge::Pdf)),
            ("3 (session, p0): would open Makefile", Some("Open Makefile"), Some(Badge::Text)),
            ("7 (session, p0): would run man 3 printf", Some("Run man 3 printf"), Some(Badge::Run)),
            ("1 (apex-ui, p0): would ask the client to open https://example.com/x", Some("Open in browser"), Some(Badge::Browser)),
            ("1 (apex-ui, p0): would ask the client to open /tmp/a.pdf", Some("Open on this Mac"), Some(Badge::Mac)),
            ("1 (apex-ui, p0): would ask the client to reveal /tmp/a.pdf", Some("reveal /tmp/a.pdf"), None),
            ("9 (lsp, p5): would ask lsp", Some("Ask lsp"), Some(Badge::Tool)),
            ("apex: would go to /src/main.rs:42 in session 3f2a9c1e-77", Some("Go to main.rs at line 42 in session 3f2a9c1e"), Some(Badge::Elsewhere)),
            ("apex: would go to /src/docs/ in session 3f2a", Some("Go to docs in session 3f2a"), Some(Badge::Elsewhere)),
            ("apex: would go to window 7 in session 3f2a", Some("Go to window 7 in session 3f2a"), Some(Badge::Elsewhere)),
            ("apex: would go to %7%conversation in session 3f2a", Some("Go to %7%conversation in session 3f2a"), Some(Badge::Elsewhere)),
            // a window here by its name: what it is called, and where in it
            ("apex: would go to %12 (zsh)", Some("zsh"), Some(Badge::Window)),
            ("apex: would go to %14:3,5 (the conversation of zsh)", Some("zsh:3,5"), Some(Badge::Window)),
            ("apex: would go to %12:/a (b)/", Some("%12:/a (b)/"), Some(Badge::Window)),
            ("apex: would go to %12", Some("%12"), Some(Badge::Window)),
            ("apex: no window %99", None, None),
            // the plain thing says nothing: a Look, a rule that passed
            ("no rule: Look", None, None),
            ("3 (session, p0): text does not match", None, None),
            ("3 (session, p0): x.rs: no such file", None, None),
        ];
        for (line, words, badge) in table {
            assert_eq!(hint_words(line).as_deref(), *words, "{line}");
            assert_eq!(hint_badge(line), *badge, "{line}");
        }
        // a long command is cut, not spread across the window
        assert!(hint_words(&format!("7 (session, p0): would run {}", "x".repeat(200))).unwrap().chars().count() < 50);
    }

    #[test]
    fn what_opens_or_goes_somewhere_is_a_badge_and_no_words() {
        let drawn = |line: &str, badged: bool| {
            let says = hint_words(line);
            words_drawn(says.as_deref(), hint_badge(line), badged).map(str::to_string)
        };
        // Open and Go to: the badge says it
        for line in [
            "3 (session, p0): would open /src/apex/main.rs:42",
            "3 (session, p0): would open /src/apex/docs/",
            "1 (apex-ui, p0): would ask the client to open https://example.com/x",
            "1 (apex-ui, p0): would ask the client to open /tmp/a.pdf",
            "apex: would go to /src/main.rs:42 in session 3f2a9c1e-77",
            "apex: would go to window 7 in session 3f2a",
        ] {
            assert!(["Open", "Go to"].iter().any(|w| hint_words(line).unwrap().starts_with(w)), "{line}");
            assert_eq!(drawn(line, true), None, "{line}");
            // (and with no hand to badge -- a system without the symbol
            // -- the words say it as they did)
            assert_eq!(drawn(line, false), hint_words(line), "{line}");
        }
        // a command run keeps its words under its badge: which command is
        // the news, as which window is of one gone to by its name; and
        // anything else of the client's has only words. A tool asked is
        // its badge alone, where the hand can wear one
        assert_eq!(drawn("7 (session, p0): would run man 3 printf", true).as_deref(), Some("Run man 3 printf"));
        assert_eq!(drawn("apex: would go to %12:3,5 (zsh)", true).as_deref(), Some("zsh:3,5"));
        assert_eq!(drawn("9 (lsp, p5): would ask lsp", true), None);
        assert_eq!(drawn("9 (lsp, p5): would ask lsp", false).as_deref(), Some("Ask lsp"));
        assert_eq!(drawn("1 (apex-ui, p0): would ask the client to reveal /tmp/a.pdf", false).as_deref(), Some("reveal /tmp/a.pdf"));
        // nothing to say: nothing drawn
        assert_eq!(drawn("no rule: Look", true), None);
        // every badge has its symbol, and only the command's and the
        // named window's leave the words
        let all = [Badge::Text, Badge::Markdown, Badge::Picture, Badge::Pdf, Badge::Folder, Badge::Elsewhere, Badge::Window, Badge::Browser, Badge::Mac, Badge::Run, Badge::Tool];
        let symbols: std::collections::HashSet<_> = all.iter().map(|b| b.symbol()).collect();
        assert_eq!(symbols.len(), all.len());
        assert_eq!(all.iter().filter(|b| !b.says_it()).collect::<Vec<_>>(), vec![&Badge::Window, &Badge::Run]);
    }
}

#[cfg(test)]
mod word_tests {
    use super::{word_ahead, word_back};
    use apex_core::text::Text;

    #[test]
    fn option_arrows_go_a_word_at_a_time() {
        let t = Text::new("let x = foo.bar(42);\nnext");
        // ahead: over what is between words, to the end of the next
        assert_eq!(word_ahead(&t, 0), 3);
        assert_eq!(word_ahead(&t, 3), 5);
        assert_eq!(word_ahead(&t, 5), 11);
        assert_eq!(word_ahead(&t, 11), 15);
        // and across a line's end
        assert_eq!(word_ahead(&t, 19), 25);
        assert_eq!(word_ahead(&t, 25), 25);
        // back: the mirror of it
        assert_eq!(word_back(&t, 25), 21);
        assert_eq!(word_back(&t, 15), 12);
        assert_eq!(word_back(&t, 12), 8);
        assert_eq!(word_back(&t, 3), 0);
        assert_eq!(word_back(&t, 0), 0);
    }
}
