//! Marks against a session: `k` through `Node::run_edit`, the mark
//! following the text, the address read back through a reference,
//! what `Addr` decides, and where a mark may be set though the text
//! may not be written.

use apex_core::marks::Addr;
use apex_core::names::{parse, range, Named};
use apex_core::*;

const TEXT: &str = "# One\nalpha\nbeta\n# Two\ngamma\n";

struct Made {
    log: Log,
    node: Node,
    file: FaceRef,
    preview: FaceRef,
}

/// A file's window, its preview over it drawn as a document (so not
/// written by the user), the text outlined by its two headings.
fn made() -> Made {
    let mut log = Log::new();
    let (a, _) = log.attach(AttachmentKind::Ui, "ui");
    let mut node = Node::new(a);
    node.catch_up(&log).unwrap();
    let col = node.init_session(&mut log).unwrap();
    let file = node.new_window(&mut log, col, "/a/notes.md", TEXT).unwrap();
    let b = node.state.window(file).unwrap().body_buffer().unwrap();
    let preview = node.face_text(&mut log, file, "preview", b, AttachmentId(7)).unwrap();
    node.set_doc(&mut log, preview, true).unwrap();
    let item = |title: &str, at, id: &str| OutlineItem { level: 1, title: title.into(), at, id: Some(id.into()), ..Default::default() };
    node.set_outline(&mut log, b, SERVER, Some(vec![item("One", 0, "one"), item("Two", 17, "two")])).unwrap();
    Made { log, node, file: file.into(), preview }
}

fn buffer(m: &Made) -> &apex_core::buffer::Buffer {
    m.node.state.buffer(m.node.pane(m.file).unwrap().body_buffer().unwrap()).unwrap()
}

fn edit(m: &mut Made, w: FaceRef, program: &str) -> Result<String, String> {
    m.node.run_edit(&mut m.log, w, program).map(|r| r.output).map_err(|e| e.to_string())
}

/// What reference `r` reads as: the text of its range in its window.
fn read(m: &Made, r: &str) -> Result<String, String> {
    let parsed = parse(r).unwrap();
    let Named::Window(w) = m.node.resolve_name(&parsed)? else { return Err("not open".into()) };
    let text = &m.node.state.buffer(m.node.pane(w).unwrap().body_buffer().unwrap()).unwrap().text;
    let (q0, q1) = range(text, &m.node.sections(w), (0, 0), parsed.address.unwrap())?;
    Ok(text.slice(q0, q1))
}

#[test]
fn a_mark_set_by_k_follows_the_text_and_is_read_by_its_name() {
    let mut m = made();
    let file = m.file;
    edit(&mut m, file, "2,3 k keep").unwrap();
    assert_eq!(read(&m, "/a/notes.md:'keep").unwrap(), "alpha\nbeta\n");
    // two lines put in at the top: the lines are 4 and 5 now, and the
    // mark is still they
    edit(&mut m, file, "0a\nnew\nnew\n.").unwrap();
    assert_eq!(read(&m, "/a/notes.md:2,3").unwrap(), "new\n# One\n");
    assert_eq!(read(&m, "/a/notes.md:'keep").unwrap(), "alpha\nbeta\n");
    assert_eq!(edit(&mut m, file, "'keep =").unwrap(), "/a/notes.md:4,5\n");
    // the text's other body has the same marks, the text being the same
    assert_eq!(read(&m, "/a/notes.md%preview:'keep").unwrap(), "alpha\nbeta\n");
    // it composes: the section it is in, the line after it
    assert_eq!(read(&m, "/a/notes.md:'keep@").unwrap(), "# One\nalpha\nbeta\n");
    assert_eq!(read(&m, "/a/notes.md:'keep+1").unwrap(), "# Two\n");
    // who set it, and when
    let k = buffer(&m).mark("keep").unwrap();
    assert!(k.by == m.node.attachment && k.at > 0);
    // replaced, and taken away
    edit(&mut m, file, "1 k keep").unwrap();
    assert_eq!(read(&m, "/a/notes.md:'keep").unwrap(), "new\n");
    edit(&mut m, file, "k -keep").unwrap();
    assert_eq!(read(&m, "/a/notes.md:'keep").unwrap_err(), "'keep: no mark 'keep");
    assert!(buffer(&m).marks.is_empty());
}

