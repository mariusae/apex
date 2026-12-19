//! Acceptance and property tests for the core: a leader node drives a
//! session through the log store, a follower replays it, and the two must
//! agree byte for byte; plus fencing, undo, views, commands and Edit.

use apex_core::*;
use proptest::prelude::*;

fn session() -> (Log, Node, ColumnId) {
    let mut log = Log::new();
    let (a, _) = log.attach(AttachmentKind::Ui, "ui");
    let mut node = Node::new(a);
    node.catch_up(&log).unwrap();
    let col = node.init_session(&mut log).unwrap();
    (log, node, col)
}

fn follower(log: &Log) -> Node {
    let mut f = Node::new(AttachmentId(4242));
    f.catch_up(log).unwrap();
    f
}

fn text(node: &Node, w: WindowId) -> String {
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    node.state.buffer(b).unwrap().text.to_string()
}

fn sel(node: &Node, v: ViewId) -> (usize, usize) {
    node.selection(v).unwrap()
}

#[test]
fn typing_and_replication() {
    let (mut log, mut node, col) = session();
    let w = node.new_window(&mut log, col, "f.txt", "").unwrap();
    let v = ViewId::Body(w);
    for c in "hello".chars() {
        node.insert(&mut log, v, &c.to_string()).unwrap();
    }
    node.backspace(&mut log, v).unwrap();
    node.insert(&mut log, v, "p!").unwrap();
    assert_eq!(text(&node, w), "hellp!");
    assert_eq!(sel(&node, v), (6, 6));
    let f = follower(&log);
    assert_eq!(f.state.hash(), node.state.hash());
    assert_eq!(text(&f, w), "hellp!");
}

#[test]
fn zerox_shares_the_buffer_with_independent_selections() {
    let (mut log, mut node, col) = session();
    let w1 = node.new_window(&mut log, col, "f", "one two three").unwrap();
    let w2 = node.zerox(&mut log, w1).unwrap();
    let (v1, v2) = (ViewId::Body(w1), ViewId::Body(w2));
    node.select(&mut log, v1, 0, 3).unwrap(); // "one"
    node.select(&mut log, v2, 8, 13).unwrap(); // "three"
    node.replace_selection(&mut log, v1, "ONE!").unwrap();
    assert_eq!(text(&node, w2), "ONE! two three");
    assert_eq!(sel(&node, v2), (9, 14)); // shifted, still "three"
    assert_eq!(node.selected_text(v2).unwrap(), "three");
    // undo in either window undoes the shared buffer
    node.undo(&mut log, v2).unwrap();
    assert_eq!(text(&node, w1), "one two three");
    assert_eq!(f_hash(&log), node.state.hash());
    // deleting one window keeps the buffer; deleting the last removes it
    node.delete_window(&mut log, w1).unwrap();
    assert!(node.state.buffers.values().any(|b| b.name == "f"));
    node.delete_window(&mut log, w2).unwrap();
    assert!(!node.state.buffers.values().any(|b| b.name == "f"));
    assert_eq!(f_hash(&log), node.state.hash());
}

fn f_hash(log: &Log) -> [u8; 32] {
    follower(log).state.hash()
}

#[test]
fn cut_snarf_paste_undo_redo() {
    let (mut log, mut node, col) = session();
    let w = node.new_window(&mut log, col, "f", "abcdef").unwrap();
    let v = ViewId::Body(w);
    node.select(&mut log, v, 1, 3).unwrap();
    node.cut(&mut log, v).unwrap();
    assert_eq!(text(&node, w), "adef");
    assert_eq!(node.state.layout.snarf, "bc");
    node.select(&mut log, v, 4, 4).unwrap();
    node.paste(&mut log, v).unwrap();
    assert_eq!(text(&node, w), "adefbc");
    assert_eq!(sel(&node, v), (4, 6)); // pasted text selected
    assert!(node.undo(&mut log, v).unwrap());
    assert_eq!(text(&node, w), "adef");
    assert!(node.undo(&mut log, v).unwrap());
    assert_eq!(text(&node, w), "abcdef");
    assert_eq!(sel(&node, v), (1, 3));
    assert!(!node.undo(&mut log, v).unwrap());
    assert!(node.redo(&mut log, v).unwrap());
    assert_eq!(text(&node, w), "adef");
    assert_eq!(f_hash(&log), node.state.hash());
}

/// A clean file's window, as Get leaves it.
fn file_window(log: &mut Log, node: &mut Node, col: ColumnId, name: &str, text: &str) -> WindowId {
    let b = node.create_buffer(log, name, text, Some(Text::new(text).content_hash())).unwrap();
    node.open_window(log, col, b).unwrap()
}

#[test]
fn a_cut_with_nothing_selected_marks_the_file_changed_until_put() {
    let (mut log, mut node, col) = session();
    let w = file_window(&mut log, &mut node, col, "/w/f.txt", "abcdef");
    let v = ViewId::Body(w);
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    assert!(!node.window_verbs(w).contains(&"Put"));
    // the 1-2 chord with a null selection: nothing cut, but Put shows
    node.select(&mut log, v, 2, 2).unwrap();
    node.mark(&mut log, v).unwrap();
    node.cut(&mut log, v).unwrap();
    assert_eq!(text(&node, w), "abcdef");
    assert!(node.state.buffer(b).unwrap().dirty());
    assert!(node.window_verbs(w).contains(&"Put"));
    assert!(node.window_unsaved(w));
    assert_eq!(f_hash(&log), node.state.hash());
    assert!(follower(&log).state.buffer(b).unwrap().dirty());
    // Put clears it
    let version = node.state.buffer(b).unwrap().version;
    let disk_hash = Some(Text::new("abcdef").content_hash());
    node.append(&mut log, Shard::Buffer(b), Op::Buffer(BufferOp::Clean { version, disk_hash })).unwrap();
    assert!(!node.state.buffer(b).unwrap().dirty());
    assert!(!node.window_verbs(w).contains(&"Put"));
    // Cut run as a command marks it too; so does Paste
    node.run_builtin(&mut log, ExecCtx::Window(w), "Cut").unwrap();
    assert!(node.state.buffer(b).unwrap().dirty());
    assert_eq!(f_hash(&log), node.state.hash());
}

#[test]
fn marking_leaves_tags_scratch_and_dirty_windows_alone() {
    let (mut log, mut node, col) = session();
    let w = file_window(&mut log, &mut node, col, "/w/f.txt", "abc");
    let tag = node.state.window(w).unwrap().tag;
    node.mark(&mut log, ViewId::Tag(w)).unwrap();
    assert!(!node.state.buffer(tag).unwrap().marked);
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    assert!(!node.state.buffer(b).unwrap().marked);
    let s = node.new_window_as(&mut log, col, "/w/+notes", "x", &Spec::scratch(None)).unwrap();
    node.mark(&mut log, ViewId::Body(s)).unwrap();
    assert!(!body_marked(&node, s));
    // already dirty by its text: nothing to mark, so undoing it all is
    // clean again
    node.select(&mut log, ViewId::Body(w), 0, 0).unwrap();
    node.insert(&mut log, ViewId::Body(w), "X").unwrap();
    node.mark(&mut log, ViewId::Body(w)).unwrap();
    assert!(!body_marked(&node, w));
    node.undo(&mut log, ViewId::Body(w)).unwrap();
    assert!(!node.state.buffer(b).unwrap().dirty());
}

fn body_marked(node: &Node, w: WindowId) -> bool {
    node.state.buffer(node.state.window(w).unwrap().body_buffer().unwrap()).unwrap().marked
}

#[test]
fn a_cut_with_a_selection_still_cuts_it() {
    let (mut log, mut node, col) = session();
    let w = file_window(&mut log, &mut node, col, "/w/f.txt", "abcdef");
    let v = ViewId::Body(w);
    node.select(&mut log, v, 1, 3).unwrap();
    node.mark(&mut log, v).unwrap();
    node.cut(&mut log, v).unwrap();
    assert_eq!(text(&node, w), "adef");
    assert_eq!(node.state.layout.snarf, "bc");
    assert_eq!(sel(&node, v), (1, 1));
    assert!(node.window_verbs(w).contains(&"Put"));
}

#[test]
fn renaming_a_file_window_marks_it_changed() {
    let (mut log, mut node, col) = session();
    let w = file_window(&mut log, &mut node, col, "/w/f.txt", "abc");
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    // the same name again changes nothing
    node.set_window_path(&mut log, w, "/w/f.txt").unwrap();
    assert!(!node.state.buffer(b).unwrap().dirty());
    // a new name is not on disk yet: Put shows, as after acme's wincommit
    node.set_window_path(&mut log, w, "/w/g.txt").unwrap();
    assert_eq!(node.window_path(w), "/w/g.txt");
    assert!(node.state.buffer(b).unwrap().dirty());
    assert!(node.window_verbs(w).contains(&"Put"));
    assert_eq!(f_hash(&log), node.state.hash());
    assert!(follower(&log).state.buffer(b).unwrap().dirty());
    // Put to it cleans it
    let version = node.state.buffer(b).unwrap().version;
    node.append(&mut log, Shard::Buffer(b), Op::Buffer(BufferOp::Clean { version, disk_hash: Some(Text::new("abc").content_hash()) })).unwrap();
    assert!(!node.state.buffer(b).unwrap().dirty());
    // a scratch window is renamed but has no file to mark
    let s = node.new_window_as(&mut log, col, "/w/+notes", "x", &Spec::scratch(None)).unwrap();
    node.set_window_path(&mut log, s, "/w/+other").unwrap();
    assert!(!body_marked(&node, s));
}

#[test]
fn a_window_made_with_or_first_given_a_name_starts_clean() {
    let (mut log, mut node, col) = session();
    // New NAME (or B3) on a file that isn't there: as acme, clean
    let w = node.new_window_as(&mut log, col, "/w/absent.txt", "", &Spec::default()).unwrap();
    assert!(!node.state.buffer(node.state.window(w).unwrap().body_buffer().unwrap()).unwrap().dirty());
    assert!(!node.window_verbs(w).contains(&"Put"));
    // `apex new NAME`: New, then the unnamed window given its name
    let before: Vec<WindowId> = node.state.windows.keys().copied().collect();
    node.exec(&mut log, ExecCtx::Top, "New").unwrap();
    let n = node.state.windows.keys().copied().find(|w| !before.contains(w)).unwrap();
    node.set_window_path(&mut log, n, "/w/new.txt").unwrap();
    assert_eq!(node.window_path(n), "/w/new.txt");
    assert!(!body_marked(&node, n));
    assert!(!node.state.buffer(node.state.window(n).unwrap().body_buffer().unwrap()).unwrap().dirty());
    assert_eq!(f_hash(&log), node.state.hash());
    // named, it is a file: renaming it again marks it
    node.set_window_path(&mut log, n, "/w/other.txt").unwrap();
    assert!(body_marked(&node, n));
}

#[test]
fn typing_undoes_as_one_group_until_a_mouse_action() {
    let (mut log, mut node, col) = session();
    let w = node.new_window(&mut log, col, "f", "").unwrap();
    let v = ViewId::Body(w);
    for c in "abc".chars() {
        node.insert(&mut log, v, &c.to_string()).unwrap();
    }
    node.select(&mut log, v, 3, 3).unwrap(); // a click ends the run
    for c in "def".chars() {
        node.insert(&mut log, v, &c.to_string()).unwrap();
    }
    node.undo(&mut log, v).unwrap();
    assert_eq!(text(&node, w), "abc");
    node.undo(&mut log, v).unwrap();
    assert_eq!(text(&node, w), "");
}

#[test]
fn edit_language_is_lowered_into_entries() {
    let (mut log, mut node, col) = session();
    let w = node.new_window(&mut log, col, "f", "a1b22c\n").unwrap();
    let v = ViewId::Body(w);
    let run = node.run_edit(&mut log, w, ",x/[0-9]+/ c/N/").unwrap();
    assert_eq!(text(&node, w), "aNbNc\n");
    assert_eq!(sel(&node, v), (1, 4)); // acme's merged-change selection
    assert!(run.output.is_empty());
    let run = node.run_edit(&mut log, w, ",p").unwrap();
    assert_eq!(run.output, "aNbNc\n");
    // one undo group for the whole program
    node.undo(&mut log, v).unwrap();
    assert_eq!(text(&node, w), "a1b22c\n");
    // the empty pattern remembers the last one across programs
    node.run_edit(&mut log, w, ",s/[0-9]+/X/").unwrap();
    node.run_edit(&mut log, w, ",x// c/Y/").unwrap();
    assert_eq!(text(&node, w), "aXbYc\n");
    assert_eq!(f_hash(&log), node.state.hash());
    // errors are errors
    assert!(node.run_edit(&mut log, w, "s/zzz/y/").is_err());
}

