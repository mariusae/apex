//! A window's outline, read in one place (`Node::outline`): whoever
//! said it -- a tool a text's, the daemon a terminal's commands, the
//! client a page's headings -- it is one list of one kind of item, and
//! a body nobody has outlined has none.

use apex_core::*;

fn session() -> (Log, Node, ColumnId, AttachmentId) {
    let mut log = Log::new();
    let (a, _) = log.attach(AttachmentKind::Ui, "ui");
    let mut node = Node::new(a);
    node.catch_up(&log).unwrap();
    let col = node.init_session(&mut log).unwrap();
    (log, node, col, a)
}

fn item(level: u8, title: &str, at: usize, id: Option<&str>) -> OutlineItem {
    OutlineItem { level, title: title.into(), at, id: id.map(String::from), ..Default::default() }
}

/// What the outline says, an entry a tuple: level, title, id, at.
fn said(node: &Node, w: WindowId) -> Option<Vec<(u8, String, String, usize)>> {
    Some(node.outline(w)?.into_iter().map(|i| (i.level, i.title, i.id.expect("every entry has an id"), i.at)).collect())
}

fn e(level: u8, title: &str, id: &str, at: usize) -> (u8, String, String, usize) {
    (level, title.to_string(), id.to_string(), at)
}

/// A text's outline is what a tool gave it, and nothing else: a
/// markdown file's headings are no outline until a tool says they are
/// (Preview, while the file is previewed), though the window is drawn
/// as a document.
#[test]
fn a_texts_outline_is_what_a_tool_said_and_a_document_nobody_outlined_has_none() {
    let (mut log, mut node, col, _) = session();
    let w = node.new_window(&mut log, col, "/a/notes.md", "# One\nalpha\n## Two\nbeta\n").unwrap();
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    assert_eq!(node.outline(w), None);
    assert!(node.sections(w).is_empty());
    // drawn as a document: still none, apex reads no headings itself
    node.append(&mut log, Shard::Window(w), Op::Window(WindowOp::Doc { on: true })).unwrap();
    assert!(node.window_doc(w));
    assert_eq!(node.outline(w), None);
    assert!(node.sections(w).is_empty());
    assert_eq!(node.outline_stamp(w), None);
    // a tool says it (as Preview does, before the face it puts on is there)
    node.set_outline(&mut log, b, SERVER, Some(vec![item(1, "One", 0, Some("one")), item(2, "Two", 12, None)])).unwrap();
    assert_eq!(said(&node, w), Some(vec![e(1, "One", "one", 0), e(2, "Two", "2", 12)]), "an entry given no id has its place");
    assert_eq!(node.sections(w).sections.iter().map(|s| (s.id.as_str(), s.start, s.end)).collect::<Vec<_>>(), vec![("one", 0, 24), ("2", 12, 24)]);
    let stamp = node.outline_stamp(w);
    assert_eq!(stamp.map(|s| s.1), Some(2));
    // taken away, it is gone
    node.set_outline(&mut log, b, SERVER, None).unwrap();
    assert_eq!(node.outline(w), None);
}

/// The outline of a tool that has gone is not the window's any more.
#[test]
fn an_outline_lasts_while_its_provider_is_here() {
    let (mut log, mut node, col, _) = session();
    let w = node.new_window(&mut log, col, "/a/x.go", "func f() {}\n").unwrap();
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    node.set_outline(&mut log, b, AttachmentId(99), Some(vec![item(1, "f", 0, Some("f"))])).unwrap();
    assert_eq!(node.outline(w), None, "its tool is not attached");
}

/// An end a provider says is the entry's extent, moves with the edits,
/// and is what its section is.
#[test]
fn an_entrys_end_is_kept_with_the_text_and_is_its_sections() {
    let (mut log, mut node, col, _) = session();
    //                                         0123456 7890123456 78 9 0123456789 0
    let w = node.new_window(&mut log, col, "/a/x.go", "use x\nfunc f() {\n}\n\nfunc g() {}\n").unwrap();
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    let f = OutlineItem { end: Some(19), ..item(1, "f", 6, Some("f")) };
    let g = OutlineItem { end: Some(32), ..item(1, "g", 20, Some("g")) };
    node.set_outline(&mut log, b, SERVER, Some(vec![f, g])).unwrap();
    let extents = |n: &Node| n.sections(w).sections.iter().map(|s| (s.id.clone(), s.start, s.end)).collect::<Vec<_>>();
    assert_eq!(extents(&node), vec![("f".to_string(), 6, 19), ("g".to_string(), 20, 32)], "f stops at its brace, not at g");
    // text put in inside f: its end goes on, and g with it
    node.insert_text(&mut log, b, 17, "\tx()\n").unwrap();
    assert_eq!(extents(&node), vec![("f".to_string(), 6, 24), ("g".to_string(), 25, 37)]);
    // an end past the text is the text's
    let far = OutlineItem { end: Some(999), ..item(1, "f", 6, None) };
    node.set_outline(&mut log, b, SERVER, Some(vec![far])).unwrap();
    assert_eq!(node.outline(w).unwrap()[0].end, Some(37));
}