#[test]
fn a_mark_set_in_a_program_that_edits_is_moved_by_its_edits() {
    let mut m = made();
    let file = m.file;
    // every address is in the text as it was: lines 2 and 3 marked,
    // and line 1 deleted by the same program
    edit(&mut m, file, "2,3 k a\n1d").unwrap();
    assert_eq!(read(&m, "/a/notes.md:'a").unwrap(), "alpha\nbeta\n");
    // undo puts the line back, and the mark moves with that too
    m.node.undo(&mut m.log, file.view()).unwrap();
    assert_eq!(buffer(&m).text.to_string(), TEXT);
    assert_eq!(read(&m, "/a/notes.md:'a").unwrap(), "alpha\nbeta\n");
}

#[test]
fn k_changes_no_text_and_is_allowed_where_writing_is_not() {
    let mut m = made();
    let (file, preview) = (m.file, m.preview);
    let (version, dirty) = (buffer(&m).version, buffer(&m).dirty());
    // the preview is a document: its text is not the user's to change
    assert!(m.node.read_only(preview.view()));
    assert!(edit(&mut m, preview, "2d").is_err());
    // but marking it is no change to it
    edit(&mut m, preview, "2 k line").unwrap();
    edit(&mut m, preview, "3 k").unwrap();
    assert_eq!(read(&m, "/a/notes.md%preview:'line").unwrap(), "alpha\n");
    assert_eq!(edit(&mut m, preview, "' p").unwrap(), "beta\n");
    assert_eq!(buffer(&m).text.to_string(), TEXT);
    assert_eq!((buffer(&m).version, buffer(&m).dirty()), (version, dirty), "a mark does not make a buffer dirty");
    assert!(buffer(&m).undo.is_empty(), "nor is it something to undo");
    // a program that marks and would also write is refused whole
    assert!(edit(&mut m, preview, "2 k x\n2d").is_err());
    assert!(buffer(&m).mark("x").is_none());
    // a name that is no id is refused, by whatever way it comes
    assert!(m.node.set_mark(&mut m.log, file, "a b", 0, 1).is_err());
    // a page and a terminal have no marks in the state
    assert!(m.node.marks(FaceRef::from(WindowId(999))).is_empty());
}

#[test]
fn eq_at_prints_a_marks_reference_and_sets_nothing() {
    let mut m = made();
    let file = m.file;
    m.node.select(&mut m.log, file.view(), 7, 10).unwrap();
    let before = m.node.state.hash();
    // no mark on it: the range, as it was said before there were marks
    assert_eq!(m.node.reference_of(file).unwrap(), "/a/notes.md:#7,#10");
    assert_eq!(m.node.state.hash(), before, "printing a reference changes nothing");
    assert!(buffer(&m).marks.is_empty());
    // a mark that is exactly the selection: its reference
    m.node.set_mark(&mut m.log, file, "lph", 7, 10).unwrap();
    assert_eq!(m.node.reference_of(file).unwrap(), "/a/notes.md:'lph");
    assert_eq!(edit(&mut m, file, "=@").unwrap(), "/a/notes.md:'lph\n");
    // one off it: the range
    m.node.select(&mut m.log, file.view(), 7, 11).unwrap();
    assert_eq!(m.node.reference_of(file).unwrap(), "/a/notes.md:#7,#11");
    // a section is said before a mark on the same range
    m.node.set_mark(&mut m.log, file, "sec", 17, 29).unwrap();
    m.node.select(&mut m.log, file.view(), 17, 29).unwrap();
    assert_eq!(m.node.reference_of(file).unwrap(), "/a/notes.md:@two");
    // the listing: every mark, in the text's order
    assert_eq!(edit(&mut m, file, "='").unwrap(), "/a/notes.md:'lph\tlph\n/a/notes.md:'sec\t# Two\n");
}

