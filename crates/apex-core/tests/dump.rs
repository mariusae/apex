//! A session written down and made again (`dump`): the same windows,
//! texts and tiling, under new ids.

use std::collections::BTreeMap;

use apex_core::dump::{self, Dump, Host};
use apex_core::*;

fn session() -> (Log, Node, ColumnId) {
    let mut log = Log::new();
    let (a, _) = log.attach(AttachmentKind::Ui, "ui");
    let mut node = Node::new(a);
    node.catch_up(&log).unwrap();
    let col = node.init_session(&mut log).unwrap();
    (log, node, col)
}

/// A fresh session's node, nothing laid out yet, as the daemon makes
/// one to load a dump into.
fn bare() -> (Log, Node) {
    let mut log = Log::new();
    let (a, _) = log.attach(AttachmentKind::Ui, "ui");
    let mut node = Node::new(a);
    node.catch_up(&log).unwrap();
    (log, node)
}

/// The disk as the loader finds it; no terminals.
struct Disk(BTreeMap<String, String>);

impl Host for Disk {
    fn read(&mut self, name: &str) -> Option<(String, String)> {
        self.0.get(name).map(|t| (name.to_string(), t.clone()))
    }
    fn term(&mut self, _: &mut Log, _: &str, _: &str, _: Option<&dump::DumpResume>) -> Option<TermId> {
        None
    }
}

fn file(log: &mut Log, node: &mut Node, col: ColumnId, name: &str, text: &str) -> WindowId {
    let b = node.create_buffer(log, name, text, Some(Text::new(text).content_hash())).unwrap();
    node.open_window(log, col, b).unwrap()
}

fn body(node: &Node, w: WindowId) -> &apex_core::buffer::Buffer {
    node.state.buffer(node.state.window(w).unwrap().body_buffer().unwrap()).unwrap()
}

fn named(node: &Node, name: &str) -> Vec<WindowId> {
    node.state.windows.values().filter(|w| w.body_buffer().is_some_and(|b| node.state.buffer(b).unwrap().name == name)).map(|w| w.id).collect()
}

/// Each column's windows by name, top to bottom, and the stash's.
fn tiling(node: &Node) -> (Vec<Vec<String>>, Vec<String>) {
    let name = |w: WindowId| node.state.window(w).ok().and_then(|x| x.body_buffer()).map(|b| node.state.buffer(b).unwrap().name.clone()).unwrap_or_default();
    let cols = node.state.layout.cols.iter().map(|c| c.wins.iter().map(|s| name(s.window)).collect()).collect();
    (cols, node.state.layout.stash.iter().map(|s| name(s.slot.window)).collect())
}

/// Through its text, as the daemon writes it and reads it back.
fn again(d: &Dump) -> Dump {
    serde_json::from_str(&serde_json::to_string(d).unwrap()).unwrap()
}

