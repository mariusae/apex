//! `View` (⌘↩) on a file's window, against a daemon: markdown a lens on
//! the file's own buffer drawn as a document; markdown a document cannot
//! draw, or with a converter of the user's, a page as before. The lens
//! is a face of the file's window called `preview`: no window of its own.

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

fn buffer_of(c: &Remote, at: impl Into<FaceRef>) -> Option<BufferId> {
    c.node.pane(at).and_then(|x| x.body_buffer())
}

/// Where body `at` shows from: its own view's origin, a face's apart
/// from its window's.
fn origin(c: &Remote, at: impl Into<FaceRef>) -> Option<usize> {
    let at = at.into();
    let b = c.node.state.buffer(buffer_of(c, at)?).ok()?;
    b.views.get(&at.view()).map(|v| v.origin)
}

fn line_start(c: &Remote, w: WindowId, line: usize) -> usize {
    c.node.state.buffer(buffer_of(c, w).unwrap()).unwrap().text.line_start(line - 1)
}

/// The face called `preview` on `w`, when it is the one showing.
fn preview(c: &Remote, w: WindowId) -> Option<FaceRef> {
    let f = c.node.state.window(w).ok()?.top()?;
    let face = FaceRef::of(w, f.id);
    (f.name == "preview" && c.node.shown(w) == face).then_some(face)
}

fn ruled(c: &Remote, face: FaceRef) -> bool {
    c.node.state.meta.rules.values().any(|r| r.rule.verb == "View" && r.rule.win == Some(face))
}

/// The document face on `w`, once it is all it will be: on the file's
/// buffer, drawn as a document, its `View` the tool's.
fn document(c: &Remote, w: WindowId) -> Option<FaceRef> {
    let face = preview(c, w)?;
    (c.node.pane(face).is_some_and(|x| x.doc) && ruled(c, face)).then_some(face)
}

/// The page face on `w`, its `View` the tool's.
fn page(c: &Remote, w: WindowId) -> Option<FaceRef> {
    let face = preview(c, w)?;
    (c.node.kind_of(face) == WinKind::Page && ruled(c, face)).then_some(face)
}

/// What `w` shows, for a failure to say.
fn showing(c: &Remote, w: WindowId) -> (FaceRef, WinKind) {
    (c.node.shown(w), c.node.window_kind(w))
}

/// The windows with a body at `path`: the file's, and no second one for
/// its preview.
fn windows_at(c: &Remote, path: &str) -> Vec<WindowId> {
    c.node.state.windows.values().filter(|x| x.bodies().any(|(at, _)| c.node.path_of(at) == path)).map(|x| x.id).collect()
}

/// The preview on `w` gone: no face on the window, its own body showing
/// in the place it kept.
fn bare(c: &Remote, w: WindowId) -> bool {
    c.node.state.window(w).is_ok_and(|x| x.faces.is_empty()) && c.node.shown(w) == FaceRef::body(w) && c.node.state.layout.place_of(w).is_some()
}

fn long() -> String {
    (1..=60).map(|i| format!("para {i}\n\n")).collect()
}

