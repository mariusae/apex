//! Names resolved against a session: a window by its id and by its
//! path, a face of each, a face over a face, and what each failure
//! says. A face is of its window: nothing here has a second window.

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
    preview: FaceRef,
    term: WindowId,
    conversation: FaceRef,
    outline: FaceRef,
    other: WindowId,
}

fn made() -> Made {
    let (mut log, mut node, col) = session();
    let by = AttachmentId(7);
    let file = node.new_window(&mut log, col, "/a/notes.md", "# One\nalpha\nbeta\n# Two\ngamma\n").unwrap();
    let term = node.new_window(&mut log, col, "", "$ make\n").unwrap();
    let other = node.new_window(&mut log, col, "/a/other.txt", "x\n").unwrap();
    let fb = node.state.window(file).unwrap().body_buffer().unwrap();
    let preview = node.face_text(&mut log, file, "preview", fb, by).unwrap();
    let cb = node.create_buffer_as(&mut log, "/a/", "one\ntwo\nthree\n", None, WinKind::File, true).unwrap();
    let conversation = node.face_text(&mut log, term, "conversation", cb, by).unwrap();
    let ob = node.create_buffer_as(&mut log, "/a/+Outline", "one\n", None, WinKind::File, true).unwrap();
    let outline = node.face_text(&mut log, term, "outline", ob, by).unwrap();
    Made { log, node, file, preview, term, conversation, outline, other }
}

fn resolve(node: &Node, name: &str) -> Result<Named, String> {
    node.resolve_name(&parse(name).unwrap())
}

#[test]
fn a_window_is_found_by_its_id_and_by_its_path() {
    let m = made();
    assert_eq!(resolve(&m.node, &format!("%{}", m.file.0)), Ok(Named::Window(m.file.into())));
    // a window's id is its own body, whatever face it shows
    assert_eq!(resolve(&m.node, &format!("%{}", m.term.0)), Ok(Named::Window(m.term.into())));
    assert_eq!(m.node.shown(m.term), m.outline);
    // the path is the file's own body, though its preview has it too
    assert_eq!(m.node.path_of(m.preview), "/a/notes.md");
    assert_eq!(resolve(&m.node, "/a/notes.md"), Ok(Named::Window(m.file.into())));
    assert_eq!(resolve(&m.node, "/a/notes.md:2,3"), Ok(Named::Window(m.file.into())));
    // a path no window shows is a file to open
    assert_eq!(resolve(&m.node, "/a/unopened.c:12"), Ok(Named::File("/a/unopened.c".into())));
}

#[test]
fn a_face_is_the_one_of_that_name_on_its_window_and_a_name_may_say_their_order() {
    let m = made();
    let t = m.term.0;
    assert_eq!(resolve(&m.node, "/a/notes.md%preview"), Ok(Named::Window(m.preview)));
    assert_eq!(resolve(&m.node, &format!("%{}%preview:@intro", m.file.0)), Ok(Named::Window(m.preview)));
    assert_eq!(resolve(&m.node, &format!("%{t}%conversation")), Ok(Named::Window(m.conversation)));
    assert_eq!(resolve(&m.node, &format!("%{t}%conversation%outline")), Ok(Named::Window(m.outline)));
    // a face is its window's: named from the window, wherever it is in
    // the stack
    assert_eq!(resolve(&m.node, &format!("%{t}%outline")), Ok(Named::Window(m.outline)));
    // and no face has a window's id: there is one window here, with two
    // faces, the last put on showing
    let w = m.node.state.window(m.term).unwrap();
    assert_eq!(w.faces.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["conversation", "outline"]);
    assert_eq!((m.conversation.window, m.outline.window), (m.term, m.term));
    assert_eq!(m.node.state.windows.len(), 3, "the file's, the terminal's and the other: no window for a face");
}