#[test]
fn a_session_is_made_again_as_it_was() {
    let (mut log, mut node, col) = session();
    let first = node.state.layout.cols[0].id;
    let clean = file(&mut log, &mut node, col, "/w/clean.txt", "as on disk\n");
    let dirty = file(&mut log, &mut node, col, "/w/dirty.txt", "old\n");
    node.select(&mut log, ViewId::Body(dirty), 0, 0).unwrap();
    node.insert(&mut log, ViewId::Body(dirty), "new ").unwrap();
    let scratch = node.new_window_as(&mut log, first, "/w/+notes", "nowhere else\n", &Spec::scratch(None)).unwrap();
    let copy = node.zerox(&mut log, clean).unwrap();
    // a tag with the user's words in it, a selection, a font
    let tag = node.state.window(scratch).unwrap().tag;
    node.set_content(&mut log, tag, "Look Put mk ").unwrap();
    node.select(&mut log, ViewId::Body(scratch), 3, 7).unwrap();
    node.append(&mut log, Shard::Window(scratch), Op::Window(WindowOp::Font { mono: true })).unwrap();
    node.stash_window(&mut log, copy).unwrap();
    let was = tiling(&node);

    let d = again(&dump::dump(&node.state, &mut |_| None));
    // what is on disk as it was read is not written
    let text_of = |n: &str| d.buffers.iter().find(|b| b.name == n).unwrap().text.clone();
    assert_eq!(text_of("/w/clean.txt"), None);
    assert_eq!(text_of("/w/dirty.txt").as_deref(), Some("new old\n"));

    let (mut log2, mut node2) = bare();
    let mut disk = Disk(BTreeMap::from([("/w/clean.txt".into(), "as on disk\n".into()), ("/w/dirty.txt".into(), "old\n".into())]));
    node2.load_dump(&mut log2, &d, &mut disk).unwrap();

    assert_eq!(tiling(&node2), was);
    assert_eq!(node2.state.windows.len(), node.state.windows.len());
    // the tiling's geometry is the one it had
    let rects = |n: &Node| n.state.layout.cols.iter().map(|c| (c.r, c.wins.iter().map(|s| s.r).collect::<Vec<_>>())).collect::<Vec<_>>();
    assert_eq!(rects(&node2), rects(&node));
    // read again: clean
    let c = named(&node2, "/w/clean.txt");
    assert_eq!(c.len(), 2, "the window and its zerox, one buffer");
    assert_eq!(body(&node2, c[0]).text.to_string(), "as on disk\n");
    assert!(!body(&node2, c[0]).dirty());
    // unsaved: the text over the file's, dirty, not stale
    let w = named(&node2, "/w/dirty.txt")[0];
    assert_eq!(body(&node2, w).text.to_string(), "new old\n");
    assert!(body(&node2, w).dirty());
    assert!(!body(&node2, w).stale());
    // and undo takes it back to the file
    node2.undo(&mut log2, ViewId::Body(w)).unwrap();
    assert_eq!(body(&node2, w).text.to_string(), "old\n");
    // the scratch window's text, tag, selection and font
    let s = named(&node2, "/w/+notes")[0];
    let x = node2.state.window(s).unwrap();
    assert_eq!(body(&node2, s).text.to_string(), "nowhere else\n");
    assert!(body(&node2, s).scratch);
    assert_eq!(node2.state.buffer(x.tag).unwrap().text.to_string(), "Look Put mk ");
    assert!(x.mono);
    assert_eq!(node2.selection(ViewId::Body(s)).unwrap(), (3, 7));
}

#[test]
fn unsaved_text_over_a_file_changed_since_is_stale() {
    let (mut log, mut node, col) = session();
    let w = file(&mut log, &mut node, col, "/w/f.txt", "one\n");
    node.select(&mut log, ViewId::Body(w), 0, 0).unwrap();
    node.insert(&mut log, ViewId::Body(w), "mine ").unwrap();
    let d = again(&dump::dump(&node.state, &mut |_| None));
    let (mut log2, mut node2) = bare();
    let mut disk = Disk(BTreeMap::from([("/w/f.txt".into(), "two\n".into())]));
    node2.load_dump(&mut log2, &d, &mut disk).unwrap();
    let w = named(&node2, "/w/f.txt")[0];
    assert_eq!(body(&node2, w).text.to_string(), "mine one\n");
    assert!(body(&node2, w).dirty());
    assert!(body(&node2, w).stale());
}

/// Files' bytes as the host has them: each file's version now, and
/// the versions its store holds.
struct Bytes {
    files: BTreeMap<String, apex_core::buffer::Bytes>,
    held: Vec<String>,
}

impl Host for Bytes {
    fn read(&mut self, _: &str) -> Option<(String, String)> {
        None
    }
    fn term(&mut self, _: &mut Log, _: &str, _: &str, _: Option<&dump::DumpResume>) -> Option<TermId> {
        None
    }
    fn bytes(&mut self, name: &str) -> Option<apex_core::buffer::Bytes> {
        self.files.get(name).cloned()
    }
    fn has_bytes(&mut self, id: &str) -> bool {
        self.held.iter().any(|h| h == id)
    }
}