#[test]
fn view_on_a_markdown_file_is_a_lens_on_its_own_buffer_drawn_as_a_document() {
    let (sock, mut c, path, w) = open("long.md", &long());
    let buf = buffer_of(&c, w).unwrap();
    let windows = c.node.state.windows.len();
    // the window showing from line 21
    let at = line_start(&c, w, 21);
    c.propose(Proposal::Origin { view: ViewId::Body(w), at }, T).unwrap();
    let before = c.node.state.buffer(buf).unwrap().version;
    let tool = view(&sock, &path, w);
    assert!(until(&mut c, |c| document(c, w).is_some() && origin(c, document(c, w).unwrap()) == Some(at)), "a document face on the file's window, where it was showing");
    let face = document(&c, w).unwrap();
    // one window, the file's, in its place: the preview a face of it
    assert_eq!(c.node.state.windows.len(), windows, "no window made for the preview");
    assert_eq!(windows_at(&c, &path), vec![w], "one window for the file");
    assert!(c.node.state.layout.place_of(w).is_some(), "the file's window where it was");
    let faces: Vec<&str> = c.node.state.window(w).unwrap().faces.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(faces, vec!["preview"], "one face, called preview");
    assert_eq!(c.node.shown(w), face, "and it is what shows");
    assert_eq!(c.node.name_of(face), format!("{path}%preview"));
    assert_eq!(c.node.name_of(w), path);
    // the same buffer, as the file it is: no page, no copy
    assert_eq!(buffer_of(&c, face), Some(buf));
    assert_eq!(c.node.kind_of(face), WinKind::File);
    assert_eq!(c.node.path_of(face), path);
    assert_eq!(c.node.window_of(&path, WinKind::File), Some(w));
    assert!(c.node.body_at(&path, WinKind::Page).is_none(), "no page of it");
    assert!(c.node.read_only(face.view()) && !c.node.read_only(ViewId::Body(w)), "read only where it is a document");
    assert!(c.node.window_doc(w) && !c.node.state.window(w).unwrap().doc, "the face a document, the file's own body text");
    // the buffer as it was: clean, not a rune written, nothing selected
    let b = c.node.state.buffer(buf).unwrap();
    assert!(!b.dirty(), "the file still clean");
    assert_eq!((b.version, b.text.to_string()), (before, long()));
    assert_eq!(c.node.selection(face.view()).unwrap(), (at, at), "no selection in the face");
    assert_eq!(origin(&c, w), Some(at), "the body under it not moved");
    // two views of one buffer, each its own dot: text selected in the
    // file's own body is not selected in the face
    let (q0, q1) = (line_start(&c, w, 3), line_start(&c, w, 4));
    c.propose(Proposal::Select { view: ViewId::Body(w), q0, q1 }, T).unwrap();
    assert!(until(&mut c, |c| c.node.selection(ViewId::Body(w)).ok() == Some((q0, q1))));
    assert_eq!(c.node.selection(face.view()).unwrap(), (at, at), "the face's dot its own");
    // View in the file's own body is the session's still; in the face,
    // ours alone to answer: the face scrolled (as a client scrolls a
    // text), then View in it
    let top = line_start(&c, w, 41);
    c.propose(Proposal::Origin { view: face.view(), at: top }, T).unwrap();
    assert!(until(&mut c, |c| origin(c, face) == Some(top)));
    assert_eq!(origin(&c, w), Some(at), "the face's origin its own: the body under it not moved");
    c.propose(Proposal::Exec { ctx: face.ctx(), text: "View".into() }, T).unwrap();
    assert!(until(&mut c, |c| c.node.face(face).is_none() && bare(c, w) && origin(c, w) == Some(top)), "the face gone, the window back at the line the face showed: {:?} want {top}", origin(&c, w));
    assert_eq!(ended(&mut c, &tool), Some(Ok(())), "the tool goes with its face");
    assert!(bare(&c, w), "and no face put on it by the session's rule");
    assert_eq!(c.node.state.windows.len(), windows);
    assert_eq!(c.node.selection(ViewId::Body(w)).unwrap(), (q0, q1), "the file's dot as it was left");
    let b = c.node.state.buffer(buf).unwrap();
    assert!(!b.dirty() && b.text.to_string() == long(), "the file as it was");
}