#[test]
fn edit_programs_that_reach_the_world_are_the_servers() {
    for p in ["Edit ,|sort", "Edit ,>diff $% -", "Edit <date", "Edit w", "Edit 2r f", "Edit e", "Edit f x", "Edit B a.c", "Edit D", "Edit ,x/a/ { c/b/\n|tr a-z A-Z\n}"] {
        assert_eq!(Node::resolve(p), Handler::Server, "{p}");
    }
    // text commands stay the leader's, and so does a program that does
    // not parse, to say why
    for p in ["Edit ,x/foo/ c/bar/", "Edit ,p", "Edit u", "Edit ,q"] {
        assert_eq!(Node::resolve(p), Handler::Leader, "{p}");
    }
    // the leader cannot run one: it fails, and nothing before is applied
    let (mut log, mut node, col) = session();
    let w = node.new_window(&mut log, col, "f", "abc\n").unwrap();
    assert!(node.run_edit(&mut log, w, ",x/b/ c/B/\n,|sort").is_err());
    assert_eq!(text(&node, w), "abc\n");
}

#[test]
fn commands_are_logged_with_their_handler() {
    let (mut log, mut node, col) = session();
    let w = node.new_window(&mut log, col, "f", "hello world").unwrap();
    let v = ViewId::Body(w);
    node.select(&mut log, v, 0, 5).unwrap();
    // a built-in runs here and is Done
    let r = node.exec(&mut log, ExecCtx::Window(w), "Cut").unwrap();
    assert!(matches!(r, Executed::Done(_)));
    assert_eq!(text(&node, w), " world");
    let win = node.state.window(w).unwrap();
    let rec = win.execs.values().last().unwrap();
    assert_eq!(rec.handler, Handler::Leader);
    assert_eq!(rec.status, state::ExecStatus::Done);
    assert_eq!(rec.at.q1, 5);
    // a server command is recorded and deferred
    let r = node.exec(&mut log, ExecCtx::Window(w), "Put").unwrap();
    assert!(matches!(r, Executed::Deferred(_)));
    assert_eq!(node.state.window(w).unwrap().execs.values().last().unwrap().status, state::ExecStatus::Pending);
    // Look searches the body
    node.select(&mut log, v, 0, 0).unwrap();
    node.exec(&mut log, ExecCtx::Window(w), "Look orl").unwrap();
    assert_eq!(sel(&node, v), (2, 5));
    // Edit from the tag runs on the body and prints to the output
    // window: what it printed, under the program
    node.exec(&mut log, ExecCtx::Window(w), "Edit ,p").unwrap();
    let output = node.state.buffers.values().find(|b| b.kind == WinKind::Output).expect("output window created");
    assert_eq!(output.text.to_string(), "% Edit ,p\n world\n");
    // Exit asks the client to quit
    assert!(matches!(node.exec(&mut log, ExecCtx::Top, "Exit").unwrap(), Executed::Quit(_)));
    assert_eq!(f_hash(&log), node.state.hash());
}

/// What was asked for in a directory is in its output window: a run of
/// it after another, each under what it answers and each an entry of
/// the window's outline; on screen, where an errors window is not.
#[test]
fn a_directorys_output_is_a_window_of_runs_each_an_entry() {
    let (mut log, mut node, _col) = session();
    // nothing printed is no entry, and no window
    assert_eq!(node.output(&mut log, Some("/tmp/out"), "true", "", Some(0)).unwrap(), None);
    assert!(node.output_window(Some("/tmp/out")).is_none());
    let w = node.output(&mut log, Some("/tmp/out"), "grep -n foo *.rs", "a.rs:3:foo\nb.rs:9:foo\n", Some(0)).unwrap().unwrap();
    assert_eq!((node.window_kind(w), node.window_path(w)), (WinKind::Output, "/tmp/out/".to_string()));
    // in a column, and no diagnostic: it is not kept out of the way
    assert!(node.state.layout.stashed_of(w).is_none() && !node.window_diagnostic(w));
    assert_eq!(text(&node, w), "% grep -n foo *.rs\na.rs:3:foo\nb.rs:9:foo\n");
    // what it printed is selected, as an errors window's new text is
    assert_eq!(sel(&node, ViewId::Body(w)), (19, 41));
    // a second run, which failed and did not end its last line: under
    // the first, in the same window, and the errors window is another
    assert_eq!(node.output(&mut log, Some("/tmp/out"), "make", "cc x.c", Some(2)).unwrap(), Some(w));
    node.errors(&mut log, Some("/tmp/out"), "make: exit 2\n").unwrap();
    assert_ne!(node.errors_window(Some("/tmp/out")), Some(w));
    assert_eq!(text(&node, w), "% grep -n foo *.rs\na.rs:3:foo\nb.rs:9:foo\n% make\ncc x.c\n");
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    let items = |n: &Node| n.state.buffer(b).unwrap().outline.clone().unwrap().items;
    let said: Vec<_> = items(&node).iter().map(|i| (i.title.clone(), i.at, i.output, i.exit, i.id.clone())).collect();
    assert_eq!(said, [("grep -n foo *.rs".to_string(), 0, Some((19, Some(41))), Some(0), Some("1".to_string())), ("make".to_string(), 41, Some((48, Some(55))), Some(2), Some("2".to_string()))]);
    // a run cut out whole is no entry
    node.select(&mut log, ViewId::Body(w), 41, 55).unwrap();
    node.cut(&mut log, ViewId::Body(w)).unwrap();
    assert_eq!(items(&node).len(), 1);
    node.select(&mut log, ViewId::Body(w), 0, 41).unwrap();
    node.cut(&mut log, ViewId::Body(w)).unwrap();
    assert!(items(&node).is_empty() && text(&node, w).is_empty());
    node.output(&mut log, Some("/tmp/out"), "date", "now\n", None).unwrap();
    assert_eq!(items(&node).iter().map(|i| (i.at, i.id.clone())).collect::<Vec<_>>(), [(0, Some("1".to_string()))]);
    // stashed, it comes back for what is printed next: it was asked for
    node.stash_window(&mut log, w).unwrap();
    assert!(node.state.layout.stashed_of(w).is_some());
    node.output(&mut log, Some("/tmp/out"), "date", "later\n", None).unwrap();
    assert!(node.state.layout.stashed_of(w).is_none());
    // squeezed to its tag by a window beside it maximized (B2), or
    // hidden behind one given the column (B3): it shows lines again
    let col = node.state.layout.cols[node.state.layout.place_of(w).unwrap().0].id;
    let other = node.new_window(&mut log, col, "/tmp/out/x", "x\n").unwrap();
    let lines = |n: &Node| {
        let (ci, wi) = n.state.layout.place_of(w).unwrap();
        (n.state.layout.cols[ci].hides(w), n.state.layout.cols[ci].wins[wi].fr_maxlines(n.tiling.body_font_height(w).max(1)))
    };
    node.grow_window(&mut log, other, 2).unwrap();
    assert_eq!(lines(&node), (false, 0));
    node.output(&mut log, Some("/tmp/out"), "date", "squeezed\n", None).unwrap();
    assert!(lines(&node).1 > 0, "{:?}", lines(&node));
    node.grow_window(&mut log, other, 3).unwrap();
    assert!(lines(&node).0);
    node.output(&mut log, Some("/tmp/out"), "date", "hidden\n", None).unwrap();
    assert!(!lines(&node).0 && lines(&node).1 > 0, "{:?}", lines(&node));
    // another directory's is another window, and the session's its own
    let other = node.output(&mut log, Some("/tmp/elsewhere"), "ls", "x\n", None).unwrap().unwrap();
    let top = node.output(&mut log, None, "ls", "x\n", None).unwrap().unwrap();
    assert!(other != w && top != w && top != other);
}

#[test]
fn end_warns_once_as_del_does_then_lets_the_session_go() {
    let (mut log, mut node, col) = session();
    // a clean file, a scratch window and a directory: nothing to ask
    let _ = node.new_window(&mut log, col, "/tmp/end-clean", "x").unwrap();
    let s = node.new_window_as(&mut log, col, "/tmp/", "x", &Spec { kind: WinKind::Errors, scratch: true, ..Default::default() }).unwrap();
    node.insert(&mut log, ViewId::Body(s), "y").unwrap();
    assert!(node.session_clean(&mut log).unwrap());
    // a modified file, on two windows: warned once, and the session held
    let f = node.new_window(&mut log, col, "/tmp/end-f", "x").unwrap();
    node.insert(&mut log, ViewId::Body(f), "y").unwrap();
    let _ = node.zerox(&mut log, f).unwrap();
    assert!(!node.session_clean(&mut log).unwrap());
    let errors: String = node.state.buffers.values().filter(|b| b.kind == WinKind::Errors).map(|b| b.text.to_string()).collect();
    assert_eq!(errors.matches("/tmp/end-f modified").count(), 1, "{errors:?}");
    // asked again with nothing changed: it may go
    assert!(node.session_clean(&mut log).unwrap());
    // changed since the warning: warned again
    node.insert(&mut log, ViewId::Body(f), "z").unwrap();
    assert!(!node.session_clean(&mut log).unwrap());
}

#[test]
fn del_warns_once_on_a_dirty_buffer() {
    let (mut log, mut node, col) = session();
    let w = node.new_window(&mut log, col, "f", "x").unwrap();
    node.insert(&mut log, ViewId::Body(w), "y").unwrap();
    // acme's winclean: the first Del warns in +Errors and does nothing
    let r = node.exec(&mut log, ExecCtx::Window(w), "Del").unwrap();
    assert!(matches!(r, Executed::Done(_)));
    assert!(node.state.window(w).is_ok());
    let errors = node.state.buffers.values().find(|b| b.kind == WinKind::Errors).map(|b| b.text.to_string()).unwrap_or_default();
    assert!(errors.contains("f modified"), "{errors:?}");
    let r = node.exec(&mut log, ExecCtx::Window(w), "Del").unwrap();
    assert!(matches!(r, Executed::Done(_)));
    assert!(node.state.window(w).is_err());
    // Zerox'd window: Del without warning while another view remains
    let w = node.new_window(&mut log, col, "g", "x").unwrap();
    node.insert(&mut log, ViewId::Body(w), "y").unwrap();
    let w2 = node.zerox(&mut log, w).unwrap();
    assert!(matches!(node.exec(&mut log, ExecCtx::Window(w2), "Del").unwrap(), Executed::Done(_)));
    assert_eq!(f_hash(&log), node.state.hash());
}

#[test]
fn columns_new_delete_sort() {
    let (mut log, mut node, col) = session();
    // a session starts with two columns, as acme does
    assert_eq!(node.state.layout.cols.len(), 2);
    let first = node.state.layout.cols[0].id;
    let c2 = match node.exec(&mut log, ExecCtx::Top, "Newcol").unwrap() {
        Executed::Done(_) => node.state.layout.cols[2].id,
        other => panic!("{other:?}"),
    };
    let wb = node.new_window(&mut log, c2, "b", "").unwrap();
    let wa = node.new_window(&mut log, c2, "a", "").unwrap();
    node.exec(&mut log, ExecCtx::Column(c2), "Sort").unwrap();
    let wins: Vec<WindowId> = node.state.layout.column(c2).unwrap().wins.iter().map(|s| s.window).collect();
    // acme's Newcol made an empty window too; its empty name sorts first
    assert_eq!(wins.len(), 3);
    assert_eq!(&wins[1..], &[wa, wb]);
    assert!(matches!(node.exec(&mut log, ExecCtx::Column(c2), "Delcol").unwrap(), Executed::Done(_)));
    assert_eq!(node.state.layout.cols.len(), 2);
    // acme lets the last column go too; New makes one again
    assert!(matches!(node.exec(&mut log, ExecCtx::Column(first), "Delcol").unwrap(), Executed::Done(_)));
    assert!(matches!(node.exec(&mut log, ExecCtx::Column(col), "Delcol").unwrap(), Executed::Done(_)));
    assert_eq!(node.state.layout.cols.len(), 0);
    node.exec(&mut log, ExecCtx::Top, "New").unwrap();
    assert_eq!(node.state.layout.cols.len(), 1);
    assert_eq!(f_hash(&log), node.state.hash());
}

#[test]
fn a_held_log_takes_nothing_typed_and_loses_nothing() {
    let (mut log, mut node, col) = session();
    let w = node.new_window(&mut log, col, "f", "abc").unwrap();
    let v = ViewId::Body(w);
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    let before = (node.state.hash(), log.last_seq(Shard::Buffer(b)), log.last_seq(Shard::Layout));
    // the link is not up: what is typed, cut, or made is refused where
    // it would be sequenced, and the replica is as it was
    log.hold(true);
    let err = node.insert(&mut log, v, "x").unwrap_err();
    assert!(matches!(err, CoreError::Log(LogError::Held { .. })), "{err}");
    assert!(node.insert_text(&mut log, b, 0, "y").is_err());
    assert!(node.select(&mut log, v, 0, 1).is_err());
    assert!(node.new_window(&mut log, col, "g", "").is_err());
    assert_eq!((node.state.hash(), log.last_seq(Shard::Buffer(b)), log.last_seq(Shard::Layout)), before);
    assert_eq!(text(&node, w), "abc");
    assert_eq!(node.state.windows.len(), 1, "a window half made");
    // let go, it is typed into as before
    log.hold(false);
    node.insert(&mut log, v, "x").unwrap();
    assert_eq!(text(&node, w), "xabc");
    assert_eq!(follower(&log).state.hash(), node.state.hash());
}

