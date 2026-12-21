//! A window in a few lines, as Manifold's summary has a block: what a
//! session's sketch says in each tile (`sketch`), on the sidebar's
//! preview and on ctrl-tab's cards alike. Each kind of window says what
//! is worth knowing of it at a glance -- a terminal its last command and
//! how it ended, a conversation what was last asked and what its agent
//! says of itself, a file where it is scrolled to, a directory how much
//! is in it, an errors window its last lines -- and any window whose
//! program or tool says how its work stands says that too, so a tool
//! that reports its status has a card for nothing. From the session's
//! replica alone: a window not on screen, in a session not shown, has
//! one all the same. Nothing here draws; every string is one line, and
//! no longer than its bound.

use apex_core::status::State;
use apex_core::{Body, FaceRef, Node, Source, Text, WinKind, WindowId};

use crate::sidebar::{age, names_of, shortened};

/// The most a title, a place, a line and a note hold, in characters; and
/// the most lines.
pub const TITLE: usize = 60;
pub const PLACE: usize = 60;
pub const LINE: usize = 96;
pub const NOTE: usize = 48;
pub const LINES: usize = 8;
/// The lines a small tile shows of them (the walk's cards, the
/// sidebar's preview); a large one, with the room, shows them all.
pub const GLANCE: usize = 3;
/// How far into a text a summary looks for lines with something on them.
const SCAN: usize = 60;

/// What a window is, by its icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Dir,
    Term,
    Errors,
    Page,
    /// A text with an input strip under it: an agent's conversation.
    Agent,
    /// A file shown as itself: a PDF, an image.
    Media,
    /// What commands run from a directory said: its Output.
    Output,
}

impl Kind {
    /// Its icon's name in `icons::ICONS`.
    pub fn icon(self) -> &'static str {
        match self {
            Kind::Text => "kind:text",
            Kind::Dir => "kind:dir",
            Kind::Term => "kind:term",
            Kind::Errors => "kind:errors",
            Kind::Page => "kind:page",
            Kind::Agent => "kind:agent",
            Kind::Media => "kind:media",
            Kind::Output => "kind:output",
        }
    }

    /// Its icon made solid, for a window of this kind with changes not
    /// written (the sidebar's rows): the same drawing filled, so the row
    /// still says what the window is. A page's is its outline: it has
    /// nothing to write, and no solid drawing.
    pub fn icon_modified(self) -> &'static str {
        match self {
            Kind::Text => "kind:text/fill",
            Kind::Dir => "kind:dir/fill",
            Kind::Term => "kind:term/fill",
            Kind::Errors => "kind:errors/fill",
            Kind::Page => "kind:page",
            Kind::Agent => "kind:agent/fill",
            Kind::Media => "kind:media/fill",
            Kind::Output => "kind:output/fill",
        }
    }
}

/// What kind of window `w` is, by its icon: the kind of what it shows.
pub fn kind(node: &Node, w: WindowId) -> Kind {
    kind_of(node, node.shown(w))
}

/// What kind of body `w` is.
pub fn kind_of(node: &Node, w: FaceRef) -> Kind {
    let Some(win) = node.pane(w) else { return Kind::Text };
    match win.body {
        Body::Term(_) => Kind::Term,
        // (the conversation is a face of text on its agent's terminal,
        // drawn as a document; a page with a strip is one too)
        Body::Text(_) | Body::Page(Source::Buffer(_)) if win.input.is_some() => Kind::Agent,
        Body::Page(_) => Kind::Page,
        // (what was run from a directory, though it has an outline of
        // commands as a shell's has)
        Body::Text(_) if node.kind_of(w) == WinKind::Output => Kind::Output,
        // (a text with an outline of commands is a shell's transcript: win's)
        Body::Text(_) if last_run(node, w).is_some() => Kind::Term,
        Body::Text(_) if node.is_bytes(w) || node.is_picture(w) => Kind::Media,
        Body::Text(_) => kind_as(node.kind_of(w)),
    }
}

/// What a text of kind `k` is, by its icon.
pub fn kind_as(k: WinKind) -> Kind {
    match k {
        WinKind::Dir => Kind::Dir,
        WinKind::Errors => Kind::Errors,
        WinKind::Term => Kind::Term,
        WinKind::Page => Kind::Page,
        WinKind::File => Kind::Text,
        WinKind::Media => Kind::Media,
        // (a transcript of what was run, as win's is, but no shell:
        // nothing is typed to it)
        WinKind::Output => Kind::Output,
    }
}

/// How what a summary says stands, for the ink and the mark it is drawn
/// with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Plain,
    Running,
    Done,
    Failed,
    /// It waits on the user.
    Attention,
}

/// A window in a few lines.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub title: String,
    /// Where it is: a folder, a site.
    pub place: Option<String>,
    /// What it holds, `LINES` of it at most.
    pub lines: Vec<String>,
    /// Its state, or how its last work went: "modified", "running 12s",
    /// "failed after 3.0s (exit 2)", its status's message.
    pub note: Option<String>,
    pub tone: Tone,
    /// How far along its work says it is, in percent.
    pub progress: Option<u8>,
    /// Its lines are code -- a command, a file's text -- and set in the
    /// fixed face.
    pub code: bool,
    /// What it waits on, when its status says (`Tone::Attention`): which
    /// of the status's icons marks it.
    pub asks: Option<apex_core::status::Kind>,
    /// Its lines are the end of what it holds (an errors window's last):
    /// with room for fewer, the last of them are the ones shown.
    pub tail: bool,
}

