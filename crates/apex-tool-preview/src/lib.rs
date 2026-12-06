//! `apex tool preview FILE` (WEB.md §3): the file's buffer, piped through
//! the converter its extension names in the settings (`Preview.md`),
//! shown as a page in a preview window at FILE beside it, and kept
//! so as the buffer changes: live from the text, not the file, so
//! unsaved edits show; and scrolled to follow the file's caret, by the
//! page's scroll in the log (the converter marks its blocks with their
//! source lines, `data-line`). The tool ends with either window.
//!
//! The page is the tool's, and so are its links: one to a file Preview
//! converts opens that file's preview (at the link's line) and only
//! that, the file itself not opened; one to any other file plumbs it,
//! as B3 on its name would; others are the client's. A link followed is
//! a jump on the session's navigation stack from the page, and Back and
//! Fwd in a preview walk that stack, from page to page. Source plumbs
//! the file a preview shows.
//!
//! `View` (⌘↩) in a file's window is its preview a lens on that window:
//! a face of it called `preview` (DESIGN.md "Faces, in the model"), and
//! `View` in the face takes it away, the file left where the face was
//! showing. A markdown file's is no page: the face is a second view of
//! the file's own buffer, drawn as a document (DESIGN.md "Documents"),
//! with no converter run and nothing to keep up. Markdown
//! a document cannot draw (a mermaid fence it does not read, a block of
//! HTML with more in it than the little a document draws, display
//! mathematics) or that a setting gives a converter of its own is a
//! page, as any other file's is.
//!
//! A preview with no window on its file (a link's) is of the file on
//! disk -- it runs on the host -- read again as it changes; once a window
//! is on the file, of that window's text, and following its caret.
//!
//! Unprivileged: it attaches like anything else, reads the buffer from
//! the entry stream, and writes the page through proposals.
//!
//! `apex tool preview`, with no file, is the resident tool a session's
//! rules start when Preview is first used (ARCHITECTURE.md §5): it runs
//! a preview, as above, for each file the verb is used on, adds the
//! session a rule for each extension a setting gives a converter beyond
//! the default rule's, and goes when no preview has been open a while.

pub mod converters;
pub mod markdown;

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use apex_core::*;
use apex_server::proto::{Answer, ClientMsg, NavAnswer, Request, ServerMsg};
use apex_server::remote::Remote;
use apex_server::{FaceBody, Proposal};

const TIMEOUT: Duration = Duration::from_secs(10);

/// The icon set of a preview in a window of its own, and its drawing.
pub const ICON: &str = "preview";
pub const ICON_SVG: &str = include_str!("icons/preview.svg");
/// How long the source must be quiet before a render.
const SETTLE: Duration = Duration::from_millis(250);

fn debug() -> bool {
    std::env::var_os("APEX_PREVIEW_DEBUG").is_some()
}

pub fn run(socket: &Path, session: &str, file: &str) -> Result<(), String> {
    run_at(socket, session, file, None, None)
}

/// `run`, the file's preview alone, as a link's is: its window not
/// opened, of the window's text if one is open, else of the file
/// (`apex tool preview -alone FILE`, which a link's preview is started
/// with again in a session made from a dump).
pub fn run_alone(socket: &Path, session: &str, file: &str) -> Result<(), String> {
    run_with(socket, session, file, None, None, None, None, true)
}

/// `run`, or, for a link followed in page `via`, the file's preview
/// alone, at `line` (the link's place in it), the jump recorded from
/// that page to this one.
pub fn run_at(socket: &Path, session: &str, file: &str, line: Option<usize>, via: Option<WindowId>) -> Result<(), String> {
    run_with(socket, session, file, line, via, None, None, via.is_some())
}

/// `run`, asked in body `asked` (the Preview word in a file's window):
/// the preview is of that body's text, the window known by its id and
/// not looked for by the file's name.
pub fn run_from(socket: &Path, session: &str, file: &str, asked: FaceRef) -> Result<(), String> {
    run_with(socket, session, file, None, None, None, Some(asked), false)
}

/// ⌘↩ (`View`) in body `base`, on the file (a window's own body, as a
/// `WindowId` reads; or a face showing the file): the file's preview a
/// lens on it (DESIGN.md "Lenses"), a face of its window called
/// `preview`, showing where the body shows, until `View` in the face
/// takes it away again -- the body then put at the face's top. Markdown
/// is its own text drawn as a document (`run_doc`); anything else, and
/// markdown that needs one, a page.
pub fn run_lens(socket: &Path, session: &str, file: &str, base: impl Into<FaceRef>) -> Result<(), String> {
    run_with(socket, session, file, None, None, Some(base.into()), None, false)
}

/// The face `me` put on `window` last: the one a `Face` proposal of ours
/// has just made (the proposal answers the window).
fn face_by(node: &Node, window: WindowId, me: AttachmentId) -> Option<FaceRef> {
    node.state.window(window).ok()?.faces.iter().rev().find(|f| f.by == me).map(|f| FaceRef::of(window, f.id))
}