#[test]
fn fencing_rejects_a_stale_leader() {
    let (mut log, mut node, col) = session();
    let w = node.new_window(&mut log, col, "f", "abc").unwrap();
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    // a second UI attaches; the first does not answer, so it is reclaimed
    let (a2, _) = log.attach(AttachmentKind::Ui, "ui2");
    log.reclaim(Shard::Buffer(b)).unwrap();
    let mut node2 = Node::new(a2);
    node2.catch_up(&log).unwrap();
    node2.take_lease(&mut log, Shard::Buffer(b)).unwrap();
    // the old leader's appends are refused
    let err = node.insert(&mut log, ViewId::Body(w), "x").unwrap_err();
    assert!(matches!(err, CoreError::Log(LogError::Fenced { .. })));
    // the new leader's are not, and the old node catches up as a follower
    node2.select(&mut log, ViewId::Body(w), 0, 0).unwrap();
    node2.insert(&mut log, ViewId::Body(w), "Z").unwrap();
    node.catch_up(&log).unwrap();
    assert_eq!(text(&node, w), "Zabc");
    assert_eq!(node.state.hash(), node2.state.hash());
    assert!(!node.leads(Shard::Buffer(b)));
    // cooperative transfer back: release, then grant
    node2.release_lease(&mut log, Shard::Buffer(b)).unwrap();
    node.take_lease(&mut log, Shard::Buffer(b)).unwrap();
    node.insert(&mut log, ViewId::Body(w), "!").unwrap();
    assert_eq!(text(&node, w), "Z!abc");
}

#[test]
fn snapshot_plus_tail_equals_replay() {
    let (mut log, mut node, col) = session();
    let w = node.new_window(&mut log, col, "f", "").unwrap();
    let v = ViewId::Body(w);
    for i in 0..50 {
        node.insert(&mut log, v, &format!("{i} ")).unwrap();
    }
    // snapshot here
    let snap = node.state.to_snapshot();
    let at: Vec<(Shard, Seq)> = node.state.applied.iter().map(|(s, q)| (*s, *q)).collect();
    for i in 50..80 {
        node.insert(&mut log, v, &format!("{i} ")).unwrap();
    }
    node.run_edit(&mut log, w, ",x/7/ c/seven/").unwrap();
    // restore from the snapshot and apply the tail
    let mut restored = Node::new(AttachmentId(7));
    restored.state = State::from_snapshot(&snap).unwrap();
    for (shard, seq) in &at {
        assert_eq!(restored.state.applied(*shard), *seq);
    }
    restored.catch_up(&log).unwrap();
    assert_eq!(restored.state.hash(), node.state.hash());
    // and compacting everything the snapshot covers changes nothing for a
    // node restored from it
    for (shard, seq) in &at {
        log.compact(*shard, *seq);
    }
    let mut again = Node::new(AttachmentId(8));
    again.state = State::from_snapshot(&snap).unwrap();
    again.catch_up(&log).unwrap();
    assert_eq!(again.state.hash(), node.state.hash());
}

// ---- property tests -------------------------------------------------------

#[derive(Debug, Clone)]
enum Action {
    Insert(String),
    Backspace,
    Delete,
    Select(usize, usize),
    Cut,
    Paste,
    Undo,
    Redo,
    Zerox,
    Edit(&'static str),
    NewWindow,
    DelWindow,
    Errors(String),
}

fn action() -> impl Strategy<Value = Action> {
    prop_oneof![
        8 => "[a-c \n]{1,3}".prop_map(Action::Insert),
        3 => Just(Action::Backspace),
        2 => Just(Action::Delete),
        4 => (0..20usize, 0..20usize).prop_map(|(a, b)| Action::Select(a.min(b), a.max(b))),
        2 => Just(Action::Cut),
        2 => Just(Action::Paste),
        3 => Just(Action::Undo),
        2 => Just(Action::Redo),
        1 => Just(Action::Zerox),
        2 => prop_oneof![Just(",x/a/ c/X/"), Just(",s/b+/Y/g"), Just("1,$d"), Just(",x/^/ i/> /"), Just("$a/end\\n/")]
            .prop_map(Action::Edit),
        1 => Just(Action::NewWindow),
        1 => Just(Action::DelWindow),
        1 => "[a-z]{1,4}".prop_map(Action::Errors),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 200, .. ProptestConfig::default() })]

    /// Whatever the leader does, a follower replaying the log, and a node
    /// restored from a mid-way snapshot plus the tail, end up identical.
    #[test]
    fn replicas_agree(actions in prop::collection::vec(action(), 1..60)) {
        let (mut log, mut node, col) = session();
        let mut windows = vec![node.new_window(&mut log, col, "f", "seed text\n").unwrap()];
        let mut snapshot: Option<Vec<u8>> = None;
        for (i, a) in actions.iter().enumerate() {
            if i == actions.len() / 2 {
                snapshot = Some(node.state.to_snapshot());
            }
            let w = *windows.last().unwrap();
            let v = ViewId::Body(w);
            let r = match a {
                Action::Insert(s) => node.insert(&mut log, v, s),
                Action::Backspace => node.backspace(&mut log, v),
                Action::Delete => node.delete_forward(&mut log, v),
                Action::Select(a, b) => node.select(&mut log, v, *a, *b),
                Action::Cut => node.cut(&mut log, v),
                Action::Paste => node.paste(&mut log, v),
                Action::Undo => node.undo(&mut log, v).map(|_| ()),
                Action::Redo => node.redo(&mut log, v).map(|_| ()),
                Action::Zerox => node.zerox(&mut log, w).map(|w2| windows.push(w2)),
                Action::Edit(p) => match node.run_edit(&mut log, w, p) {
                    Ok(_) => Ok(()),
                    Err(CoreError::Edit(_)) => Ok(()), // Edit errors are fine (e.g. nothing to delete)
                    Err(e) => Err(e),
                },
                Action::NewWindow => node.new_window(&mut log, col, "g", "").map(|w2| windows.push(w2)),
                Action::DelWindow => {
                    if windows.len() > 1 {
                        let w = windows.pop().unwrap();
                        node.delete_window(&mut log, w)
                    } else {
                        Ok(())
                    }
                }
                Action::Errors(s) => node.errors(&mut log, None, s).map(|_| ()),
            };
            prop_assert!(r.is_ok(), "{a:?} failed: {r:?}");
            // selections stay inside their buffers
            for b in node.state.buffers.values() {
                for (id, view) in &b.views {
                    prop_assert!(view.q0 <= view.q1 && view.q1 <= b.text.len(), "view {id} out of range");
                }
            }
        }
        let f = follower(&log);
        prop_assert_eq!(f.state.hash(), node.state.hash());
        prop_assert_eq!(&f.state, &node.state);
        if let Some(snap) = snapshot {
            let mut r = Node::new(AttachmentId(9));
            r.state = State::from_snapshot(&snap).unwrap();
            r.catch_up(&log).unwrap();
            prop_assert_eq!(r.state.hash(), node.state.hash());
        }
    }

    /// n undos after n edits restore the text; n redos restore the edits.
    #[test]
    fn undo_redo_round_trip(edits in prop::collection::vec("[a-c]{1,3}", 1..20)) {
        let (mut log, mut node, col) = session();
        let w = node.new_window(&mut log, col, "f", "base").unwrap();
        let v = ViewId::Body(w);
        let mut texts = vec![text(&node, w)];
        for (i, e) in edits.iter().enumerate() {
            let len = text(&node, w).chars().count();
            let p = (i * 7) % (len + 1);
            node.select(&mut log, v, p, p).unwrap();
            node.replace_selection(&mut log, v, e).unwrap();
            texts.push(text(&node, w));
        }
        for i in (0..edits.len()).rev() {
            prop_assert!(node.undo(&mut log, v).unwrap());
            prop_assert_eq!(text(&node, w), texts[i].clone());
        }
        prop_assert!(!node.undo(&mut log, v).unwrap());
        for i in 0..edits.len() {
            prop_assert!(node.redo(&mut log, v).unwrap());
            prop_assert_eq!(text(&node, w), texts[i + 1].clone());
        }
        prop_assert_eq!(f_hash(&log), node.state.hash());
    }

    /// Lowering an Edit program through the core gives the same text as
    /// applying apex-edit's changes directly.
    #[test]
    fn edit_lowering_matches_apex_edit(base in "[a-c \n]{0,20}", prog in prop_oneof![
        Just(",x/a/ c/X/"), Just(",s/b+/Y/g"), Just(",x/^/ i/> /"), Just("$a/end\\n/"), Just(",y/a/ c/-/")
    ]) {
        let (mut log, mut node, col) = session();
        let w = node.new_window(&mut log, col, "f", &base).unwrap();
        let run = node.run_edit(&mut log, w, prog);
        let mut direct: Vec<char> = base.chars().collect();
        let expect = apex_edit::Edit::new().run(&direct, (0, 0), None, prog);
        match (run, expect) {
            (Ok(_), Ok(o)) => {
                apex_edit::apply(&mut direct, &o.changes);
                prop_assert_eq!(text(&node, w), direct.iter().collect::<String>());
                prop_assert_eq!(sel(&node, ViewId::Body(w)), o.dot);
            }
            (Err(_), Err(_)) => {}
            (a, b) => prop_assert!(false, "core {a:?} vs edit {b:?}"),
        }
    }
}

#[test]
fn what_the_app_says_of_itself_is_a_scratch_window_written_over_each_time() {
    let (mut log, mut node, col) = session();
    let c2 = node.new_column(&mut log, None).unwrap();
    // made in the last column, a scratch window of that name
    let w = node.written(&mut log, "+Keys", "one\ntwo\n").unwrap();
    assert_eq!((node.window_path(w).as_str(), node.window_scratch(w)), ("+Keys", true));
    assert_eq!(node.state.layout.column_of(w), Some(c2));
    assert_eq!(text(&node, w), "one\ntwo\n");
    // said again: the same window, what it held replaced, from its top
    let again = node.written(&mut log, "+Keys", "three\n").unwrap();
    assert_eq!(again, w);
    assert_eq!(text(&node, w), "three\n");
    assert_eq!(sel(&node, ViewId::Body(w)), (0, 0));
    // it holds nothing a file has not had: Del asks nothing
    assert!(!node.window_unsaved(w));
    // another name, another window
    assert_ne!(node.written(&mut log, "+About", "apex\n").unwrap(), w);
    let _ = col;
}