impl Summary {
    /// Nothing to say past its name: its tile keeps its icon.
    pub fn is_blank(&self) -> bool {
        self.lines.is_empty() && self.note.is_none()
    }

    /// The `n` of its lines to show where not all fit: the first, or
    /// for what is read from its end, the last.
    pub fn shown(&self, n: usize) -> &[String] {
        let n = n.min(self.lines.len());
        if self.tail { &self.lines[self.lines.len() - n..] } else { &self.lines[..n] }
    }
}

/// How a text starts: the first of its lines with anything on it, of
/// its first twenty, as one line (`one_line`). What text of no name is
/// told from other such text by.
pub fn start_of(text: &apex_core::text::Text) -> Option<String> {
    (0..text.line_count().min(20)).map(|n| one_line(&text.line(n), LINE)).find(|l| !l.is_empty())
}

/// `text` as one line no longer than `n` characters: its runs of blanks
/// and line ends each a space, what does not print left out, an ellipsis
/// ending it when it is cut.
pub fn one_line(text: &str, n: usize) -> String {
    let mut out = String::new();
    // (no further into a long text than could show)
    for word in text.split(|c: char| c.is_whitespace() || c.is_control() || c == '\u{200b}').filter(|w| !w.is_empty()) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
        if out.chars().count() > n {
            break;
        }
    }
    shortened(&out, n)
}

/// A line of markdown as its words alone: the marks that open it (a
/// heading's, a list's, a quote's) and those in it (emphasis, code, a
/// link's address) gone.
pub fn plain(line: &str) -> String {
    let mut t = line.trim();
    loop {
        let rest = t.trim_start_matches('#');
        let next = if rest.len() < t.len() && rest.starts_with(' ') {
            rest
        } else if let Some(r) = ["> ", "- ", "* ", "+ "].iter().find_map(|m| t.strip_prefix(m)) {
            r
        } else {
            break;
        };
        t = next.trim_start();
    }
    let cs: Vec<char> = t.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < cs.len() {
        match cs[i] {
            '\\' if cs.get(i + 1).is_some_and(|c| c.is_ascii_punctuation()) => {
                out.push(cs[i + 1]);
                i += 1;
            }
            '*' | '`' | '\u{200b}' => {}
            '~' if cs.get(i + 1) == Some(&'~') => i += 1,
            '!' if cs.get(i + 1) == Some(&'[') => {}
            // a link: its words, not where it goes
            '[' => match link(&cs[i..]) {
                Some((words, len)) => {
                    out.push_str(&plain(&words));
                    i += len - 1;
                }
                None => out.push('['),
            },
            c => out.push(c),
        }
        i += 1;
    }
    out
}

/// The link `cs` begins with, `[words](address)`: its words, and how
/// many characters all of it is.
fn link(cs: &[char]) -> Option<(String, usize)> {
    let close = cs.iter().position(|&c| c == ']')?;
    if cs.get(close + 1) != Some(&'(') {
        return None;
    }
    let end = close + 1 + cs[close + 1..].iter().position(|&c| c == ')')?;
    Some((cs[1..close].iter().collect(), end + 1))
}

/// The milliseconds since the epoch, as a prompt mark's clock counts.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Window `w` of `node`'s session in a few lines, as it is now.
pub fn summary(node: &Node, w: WindowId) -> Summary {
    summary_at(node, w, now_ms())
}

/// `summary` as it would be said at `now_ms`: what the window shows,
/// and what its work says of itself.
pub fn summary_at(node: &Node, w: WindowId, now_ms: u64) -> Summary {
    let mut s = body(node, node.shown(w), now_ms);
    said(node, w, now_ms / 1000, &mut s);
    s
}

/// Body `at` as its window's card has it while it shows: what it says
/// for itself, or, a face with nothing of its own to show (a preview,
/// a page), what the body under it says, under the face's name.
fn body(node: &Node, at: FaceRef, now_ms: u64) -> Summary {
    let mut s = own(node, at, now_ms);
    if s.lines.is_empty() {
        if let Some(under) = node.under(at) {
            let under = body(node, under, now_ms);
            s.lines = under.lines;
            s.code = under.code;
            s.place = s.place.or(under.place);
            if s.note.is_none() {
                (s.note, s.tone, s.progress, s.asks) = (under.note, under.tone, under.progress, under.asks);
            }
        }
    }
    s
}