#[test]
fn what_is_not_found_is_said_by_its_part() {
    let m = made();
    let t = m.term.0;
    assert_eq!(resolve(&m.node, "%9999"), Err("no window %9999".into()));
    assert_eq!(resolve(&m.node, "%9999%conversation"), Err("no window %9999".into()));
    assert_eq!(resolve(&m.node, &format!("%{t}%preview")), Err(format!("%{t} has no preview face")));
    assert_eq!(resolve(&m.node, &format!("%{t}%conversation%preview")), Err(format!("%{t}%conversation has no preview face")));
    // a second face is looked for over the first, never under it
    assert_eq!(resolve(&m.node, &format!("%{t}%outline%conversation")), Err(format!("%{t}%outline has no conversation face")));
    assert_eq!(resolve(&m.node, "/a/other.txt%preview"), Err("/a/other.txt has no preview face".into()));
    assert_eq!(resolve(&m.node, "/a/unopened.md%preview"), Err("no window /a/unopened.md".into()));
}

#[test]
fn a_file_whose_own_name_ends_in_a_face_is_that_file() {
    let mut m = made();
    let col = m.node.state.layout.cols[0].id;
    let odd = m.node.new_window(&mut m.log, col, "/a/notes.md%preview", "odd\n").unwrap();
    assert_eq!(resolve(&m.node, "/a/notes.md%preview"), Ok(Named::Window(odd.into())));
    assert_eq!(m.node.window_named("/a/notes.md%preview"), Some(odd));
    // and it is not called by its path, which would read as the preview
    assert_eq!(m.node.name_of(odd), format!("%{}", odd.0));
}

#[test]
fn a_window_is_named_by_its_path_or_its_id_and_a_face_after_its_window() {
    let mut m = made();
    assert_eq!(m.node.name_of(m.file), "/a/notes.md");
    assert_eq!(m.node.name_of(m.preview), "/a/notes.md%preview");
    assert_eq!(m.node.name_of(m.term), format!("%{}", m.term.0));
    assert_eq!(m.node.name_of(m.conversation), format!("%{}%conversation", m.term.0));
    // a face over a face is named from the window, as any face is
    assert_eq!(m.node.name_of(m.outline), format!("%{}%outline", m.term.0));
    // every name reads back as the body it names
    for w in [m.file.into(), m.preview, m.term.into(), m.conversation, m.outline, m.other.into()] {
        assert_eq!(m.node.named(&m.node.name_of(w)), Some(w), "{}", m.node.name_of(w));
    }
    // a face whose maker said nothing, or nothing a face is called, is `lens`
    let col = m.node.state.layout.cols[0].id;
    let plain = m.node.new_window(&mut m.log, col, "", "").unwrap();
    let b = m.node.create_buffer_as(&mut m.log, "", "", None, WinKind::File, true).unwrap();
    let l = m.node.face_text(&mut m.log, plain, "", b, AttachmentId(7)).unwrap();
    assert_eq!(m.node.name_of(l), format!("%{}%lens", plain.0));
    let b = m.node.create_buffer_as(&mut m.log, "", "", None, WinKind::File, true).unwrap();
    let odd = m.node.face_text(&mut m.log, plain, "Not A Face", b, AttachmentId(7)).unwrap();
    assert_eq!(m.node.face_name(odd), Some("lens"));
    // the topmost of a name is the one the name means
    assert_eq!(resolve(&m.node, &format!("%{}%lens", plain.0)), Ok(Named::Window(odd)));
    assert_eq!(resolve(&m.node, &format!("%{}%lens%lens", plain.0)), Err(format!("%{}%lens has no lens face", plain.0)));
    m.node.take_face(&mut m.log, odd).unwrap();
    assert_eq!(resolve(&m.node, &format!("%{}%lens", plain.0)), Ok(Named::Window(l)));
    // and a replica names them the same
    let mut r = Node::new(AttachmentId(99));
    r.catch_up(&m.log).unwrap();
    assert_eq!(r.name_of(m.conversation), m.node.name_of(m.conversation));
}