#[test]
fn errors_go_to_the_directory_window_in_the_last_column() {
    let (mut log, mut node, col) = session();
    let w = node.new_window(&mut log, col, "/tmp/proj/main.rs", "fn main() {}\n").unwrap();
    let c2 = node.new_column(&mut log, None).unwrap();
    // an error from main.rs's window lands in /tmp/proj's errors window,
    // in the last column: its path the directory, its kind errors
    let dir = node.error_dir(Some(w));
    assert_eq!(dir.as_deref(), Some("/tmp/proj"));
    let e = node.errors(&mut log, dir.as_deref(), "boom\n").unwrap();
    assert_eq!(node.window_path(e), "/tmp/proj/");
    assert_eq!(node.window_kind(e), WinKind::Errors);
    assert!(node.window_scratch(e));
    assert_eq!(node.errors_window(Some("/tmp/proj")), Some(e));
    assert_eq!(node.state.layout.column_of(e), Some(c2));
    // no Undo/Put words (acme: filemenu off), and Del never asks; its
    // tag holds the user's words alone
    assert_eq!(node.window_verbs(e), vec!["Del", "Snarf"]);
    let tag = node.state.buffer(node.state.window(e).unwrap().tag).unwrap().text.to_string();
    assert_eq!(tag, apex_core::node::WIN_TAG);
    // its own errors go to it
    assert_eq!(node.error_dir(Some(e)).as_deref(), Some("/tmp/proj"));
    assert!(matches!(node.exec(&mut log, ExecCtx::Window(e), "Del").unwrap(), Executed::Done(_)));
    assert!(node.state.window(e).is_err());
    // no directory: the session's own
    let e = node.errors(&mut log, None, "x\n").unwrap();
    assert_eq!(node.window_path(e), "");
    assert_eq!(node.window_kind(e), WinKind::Errors);
}
/// A window a program writes is not a file: nothing to Put it to. It
/// says so two ways -- by being live, which is a third state beside
/// clean and dirty, and by being made scratch (errors, a tool's window,
/// a transcript), which says it whether or not anything is behind it
/// just now.
#[test]
fn a_live_window_is_not_put() {
    let (mut log, mut node, col) = session();
    let w = node.new_window(&mut log, col, "/tmp/proj/notes.txt", "").unwrap();
    node.insert(&mut log, ViewId::Body(w), "the agent says\n").unwrap();
    let put = |n: &Node, w: WindowId| n.window_verbs(w).contains(&"Put");
    // dirty and nobody behind it: Put, as any written-in window has
    assert!(put(&node, w), "{:?}", node.window_verbs(w));
    assert!(node.window_unsaved(w), "a handle shows it dirty");
    // a tool says it is live: the handle says so, and the verbs stop
    // offering to write it to a file of that name
    let by = node.state.meta.attachments.keys().next().copied();
    node.append(&mut log, Shard::Window(w), Op::Window(WindowOp::Live { by })).unwrap();
    assert!(node.window_live(w));
    assert!(!put(&node, w));
    // nor is it dirty to the handle: a transcript is never unsaved
    assert!(!node.window_unsaved(w));
    // and comes back when the program behind it is gone
    node.append(&mut log, Shard::Window(w), Op::Window(WindowOp::Live { by: None })).unwrap();
    assert!(put(&node, w));
    // a window a tool owns is never Put either: acme drops the file menu
    // for as long as a program holds the window's `event` file, and
    // `Own` is that claim
    let f = node.new_window(&mut log, col, "/tmp/proj/report", "").unwrap();
    node.insert(&mut log, ViewId::Body(f), "written by a tool\n").unwrap();
    assert!(put(&node, f));
    node.append(&mut log, Shard::Window(f), Op::Window(WindowOp::Own { by, name: Some("ui".into()) })).unwrap();
    assert_eq!(node.window_owner(f), Some("ui"));
    assert_eq!(node.window_waiting(f), None);
    assert!(!put(&node, f) && !node.window_verbs(f).contains(&"Undo"), "{:?}", node.window_verbs(f));
    assert!(node.winclean(&mut log, f, true).unwrap());
    assert!(!node.window_unsaved(f));
    // a tool's still with the tool not here -- made again from a dump,
    // say: it waits for one of that name, says so, and is no file
    node.append(&mut log, Shard::Window(f), Op::Window(WindowOp::Own { by: None, name: Some("ui".into()) })).unwrap();
    assert_eq!((node.window_owner(f), node.window_waiting(f)), (Some("ui"), Some("ui")));
    assert_eq!(node.window_status(f).and_then(|s| s.msg).as_deref(), Some("ui not running"));
    assert!(!put(&node, f) && !node.window_unsaved(f));
    // taken back, it is the tool's again
    node.append(&mut log, Shard::Window(f), Op::Window(WindowOp::Own { by, name: Some("ui".into()) })).unwrap();
    assert_eq!((node.window_waiting(f), node.window_status(f)), (None, None));
    // and given up, nobody's
    node.append(&mut log, Shard::Window(f), Op::Window(WindowOp::Own { by: None, name: None })).unwrap();
    assert_eq!((node.window_owner(f), node.window_waiting(f)), (None, None));
    assert!(put(&node, f));
    // a scratch window is never Put, live or not, whatever it is called
    // -- its name says nothing of it
    for (name, label) in [("/tmp/proj/", Some("claude")), ("/tmp/proj/notes", None), ("/tmp/-", None)] {
        let s = node.new_window_as(&mut log, col, name, "", &Spec::scratch(label.map(str::to_string))).unwrap();
        node.insert(&mut log, ViewId::Body(s), "written by a program\n").unwrap();
        assert_eq!(node.window_label(s).as_deref(), label);
        assert!(!put(&node, s) && !node.window_verbs(s).contains(&"Undo"), "{name}: {:?}", node.window_verbs(s));
        // and Del does not ask about what is in it
        assert!(node.winclean(&mut log, s, true).unwrap(), "{name}");
        assert!(!node.window_unsaved(s), "{name}");
    }
    // and a name that once meant scratch is a file's like any other
    let x = node.new_window(&mut log, col, "/tmp/proj/-notes", "").unwrap();
    node.insert(&mut log, ViewId::Body(x), "mine\n").unwrap();
    assert!(put(&node, x));
}
/// A file that went from under its text: the tag offers to put it
/// back, changed or not, and not to get what is not there.
#[test]
fn a_file_gone_from_under_its_text_offers_put_and_not_get() {
    let (mut log, mut node, col) = session();
    let w = node.new_window(&mut log, col, "/tmp/proj/gone.txt", "kept\n").unwrap();
    let b = node.view_buffer(ViewId::Body(w)).unwrap();
    let version = node.state.buffer(b).unwrap().version;
    node.append(&mut log, Shard::Buffer(b), Op::Buffer(BufferOp::Clean { version, disk_hash: Some("read".into()) })).unwrap();
    assert_eq!(node.window_verbs(w), vec!["Del", "Snarf"]);
    // changed on disk under a text not changed here is the buffer's to
    // take; gone, the text is the only one there is
    node.append(&mut log, Shard::Buffer(b), Op::Buffer(BufferOp::Disk { hash: None })).unwrap();
    assert_eq!(node.window_verbs(w), vec!["Del", "Snarf", "Put"]);
    // typed into as well: Put still, and nothing to get
    node.insert(&mut log, ViewId::Body(w), "more\n").unwrap();
    let verbs = node.window_verbs(w);
    assert!(verbs.contains(&"Put") && !verbs.contains(&"Get"), "{verbs:?}");
    // a file that was never there is new, not gone: Put once it has text
    let n = node.new_window(&mut log, col, "/tmp/proj/new.txt", "").unwrap();
    assert_eq!(node.window_verbs(n), vec!["Del", "Snarf"]);
}

#[test]
fn send_appends_to_a_text_window_and_zerox_refuses_directories() {
    let (mut log, mut node, col) = session();
    let w = node.new_window(&mut log, col, "notes", "a\n").unwrap();
    node.append(&mut log, Shard::Layout, Op::Layout(LayoutOp::Snarf { text: "from snarf".into() })).unwrap();
    node.exec(&mut log, ExecCtx::Window(w), "Send").unwrap();
    let b = node.view_buffer(ViewId::Body(w)).unwrap();
    assert_eq!(node.state.buffer(b).unwrap().text.to_string(), "a\nfrom snarf\n");
    let d = node.new_window_as(&mut log, col, "/tmp/", "x\n", &Spec { kind: WinKind::Dir, ..Default::default() }).unwrap();
    // Get only when the folder changed under edits not yet put
    assert_eq!(node.window_verbs(d), vec!["Del", "Snarf"]);
    let db = node.view_buffer(ViewId::Body(d)).unwrap();
    node.append(&mut log, Shard::Buffer(db), Op::Buffer(BufferOp::Disk { hash: Some("h".into()) })).unwrap();
    assert_eq!(node.window_verbs(d), vec!["Del", "Snarf", "Get"]);
    node.exec(&mut log, ExecCtx::Window(d), "Zerox").unwrap();
    assert_eq!(node.state.windows.values().filter(|x| x.body_buffer() == node.state.window(d).unwrap().body_buffer()).count(), 1);
    let errs = node.state.buffers.values().find(|b| b.kind == WinKind::Errors).map(|b| b.text.to_string()).unwrap_or_default();
    assert!(errs.contains("is a directory; Zerox illegal"), "{errs}");
}
#[test]
fn look_runs_backwards_for_shift_b3() {
    let mut log = Log::new();
    let (a, _) = log.attach(AttachmentKind::Ui, "t");
    let mut node = Node::new(a);
    node.catch_up(&log).unwrap();
    let col = node.init_session(&mut log).unwrap();
    let body = node.create_buffer(&mut log, "/x", "ab ab ab", None).unwrap();
    let w = node.open_window(&mut log, col, body).unwrap();
    let v = ViewId::Body(w);
    // from the end, backwards: the last, then the middle, then the first, then around
    node.select(&mut log, v, 8, 8).unwrap();
    assert!(node.look_dir(&mut log, v, "ab", true).unwrap());
    assert_eq!(node.selection(v).unwrap(), (6, 8));
    assert!(node.look_dir(&mut log, v, "ab", true).unwrap());
    assert_eq!(node.selection(v).unwrap(), (3, 5));
    assert!(node.look_dir(&mut log, v, "ab", true).unwrap());
    assert_eq!(node.selection(v).unwrap(), (0, 2));
    assert!(node.look_dir(&mut log, v, "ab", true).unwrap());
    assert_eq!(node.selection(v).unwrap(), (6, 8));
    // forwards, from the start
    node.select(&mut log, v, 0, 0).unwrap();
    assert!(node.look(&mut log, v, "ab").unwrap());
    assert_eq!(node.selection(v).unwrap(), (0, 2));
    assert!(node.look(&mut log, v, "ab").unwrap());
    assert_eq!(node.selection(v).unwrap(), (3, 5));
}

/// A Look from near the end that wraps around finds what is earlier,
/// and one that finds nothing is no match, not a slice past the text.
#[test]
fn look_wraps_from_the_end() {
    let mut log = Log::new();
    let (a, _) = log.attach(AttachmentKind::Ui, "t");
    let mut node = Node::new(a);
    node.catch_up(&log).unwrap();
    let col = node.init_session(&mut log).unwrap();
    let body = node.create_buffer(&mut log, "/x", "ab cdefgh", None).unwrap();
    let w = node.open_window(&mut log, col, body).unwrap();
    let v = ViewId::Body(w);
    for at in 6..=9 {
        node.select(&mut log, v, at, at).unwrap();
        assert!(!node.look(&mut log, v, "goose").unwrap());
        assert_eq!(node.selection(v).unwrap(), (at, at));
    }
    node.select(&mut log, v, 9, 9).unwrap();
    assert!(node.look(&mut log, v, "ab").unwrap());
    assert_eq!(node.selection(v).unwrap(), (0, 2));
}

/// A name is a path, not words in a tag: one with a bar or a space in
/// it (an xterm title is one: codex writes `renaming... | proj`) is
/// kept whole, and the tag is the user's words alone.
#[test]
fn a_name_with_a_bar_or_a_space_is_a_path_whole() {
    let (mut log, mut node, col) = session();
    let w = node.new_window(&mut log, col, "/tmp/proj/a|b c.txt", "").unwrap();
    assert_eq!(node.window_path(w), "/tmp/proj/a|b c.txt");
    let tag = node.state.buffer(node.state.window(w).unwrap().tag).unwrap().text.to_string();
    assert_eq!(tag, apex_core::node::WIN_TAG);
    node.set_window_label(&mut log, w, Some("renaming... | proj")).unwrap();
    assert_eq!(node.window_label(w).as_deref(), Some("renaming... | proj"));
    node.set_window_path(&mut log, w, "/tmp/proj/other.txt").unwrap();
    assert_eq!(node.window_path(w), "/tmp/proj/other.txt");
    // and a zerox'd window keeps its label
    let z = node.zerox(&mut log, w).unwrap();
    assert_eq!(node.window_label(z).as_deref(), Some("renaming... | proj"));
    assert_eq!(node.window_path(z), "/tmp/proj/other.txt");
}
#[test]
fn notifications_are_a_windows_and_go_with_it() {
    let (mut log, mut node, col) = session();
    let (agent, _) = log.attach(AttachmentKind::Tool, "agent");
    let (build, _) = log.attach(AttachmentKind::Tool, "build");
    let w = node.new_window(&mut log, col, "/tmp/agent-notes", "").unwrap();
    let v = node.new_window(&mut log, col, "/tmp/build-notes", "").unwrap();
    let x = node.new_window(&mut log, col, "/tmp/other-notes", "").unwrap();
    node.catch_up(&log).unwrap();
    let flags = |n: &Node| n.notifications().map(|x| (x.window, x.by)).collect::<Vec<_>>();

    // raised in order, oldest first
    log.notify(agent, w);
    log.notify(build, v);
    log.notify(build, x);
    node.catch_up(&log).unwrap();
    assert_eq!(flags(&node), vec![(w, agent), (v, build), (x, build)]);
    assert!(node.window_notified(w) && node.window_notified(v));
    // one a window: raised again, it keeps its place, and is the same one
    let at = |n: &Node, w| n.notifications().find(|x| x.window == w).map(|x| x.at);
    let first = at(&node, w);
    log.notify(build, w);
    node.catch_up(&log).unwrap();
    assert_eq!(flags(&node), vec![(w, build), (v, build), (x, build)]);
    assert_eq!(at(&node, w), first);
    // lowered, retracted or dismissed: the rest keep their order
    log.unnotify(v);
    node.catch_up(&log).unwrap();
    assert_eq!(flags(&node), vec![(w, build), (x, build)]);
    assert!(!node.window_notified(v));
    // lowered and raised, it is another
    let before = at(&node, x);
    assert!(before.is_some());
    log.unnotify(x);
    log.notify(build, x);
    node.catch_up(&log).unwrap();
    assert!(at(&node, x).is_some_and(|a| Some(a) != before));
    // lowering a window that is not notified is nothing
    log.unnotify(v);
    node.catch_up(&log).unwrap();
    assert_eq!(flags(&node), vec![(w, build), (x, build)]);
    // a window that goes takes its notification with it
    node.delete_window(&mut log, x).unwrap();
    node.catch_up(&log).unwrap();
    assert_eq!(flags(&node), vec![(w, build)]);
    // a tool that goes takes those it raised with it
    log.notify(agent, v);
    log.detach(build);
    node.catch_up(&log).unwrap();
    assert_eq!(flags(&node), vec![(v, agent)]);
    // and a follower replaying the log agrees
    assert_eq!(follower(&log).state.meta.notifications, node.state.meta.notifications);
}