/// What body `w` says for itself, by its kind.
fn own(node: &Node, w: FaceRef, now_ms: u64) -> Summary {
    let (title, place) = names_of(node, w);
    let mut s = Summary { title: one_line(&title, TITLE), place: Some(one_line(&place, PLACE)).filter(|p| !p.is_empty()), ..Default::default() };
    let Some(win) = node.pane(w) else { return s };
    let text = win.body_buffer().and_then(|b| node.state.buffer(b).ok()).map(|b| &b.text);
    match (kind_of(node, w), text) {
        (Kind::Term | Kind::Output, Some(text)) if matches!(win.body, Body::Text(_)) => transcript(node, w, text, now_ms, &mut s),
        (Kind::Term, _) => terminal(node, w, win.body, now_ms, &mut s),
        (Kind::Agent, Some(text)) => {
            let (asked, answered) = last_exchange(&text.to_string());
            s.lines.extend(asked.into_iter().chain(answered).map(|l| one_line(&plain(&l), LINE)).filter(|l| !l.is_empty()));
        }
        (Kind::Dir, Some(text)) => {
            // (its names, however its columns lay them out)
            let names: Vec<String> = apex_core::listing::names(&text.to_string()).lines().map(String::from).collect();
            s.note = Some(match names.len() {
                0 => "empty".to_string(),
                1 => "1 entry".to_string(),
                n => format!("{n} entries"),
            });
            s.lines = names.into_iter().take(LINES).collect();
            s.code = true;
        }
        (Kind::Errors, Some(text)) => {
            // what it said last
            let n = text.line_count();
            let mut last: Vec<String> = (n.saturating_sub(SCAN)..n).rev().map(|n| line_of(text, n)).filter(|l| !l.is_empty()).take(LINES).collect();
            last.reverse();
            s.lines = last;
            s.code = true;
            s.tail = true;
        }
        (Kind::Text, Some(text)) => {
            if node.unsaved_of(w) {
                s.note = Some("modified".to_string());
            }
            // where it is scrolled to, not its first line: what is on
            // its screen
            let origin = win.body_buffer().and_then(|b| node.state.buffer(b).ok()).and_then(|b| b.views.get(&w.view())).map_or(0, |v| v.origin);
            let first = text.line_of(origin);
            let prose = win.doc || [".md", ".markdown"].iter().any(|e| node.path_of(w).ends_with(e));
            let shown = (first..text.line_count().min(first + SCAN)).map(|n| line_of(text, n));
            s.lines = if prose {
                shown.filter(|l| !l.starts_with("```") && !l.starts_with(":::")).map(|l| one_line(&plain(&l), LINE)).filter(|l| !l.is_empty()).take(LINES).collect()
            } else {
                shown.filter(|l| !l.is_empty()).take(LINES).collect()
            };
            s.code = !prose;
        }
        (Kind::Page, _) if win.body == Body::Page(Source::Url) => {
            // its site; its name the page's own, where it has one (its
            // label, or what the window showing it knows: `Summary::
            // title`), else its address's last step
            if let Some(site) = site(&win.path) {
                s.place = Some(one_line(&site, PLACE));
            }
        }
        _ => {}
    }
    s
}

/// Line `n` of `text`, made one line of a summary.
fn line_of(text: &Text, n: usize) -> String {
    let Some((a, b)) = text.line_range(n) else { return String::new() };
    // (a line a megabyte long is not read to its end)
    one_line(&text.slice(a, b.min(a + 4 * LINE)), LINE)
}

/// The site an address is at: its host. None for a file's, or what is
/// no address.
pub(crate) fn site(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    if matches!(scheme, "file" | "apexfile") {
        return None;
    }
    Some(rest.split(['/', '?', '#']).next().unwrap_or("").to_string()).filter(|h| !h.is_empty())
}

/// A command run in a shell, as a terminal's prompt mark or a
/// transcript's outline says it: what was run, when it began and ended
/// (the server's clock, ms), how it exited, and whether it is over.
struct Run<'a> {
    cmd: Option<&'a str>,
    started: Option<u64>,
    ended: Option<u64>,
    exit: Option<i32>,
    over: bool,
}

/// What a card says of the last command run: its line, and how it ended
/// -- still running and for how long (`alive`: its shell is), done, or
/// failed and with what status.
fn ran(run: &Run, alive: bool, now_ms: u64, s: &mut Summary) {
    s.code = true;
    s.lines.extend(run.cmd.map(|c| one_line(c, LINE)).filter(|c| !c.is_empty()));
    let took = |to: u64| run.started.map(|from| apex_server::took(to.saturating_sub(from)));
    match (run.over, run.exit) {
        (false, _) if alive => {
            s.tone = Tone::Running;
            s.note = Some(took(now_ms).map_or("running".to_string(), |d| format!("running {d}")));
        }
        (false, _) => {}
        (true, Some(x)) if x != 0 => {
            s.tone = Tone::Failed;
            s.note = Some(match run.ended.and_then(took) {
                Some(d) => format!("failed after {d} (exit {x})"),
                None => format!("failed (exit {x})"),
            });
        }
        (true, _) => {
            s.tone = Tone::Done;
            s.note = run.ended.and_then(took).map(|d| format!("took {d}"));
        }
    }
}

/// The last command of body `w`: the last entry of its outline
/// (`Node::outline`) that is one -- any of a terminal's, whose entries
/// are its commands; in a text (a shell's transcript, win's), one that
/// says when it began. An outline of commands is what says a text is a
/// transcript.
fn last_run(node: &Node, w: FaceRef) -> Option<apex_core::OutlineItem> {
    let term = matches!(node.pane(w)?.body, Body::Term(_));
    node.outline(w)?.into_iter().rev().find(|i| term || i.started.is_some())
}