#[test]
fn a_place_lands_by_any_name_and_selects_its_address() {
    let mut m = made();
    let sel = |n: &Node, w: FaceRef| n.selection(w.view()).unwrap();
    // a face, at a range of lines
    let loc = Loc { session: None, name: format!("%{}%conversation", m.term.0), pos: Pos::Addr("2,3".into()) };
    assert_eq!(m.node.land(&mut m.log, &loc).unwrap(), Some(m.term), "the window the face is of");
    assert_eq!(sel(&m.node, m.conversation), (4, 14));
    // (written under the face showing over it, which is left showing)
    assert_eq!(m.node.shown(m.term), m.outline);
    // a window by its id, at a pattern: from its dot
    let loc = Loc { session: None, name: format!("%{}", m.other.0), pos: Pos::Addr("/x/".into()) };
    assert_eq!(m.node.land(&mut m.log, &loc).unwrap(), Some(m.other));
    assert_eq!(sel(&m.node, m.other.into()), (0, 1));
    // an address that finds nothing leaves the selection where it was
    let loc = Loc { session: None, name: "/a/other.txt".into(), pos: Pos::Addr("/nowhere/".into()) };
    assert_eq!(m.node.land(&mut m.log, &loc).unwrap(), Some(m.other));
    assert_eq!(sel(&m.node, m.other.into()), (0, 1));
    // a window that is not there is no file to open
    let gone = Loc { session: None, name: "%9999".into(), pos: Pos::Keep };
    assert!(matches!(m.node.land(&mut m.log, &gone), Err(CoreError::Missing(why)) if why == "no window %9999"));
    // and a path no window shows is one
    let file = Loc { session: None, name: "/a/unopened.c".into(), pos: Pos::Line(3) };
    assert_eq!(m.node.land(&mut m.log, &file).unwrap(), None);
}

/// The file's window and its preview, the text outlined by its
/// headings as Preview gives them: a title, two sections.
fn outlined() -> Made {
    let mut m = made();
    let b = m.node.state.window(m.file).unwrap().body_buffer().unwrap();
    let item = |level, title: &str, at, id: Option<&str>| OutlineItem { level, title: title.into(), at, id: id.map(String::from), ..Default::default() };
    // "# One\nalpha\nbeta\n# Two\ngamma\n"
    m.node.set_outline(&mut m.log, b, SERVER, Some(vec![item(1, "One", 0, Some("one")), item(1, "Two", 17, None)])).unwrap();
    m
}

#[test]
fn a_windows_outline_is_its_sections_under_its_name() {
    let m = outlined();
    let s = m.node.sections(m.preview);
    assert_eq!(s.name.as_deref(), Some("/a/notes.md%preview"));
    // an id its provider gave, and one that is its place in the outline
    assert_eq!(s.sections.iter().map(|x| (x.id.as_str(), x.start, x.end)).collect::<Vec<_>>(), vec![("one", 0, 17), ("2", 17, 29)]);
    // the file's own window has them too, the text being the same
    assert_eq!(m.node.sections(m.file).name.as_deref(), Some("/a/notes.md"));
    assert_eq!(m.node.sections(m.file).sections.len(), 2);
    // a window nobody has outlined has none, and still its name
    let t = m.node.sections(m.term);
    assert!(t.is_empty() && t.name == Some(format!("%{}", m.term.0)));
}

#[test]
fn a_place_lands_on_a_section_and_edit_works_on_one() {
    let mut m = outlined();
    let loc = Loc { session: None, name: "/a/notes.md%preview".into(), pos: Pos::Addr("@2".into()) };
    assert_eq!(m.node.land(&mut m.log, &loc).unwrap(), Some(m.file));
    assert_eq!(m.node.selection(m.preview.view()).unwrap(), (17, 29));
    // the same text under another view: the file's own dot is its own
    assert_eq!(m.node.selection(ViewId::Body(m.file)).unwrap(), (0, 0));
    // Edit, as a word run in the window: print one, change within one
    let run = m.node.run_edit(&mut m.log, m.file, "@one p").unwrap();
    assert_eq!(run.output, "# One\nalpha\nbeta\n");
    m.node.run_edit(&mut m.log, m.file, "@one s/alpha/ALPHA/").unwrap();
    let b = m.node.state.window(m.file).unwrap().body_buffer().unwrap();
    assert_eq!(m.node.state.buffer(b).unwrap().text.to_string(), "# One\nALPHA\nbeta\n# Two\ngamma\n");
    assert_eq!(m.node.run_edit(&mut m.log, m.file, "$@=@").unwrap().output, "/a/notes.md:@2\n");
    assert!(m.node.run_edit(&mut m.log, m.term, "@1 p").is_err());
}