/// A terminal's commands are its outline, in the same items: each at
/// its prompt's row under its number since the terminal began; the
/// prompt that waits is none.
#[test]
fn a_terminals_commands_are_its_outline() {
    let (mut log, mut node, col, _) = session();
    let t = TermId(1);
    node.create_shard(&mut log, Shard::Term(t)).unwrap();
    // (its state as its host would have published it: the daemon leads terminals)
    let term = |marks: Vec<PromptMark>| apex_core::state::Term { cols: 20, rows: 4, grid: Vec::new(), links: Vec::new(), cursor: (0, 0), cursor_visible: true, exit: None, top: 0, total: 50, working: false, progress: None, marks, hits: None, alt: false, status: Vec::new(), resume: None };
    node.state.terms.insert(t, term(Vec::new()));
    let w = node.open_term_window(&mut log, col, "/tmp/", None, t).unwrap();
    assert_eq!(node.outline(w), None);
    let mark = |prompt, cmd: Option<&str>, output, end, exit, seq| PromptMark { prompt, output, end, exit, cmd: cmd.map(String::from), started: cmd.map(|_| 1000), ended: end.map(|_| 2000), seq };
    let marks = vec![mark(3, Some("make"), Some(4), Some(9), Some(2), 7), mark(9, Some("ls"), Some(10), None, None, 8), mark(40, None, None, None, None, 0)];
    node.state.terms.insert(t, term(marks.clone()));
    let o = node.outline(w).unwrap();
    assert_eq!(o.iter().map(|i| (i.title.as_str(), i.id.as_deref(), i.at, i.output, i.exit, i.end)).collect::<Vec<_>>(), vec![("make", Some("7"), 3, Some((4, Some(9))), Some(2), None), ("ls", Some("8"), 9, Some((10, None)), None, None)]);
    // the one conversion, which the terminal's host uses for its sections
    assert_eq!(apex_core::outline::numbered(apex_core::outline::of_marks(&marks)), o);
    // its text is its host's: no sections are made here
    assert!(node.sections(w).is_empty());
}

/// A page's outline is what the client showing it passes on, kept on
/// the window; said again unchanged it writes nothing, and a section of
/// it is what the page is gone to by.
#[test]
fn a_pages_outline_is_the_windows_and_is_written_only_when_it_differs() {
    let (mut log, mut node, col, me) = session();
    let w = node.open_web_window(&mut log, col, "https://example.com/").unwrap();
    assert_eq!(node.outline(w), None);
    let heads = || vec![item(1, "Guide", 0, Some("guide")), item(2, "Icons", 1, Some("icons")), item(2, "Use", 2, Some("use"))];
    let len = |log: &Log| log.since(Shard::Window(w), 0).len();
    let before = len(&log);
    node.set_page_outline(&mut log, w, me, Some(heads())).unwrap();
    assert_eq!(len(&log), before + 1);
    assert_eq!(said(&node, w), Some(vec![e(1, "Guide", "guide", 0), e(2, "Icons", "icons", 1), e(2, "Use", "use", 2)]));
    // the page laid out again says the same outline: nothing is written
    for _ in 0..5 {
        node.set_page_outline(&mut log, w, me, Some(heads())).unwrap();
    }
    assert_eq!(len(&log), before + 1);
    // another outline is written
    let mut grown = heads();
    grown.push(item(1, "More", 3, Some("more")));
    node.set_page_outline(&mut log, w, me, Some(grown.clone())).unwrap();
    assert_eq!((len(&log), node.outline(w).map(|o| o.len())), (before + 2, Some(4)));
    // as is the same one to be shown another way, once
    let wide = apex_core::buffer::Show { lead: None, wide: true };
    for _ in 0..3 {
        node.set_page_outline_shown(&mut log, w, me, Some(grown.clone()), wide.clone()).unwrap();
    }
    assert_eq!((len(&log), node.outline_show(w)), (before + 3, wide));
    node.set_page_outline(&mut log, w, me, Some(grown)).unwrap();
    assert_eq!((len(&log), node.outline_show(w)), (before + 4, Default::default()));
    // a section of it is an entry to go to; nothing else is an address in a page
    assert_eq!(node.page_entry(w, "@icons"), Ok(1));
    assert_eq!(node.page_entry(w, "@nope"), Err("no section @nope".to_string()));
    assert!(node.page_entry(w, "3,5").is_err());
    // a page has no text here, and so no sections to read
    assert!(node.sections(w).is_empty());
    // gone to: the window scrolled to that entry, as the log says it
    let loc = Loc { session: None, name: format!("%{}", w.0), pos: Pos::Addr("@use".into()) };
    assert_eq!(node.land(&mut log, &loc).unwrap(), Some(w));
    assert_eq!(node.state.window(w).unwrap().scroll, Some(Scroll::Outline(2)));
    // navigated, the entry it was scrolled to is not the new document's
    node.web_navigate(&mut log, w, "https://example.com/other").unwrap();
    assert_eq!(node.state.window(w).unwrap().scroll, None);
    // a text is not given a page's outline
    let text = node.new_window(&mut log, col, "/a/x", "x\n").unwrap();
    assert!(node.set_page_outline(&mut log, text, me, Some(heads())).is_err());
}