#[test]
fn addr_marks_a_selection_that_is_no_section_and_nothing_else() {
    let mut m = made();
    let (file, preview) = (m.file, m.preview);
    let at = |m: &mut Made, w: FaceRef, q0, q1| {
        m.node.select(&mut m.log, w.view(), q0, q1).unwrap();
        m.node.addr_of(w).unwrap()
    };
    // a caret in a section, and a section selected exactly: the section
    assert_eq!(at(&mut m, file, 8, 8), Addr::Said("/a/notes.md:@one".into()));
    assert_eq!(at(&mut m, file, 17, 29), Addr::Said("/a/notes.md:@two".into()));
    // any other selection is to be marked: part of a line, whole lines
    assert_eq!(at(&mut m, file, 7, 10), Addr::Mark { name: "m1".into(), q0: 7, q1: 10 });
    assert_eq!(at(&mut m, file, 6, 17), Addr::Mark { name: "m1".into(), q0: 6, q1: 17 });
    assert!(buffer(&m).marks.is_empty(), "deciding sets nothing");
    // done, it is marked, and the reference is the mark's
    assert_eq!(m.node.addr(&mut m.log, file).as_deref(), Some("/a/notes.md:'m1"));
    assert_eq!(buffer(&m).mark("m1").map(|k| (k.q0, k.q1)), Some((6, 17)));
    // the same selection again: the same mark, and no second one
    assert_eq!(at(&mut m, file, 6, 17), Addr::Said("/a/notes.md:'m1".into()));
    assert_eq!(m.node.addr(&mut m.log, file).as_deref(), Some("/a/notes.md:'m1"));
    assert_eq!(buffer(&m).marks.len(), 1);
    // another selection, the next number; in a face, under its name,
    // the mark being the text's
    assert_eq!(at(&mut m, preview, 7, 10), Addr::Mark { name: "m2".into(), q0: 7, q1: 10 });
    assert_eq!(m.node.addr(&mut m.log, preview).as_deref(), Some("/a/notes.md%preview:'m2"));
    assert_eq!(read(&m, "/a/notes.md:'m2").unwrap(), "lph");
    // a selection somebody marked by name is that name's
    m.node.set_mark(&mut m.log, file, "word", 12, 16).unwrap();
    assert_eq!(at(&mut m, file, 12, 16), Addr::Said("/a/notes.md:'word".into()));
    // a number is not given twice: m2 taken away, the next is m3
    m.node.clear_mark(&mut m.log, file, "m2").unwrap();
    assert_eq!(at(&mut m, file, 7, 10), Addr::Mark { name: "m3".into(), q0: 7, q1: 10 });
    // the mark copied follows the text
    edit(&mut m, file, "0a\nnew\n.").unwrap();
    assert_eq!(read(&m, "/a/notes.md:'m1").unwrap(), "alpha\nbeta\n");
}

#[test]
fn addr_with_a_caret_and_no_section_is_its_line_and_no_mark() {
    let mut log = Log::new();
    let (a, _) = log.attach(AttachmentKind::Ui, "ui");
    let mut node = Node::new(a);
    node.catch_up(&log).unwrap();
    let col = node.init_session(&mut log).unwrap();
    let w: FaceRef = node.new_window(&mut log, col, "/a/plain.txt", "one\ntwo\nthree\n").unwrap().into();
    node.select(&mut log, w.view(), 5, 5).unwrap();
    assert_eq!(node.addr_of(w), Some(Addr::Said("/a/plain.txt:2".into())));
    assert_eq!(node.addr(&mut log, w).as_deref(), Some("/a/plain.txt:2"));
    // no outline, a selection: marked all the same
    node.select(&mut log, w.view(), 4, 8).unwrap();
    assert_eq!(node.addr(&mut log, w).as_deref(), Some("/a/plain.txt:'m1"));
    let b = node.state.buffer(node.pane(w).unwrap().body_buffer().unwrap()).unwrap();
    assert_eq!(b.marks.len(), 1);
    assert!(!b.dirty());
}

#[test]
fn a_buffer_full_of_named_marks_refuses_one_more_and_addr_says_the_range() {
    let mut m = made();
    let file = m.file;
    for i in 0..apex_core::buffer::MAX_MARKS {
        m.node.set_mark(&mut m.log, file, &format!("n{i}"), 0, 1).unwrap();
    }
    let why = m.node.set_mark(&mut m.log, file, "more", 0, 1).unwrap_err().to_string();
    assert!(why.contains("too many marks (256)"), "{why}");
    // one of them set again is no new mark
    m.node.set_mark(&mut m.log, file, "n3", 2, 3).unwrap();
    // Addr has no room for its own, and says the range as it stands
    m.node.select(&mut m.log, file.view(), 7, 10).unwrap();
    assert_eq!(m.node.addr(&mut m.log, file).as_deref(), Some("/a/notes.md:#7,#10"));
    // with one of apex's among them there is room: it goes
    m.node.clear_mark(&mut m.log, file, "n0").unwrap();
    assert_eq!(m.node.addr(&mut m.log, file).as_deref(), Some("/a/notes.md:'m1"));
    m.node.set_mark(&mut m.log, file, "more", 0, 1).unwrap();
    assert!(buffer(&m).mark("m1").is_none() && buffer(&m).mark("more").is_some());
    assert_eq!(buffer(&m).marks.len(), apex_core::buffer::MAX_MARKS);
}
