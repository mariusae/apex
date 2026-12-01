//! `View` (⌘↩) on a file's window, against a daemon: markdown a lens on
//! the file's own buffer drawn as a document; markdown a document cannot
//! draw, or with a converter of the user's, a page as before.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use apex_core::*;
use apex_server::daemon::Daemon;
use apex_server::proto::ClientMsg;
use apex_server::remote::Remote;
use apex_server::Proposal;

const T: Duration = Duration::from_secs(5);

/// `apex md`, the default converter, is a command the shell finds: here
/// a stand-in (`cat`) first on the path, so no installed apex is run.
fn stand_in_apex() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        use std::os::unix::fs::PermissionsExt;
        let bin = std::env::temp_dir().join(format!("apex-view-test-bin-{}", std::process::id()));
        std::fs::create_dir_all(&bin).unwrap();
        let apex = bin.join("apex");
        std::fs::write(&apex, "#!/bin/sh\nexec cat\n").unwrap();
        std::fs::set_permissions(&apex, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default()));
    });
}

fn daemon() -> PathBuf {
    stand_in_apex();
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("apex-view-test-{}-{n}.sock", std::process::id()));
    let p = path.clone();
    std::thread::spawn(move || Daemon::run_with(&p, "main", None).unwrap());
    let deadline = Instant::now() + T;
    while !path.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    path
}

fn until(c: &mut Remote, mut done: impl FnMut(&Remote) -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if done(c) {
            return true;
        }
        let _ = c.step(Duration::from_millis(20));
    }
    done(c)
}