/// A shell's transcript (win's), as a terminal: its last command and
/// how it ended; with none that says what it was, its last line.
fn transcript(node: &Node, w: FaceRef, text: &Text, now_ms: u64, s: &mut Summary) {
    s.code = true;
    if let Some(i) = last_run(node, w) {
        let run = Run { cmd: Some(&i.title), started: i.started, ended: i.ended, exit: i.exit, over: i.ended.is_some() || i.exit.is_some() };
        ran(&run, true, now_ms, s);
    }
    if s.lines.is_empty() {
        s.lines.extend((0..text.line_count()).rev().map(|n| line_of(text, n)).find(|l| !l.is_empty()));
    }
}

/// A terminal: the last command its shell marked (OSC 133) and how it
/// ended -- still running and for how long, done, or failed and with
/// what status. A shell that marks nothing: the last row with anything
/// on it.
fn terminal(node: &Node, w: FaceRef, body: Body, now_ms: u64, s: &mut Summary) {
    let Body::Term(t) = body else { return };
    let Some(term) = node.state.terms.get(&t) else { return };
    s.code = true;
    if let Some(m) = last_run(node, w) {
        let run = Run { cmd: Some(m.title.as_str()).filter(|c| !c.is_empty()), started: m.started, ended: m.ended, exit: m.exit, over: m.ended.is_some() || m.output.is_some_and(|o| o.1.is_some()) || m.exit.is_some() };
        ran(&run, term.exit.is_none(), now_ms, s);
        if s.tone == Tone::Running {
            s.progress = term.progress.filter(|_| term.working);
        }
    }
    if s.lines.is_empty() {
        let row = term.grid.iter().rev().map(|r| r.iter().map(|c| c.ch).collect::<String>()).map(|r| one_line(&r, LINE)).find(|r| !r.is_empty());
        s.lines.extend(row);
    }
    if let Some(x) = term.exit {
        s.note = Some(if x == 0 { "its shell ended".to_string() } else { format!("its shell ended (exit {x})") });
    }
}

/// The last thing asked in a conversation (its last `:::prompt`
/// container's text) and the last line of what was answered after it,
/// what the agent did on the way and said aside (the other containers)
/// left out.
pub fn last_exchange(md: &str) -> (Option<String>, Option<String>) {
    let (mut asked, mut answered): (Option<String>, Option<String>) = (None, None);
    let mut inside: Option<bool> = None;
    for line in md.lines() {
        let t = line.trim();
        match inside {
            Some(_) if t == ":::" => inside = None,
            Some(true) => {
                let a = asked.get_or_insert_with(String::new);
                a.push(' ');
                a.push_str(t);
            }
            Some(false) => {}
            None if t.starts_with(":::") => {
                let prompt = t[3..].split_whitespace().next() == Some("prompt");
                if prompt {
                    (asked, answered) = (Some(String::new()), None);
                }
                inside = Some(prompt);
            }
            None if t.is_empty() || t.starts_with("```") => {}
            None => answered = Some(t.to_string()),
        }
    }
    (asked.filter(|a| !a.trim().is_empty()), answered)
}