fn run_with(socket: &Path, session: &str, file: &str, line: Option<usize>, via: Option<WindowId>, lens: Option<FaceRef>, asked: Option<FaceRef>, alone: bool) -> Result<(), String> {
    let file = std::path::absolute(file).map_err(|e| format!("{file}: {e}"))?.display().to_string();
    if debug() {
        eprintln!("preview: {file}");
    }
    // its own attachment, not the resident tool's name: the Preview verb's
    // rules name that one, and a plumb must go to it alone
    let remote = Remote::connect_as(socket, session, "preview-file", AttachmentKind::Tool).map_err(|e| format!("{}: {e}", socket.display()))?;
    remote.announce("preview");
    // what kind of text: the body's own word for it where it was asked
    // in one (a window that says `type=md`, whatever its name), else
    // the file's suffix
    let ext = lens.and_then(|at| remote.node.type_of(at)).unwrap_or_else(|| Path::new(&file).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default());
    let Some(converter) = converters::converter(&remote.node.state.meta, &ext) else {
        return Err(format!("Preview: no converter for .{ext} files: apex set Preview.{ext} CMD (a command reading the file on stdin, writing HTML)"));
    };
    // View asked in the file's own body while its preview is up over it
    // (`apex exec FILE View`): the preview is there, and stays as it is
    if let Some(base) = lens {
        if remote.node.state.window(base.window).is_ok_and(|w| w.faces.iter().any(|f| f.name == "preview")) {
            return Ok(());
        }
    }
    // markdown as apex reads it, in its own window: a document, if what
    // it says now is all a document draws (decided once, as View is asked)
    if let Some(base) = lens.filter(|_| converters::markdown(&remote.node.state.meta, &ext)) {
        let node = &remote.node;
        let text = node.pane(base).and_then(|w| w.body_buffer()).and_then(|b| node.state.buffer(b).ok()).map(|b| b.text.to_string());
        if text.is_some_and(|t| !markdown::needs_page(&t)) {
            return run_doc(remote, base);
        }
    }
    let mut t = Tool { asked, remote, socket: socket.to_path_buf(), session: session.to_string(), file, line, via, alone, converter, source: None, tied: false, disk: None, page: None, dirty: true, last_edit: Instant::now(), rendered: String::new(), followed: None, linked: Vec::new(), lens, top: None };
    t.start()?;
    let r = t.main_loop();
    // the previews its links opened go on: this one is not done till they are
    for h in std::mem::take(&mut t.linked) {
        let _ = h.join();
    }
    r
}

/// `View` on a markdown file's body `base`: a lens on it that is a face
/// of its window, a second view of the same buffer, drawn as a
/// document, showing from where `base` shows. Nothing is converted or
/// kept up -- it is the file's text -- so all there is to do is stay
/// attached (a face goes with its maker) and wait: for `View` in the
/// face, which puts `base` where the face was showing and takes the
/// face away, or for the face or its window to go.
fn run_doc(mut remote: Remote, base: FaceRef) -> Result<(), String> {
    let me = remote.attachment();
    let node = &remote.node;
    let buf = node.pane(base).ok_or_else(|| format!("no window {base}"))?.body_buffer().ok_or("not a text window")?;
    let origin = |r: &Remote, at: FaceRef| r.node.state.buffer(buf).ok().and_then(|b| b.views.get(&at.view()).map(|v| v.origin));
    let showing = origin(&remote, base);
    // the document's outline, its headings: ours to give while it is
    // previewed, and to keep as the text changes (DESIGN.md "Names").
    // Given before the face is put on: the outline is the buffer's, so
    // there is no state with the document in it and its stops not
    let mut outlined = None;
    keep_outline(&mut remote, buf, me, &mut outlined);
    // the window's own text, by the window: no name is looked up
    remote.propose(Proposal::Face { window: base.window, by: me, body: FaceBody::Own, name: "preview".into() }, TIMEOUT)?;
    let face = face_by(&remote.node, base.window, me).ok_or("no lens")?;
    if remote.node.pane(face).and_then(|w| w.body_buffer()) != Some(buf) {
        // another buffer of the name (it should not be): not the file's
        // text, so no document of it
        let _ = remote.propose(Proposal::Unface { face }, TIMEOUT);
        return Err("the lens is not on the file's buffer".into());
    }
    remote.propose(Proposal::Doc { window: face, on: true }, TIMEOUT)?;
    // where the body was showing. The face's dot is put there too, an
    // empty one at its first line: a UI brings a body just made to its
    // dot, which at the text's start would take the face back to its top
    // after it was put here (nothing shows of an empty dot in a document).
    // Its own: the face's view and the file's are two of one buffer
    if let Some(at) = showing {
        let _ = remote.propose(Proposal::Origin { view: face.view(), at }, TIMEOUT);
        let _ = remote.propose(Proposal::Select { view: face.view(), q0: at, q1: at }, TIMEOUT);
        let _ = remote.propose(Proposal::Origin { view: face.view(), at }, TIMEOUT);
    }
    // View in the face ours (over the session's rule, which the face,
    // a body on the file, matches too), and only while it shows. No
    // Source, Back or Fwd: those are a page's, and the source is this
    let rule = PlumbRule { says: Vec::new(), start: None, lens: None, verb: "View".into(), owner: None, unlisted: true, tag: false, text: None, file: None, kind: None, isfile: None, isdir: None, action: RuleAction::Tool("preview-file".into()), win: Some(face), to: None };
    let _ = remote.rule_add(rule, 0, true, TIMEOUT);
    if debug() {
        eprintln!("preview: document face {face} on {base}");
    }
    // where the face is showing, as last seen: a face taken away (Del,
    // its ×) is not there to ask when it is found gone
    let mut last = origin(&remote, face);
    loop {
        // nothing to do till something is said: no tick
        let Ok(m) = remote.link.rx.recv() else { return Ok(()) };
        if !remote.handle(m) {
            return Ok(());
        }
        keep_outline(&mut remote, buf, me, &mut outlined);
        last = origin(&remote, face).or(last);
        for p in std::mem::take(&mut remote.link.plumbs) {
            let ok = p.verb == "View" && p.ctx == face.ctx();
            if ok {
                // the same buffer: the face's origin is the body's
                if let Some(at) = origin(&remote, face) {
                    let _ = remote.propose(Proposal::Origin { view: base.view(), at }, TIMEOUT);
                }
                // taken away, not deleted: a Del would ask about text of
                // the file's not put, which is the file's window's to say
                if let Err(e) = remote.propose(Proposal::Unface { face }, TIMEOUT) {
                    let _ = remote.propose(Proposal::Errors { dir: Some(p.dir.clone()), text: format!("View: {e}\n") }, TIMEOUT);
                }
            }
            remote.plumb_ack(p.id, ok);
        }
        // the face went (View, Del, its window's going): so do we, the
        // body under it left showing what the face showed, however the
        // face went (View put it there already; a Del says nothing first)
        if remote.node.face(face).is_none() {
            if let (Some(at), true) = (last, remote.node.pane(base).is_some()) {
                if origin(&remote, base) != Some(at) {
                    let _ = remote.propose(Proposal::Origin { view: base.view(), at }, TIMEOUT);
                }
            }
            return Ok(());
        }
    }
}