#[test]
fn a_files_bytes_are_read_again_and_a_change_unput_is_held_over_them() {
    let v = |id: &str| apex_core::buffer::Bytes { id: id.into(), len: 9 };
    let (mut log, mut node, col) = session();
    let b = node.create_bytes_buffer(&mut log, "/w/paper.pdf", v("one")).unwrap();
    let w = node.open_window(&mut log, col, b).unwrap();
    let b2 = node.create_bytes_buffer(&mut log, "/w/shot.png", v("png")).unwrap();
    let w2 = node.open_window(&mut log, col, b2).unwrap();
    node.set_bytes(&mut log, b, v("marked")).unwrap();
    assert!(body(&node, w).dirty() && !body(&node, w2).dirty());
    let d = again(&dump::dump(&node.state, &mut |_| None));
    // the PDF changed on disk since, the change still in the store: held
    // over the file as it is, dirty and stale; the image read again
    let (mut log2, mut node2) = bare();
    let mut host = Bytes { files: BTreeMap::from([("/w/paper.pdf".into(), v("two")), ("/w/shot.png".into(), v("png2"))]), held: vec!["marked".into()] };
    node2.load_dump(&mut log2, &d, &mut host).unwrap();
    let (w, w2) = (named(&node2, "/w/paper.pdf")[0], named(&node2, "/w/shot.png")[0]);
    assert_eq!(body(&node2, w).bytes, Some(v("marked")));
    assert!(body(&node2, w).dirty() && body(&node2, w).stale());
    assert_eq!(body(&node2, w2).bytes, Some(v("png2")));
    assert!(!body(&node2, w2).dirty());
    // undone, the file as it is now
    node2.undo(&mut log2, ViewId::Body(w)).unwrap();
    assert_eq!(body(&node2, w).bytes, Some(v("two")));
    // changes made on the bytes and not in them (a PDF's marks, not yet
    // put): written down, and made again on the bytes held -- over a
    // file that moved since, stale, to be merged with it
    let mark = apex_core::buffer::Made::Add(apex_core::buffer::Annot { page: 2, quote: "some words".into(), note: "n".into() });
    let (mut log4, mut node4, col4) = session();
    let b = node4.create_bytes_buffer(&mut log4, "/w/paper.pdf", v("one")).unwrap();
    let w4 = node4.open_window(&mut log4, col4, b).unwrap();
    node4.make(&mut log4, b, mark.clone()).unwrap();
    assert!(body(&node4, w4).dirty());
    let d4 = again(&dump::dump(&node4.state, &mut |_| None));
    for (now, stale) in [("one", false), ("two", true)] {
        let (mut log5, mut node5) = bare();
        let mut host = Bytes { files: BTreeMap::from([("/w/paper.pdf".into(), v(now))]), held: vec!["one".into()] };
        node5.load_dump(&mut log5, &d4, &mut host).unwrap();
        let w = named(&node5, "/w/paper.pdf")[0];
        assert_eq!((body(&node5, w).bytes.clone(), body(&node5, w).made.clone()), (Some(v("one")), vec![mark.clone()]), "over {now}");
        assert!(body(&node5, w).dirty() && body(&node5, w).stale() == stale, "over {now}");
    }
    // a dump an older apex wrote, of a file drawn as itself (its text
    // its marks): the file's bytes now
    let mut old = d.clone();
    for b in &mut old.buffers {
        b.bytes = None;
        b.kind = WinKind::Media;
        b.text = Some("3 some words\n".into());
    }
    let (mut log3, mut node3) = bare();
    node3.load_dump(&mut log3, &old, &mut host).unwrap();
    let w = named(&node3, "/w/paper.pdf")[0];
    assert_eq!((body(&node3, w).bytes.clone(), body(&node3, w).text.to_string(), body(&node3, w).kind), (Some(v("two")), String::new(), WinKind::File));
}

#[test]
fn a_file_marked_changed_is_still_marked() {
    let (mut log, mut node, col) = session();
    let w = file(&mut log, &mut node, col, "/w/f.txt", "one\n");
    node.mark(&mut log, ViewId::Body(w)).unwrap();
    assert!(body(&node, w).dirty());
    let d = again(&dump::dump(&node.state, &mut |_| None));
    let (mut log2, mut node2) = bare();
    let mut disk = Disk(BTreeMap::from([("/w/f.txt".into(), "one\n".into())]));
    node2.load_dump(&mut log2, &d, &mut disk).unwrap();
    let w = named(&node2, "/w/f.txt")[0];
    assert_eq!(body(&node2, w).text.to_string(), "one\n");
    assert!(body(&node2, w).dirty());
    assert!(!body(&node2, w).stale());
}