/// A face whose lines stand for the entries of the body under it (the
/// Outline lens) has no outline of its own.
#[test]
fn lines_that_stand_for_anothers_entries_are_no_outline() {
    let (mut log, mut node, col, _) = session();
    let w = node.new_window(&mut log, col, "/a/+Outline", "make\nls\n").unwrap();
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    node.set_outline(&mut log, b, SERVER, Some(vec![OutlineItem { of: Some(0), ..item(1, "make", 0, None) }, OutlineItem { of: Some(1), ..item(1, "ls", 5, None) }])).unwrap();
    assert_eq!(node.outline(w), None);
    assert_eq!(node.said_outline(w).map(|o| o.items.len()), Some(2), "what was said is still there for what reads a line's entry");
}

#[test]
fn ids_are_told_apart_in_order_and_an_id_may_begin_with_an_underscore() {
    let ids = |v: &[&str]| apex_core::names::distinct(v.iter().map(|s| s.to_string()));
    assert_eq!(ids(&["new", "A.new", "new", "new", "new-1"]), vec!["new", "A.new", "new-1", "new-2", "new-1-1"]);
    for (id, ok) in [("paint_lane", true), ("__init__", true), ("A.b-c", true), ("34", true), ("-x", false), (".x", false), ("a b", false), ("", false)] {
        assert_eq!(apex_core::names::is_section_id(id), ok, "{id}");
    }
}

/// How an outline's list is shown is its provider's to say, with the
/// outline: where each title is cut when it is too long, what the
/// titles share that is said once, and whether the list is made wide
/// for them. It is kept as said and read back by whoever draws it;
/// nothing said is nothing asked, and a terminal's, the daemon's, asks
/// nothing.
#[test]
fn how_an_outline_is_shown_is_its_providers_to_say() {
    use apex_core::buffer::{Crop, Show};
    let (mut log, mut node, col, _) = session();
    let w = node.new_window(&mut log, col, "/a/x.diff", "one\ntwo\n").unwrap();
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    assert_eq!(node.outline_show(w), Show::default(), "no outline");
    node.set_outline(&mut log, b, SERVER, Some(vec![item(1, "src/a.rs", 0, None)])).unwrap();
    assert_eq!(node.outline_show(w), Show::default(), "nothing said");
    assert_eq!(node.outline(w).unwrap()[0].crop, Crop::End);
    let plain = node.outline_stamp(w);
    // said: kept, an entry's rule with the entry
    let show = Show { lead: Some("src/".into()), wide: true };
    let path = OutlineItem { crop: Crop::Start, ..item(1, "src/a.rs", 0, None) };
    node.set_outline_shown(&mut log, b, SERVER, Some(vec![path.clone()]), show.clone()).unwrap();
    assert_eq!(node.outline_show(w), show);
    assert_eq!(node.outline(w).unwrap()[0].crop, Crop::Start);
    assert_eq!(node.outline(w).unwrap()[0].title, "src/a.rs", "the title is the whole of it still");
    // what is drawn from it is made again: it is another outline
    assert_ne!(node.outline_stamp(w), plain);
    let wide = node.outline_stamp(w);
    node.set_outline_shown(&mut log, b, SERVER, Some(vec![path]), Show { lead: None, wide: true }).unwrap();
    assert_ne!(node.outline_stamp(w), wide);
    // a replica has it as it was said
    let mut other = Node::new(log.attach(AttachmentKind::Ui, "other").0);
    other.catch_up(&log).unwrap();
    assert_eq!(other.outline_show(w), Show { lead: None, wide: true });
    assert_eq!(other.outline(w).unwrap()[0].crop, Crop::Start);
    // as a tool or a page writes a rule
    assert_eq!([Crop::named("start"), Crop::named("middle"), Crop::named("end"), Crop::named("left")], [Some(Crop::Start), Some(Crop::Middle), Some(Crop::End), None]);
}