/// A markdown text's headings, read here because the outline of a
/// previewed document is Preview's to say (apex reads none out of a
/// text for itself): each one's level, its words (the marks
/// of emphasis and code in them left out), and where its line starts, in
/// runes. `#` to `######` at a line's start (up to three spaces in), and
/// a line underlined with `=` or `-`; not what is in a fenced block of
/// code.
pub fn headings(text: &str) -> Vec<(u8, String, usize)> {
    let clean = |s: &str| -> String {
        let s = s.trim().trim_end_matches('#').trim();
        s.chars().filter(|c| !matches!(c, '*' | '`' | '\u{200B}')).collect::<String>().replace("__", "")
    };
    let mut out: Vec<(u8, String, usize)> = Vec::new();
    let (mut at, mut fence) = (0usize, None::<(char, usize)>);
    // the line before, if it could be a heading underlined: its words and
    // where it starts
    let mut before: Option<(String, usize)> = None;
    for line in text.split_inclusive('\n') {
        let start = at;
        at += line.chars().count();
        let body = line.trim_end_matches(['\n', '\r']);
        let indent = body.len() - body.trim_start_matches(' ').len();
        let rest = &body[indent..];
        let marks = |c: char| rest.chars().take_while(|x| *x == c).count();
        if let Some((c, n)) = fence {
            if indent <= 3 && marks(c) >= n && rest.trim_start_matches(c).trim().is_empty() {
                fence = None;
            }
            before = None;
            continue;
        }
        if indent <= 3 {
            if let Some(c) = ['`', '~'].into_iter().find(|c| marks(*c) >= 3) {
                fence = Some((c, marks(c)));
                before = None;
                continue;
            }
            let n = marks('#');
            if (1..=6).contains(&n) && rest[n..].chars().next().is_none_or(|c| c == ' ' || c == '\t') {
                let title = clean(&rest[n..]);
                if !title.is_empty() {
                    out.push((n as u8, title, start));
                }
                before = None;
                continue;
            }
            // underlined: the line before is the heading
            let under = rest.trim_end();
            if let (Some((title, from)), true) = (before.take(), !under.is_empty() && (under.chars().all(|c| c == '=') || under.chars().all(|c| c == '-'))) {
                out.push((if under.starts_with('=') { 1 } else { 2 }, title, from));
                continue;
            }
        }
        // a line of plain words may be underlined by the next (not a
        // list's, a quote's, a table's, or an indented one)
        let plain = indent <= 3 && !rest.trim().is_empty() && !rest.starts_with(['-', '*', '+', '>', '|', ':']) && !rest.chars().next().is_some_and(|c| c.is_ascii_digit());
        before = plain.then(|| (clean(rest), start));
    }
    out
}

/// A markdown text's outline as its preview gives it: a heading an
/// entry, at its line, as deep as its marks say, under the name a link
/// to it would use -- the one it gives itself (`# Title {#name}`), else
/// its slug, a repeat numbered (`names::slugs`, the rule a document's
/// own links are followed by). That name is what the heading's section
/// is addressed by: `notes.md%preview:@getting-started`.
pub fn outline_of(text: &str) -> Vec<apex_core::OutlineItem> {
    let heads = headings(text);
    // a title's own name, `{#name}` at its end, apart from its words
    let named: Vec<(Option<String>, String)> = heads
        .iter()
        .map(|(_, title, _)| match title.trim_end().strip_suffix('}').and_then(|t| t.rsplit_once("{#")) {
            Some((words, name)) if !name.is_empty() && !name.contains(char::is_whitespace) => (Some(name.to_string()), words.trim_end().to_string()),
            _ => (None, title.clone()),
        })
        .collect();
    let ids = apex_core::names::slugs(named.iter().map(|(n, t)| (n.as_deref(), t.as_str())));
    heads
        .iter()
        .zip(named)
        .zip(ids)
        .map(|(((level, _, at), (_, title)), id)| apex_core::OutlineItem { level: *level, title, at: *at, id: Some(id).filter(|i| apex_core::names::is_section_id(i)), ..Default::default() })
        .collect()
}

/// Buffer `buf`'s outline kept as its text's headings are
/// (`outline_of`), ours (`me`): given when the text is another version
/// than the one last read (`seen`), and its headings are not what the
/// outline says already. Another tool's outline of the text, while
/// that tool is here, is left as it is.
fn keep_outline(remote: &mut Remote, buf: apex_core::BufferId, me: apex_core::AttachmentId, seen: &mut Option<u64>) {
    let Ok(b) = remote.node.state.buffer(buf) else { return };
    if *seen == Some(b.version) {
        return;
    }
    *seen = Some(b.version);
    let theirs = b.outline.as_ref().is_some_and(|o| o.by != me && (o.by == apex_core::SERVER || remote.node.state.meta.attachments.contains_key(&o.by)));
    if theirs {
        return;
    }
    let items = outline_of(&b.text.to_string());
    if b.outline.as_ref().is_some_and(|o| o.by == me && o.items == items) {
        return;
    }
    let _ = remote.propose(Proposal::Outline { buffer: buf, by: me, items: Some(items), show: Default::default() }, TIMEOUT);
}