#[test]
fn a_buffers_marks_are_made_again_where_they_were() {
    let (mut log, mut node, col) = session();
    // a file as it is on disk, and a scratch text written into the dump
    let f = file(&mut log, &mut node, col, "/w/f.txt", "one\ntwo\nthree\n");
    let sb = node.create_buffer_as(&mut log, "/w/+notes", "alpha beta\n", None, WinKind::File, true).unwrap();
    let s = node.open_window(&mut log, col, sb).unwrap();
    node.set_mark(&mut log, f, "keep", 4, 8).unwrap();
    node.set_mark(&mut log, f, "m1", 0, 3).unwrap();
    node.set_mark(&mut log, f, "m2", 8, 13).unwrap();
    node.clear_mark(&mut log, f, "m2").unwrap();
    node.set_mark(&mut log, s, "", 6, 10).unwrap();
    let d = again(&dump::dump(&node.state, &mut |_| None));
    let (mut log2, mut node2) = bare();
    let mut disk = Disk(BTreeMap::from([("/w/f.txt".into(), "one\ntwo\nthree\n".into())]));
    node2.load_dump(&mut log2, &d, &mut disk).unwrap();
    let f = named(&node2, "/w/f.txt")[0];
    let marks = |w: WindowId| body(&node2, w).marks.iter().map(|m| (m.name.clone(), m.q0, m.q1)).collect::<Vec<_>>();
    assert_eq!(marks(f), vec![("keep".to_string(), 4, 8), ("m1".to_string(), 0, 3)]);
    assert!(body(&node2, f).mark("keep").unwrap().at > 0, "and when it was set");
    assert!(!body(&node2, f).dirty(), "a mark does not make a buffer dirty");
    // the number apex's marks had reached is kept, though its mark is gone
    assert_eq!(body(&node2, f).minted, 2);
    assert_eq!(marks(named(&node2, "/w/+notes")[0]), vec![(String::new(), 6, 10)]);
    // a file that is shorter now than when it was marked holds its
    // marks to what there is
    let (mut log3, mut node3) = bare();
    node3.load_dump(&mut log3, &d, &mut Disk(BTreeMap::from([("/w/f.txt".into(), "one\nt".into())]))).unwrap();
    let f = named(&node3, "/w/f.txt")[0];
    assert_eq!(body(&node3, f).mark("keep").map(|m| (m.q0, m.q1)), Some((4, 5)));
}

#[test]
fn a_session_saved_before_marks_loads_with_none_and_one_with_none_is_written_as_before() {
    let d: Dump = serde_json::from_str(BEFORE_FACES).expect("the older dump reads");
    assert!(d.buffers.iter().all(|b| b.marks.is_empty() && b.minted == 0));
    let (mut log, mut node) = bare();
    node.load_dump(&mut log, &d, &mut Disk(BTreeMap::from([("/w/notes.md".to_string(), "# Title\n".to_string())]))).unwrap();
    let w = node.window_at("/w/notes.md").unwrap();
    assert!(body(&node, w).marks.is_empty());
    // a buffer with no marks is written with the keys it had
    let keys = |v: &serde_json::Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    let was: serde_json::Value = serde_json::from_str(BEFORE_FACES).unwrap();
    let is = serde_json::to_value(again(&dump::dump(&node.state, &mut |_| None))).unwrap();
    assert_eq!(is["buffers"].as_array().unwrap().iter().map(keys).collect::<Vec<_>>(), was["buffers"].as_array().unwrap().iter().map(keys).collect::<Vec<_>>());
    // and with one, has them
    node.set_mark(&mut log, w, "a", 0, 1).unwrap();
    let is = serde_json::to_value(dump::dump(&node.state, &mut |_| None)).unwrap();
    let b = is["buffers"].as_array().unwrap().iter().find(|b| b["name"] == "/w/notes.md").unwrap();
    assert_eq!(b["marks"][0]["name"], "a");
}

#[test]
fn a_tiling_that_does_not_read_places_every_window() {
    let (mut log, mut node, col) = session();
    file(&mut log, &mut node, col, "/w/a.txt", "a\n");
    file(&mut log, &mut node, col, "/w/b.txt", "b\n");
    let mut d = again(&dump::dump(&node.state, &mut |_| None));
    d.layout = Some(serde_json::json!({"no": "such"}));
    let (mut log2, mut node2) = bare();
    let mut disk = Disk(BTreeMap::from([("/w/a.txt".into(), "a\n".into()), ("/w/b.txt".into(), "b\n".into())]));
    node2.load_dump(&mut log2, &d, &mut disk).unwrap();
    assert_eq!(node2.state.layout.cols.len(), 2);
    let placed: usize = node2.state.layout.cols.iter().map(|c| c.wins.len()).sum();
    assert_eq!(placed, 2);
}