#[test]
fn a_document_lens_is_the_files_text_as_it_is_edited_and_goes_though_the_file_is_not_put() {
    let (sock, mut c, path, w) = open("notes.md", "# Notes\n\none\n");
    let buf = buffer_of(&c, w).unwrap();
    let tool = view(&sock, &path, w);
    assert!(until(&mut c, |c| document(c, w).is_some()), "a document face");
    let face = document(&c, w).unwrap();
    // the file edited (by Edit, an agent, another window): the face is
    // the same text, with nothing rendered; and now it needs a page, it
    // stays the document it was made as
    let version = c.node.state.buffer(buf).unwrap().version;
    c.propose(Proposal::ReplaceRange { select: false, dir: None, buffer: buf, version, q0: 0, q1: 0, text: "<div>new</div>\n\n".into() }, T).unwrap();
    assert!(until(&mut c, |c| c.node.state.buffer(buf).is_ok_and(|b| b.dirty())));
    let settled = Instant::now() + Duration::from_millis(400);
    while Instant::now() < settled {
        let _ = c.step(Duration::from_millis(20));
    }
    assert_eq!(document(&c, w), Some(face), "the face stays, a document");
    assert_eq!(buffer_of(&c, face), Some(buf));
    assert!(tool.try_recv().is_err(), "the tool waiting");
    // View: gone at once, with no warning for the text not put (the
    // file's window has it)
    c.propose(Proposal::Exec { ctx: face.ctx(), text: "View".into() }, T).unwrap();
    assert!(until(&mut c, |c| c.node.face(face).is_none() && bare(c, w)), "the face gone");
    assert_eq!(ended(&mut c, &tool), Some(Ok(())));
    assert_eq!(windows_at(&c, &path), vec![w], "the file's window stays");
    let b = c.node.state.buffer(buf).unwrap();
    assert!(b.dirty() && b.text.to_string() == "<div>new</div>\n\n# Notes\n\none\n", "the edit kept, not put");
}

#[test]
fn the_tool_goes_when_its_document_lens_or_the_file_under_it_is_deleted() {
    // the face taken away (its × in the tag: Del in it would close the
    // window)
    let (sock, mut c, path, w) = open("a.md", "# A\n");
    let tool = view(&sock, &path, w);
    assert!(until(&mut c, |c| document(c, w).is_some()), "a document face");
    let face = document(&c, w).unwrap();
    c.propose(Proposal::Unface { face }, T).unwrap();
    assert!(until(&mut c, |c| c.node.face(face).is_none()), "the face deleted");
    assert_eq!(ended(&mut c, &tool), Some(Ok(())), "the tool goes with its face");
    assert!(bare(&c, w) && buffer_of(&c, w).is_some(), "the file's window stays");
    // View once more: a face again; the file's window deleted takes it
    let tool = view(&sock, &path, w);
    assert!(until(&mut c, |c| document(c, w).is_some()), "a document face again");
    let face = document(&c, w).unwrap();
    c.propose(Proposal::Exec { ctx: ExecCtx::Window(w), text: "Delete".into() }, T).unwrap();
    assert!(until(&mut c, |c| c.node.state.window(w).is_err() && c.node.face(face).is_none()), "the file's window gone, its face with it");
    assert_eq!(ended(&mut c, &tool), Some(Ok(())), "the tool goes with the file's window");
}

#[test]
fn a_document_lens_is_its_tools_attachments_which_stays_while_it_stands() {
    // a face goes with its maker's attachment (the session's doing, tested
    // there): so the tool stays attached, and does nothing else
    let (sock, mut c, path, w) = open("b.md", "# B\n");
    let tool = view(&sock, &path, w);
    assert!(until(&mut c, |c| document(c, w).is_some()), "a document face");
    let face = document(&c, w).unwrap();
    assert!(c.node.face(face).is_some_and(|f| c.node.state.meta.attachments.get(&f.by).is_some_and(|a| a.name == "preview-file")), "the face the tool's attachment's");
    assert!(tool.try_recv().is_err(), "the tool attached while its face stands");
}

