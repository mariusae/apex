//! The current hit list (DESIGN.md "Hits"): what makes a list it, where
//! it is, and what its text's edits do to both.

use apex_core::*;

fn session() -> (Node, Log) {
    let mut log = Log::new();
    let (a, _) = log.attach(AttachmentKind::Ui, "ui");
    let mut node = Node::new(a);
    node.catch_up(&log).unwrap();
    node.init_session(&mut log).unwrap();
    (node, log)
}

fn now(n: &Node) -> Option<(Option<usize>, Vec<String>)> {
    n.hits().map(|h| (h.now, h.hits.into_iter().map(|h| h.place).collect()))
}

/// `Next`, or `Prev`: the place gone to.
fn go(n: &mut Node, log: &mut Log, back: bool) -> Option<String> {
    let h = n.hits()?;
    let i = if back { h.prev } else { h.next }?;
    n.hit_at(log, &h, i).unwrap();
    Some(h.hits[i].place.clone())
}

fn text_of(n: &Node, w: WindowId) -> (BufferId, String) {
    let b = n.state.window(w).unwrap().body_buffer().unwrap();
    (b, n.state.buffer(b).unwrap().text.to_string())
}

fn find(n: &Node, w: WindowId, what: &str) -> usize {
    let t = text_of(n, w).1;
    t[..t.find(what).unwrap()].chars().count()
}

fn strings(s: &[&str]) -> Vec<String> {
    s.iter().map(|s| s.to_string()).collect()
}

#[test]
fn what_is_printed_with_hits_in_it_is_the_current_list_and_nothing_else_changes_it() {
    let (mut n, mut log) = session();
    assert_eq!(now(&n), None);
    assert_eq!(go(&mut n, &mut log, false), None);
    let w = n.output(&mut log, Some("/p"), "grep one", "a.rs:1:one\nwarning\nb.rs:2:one\nc.rs:3:one\n", Some(0)).unwrap().unwrap();
    assert_eq!(now(&n), Some((None, strings(&["a.rs:1", "b.rs:2", "c.rs:3"]))));
    assert_eq!(go(&mut n, &mut log, false).as_deref(), Some("a.rs:1"));
    assert_eq!(go(&mut n, &mut log, false).as_deref(), Some("b.rs:2"));
    let (q0, q1) = n.selection(ViewId::Body(w)).unwrap();
    assert_eq!(text_of(&n, w).1.chars().skip(q0).take(q1 - q0).collect::<String>(), "b.rs:2", "shown there");
    // printed with none in it, and text selected in the list: neither is
    // the list's
    n.output(&mut log, Some("/p"), "date", "Tue Dec 15\n10:59:12 up\n", Some(0)).unwrap();
    n.errors(&mut log, Some("/p"), "make: exit 1\n").unwrap();
    n.select(&mut log, ViewId::Body(w), 0, 3).unwrap();
    assert_eq!(now(&n).unwrap().0, Some(1));
    assert_eq!(go(&mut n, &mut log, false).as_deref(), Some("c.rs:3"));
    assert_eq!(go(&mut n, &mut log, false), None, "its end");
    assert_eq!(go(&mut n, &mut log, true).as_deref(), Some("b.rs:2"));
    // a compiler's, on its standard error: what it just said, and not
    // what the window had said before
    let e = n.errors(&mut log, Some("/p"), "old.go:9:1: x\n").unwrap();
    n.errors(&mut log, Some("/p"), "error[E0308]: mismatched\n  --> src/x.rs:4:5\n   |\n  --> src/y.rs:6:7\n").unwrap();
    assert_eq!(now(&n), Some((None, strings(&["src/x.rs:4:5", "src/y.rs:6:7"]))));
    assert_eq!(n.hits().unwrap().at, FaceRef::body(e));
    assert_eq!(go(&mut n, &mut log, true).as_deref(), Some("src/y.rs:6:7"), "back from none: the last");
}