#[test]
fn a_window_that_cannot_be_made_again_is_left_out() {
    // a terminal whose shell will not start: the rest come back, laid out
    let (mut log, mut node, col) = session();
    file(&mut log, &mut node, col, "/w/a.txt", "a\n");
    let mut d = again(&dump::dump(&node.state, &mut |_| None));
    let mut term = d.windows[0].clone();
    term.id = 999;
    term.body = dump::DumpBody::Term { history: "$ ls\n".into(), resume: None };
    d.windows.push(term);
    let (mut log2, mut node2) = bare();
    let mut disk = Disk(BTreeMap::from([("/w/a.txt".into(), "a\n".into())]));
    node2.load_dump(&mut log2, &d, &mut disk).unwrap();
    assert_eq!(node2.state.windows.len(), 1);
    assert_eq!(tiling(&node2).0.concat(), vec!["/w/a.txt".to_string()]);
}

#[test]
fn a_tools_window_is_made_again_waiting_for_the_tool_with_its_note() {
    // a window a tool owns and noted, and one nobody owns
    let (mut log, mut node, col) = session();
    let (tool, e) = log.attach(AttachmentKind::Tool, "agent");
    node.catch_up(&log).unwrap();
    let _ = e;
    let w = node.new_window_as(&mut log, col, "/w/", "1 ▾ hello\n", &Spec::scratch(Some("hello [Default]".into()))).unwrap();
    node.append(&mut log, Shard::Window(w), Op::Window(WindowOp::Own { by: Some(tool), name: Some("agent".into()) })).unwrap();
    node.append(&mut log, Shard::Window(w), Op::Window(WindowOp::note(Some("thread 0b1c".into())))).unwrap();
    node.append(&mut log, Shard::Window(w), Op::Window(WindowOp::start(Some("apex tool agent".into())))).unwrap();
    // and what else is said of it, by keys of anyone's: its type, a
    // tool's own word
    node.set_meta(&mut log, w, apex_core::meta::TYPE, Some("md".into())).unwrap();
    node.set_meta(&mut log, w, "agent.thread", Some("0b1c".into())).unwrap();
    assert!(node.set_meta(&mut log, w, "not a key", Some("x".into())).is_err());
    file(&mut log, &mut node, col, "/w/a.txt", "a\n");
    let d = again(&dump::dump(&node.state, &mut |_| None));
    let (mut log2, mut node2) = bare();
    let mut disk = Disk(BTreeMap::from([("/w/a.txt".into(), "a\n".into())]));
    node2.load_dump(&mut log2, &d, &mut disk).unwrap();
    let tools: Vec<WindowId> = node2.state.windows.keys().copied().filter(|&x| node2.window_owner(x).is_some()).collect();
    let [t] = tools.as_slice() else { panic!("one tool's window: {tools:?}") };
    assert_eq!((node2.meta(*t, apex_core::meta::TYPE), node2.meta(*t, "agent.thread"), node2.window_label(*t).as_deref()), (Some("md"), Some("0b1c"), Some("hello [Default]")));
    assert_eq!(node2.type_of(*t).as_deref(), Some("md"), "its type is what it says, its name having no suffix");
    // taken back, it is not said
    node2.set_meta(&mut log2, *t, "agent.thread", None).unwrap();
    assert_eq!(node2.meta(*t, "agent.thread"), None);
    assert_eq!((node2.window_owner(*t), node2.window_waiting(*t), node2.window_note(*t)), (Some("agent"), Some("agent"), Some("thread 0b1c")));
    assert_eq!(node2.window_status(*t).and_then(|s| s.msg).as_deref(), Some("agent not running"));
    assert_eq!(node2.window_start(*t), Some("apex tool agent"), "and how the tool is started again");
    let a = named(&node2, "/w/a.txt")[0];
    assert_eq!((node2.window_owner(a), node2.window_waiting(a), node2.window_note(a), node2.window_start(a)), (None, None, None, None));
}

#[test]
fn a_dump_of_a_later_apex_is_refused() {
    let d = Dump { version: dump::VERSION + 1, ..Default::default() };
    let (mut log, mut node) = bare();
    assert!(node.load_dump(&mut log, &d, &mut Disk(BTreeMap::new())).is_err());
}