/// Column `c`'s place in the row, and whether it is a strip.
fn col_at(node: &Node, c: ColumnId) -> (usize, bool) {
    let l = &node.state.layout;
    let i = l.column_index(c).unwrap();
    (i, tiling::is_strip(l.cols[i].r))
}

#[test]
fn a_column_folded_or_given_the_row_is_replicated_and_new_windows_land_where_they_show() {
    let (mut log, mut node, _) = session();
    let cols: Vec<ColumnId> = node.state.layout.cols.iter().map(|c| c.id).collect();
    let n = cols.len();
    assert!(n >= 2, "a session starts with columns");
    let (first, second) = (cols[0], cols[1]);
    let r = node.state.layout.cols[1].r;
    let at = (r.x0 + 3, r.y0 + 3);
    // B2 on the second column's box: it maximized, the first folded
    // where it stands; a follower agrees
    node.drag_column(&mut log, second, 2, at, at).unwrap();
    assert_eq!(col_at(&node, first), (0, true));
    assert_eq!(col_at(&node, second), (1, false));
    assert_eq!(follower(&log).state.hash(), node.state.hash());
    // the width it remembers is the session's, not the leader's
    let c = node.state.layout.column(first).unwrap();
    assert!(c.restore > 0);
    assert_eq!(follower(&log).state.layout.column(first).unwrap().restore, c.restore);
    // a window meant for the strip lands where it can be seen
    let w = node.new_window(&mut log, first, "/tmp/meant-for-the-strip", "").unwrap();
    let lands = node.state.layout.column_of(w).unwrap();
    assert!(!col_at(&node, lands).1);
    // B1 on the strip's box brings it back where it stands
    let s = node.state.layout.column(first).unwrap().r;
    let on = (s.x0 + 3, s.y0 + 3);
    node.drag_column(&mut log, first, 1, on, on).unwrap();
    assert_eq!(col_at(&node, first), (0, false));
    assert_eq!(follower(&log).state.hash(), node.state.hash());
    // B3 on a column's box: the whole row, the others hidden, and B3
    // again gives them back; a follower agrees, and no column is put away
    let r = node.state.layout.cols[0].r;
    let at = (r.x0 + 3, r.y0 + 3);
    node.drag_column(&mut log, first, 3, at, at).unwrap();
    assert_eq!(node.state.layout.full, Some(first));
    assert_eq!(follower(&log).state.hash(), node.state.hash());
    node.drag_column(&mut log, first, 3, at, at).unwrap();
    assert_eq!(node.state.layout.full, None);
    assert!(node.state.layout.cols.iter().all(|c| !c.stashed));
    assert_eq!(follower(&log).state.hash(), node.state.hash());
}

#[test]
fn going_to_a_window_in_a_hidden_or_folded_column_brings_the_column_back() {
    let (mut log, mut node, _) = session();
    let cols: Vec<ColumnId> = node.state.layout.cols.iter().map(|c| c.id).collect();
    let w = node.new_window(&mut log, cols[0], "/tmp/in-a-collapsed-column", "").unwrap();
    // folded by B2 on its neighbour
    let r = node.state.layout.cols[1].r;
    let at = (r.x0 + 3, r.y0 + 3);
    node.drag_column(&mut log, cols[1], 2, at, at).unwrap();
    assert_eq!(col_at(&node, cols[0]), (0, true));
    // what a warp onto the window does first (a notification's, a Goto's):
    // back where it stands
    node.uncover(&mut log, w).unwrap();
    assert_eq!(col_at(&node, cols[0]), (0, false));
    assert_eq!(follower(&log).state.hash(), node.state.hash());
    // hidden behind a column given the row: the row back
    let r = node.state.layout.cols[1].r;
    let at = (r.x0 + 3, r.y0 + 3);
    node.drag_column(&mut log, cols[1], 3, at, at).unwrap();
    assert_eq!(node.state.layout.full, Some(cols[1]));
    node.uncover(&mut log, w).unwrap();
    assert_eq!(node.state.layout.full, None);
    assert_eq!(col_at(&node, cols[0]), (0, false));
    assert_eq!(follower(&log).state.hash(), node.state.hash());
}

#[test]
fn a_new_window_meant_for_a_folded_column_lands_in_an_open_one() {
    for which in [0usize, 1] {
        let (mut log, mut node, _) = session();
        let cols: Vec<ColumnId> = node.state.layout.cols.iter().map(|c| c.id).collect();
        let n = cols.len();
        assert!(n >= 2);
        // every other column maximized over it
        let other = if which == 0 { n - 1 } else { 0 };
        let r = node.state.layout.cols[other].r;
        let at = (r.x0 + 3, r.y0 + 3);
        node.drag_column(&mut log, cols[other], 2, at, at).unwrap();
        assert!(col_at(&node, cols[which]).1);
        let w = node.new_window(&mut log, cols[which], "/tmp/meant-for-a-strip", "").unwrap();
        assert_eq!(node.state.layout.column_of(w), Some(cols[other]));
        assert!(col_at(&node, cols[which]).1, "the strip stays a strip");
        assert_eq!(follower(&log).state.hash(), node.state.hash());
    }
}

/// A window's box let go at its column's right edge: a new column there,
/// with a tag of its own, the window in it -- where the drag's preview
/// said it would be.
#[test]
fn a_window_dragged_to_its_columns_edge_makes_a_column_for_it() {
    let (mut log, mut node, col) = session();
    let ci = node.state.layout.column_index(col).unwrap();
    let a = node.new_window(&mut log, col, "/tmp/a", "a\n").unwrap();
    let b = node.new_window(&mut log, col, "/tmp/b", "b\n").unwrap();
    let r = node.state.layout.cols[ci].r;
    let s = *node.state.layout.slot(b).unwrap();
    let (op, p) = ((s.r.x0 + 4, s.r.y0 + 4), (r.x1 - 3, s.r.y0 + 4));
    let n = node.state.layout.cols.len();
    let preview = node.drag_window_preview(b, 1, op, p).expect("a preview");
    node.drag_window(&mut log, b, 1, op, p).unwrap();
    assert_eq!(node.state.layout.cols.len(), n + 1);
    let (bc, _) = node.state.layout.place_of(b).unwrap();
    let (ac, _) = node.state.layout.place_of(a).unwrap();
    assert_ne!(ac, bc);
    assert_eq!(node.state.layout.cols[bc].wins.len(), 1);
    assert_eq!(node.state.layout.slot(b).unwrap().r, preview, "the preview is where it went");
    // its tag is a column's
    let tag = node.state.layout.cols[bc].tag;
    assert!(node.state.buffer(tag).unwrap().views.contains_key(&ViewId::ColTag(node.state.layout.cols[bc].id)));
}

/// A column's last window dragged out: the column stays, empty, with its
/// tag, as acme's does (#4).
#[test]
fn a_column_a_drag_leaves_empty_stays_with_its_tag() {
    let (mut log, mut node, col) = session();
    let other = node.new_column(&mut log, None).unwrap();
    let a = node.new_window(&mut log, col, "/tmp/a", "a\n").unwrap();
    let b = node.new_window(&mut log, other, "/tmp/b", "b\n").unwrap();
    let tag = node.state.layout.column(other).unwrap().tag;
    let s = *node.state.layout.slot(b).unwrap();
    let to = node.state.layout.slot(a).unwrap().r;
    node.drag_window(&mut log, b, 1, (s.r.x0 + 4, s.r.y0 + 4), (to.x0 + to.dx() / 2, to.y0 + to.dy() / 2)).unwrap();
    assert!(node.state.layout.column(other).is_some_and(|c| c.wins.is_empty()), "the emptied column stays");
    assert!(node.state.buffer(tag).is_ok(), "and its tag");
    assert_eq!(node.state.layout.column_of(b), Some(col));
}
#[test]
fn a_notified_window_is_not_left_hidden() {
    use apex_core::tiling::{is_maximized_col, is_maximized_win, is_strip};
    let (mut log, mut node, col) = session();
    let a = node.new_window(&mut log, col, "/tmp/a", "a\n").unwrap();
    let b = node.new_window(&mut log, col, "/tmp/b", "b\n").unwrap();
    let before: Vec<_> = node.state.layout.column(col).unwrap().wins.iter().map(|s| s.r).collect();
    // b given the column (B3): a hidden behind it, until a is notified --
    // then b maximized as B2 does, a down to its tag
    node.grow_window(&mut log, b, 3).unwrap();
    let ci = node.state.layout.place_of(a).unwrap().0;
    assert!(node.state.layout.cols[ci].hides(a));
    node.notice(&mut log, a).unwrap();
    let c = &node.state.layout.cols[ci];
    assert!(c.full.is_none() && !c.hides(a));
    let bi = c.wins.iter().position(|s| s.window == b).unwrap();
    assert!(is_maximized_win(c, bi), "b maximized, the rest their tags");
    // and B1 on b's box gives back what each had before the B3
    node.grow_window(&mut log, b, 1).unwrap();
    let after: Vec<_> = node.state.layout.column(col).unwrap().wins.iter().map(|s| s.r).collect();
    assert_eq!(after, before);
    // a column given the row (B3): when a window in another is notified,
    // that column maximized as B2 does, the others strips
    let c2 = node.new_column(&mut log, None).unwrap();
    let c = node.new_window(&mut log, c2, "/tmp/c", "c\n").unwrap();
    let r = node.state.layout.column(c2).unwrap().r;
    node.drag_column(&mut log, c2, 3, (r.x0 + 2, r.y0 + 2), (r.x0 + 2, r.y0 + 2)).unwrap();
    assert_eq!(node.state.layout.full, Some(c2), "the column given the row");
    node.notice(&mut log, a).unwrap();
    let l = &node.state.layout;
    assert_eq!(l.full, None);
    assert!(is_maximized_col(l, l.column_index(c2).unwrap()));
    assert!(is_strip(l.column(col).unwrap().r));
    // notifying one in the column given the row changes nothing
    let r = node.state.layout.column(c2).unwrap().r;
    node.drag_column(&mut log, c2, 3, (r.x0 + 2, r.y0 + 2), (r.x0 + 2, r.y0 + 2)).unwrap();
    assert_eq!(node.state.layout.full, Some(c2));
    let before = node.state.layout.clone();
    node.notice(&mut log, c).unwrap();
    assert_eq!(node.state.layout, before);
    // a window hidden in a column hidden so: both, its column a strip
    // whose windows all stand where they are (none hidden behind another)
    node.grow_window(&mut log, b, 3).unwrap();
    assert!(node.state.layout.column(col).unwrap().hides(a));
    node.notice(&mut log, a).unwrap();
    let l = &node.state.layout;
    let first = l.column(col).unwrap();
    assert!(l.full.is_none() && first.full.is_none() && !first.hides(a));
    assert!(is_strip(first.r));
}
#[test]
fn a_diagnostic_window_is_made_stashed_and_says_how_far_along() {
    let (mut log, mut node, col) = session();
    let f = node.new_window(&mut log, col, "/tmp/f", "x\n").unwrap();
    let before = node.state.layout.column(col).unwrap().wins.clone();
    let d = node.new_window_as(&mut log, col, "/tmp/", "", &Spec { scratch: true, label: Some("lsp".into()), diagnostic: true, ..Default::default() }).unwrap();
    // in the stash, never laid out: the column as it was
    assert!(node.window_diagnostic(d) && !node.window_diagnostic(f));
    assert!(node.state.layout.is_stashed(d));
    assert_eq!(node.state.layout.column(col).unwrap().wins, before);
    // an errors window is one too
    let e = node.errors(&mut log, Some("/tmp"), "oops\n").unwrap();
    assert!(node.window_diagnostic(e) && node.state.layout.is_stashed(e));
    // working, and how far along; done, none
    use apex_core::status::State;
    let status = |state: State, progress: Option<u8>, msg: Option<&str>, since: u64| apex_core::WindowStatus { state, kind: None, progress, msg: msg.map(str::to_string), by: SERVER, since };
    node.set_window_status(&mut log, d, Some(status(State::Working, Some(40), Some("Indexing"), 10))).unwrap();
    assert!(node.window_working(d));
    assert_eq!(node.window_progress(d), Some(40));
    // further along: the same status, said when it first was
    node.set_window_status(&mut log, d, Some(status(State::Working, Some(60), Some("Indexing"), 20))).unwrap();
    assert_eq!(node.window_status(d).map(|s| (s.progress, s.since)), Some((Some(60), 10)));
    node.set_window_status(&mut log, d, Some(status(State::Done, Some(60), None, 30))).unwrap();
    assert_eq!(node.window_status(d).map(|s| (s.text(), s.since)), Some((Some("Done".into()), 30)), "another state: news");
    assert_eq!(node.window_progress(d), None);
    assert!(!node.window_working(d));
    // a tool's goes with the tool
    let gone = apex_core::AttachmentId(4242);
    node.set_window_status(&mut log, d, Some(apex_core::WindowStatus { by: gone, ..status(State::Working, None, None, 40) })).unwrap();
    assert_eq!(node.window_status(d), None, "said by no one here");
    // and a replica sees the same
    let r = follower(&log);
    assert!(r.window_diagnostic(d) && r.state.layout.is_stashed(d));
}
#[test]
fn a_face_shows_in_its_windows_place_and_gives_it_back() {
    let (mut log, mut node, col) = session();
    let by = apex_core::AttachmentId(7);
    let t = node.new_window(&mut log, col, "/tmp/term", "$ git commit\n").unwrap();
    let other = node.new_window(&mut log, col, "/tmp/other", "x\n").unwrap();
    let place = node.state.layout.slot(t).unwrap().r;
    let msg = node.create_buffer_as(&mut log, "/tmp/COMMIT_EDITMSG", "", None, WinKind::File, false).unwrap();
    let windows = node.state.windows.len();
    // the file a face on the terminal's window: the window where it was,
    // the same window, showing the file
    let e = node.face_text(&mut log, t, "editor", msg, by).unwrap();
    assert_eq!(e.window, t);
    assert_eq!(node.state.layout.slot(t).unwrap().r, place);
    assert_eq!(node.state.windows.len(), windows, "a face is no window");
    assert_eq!((node.shown(t), node.under(e)), (e, Some(t.into())));
    assert_eq!(node.face(e).map(|f| (f.name.as_str(), f.by)), Some(("editor", by)));
    // what a window is asked is what it shows; its own body is still its own
    assert_eq!((node.window_path(t), node.path_of(t)), ("/tmp/COMMIT_EDITMSG".to_string(), "/tmp/term".to_string()));
    assert_eq!(node.view_buffer(node.body_view(t)).unwrap(), msg);
    // no swapping: put on and taken away, nothing else
    assert!(!node.window_verbs(t).contains(&"Swap") && !node.window_verbs(other).contains(&"Swap"));
    // going to the window shows it as it is, the face on top
    node.reveal(&mut log, t).unwrap();
    assert_eq!(node.shown(t), e);
    // and landing on it (⌘P, a Goto) warps onto what it shows
    node.warp = None;
    node.land(&mut log, &Loc { session: None, name: t.0.to_string(), pos: Pos::Keep }).unwrap();
    assert_eq!(node.warp, Some(Warp::Sel(e.view())));
    assert_eq!(node.seltext, Some(e.view()));
    // and a replica sees the same
    assert_eq!(follower(&log).shown(t), e);
    // the face taken away: the terminal shows, where it always was
    node.take_face(&mut log, e).unwrap();
    assert_eq!(node.state.layout.slot(t).unwrap().r.y0, place.y0);
    assert_eq!(node.shown(t), t.into());
    assert!(node.state.window(t).unwrap().faces.is_empty() && node.state.buffer(msg).is_err(), "its text went with its last view");
    assert_eq!(node.seltext, None);
    assert_eq!(f_hash(&log), node.state.hash());
}