/// What the work in window `w` says of itself (`Node::window_status`:
/// the most pressing of its bodies'), over whatever its kind said: its message the note,
/// its state the tone, and for one that asks for the user, how long it
/// has.
fn said(node: &Node, w: WindowId, now_secs: u64, s: &mut Summary) {
    let Some(st) = node.window_status(w) else { return };
    s.tone = match st.state {
        State::Idle => s.tone,
        State::Working => Tone::Running,
        State::Done => Tone::Done,
        State::Blocked => Tone::Attention,
        State::Error => Tone::Failed,
    };
    if st.state != State::Idle {
        s.asks = st.kind.filter(|_| st.state == State::Blocked);
        s.progress = st.progress.filter(|_| matches!(st.state, State::Working | State::Blocked));
    }
    let Some(text) = st.text() else { return };
    let stood = Some(age(st.since, now_secs)).filter(|a| crate::activity::asks(st.state) && a != "now" && st.since > 0);
    s.note = Some(match stood {
        Some(a) => format!("{} · {a}", one_line(&text, NOTE - a.chars().count() - 3)),
        None => one_line(&text, NOTE),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_core::state::WindowStatus;
    use apex_core::state::Term;
    use apex_core::{AttachmentKind, Cell, ColumnId, Log, PromptMark, Rect, Shard, TermId, ViewId, SERVER};

    const NOW: u64 = 1_700_000_000_000;

    fn session() -> (Log, Node, ColumnId) {
        let mut log = Log::new();
        let (a, _) = log.attach(AttachmentKind::Ui, "ui");
        let mut node = Node::new(a);
        node.catch_up(&log).unwrap();
        let col = node.init_session(&mut log).unwrap();
        node.resize_layout(&mut log, Rect::new(0, 0, 1000, 600)).unwrap();
        (log, node, col)
    }

    /// A terminal in `/tmp/proj/` whose shell has marked `marks`. (Its
    /// shard is its server's to write: its state is put here as the
    /// server's entries would leave it.)
    fn term(log: &mut Log, node: &mut Node, col: ColumnId, marks: Vec<PromptMark>) -> WindowId {
        let t = TermId(node.state.terms.len() as u64 + 1);
        node.create_shard(log, Shard::Term(t)).unwrap();
        let blank = Cell { ch: ' ', fg: 0, bg: 0, flags: 0, link: 0 };
        node.state.terms.insert(t, Term { cols: 20, rows: 4, grid: vec![vec![blank; 20]; 4], links: Vec::new(), cursor: (0, 0), cursor_visible: true, exit: None, top: 0, total: 4, working: false, progress: None, marks, hits: None, alt: false, status: Vec::new(), resume: None });
        node.open_term_window(log, col, "/tmp/proj/", Some("zsh".into()), t).unwrap()
    }

    fn mark(cmd: &str, started: u64, ended: Option<u64>, exit: Option<i32>) -> PromptMark {
        PromptMark { prompt: 0, output: Some(1), end: ended.map(|_| 2), exit, cmd: Some(cmd.to_string()), started: Some(started), ended, seq: 0 }
    }

    fn status(state: State, kind: Option<apex_core::status::Kind>, msg: &str, since: u64) -> WindowStatus {
        WindowStatus { state, kind, progress: None, msg: Some(msg.to_string()).filter(|m| !m.is_empty()), by: SERVER, since }
    }

    /// Every string a summary holds is one line, and within its bound.
    fn bounded(s: &Summary) {
        let fits = |t: &str, n: usize| !t.contains(['\n', '\t', '\r']) && t.chars().count() <= n;
        assert!(fits(&s.title, TITLE), "{s:?}");
        assert!(s.place.as_deref().is_none_or(|p| fits(p, PLACE)), "{s:?}");
        assert!(s.note.as_deref().is_none_or(|n| fits(n, NOTE)), "{s:?}");
        assert!(s.lines.len() <= LINES && s.lines.iter().all(|l| fits(l, LINE) && !l.is_empty()), "{s:?}");
    }

    #[test]
    fn a_text_starts_with_its_first_line_that_says_anything() {
        let of = |t: &str| start_of(&apex_core::text::Text::from(t));
        assert_eq!(of("\n  \n\tbuy   milk\nand eggs\n").as_deref(), Some("buy milk"));
        assert_eq!(of("").as_deref(), None);
        assert_eq!(of(" \n\n").as_deref(), None);
        // no further down than its first twenty lines
        assert_eq!(of(&format!("{}late", "\n".repeat(20))).as_deref(), None);
        assert_eq!(of(&format!("{}soon", "\n".repeat(19))).as_deref(), Some("soon"));
    }

    #[test]
    fn a_terminal_says_its_last_command_and_how_it_ended() {
        let (mut log, mut node, col) = session();
        // still running: for how long
        let w = term(&mut log, &mut node, col, vec![mark("ls", NOW - 90_000, Some(NOW - 89_000), Some(0)), mark("cargo test -p apex-client", NOW - 12_000, None, None), PromptMark { prompt: 9, output: None, end: None, exit: None, cmd: None, started: None, ended: None, seq: 0 }]);
        let s = summary_at(&node, w, NOW);
        assert_eq!((s.title.as_str(), s.place.as_deref()), ("zsh", Some("/tmp/proj/")));
        assert_eq!((s.lines.clone(), s.code), (vec!["cargo test -p apex-client".to_string()], true));
        assert_eq!((s.tone, s.note.as_deref()), (Tone::Running, Some("running 12s")));
        bounded(&s);
        // ended well
        let w = term(&mut log, &mut node, col, vec![mark("make", NOW - 60_000, Some(NOW - 57_900), Some(0))]);
        let s = summary_at(&node, w, NOW);
        assert_eq!((s.lines.clone(), s.tone, s.note.as_deref()), (vec!["make".to_string()], Tone::Done, Some("took 2.1s")));
        // and badly: with what status
        let w = term(&mut log, &mut node, col, vec![mark("make  test\n", NOW - 60_000, Some(NOW - 55_000), Some(2))]);
        let s = summary_at(&node, w, NOW);
        assert_eq!((s.lines.clone(), s.tone, s.note.as_deref()), (vec!["make test".to_string()], Tone::Failed, Some("failed after 5.0s (exit 2)")));
        bounded(&s);
    }

    #[test]
    fn a_shells_transcript_in_a_text_window_is_carded_as_a_terminal_is() {
        let (mut log, mut node, col) = session();
        let w = node.new_window(&mut log, col, "/tmp/proj/", "% make test\nboom\n% ").unwrap();
        let b = node.state.window(w).unwrap().body_buffer().unwrap();
        let item = |title: &str, at, started, ended, exit| apex_core::OutlineItem { level: 1, title: title.to_string(), at, started: Some(started), ended, exit, output: None, of: None, end: None, id: None, crop: Default::default() };
        // (win's outline: each command at its prompt, and how it ran)
        let mut items = vec![item("ls", 0, NOW - 90_000, Some(NOW - 89_000), Some(0)), item("make test", 0, NOW - 60_000, Some(NOW - 55_000), Some(2))];
        node.set_outline(&mut log, b, SERVER, Some(items.clone())).unwrap();
        assert_eq!(kind(&node, w), Kind::Term);
        let s = summary_at(&node, w, NOW);
        assert_eq!((s.lines.clone(), s.tone, s.note.as_deref(), s.code), (vec!["make test".to_string()], Tone::Failed, Some("failed after 5.0s (exit 2)"), true));
        // a directory's Output is carded so too, and has its own icon:
        // it is what was run, and no shell to type to
        let out = node.new_window_as(&mut log, col, "/tmp/proj/", "% make test\nboom\n", &apex_core::node::Spec { kind: WinKind::Output, scratch: true, ..Default::default() }).unwrap();
        assert_eq!((kind(&node, out), Kind::Output.icon()), (Kind::Output, "kind:output"));
        node.set_outline(&mut log, node.state.window(out).unwrap().body_buffer().unwrap(), SERVER, Some(items.clone())).unwrap();
        assert_eq!(kind(&node, out), Kind::Output);
        let s = summary_at(&node, out, NOW);
        assert_eq!((s.lines.clone(), s.tone, s.code), (vec!["make test".to_string()], Tone::Failed, true));
        // one still going
        items.push(apex_core::OutlineItem { level: 1, title: "sleep 100".into(), at: 0, started: Some(NOW - 12_000), ended: None, exit: None, output: None, of: None, end: None, id: None, crop: Default::default() });
        node.set_outline(&mut log, b, SERVER, Some(items)).unwrap();
        let s = summary_at(&node, w, NOW);
        assert_eq!((s.lines.clone(), s.tone, s.note.as_deref()), (vec!["sleep 100".to_string()], Tone::Running, Some("running 12s")));
        bounded(&s);
    }

    #[test]
    fn a_terminal_whose_shell_marks_nothing_says_its_last_row() {
        let (mut log, mut node, col) = session();
        let w = term(&mut log, &mut node, col, Vec::new());
        let Body::Term(t) = node.state.window(w).unwrap().body else { panic!() };
        let row = |s: &str| -> Vec<Cell> { format!("{s:20}").chars().map(|ch| Cell { ch, fg: 0, bg: 0, flags: 0, link: 0 }).collect() };
        node.state.terms.get_mut(&t).unwrap().grid = vec![row("$ ls"), row("a.rs  b.rs"), row(""), row("")];
        let s = summary_at(&node, w, NOW);
        assert_eq!((s.lines.clone(), s.tone, s.note.clone()), (vec!["a.rs b.rs".to_string()], Tone::Plain, None));
    }

    #[test]
    fn a_program_that_says_its_status_has_it_on_its_card() {
        let (mut log, mut node, col) = session();
        let w = term(&mut log, &mut node, col, vec![mark("claude", NOW - 600_000, None, None)]);
        // working, and how far along
        let mut st = status(State::Working, None, "Reading the build's\noutput", NOW / 1000);
        st.progress = Some(40);
        node.set_window_status(&mut log, w, Some(st)).unwrap();
        let s = summary_at(&node, w, NOW);
        assert_eq!((s.tone, s.note.as_deref(), s.progress), (Tone::Running, Some("Reading the build's output"), Some(40)));
        assert_eq!(s.lines, vec!["claude".to_string()]);
        // blocked: it waits on the user, on what, and since when
        node.set_window_status(&mut log, w, Some(status(State::Blocked, Some(apex_core::status::Kind::Permission), "Wants to run make", NOW / 1000 - 240))).unwrap();
        let s = summary_at(&node, w, NOW);
        assert_eq!((s.tone, s.note.as_deref(), s.asks), (Tone::Attention, Some("Wants to run make · 4m"), Some(apex_core::status::Kind::Permission)));
        // failed, with no message: its state's word
        node.set_window_status(&mut log, w, Some(status(State::Error, None, "", NOW / 1000))).unwrap();
        let s = summary_at(&node, w, NOW);
        assert_eq!(s.tone, Tone::Failed);
        assert!(s.note.is_some());
        bounded(&s);
    }

    /// (What ⌘W and a tag's × run, `Acme::menu_command` and
    /// `Acme::ctx_of`, here for the session this module's tests make.)
    #[test]
    fn del_closes_the_window_and_its_faces_wherever_it_is_run_and_a_face_goes_alone_by_name() {
        let (mut log, mut node, col) = session();
        let w = node.new_window(&mut log, col, "/tmp/proj/a.md", "# a\n").unwrap();
        let plain = node.new_window(&mut log, col, "/tmp/proj/b.rs", "").unwrap();
        let by = node.attachment;
        let b1 = node.create_buffer_as(&mut log, "/tmp/proj/+one", "", None, WinKind::File, true).unwrap();
        let one = node.face_text(&mut log, w, "one", b1, by).unwrap();
        let b2 = node.create_buffer_as(&mut log, "/tmp/proj/+two", "", None, WinKind::File, true).unwrap();
        let two = node.face_text(&mut log, w, "two", b2, by).unwrap();
        // one window, whatever is on it: a word run in it is run in the
        // face that shows, and the key that closes names the window
        assert_eq!((one.window, two.window, node.shown(w)), (w, w, two));
        assert_eq!((node.ctx_of(w), node.ctx_of(plain)), (two.ctx(), apex_core::ExecCtx::Window(plain)));
        // the face that shows taken away (its × in the tag), and what
        // was under it shows; the tag names the window through it all
        assert_eq!(node.named_by(w), FaceRef::body(w));
        node.take_face(&mut log, two).unwrap();
        assert_eq!((node.shown(w), node.under(one)), (one, Some(FaceRef::body(w))));
        // Del, run in the face that shows as anywhere, closes the window,
        // all of it
        node.exec(&mut log, node.ctx_of(w), "Del").unwrap();
        assert!(node.state.window(w).is_err() && node.pane(one).is_none());
        assert!(node.state.window(plain).is_ok());
    }

    #[test]
    fn a_conversation_says_what_was_last_asked_and_how_its_agent_stands() {
        let (mut log, mut node, col) = session();
        let w = term(&mut log, &mut node, col, vec![mark("claude", NOW - 600_000, None, None)]);
        let md = ":::prompt\nwhat is in hosts?\n:::\n\nIt names **localhost**.\n\n:::prompt\nfix the `build`,\nthen \\*test\\*\n:::\n\n:::fold Read 2 files\n- Read: Makefile\n:::\n\n:::aside\nLet me look.\n:::\n\nFixed: [make](https://example.com/make) passes.\n";
        let b = node.create_buffer_as(&mut log, "/tmp/proj/+claude", md, None, WinKind::File, true).unwrap();
        let by = node.attachment;
        // (a face on the terminal's window: one window, its card what it
        // shows, its status the terminal's under it)
        let face = node.face_text(&mut log, w, "conversation", b, by).unwrap();
        node.set_window_label(&mut log, face, Some("claude: fix the build")).unwrap();
        node.set_input(&mut log, face, Some("")).unwrap();
        assert_eq!((kind(&node, w), kind_of(&node, FaceRef::body(w))), (Kind::Agent, Kind::Term));
        // working
        node.set_window_status(&mut log, w, Some(status(State::Working, None, "Running make", NOW / 1000))).unwrap();
        let s = summary_at(&node, w, NOW);
        assert_eq!(s.title, "claude: fix the build");
        assert_eq!(s.lines, vec!["fix the build, then *test*".to_string(), "Fixed: make passes.".to_string()]);
        assert_eq!((s.tone, s.note.as_deref(), s.code), (Tone::Running, Some("Running make"), false));
        bounded(&s);
        // blocked on a question
        node.set_window_status(&mut log, w, Some(status(State::Blocked, Some(apex_core::status::Kind::Question), "Which target?", NOW / 1000))).unwrap();
        let s = summary_at(&node, w, NOW);
        assert_eq!((s.tone, s.note.as_deref(), s.asks), (Tone::Attention, Some("Which target?"), Some(apex_core::status::Kind::Question)));
        // done
        node.set_window_status(&mut log, w, Some(status(State::Done, None, "", NOW / 1000))).unwrap();
        assert_eq!(summary_at(&node, w, NOW).tone, Tone::Done);
        // the face taken away: the card is the terminal's own again
        node.take_face(&mut log, face).unwrap();
        let s = summary_at(&node, w, NOW);
        assert_eq!((kind(&node, w), s.lines.clone(), s.tone), (Kind::Term, vec!["claude".to_string()], Tone::Done));
    }

    #[test]
    fn a_conversation_with_nothing_asked_says_what_is_under_it() {
        let (mut log, mut node, col) = session();
        let w = term(&mut log, &mut node, col, vec![mark("claude --resume", NOW - 5_000, None, None)]);
        let b = node.create_buffer_as(&mut log, "/tmp/proj/+claude", ":::aside\nNothing asked yet: what you write below is its first prompt.\n:::\n", None, WinKind::File, true).unwrap();
        let by = node.attachment;
        let face = node.face_text(&mut log, w, "conversation", b, by).unwrap();
        node.set_window_label(&mut log, face, Some("claude")).unwrap();
        node.set_input(&mut log, face, Some("")).unwrap();
        let s = summary_at(&node, w, NOW);
        assert_eq!((s.title.as_str(), s.lines.clone(), s.code, s.tone), ("claude", vec!["claude --resume".to_string()], true, Tone::Running));
    }

    #[test]
    fn a_file_says_where_it_is_scrolled_to_and_that_it_is_modified() {
        let (mut log, mut node, col) = session();
        let text = "use std::fmt;\n\n\nfn main() {\n\tlet x = 1;\n\n    println!(\"{x}\");\n}\n";
        let w = node.new_window(&mut log, col, "/tmp/proj/src/main.rs", text).unwrap();
        let s = summary_at(&node, w, NOW);
        assert_eq!((s.title.as_str(), s.place.as_deref(), s.note.clone(), s.code), ("main.rs", Some("/tmp/proj/src/"), None, true));
        assert_eq!(s.shown(GLANCE), ["use std::fmt;", "fn main() {", "let x = 1;"]);
        assert_eq!(s.lines.len(), 5, "all it holds, for a tile with the room");
        // scrolled: what is at its top now; typed in: modified
        node.set_origin(&mut log, ViewId::Body(w), text.find("fn main").unwrap()).unwrap();
        let b = node.state.window(w).unwrap().body_buffer().unwrap();
        node.insert_text(&mut log, b, text.chars().count(), "// more\n").unwrap();
        let s = summary_at(&node, w, NOW);
        assert_eq!(s.shown(GLANCE), ["fn main() {", "let x = 1;", "println!(\"{x}\");"]);
        assert_eq!((s.note.as_deref(), s.tone), (Some("modified"), Tone::Plain));
        bounded(&s);
    }

    #[test]
    fn a_markdown_files_lines_are_its_words() {
        let (mut log, mut node, col) = session();
        let w = node.new_window(&mut log, col, "/tmp/proj/notes.md", "# The *plan*\n\n```sh\n- [ ] ship `it`\n> see [the wiki](docs/wiki.md)\n").unwrap();
        let s = summary_at(&node, w, NOW);
        assert_eq!((s.lines.clone(), s.code), (vec!["The plan".to_string(), "[ ] ship it".to_string(), "see the wiki".to_string()], false));
    }

    #[test]
    fn a_directory_says_how_much_is_in_it_and_an_errors_window_its_last_lines() {
        let (mut log, mut node, col) = session();
        let dir = apex_core::node::Spec { kind: WinKind::Dir, ..Default::default() };
        let w = node.new_window_as(&mut log, col, "/tmp/proj/", "Cargo.toml\nREADME.md\nsrc/\ntarget/\n", &dir).unwrap();
        let s = summary_at(&node, w, NOW);
        assert_eq!((s.title.as_str(), s.place.as_deref(), s.note.as_deref()), ("proj/", Some("/tmp/"), Some("4 entries")));
        assert_eq!((s.shown(GLANCE), s.lines.len()), (&["Cargo.toml".to_string(), "README.md".to_string(), "src/".to_string()][..], 4));
        bounded(&s);
        let errors = apex_core::node::Spec { kind: WinKind::Errors, ..Default::default() };
        let w = node.new_window_as(&mut log, col, "/tmp/proj/+Errors", "one\ntwo\n\nthree\nmake: *** [all] Error 1\n\n", &errors).unwrap();
        let s = summary_at(&node, w, NOW);
        // (read from its end: with room for fewer, the last of them)
        assert_eq!((s.title.as_str(), s.shown(GLANCE).to_vec(), s.tone), ("Errors", vec!["two".to_string(), "three".to_string(), "make: *** [all] Error 1".to_string()], Tone::Plain));
        assert_eq!((s.lines.len(), s.shown(1)), (4, &["make: *** [all] Error 1".to_string()][..]));
        // failed only when its status says so
        node.set_window_status(&mut log, w, Some(status(State::Error, None, "make failed", NOW / 1000))).unwrap();
        let s = summary_at(&node, w, NOW);
        assert_eq!((s.tone, s.note.as_deref()), (Tone::Failed, Some("make failed")));
    }

    #[test]
    fn a_page_says_its_site_and_a_preview_what_is_under_it() {
        let (mut log, mut node, col) = session();
        let w = node.open_web_window(&mut log, col, "https://doc.rust-lang.org/std/vec/struct.Vec.html?x=1").unwrap();
        let s = summary_at(&node, w, NOW);
        assert_eq!((s.title.as_str(), s.place.as_deref(), s.is_blank()), ("struct.Vec.html?x=1", Some("doc.rust-lang.org"), true));
        node.set_window_label(&mut log, w, Some("Vec in std::vec")).unwrap();
        assert_eq!(summary_at(&node, w, NOW).title, "Vec in std::vec");
        // a preview over its file: the file's lines, the preview's name
        let file = node.new_window(&mut log, col, "/tmp/proj/notes.md", "# Notes\n\nShip it.\n").unwrap();
        let page = apex_core::NewPage { content: apex_core::NewContent::Html { name: "/tmp/proj/notes.md".into(), text: "<h1>Notes</h1>".into() }, via: Default::default(), base: String::new(), label: None };
        let by = node.attachment;
        node.face_page(&mut log, file, "preview", page, by).unwrap();
        let s = summary_at(&node, file, NOW);
        assert_eq!((s.title.as_str(), s.lines.clone()), ("notes.md preview", vec!["Notes".to_string(), "Ship it.".to_string()]));
    }

    #[test]
    fn every_string_is_one_line_and_bounded() {
        assert_eq!(one_line("  a\tb\r\n\n c \u{1b}[0m ", 40), "a b c [0m");
        assert_eq!(one_line(&"word ".repeat(100), 12), "word word w…");
        assert_eq!(one_line("", 12), "");
        let (mut log, mut node, col) = session();
        let long = "x".repeat(5000);
        let wide = format!("{long}\n{long} {long}\n\t{long}\n");
        let ws = [
            node.new_window(&mut log, col, &format!("/tmp/{long}/{long}.rs"), &wide).unwrap(),
            term(&mut log, &mut node, col, vec![mark(&wide, NOW - 5, Some(NOW), Some(1))]),
            node.new_window_as(&mut log, col, "/tmp/+Errors", &wide, &apex_core::node::Spec { kind: WinKind::Errors, ..Default::default() }).unwrap(),
        ];
        for w in ws {
            node.set_window_status(&mut log, w, Some(status(State::Blocked, None, &wide, NOW / 1000 - 7200))).unwrap();
            node.set_window_label(&mut log, w, Some(&wide)).unwrap();
            let s = summary_at(&node, w, NOW);
            assert!(s.note.as_deref().is_some_and(|n| n.ends_with("… · 2h")), "{:?}", s.note);
            bounded(&s);
        }
    }
}