struct Tool {
    remote: Remote,
    socket: std::path::PathBuf,
    session: String,
    file: String,
    /// Where the source's caret goes when it opens (a link's line).
    line: Option<usize>,
    /// The page whose link this preview is, if it is one's.
    via: Option<WindowId>,
    /// The file's preview alone, as a link's is: not made from its
    /// window, which is not opened for it.
    alone: bool,
    converter: String,
    /// The source, the body the file's text is in (its window's own, or
    /// a face showing the file), and its buffer, while there is one.
    source: Option<(FaceRef, BufferId)>,
    /// The preview goes with its source window: it was made from it.
    tied: bool,
    /// With no source window: the file's time as last read, and when it
    /// was last looked at.
    disk: Option<(std::time::SystemTime, Instant)>,
    /// The preview and its buffer: a window's own body, or the face this
    /// preview put on the file's window (`View`).
    page: Option<(FaceRef, BufferId)>,
    dirty: bool,
    last_edit: Instant,
    /// The HTML last written, to diff the next against.
    rendered: String,
    /// The source line the page was last scrolled to.
    followed: Option<u32>,
    /// The previews the page's links opened, on threads of their own.
    linked: Vec<std::thread::JoinHandle<()>>,
    /// The body the page is a lens on, when it is one (`View`): the page
    /// a face of that body's window.
    lens: Option<FaceRef>,
    /// The body Preview was asked in, when it was asked in one: the
    /// source, by its window and not by the file's name.
    asked: Option<FaceRef>,
    /// The source line at the page's top, as the client last said.
    top: Option<u32>,
}

impl Tool {
    /// The body the file at `path` is in (not its preview): a window's
    /// own before a face showing the file.
    fn window_named(&self, path: &str) -> Option<FaceRef> {
        self.remote.node.at_path(path).filter(|at| self.remote.node.kind_of(*at) != WinKind::Page)
    }

    /// The file's preview, if it has one: a window of its own before a
    /// face on the file's.
    fn preview_window(&self) -> Option<FaceRef> {
        self.remote.node.body_at(&self.file, WinKind::Page)
    }

    /// One message, through `before` first; false when the link ended.
    fn step(&mut self, timeout: Duration) -> bool {
        match self.remote.link.rx.recv_timeout(timeout) {
            Ok(m) => {
                self.before(&m);
                self.remote.handle(m)
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => true,
            Err(_) => false,
        }
    }

    fn propose(&mut self, p: Proposal, timeout: Duration) -> Result<Option<WindowId>, String> {
        let id = self.remote.link.propose(p);
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(r) = self.remote.link.applied.remove(&id) {
                return r;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err("timed out waiting for the leader".into());
            }
            if !self.step(left.min(Duration::from_millis(50))) {
                return Err("connection closed".into());
            }
        }
    }