/// `View` on `name` holding `text` is a page lens, as it was before
/// documents: a page of the file's name, not the file's buffer, not drawn
/// as a document; a face of the file's window, as a document is.
fn is_a_page(name: &str, text: &str) {
    let (sock, mut c, path, w) = open(name, text);
    let buf = buffer_of(&c, w).unwrap();
    let windows = c.node.state.windows.len();
    let tool = view(&sock, &path, w);
    assert!(until(&mut c, |c| page(c, w).is_some()), "{name}: a page face on the file's window; showing {:?}", showing(&c, w));
    let face = page(&c, w).unwrap();
    assert!(!c.node.pane(face).unwrap().doc, "{name}: a page, no document");
    assert_ne!(buffer_of(&c, face), Some(buf), "{name}: the page's own buffer");
    // one window: the file's own body under the page, which shows
    assert_eq!(c.node.state.windows.len(), windows, "{name}: no window made for the preview");
    assert_eq!(windows_at(&c, &path), vec![w], "{name}: one window for the file");
    assert_eq!(c.node.shown(w), face, "{name}: the page showing");
    assert_eq!(c.node.name_of(face), format!("{path}%preview"), "{name}");
    assert_eq!(c.node.body_at(&path, WinKind::Page), Some(face));
    assert_eq!((c.node.window_of(&path, WinKind::File), c.node.window_of(&path, WinKind::Page)), (Some(w), None), "{name}: the window the file's, its own body the text");
    assert_eq!(c.node.window_kind(w), WinKind::Page, "{name}: what the window shows is the page");
    // the stand-in converter is cat: the page is the file's text, rendered
    assert!(until(&mut c, |c| buffer_of(c, face).and_then(|b| c.node.state.buffer(b).ok()).is_some_and(|b| b.text.to_string() == text)), "{name}: rendered through the converter");
    // and View on the page takes it away, the tool with it
    c.propose(Proposal::Exec { ctx: face.ctx(), text: "View".into() }, T).unwrap();
    assert!(until(&mut c, |c| c.node.face(face).is_none() && bare(c, w)), "{name}: the page gone");
    assert_eq!(ended(&mut c, &tool), Some(Ok(())), "{name}");
    assert_eq!(c.node.state.windows.len(), windows, "{name}");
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
    assert!(until(&mut c, |c| page(c, w).is_some()), "a page face; showing {:?}", showing(&c, w));
    let face = page(&c, w).unwrap();
    assert!(!c.node.pane(face).unwrap().doc);
    assert!(until(&mut c, |c| buffer_of(c, face).and_then(|b| c.node.state.buffer(b).ok()).is_some_and(|b| b.text.to_string().contains("PLAIN markdown"))), "through the user's converter");
    c.propose(Proposal::Exec { ctx: face.ctx(), text: "View".into() }, T).unwrap();
    assert!(until(&mut c, |c| c.node.face(face).is_none() && bare(c, w)), "the page gone");
    assert_eq!(ended(&mut c, &tool), Some(Ok(())));
}

#[test]
fn markdown_with_mathematics_is_a_document() {
    let (sock, mut c, path, w) = open("math.md", "# M\n\n$$\nx = \\frac{a}{b}\n$$\n\nand $x$ in a line\n");
    let tool = view(&sock, &path, w);
    assert!(until(&mut c, |c| document(c, w).is_some()), "a document face; showing {:?}", showing(&c, w));
    let face = document(&c, w).unwrap();
    assert_eq!(buffer_of(&c, face), buffer_of(&c, w));
    c.propose(Proposal::Exec { ctx: face.ctx(), text: "View".into() }, T).unwrap();
    assert_eq!(ended(&mut c, &tool), Some(Ok(())));
    assert!(until(&mut c, |c| bare(c, w)), "the face gone");
}

#[test]
fn inline_html_and_the_word_mermaid_leave_markdown_a_document() {
    let (sock, mut c, path, w) = open("inline.md", "# I\n\na<br>b, <kbd>cmd</kbd>; a mermaid diagram is not here, nor is $5\n\n```sh\necho $$\n```\n");
    let tool = view(&sock, &path, w);
    assert!(until(&mut c, |c| document(c, w).is_some()), "a document face; showing {:?}", showing(&c, w));
    let face = document(&c, w).unwrap();
    assert_eq!(buffer_of(&c, face), buffer_of(&c, w));
    c.propose(Proposal::Exec { ctx: face.ctx(), text: "View".into() }, T).unwrap();
    assert_eq!(ended(&mut c, &tool), Some(Ok(())));
    assert!(until(&mut c, |c| bare(c, w)), "the face gone");
}