#[test]
fn faces_stack_and_go_with_their_window_and_their_maker() {
    let (mut log, mut node, col) = session();
    let (a, b) = (apex_core::AttachmentId(7), apex_core::AttachmentId(8));
    let t = node.new_window(&mut log, col, "/tmp/term", "$ claude\n").unwrap();
    let place = node.state.layout.slot(t).unwrap().r;
    let conv = node.create_buffer_as(&mut log, "/tmp/conv", "", None, WinKind::File, true).unwrap();
    let msg = node.create_buffer_as(&mut log, "/tmp/COMMIT_EDITMSG", "", None, WinKind::File, false).unwrap();
    // a face on a window that has one goes over it, and shows
    let l1 = node.face_text(&mut log, t, "conversation", conv, a).unwrap();
    let l2 = node.face_text(&mut log, t, "editor", msg, b).unwrap();
    let stack = |n: &Node, w| n.state.window(w).unwrap().faces.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
    assert_eq!(stack(&node, t), ["conversation", "editor"]);
    assert_eq!((node.shown(t), node.under(l2), node.under(l1)), (l2, Some(l1), Some(t.into())));
    assert_eq!(node.state.layout.slot(t).unwrap().r.y0, place.y0);
    // the top taken away: the one under it shows
    node.take_face(&mut log, l2).unwrap();
    assert_eq!((stack(&node, t), node.shown(t)), (vec!["conversation".to_string()], l1));
    // a face's number is not given again
    let msg = node.create_buffer_as(&mut log, "/tmp/COMMIT_EDITMSG", "", None, WinKind::File, false).unwrap();
    let l3 = node.face_text(&mut log, t, "editor", msg, b).unwrap();
    assert!(l3 != l2 && node.face(l2).is_none());
    // one taken from under another takes that with it: it was put on it
    node.take_face(&mut log, l1).unwrap();
    assert!(stack(&node, t).is_empty() && node.state.buffer(conv).is_err() && node.state.buffer(msg).is_err());
    // the window gone: its faces with it, and their texts
    let conv = node.create_buffer_as(&mut log, "/tmp/conv", "", None, WinKind::File, true).unwrap();
    node.face_text(&mut log, t, "conversation", conv, a).unwrap();
    node.delete_window(&mut log, t).unwrap();
    assert!(node.state.window(t).is_err() && node.state.buffer(conv).is_err());
    // its maker gone: its face, and the faces over that, with it
    let t = node.new_window(&mut log, col, "/tmp/term", "$ claude\n").unwrap();
    let conv = node.create_buffer_as(&mut log, "/tmp/conv", "", None, WinKind::File, true).unwrap();
    node.face_text(&mut log, t, "conversation", conv, a).unwrap();
    let other = node.create_buffer_as(&mut log, "/tmp/other", "", None, WinKind::File, true).unwrap();
    node.face_text(&mut log, t, "outline", other, b).unwrap();
    node.drop_faces_of(&mut log, a).unwrap();
    assert!(stack(&node, t).is_empty());
    assert!(node.state.layout.place_of(t).is_some());
    // but not text that is nowhere else and not put: that stays, the
    // session's
    let msg = node.create_buffer_as(&mut log, "/tmp/COMMIT_EDITMSG", "", None, WinKind::File, false).unwrap();
    let e = node.face_text(&mut log, t, "editor", msg, b).unwrap();
    node.insert(&mut log, e.view(), "fix\n").unwrap();
    node.drop_faces_of(&mut log, b).unwrap();
    assert_eq!(node.face(e).map(|f| f.by), Some(SERVER));
    assert!(node.window_unsaved(t), "the window is modified: one of its bodies is a file's, unsaved");
    assert_eq!(f_hash(&log), node.state.hash());
}

#[test]
fn a_face_is_written_and_scrolled_while_another_shows_and_is_where_it_was_left() {
    let (mut log, mut node, col) = session();
    let by = apex_core::AttachmentId(7);
    let t = node.new_window(&mut log, col, "/tmp/notes.md", "one\ntwo\nthree\nfour\n").unwrap();
    let conv = node.create_buffer_as(&mut log, "/tmp/conv", "a\nb\nc\nd\n", None, WinKind::File, true).unwrap();
    let c = node.face_text(&mut log, t, "conversation", conv, by).unwrap();
    node.set_origin(&mut log, c.view(), 4).unwrap();
    node.select(&mut log, c.view(), 2, 3).unwrap();
    node.set_input(&mut log, c, Some("a draft")).unwrap();
    // an outline over it: the conversation is under, and still its tool's
    // to write, its strip the user's draft
    let ob = node.create_buffer_as(&mut log, "/tmp/conv+Outline", "1\n", None, WinKind::File, true).unwrap();
    let o = node.face_text(&mut log, t, "outline", ob, by).unwrap();
    assert_eq!(node.shown(t), o);
    node.replace_text(&mut log, conv, 8, 0, "e\n").unwrap();
    node.set_doc(&mut log, c, true).unwrap();
    node.set_window_label(&mut log, c, Some("claude: fix it")).unwrap();
    assert_eq!(node.state.buffer(conv).unwrap().text.to_string(), "a\nb\nc\nd\ne\n");
    // what shows is the outline's, and none of that
    assert_eq!((node.window_label(t), node.window_doc(t), node.input_view(t)), (None, false, None));
    // the outline gone: the conversation as it was left, scroll, dot,
    // draft and all, and what was written to it meanwhile
    node.take_face(&mut log, o).unwrap();
    assert_eq!(node.shown(t), c);
    let v = node.state.buffer(conv).unwrap().view(c.view());
    assert_eq!((v.origin, v.q0, v.q1), (4, 2, 3));
    assert_eq!((node.window_label(t).as_deref(), node.window_doc(t), node.input_view(t)), (Some("claude: fix it"), true, Some(c.input())));
    assert_eq!(node.state.buffer(node.view_buffer(c.input()).unwrap()).unwrap().text.to_string(), "a draft");
    // a face on the file's own text is another view of it: the same
    // runes, its own dot and scroll, read only while it is a document
    let fb = node.state.window(t).unwrap().body_buffer().unwrap();
    node.take_face(&mut log, c).unwrap();
    let p = node.face_text(&mut log, t, "preview", fb, by).unwrap();
    node.set_doc(&mut log, p, true).unwrap();
    node.set_origin(&mut log, p.view(), 8).unwrap();
    node.set_origin(&mut log, ViewId::Body(t), 4).unwrap();
    let buf = node.state.buffer(fb).unwrap();
    assert_eq!((buf.view(p.view()).origin, buf.view(ViewId::Body(t)).origin), (8, 4));
    assert!(node.read_only(p.view()) && !node.read_only(ViewId::Body(t)));
    node.take_face(&mut log, p).unwrap();
    assert!(node.state.buffer(fb).is_ok(), "the file's text is its window's still");
    assert_eq!(f_hash(&log), node.state.hash());
}

#[test]
fn the_tag_is_the_windows_and_its_words_the_showing_faces() {
    let (mut log, mut node, col) = session();
    let by = apex_core::AttachmentId(7);
    let t = node.new_window(&mut log, col, "/tmp/term", "$ claude\n").unwrap();
    let tag = |n: &Node| n.state.buffer(n.view_buffer(ViewId::Tag(t)).unwrap()).unwrap().text.to_string();
    let own = node.view_buffer(ViewId::Tag(t)).unwrap();
    node.set_content(&mut log, own, "Look mine ").unwrap();
    let conv = node.create_buffer_as(&mut log, "/tmp/conv", "", None, WinKind::File, true).unwrap();
    let c = node.face_text(&mut log, t, "conversation", conv, by).unwrap();
    // a face's words are its own: a new tag's, until its tool writes them
    assert_eq!(tag(&node), "Look ");
    let words = node.pane(c).unwrap().tag;
    node.set_content(&mut log, words, "Look Changes Stop").unwrap();
    assert_eq!(tag(&node), "Look Changes Stop");
    assert_eq!(node.look_arg(t).map(|a| a.at), Some(0));
    // one tag, one view of it: there is no other to select in
    node.select(&mut log, ViewId::Tag(t), 5, 12).unwrap();
    assert_eq!(node.selected_text(ViewId::Tag(t)).unwrap(), "Changes");
    // the face gone, the window's own words again, as they were left
    node.take_face(&mut log, c).unwrap();
    assert_eq!(tag(&node), "Look mine ");
    assert!(node.state.buffer(words).is_err());
    assert_eq!(f_hash(&log), node.state.hash());
}

#[test]
fn del_in_a_face_takes_the_face_away_and_del_in_the_window_closes_it() {
    let (mut log, mut node, col) = session();
    let by = apex_core::AttachmentId(7);
    let t = node.new_window(&mut log, col, "/tmp/term", "$ git commit\n").unwrap();
    let msg = node.create_buffer_as(&mut log, "/tmp/COMMIT_EDITMSG", "", None, WinKind::File, false).unwrap();
    let e = node.face_text(&mut log, t, "editor", msg, by).unwrap();
    // a word run in the window is run in what it shows
    assert_eq!(node.ctx_of(t), ExecCtx::Face(t, e.face.unwrap()));
    node.insert(&mut log, e.view(), "fix\n").unwrap();
    // Del in the face: its text is a file's, unsaved, so it asks once
    node.exec(&mut log, node.ctx_of(t), "Del").unwrap();
    assert_eq!(node.shown(t), e, "warned, and still there");
    node.exec(&mut log, node.ctx_of(t), "Del").unwrap();
    assert_eq!(node.shown(t), t.into(), "the face is gone and the window is not");
    assert!(node.state.window(t).is_ok());
    // Del in the window itself (⌘W) closes it, whatever it shows
    let conv = node.create_buffer_as(&mut log, "/tmp/conv", "", None, WinKind::File, true).unwrap();
    node.face_text(&mut log, t, "conversation", conv, by).unwrap();
    node.exec(&mut log, ExecCtx::Window(t), "Del").unwrap();
    assert!(node.state.window(t).is_err() && node.state.buffer(conv).is_err());
    assert_eq!(f_hash(&log), node.state.hash());
}