    /// Wait for a file's window by name, up to `timeout`.
    fn await_window(&mut self, name: &str, timeout: Duration) -> Result<FaceRef, String> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(w) = self.window_named(name) {
                return Ok(w);
            }
            if Instant::now() >= deadline {
                return Err(format!("{name}: not open"));
            }
            if !self.step(Duration::from_millis(50)) {
                return Err("connection closed".into());
            }
        }
    }

    /// The source (opened if need be), the page (found or made), the
    /// first render.
    fn start(&mut self) -> Result<(), String> {
        // a preview someone else keeps: show it and be done (a lens is a
        // preview of its own, on its window). Its window, shown as it is
        if let Some(at) = self.preview_window().filter(|_| self.lens.is_none()) {
            if self.remote.node.live_of(at) {
                let loc = Loc { session: None, name: at.window.0.to_string(), pos: Pos::Keep };
                let _ = self.propose(self.goto(loc), TIMEOUT);
                return Err("shown".into());
            }
        }
        // made from the file's window: that window, opened when it is not;
        // a link's preview is the file's alone, from its window if one is
        // open, else from the file
        if let Some(base) = self.lens {
            self.tied = true;
            self.take_source(base)?;
        } else if !self.alone {
            let asked = self.asked.filter(|at| self.remote.node.pane(*at).is_some() && self.remote.node.kind_of(*at) != WinKind::Page);
            let src = match asked.or_else(|| self.window_named(&self.file)) {
                Some(w) => w,
                None => {
                    let loc = Loc { session: None, name: self.file.clone(), pos: Pos::Keep };
                    let r = self.propose(Proposal::Goto { loc }, TIMEOUT);
                    if debug() {
                        eprintln!("preview: goto answered {r:?}");
                    }
                    r?;
                    self.await_window(&self.file.clone(), TIMEOUT)?
                }
            };
            self.tied = true;
            self.take_source(src)?;
        } else if let Some(src) = self.window_named(&self.file) {
            self.take_source(src)?;
        }
        // where: beside the source (the next column, else its own); a
        // link's, in the column of the page it was in
        let cols = &self.remote.node.state.layout.cols;
        let near = self.source.map(|(at, _)| at.window).or(self.via);
        let ci = near.and_then(|w| self.remote.node.column_of(w).ok()).and_then(|c| cols.iter().position(|x| x.id == c)).unwrap_or(0);
        let col = if self.source.is_some() { cols.get(ci + 1).or(cols.get(ci)) } else { cols.get(ci) };
        let col = col.map(|c| c.id).ok_or("no column")?;
        let me = self.remote.attachment();
        let page = match self.preview_window().filter(|_| self.lens.is_none()) {
            Some(at) => at,
            None if self.lens.is_some() => {
                let base = self.lens.unwrap();
                let page = NewPage { content: NewContent::Html { name: self.file.clone(), text: String::new() }, via: Via::Client, base: String::new(), label: None };
                self.propose(Proposal::Face { window: base.window, by: me, body: FaceBody::Page(page), name: "preview".into() }, TIMEOUT)?;
                face_by(&self.remote.node, base.window, me).ok_or("no preview face")?
            }
            // the client's: what the page fetches on the web, the client
            // fetches; the file's directory, and file:// links, the host's
            None => {
                let page = NewPage { content: NewContent::Html { name: self.file.clone(), text: String::new() }, via: Via::Client, base: String::new(), label: None };
                let w = self.propose(Proposal::OpenPage { col, page }, TIMEOUT)?.ok_or("no preview window")?;
                // what it is, where windows say that by an icon: the
                // eye a preview's lens has, a set given the session as
                // any tool gives one (a lens says so in its window's
                // tag, and leaves the window's own icon be)
                let key = meta::icon_key(ICON, false);
                if self.remote.node.state.meta.settings.get(&SERVER).and_then(|m| m.get(&key)).map(String::as_str) != Some(ICON_SVG) {
                    self.remote.send(&ClientMsg::Set { key, value: ICON_SVG.to_string(), attachment: None });
                }
                let _ = self.propose(Proposal::Set { window: w.into(), key: meta::ICON.to_string(), value: Some(ICON.to_string()) }, TIMEOUT);
                w.into()
            }
        };
        let page_buf = self.remote.node.pane(page).ok_or_else(|| format!("no window {page}"))?.body_buffer().ok_or("not a text window")?;
        if debug() {
            eprintln!("preview: page {page}");
        }
        self.page = Some((page, page_buf));
        self.rendered = self.remote.node.state.buffer(page_buf).map(|b| b.text.to_string()).unwrap_or_default();
        let _ = self.propose(Proposal::Live { window: page, by: Some(me) }, TIMEOUT);
        // how a session made again from a dump starts its preview again,
        // said before the page is ours: a link asked of it from then on is
        // answered at once, nothing to wait for in between (a lens is not
        // in a dump: there is nothing to start)
        let alone = if self.alone { "-alone " } else { "" };
        let start = format!("apex tool preview {alone}{}", apex_server::shell_quote(&self.file));
        if self.lens.is_none() && self.remote.node.window_start(page.window) != Some(start.as_str()) {
            let _ = self.propose(Proposal::start(page.window, Some(start)), TIMEOUT);
        }
        // the page ours, and where its links go ours to say
        let _ = self.propose(Proposal::Own { window: page, by: Some(me) }, TIMEOUT);
        self.remote.link.answers_navigation = true;
        // where the page is scrolled to, said as it changes
        self.remote.link.wants_window_events = true;
        // Source in its tag, first, unless it is there already (a page
        // taken up again, a tag the user has written): the tag's words
        // while the page shows
        if let Some(tag) = self.remote.node.pane(page).map(|x| x.tag) {
            let text = self.remote.node.state.buffer(tag).map(|b| b.text.to_string()).unwrap_or_default();
            if !text.split_whitespace().any(|w| w == "Source") {
                if let Some(version) = self.remote.node.state.buffer(tag).ok().map(|b| b.version) {
                    let _ = self.propose(Proposal::ReplaceRange { select: false, dir: None, buffer: tag, version, q0: 0, q1: 0, text: "Source ".into() }, TIMEOUT);
                }
            }
        }
        // and Back and Fwd in it, the session's stack, from the page; and
        // Source, its file
        let verbs: &[&str] = if self.lens.is_some() { &["Back", "Fwd", "Source", "View"] } else { &["Back", "Fwd", "Source"] };
        for &verb in verbs {
            let rule = PlumbRule { says: Vec::new(), start: None, lens: None, verb: verb.into(), owner: None, unlisted: false, tag: false, text: None, file: None, kind: None, isfile: None, isdir: None, action: RuleAction::Tool("preview-file".into()), win: Some(page), to: None };
            let _ = self.remote.rule_add(rule, 0, true, TIMEOUT);
        }
        self.render_or_say();
        if self.lens.is_some() {
            // where the window was showing: the page there, the caret's
            // line taken as followed, not where to go
            if let Some(line) = self.origin_line() {
                let _ = self.propose(Proposal::PageScroll { window: page, scroll: Some(Scroll::Line(line)) }, TIMEOUT);
            }
            self.followed = self.caret_line();
        }
        if let Some(from) = self.via {
            // the jump, from the page the link was in to this one, shown
            // (a link's preview is a window of its own: no face)
            let loc = Loc { session: None, name: page.window.0.to_string(), pos: Pos::Keep };
            let _ = self.propose(Proposal::Follow { loc, from }, TIMEOUT);
            // at the link's place in the file; the caret, if a window has
            // one, taken as where it is, not where to go
            if let Some(line) = self.line {
                let _ = self.propose(Proposal::PageScroll { window: page, scroll: Some(Scroll::Line(line as u32)) }, TIMEOUT);
            }
            self.followed = self.caret_line();
        }
        Ok(())
    }

    /// Body `src` the source: its buffer what the page is made from.
    fn take_source(&mut self, src: FaceRef) -> Result<(), String> {
        let buf = self.remote.node.pane(src).ok_or_else(|| format!("no window {src}"))?.body_buffer().ok_or("not a text window")?;
        self.source = Some((src, buf));
        self.disk = None;
        self.dirty = true;
        Ok(())
    }

    /// The line at the top of the source (1-based).
    fn origin_line(&self) -> Option<u32> {
        let (src, src_buf) = self.source?;
        let b = self.remote.node.state.buffer(src_buf).ok()?;
        let origin = b.views.get(&src.view())?.origin;
        Some(b.text.line_of(origin.min(b.text.len())) as u32 + 1)
    }

    /// `View` on the page this preview's lens is: the body under it put
    /// at the page's top (else the caret's line), and the face taken
    /// away (`Unface`: ours to take, with nothing to ask).
    fn unlens(&mut self) -> Result<(), String> {
        let (Some(base), Some((page, _))) = (self.lens, self.page) else { return Err("not a lens".into()) };
        if let Some((src, src_buf)) = self.source.filter(|(w, _)| *w == base) {
            if let Some(line) = self.top.or(self.followed) {
                let at = self.remote.node.state.buffer(src_buf).map(|b| b.text.line_start((line as usize).saturating_sub(1).min(b.text.line_count().saturating_sub(1)))).unwrap_or(0);
                self.propose(Proposal::Origin { view: src.view(), at }, TIMEOUT)?;
            }
        }
        self.propose(Proposal::Unface { face: page }, TIMEOUT)?;
        Ok(())
    }

    /// The line the source's caret is on.
    fn caret_line(&self) -> Option<u32> {
        let (src, src_buf) = self.source?;
        let node = &self.remote.node;
        node.selection(src.view()).ok().and_then(|(q0, _)| node.state.buffer(src_buf).ok().map(|b| b.text.line_of(q0.min(b.text.len())) as u32 + 1))
    }

    /// Go to `loc` (a preview someone else keeps): for a link's, a jump
    /// from the page it was in.
    fn goto(&self, loc: Loc) -> Proposal {
        match self.via {
            Some(from) => Proposal::Follow { loc, from },
            None => Proposal::Goto { loc },
        }
    }

    /// Back, Fwd and Source, in a preview (any preview's: the rule names
    /// this attachment's name, which every preview has): the session's
    /// stack, from the page they were asked in; the page's file, plumbed.
    fn answer_verbs(&mut self) {
        for p in std::mem::take(&mut self.remote.link.plumbs) {
            // the body it was asked in: a window's own, or a face
            let at = p.ctx.at();
            if p.verb == "Source" {
                // the file the page it was asked in shows (by its name: any
                // preview may be asked), plumbed
                let page = at.filter(|at| self.remote.node.pane(*at).is_some_and(|x| x.is_page()));
                let file = page.map(|at| self.remote.node.path_of(at)).unwrap_or_default();
                if file.is_empty() {
                    self.remote.plumb_ack(p.id, false);
                    continue;
                }
                let dir = Path::new(&file).parent().map(|d| d.display().to_string());
                self.remote.send(&ClientMsg::Plumb { ctx: p.ctx, text: file, dir, edit_only: false, dry: false, at: None, sel: None, alt: None, reverse: false, verb: None });
                self.remote.plumb_ack(p.id, true);
                continue;
            }
            if p.verb == "View" {
                // ours: the lens this preview is (its rule is on our page)
                let ok = self.page.is_some_and(|(page, _)| at == Some(page));
                if ok {
                    if let Err(e) = self.unlens() {
                        let _ = self.propose(Proposal::Errors { dir: Some(p.dir.clone()), text: format!("View: {e}\n") }, TIMEOUT);
                    }
                }
                self.remote.plumb_ack(p.id, ok);
                continue;
            }
            if p.verb != "Back" && p.verb != "Fwd" {
                self.remote.plumb_ack(p.id, false);
                continue;
            }
            // (from the window: the page is what it shows)
            if let Err(e) = self.propose(Proposal::Nav { back: p.verb == "Back", from: at.map(|at| at.window) }, TIMEOUT) {
                let _ = self.propose(Proposal::Errors { dir: Some(p.dir.clone()), text: format!("{}: {e}\n", p.verb) }, TIMEOUT);
            }
            self.remote.plumb_ack(p.id, true);
        }
    }

    /// Where the page's links go: a file Preview converts, its preview,
    /// on a thread of this process (the page's link a place in it: the
    /// source's caret there, the preview following); any other file,
    /// plumbed, as B3 on its name; anything else, the client's to follow.
    fn answer_links(&mut self) {
        let Some((page, _)) = self.page else { return };
        for (id, request) in std::mem::take(&mut self.remote.link.asks) {
            let Request::Navigate { window, url } = request else { continue };
            let answer = match apex_server::plane::host_file(&url).filter(|_| window == page) {
                Some((path, line)) => {
                    let ext = Path::new(&path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                    if converters::converter(&self.remote.node.state.meta, &ext).is_some() {
                        let (socket, session) = (self.socket.clone(), self.session.clone());
                        self.linked.push(std::thread::spawn(move || {
                            if let Err(e) = run_at(&socket, &session, &path, line, Some(page.window)) {
                                if e != "shown" {
                                    eprintln!("preview: {path}: {e}");
                                }
                            }
                        }));
                    } else {
                        let text = match line {
                            Some(n) => format!("{path}:{n}"),
                            None => path,
                        };
                        let dir = Path::new(&self.file).parent().map(|d| d.display().to_string());
                        self.remote.send(&ClientMsg::Plumb { ctx: page.ctx(), text, dir, edit_only: false, dry: false, at: None, sel: None, alt: None, reverse: false, verb: None });
                    }
                    NavAnswer::Handled
                }
                None => NavAnswer::Default,
            };
            self.remote.answer(id, Answer::Navigate(answer));
        }
    }

    fn main_loop(&mut self) -> Result<(), String> {
        loop {
            if !self.step(Duration::from_millis(50)) {
                return Ok(());
            }
            while let Ok(m) = self.remote.link.rx.try_recv() {
                self.before(&m);
                if !self.remote.handle(m) {
                    return Ok(());
                }
            }
            let Some((page, _)) = self.page else { return Ok(()) };
            let src_gone = self.source.is_some_and(|(src, _)| self.remote.node.pane(src).is_none());
            if self.remote.node.pane(page).is_none() || (src_gone && self.tied) {
                // the page went (its window, or the face it is), or the
                // body it was made from: so do we (the page's live mark
                // with us)
                if self.remote.node.pane(page).is_some() {
                    let _ = self.propose(Proposal::Live { window: page, by: None }, TIMEOUT);
                }
                return Ok(());
            }
            if src_gone {
                // the file's window closed: the file again
                self.source = None;
                self.dirty = true;
            }
            if self.source.is_none() {
                // a window opened on the file (Source): its text from now
                if let Some(src) = self.window_named(&self.file) {
                    let _ = self.take_source(src);
                    self.followed = self.caret_line();
                } else {
                    self.watch_disk();
                }
            }
            if let Some((ok, why)) = self.remote.link.plumbed.take() {
                // a link's file, or Source, that no rule took: said
                if !ok {
                    let dir = Path::new(&self.file).parent().map(|d| d.display().to_string());
                    let _ = self.propose(Proposal::Errors { dir, text: format!("preview: {why}\n") }, TIMEOUT);
                }
            }
            if self.dirty && self.last_edit.elapsed() >= SETTLE {
                self.render_or_say();
            }
            for (w, e) in std::mem::take(&mut self.remote.link.window_events) {
                if let (true, apex_server::proto::WindowEvent::Scrolled { line, .. }) = (Some(w) == self.page.map(|(p, _)| p), e) {
                    self.top = Some(line);
                }
            }
            self.answer_links();
            self.answer_verbs();
            self.follow();
        }
    }

    /// The page scrolled to the line the file's caret is on, when it has
    /// moved to another: a proposal, so every client showing the page
    /// scrolls it there.
    fn follow(&mut self) {
        let Some((page, _)) = self.page else { return };
        let Some(line) = self.caret_line() else { return };
        if self.followed == Some(line) {
            return;
        }
        self.followed = Some(line);
        let _ = self.propose(Proposal::PageScroll { window: page, scroll: Some(Scroll::Line(line)) }, TIMEOUT);
    }

    /// With no window on the file: the file, rendered again when it
    /// changes on disk (looked at twice a second).
    fn watch_disk(&mut self) {
        if self.disk.is_some_and(|(_, at)| at.elapsed() < Duration::from_millis(500)) {
            return;
        }
        let time = std::fs::metadata(&self.file).and_then(|m| m.modified()).ok();
        if let Some(time) = time {
            if self.disk.is_none_or(|(t, _)| t != time) {
                self.dirty = true;
            }
            self.disk = Some((time, Instant::now()));
        }
    }

    /// The source's entries: any change means a render once it settles.
    fn before(&mut self, m: &ServerMsg) {
        let Some((_, src_buf)) = self.source else { return };
        if let ServerMsg::Entries { shard: Shard::Buffer(b), .. } = m {
            if *b == src_buf {
                self.dirty = true;
                self.last_edit = Instant::now();
            }
        }
    }

    /// A render, or what kept it from being one said in the file's
    /// directory's errors window (a diagnostic one: a toast) -- the page
    /// left as it was, and the preview going on, the next edit another try.
    fn render_or_say(&mut self) {
        if let Err(e) = self.render() {
            let dir = Path::new(&self.file).parent().map(|d| d.display().to_string());
            let text = format!("preview: {}: {}\n", self.file, e.trim_end());
            let _ = self.propose(Proposal::Errors { dir, text }, TIMEOUT);
        }
    }

    /// The source through the converter, into the page as a minimal diff.
    fn render(&mut self) -> Result<(), String> {
        self.dirty = false;
        let Some((_, page_buf)) = self.page else { return Ok(()) };
        // the window's text, unsaved edits and all; else the file's
        let text = match self.source {
            Some((_, src_buf)) => self.remote.node.state.buffer(src_buf).map(|b| b.text.to_string()).unwrap_or_default(),
            None => std::fs::read_to_string(&self.file).map_err(|e| format!("{}: {e}", self.file))?,
        };
        let dir = Path::new(&self.file).parent().map(|d| d.to_path_buf()).unwrap_or_default();
        let html = convert(&self.converter, &dir, &text)?;
        if html == self.rendered {
            return Ok(());
        }
        // the part that changed, as chars
        let old: Vec<char> = self.rendered.chars().collect();
        let new: Vec<char> = html.chars().collect();
        let prefix = old.iter().zip(new.iter()).take_while(|(a, b)| a == b).count();
        let suffix = old[prefix..].iter().rev().zip(new[prefix..].iter().rev()).take_while(|(a, b)| a == b).count();
        let (q0, q1) = (prefix, old.len() - suffix);
        let middle: String = new[prefix..new.len() - suffix].iter().collect();
        for _ in 0..5 {
            let Some((version, whole)) = self.remote.node.state.buffer(page_buf).ok().map(|b| (b.version, b.text.len())) else { return Ok(()) };
            if self.propose(Proposal::ReplaceRange { select: false, dir: None, buffer: page_buf, version, q0, q1, text: middle.clone() }, TIMEOUT).is_ok() {
                self.rendered = html;
                return Ok(());
            }
            // the page moved under us (someone edited it): the whole thing then
            let Some(version) = self.remote.node.state.buffer(page_buf).ok().map(|b| b.version) else { return Ok(()) };
            if self.propose(Proposal::ReplaceRange { select: false, dir: None, buffer: page_buf, version, q0: 0, q1: whole, text: html.clone() }, TIMEOUT).is_ok() {
                self.rendered = html;
                return Ok(());
            }
        }
        Err("the page would not take the render".into())
    }
}