/// A session with `name` (holding `text`) on disk and open in a window:
/// the socket, a client, the file's path and its window.
fn open(name: &str, text: &str) -> (PathBuf, Remote, String, WindowId) {
    let sock = daemon();
    let dir = PathBuf::from(format!("{}.d", sock.display()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(name);
    std::fs::write(&file, text).unwrap();
    let path = file.display().to_string();
    let mut c = Remote::connect_as(&sock, "main", "watcher", AttachmentKind::Tool).unwrap();
    let _ = c.propose(Proposal::Goto { loc: Loc { session: None, name: path.clone(), pos: Pos::Keep } }, T);
    assert!(until(&mut c, |c| c.node.window_of(&path, WinKind::File).is_some()), "{path} open");
    let w = c.node.window_of(&path, WinKind::File).unwrap();
    (sock, c, path, w)
}

/// `View` asked in `base`, as the resident tool answers it: the tool on
/// a thread, what it returned sent when it ends.
fn view(sock: &Path, path: &str, base: WindowId) -> Receiver<Result<(), String>> {
    let (tx, rx) = channel();
    let (sock, path) = (sock.to_path_buf(), path.to_string());
    std::thread::spawn(move || {
        let _ = tx.send(apex_tool_preview::run_lens(&sock, "main", &path, base));
    });
    rx
}

/// The tool ended, the client kept reading meanwhile.
fn ended(c: &mut Remote, tool: &Receiver<Result<(), String>>) -> Option<Result<(), String>> {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if let Ok(r) = tool.try_recv() {
            return Some(r);
        }
        let _ = c.step(Duration::from_millis(20));
    }
    None
}

fn buffer_of(c: &Remote, w: WindowId) -> Option<BufferId> {
    c.node.state.window(w).ok().and_then(|x| x.body_buffer())
}

fn origin(c: &Remote, w: WindowId) -> Option<usize> {
    let b = c.node.state.buffer(buffer_of(c, w)?).ok()?;
    b.views.get(&ViewId::Body(w)).map(|v| v.origin)
}

fn line_start(c: &Remote, w: WindowId, line: usize) -> usize {
    c.node.state.buffer(buffer_of(c, w).unwrap()).unwrap().text.line_start(line - 1)
}

/// The document lens on `w`, once it is all it will be: on the file's
/// buffer, drawn as a document, its `View` the tool's.
fn document(c: &Remote, w: WindowId) -> Option<WindowId> {
    let l = c.node.state.layout.lens_of(w)?;
    let ruled = c.node.state.meta.rules.values().any(|r| r.rule.verb == "View" && r.rule.win == Some(l));
    (c.node.state.window(l).is_ok_and(|x| x.doc) && ruled).then_some(l)
}

/// The page lens on `w`, its `View` the tool's.
fn page(c: &Remote, w: WindowId) -> Option<WindowId> {
    let l = c.node.state.layout.lens_of(w)?;
    let ruled = c.node.state.meta.rules.values().any(|r| r.rule.verb == "View" && r.rule.win == Some(l));
    (c.node.window_kind(l) == WinKind::Page && ruled).then_some(l)
}

fn long() -> String {
    (1..=60).map(|i| format!("para {i}\n\n")).collect()
}

#[test]
fn view_on_a_markdown_file_is_a_lens_on_its_own_buffer_drawn_as_a_document() {
    let (sock, mut c, path, w) = open("long.md", &long());
    let buf = buffer_of(&c, w).unwrap();
    // the window showing from line 21
    let at = line_start(&c, w, 21);
    c.propose(Proposal::Origin { view: ViewId::Body(w), at }, T).unwrap();
    let before = c.node.state.buffer(buf).unwrap().version;
    let tool = view(&sock, &path, w);
    assert!(until(&mut c, |c| document(c, w).is_some() && origin(c, document(c, w).unwrap()) == Some(at)), "a document lens on the file's window, where it was showing");
    let lens = document(&c, w).unwrap();
    assert!(c.node.state.layout.place_of(w).is_none(), "the file under its lens");
    // the same buffer, as the file it is: no page, no copy
    assert_eq!(buffer_of(&c, lens), Some(buf));
    assert_eq!(c.node.window_kind(lens), WinKind::File);
    assert_eq!(c.node.window_path(lens), path);
    assert!(c.node.window_of(&path, WinKind::Page).is_none(), "no page of it");
    assert!(c.node.read_only(ViewId::Body(lens)) && !c.node.read_only(ViewId::Body(w)), "read only where it is a document");
    assert!(!c.node.state.window(w).unwrap().doc, "the file's own window is text");
    // the buffer as it was: clean, not a rune written, nothing selected
    let b = c.node.state.buffer(buf).unwrap();
    assert!(!b.dirty(), "the file still clean");
    assert_eq!((b.version, b.text.to_string()), (before, long()));
    assert_eq!(c.node.selection(ViewId::Body(lens)).map(|(q0, q1)| q1 - q0).unwrap(), 0, "no selection in the lens");
    assert_eq!(origin(&c, w), Some(at), "the window under it not moved");
    // View in the file's tag is the session's still; in the lens, ours
    // alone to answer: the lens scrolled (as a client scrolls a text),
    // then View in it
    let top = line_start(&c, w, 41);
    c.propose(Proposal::Origin { view: ViewId::Body(lens), at: top }, T).unwrap();
    c.propose(Proposal::Exec { ctx: ExecCtx::Window(lens), text: "View".into() }, T).unwrap();
    assert!(until(&mut c, |c| c.node.state.window(lens).is_err() && c.node.state.layout.place_of(w).is_some() && origin(c, w) == Some(top)), "the lens gone, the window back at the line the lens showed: {:?} want {top}", origin(&c, w));
    assert!(c.node.state.layout.lens_of(w).is_none(), "and no lens made over it by the session's rule");
    assert_eq!(ended(&mut c, &tool), Some(Ok(())), "the tool goes with its lens");
    let b = c.node.state.buffer(buf).unwrap();
    assert!(!b.dirty() && b.text.to_string() == long(), "the file as it was");
}

#[test]
fn a_document_lens_is_the_files_text_as_it_is_edited_and_goes_though_the_file_is_not_put() {
    let (sock, mut c, path, w) = open("notes.md", "# Notes\n\none\n");
    let buf = buffer_of(&c, w).unwrap();
    let tool = view(&sock, &path, w);
    assert!(until(&mut c, |c| document(c, w).is_some()), "a document lens");
    let lens = document(&c, w).unwrap();
    // the file edited (by Edit, an agent, another window): the lens is
    // the same text, with nothing rendered; and now it needs a page, it
    // stays the document it was made as
    let version = c.node.state.buffer(buf).unwrap().version;
    c.propose(Proposal::ReplaceRange { select: false, dir: None, buffer: buf, version, q0: 0, q1: 0, text: "<div>new</div>\n\n".into() }, T).unwrap();
    assert!(until(&mut c, |c| c.node.state.buffer(buf).is_ok_and(|b| b.dirty())));
    let settled = Instant::now() + Duration::from_millis(400);
    while Instant::now() < settled {
        let _ = c.step(Duration::from_millis(20));
    }
    assert_eq!(document(&c, w), Some(lens), "the lens stays, a document");
    assert_eq!(buffer_of(&c, lens), Some(buf));
    assert!(tool.try_recv().is_err(), "the tool waiting");
    // View: gone, with no warning for the text not put (the file's
    // window has it)
    c.propose(Proposal::Exec { ctx: ExecCtx::Window(lens), text: "View".into() }, T).unwrap();
    assert!(until(&mut c, |c| c.node.state.window(lens).is_err() && c.node.state.layout.place_of(w).is_some()), "the lens gone");
    assert_eq!(ended(&mut c, &tool), Some(Ok(())));
    let b = c.node.state.buffer(buf).unwrap();
    assert!(b.dirty() && b.text.to_string() == "<div>new</div>\n\n# Notes\n\none\n", "the edit kept, not put");
}

#[test]
fn the_tool_goes_when_its_document_lens_or_the_file_under_it_is_deleted() {
    // the lens deleted (Del in it)
    let (sock, mut c, path, w) = open("a.md", "# A\n");
    let tool = view(&sock, &path, w);
    assert!(until(&mut c, |c| document(c, w).is_some()), "a document lens");
    let lens = document(&c, w).unwrap();
    c.propose(Proposal::Exec { ctx: ExecCtx::Window(lens), text: "Del".into() }, T).unwrap();
    assert!(until(&mut c, |c| c.node.state.window(lens).is_err()), "the lens deleted");
    assert_eq!(ended(&mut c, &tool), Some(Ok(())), "the tool goes with its lens");
    assert!(c.node.state.layout.place_of(w).is_some() && buffer_of(&c, w).is_some(), "the file's window stays");
    // View once more: a lens again; the file's window deleted takes it
    let tool = view(&sock, &path, w);
    assert!(until(&mut c, |c| document(c, w).is_some()), "a document lens again");
    let lens = document(&c, w).unwrap();
    c.propose(Proposal::Exec { ctx: ExecCtx::Window(w), text: "Delete".into() }, T).unwrap();
    assert!(until(&mut c, |c| c.node.state.window(w).is_err() && c.node.state.window(lens).is_err()), "the file's window gone, its lens with it");
    assert_eq!(ended(&mut c, &tool), Some(Ok(())), "the tool goes with the file's window");
}

#[test]
fn a_document_lens_is_its_tools_attachments_which_stays_while_it_stands() {
    // a lens goes with its maker's attachment (the session's doing, tested
    // there): so the tool stays attached, and does nothing else
    let (sock, mut c, path, w) = open("b.md", "# B\n");
    let tool = view(&sock, &path, w);
    assert!(until(&mut c, |c| document(c, w).is_some()), "a document lens");
    let lens = document(&c, w).unwrap();
    assert!(c.node.state.layout.lenses.iter().any(|l| l.lens == lens && c.node.state.meta.attachments.get(&l.by).is_some_and(|a| a.name == "preview-file")), "the lens the tool's attachment's");
    assert!(tool.try_recv().is_err(), "the tool attached while its lens stands");
}

/// `View` on `name` holding `text` is a page lens, as it was before
/// documents: a page of the file's name, not the file's buffer, not drawn
/// as a document.
fn is_a_page(name: &str, text: &str) {
    let (sock, mut c, path, w) = open(name, text);
    let buf = buffer_of(&c, w).unwrap();
    let tool = view(&sock, &path, w);
    assert!(until(&mut c, |c| page(c, w).is_some()), "{name}: a page lens on the file's window; lens {:?}", c.node.state.layout.lens_of(w).map(|l| c.node.window_kind(l)));
    let lens = page(&c, w).unwrap();
    assert!(!c.node.state.window(lens).unwrap().doc, "{name}: a page, no document");
    assert_ne!(buffer_of(&c, lens), Some(buf), "{name}: the page's own buffer");
    assert_eq!(c.node.window_of(&path, WinKind::Page), Some(lens));
    // the stand-in converter is cat: the page is the file's text, rendered
    assert!(until(&mut c, |c| buffer_of(c, lens).and_then(|b| c.node.state.buffer(b).ok()).is_some_and(|b| b.text.to_string() == text)), "{name}: rendered through the converter");
    // and View on the page takes it away, the tool with it
    c.propose(Proposal::Exec { ctx: ExecCtx::Window(lens), text: "View".into() }, T).unwrap();
    assert!(until(&mut c, |c| c.node.state.window(lens).is_err() && c.node.state.layout.place_of(w).is_some()), "{name}: the page gone");
    assert_eq!(ended(&mut c, &tool), Some(Ok(())), "{name}");
    assert!(!c.node.state.buffer(buf).unwrap().dirty());
}

/// (A kind of diagram no document draws: one that it does -- a flowchart,
/// once `apex_mermaid` reads them -- leaves the file a document.)
#[test]
fn markdown_with_a_mermaid_diagram_a_document_cannot_draw_is_a_page() {
    is_a_page("diagram.md", "# D\n\n```mermaid\ngantt\n  title A plan\n  section One\n  a :a1, 2024-01-01, 30d\n```\n");
}

#[test]
fn markdown_with_a_block_of_html_is_a_page() {
    is_a_page("html.md", "# H\n\n<table>\n<tr><td>a</td><td>b</td></tr>\n</table>\n\ntext\n");
}

#[test]
fn a_file_that_is_not_markdown_is_a_page() {
    is_a_page("plain.html", "<h1>P</h1>\n<p>text</p>\n");
}

#[test]
fn markdown_with_a_converter_of_the_users_is_a_page() {
    let (sock, mut c, path, w) = open("mine.md", "# Mine\n\nplain markdown\n");
    c.send(&ClientMsg::Set { key: "Preview.md".into(), value: "sed 's/plain/PLAIN/'".into(), attachment: None });
    assert!(until(&mut c, |c| c.node.state.meta.setting(c.attachment(), "Preview.md").is_some()), "the setting in");
    let tool = view(&sock, &path, w);
    assert!(until(&mut c, |c| page(c, w).is_some()), "a page lens; lens {:?}", c.node.state.layout.lens_of(w).map(|l| c.node.window_kind(l)));
    let lens = page(&c, w).unwrap();
    assert!(!c.node.state.window(lens).unwrap().doc);
    assert!(until(&mut c, |c| buffer_of(c, lens).and_then(|b| c.node.state.buffer(b).ok()).is_some_and(|b| b.text.to_string().contains("PLAIN markdown"))), "through the user's converter");
    c.propose(Proposal::Exec { ctx: ExecCtx::Window(lens), text: "View".into() }, T).unwrap();
    assert!(until(&mut c, |c| c.node.state.window(lens).is_err()), "the page gone");
    assert_eq!(ended(&mut c, &tool), Some(Ok(())));
}

#[test]
fn markdown_with_mathematics_is_a_document() {
    let (sock, mut c, path, w) = open("math.md", "# M\n\n$$\nx = \\frac{a}{b}\n$$\n\nand $x$ in a line\n");
    let tool = view(&sock, &path, w);
    assert!(until(&mut c, |c| document(c, w).is_some()), "a document lens; lens {:?}", c.node.state.layout.lens_of(w).map(|l| c.node.window_kind(l)));
    let lens = document(&c, w).unwrap();
    assert_eq!(buffer_of(&c, lens), buffer_of(&c, w));
    c.propose(Proposal::Exec { ctx: ExecCtx::Window(lens), text: "View".into() }, T).unwrap();
    assert_eq!(ended(&mut c, &tool), Some(Ok(())));
}

#[test]
fn inline_html_and_the_word_mermaid_leave_markdown_a_document() {
    let (sock, mut c, path, w) = open("inline.md", "# I\n\na<br>b, <kbd>cmd</kbd>; a mermaid diagram is not here, nor is $5\n\n```sh\necho $$\n```\n");
    let tool = view(&sock, &path, w);
    assert!(until(&mut c, |c| document(c, w).is_some()), "a document lens; lens {:?}", c.node.state.layout.lens_of(w).map(|l| c.node.window_kind(l)));
    let lens = document(&c, w).unwrap();
    assert_eq!(buffer_of(&c, lens), buffer_of(&c, w));
    c.propose(Proposal::Exec { ctx: ExecCtx::Window(lens), text: "View".into() }, T).unwrap();
    assert_eq!(ended(&mut c, &tool), Some(Ok(())));
}