#[test]
fn what_is_typed_under_a_lens_and_not_sent_is_the_windows_to_lose_and_del_asks() {
    let (mut log, mut node, col) = session();
    let by = apex_core::AttachmentId(7);
    let t = node.new_window(&mut log, col, "/tmp/proj/term", "").unwrap();
    let conv = node.create_buffer_as(&mut log, "/tmp/proj/+conv", "", None, WinKind::File, true).unwrap();
    let c = node.face_text(&mut log, t, "conversation", conv, by).unwrap();
    // an empty strip, and one of blanks, is nothing typed
    let strip = node.set_input(&mut log, c, Some("")).unwrap().unwrap();
    assert!(!node.unsent_of(c) && !node.window_uncommitted(t));
    node.insert(&mut log, c.input(), "  \n").unwrap();
    assert!(!node.window_uncommitted(t));
    // a prompt half written: the window holds what is not yet sent --
    // no file's edits (`window_unsaved`), and the user's all the same
    node.insert(&mut log, c.input(), "fix the build").unwrap();
    assert!(node.unsent_of(c) && node.window_uncommitted(t) && !node.window_unsaved(t));
    // Del would take it with the window: it asks, once for what is typed
    node.exec(&mut log, node.ctx_of(t), "Del").unwrap();
    assert!(node.state.window(t).is_ok(), "warned, and still there");
    let said = node.state.windows.values().find(|w| w.id != t).and_then(|w| w.body_buffer()).and_then(|b| node.state.buffer(b).ok()).map(|b| b.text.to_string()).unwrap_or_default();
    assert_eq!(said, "/tmp/proj/term: what is typed in it is not sent\n");
    // a strip that says it is a filter holds nothing to lose
    node.set_meta(&mut log, c, apex_core::meta::INPUT, Some(apex_core::meta::INPUT_FILTER.to_string())).unwrap();
    assert!(!node.window_uncommitted(t));
    node.set_meta(&mut log, c, apex_core::meta::INPUT, None).unwrap();
    // sent (its tool empties the strip): nothing of the user's is left
    let n = node.state.buffer(strip).unwrap().text.len();
    node.delete_runs(&mut log, strip, &[(0, n)]).unwrap();
    assert!(!node.window_uncommitted(t));
    node.insert(&mut log, c.input(), "again").unwrap();
    // asked again with nothing changed since the warning, it goes
    node.exec(&mut log, node.ctx_of(t), "Del").unwrap();
    assert!(node.state.window(t).is_ok(), "new text, a new warning");
    node.exec(&mut log, node.ctx_of(t), "Del").unwrap();
    assert!(node.state.window(t).is_err());
    assert_eq!(f_hash(&log), node.state.hash());
}

#[test]
fn a_word_run_in_a_face_acts_on_its_body_and_zerox_copies_it_alone() {
    let (mut log, mut node, col) = session();
    let by = apex_core::AttachmentId(7);
    let t = node.new_window(&mut log, col, "/tmp/a.txt", "own\n").unwrap();
    let conv = node.create_buffer_as(&mut log, "/tmp/conv", "alpha beta\n", None, WinKind::File, true).unwrap();
    let c = node.face_text(&mut log, t, "conversation", conv, by).unwrap();
    // Edit and Look in the face are in its text; in the window, in its own
    node.exec(&mut log, c.ctx(), "Edit /beta/").unwrap();
    assert_eq!(node.selected_text(c.view()).unwrap(), "beta");
    node.exec(&mut log, ExecCtx::Window(t), "Edit ,s/own/OWN/").unwrap();
    let own = node.state.window(t).unwrap().body_buffer().unwrap();
    assert_eq!(node.state.buffer(own).unwrap().text.to_string(), "OWN\n");
    assert_eq!(node.state.buffer(conv).unwrap().text.to_string(), "alpha beta\n");
    // the exec is the window's, and says which body it was run in
    let last = node.state.window(t).unwrap().execs.values().rev().nth(1).unwrap();
    assert_eq!((last.text.as_str(), last.face), ("Edit /beta/", c.face));
    // Zerox in the face: a window of its own on that text, with no faces
    let before: Vec<WindowId> = node.state.windows.keys().copied().collect();
    node.exec(&mut log, c.ctx(), "Zerox").unwrap();
    let z = *node.state.windows.keys().find(|w| !before.contains(w)).unwrap();
    assert_eq!(node.state.window(z).unwrap().body_buffer(), Some(conv));
    assert!(node.state.window(z).unwrap().faces.is_empty());
    // the status is the window's: the most pressing of what its bodies say
    use apex_core::status::State;
    let st = |state| WindowStatus { state, kind: None, progress: None, msg: None, by: SERVER, since: 1 };
    node.set_window_status(&mut log, t, Some(st(State::Done))).unwrap();
    assert_eq!(node.window_status(t).map(|s| s.state), Some(State::Done), "done under its conversation is done");
    node.set_window_status(&mut log, c, Some(st(State::Working))).unwrap();
    assert_eq!((node.window_status(t).map(|s| s.state), node.status_of(c).map(|s| s.state)), (Some(State::Done), Some(State::Working)), "done presses more than at work");
    node.set_window_status(&mut log, c, Some(st(State::Blocked))).unwrap();
    assert_eq!((node.window_status(t).map(|s| s.state), node.status_of(t).map(|s| s.state)), (Some(State::Blocked), Some(State::Done)));
    assert_eq!(f_hash(&log), node.state.hash());
}

#[test]
fn the_first_look_in_a_tag_has_the_word_looked_for() {
    use apex_core::text::{find_all, find_match};
    let (mut log, mut node, col) = session();
    let w = node.new_window(&mut log, col, "/tmp/look", "alpha beta alpha\n").unwrap();
    let tag = node.state.window(w).unwrap().tag;
    let set_tag = |node: &mut Node, log: &mut Log, t: &str| {
        let len = node.state.buffer(tag).unwrap().text.len();
        node.select(log, ViewId::Tag(w), 0, len).unwrap();
        node.insert(log, ViewId::Tag(w), t).unwrap();
    };
    // the first Look's word; a later Look is a word of its own
    let la = |at, start, end, arg: &str, live, closed| Some(LookArg { at, start, end, arg: arg.into(), live, closed });
    let tag_text = |node: &Node| node.state.buffer(tag).unwrap().text.to_string();
    set_tag(&mut node, &mut log, "Put Look foo Look bar");
    assert_eq!(node.look_arg(w), la(4, 9, 12, "foo", false, false));
    // none yet: an empty one, right after it
    set_tag(&mut node, &mut log, "Look ");
    assert_eq!(node.look_arg(w), la(0, 5, 5, "", false, false));
    // what B3 looked for is written Look/…/, to be looked for as typed
    node.set_look_arg(&mut log, w, "beta").unwrap();
    assert_eq!(tag_text(&node), "Look/beta/");
    assert_eq!(node.look_arg(w), la(0, 5, 9, "beta", true, true));
    set_tag(&mut node, &mut log, "Look");
    node.set_look_arg(&mut log, w, "alpha").unwrap();
    assert_eq!(tag_text(&node), "Look/alpha/");
    // replaced, spaces and all; a slash before a space would end it, and
    // a tag with no Look is left be
    node.set_look_arg(&mut log, w, "two words").unwrap();
    assert_eq!(tag_text(&node), "Look/two words/");
    assert_eq!(node.look_arg(w), la(0, 5, 14, "two words", true, true));
    node.set_look_arg(&mut log, w, "src/main").unwrap();
    assert_eq!(tag_text(&node), "Look/src/main/");
    assert_eq!(node.look_arg(w).unwrap().arg, "src/main");
    node.set_look_arg(&mut log, w, "a/ b").unwrap();
    assert_eq!(tag_text(&node), "Look/src/main/");
    // unclosed, it ends at white space: a path later is not its end
    set_tag(&mut node, &mut log, "Look/foo /tmp/x Del");
    assert_eq!(node.look_arg(w), la(0, 5, 8, "foo", true, false));
    set_tag(&mut node, &mut log, "Look// Put");
    assert_eq!(node.look_arg(w), la(0, 5, 5, "", true, true));
    // made live, the word kept, closed
    set_tag(&mut node, &mut log, "Put Look  foo Del");
    node.make_look_live(&mut log, w).unwrap();
    assert_eq!(tag_text(&node), "Put Look/foo/ Del");
    set_tag(&mut node, &mut log, "Look/foo Del");
    node.make_look_live(&mut log, w).unwrap();
    assert_eq!(tag_text(&node), "Look/foo/ Del");
    // emptied, the Look stays as it is written, and the rest of the tag;
    // an empty one, and a tag with none, are left be
    assert!(node.clear_look_arg(&mut log, w).unwrap());
    assert_eq!(tag_text(&node), "Look// Del");
    assert_eq!(node.look_arg(w), la(0, 5, 5, "", true, true));
    assert!(!node.clear_look_arg(&mut log, w).unwrap());
    set_tag(&mut node, &mut log, "Put Look foo Del");
    assert!(node.clear_look_arg(&mut log, w).unwrap());
    assert_eq!(tag_text(&node), "Put Look  Del");
    // run, Look/word and Look/two words/ are Look word, Look two words
    set_tag(&mut node, &mut log, "Put Snarf");
    assert!(!node.clear_look_arg(&mut log, w).unwrap());
    assert_eq!(Node::resolve("Look/beta"), Handler::Leader);
    node.select(&mut log, ViewId::Body(w), 0, 0).unwrap();
    node.exec(&mut log, ExecCtx::Window(w), "Look/beta").unwrap();
    assert_eq!(node.selection(ViewId::Body(w)).unwrap(), (6, 10));
    node.exec(&mut log, ExecCtx::Window(w), "Look/beta alpha/").unwrap();
    assert_eq!(node.selection(ViewId::Body(w)).unwrap(), (6, 16));
    node.set_look_arg(&mut log, w, "x").unwrap();
    assert_eq!(tag_text(&node), "Put Snarf");
    // finding, wrapping round both ways
    let t = "alpha beta alpha";
    assert_eq!(find_match(t, "alpha", 1, false), Some(11));
    assert_eq!(find_match(t, "alpha", 12, false), Some(0));
    assert_eq!(find_match(t, "alpha", 11, true), Some(0));
    assert_eq!(find_match(t, "alpha", 0, true), Some(11));
    assert_eq!(find_match(t, "zeta", 0, false), None);
    assert_eq!(find_all(t, "alpha"), vec![(0, 5), (11, 16)]);
}
#[test]
fn the_hash_sees_every_replicated_window_flag_and_the_stacks() {
    let (mut log, mut node, col) = session();
    let w = node.new_window(&mut log, col, "/tmp/hashed", "x\n").unwrap();
    let mut last = node.state.hash();
    let mut changed = |node: &Node, what: &str| {
        let h = node.state.hash();
        assert_ne!(h, last, "{what} left the hash as it was");
        last = h;
    };
    for op in [WindowOp::Own { by: Some(SERVER), name: None }, WindowOp::Own { by: None, name: Some("agent".into()) }, WindowOp::note(Some("thread 0b1c".into())), WindowOp::start(Some("apex tool agent".into())), WindowOp::Live { by: Some(SERVER) }, WindowOp::diagnostic(true), WindowOp::ProgramStatus { status: Some(apex_core::WindowStatus { state: apex_core::status::State::Working, kind: None, progress: Some(10), msg: None, by: SERVER, since: 1 }) }] {
        let what = format!("{op:?}");
        node.append(&mut log, Shard::Window(w), Op::Window(op)).unwrap();
        changed(&node, &what);
    }
    let b = node.create_buffer_as(&mut log, "/tmp/over", "", None, WinKind::File, false).unwrap();
    let f = node.face_text(&mut log, w, "editor", b, SERVER).unwrap();
    changed(&node, "a face");
    node.set_doc(&mut log, f, true).unwrap();
    changed(&node, "a face drawn as a document");
    node.set_window_label(&mut log, f, Some("x")).unwrap();
    changed(&node, "a face's label");
    node.append(&mut log, Shard::Layout, Op::Layout(LayoutOp::Visit { from: None, to: Loc { session: None, name: "/tmp/x".into(), pos: Pos::Keep } })).unwrap();
    changed(&node, "a visit");
}