/// `text` through `converter` (a command for the shell commands run
/// with) in `dir`: its HTML, or its complaint.
fn convert(converter: &str, dir: &Path, text: &str) -> Result<String, String> {
    use std::io::Write;
    let mut child = Command::new(apex_server::command_shell())
        .arg("-c")
        .arg(converter)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{converter}: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let text = text.to_string();
        std::thread::spawn(move || {
            let _ = stdin.write_all(text.as_bytes());
        });
    }
    let out = child.wait_with_output().map_err(|e| format!("{converter}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{converter}: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// The resident tool (`apex tool preview`): the Preview verb offered on
/// each extension a converter exists for, kept in step with the
/// settings, and a preview run for each file it is used on -- each its
/// own attachment (`preview-file`), on a thread of this process.
pub fn run_resident(socket: &Path, session: &str) -> Result<(), String> {
    use apex_tool::Event;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let mut t = apex_tool::Tool::attach_to(socket, session, "preview").map_err(|e| e.to_string())?;
    let open = std::sync::Arc::new(AtomicUsize::new(0));
    let mut idle_since = Some(Instant::now());
    let mut offered = std::collections::BTreeSet::new();
    loop {
        lasting_rules(&mut t, &mut offered);
        match t.next_event(Some(Duration::from_millis(500))) {
            Ok(Some(Event::Plumb(p))) => {
                // the body it was asked in: the file's window's own, or
                // a face showing a file
                let asked = p.body().and_then(|at| t.window(at));
                let file = asked.as_ref().map(|w| w.path.clone()).unwrap_or_default();
                let ext = asked.as_ref().and_then(|w| w.text_type.clone()).unwrap_or_default();
                // a window that says its type and has no file's name: its
                // preview is of that body and no other of the name, so a
                // lens on it whichever word asked
                let unnamed = Path::new(&file).extension().is_none_or(|e| e.to_string_lossy().to_lowercase() != ext);
                if file.is_empty() || converters::converter(t.meta(), &ext).is_none() {
                    let _ = t.answer(&p, false);
                    continue;
                }
                let _ = t.answer(&p, true);
                let (socket, session, open) = (socket.to_path_buf(), session.to_string(), open.clone());
                // ⌘↩: the preview a lens on the body it was asked in
                let lens = p.body().filter(|_| p.verb == "View" || unnamed);
                let asked_in = p.body();
                open.fetch_add(1, Ordering::SeqCst);
                std::thread::spawn(move || {
                    let r = match lens {
                        Some(base) => run_lens(&socket, &session, &file, base),
                        None => match asked_in {
                            Some(at) => run_from(&socket, &session, &file, at),
                            None => run(&socket, &session, &file),
                        },
                    };
                    if let Err(e) = r {
                        if e != "shown" {
                            eprintln!("preview: {file}: {e}");
                        }
                    }
                    open.fetch_sub(1, Ordering::SeqCst);
                });
            }
            Err(e) if e.is_closed() => return Ok(()),
            _ => {}
        }
        // gone when no preview is open for a while: the session's rule
        // starts it again (ARCHITECTURE.md §5)
        match (open.load(Ordering::SeqCst), idle_since) {
            (0, None) => idle_since = Some(Instant::now()),
            (0, Some(at)) if at.elapsed() >= IDLE => return Ok(()),
            (0, Some(_)) => {}
            _ => idle_since = None,
        }
    }
}

/// How long the resident Preview stays with no preview open.
const IDLE: Duration = Duration::from_secs(60);

/// The session's Preview rules for what a setting adds (`Preview.EXT`)
/// beyond the default rule's formats: installed as the session's, with
/// the default's `start`, so the verb is there whether or not Preview
/// runs. Being the session's, they stay when the setting goes (Preview
/// then declines the file), for `apex plumb rule rm` to take out: no
/// tool removes a rule not its own. `offered` are those asked for here,
/// not to be asked for twice before the log has them.
fn lasting_rules(t: &mut apex_tool::Tool, offered: &mut std::collections::BTreeSet<String>) {
    use apex_core::entry::RuleAction;
    let wanted: Vec<String> = converters::exts(t.meta())
        .into_iter()
        .filter(|e| !converters::DEFAULTS.iter().any(|(d, _)| d == e))
        .collect();
    let mut have = offered.clone();
    for r in t.meta().rules.values() {
        let r = &r.rule;
        if r.verb != "Preview" || r.action != RuleAction::Tool("preview".into()) || r.start.is_none() {
            continue;
        }
        if let Some(e) = r.file.as_deref().and_then(converters::ext_of_pattern) {
            have.insert(e);
        }
    }
    for ext in wanted.into_iter().filter(|e| !have.contains(e)) {
        let rule = apex_tool::Rule::verb("Preview")
            .file(&converters::pattern_of_ext(&ext))
            .kind(WinKind::File)
            .priority(-10)
            .start("apex tool preview");
        if t.offer_lasting(rule).is_ok() {
            offered.insert(ext);
        }
    }
}

#[cfg(test)]
mod outline_tests {
    use super::outline_of;

    #[test]
    fn a_documents_headings_are_its_outline_each_under_its_links_name() {
        let text = "# Guide\n\nwords\n\n## Getting Started\n\n```\n# not one\n```\n\n## Use\n\n### Use\n\nUnderlined\n----------\n\n## Named {#Intro}\n\n## !!!\n";
        let got: Vec<(u8, String, Option<String>)> = outline_of(text).into_iter().map(|i| (i.level, i.title, i.id)).collect();
        let s = |x: &str| Some(x.to_string());
        assert_eq!(
            got,
            vec![
                (1, "Guide".into(), s("guide")),
                (2, "Getting Started".into(), s("getting-started")),
                (2, "Use".into(), s("use")),
                // a repeat numbered, as GitHub numbers it
                (3, "Use".into(), s("use-1")),
                (2, "Underlined".into(), s("underlined")),
                // the name a heading gives itself, and its words without it
                (2, "Named".into(), s("intro")),
                // nothing to make a name of: its place in the outline
                (2, "!!!".into(), None),
            ]
        );
        // each where its line starts, in runes
        let at: Vec<usize> = outline_of("é\n# One\n## Two\n").into_iter().map(|i| i.at).collect();
        assert_eq!(at, vec![2, 8]);
        assert!(outline_of("plain words\n").is_empty());
    }
}

#[cfg(test)]
mod heading_tests {
    use super::headings;

    #[test]
    fn a_documents_headings_are_its_outline() {
        let text = "# Interface audit\n\nSome words.\n\n## Fixed ##\n\n```\n# not one\n```\n\n### What was *shown* and `done`\n\nÜber\n====\n\nUnder\n---\n\n- an item\n---\n\n#hash tag\n####### seven\n";
        let got = headings(text);
        let at = |needle: &str| text[..text.find(needle).unwrap()].chars().count();
        assert_eq!(
            got,
            vec![
                (1, "Interface audit".to_string(), 0),
                (2, "Fixed".to_string(), at("## Fixed")),
                (3, "What was shown and done".to_string(), at("### What")),
                (1, "Über".to_string(), at("Über")),
                (2, "Under".to_string(), at("Under\n---")),
            ],
            "its headings, by # and by underline: not a comment in code, a rule under a list, a word with a hash, or seven of them"
        );
        assert!(headings("").is_empty() && headings("plain\n\nwords\n").is_empty());
    }
}
