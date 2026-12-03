//! Names resolved against a session: a window by its id and by its
//! path, a face of each, a face of a face, and what each failure says.

use apex_core::names::{parse, Named};
use apex_core::*;

fn session() -> (Log, Node, ColumnId) {
    let mut log = Log::new();
    let (a, _) = log.attach(AttachmentKind::Ui, "ui");
    let mut node = Node::new(a);
    node.catch_up(&log).unwrap();
    let col = node.init_session(&mut log).unwrap();
    (log, node, col)
}

/// A file's window with its preview over it, and a terminal's stand-in
/// (a window with no file) with a conversation and that conversation's
/// outline over it.
struct Made {
    log: Log,
    node: Node,
    file: WindowId,
    preview: WindowId,
    term: WindowId,
    conversation: WindowId,
    outline: WindowId,
    other: WindowId,
}

fn made() -> Made {
    let (mut log, mut node, col) = session();
    let by = AttachmentId(7);
    let file = node.new_window(&mut log, col, "/a/notes.md", "# One\nalpha\nbeta\n# Two\ngamma\n").unwrap();
    let term = node.new_window(&mut log, col, "", "$ make\n").unwrap();
    let other = node.new_window(&mut log, col, "/a/other.txt", "x\n").unwrap();
    let fb = node.state.window(file).unwrap().body_buffer().unwrap();
    let preview = node.lens_text(&mut log, file, fb, by).unwrap();
    node.name_face(&mut log, preview, "preview").unwrap();
    let cb = node.create_buffer_as(&mut log, "/a/", "one\ntwo\nthree\n", None, WinKind::File, true).unwrap();
    let conversation = node.lens_text(&mut log, term, cb, by).unwrap();
    node.name_face(&mut log, conversation, "conversation").unwrap();
    let ob = node.create_buffer_as(&mut log, "/a/+Outline", "one\n", None, WinKind::File, true).unwrap();
    let outline = node.lens_text(&mut log, conversation, ob, by).unwrap();
    node.name_face(&mut log, outline, "outline").unwrap();
    Made { log, node, file, preview, term, conversation, outline, other }
}

fn resolve(node: &Node, name: &str) -> Result<Named, String> {
    node.resolve_name(&parse(name).unwrap())
}

#[test]
fn a_window_is_found_by_its_id_and_by_its_path() {
    let m = made();
    assert_eq!(resolve(&m.node, &format!("%{}", m.file.0)), Ok(Named::Window(m.file)));
    assert_eq!(resolve(&m.node, &format!("%{}", m.term.0)), Ok(Named::Window(m.term)));
    // the path is the file's own window, though its preview has it too
    assert_eq!(m.node.window_path(m.preview), "/a/notes.md");
    assert_eq!(resolve(&m.node, "/a/notes.md"), Ok(Named::Window(m.file)));
    assert_eq!(resolve(&m.node, "/a/notes.md:2,3"), Ok(Named::Window(m.file)));
    // a path no window shows is a file to open
    assert_eq!(resolve(&m.node, "/a/unopened.c:12"), Ok(Named::File("/a/unopened.c".into())));
}

#[test]
fn a_face_is_the_lens_of_that_name_and_faces_chain() {
    let m = made();
    let t = m.term.0;
    assert_eq!(resolve(&m.node, "/a/notes.md%preview"), Ok(Named::Window(m.preview)));
    assert_eq!(resolve(&m.node, &format!("%{}%preview:@intro", m.file.0)), Ok(Named::Window(m.preview)));
    assert_eq!(resolve(&m.node, &format!("%{t}%conversation")), Ok(Named::Window(m.conversation)));
    assert_eq!(resolve(&m.node, &format!("%{t}%conversation%outline")), Ok(Named::Window(m.outline)));
    // the nearest lens of that face over the window, in its chain
    assert_eq!(resolve(&m.node, &format!("%{t}%outline")), Ok(Named::Window(m.outline)));
    assert_eq!(resolve(&m.node, &format!("%{}%outline", m.conversation.0)), Ok(Named::Window(m.outline)));
}

#[test]
fn what_is_not_found_is_said_by_its_part() {
    let m = made();
    let t = m.term.0;
    assert_eq!(resolve(&m.node, "%9999"), Err("no window %9999".into()));
    assert_eq!(resolve(&m.node, "%9999%conversation"), Err("no window %9999".into()));
    assert_eq!(resolve(&m.node, &format!("%{t}%preview")), Err(format!("%{t} has no preview face")));
    assert_eq!(resolve(&m.node, &format!("%{t}%conversation%preview")), Err(format!("%{t}%conversation has no preview face")));
    // a face is over its window, never under it
    assert_eq!(resolve(&m.node, &format!("%{}%conversation", m.outline.0)), Err(format!("%{} has no conversation face", m.outline.0)));
    assert_eq!(resolve(&m.node, "/a/other.txt%preview"), Err("/a/other.txt has no preview face".into()));
    assert_eq!(resolve(&m.node, "/a/unopened.md%preview"), Err("no window /a/unopened.md".into()));
}