/// A page: its document a buffer of HTML or an address, how it fetches
/// and its base kept; reloads counted and a buffer page's scroll in the
/// log, both seen by the divergence check.
#[test]
fn a_pages_state_is_in_the_log() {
    let (mut log, mut node, col) = session();
    let doc = NewPage { content: NewContent::Html { name: "/src/notes.md".into(), text: "<p>hi</p>".into() }, via: Via::Host, base: String::new(), label: None };
    let w = node.open_page(&mut log, col, doc).unwrap();
    let win = node.state.window(w).unwrap().clone();
    assert!(matches!(win.body, Body::Page(Source::Buffer(_))));
    assert_eq!(win.base, "/src/", "a buffer page's base is its name's folder");
    assert_eq!(node.window_kind(w), WinKind::Page);
    assert_eq!(node.window_path(w), "/src/notes.md");
    let h0 = node.state.hash();
    node.scroll_page(&mut log, w, Some(Scroll::Line(12))).unwrap();
    assert_eq!(node.state.window(w).unwrap().scroll, Some(Scroll::Line(12)));
    let h1 = node.state.hash();
    assert_ne!(h0, h1);
    node.reload_page(&mut log, w).unwrap();
    assert_eq!(node.state.window(w).unwrap().reload, 1);
    assert_ne!(node.state.hash(), h1);
    // an address's page: its path the address, fetched as said; it has
    // no buffer, so no scroll of the log's
    let at = NewPage { content: NewContent::Url("https://example.com/".into()), via: Via::Tool("web".into()), base: String::new(), label: Some("ex".into()) };
    let u = node.open_page(&mut log, col, at).unwrap();
    let win = node.state.window(u).unwrap();
    assert_eq!((win.body, win.via.clone(), win.path.as_str()), (Body::Page(Source::Url), Via::Tool("web".into()), "https://example.com/"));
    assert!(node.scroll_page(&mut log, u, Some(Scroll::Fraction(0.5))).is_err());
    node.web_navigate(&mut log, u, "https://example.com/b").unwrap();
    assert_eq!(node.window_path(u), "https://example.com/b");
    // a page's Zerox is the page again, not its HTML as text: the same
    // document (a buffer page's buffer shared), fetched and based alike
    for p in [w, u] {
        let z = node.zerox(&mut log, p).unwrap();
        let (a, b) = (node.state.window(p).unwrap(), node.state.window(z).unwrap());
        assert_eq!((b.body, &b.path, &b.via, &b.base, &b.meta), (a.body, &a.path, &a.via, &a.base, &a.meta));
    }
    assert_eq!(f_hash(&log), node.state.hash());
    // the kinds pages were are read as a page's
    assert_eq!(WinKind::parse("preview"), Some(WinKind::Page));
    assert_eq!(WinKind::parse("web"), Some(WinKind::Page));
}

#[test]
fn an_input_strip_is_text_of_its_own_and_goes_with_its_window() {
    let (mut log, mut node, col) = session();
    let w = node.new_window(&mut log, col, "/tmp/conv", "the conversation\n").unwrap();
    let b = node.set_input(&mut log, w, Some("draft")).unwrap().expect("a strip");
    assert_eq!(node.view_buffer(ViewId::Input(w)).unwrap(), b);
    assert_eq!(node.selection(ViewId::Input(w)).unwrap(), (5, 5), "the caret at the draft's end");
    // typed into as any text is, the body left as it was
    node.insert(&mut log, ViewId::Input(w), " more").unwrap();
    assert_eq!(node.state.buffer(b).unwrap().text.to_string(), "draft more");
    assert_eq!(node.state.buffer(node.state.window(w).unwrap().body_buffer().unwrap()).unwrap().text.to_string(), "the conversation\n");
    // replicated
    let r = follower(&log);
    assert_eq!(r.state.window(w).unwrap().input, Some(b));
    assert_eq!(r.state.buffer(b).unwrap().text.to_string(), "draft more");
    // taken away: its buffer gone
    node.set_input(&mut log, w, None).unwrap();
    assert!(node.state.window(w).unwrap().input.is_none() && node.state.buffer(b).is_err());
    // and with its window
    let b2 = node.set_input(&mut log, w, Some("")).unwrap().unwrap();
    node.delete_window(&mut log, w).unwrap();
    assert!(node.state.buffer(b2).is_err());
    assert_eq!(f_hash(&log), node.state.hash());
}

#[test]
fn a_body_with_an_input_strip_is_read_only_but_to_its_tool() {
    let (mut log, mut node, col) = session();
    let w = node.new_window(&mut log, col, "/tmp/conv", "the conversation\n").unwrap();
    let body = ViewId::Body(w);
    let bb = node.state.window(w).unwrap().body_buffer().unwrap();
    let text = |node: &Node| node.state.buffer(bb).unwrap().text.to_string();
    // without a strip: the user's, as any text
    assert!(!node.read_only(body));
    node.select(&mut log, body, 0, 0).unwrap();
    node.insert(&mut log, body, "> ").unwrap();
    node.undo(&mut log, body).unwrap();
    // with one: none of the user's edits take
    node.set_input(&mut log, w, Some("")).unwrap();
    assert!(node.read_only(body) && !node.read_only(ViewId::Input(w)) && !node.read_only(ViewId::Tag(w)));
    node.select(&mut log, body, 4, 16).unwrap();
    assert!(node.insert(&mut log, body, "x").is_err());
    assert!(node.backspace(&mut log, body).is_err());
    assert!(node.delete_forward(&mut log, body).is_err());
    assert!(node.erase(&mut log, body, apex_core::node::Erase::Word).is_err());
    assert!(node.replace_selection(&mut log, body, "x").is_err());
    assert!(node.cut(&mut log, body).is_err());
    assert!(node.paste(&mut log, body).is_err());
    assert!(node.undo(&mut log, body).is_err());
    let _ = node.exec(&mut log, ExecCtx::Window(w), "Edit , d"); // said in Errors
    assert_eq!(text(&node), "the conversation\n");
    // but selected in and copied from, and an Edit that only looks runs
    node.snarf(&mut log, body).unwrap();
    assert_eq!(node.state.layout.snarf, "conversation");
    assert!(node.exec(&mut log, ExecCtx::Window(w), "Edit , p").is_ok());
    // its tool writes it still
    node.insert_text(&mut log, bb, 0, "you: hi\n").unwrap();
    assert_eq!(text(&node), "you: hi\nthe conversation\n");
    // the strip gone, the body the user's again
    node.set_input(&mut log, w, None).unwrap();
    node.insert(&mut log, body, "x").unwrap();
    assert_eq!(f_hash(&log), node.state.hash());
}

/// A command's output in an outline (win's): its ends move with the
/// edits; more output put in at its start is in it, and the next prompt
/// put in at its end is not.
#[test]
fn a_commands_output_moves_with_the_text() {
    let (mut log, mut node, col) = session();
    let w = node.new_window(&mut log, col, "/tmp/-win", "% ls\na b\n% ").unwrap();
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    let (by, _) = log.attach(AttachmentKind::Tool, "win");
    node.catch_up(&log).unwrap();
    let items = vec![OutlineItem { level: 1, title: "ls".into(), at: 0, started: Some(1), output: Some((5, Some(9))), ..Default::default() }];
    node.set_outline(&mut log, b, by, Some(items)).unwrap();
    let out = |n: &Node| n.said_outline(w).and_then(|o| o.items[0].output);
    // a line before it: both ends move
    node.select(&mut log, ViewId::Body(w), 0, 0).unwrap();
    node.insert(&mut log, ViewId::Body(w), "hi\n").unwrap();
    assert_eq!(out(&node), Some((8, Some(12))));
    // at its start: in it
    node.select(&mut log, ViewId::Body(w), 8, 8).unwrap();
    node.insert(&mut log, ViewId::Body(w), "x").unwrap();
    assert_eq!(out(&node), Some((8, Some(13))));
    // at its end: after it
    node.select(&mut log, ViewId::Body(w), 13, 13).unwrap();
    node.insert(&mut log, ViewId::Body(w), "y").unwrap();
    assert_eq!(out(&node), Some((8, Some(13))));
    assert_eq!(f_hash(&log), node.state.hash());
}

#[test]
fn an_outline_a_tool_gives_moves_with_the_text_and_goes_with_the_tool() {
    let (mut log, mut node, col) = session();
    let w = node.new_window(&mut log, col, "/tmp/o.rs", "fn a() {}\nfn b() {}\n").unwrap();
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    let (by, _) = log.attach(AttachmentKind::Tool, "lsp");
    node.catch_up(&log).unwrap();
    let items = vec![OutlineItem { level: 1, title: "a".into(), at: 0, ..Default::default() }, OutlineItem { level: 1, title: "b".into(), at: 10, ..Default::default() }];
    node.set_outline(&mut log, b, by, Some(items)).unwrap();
    // a line put in before b: b's place moves, a's does not
    node.select(&mut log, ViewId::Body(w), 10, 10).unwrap();
    node.insert(&mut log, ViewId::Body(w), "// b\n").unwrap();
    let at = |n: &Node| n.said_outline(w).map(|o| o.items.iter().map(|i| i.at).collect::<Vec<_>>());
    assert_eq!(at(&node), Some(vec![0, 15]));
    // a's line gone: a at where it went
    node.select(&mut log, ViewId::Body(w), 0, 10).unwrap();
    node.cut(&mut log, ViewId::Body(w)).unwrap();
    assert_eq!(at(&node), Some(vec![0, 5]));
    assert_eq!(follower(&log).said_outline(w).map(|o| o.items.len()), Some(2));
    assert_eq!(f_hash(&log), node.state.hash());
    // its tool gone: no outline shown
    let e = log.detach(by);
    node.state.apply(Shard::Meta, &e).unwrap();
    node.catch_up(&log).unwrap();
    assert!(node.said_outline(w).is_none());
}

#[test]
fn a_text_written_again_leaves_its_views_on_the_lines_they_show() {
    let (mut log, mut node, col) = session();
    let old = "# Plan\n\none\ntwo\nthree\nfour\nfive\n";
    let w = node.new_window(&mut log, col, "/tmp/plan.md", old).unwrap();
    let v = ViewId::Body(w);
    let b = node.view_buffer(v).unwrap();
    let at = |s: &str, text: &str| text.find(s).map(|i| text[..i].chars().count()).unwrap();
    // reading at "three", with "four" selected
    node.set_origin(&mut log, v, at("three", old)).unwrap();
    node.select(&mut log, v, at("four", old), at("four", old) + 4).unwrap();
    // whoever keeps it writes it again: a line changed above, one added
    // above, one added at the end
    let new = "# The plan\n\nzero\none\ntwo\nthree\nfour\nfive\nsix\n";
    node.set_content(&mut log, b, new).unwrap();
    let buf = node.state.buffer(b).unwrap();
    assert_eq!(buf.text.to_string(), new);
    // still at "three", "four" still selected: not at the top with
    // nothing selected, as a text replaced whole would be
    assert_eq!(buf.views[&v].origin, at("three", new));
    assert_eq!(node.selection(v).unwrap(), (at("four", new), at("four", new) + 4));
    // and it is one change to undo
    node.undo(&mut log, v).unwrap();
    assert_eq!(node.state.buffer(b).unwrap().text.to_string(), old);
    // the same text again changes nothing, the version neither
    let version = node.state.buffer(b).unwrap().version;
    node.set_content(&mut log, b, old).unwrap();
    assert_eq!(node.state.buffer(b).unwrap().version, version);
}

#[test]
fn the_columns_and_a_columns_windows_are_made_even() {
    let (mut log, mut node, col) = session();
    let b = node.new_column(&mut log, Some(900)).unwrap();
    let c = node.new_column(&mut log, Some(1000)).unwrap();
    let widths = |n: &Node| n.state.layout.cols.iter().map(|c| c.r.dx()).collect::<Vec<_>>();
    let before = widths(&node);
    assert!(before.iter().max().unwrap() - before.iter().min().unwrap() > 100, "{before:?}");
    node.even_columns(&mut log).unwrap();
    let after = widths(&node);
    assert_eq!(after.iter().sum::<i32>(), before.iter().sum::<i32>());
    assert!(after.iter().max().unwrap() - after.iter().min().unwrap() <= 2, "{after:?}");
    let _ = (b, c);
    // a column's windows
    let w: Vec<_> = (0..3).map(|i| node.new_window(&mut log, col, &format!("/tmp/even{i}"), "x\n").unwrap()).collect();
    node.move_window_edge(&mut log, w[1], 80).unwrap();
    let heights = |n: &Node| n.state.layout.column(col).unwrap().wins.iter().map(|s| s.r.dy()).collect::<Vec<_>>();
    let before = heights(&node);
    node.even_windows(&mut log, w[2]).unwrap();
    let after = heights(&node);
    assert_eq!(after.iter().sum::<i32>(), before.iter().sum::<i32>());
    // (a window ends on a whole line of its text)
    assert!(after.iter().max().unwrap() - after.iter().min().unwrap() <= 40 && before.iter().max().unwrap() - before.iter().min().unwrap() > 100, "{before:?} to {after:?}");
    assert_eq!(follower(&log).state.hash(), node.state.hash());
}