#[test]
fn a_face_is_not_written_down_and_its_window_is_as_its_own_body() {
    let (mut log, mut node, col) = session();
    let a = file(&mut log, &mut node, col, "/w/a.md", "# a\n");
    let b = file(&mut log, &mut node, col, "/w/b.txt", "b\n");
    let page = node.create_buffer_as(&mut log, "/w/a.md", "<h1>a</h1>", None, WinKind::Page, true).unwrap();
    node.put_face(&mut log, a, "preview", Body::Page(Source::Buffer(page)), String::new(), None, Via::Host, String::new(), SERVER).unwrap();
    let msg = node.create_buffer(&mut log, "/w/MSG", "", None).unwrap();
    node.face_text(&mut log, b, "editor", msg, SERVER).unwrap();
    let d = again(&dump::dump(&node.state, &mut |_| None));
    assert_eq!(d.windows.len(), 2, "the windows, each once");
    assert_eq!(d.buffers.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["/w/a.md", "/w/b.txt"], "and no face's text");
    let (mut log2, mut node2) = bare();
    node2.load_dump(&mut log2, &d, &mut Disk(BTreeMap::from([("/w/a.md".to_string(), "# a\n".to_string()), ("/w/b.txt".to_string(), "b\n".to_string())]))).unwrap();
    // (in the column they were in, the session's second)
    assert_eq!(tiling(&node2), (vec![vec![], vec!["/w/a.md".to_string(), "/w/b.txt".to_string()]], vec![]));
    assert!(node2.state.windows.values().all(|w| w.faces.is_empty()));
}

/// A session the build before faces saved while a preview was up on
/// `notes.md` (protocol 79, a lens then: a second window on the file's
/// buffer, in the file's window's place). A lens was never written
/// down, so what it saved is the window under it, in the lens's place,
/// and that reads here as it did: one window, its own body, no face.
/// The text is that build's own, byte for byte but for the paths.
const BEFORE_FACES: &str = r#"{"version":1,"id":"22c8478a-7cf2-4f24-b004-cbdbff361c97","label":"demo","cwd":"/w","settings":{},"saved":1796266377,"top":"Newcol Newterm Win Web Kill Putall ","columns":[{"id":2,"tag":"New Cut Paste Snarf Sort Zerox Delcol "},{"id":4,"tag":"New Cut Paste Snarf Sort Zerox Delcol "}],"buffers":[{"id":6,"name":"/w/notes.md","kind":"File","scratch":false,"text":null,"disk_hash":"70e8a1cc95baebf3f9b6c96e35308126cfc1e42dc85393dbfd71ce1d2fd52c4d"},{"id":9,"name":"","kind":"Errors","scratch":true,"text":"apex lsp: attached\n","disk_hash":null}],"windows":[{"id":7,"tag":"Look ","body":{"kind":"text","buffer":6},"path":"","label":null,"mono":false,"tabstop":4,"autoindent":true,"tagexpand":true,"diagnostic":false,"via":"Host","base":"","scroll":null,"sel":[0,0],"origin":0,"owner":null,"note":null},{"id":10,"tag":"Look ","body":{"kind":"text","buffer":9},"path":"","label":null,"mono":false,"tabstop":4,"autoindent":true,"tagexpand":true,"diagnostic":true,"via":"Host","base":"","scroll":null,"sel":[0,19],"origin":0,"owner":null,"note":null}],"layout":{"r":{"x0":0,"y0":0,"x1":1100,"y1":700},"cols":[{"id":2,"tag":3,"r":{"x0":0,"y0":19,"x1":658,"y1":700},"wins":[{"window":7,"r":{"x0":0,"y0":38,"x1":658,"y1":700},"body":{"x0":0,"y0":56,"x1":658,"y1":700},"taglines":1,"nlines":37,"frmax":37,"maxlines":37,"extra":0,"share":0,"premax":0}],"full":null,"restore":0,"stashed":false,"after":null},{"id":4,"tag":5,"r":{"x0":660,"y0":19,"x1":1100,"y1":700},"wins":[],"full":null,"restore":0,"stashed":false,"after":null}],"full":null,"stash":[{"slot":{"window":10,"r":{"x0":660,"y0":38,"x1":1100,"y1":700},"body":{"x0":660,"y0":56,"x1":1100,"y1":700},"taglines":1,"nlines":37,"frmax":37,"maxlines":37,"extra":0,"share":1000000,"premax":0},"col":4,"above":null}]}}"#;