#[test]
fn a_hit_gone_to_makes_its_list_current_and_is_where_it_is() {
    let (mut n, mut log) = session();
    let w = n.output(&mut log, Some("/p"), "grep one", "a.rs:1:one\nb.rs:2:one\n", Some(0)).unwrap().unwrap();
    n.output(&mut log, Some("/p"), "grep two", "x.rs:1:two\ny.rs:2:two\n", Some(0)).unwrap();
    assert_eq!(now(&n).unwrap().1, strings(&["x.rs:1", "y.rs:2"]));
    // B3 on a hit of the run before: that run
    let at = find(&n, w, "a.rs:1");
    assert!(n.hit_taken(&mut log, w.into(), at + 2, at + 2).unwrap());
    assert_eq!(now(&n), Some((Some(0), strings(&["a.rs:1", "b.rs:2"]))));
    // on its words, or on a line that is none: about those
    let word = find(&n, w, "two\ny");
    assert!(!n.hit_taken(&mut log, w.into(), word, word + 3).unwrap());
    assert!(!n.hit_taken(&mut log, w.into(), 0, 0).unwrap());
    assert_eq!(now(&n).unwrap().0, Some(0));
    assert_eq!(go(&mut n, &mut log, false).as_deref(), Some("b.rs:2"));
    assert_eq!(go(&mut n, &mut log, false), None, "the next run is another list");
    // a file that happens to begin a line so is no list
    let col = n.state.layout.cols[0].id;
    let f = n.new_window(&mut log, col, "/p/notes.md", "a.rs:1 is wrong\n").unwrap();
    assert!(!n.hit_taken(&mut log, f.into(), 2, 2).unwrap());
    // an errors window's: all it has said, or what was last put there
    let e = n.errors(&mut log, Some("/p"), "a.go:1:1: x\n").unwrap();
    n.errors(&mut log, Some("/p"), "b.go:2:2: y\nc.go:3:3: z\n").unwrap();
    let at = find(&n, e, "c.go");
    assert!(n.hit_taken(&mut log, e.into(), at, at).unwrap());
    assert_eq!(now(&n), Some((Some(1), strings(&["b.go:2:2", "c.go:3:3"]))));
    assert!(n.hit_taken(&mut log, e.into(), 0, 0).unwrap());
    assert_eq!(now(&n), Some((Some(0), strings(&["a.go:1:1", "b.go:2:2", "c.go:3:3"]))));
}

#[test]
fn a_list_is_pruned_as_it_is_gone_through_and_goes_with_its_text() {
    let (mut n, mut log) = session();
    let w = n.output(&mut log, Some("/p"), "grep one", "a.rs:1:one\nb.rs:2:one\nc.rs:3:one\nd.rs:4:one\n", Some(0)).unwrap().unwrap();
    let (b, _) = text_of(&n, w);
    go(&mut n, &mut log, false);
    assert_eq!(go(&mut n, &mut log, false).as_deref(), Some("b.rs:2"));
    // a line before it cut: at the same hit
    let cut = |n: &mut Node, log: &mut Log, line: &str| {
        let at = find(n, w, line);
        n.replace_text(log, b, at, line.chars().count(), "").unwrap();
    };
    cut(&mut n, &mut log, "a.rs:1:one\n");
    assert_eq!(now(&n), Some((Some(0), strings(&["b.rs:2", "c.rs:3", "d.rs:4"]))));
    // the one it is at cut: at none, and the next is the one after
    cut(&mut n, &mut log, "b.rs:2:one\n");
    assert_eq!(now(&n), Some((None, strings(&["c.rs:3", "d.rs:4"]))));
    assert_eq!(go(&mut n, &mut log, false).as_deref(), Some("c.rs:3"));
    // a replay of the log says the same, and whoever printed it gone
    let mut other = Node::new(AttachmentId(9));
    other.catch_up(&log).unwrap();
    assert_eq!(now(&other), now(&n));
    assert_eq!(n.said_outline(w).unwrap().by, SERVER);
    // all its hits cut, and there is no list; nor with its window closed
    cut(&mut n, &mut log, "c.rs:3:one\nd.rs:4:one\n");
    assert_eq!(now(&n), None);
    n.output(&mut log, Some("/p"), "grep two", "x.rs:1:two\n", Some(0)).unwrap();
    assert!(n.hits().is_some());
    n.delete_window(&mut log, w).unwrap();
    assert_eq!(now(&n), None);
}