#[test]
fn the_reference_of_a_selection_is_its_section_or_its_range() {
    let mut m = outlined();
    let (file, preview, conversation, other, term): (FaceRef, _, _, FaceRef, _) = (m.file.into(), m.preview, m.conversation, m.other.into(), m.term);
    let at = |m: &mut Made, w: FaceRef, q0, q1| {
        m.node.select(&mut m.log, w.view(), q0, q1).unwrap();
        m.node.reference_of(w).unwrap()
    };
    // a caret in a section; a section selected exactly: the section
    assert_eq!(at(&mut m, file, 8, 8), "/a/notes.md:@one");
    assert_eq!(at(&mut m, file, 20, 20), "/a/notes.md:@2");
    assert_eq!(at(&mut m, file, 17, 29), "/a/notes.md:@2");
    // any other selection: whole lines as lines, part of one as runes
    assert_eq!(at(&mut m, file, 6, 17), "/a/notes.md:2,3");
    assert_eq!(at(&mut m, file, 6, 12), "/a/notes.md:2");
    assert_eq!(at(&mut m, file, 7, 10), "/a/notes.md:#7,#10");
    assert_eq!(at(&mut m, file, 12, 23), "/a/notes.md:3,4", "lines across two sections");
    assert_eq!(at(&mut m, file, 13, 20), "/a/notes.md:#13,#20");
    // in a face, under the face's name
    assert_eq!(at(&mut m, preview, 8, 8), "/a/notes.md%preview:@one");
    assert_eq!(at(&mut m, preview, 7, 10), "/a/notes.md%preview:#7,#10");
    // no outline: as = prints it, under the window's name
    assert_eq!(at(&mut m, conversation, 5, 5), format!("%{}%conversation:2", term.0));
    assert_eq!(at(&mut m, conversation, 4, 14), format!("%{}%conversation:2,3", term.0));
    assert_eq!(at(&mut m, other, 0, 1), "/a/other.txt:#0,#1");
    // every one of them reads back as the selection it was made from
    for (w, q0, q1) in [(file, 17, 29), (file, 6, 17), (file, 7, 10), (preview, 7, 10), (conversation, 4, 14)] {
        let r = at(&mut m, w, q0, q1);
        let parsed = apex_core::names::parse(&r).unwrap();
        assert_eq!(m.node.resolve_name(&parsed), Ok(Named::Window(w)), "{r}");
        let b = m.node.pane(w).unwrap().body_buffer().unwrap();
        let text = m.node.state.buffer(b).unwrap().text.clone();
        assert_eq!(apex_core::names::range(&text, &m.node.sections(w), (0, 0), parsed.address.unwrap()), Ok((q0, q1)), "{r}");
    }
    // an outline's row, as a section of its window
    assert_eq!(m.node.reference_to(preview, Some("one")).as_deref(), Some("/a/notes.md%preview:@one"));
    assert_eq!(m.node.reference_to(preview, None), None);
}

#[test]
fn headings_are_named_by_one_rule() {
    use apex_core::names::{slug, slugs};
    assert_eq!(slug("Getting Started"), "getting-started");
    assert_eq!(slug("  B3: the `plumb` & Look  "), "b3-the-plumb--look");
    assert_eq!(slugs([(None, "Use"), (None, "Use"), (Some("Intro"), "Introduction"), (None, "use-1"), (None, "Use")]), vec!["use", "use-1", "intro", "use-1-1", "use-2"]);
}