#[test]
fn a_session_saved_before_faces_with_a_lens_up_loads_as_one_window() {
    let d: Dump = serde_json::from_str(BEFORE_FACES).expect("the older dump reads");
    let (mut log, mut node) = bare();
    node.load_dump(&mut log, &d, &mut Disk(BTreeMap::from([("/w/notes.md".to_string(), "# Title\n".to_string())]))).unwrap();
    // the file's window where the lens stood, and the errors window stashed
    assert_eq!(tiling(&node), (vec![vec!["/w/notes.md".to_string()], vec![]], vec!["".to_string()]));
    let w = node.window_at("/w/notes.md").unwrap();
    let win = node.state.window(w).unwrap();
    assert!(win.faces.is_empty() && node.shown(w) == w.into());
    assert_eq!(node.state.layout.slot(w).map(|s| s.r), Some(Rect::new(0, 38, 658, 700)));
    // the face is its tool's to put back, and goes on as on any window
    let b = win.body_buffer().unwrap();
    let p = node.face_text(&mut log, w, "preview", b, SERVER).unwrap();
    assert_eq!(node.name_of(p), "/w/notes.md%preview");
    // and what this build writes is what that one wrote: the format is
    // the same, a face no more written down than a lens was
    let now = again(&dump::dump(&node.state, &mut |_| None));
    assert_eq!(now.windows.len(), 2);
    let keys = |v: &serde_json::Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    let was: serde_json::Value = serde_json::from_str(BEFORE_FACES).unwrap();
    let is = serde_json::to_value(&now).unwrap();
    assert_eq!(keys(&is), keys(&was));
    // (but for what is said of a window by a key, which that one wrote
    // a field each -- its label, its tool and that tool's note, whether
    // it is diagnostic -- and this one a table: `DumpWindow::meta`)
    let table = ["diagnostic", "label", "note", "owner"];
    let mut then: Vec<String> = keys(&was["windows"][0]).into_iter().filter(|k| !table.contains(&k.as_str())).collect();
    then.push("meta".into());
    then.sort();
    let mut now_keys = keys(&is["windows"][0]);
    now_keys.sort();
    assert_eq!(now_keys, then);
    assert_eq!(keys(&is["layout"]), keys(&was["layout"]));
}