#[test]
fn a_file_whose_own_name_ends_in_a_face_is_that_file() {
    let mut m = made();
    let col = m.node.state.layout.cols[0].id;
    let odd = m.node.new_window(&mut m.log, col, "/a/notes.md%preview", "odd\n").unwrap();
    assert_eq!(resolve(&m.node, "/a/notes.md%preview"), Ok(Named::Window(odd)));
    assert_eq!(m.node.window_named("/a/notes.md%preview"), Some(odd));
    // and it is not called by its path, which would read as the preview
    assert_eq!(m.node.name_of(odd), format!("%{}", odd.0));
}

#[test]
fn a_window_is_named_by_its_path_or_its_id_and_a_lens_by_its_face() {
    let mut m = made();
    assert_eq!(m.node.name_of(m.file), "/a/notes.md");
    assert_eq!(m.node.name_of(m.preview), "/a/notes.md%preview");
    assert_eq!(m.node.name_of(m.term), format!("%{}", m.term.0));
    assert_eq!(m.node.name_of(m.conversation), format!("%{}%conversation", m.term.0));
    assert_eq!(m.node.name_of(m.outline), format!("%{}%conversation%outline", m.term.0));
    // every name reads back as its window
    for w in [m.file, m.preview, m.term, m.conversation, m.outline, m.other] {
        assert_eq!(m.node.window_named(&m.node.name_of(w)), Some(w), "{}", m.node.name_of(w));
    }
    // a lens whose maker said nothing, or nothing a face is called, is `lens`
    let col = m.node.state.layout.cols[0].id;
    let plain = m.node.new_window(&mut m.log, col, "", "").unwrap();
    let b = m.node.create_buffer_as(&mut m.log, "", "", None, WinKind::File, true).unwrap();
    let l = m.node.lens_text(&mut m.log, plain, b, AttachmentId(7)).unwrap();
    assert_eq!(m.node.name_of(l), format!("%{}%lens", plain.0));
    m.node.name_face(&mut m.log, l, "Not A Face").unwrap();
    assert_eq!(m.node.face_of(l), Some("lens"));
    assert_eq!(resolve(&m.node, &format!("%{}%lens", plain.0)), Ok(Named::Window(l)));
    // and a replica names them the same
    let mut r = Node::new(AttachmentId(99));
    r.catch_up(&m.log).unwrap();
    assert_eq!(r.name_of(m.conversation), m.node.name_of(m.conversation));
}

#[test]
fn a_place_lands_by_any_name_and_selects_its_address() {
    let mut m = made();
    let sel = |n: &Node, w: WindowId| n.selection(ViewId::Body(w)).unwrap();
    // a face, at a range of lines
    let loc = Loc { session: None, name: format!("%{}%conversation", m.term.0), pos: Pos::Addr("2,3".into()) };
    assert_eq!(m.node.land(&mut m.log, &loc).unwrap(), Some(m.conversation));
    assert_eq!(sel(&m.node, m.conversation), (4, 14));
    // a window by its id, at a pattern: from its dot
    let loc = Loc { session: None, name: format!("%{}", m.other.0), pos: Pos::Addr("/x/".into()) };
    assert_eq!(m.node.land(&mut m.log, &loc).unwrap(), Some(m.other));
    assert_eq!(sel(&m.node, m.other), (0, 1));
    // an address that finds nothing leaves the selection where it was
    let loc = Loc { session: None, name: "/a/other.txt".into(), pos: Pos::Addr("/nowhere/".into()) };
    assert_eq!(m.node.land(&mut m.log, &loc).unwrap(), Some(m.other));
    assert_eq!(sel(&m.node, m.other), (0, 1));
    // a window that is not there is no file to open
    let gone = Loc { session: None, name: "%9999".into(), pos: Pos::Keep };
    assert!(matches!(m.node.land(&mut m.log, &gone), Err(CoreError::Missing(why)) if why == "no window %9999"));
    // and a path no window shows is one
    let file = Loc { session: None, name: "/a/unopened.c".into(), pos: Pos::Line(3) };
    assert_eq!(m.node.land(&mut m.log, &file).unwrap(), None);
}