#[test]
fn what_an_older_dump_said_of_a_window_in_fields_is_in_its_table() {
    // a window as a dump of version 1 wrote it: its label, its tool and
    // that tool's note, how the tool is started, that it is diagnostic
    let w: dump::DumpWindow = serde_json::from_str(r#"{"id":3,"tag":"","body":{"kind":"text","buffer":6},"label":"Plan","owner":"agent","note":"thread 0b1c","start":"apex tool agent","diagnostic":true}"#).expect("an older window reads");
    let said = w.said();
    let got: Vec<(&str, &str)> = said.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    assert_eq!(got, vec![("diagnostic", "on"), ("label", "Plan"), ("note", "thread 0b1c"), ("start", "apex tool agent"), ("tool", "agent")]);
    // (and what this build writes has the table and none of the fields)
    let v = serde_json::to_value(&w).unwrap();
    assert!(v.get("label").is_none() && v.get("owner").is_none() && v.get("meta").is_some());
}

/// Window `w` closed and made again from what was kept of it (as a client
/// keeps it, on disk), the host's files `disk`.
fn closed_and_again(log: &mut Log, node: &mut Node, col: ColumnId, w: WindowId, disk: &mut Disk) -> WindowId {
    let k = kept(node, w);
    node.delete_window(log, w).unwrap();
    node.window_again(log, col, &k, disk).unwrap()
}

fn kept(node: &Node, w: WindowId) -> dump::Kept {
    let (k, text) = dump::Kept::of(&node.state, w).expect("kept");
    serde_json::from_str(&serde_json::to_string(&k.with(&text)).unwrap()).unwrap()
}

#[test]
fn a_window_of_text_that_is_nowhere_else_is_kept_and_no_other() {
    let (mut log, mut node, col) = session();
    let clean = file(&mut log, &mut node, col, "/w/clean.txt", "as on disk\n");
    let dir = node.new_window_as(&mut log, col, "/w/", "a\nb\n", &Spec { kind: WinKind::Dir, ..Default::default() }).unwrap();
    let page = node.open_web_window(&mut log, col, "https://example.com/").unwrap();
    let empty = node.new_window(&mut log, col, "", "").unwrap();
    let unmade = node.new_window(&mut log, col, "/w/new.txt", "").unwrap();
    for w in [clean, dir, page, empty, unmade] {
        assert!(dump::Kept::of(&node.state, w).is_none(), "{w}");
    }
    // the file changed, and changed back
    node.select(&mut log, ViewId::Body(clean), 0, 0).unwrap();
    node.insert(&mut log, ViewId::Body(clean), "not ").unwrap();
    assert_eq!(kept(&node, clean).file(), Some("/w/clean.txt"));
    let b = body(&node, clean).id;
    node.set_content(&mut log, b, "as on disk\n").unwrap();
    assert!(dump::Kept::of(&node.state, clean).is_none());
}

#[test]
fn a_window_of_no_name_closed_is_made_again_with_its_text_unsaved() {
    let (mut log, mut node, col) = session();
    let mut disk = Disk(BTreeMap::new());
    node.run_builtin(&mut log, ExecCtx::Column(col), "New").unwrap();
    let w = *node.state.windows.keys().max().unwrap();
    node.insert(&mut log, ViewId::Body(w), "a thought\n").unwrap();
    let w = closed_and_again(&mut log, &mut node, col, w, &mut disk);
    assert_eq!(body(&node, w).text.to_string(), "a thought\n");
    assert_eq!(node.window_label(w).as_deref(), Some(node::UNTITLED));
    assert!(node.unsaved_of(w), "to be put, and asked about");
    assert!(node.window_verbs(w).contains(&"Put"));
    assert!(node.state.layout.place_of(w).is_some());
    // a tool's scratch window, and an errors window -- which is made in
    // the stash, and is shown when it is asked for
    let notes = node.new_window_as(&mut log, col, "/w/+notes", "noted\n", &Spec::scratch(Some("mine".into()))).unwrap();
    let notes = closed_and_again(&mut log, &mut node, col, notes, &mut disk);
    assert_eq!((body(&node, notes).text.to_string(), node.window_label(notes), node.window_scratch(notes)), ("noted\n".into(), Some("mine".into()), true));
    let errors = node.errors(&mut log, Some("/w"), "make: no\n").unwrap();
    let errors = closed_and_again(&mut log, &mut node, col, errors, &mut disk);
    assert_eq!((body(&node, errors).text.to_string(), node.window_diagnostic(errors)), ("make: no\n".into(), true));
    assert!(node.state.layout.place_of(errors).is_some(), "not in the stash");
    // what is said there next is said in that one
    assert_eq!(node.errors(&mut log, Some("/w"), "more\n").unwrap(), errors);
}

#[test]
fn a_file_closed_unsaved_is_made_again_over_the_file_as_it_is() {
    let (mut log, mut node, col) = session();
    let mut disk = Disk([("/w/a.txt".to_string(), "one\n".to_string())].into());
    let w = file(&mut log, &mut node, col, "/w/a.txt", "one\n");
    node.insert(&mut log, ViewId::Body(w), "zero\n").unwrap();
    let text = body(&node, w).text.to_string();
    let k = kept(&node, w);
    let w = closed_and_again(&mut log, &mut node, col, w, &mut disk);
    assert_eq!(body(&node, w).text.to_string(), text);
    assert!(body(&node, w).dirty() && !body(&node, w).stale());
    // an Undo is the file
    node.run_builtin(&mut log, ExecCtx::Window(w), "Undo").unwrap();
    assert_eq!(body(&node, w).text.to_string(), "one\n");
    assert!(!body(&node, w).dirty());
    // open here meanwhile: in that window, one change to undo
    let same = node.window_again(&mut log, col, &k, &mut disk).unwrap();
    assert_eq!((same, named(&node, "/w/a.txt").len()), (w, 1));
    assert_eq!(body(&node, w).text.to_string(), text);
    node.run_builtin(&mut log, ExecCtx::Window(w), "Undo").unwrap();
    assert_eq!(body(&node, w).text.to_string(), "one\n");
    // the file written by another since: stale, so that a Put does not
    // write over what is there -- in a window of its own or the one open
    node.delete_window(&mut log, w).unwrap();
    disk.0.insert("/w/a.txt".into(), "uno\n".into());
    let w = node.window_again(&mut log, col, &k, &mut disk).unwrap();
    assert!(body(&node, w).stale());
    node.delete_window(&mut log, w).unwrap();
    let w = file(&mut log, &mut node, col, "/w/a.txt", "uno\n");
    node.window_again(&mut log, col, &k, &mut disk).unwrap();
    assert_eq!(body(&node, w).text.to_string(), text);
    assert!(body(&node, w).stale() && body(&node, w).dirty());
    // and gone: its text is here still
    node.delete_window(&mut log, w).unwrap();
    disk.0.clear();
    let w = node.window_again(&mut log, col, &k, &mut disk).unwrap();
    assert_eq!(body(&node, w).text.to_string(), text);
    assert!(body(&node, w).dirty());
}
