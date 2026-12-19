//! The server performing execs through a leader, in-process.

use std::time::{Duration, Instant};

use apex_core::state::ExecStatus;
use apex_core::*;
use apex_server::{perform, Proposal, Server, ServerEvent};
use futures::channel::mpsc::UnboundedReceiver;

fn session() -> (Log, Node, ColumnId, Server, UnboundedReceiver<ServerEvent>) {
    // terminals start a plain shell, not the login shell of whoever runs
    // the tests: theirs reads their own startup files, slowly and with
    // prompts of its own, and a dozen of them at once missed deadlines
    static PLAIN: std::sync::Once = std::sync::Once::new();
    PLAIN.call_once(|| std::env::set_var("SHELL", "/bin/sh"));
    let mut log = Log::new();
    let (a, _) = log.attach(AttachmentKind::Ui, "test");
    let mut node = Node::new(a);
    node.catch_up(&log).unwrap();
    let col = node.init_session(&mut log).unwrap();
    let (server, rx) = Server::new(&log);
    (log, node, col, server, rx)
}

/// Drain server events until `done` holds or the deadline passes.
fn pump_until(log: &mut Log, node: &mut Node, server: &mut Server, rx: &mut UnboundedReceiver<ServerEvent>, mut done: impl FnMut(&Node) -> bool) -> bool {
    // generous: a dozen shells starting at once under a loaded machine
    // take their time, and the deadline is only ever reached on failure
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if done(node) {
            return true;
        }
        match rx.try_recv() {
            Ok(ev) => {
                let props = server.pump(log, node, ev);
                perform(node, log, props);
                // the notifications follow the statuses, as the daemon has them
                server.status_flags(log, node);
            }
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
        node.catch_up(log).unwrap();
    }
    done(node)
}

/// Wait for terminal `t`'s shell to show its prompt; if it never does,
/// say what the terminal shows once published, and what the server has.
fn prompt(log: &mut Log, node: &mut Node, server: &mut Server, rx: &mut UnboundedReceiver<ServerEvent>, t: TermId) {
    let text = |n: &Node| n.state.terms.get(&t).map(|t| t.grid.iter().map(|r| r.iter().map(|c| c.ch).collect::<String>()).collect::<Vec<_>>().join("\n")).unwrap_or_default();
    if pump_until(log, node, server, rx, |n| text(n).contains('$') || text(n).contains('%')) {
        return;
    }
    server.publish_term(log, t);
    node.catch_up(log).unwrap();
    panic!("no prompt: after a publish the terminal shows {:?} ({:?})", text(node).trim(), node.state.terms.get(&t).map(|x| (x.cols, x.rows, x.exit)));
}

fn body_text(node: &Node, w: WindowId) -> String {
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    node.state.buffer(b).unwrap().text.to_string()
}

fn errors_text(node: &Node) -> String {
    node.state.buffers.values().find(|b| b.kind == WinKind::Errors).map(|b| b.text.to_string()).unwrap_or_default()
}

/// What was printed for the asking: the output window's text.
fn output_text(node: &Node) -> String {
    node.state.buffers.values().find(|b| b.kind == WinKind::Output).map(|b| b.text.to_string()).unwrap_or_default()
}

fn open(server: &Server, log: &mut Log, node: &mut Node, col: ColumnId, dir: &std::path::Path, name: &str) -> WindowId {
    let p = server.open_file(col, None, dir, name, None).unwrap();
    perform(node, log, vec![p]).unwrap()
}

/// What a client does after a command: perform what the server was
/// handed, then let it see the windows (a terminal's shell starts once
/// its window is there).
fn poll(server: &mut Server, log: &mut Log, node: &mut Node) -> usize {
    let props = server.poll_execs(log, node);
    let n = props.len();
    perform(node, log, props);
    server.close_orphan_terms(log, node);
    n
}

fn exec_status(node: &Node, w: WindowId) -> ExecStatus {
    node.state.window(w).unwrap().execs.values().last().unwrap().status.clone()
}

#[test]
fn files_put_and_get() {
    let (mut log, mut node, col, mut server, _rx) = session();
    let dir = std::env::temp_dir().join(format!("apex-server-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("f.txt");
    std::fs::write(&path, "one\ntwo\n").unwrap();

    let w = open(&server, &mut log, &mut node, col, &dir, "f.txt");
    assert_eq!(body_text(&node, w), "one\ntwo\n");
    assert_eq!(node.window_path(w), path.to_string_lossy());
    // opening it again gives the same window
    assert_eq!(open(&server, &mut log, &mut node, col, &dir, "f.txt"), w);

    // edit, Put, check the file and the clean flag
    let v = ViewId::Body(w);
    node.select(&mut log, v, 0, 0).unwrap();
    node.insert(&mut log, v, "zero\n").unwrap();
    assert!(node.state.buffer(node.view_buffer(v).unwrap()).unwrap().dirty());
    assert!(matches!(node.exec(&mut log, ExecCtx::Window(w), "Put").unwrap(), Executed::Deferred(_)));
    assert_eq!(poll(&mut server, &mut log, &mut node), 2); // Clean + Status
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "zero\none\ntwo\n");
    assert!(!node.state.buffer(node.view_buffer(v).unwrap()).unwrap().dirty());
    assert_eq!(exec_status(&node, w), ExecStatus::Done);

    // change the file outside and Get it back
    std::fs::write(&path, "changed\n").unwrap();
    node.exec(&mut log, ExecCtx::Window(w), "Get").unwrap();
    poll(&mut server, &mut log, &mut node);
    assert_eq!(body_text(&node, w), "changed\n");
    assert!(!node.state.buffer(node.view_buffer(v).unwrap()).unwrap().dirty());

    // a directory opens as a listing
    let d = open(&server, &mut log, &mut node, col, &dir, ".");
    assert!(body_text(&node, d).contains("f.txt\n"));
    assert_eq!(node.window_kind(d), WinKind::Dir);
    assert_eq!(node.window_kind(w), WinKind::File);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn get_rule_overrides_filesystem_get_and_stays_scoped() {
    let (mut log, mut node, col, mut server, _rx) = session();
    let dir = std::env::temp_dir().join(format!("apex-get-rule-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("f.txt");
    std::fs::write(&path, "disk\n").unwrap();
    let w_file = open(&server, &mut log, &mut node, col, &dir, "f.txt");
    let smartlog = format!("{}/+smartlog", dir.display());
    let w_live = node.new_window(&mut log, col, &smartlog, "generated\n").unwrap();
    let rule = PlumbRule { says: Vec::new(), start: None, lens: None,
        verb: "Get".into(),
        owner: None,
        unlisted: false,
        tag: false,
        text: None,
        file: Some(r"\+smartlog$".into()),
        kind: Some(WinKind::File),
        isfile: None,
        isdir: None,
        action: RuleAction::Tool("smartlog".into()),
        win: None, to: None,
    };
    let (_, e) = log.install_rule(SERVER, 0, rule);
    node.state.apply(Shard::Meta, &e).unwrap();

    assert_eq!(apex_core::plumb::verbs_for(&node.state.meta.rules, &node.window_path(w_live), node.window_kind(w_live), Some(w_live.into()), apex_core::plumb::Said::none()), vec!["Get"]);
    assert!(apex_core::plumb::verbs_for(&node.state.meta.rules, &node.window_path(w_file), node.window_kind(w_file), Some(w_file.into()), apex_core::plumb::Said::none()).is_empty());

    node.exec(&mut log, ExecCtx::Window(w_live), "Get").unwrap();
    assert_eq!(poll(&mut server, &mut log, &mut node), 0);
    assert!(errors_text(&node).is_empty(), "{}", errors_text(&node));
    let starts = server.take_plumb_starts();
    assert_eq!(starts.len(), 1, "{starts:?}");
    assert_eq!(starts[0].verb, "Get");
    let (id, step) = server.plumb_start(&node, starts.into_iter().next().unwrap());
    assert!(matches!(step, apex_server::PlumbStep::AskTool { ref tool, ref verb, .. } if tool == "smartlog" && verb == "Get"), "{step:?}");
    let props = match server.plumb_next(&node, id, Ok(())) {
        apex_server::PlumbStep::Done(props) => props,
        other => panic!("{other:?}"),
    };
    perform(&mut node, &mut log, props);
    assert_eq!(exec_status(&node, w_live), ExecStatus::Done);
    assert_eq!(body_text(&node, w_live), "generated\n");

    std::fs::write(&path, "reloaded\n").unwrap();
    node.exec(&mut log, ExecCtx::Window(w_file), "Get").unwrap();
    poll(&mut server, &mut log, &mut node);
    assert_eq!(body_text(&node, w_file), "reloaded\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn dirty_get_rule_reaches_the_tool_on_first_invocation() {
    let (mut log, mut node, col, mut server, _rx) = session();
    let dir = std::env::temp_dir().join(format!("apex-get-dirty-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let smartlog = format!("{}/+smartlog", dir.display());
    let w = node.new_window(&mut log, col, &smartlog, "generated\n").unwrap();
    let rule = PlumbRule { says: Vec::new(), start: None, lens: None,
        verb: "Get".into(),
        owner: None,
        unlisted: false,
        tag: false,
        text: None,
        file: Some(r"\+smartlog$".into()),
        kind: Some(WinKind::File),
        isfile: None,
        isdir: None,
        action: RuleAction::Tool("smartlog".into()),
        win: None, to: None,
    };
    let (_, e) = log.install_rule(SERVER, 0, rule);
    node.state.apply(Shard::Meta, &e).unwrap();
    let v = ViewId::Body(w);
    let b = node.view_buffer(v).unwrap();
    node.select(&mut log, v, 0, 0).unwrap();
    node.insert(&mut log, v, "dirty ").unwrap();
    assert!(node.state.buffer(b).unwrap().dirty());

    assert!(matches!(node.exec(&mut log, ExecCtx::Window(w), "Get").unwrap(), Executed::Deferred(_)));
    assert_eq!(poll(&mut server, &mut log, &mut node), 0);
    assert!(errors_text(&node).is_empty(), "{}", errors_text(&node));
    let starts = server.take_plumb_starts();
    assert_eq!(starts.len(), 1, "{starts:?}");
    assert_eq!(starts[0].verb, "Get");
    assert!(node.state.buffer(b).unwrap().dirty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn timed_out_get_rule_fails_without_reloading_generated_content() {
    let (mut log, mut node, col, mut server, _rx) = session();
    let dir = std::env::temp_dir().join(format!("apex-get-timeout-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let smartlog = format!("{}/+smartlog", dir.display());
    let w = node.new_window(&mut log, col, &smartlog, "generated\n").unwrap();
    let rule = PlumbRule { says: Vec::new(), start: None, lens: None,
        verb: "Get".into(),
        owner: None,
        unlisted: false,
        tag: false,
        text: None,
        file: Some(r"\+smartlog$".into()),
        kind: Some(WinKind::File),
        isfile: None,
        isdir: None,
        action: RuleAction::Tool("smartlog".into()),
        win: None, to: None,
    };
    let (_, e) = log.install_rule(SERVER, 0, rule);
    node.state.apply(Shard::Meta, &e).unwrap();

    node.exec(&mut log, ExecCtx::Window(w), "Get").unwrap();
    assert_eq!(poll(&mut server, &mut log, &mut node), 0);
    let req = server.take_plumb_starts().into_iter().next().expect("Get plumb start");
    let (id, step) = server.plumb_start(&node, req);
    assert!(matches!(step, apex_server::PlumbStep::AskTool { .. }), "{step:?}");
    let props = match server.plumb_failed(&node, id, "timed out".into()) {
        // a tool that never answered decides nothing: the word does not
        // fall through to apex's own Get, which would reload the window
        // from a file that is not there
        apex_server::PlumbStep::Refused { props, why } if why.contains("no rule") => props,
        other => panic!("{other:?}"),
    };
    perform(&mut node, &mut log, props);
    assert_eq!(body_text(&node, w), "generated\n");
    assert!(errors_text(&node).contains("Get: no rule takes it here"), "{}", errors_text(&node));
    assert_eq!(exec_status(&node, w), ExecStatus::Failed("Get: no rule".into()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn shell_commands_and_pipes() {
    let (mut log, mut node, col, mut server, mut rx) = session();
    let w = node.new_window(&mut log, col, "scratch", "b\na\nc\n").unwrap();
    // an unknown word runs in the shell; what it prints goes to the
    // output window, under the command, and none of it to the errors
    node.exec(&mut log, ExecCtx::Window(w), "echo hello-apex").unwrap();
    poll(&mut server, &mut log, &mut node);
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| output_text(n).contains("hello-apex\n")));
    assert_eq!(output_text(&node), "% echo hello-apex\nhello-apex\n");
    assert!(errors_text(&node).is_empty(), "{}", errors_text(&node));
    // what a command complains of, and how it ended, are the errors
    // window's; its run in the output window says that it failed
    node.exec(&mut log, ExecCtx::Window(w), "sh -c 'echo to-out; echo to-err >&2; exit 3'").unwrap();
    poll(&mut server, &mut log, &mut node);
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| output_text(n).contains("to-out\n") && errors_text(n).contains("to-err\n")), "{:?} {:?}", output_text(&node), errors_text(&node));
    // (the command's own line, over its run, has both words in it)
    assert!(!output_text(&node).contains("\nto-err\n") && !errors_text(&node).contains("to-out"));
    assert!(errors_text(&node).contains("sh: exit 3\n"), "{}", errors_text(&node));
    let runs = node.state.buffers.values().find(|b| b.kind == WinKind::Output).and_then(|b| b.outline.clone()).unwrap().items;
    assert_eq!(runs.iter().map(|r| r.exit).collect::<Vec<_>>(), [Some(0), Some(3)]);
    // a command that prints nothing has no run there
    node.exec(&mut log, ExecCtx::Window(w), "true").unwrap();
    poll(&mut server, &mut log, &mut node);
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| exec_status(n, w) == ExecStatus::Done));
    assert!(!output_text(&node).contains("% true"));
    assert_eq!(exec_status(&node, w), ExecStatus::Done);
    // |sort replaces the selection with sorted input
    let v = ViewId::Body(w);
    node.select(&mut log, v, 0, 6).unwrap();
    node.exec(&mut log, ExecCtx::Window(w), "|sort").unwrap();
    poll(&mut server, &mut log, &mut node);
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| body_text(n, w) == "a\nb\nc\n"));
    // <cmd inserts output at the selection
    node.select(&mut log, v, 0, 0).unwrap();
    node.exec(&mut log, ExecCtx::Window(w), "<echo top").unwrap();
    poll(&mut server, &mut log, &mut node);
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| body_text(n, w) == "top\na\nb\nc\n"));
    // a follower replaying the log agrees with everything that happened
    let mut f = Node::new(AttachmentId(77));
    f.catch_up(&log).unwrap();
    assert_eq!(f.state.hash(), node.state.hash());
}

fn tempdir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("apex-server-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn dirty(node: &Node, w: WindowId) -> bool {
    node.state.buffer(node.state.window(w).unwrap().body_buffer().unwrap()).unwrap().dirty()
}

#[test]
fn edit_shell_commands_run_on_the_server_in_program_order() {
    let (mut log, mut node, col, mut server, mut rx) = session();
    let dir = tempdir("edit-pipes");
    std::fs::write(dir.join("f.txt"), "line one\nline two\nline three\n").unwrap();
    let w = open(&server, &mut log, &mut node, col, &dir, "f.txt");
    let v = ViewId::Body(w);
    node.select(&mut log, v, 9, 17).unwrap();
    node.insert(&mut log, v, "line TWO changed").unwrap();
    // acme's idiom: the unsaved changes, as diff sees them
    assert!(matches!(node.exec(&mut log, ExecCtx::Window(w), "Edit ,>diff $% -").unwrap(), Executed::Deferred(_)));
    poll(&mut server, &mut log, &mut node);
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| output_text(n).contains("diff: exit 1")), "{}", output_text(&node));
    // (what the program printed, and what the commands it ran said, are
    // its answer: the output window's)
    let e = output_text(&node);
    assert!(e.contains("2c2\n< line two\n---\n> line TWO changed\n"), "{e}");
    assert_eq!(exec_status(&node, w), ExecStatus::Done);
    assert_eq!(body_text(&node, w), "line one\nline TWO changed\nline three\n");
    // | replaces the range with the output, given it
    node.exec(&mut log, ExecCtx::Window(w), "Edit ,|sort").unwrap();
    poll(&mut server, &mut log, &mut node);
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| body_text(n, w) == "line TWO changed\nline one\nline three\n"), "{}", body_text(&node, w));
    // text edits and commands, in the program's order, as one undo step
    let s = node.new_window(&mut log, col, "scratch", "b\na\nc\nd\n").unwrap();
    node.exec(&mut log, ExecCtx::Window(s), "Edit 1c/z\\n/\n2<echo Q\n3,4|tr a-z A-Z").unwrap();
    poll(&mut server, &mut log, &mut node);
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| body_text(n, s) == "z\nQ\nC\nD\n"), "{}", body_text(&node, s));
    node.undo(&mut log, ViewId::Body(s)).unwrap();
    assert_eq!(body_text(&node, s), "b\na\nc\nd\n");
    // a program with only text commands is still the leader's, done at once
    assert!(matches!(node.exec(&mut log, ExecCtx::Window(s), "Edit ,x/c/ c/bar/").unwrap(), Executed::Done(_)));
    assert_eq!(body_text(&node, s), "b\na\nbar\nd\n");
    // a mark set by a program the server runs comes back with its
    // changes: set in the text it ran over, and moved by them
    let mark = |n: &Node, name: &str| n.state.buffer(n.state.window(s).unwrap().body_buffer().unwrap()).unwrap().mark(name).map(|m| (m.q0, m.q1));
    node.exec(&mut log, ExecCtx::Window(s), "Edit 3 k third\n1,1|tr b B | sed s/B/BB/").unwrap();
    poll(&mut server, &mut log, &mut node);
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| body_text(n, s) == "BB\na\nbar\nd\n"), "{}", body_text(&node, s));
    assert_eq!(mark(&node, "third"), Some((5, 9)));
    // and one from a program that changes nothing
    node.exec(&mut log, ExecCtx::Window(s), "Edit 2 k second\n,>true").unwrap();
    poll(&mut server, &mut log, &mut node);
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| mark(n, "second").is_some()));
    assert_eq!(mark(&node, "second"), Some((3, 5)));
    node.undo(&mut log, ViewId::Body(s)).unwrap();
    assert_eq!(body_text(&node, s), "b\na\nbar\nd\n");
    assert_eq!(mark(&node, "third"), Some((4, 8)));
    // an error stops the program and nothing of it is applied
    node.exec(&mut log, ExecCtx::Window(s), "Edit ,x/a/ c/A/\nr /nonexistent/file").unwrap();
    poll(&mut server, &mut log, &mut node);
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| exec_status(n, s) != ExecStatus::Pending));
    assert!(matches!(exec_status(&node, s), ExecStatus::Failed(_)));
    let all: String = node.state.buffers.values().filter(|b| b.kind == WinKind::Errors).map(|b| b.text.to_string()).collect();
    assert!(all.contains("can't open /nonexistent/file"), "{all}");
    assert_eq!(body_text(&node, s), "b\na\nbar\nd\n");
    // u is the leader's history, which the server cannot reach: refused
    // before anything runs
    node.exec(&mut log, ExecCtx::Window(s), "Edit ,c/x/\nu\n,>touch made").unwrap();
    poll(&mut server, &mut log, &mut node);
    assert!(matches!(exec_status(&node, s), ExecStatus::Failed(_)));
    assert_eq!(body_text(&node, s), "b\na\nbar\nd\n");
    // a follower replaying the log agrees with everything that happened
    let mut f = Node::new(AttachmentId(77));
    f.catch_up(&log).unwrap();
    assert_eq!(f.state.hash(), node.state.hash());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn edit_file_commands_read_write_and_name_the_file() {
    let (mut log, mut node, col, mut server, mut rx) = session();
    let dir = tempdir("edit-files");
    let path = dir.join("f.txt");
    std::fs::write(&path, "one\n").unwrap();
    std::fs::write(dir.join("g.txt"), "gee\n").unwrap();
    let w = open(&server, &mut log, &mut node, col, &dir, "f.txt");
    let v = ViewId::Body(w);
    let run = |log: &mut Log, node: &mut Node, server: &mut Server, rx: &mut UnboundedReceiver<ServerEvent>, prog: &str| {
        let n = node.state.window(w).unwrap().execs.len();
        node.exec(log, ExecCtx::Window(w), &format!("Edit {prog}")).unwrap();
        poll(server, log, node);
        assert!(pump_until(log, node, server, rx, |nd| nd.state.window(w).unwrap().execs.len() > n && exec_status(nd, w) != ExecStatus::Pending), "{prog}");
        assert_eq!(exec_status(node, w), ExecStatus::Done, "{prog}: {}", errors_text(node));
    };
    // w: all of it to its own file, which leaves it clean
    node.select(&mut log, v, 0, 0).unwrap();
    node.insert(&mut log, v, "zero\n").unwrap();
    assert!(dirty(&node, w));
    run(&mut log, &mut node, &mut server, &mut rx, "w");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "zero\none\n");
    assert!(!dirty(&node, w));
    // w elsewhere, relative to the window's directory
    run(&mut log, &mut node, &mut server, &mut rx, "2w h.txt");
    assert_eq!(std::fs::read_to_string(dir.join("h.txt")).unwrap(), "one\n");
    assert!(!dirty(&node, w));
    // r: the range replaced with the file
    run(&mut log, &mut node, &mut server, &mut rx, "2r g.txt");
    assert_eq!(body_text(&node, w), "zero\ngee\n");
    assert!(dirty(&node, w));
    // e of a modified window warns once, as Get does, then loads
    node.exec(&mut log, ExecCtx::Window(w), "Edit e").unwrap();
    assert!(errors_text(&node).contains("f.txt modified"), "{}", errors_text(&node));
    assert_eq!(body_text(&node, w), "zero\ngee\n");
    run(&mut log, &mut node, &mut server, &mut rx, "e");
    assert_eq!(body_text(&node, w), "zero\none\n");
    assert!(!dirty(&node, w));
    // f: renamed, so changed, and said so
    run(&mut log, &mut node, &mut server, &mut rx, "f new.txt");
    let new = dir.join("new.txt").to_string_lossy().to_string();
    assert_eq!(node.window_path(w), new);
    assert!(dirty(&node, w));
    assert!(output_text(&node).contains(&format!("'+. {new}\n")), "{}", output_text(&node));
    // B opens a window on each file named
    run(&mut log, &mut node, &mut server, &mut rx, "B g.txt");
    let g = dir.join("g.txt").to_string_lossy().to_string();
    let gw = node.state.windows.keys().copied().find(|x| node.window_path(*x) == g).expect("a window on g.txt");
    assert_eq!(body_text(&node, gw), "gee\n");
    // D closes them
    run(&mut log, &mut node, &mut server, &mut rx, "D g.txt");
    assert!(node.state.window(gw).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn newterm_runs_a_shell() {
    let (mut log, mut node, _col, mut server, mut rx) = session();
    node.exec(&mut log, ExecCtx::Top, "Newterm").unwrap();
    poll(&mut server, &mut log, &mut node);
    let w = node
        .state
        .windows
        .values()
        .find(|w| matches!(w.body, Body::Term(_)))
        .map(|w| w.id)
        .expect("terminal window");
    let Body::Term(t) = node.state.window(w).unwrap().body else { unreachable!() };
    assert!(node.state.terms.contains_key(&t));
    // the server sees the window (a client does this after every command)
    server.close_orphan_terms(&mut log, &node);
    assert!(node.state.terms.contains_key(&t));
    prompt(&mut log, &mut node, &mut server, &mut rx, t);
    // its shell is one of the session's processes, run from its window
    node.catch_up(&log).unwrap();
    let shell = node.state.meta.procs.iter().find(|p| p.kind == ProcKind::Term).cloned().expect("the shell's record");
    assert!(shell.running() && shell.origin == ExecCtx::Window(w) && shell.pid > 0, "{shell:?}");
    // type a command into the shell and see its output in the grid
    for c in "echo apex-term-$((6*7))\r".chars() {
        server.term_key(&mut log, t, &apex_server::TermKey { key: c.to_string(), text: Some(c.to_string()), shift: false, control: false, alt: false });
    }
    let grid_text = |n: &Node| {
        n.state.terms.get(&t).map(|t| t.grid.iter().map(|r| r.iter().map(|c| c.ch).collect::<String>()).collect::<Vec<_>>().join("\n")).unwrap_or_default()
    };
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| grid_text(n).contains("apex-term-42")), "grid:\n{}", grid_text(&node));
    // Del closes the window; the server drops the terminal
    node.exec(&mut log, ExecCtx::Window(w), "Del").unwrap();
    server.close_orphan_terms(&mut log, &node);
    assert!(!node.state.windows.contains_key(&w));
    node.catch_up(&log).unwrap();
    assert!(!node.state.terms.contains_key(&t));
    // and its shell, hung up, has ended
    let ended = node.state.meta.procs.iter().find(|p| p.id == shell.id).and_then(|p| p.exit.clone());
    assert_eq!(ended.map(|e| e.0), Some("hangup".to_string()));
}

#[test]
fn kill_ends_a_running_command() {
    let (mut log, mut node, col, mut server, mut rx) = session();
    let w = node.new_window(&mut log, col, "scratch", "").unwrap();
    let t0 = Instant::now();
    node.exec(&mut log, ExecCtx::Window(w), "sleep 30").unwrap();
    poll(&mut server, &mut log, &mut node);
    std::thread::sleep(Duration::from_millis(200));
    node.exec(&mut log, ExecCtx::Window(w), "Kill sleep").unwrap();
    poll(&mut server, &mut log, &mut node);
    // the sleep's exec completes long before 30 s
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| {
        n.state.window(w).unwrap().execs.values().next().map(|e| e.status != ExecStatus::Pending).unwrap_or(false)
    }));
    assert!(t0.elapsed() < Duration::from_secs(10));
}

#[test]
fn running_commands_are_the_sessions_processes() {
    let (mut log, mut node, col, mut server, mut rx) = session();
    let top = node.state.layout.top.unwrap();
    let top_text = |n: &Node| n.state.buffer(top).unwrap().text.to_string();
    let running = |n: &Node, name: &str| n.state.meta.procs.iter().find(|p| p.name == name && p.running()).cloned();
    let ended = |n: &Node, name: &str| n.state.meta.procs.iter().find(|p| p.name == name && !p.running()).cloned();
    let w = node.new_window(&mut log, col, "scratch", "").unwrap();
    node.exec(&mut log, ExecCtx::Window(w), "sleep 30").unwrap();
    poll(&mut server, &mut log, &mut node);
    // acme's waitthread: the name, without directory; where it came from
    // and where its output goes
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| running(n, "sleep").is_some()));
    let sleep = running(&node, "sleep").unwrap();
    assert_eq!((sleep.cmd.as_str(), sleep.origin, sleep.kind), ("sleep 30", ExecCtx::Window(w), ProcKind::Command));
    assert!(matches!(sleep.out, ProcOut::Output { .. }), "{:?}", sleep.out);
    assert!(sleep.pid > 0);
    node.exec(&mut log, ExecCtx::Window(w), "false").unwrap();
    poll(&mut server, &mut log, &mut node);
    // false exits 1: it ends, remembered with its status, and the exit is
    // reported
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| ended(n, "false").is_some()));
    assert_eq!(ended(&node, "false").unwrap().exit.unwrap().0, "1");
    assert!(errors_text(&node).contains("false: exit 1"), "{:?}", errors_text(&node));
    assert!(running(&node, "sleep").is_some());
    // Kill by its pid, as the UI's pills do
    node.exec(&mut log, ExecCtx::Top, &format!("Kill {}", sleep.pid)).unwrap();
    poll(&mut server, &mut log, &mut node);
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| ended(n, "sleep").is_some()));
    // under sh the sleep itself dies of the signal; under rc, rc reports
    // the death and exits 1, as plan9port's does
    assert!(!ended(&node, "sleep").unwrap().exit.unwrap().0.is_empty());
    assert!(errors_text(&node).contains("sleep: exit "), "{:?}", errors_text(&node));
    // and the top row is the user's, untouched
    assert!(top_text(&node).starts_with("Newcol"), "{:?}", top_text(&node));
}

#[test]
fn commands_run_in_rc_with_acmes_environment() {
    let (mut log, mut node, col, mut server, mut rx) = session();
    let w = node.new_window(&mut log, col, "/tmp/some/file.txt", "").unwrap();
    // acme's runproc: $winid, $% and $samfile name the window and its file
    node.exec(&mut log, ExecCtx::Window(w), "echo id=$winid file=$% same=$samfile").unwrap();
    poll(&mut server, &mut log, &mut node);
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| output_text(n).contains("same=/tmp/some/file.txt")), "{}", output_text(&node));
    let e = output_text(&node);
    assert!(e.contains(&format!("id={}", w.0)) && e.contains("file=/tmp/some/file.txt"), "{e}");
    // and the shell is rc: its syntax, not sh's
    let shell = apex_server::command_shell();
    if shell.ends_with("rc") {
        node.exec(&mut log, ExecCtx::Window(w), "for(i in a b) echo rc-$i").unwrap();
        poll(&mut server, &mut log, &mut node);
        assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| output_text(n).contains("rc-b")), "{}", output_text(&node));
    } else {
        eprintln!("no rc built (target/rc-host/bin/rc): commands fell back to {shell}");
    }
}

#[test]
fn terminal_selection_follows_the_scrollback_and_keys_scroll_to_the_bottom() {
    let (mut log, mut node, _col, mut server, mut rx) = session();
    node.exec(&mut log, ExecCtx::Top, "Newterm").unwrap();
    poll(&mut server, &mut log, &mut node);
    let t = node.state.terms.keys().next().copied().expect("terminal");
    prompt(&mut log, &mut node, &mut server, &mut rx, t);
    server.close_orphan_terms(&mut log, &node);
    let key = |server: &mut Server, log: &mut Log, c: char| {
        server.term_key(log, t, &apex_server::TermKey { key: c.to_string(), text: Some(c.to_string()), shift: false, control: false, alt: false });
    };
    for c in "for i in $(seq 1 100); do echo line-$i; done\r".chars() {
        key(&mut server, &mut log, c);
    }
    let rows = |n: &Node| n.state.terms.get(&t).map(|t| t.grid.iter().map(|r| r.iter().map(|c| c.ch).collect::<String>().trim_end().to_string()).collect::<Vec<_>>()).unwrap_or_default();
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| rows(n).iter().any(|r| r == "line-100")), "grid:\n{}", rows(&node).join("\n"));
    let bottom = node.state.terms[&t].top;
    assert!(bottom > 0, "the output scrolled into history");
    // scroll back: the viewport's first line moves up in the history
    server.term_scroll(&mut log, t, -20);
    node.catch_up(&log).unwrap();
    let top = node.state.terms[&t].top;
    assert_eq!(top, bottom - 20);
    // a selection is addressed by history line, so it names the same text
    // wherever the viewport is
    let shown = rows(&node);
    let r = shown.iter().position(|r| r.starts_with("line-")).expect("a line in view");
    let n: u64 = shown[r][5..].parse().unwrap();
    let line = top + r as u64;
    let Some(Proposal::Snarf { text }) = server.term_text(t, (0, line), (0, line + 2)) else { panic!("no text") };
    assert_eq!(text, format!("line-{n}\nline-{}\n", n + 1), "through the line end, as in a body");
    let Some(Proposal::Snarf { text }) = server.term_text(t, (5, line), (7, line)) else { panic!("no text") };
    assert_eq!(text, shown[r][5..7]);
    assert!(server.term_text(t, (3, line), (3, line)).is_none());
    // typing brings the live screen back
    key(&mut server, &mut log, 'x');
    node.catch_up(&log).unwrap();
    assert_eq!(node.state.terms[&t].top, bottom);
}

#[test]
fn terminal_labels_name_the_window_and_its_shell_knows_the_session() {
    let (mut log, mut node, _col, mut server, mut rx) = session();
    server.env = vec![("apexsession".into(), "main".into())];
    node.exec(&mut log, ExecCtx::Top, "Newterm").unwrap();
    poll(&mut server, &mut log, &mut node);
    let w = node.state.windows.values().find(|w| matches!(w.body, Body::Term(_))).map(|w| w.id).expect("terminal window");
    let Body::Term(t) = node.state.window(w).unwrap().body else { unreachable!() };
    server.close_orphan_terms(&mut log, &node);
    let path = |n: &Node| n.window_path(w);
    let label = |n: &Node| n.window_label(w).unwrap_or_default();
    // win's naming: the directory, the host its label
    let host = apex_server::term::sysname();
    assert_eq!(label(&node), host);
    assert!(path(&node).ends_with('/'), "{}", path(&node));
    prompt(&mut log, &mut node, &mut server, &mut rx, t);
    let type_ = |server: &mut Server, log: &mut Log, s: &str| {
        for c in s.chars() {
            server.term_key(log, t, &apex_server::TermKey { key: c.to_string(), text: Some(c.to_string()), shift: false, control: false, alt: false });
        }
    };
    let rows = |n: &Node| n.state.terms.get(&t).map(|t| t.grid.iter().map(|r| r.iter().map(|c| c.ch).collect::<String>()).collect::<Vec<_>>().join("\n")).unwrap_or_default();
    // the shell's environment: the session, and a truecolor xterm
    type_(&mut server, &mut log, "echo s=$apexsession c=$COLORTERM t=$TERM w=$winid\r");
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| rows(n).contains(&format!("s=main c=truecolor t=xterm-256color w={}", w.0))), "grid:\n{}", rows(&node));
    // the rule: the path is OSC 7's directory, the label the title. A
    // label (plan9port's) alone is a title, the path where the terminal
    // started until a directory is reported
    let base = std::env::temp_dir().join(format!("apex-label-{}", std::process::id()));
    let (a, b) = (base.join("a"), base.join("b"));
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    type_(&mut server, &mut log, "printf '\\033];x\\007'\r");
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| label(n) == "x"), "label: {}", label(&node));
    // OSC 7 reports the directory: the path; B2/B3 resolve there
    let slashed = |d: &std::path::Path| format!("{}/", d.display());
    type_(&mut server, &mut log, &format!("printf '\\033]7;file://somehost{}\\007'\r", a.display()));
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| path(n) == slashed(&a)), "path: {}", path(&node));
    assert_eq!(label(&node), "x");
    assert_eq!(server.dir_of(&node, ExecCtx::Window(w)), a);
    // another directory: the path follows, the label stays
    type_(&mut server, &mut log, &format!("printf '\\033]7;file://somehost{}\\007'\r", b.display()));
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| path(n) == slashed(&b)), "path: {}", path(&node));
    assert_eq!(server.dir_of(&node, ExecCtx::Window(w)), b);
    // an xterm title is the label; once OSC 7 has spoken, nothing else is the path
    type_(&mut server, &mut log, "printf '\\033]2;hello\\007'\r");
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| label(n) == "hello"), "label: {}", label(&node));
    type_(&mut server, &mut log, "printf '\\033]2;~/src\\007'\r");
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| label(n) == "~/src"), "label: {}", label(&node));
    assert_eq!(path(&node), slashed(&b));
    assert_eq!(server.dir_of(&node, ExecCtx::Window(w)), b);
    // a title of a program's own making (a coding agent writes its state
    // into one, over and over), blanks and bar and all, is the label as
    // it is; the tag, the user's words, is untouched by it
    let tag = |n: &Node| n.state.buffer(n.state.window(w).unwrap().tag).unwrap().text.to_string();
    let before = tag(&node);
    for i in 0..3 {
        type_(&mut server, &mut log, &format!("printf '\\033]2;renaming...{i} | proj\\007'\r"));
        assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| label(n) == format!("renaming...{i} | proj")), "label: {}", label(&node));
        assert_eq!(tag(&node), before);
    }
    // the labels never reached the screen
    assert!(!rows(&node).contains("\u{1b}"));
    // the shell's exit is still noticed
    type_(&mut server, &mut log, "exit\r");
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| n.state.terms.get(&t).is_some_and(|t| t.exit.is_some())), "exit noticed");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_rules_verb_shows_in_the_tag_and_b2_runs_it() {
    let (mut log, mut node, col, mut server, mut rx) = session();
    server.install_default_rules(&mut log);
    node.catch_up(&log).unwrap();
    let dir = std::env::temp_dir().join(format!("apex-verb-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let md = dir.join("notes.md");
    std::fs::write(&md, "# hi\n").unwrap();
    // a rule offering Preview on .md files, run as a command
    let rule = PlumbRule { says: Vec::new(), start: None, lens: None,
        verb: "Preview".into(),
        owner: None,
        unlisted: false,
        tag: false,
        text: None,
        file: Some(r"\.md$".into()),
        kind: Some(WinKind::File),
        isfile: None,
        isdir: None,
        action: RuleAction::Run("echo previewing $file".into()),
        win: None, to: None,
    };
    let (_, e) = log.install_rule(SERVER, 0, rule);
    node.state.apply(Shard::Meta, &e).unwrap();
    let p = server.open_file(col, None, &dir, "notes.md", None).unwrap();
    let w = perform(&mut node, &mut log, vec![p]).expect("window");
    // the verb is offered in the window's tools menu (B4), not its tag
    // (Outline, every window's, aside)
    let verbs = |n: &Node, w: WindowId| apex_core::plumb::verbs_for(&n.state.meta.rules, &n.window_path(w), n.window_kind(w), Some(w.into()), apex_core::plumb::Said::none()).into_iter().filter(|v| v != "Outline").collect::<Vec<_>>();
    assert_eq!(verbs(&node, w), vec!["Preview"]);
    assert!(!node.window_verbs(w).contains(&"Preview"), "{:?}", node.window_verbs(w));
    // a .txt window does not offer it
    std::fs::write(dir.join("a.txt"), "x\n").unwrap();
    let p = server.open_file(col, None, &dir, "a.txt", None).unwrap();
    let w2 = perform(&mut node, &mut log, vec![p]).expect("window");
    assert!(verbs(&node, w2).is_empty());
    // B2 Preview: the rule runs the command, output in +Errors
    node.exec(&mut log, ExecCtx::Window(w), "Preview").unwrap();
    poll(&mut server, &mut log, &mut node);
    for req in server.take_plumb_starts() {
        let (_, step) = server.plumb_start(&node, req);
        assert!(matches!(step, apex_server::PlumbStep::Done(_)), "{step:?}");
    }
    let errors = |n: &Node| n.state.windows.keys().find(|w| n.window_kind(**w) == WinKind::Errors).and_then(|w| n.state.window(*w).ok()).and_then(|x| x.body_buffer()).and_then(|b| n.state.buffer(b).ok()).map(|b| b.text.to_string()).unwrap_or_default();
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| errors(n).contains(&format!("previewing {}", md.display()))), "errors:\n{}", errors(&node));
    // acme's expand: nothing takes `s.pchr` (no such file), so the word is tried
    let word = ("pchr".to_string(), Span { buffer: BufferId(0), q0: 2, q1: 6 });
    let req = apex_server::PlumbReq { ctx: ExecCtx::Window(w), text: "s.pchr".into(), dir: None, verb: "plumb".into(), edit_only: false, dry: true, exec: None, at: None, sel: None, alt: Some(word), reverse: false, word: None };
    let (_, step) = server.plumb_start(&node, req);
    match step {
        apex_server::PlumbStep::Trace(lines) => {
            assert!(lines.iter().any(|l| l.contains("as the word \"pchr\"")), "{lines:?}");
            assert!(lines.last().is_some_and(|l| l.contains("Look")), "{lines:?}");
        }
        other => panic!("{other:?}"),
    }
    // the default rules: B3 on name:line opens the file at the line
    let req = apex_server::PlumbReq { ctx: ExecCtx::Window(w), text: "a.txt:1".into(), dir: None, verb: "plumb".into(), edit_only: false, dry: true, exec: None, at: None, sel: None, alt: None, reverse: false, word: None };
    let (_, step) = server.plumb_start(&node, req);
    match step {
        apex_server::PlumbStep::Trace(lines) => assert!(lines.iter().any(|l| l.contains("would open a.txt:1")), "{lines:?}"),
        other => panic!("{other:?}"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn newterm_with_a_command_runs_it_instead_of_a_shell() {
    let (mut log, mut node, _col, mut server, mut rx) = session();
    node.exec(&mut log, ExecCtx::Top, "Newterm printf 'ran %s\\n' here").unwrap();
    poll(&mut server, &mut log, &mut node);
    let w = node.state.windows.values().find(|w| matches!(w.body, Body::Term(_))).map(|w| w.id).expect("terminal window");
    assert_eq!(node.window_label(w).as_deref(), Some("printf"));
    // live while it runs
    assert!(node.window_live(w));
    let Body::Term(t) = node.state.window(w).unwrap().body else { unreachable!() };
    server.close_orphan_terms(&mut log, &node);
    let rows = |n: &Node| n.state.terms.get(&t).map(|t| t.grid.iter().map(|r| r.iter().map(|c| c.ch).collect::<String>()).collect::<Vec<_>>().join("\n")).unwrap_or_default();
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| rows(n).contains("ran here")), "grid:\n{}", rows(&node));
    // and it is done when the command is: no longer live
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| n.state.terms.get(&t).is_some_and(|t| t.exit.is_some())), "exit noticed");
    assert!(!node.window_live(w));
}

/// A program saying what it is doing (OSC 7501): its records in the
/// terminal's state, its window at work while it is (as far along as it
/// says), a notification when it waits on the user or is done, its
/// window's status what the most pressing record says, and what was at
/// work gone with the program, what was done not.
#[test]
fn a_program_in_a_terminal_says_what_it_is_doing() {
    let (mut log, mut node, _col, mut server, mut rx) = session();
    let m = |s: &str| {
        use std::fmt::Write;
        let b = s.as_bytes();
        let mut out = String::new();
        const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        for c in b.chunks(3) {
            let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
            for i in 0..=c.len() {
                let _ = write!(out, "{}", A[(n >> (18 - 6 * i)) as usize & 63] as char);
            }
        }
        out
    };
    let say = |pairs: &str| format!("printf '\\033]7501;{pairs}\\033\\\\'");
    let script = format!(
        "{}; sleep 1; {}; sleep 1; {}; sleep 1",
        say(&format!("state=working:app=brew:progress=40:msg={}", m("Installing"))),
        say(&format!("state=blocked:kind=auth:app=brew:msg={}", m("Password"))),
        say("state=done:app=brew"),
    );
    node.exec(&mut log, ExecCtx::Top, &format!("Newterm sh -c \"{script}\"")).unwrap();
    poll(&mut server, &mut log, &mut node);
    let w = node.state.windows.values().find(|w| matches!(w.body, Body::Term(_))).map(|w| w.id).expect("terminal window");
    let Body::Term(t) = node.state.window(w).unwrap().body else { unreachable!() };
    server.close_orphan_terms(&mut log, &node);
    let records = |n: &Node| n.state.terms.get(&t).map(|x| x.status.clone()).unwrap_or_default();
    use apex_core::status::{Kind, State};
    // at work, 40% along: the record, the handle, the bar
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| records(n).first().is_some_and(|r| r.state == State::Working)), "{:?}", records(&node));
    let r = &records(&node)[0];
    assert_eq!((r.app.as_deref(), r.progress, r.msg.as_deref()), (Some("brew"), Some(40), Some("Installing")));
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| n.window_working(w) && n.window_progress(w) == Some(40)));
    assert!(node.state.terms[&t].working && node.state.terms[&t].progress == Some(40));
    let status = |n: &Node| n.window_status(w).and_then(|s| s.text());
    assert_eq!(status(&node).as_deref(), Some("Installing"), "the status, the record's message");
    assert!(node.window_status(w).is_some_and(|s| s.state == State::Working && s.progress == Some(40) && s.since > 0), "its state, how far along, and when it was said");
    // waiting on the user: no longer at work, and a notification
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| records(n).first().is_some_and(|r| r.state == State::Blocked && r.kind == Some(Kind::Auth))));
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| n.window_notified(w) && !n.window_working(w)), "notified: {}", node.window_notified(w));
    assert_eq!(status(&node).as_deref(), Some("Password"));
    assert_eq!(node.window_status(w).map(|s| (s.state, s.kind)), Some((State::Blocked, Some(Kind::Auth))));
    // the user takes it: lowered, the status as it was; done is news again
    log.unnotify(w);
    node.catch_up(&log).unwrap();
    assert!(!node.window_notified(w) && node.window_status(w).is_some_and(|s| s.state == State::Blocked));
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| n.window_status(w).is_some_and(|s| s.state == State::Done)));
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| n.window_notified(w)), "done: raised again");
    // done; the program ends, and done stays (working would not have)
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| n.state.terms.get(&t).is_some_and(|x| x.exit.is_some())), "exit");
    assert_eq!(records(&node).iter().map(|r| r.state).collect::<Vec<_>>(), vec![State::Done]);
    assert_eq!(status(&node).as_deref(), Some("Done"), "no message: the state's word");
    assert!(node.window_notified(w), "done, not yet seen");
}

/// The Program Status Protocol's query is answered, as the protocol has
/// it: the same body back.
#[test]
fn a_terminal_says_it_hears_program_status() {
    let (mut log, mut node, _col, mut server, mut rx) = session();
    // (in single quotes: the shell that runs it expands nothing first)
    let script = r#"stty raw -echo; printf "\033]7501;?\033\\\\"; r=$(dd bs=1 count=9 2>/dev/null | od -An -c | tr -d " \n"); stty sane; echo "got:$r"; sleep 1"#;
    node.exec(&mut log, ExecCtx::Top, &format!("Newterm sh -c '{script}'")).unwrap();
    poll(&mut server, &mut log, &mut node);
    let w = node.state.windows.values().find(|w| matches!(w.body, Body::Term(_))).map(|w| w.id).expect("terminal window");
    let Body::Term(t) = node.state.window(w).unwrap().body else { unreachable!() };
    server.close_orphan_terms(&mut log, &node);
    let rows = |n: &Node| n.state.terms.get(&t).map(|t| t.grid.iter().map(|r| r.iter().map(|c| c.ch).collect::<String>()).collect::<Vec<_>>().join("\n")).unwrap_or_default();
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| rows(n).contains("got:")), "grid:\n{}", rows(&node));
    assert!(rows(&node).contains("got:033]7501;?033"), "grid:\n{}", rows(&node));
}

/// Look in a terminal: found in its rows by the host, which has them,
/// forwards and back from a place, wrapping round.
#[test]
fn look_in_a_terminal_finds_in_its_rows() {
    let (mut log, mut node, _col, mut server, mut rx) = session();
    node.exec(&mut log, ExecCtx::Top, "Newterm printf 'alpha\\nbeta\\ngamma beta\\n'").unwrap();
    poll(&mut server, &mut log, &mut node);
    let w = node.state.windows.values().find(|w| matches!(w.body, Body::Term(_))).map(|w| w.id).expect("terminal window");
    let Body::Term(t) = node.state.window(w).unwrap().body else { unreachable!() };
    server.close_orphan_terms(&mut log, &node);
    let rows = |n: &Node| n.state.terms.get(&t).map(|t| t.grid.iter().map(|r| r.iter().map(|c| c.ch).collect::<String>()).collect::<Vec<_>>().join("\n")).unwrap_or_default();
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| rows(n).contains("gamma beta")), "grid:\n{}", rows(&node));
    // the history line a row starting with `word` is
    let line = |n: &Node, word: &str| {
        let x = &n.state.terms[&t];
        x.top + x.grid.iter().position(|r| r.iter().map(|c| c.ch).collect::<String>().starts_with(word)).unwrap() as u64
    };
    let (b, g) = (line(&node, "beta"), line(&node, "gamma"));
    // from the start: the first; from past it: the second, in its row
    assert_eq!(server.term_find(&mut log, t, "beta", (0, 0), false), Some(((0, b), (4, b))));
    assert_eq!(server.term_find(&mut log, t, "beta", (1, b), false), Some(((6, g), (10, g))));
    // back from the second: the first; and round from the end
    assert_eq!(server.term_find(&mut log, t, "beta", (6, g), true), Some(((0, b), (4, b))));
    assert_eq!(server.term_find(&mut log, t, "beta", (0, b), true), Some(((6, g), (10, g))));
    assert_eq!(server.term_find(&mut log, t, "delta", (0, 0), false), None);
}

/// A terminal is a buffer that refuses writes: its text, scrollback and
/// screen, is read whole, by lines and by pattern, where it is; a
/// program that would change it is refused, and nothing is changed.
#[test]
fn a_terminal_is_read_as_a_buffer_and_refuses_writes() {
    let (mut log, mut node, _col, mut server, mut rx) = session();
    // forty lines on a screen of fewer, so some are scrollback; a long
    // one, which wraps; blanks at a line's end; then it waits
    let long = "w".repeat(300);
    let script = format!("i=1; while [ $i -le 40 ]; do echo line$i; i=$((i+1)); done; echo {long}; echo \"alpha   \"; echo beta; echo gamma beta; sleep 30");
    node.exec(&mut log, ExecCtx::Top, &format!("Newterm sh -c '{script}'")).unwrap();
    poll(&mut server, &mut log, &mut node);
    let w = node.state.windows.values().find(|w| matches!(w.body, Body::Term(_))).map(|w| w.id).expect("terminal window");
    let Body::Term(t) = node.state.window(w).unwrap().body else { unreachable!() };
    server.close_orphan_terms(&mut log, &node);
    server.term_resize(&mut log, t, 80, 10);
    let rows = |n: &Node| n.state.terms.get(&t).map(|t| t.grid.iter().map(|r| r.iter().map(|c| c.ch).collect::<String>()).collect::<Vec<_>>().join("\n")).unwrap_or_default();
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| rows(n).contains("gamma beta")), "grid:\n{}", rows(&node));
    assert!(node.state.terms[&t].top > 0, "some of it is scrollback");

    // whole: the scrollback then the screen, a line a line, the wrapped
    // one joined, no blanks at a line's end and no blank lines after
    let want: String = (1..=40).map(|i| format!("line{i}\n")).chain([format!("{long}\n"), "alpha\nbeta\ngamma beta\n".to_string()]).collect();
    assert_eq!(server.term(t).unwrap().body(), want);
    assert_eq!(server.term_edit(&node, w, ",p", None).as_deref(), Ok(want.as_str()));
    // by line, counted from the top of the scrollback; by range; from the end
    assert_eq!(server.term_edit(&node, w, "3p", None).as_deref(), Ok("line3\n"));
    assert_eq!(server.term_edit(&node, w, "39,41p", None), Ok(format!("line39\nline40\n{long}\n")));
    assert_eq!(server.term_edit(&node, w, "$-2,$p", None).as_deref(), Ok("beta\ngamma beta\n"));
    // by pattern: dot is the end, so forwards wraps to the first and
    // backwards finds the last
    assert_eq!(server.term_edit(&node, w, "/beta/p", None).as_deref(), Ok("beta"));
    assert_eq!(server.term_edit(&node, w, "-/line[0-9]+/p", None).as_deref(), Ok("line40"));
    assert_eq!(server.term_edit(&node, w, "/alpha/+p", None).as_deref(), Ok("beta\n"));
    // the loops that only print, and =, which names it as a reference does
    assert_eq!(server.term_edit(&node, w, ",x/line[0-9]*0\\n/ p", None).as_deref(), Ok("line10\nline20\nline30\nline40\n"));
    assert_eq!(server.term_edit(&node, w, ",x/beta/ =#", None), Ok(format!("%{0}:#{1},#{2}\n%{0}:#{3},#{4}\n", w.0, want.find("beta").unwrap(), want.find("beta").unwrap() + 4, want.rfind("beta").unwrap(), want.rfind("beta").unwrap() + 4)));
    assert_eq!(server.term_edit(&node, w, "2=", None), Ok(format!("%{}:2\n", w.0)));
    assert_eq!(server.term_edit(&node, w, "/nowhere/p", None).unwrap_err(), "no match for regexp");

    // a write, of any kind, alone or inside a loop: one error, before
    // anything runs, and the text as it was
    for program in ["1d", ",c/gone/", "$a/more/", "1,2m$", "1t$", ",s/line/LINE/g", ",x/beta/ d", ",g/alpha/ i/x/", "u", ",|sort", "1,2>cat", "<date", "w /tmp/apex-term-text", "e /etc/passwd", "D", "{\n1p\n2d\n}"] {
        assert_eq!(server.term_edit(&node, w, program, None).unwrap_err(), "Edit: a terminal is read, not written", "{program}");
    }
    assert_eq!(server.term(t).unwrap().body(), want);
    // a window that is no terminal is not read this way
    let other = node.state.windows.values().find(|x| !matches!(x.body, Body::Term(_))).map(|x| x.id);
    if let Some(o) = other {
        assert!(server.term_edit(&node, o, ",p", None).unwrap_err().ends_with("not a terminal"));
    }

    // Edit as a word in the terminal's window is the server's, and what
    // it prints goes where an Edit's printing goes; a write fails there
    assert!(matches!(node.exec(&mut log, ExecCtx::Window(w), "Edit 2,3p").unwrap(), Executed::Deferred(_)));
    poll(&mut server, &mut log, &mut node);
    assert!(errors_text(&node).contains("line2\nline3\n"), "errors: {}", errors_text(&node));
    assert_eq!(exec_status(&node, w), ExecStatus::Done);
    node.exec(&mut log, ExecCtx::Window(w), "Edit ,d").unwrap();
    poll(&mut server, &mut log, &mut node);
    assert!(errors_text(&node).contains("Edit: a terminal is read, not written"), "errors: {}", errors_text(&node));
    assert!(matches!(exec_status(&node, w), ExecStatus::Failed(_)));
    assert_eq!(server.term(t).unwrap().body(), want);
}

/// A terminal's commands are its sections, each under the number it
/// was run as: read by `@`, named by `=@`, and gone to.
#[test]
fn a_terminals_commands_are_its_sections() {
    let (mut log, mut node, _col, mut server, mut rx) = session();
    // three commands as a shell's integration marks them (OSC 133: A the
    // prompt, B its end, C the output, D the end), then a prompt waiting
    let cmd = |line: &str, out: &str, exit: u8| format!("printf \"\\033]133;A\\007$ \\033]133;B\\007{line}\\n\\033]133;C\\007{out}\\033]133;D;{exit}\\007\"; ");
    let script = format!("{}{}{}printf \"\\033]133;A\\007$ \"; sleep 30", cmd("true", "", 0), cmd("false", "", 1), cmd("echo hi", "hi\\n", 0));
    node.exec(&mut log, ExecCtx::Top, &format!("Newterm sh -c '{script}'")).unwrap();
    poll(&mut server, &mut log, &mut node);
    let w = node.state.windows.values().find(|w| matches!(w.body, Body::Term(_))).map(|w| w.id).expect("terminal window");
    let Body::Term(t) = node.state.window(w).unwrap().body else { unreachable!() };
    server.close_orphan_terms(&mut log, &node);
    let run = |n: &Node| n.state.terms.get(&t).map(|t| t.marks.iter().filter(|m| m.end.is_some()).count()).unwrap_or(0);
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| run(n) == 3 && n.state.terms[&t].marks.len() == 4), "{:?}", node.state.terms.get(&t).map(|t| t.marks.clone()));
    let name = format!("%{}", w.0);
    assert_eq!(server.term(t).unwrap().body(), "$ true\n$ false\n$ echo hi\nhi\n$\n");
    // each command numbered as it was run; the prompt that waits is none
    assert_eq!(node.state.terms[&t].marks.iter().map(|m| (m.seq, m.cmd.as_deref())).collect::<Vec<_>>(), vec![(1, Some("true")), (2, Some("false")), (3, Some("echo hi")), (0, None)]);
    let ids: Vec<Option<String>> = apex_server::outline::of(&node, w.into(), 0).unwrap().into_iter().map(|e| e.id).collect();
    assert_eq!(ids, vec![Some("1".to_string()), Some("2".into()), Some("3".into())]);
    let edit = |server: &mut Server, program: &str, dot| server.term_edit(&node, w, program, dot);
    // a command is its prompt's line through its output; the last, to the end
    assert_eq!(edit(&mut server, "@1 p", None).as_deref(), Ok("$ true\n"));
    assert_eq!(edit(&mut server, "@2 p", None).as_deref(), Ok("$ false\n"));
    assert_eq!(edit(&mut server, "@3 p", None).as_deref(), Ok("$ echo hi\nhi\n$\n"));
    assert_eq!(edit(&mut server, "$@ p", None).as_deref(), Ok("$ echo hi\nhi\n$\n"));
    assert_eq!(edit(&mut server, "@/fal/ p", None).as_deref(), Ok("$ false\n"));
    assert_eq!(edit(&mut server, "@2,@3 x/hi\\n/ =", None), Ok(format!("{name}:3\n{name}:4\n")));
    assert_eq!(edit(&mut server, "@9 p", None).unwrap_err(), "no section @9");
    assert_eq!(edit(&mut server, "@2 d", None).unwrap_err(), "Edit: a terminal is read, not written");
    // =@ with nothing selected: the place is the end, so the last command
    assert_eq!(edit(&mut server, "=@", None), Ok(format!("{name}:@3\n")));
    // with a selection of the client's, as it says one -- (column,
    // history line): a caret in a command; a command exactly; lines; runes
    assert_eq!(edit(&mut server, "=@", Some(((3, 1), (3, 1)))), Ok(format!("{name}:@2\n")));
    assert_eq!(edit(&mut server, "=@", Some(((0, 1), (0, 2)))), Ok(format!("{name}:@2\n")));
    assert_eq!(edit(&mut server, "=@", Some(((0, 2), (0, 1)))), Ok(format!("{name}:@2\n")), "swept backwards");
    assert_eq!(edit(&mut server, "=@", Some(((0, 0), (0, 2)))), Ok(format!("{name}:1,2\n")));
    assert_eq!(edit(&mut server, "=@", Some(((2, 2), (6, 2)))), Ok(format!("{name}:#17,#21\n")));
    assert_eq!(edit(&mut server, "p", Some(((2, 2), (6, 2)))).as_deref(), Ok("echo"));
    // gone to: an address it has is shown (here on the screen already),
    // and one it has not is said
    assert_eq!(server.term_show(&node, w, "@2"), Ok(()));
    assert_eq!(server.term_show(&node, w, "@9").unwrap_err(), "@9: no section @9");
    // more commands than are kept: the numbers go on from where they were
    server.term_clear(&mut log, t);
    node.catch_up(&log).unwrap();
    assert!(node.state.terms[&t].marks.is_empty());
    assert_eq!(server.term(t).unwrap().marks.ran(), 3, "the next is the fourth, whatever was cleared");
}

/// `clear` takes the marks of what it cleared, its own too; a program
/// that has the alternate screen and clears that takes none; and what
/// runs after either is marked on its own rows.
#[test]
fn a_terminals_commands_go_with_the_screen_they_were_cleared_from() {
    let (mut log, mut node, _col, mut server, mut rx) = session();
    let cmd = |line: &str, out: &str| format!("printf \"\\033]133;A\\007$ \\033]133;B\\007{line}\\n\\033]133;C\\007{out}\\033]133;D;1\\007\"; ");
    let script = format!(
        "{}{}{}{}{}printf \"\\033]133;A\\007$ \"; sleep 30",
        cmd("one", "1\\n"),
        cmd("two", "2\\n"),
        cmd("clear", "\\033[H\\033[2J\\033[3J"),
        cmd("vi", "\\033[?1049h\\033[H\\033[2Jtext\\033[?1049l"),
        cmd("three", "3\\n")
    );
    node.exec(&mut log, ExecCtx::Top, &format!("Newterm sh -c '{script}'")).unwrap();
    poll(&mut server, &mut log, &mut node);
    let w = node.state.windows.values().find(|w| matches!(w.body, Body::Term(_))).map(|w| w.id).expect("terminal window");
    let Body::Term(t) = node.state.window(w).unwrap().body else { unreachable!() };
    server.close_orphan_terms(&mut log, &node);
    let over = |n: &Node| n.state.terms.get(&t).is_some_and(|t| t.marks.iter().any(|m| m.cmd.as_deref() == Some("three") && m.end.is_some()) && t.marks.last().is_some_and(|m| m.seq == 0));
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, over), "{:?}", node.state.terms.get(&t).map(|t| t.marks.clone()));
    assert_eq!(server.term(t).unwrap().body(), "$ vi\n$ three\n3\n$\n");
    let marks: Vec<_> = node.state.terms[&t].marks.iter().map(|m| (m.seq, m.cmd.as_deref(), m.prompt, m.output, m.end)).collect();
    assert_eq!(marks, [(4, Some("vi"), 0, Some(1), Some(1)), (5, Some("three"), 1, Some(2), Some(3)), (0, None, 3, None, None)]);
    assert_eq!(server.term_edit(&node, w, "@5 p", None).as_deref(), Ok("$ three\n3\n$\n"));
}

/// A command that printed hits is the current hit list as it ends, one
/// that printed none leaves it, and B3 on a place an earlier one
/// printed makes it that one's, at that hit.
#[test]
fn a_terminals_command_that_printed_hits_is_the_current_list() {
    let (mut log, mut node, _col, mut server, mut rx) = session();
    let cmd = |line: &str, out: &str| format!("printf \"\\033]133;A\\007$ \\033]133;B\\007{line}\\n\\033]133;C\\007{out}\\033]133;D;0\\007\"; ");
    // rows: 0 the prompt, 1-3 its output; 4, 5-6; 7, 8
    let script = format!("{}{}{}printf \"\\033]133;A\\007$ \"; sleep 30", cmd("grep one", "a.rs:1:one\\nno\\nb.rs:2:one\\n"), cmd("grep two", "x.rs:8:two\\ny.rs:9:two\\n"), cmd("date", "now\\n"));
    node.exec(&mut log, ExecCtx::Top, &format!("Newterm sh -c '{script}'")).unwrap();
    poll(&mut server, &mut log, &mut node);
    let w = node.state.windows.values().find(|w| matches!(w.body, Body::Term(_))).map(|w| w.id).expect("terminal window");
    let Body::Term(t) = node.state.window(w).unwrap().body else { unreachable!() };
    server.close_orphan_terms(&mut log, &node);
    let hits = |n: &Node| n.hits().map(|h| (h.run, h.now, h.hits.into_iter().map(|h| h.place).collect::<Vec<_>>()));
    let list = |run, now, places: [&str; 2]| Some((Some(run), now, places.map(String::from).to_vec()));
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| n.state.terms.get(&t).is_some_and(|t| t.marks.len() == 4)), "{:?}", node.state.terms.get(&t).map(|t| t.marks.clone()));
    assert_eq!(hits(&node), list(2, None, ["x.rs:8", "y.rs:9"]));
    let h = node.hits().unwrap();
    assert_eq!(h.at, w.into());
    node.hit_at(&mut log, &h, h.next.unwrap()).unwrap();
    assert_eq!(hits(&node).unwrap().1, Some(0));
    // B3 on the first command's second
    let go = server.term_hit(&mut log, &node, t, 3);
    node.catch_up(&log).unwrap();
    perform(&mut node, &mut log, go.into_iter().collect());
    assert_eq!(hits(&node), list(1, Some(1), ["a.rs:1", "b.rs:2"]));
    let h = node.hits().unwrap();
    assert_eq!((h.next, h.prev), (None, Some(0)));
    // on a prompt's line, or what printed none: nothing
    assert!(server.term_hit(&mut log, &node, t, 4).is_none() && server.term_hit(&mut log, &node, t, 8).is_none());
    assert_eq!(hits(&node), list(1, Some(1), ["a.rs:1", "b.rs:2"]));
    server.term_clear(&mut log, t);
    node.catch_up(&log).unwrap();
    assert_eq!(hits(&node), None, "gone with the history it was in");
}

/// A terminal's marks are its host's, kept by the rows they are on:
/// set by `k`, which a terminal takes though it takes no write, and by
/// `Addr` for a selection; read by name while more is printed below;
/// and lost, and said to be, once the scrollback's pruning has taken
/// their rows.
#[test]
fn a_terminals_marks_are_kept_by_their_rows_and_lost_with_them() {
    let (mut log, mut node, _col, mut server, mut rx) = session();
    let dir = std::env::temp_dir().join(format!("apex-termmark-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (g1, g2) = (dir.join("g1"), dir.join("g2"));
    let wait = |g: &std::path::Path| format!("while [ ! -e {} ]; do sleep 0.05; done", g.display());
    // three lines, then two more when let go, then more than the
    // scrollback keeps
    let script = format!("echo one; echo two words; echo three; {}; echo four; echo five; {}; seq 1 30000; echo done; sleep 30", wait(&g1), wait(&g2));
    node.exec(&mut log, ExecCtx::Top, &format!("Newterm sh -c '{script}'")).unwrap();
    poll(&mut server, &mut log, &mut node);
    let w = node.state.windows.values().find(|w| matches!(w.body, Body::Term(_))).map(|w| w.id).expect("terminal window");
    let Body::Term(t) = node.state.window(w).unwrap().body else { unreachable!() };
    server.close_orphan_terms(&mut log, &node);
    let rows = |n: &Node| n.state.terms.get(&t).map(|t| t.grid.iter().map(|r| r.iter().map(|c| c.ch).collect::<String>().trim_end().to_string()).collect::<Vec<_>>().join("\n")).unwrap_or_default();
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| rows(n).contains("three")), "grid:\n{}", rows(&node));
    let name = format!("%{}", w.0);
    let body = "one\ntwo words\nthree\n";
    assert_eq!(server.term(t).unwrap().body(), body);

    // k marks, prints nothing and changes nothing; a write is refused still
    assert_eq!(server.term_edit(&node, w, "2 k keep", None).as_deref(), Ok(""));
    assert_eq!(server.term_edit(&node, w, "/words/ k w", None).as_deref(), Ok(""));
    assert_eq!(server.term(t).unwrap().body(), body);
    assert_eq!(server.term_edit(&node, w, "'keep p", None).as_deref(), Ok("two words\n"));
    assert_eq!(server.term_edit(&node, w, "'w p", None).as_deref(), Ok("words"));
    assert_eq!(server.term_edit(&node, w, "'keep =", None), Ok(format!("{name}:2\n")));
    assert_eq!(server.term_edit(&node, w, "'keep d", None).unwrap_err(), "Edit: a terminal is read, not written");
    assert_eq!(server.term_edit(&node, w, "'nope p", None).unwrap_err(), "no mark 'nope");
    // kept as places in rows, (column, history line), with the lines they are on
    let kept: Vec<_> = server.term(t).unwrap().named.iter().map(|m| (m.name.clone(), m.p0, m.p1, m.lines.clone())).collect();
    assert_eq!(kept, vec![("keep".to_string(), (0, 1), (0, 2), "two words".to_string()), ("w".to_string(), (4, 1), (9, 1), "two words".to_string())]);

    // Addr: a selection that is no command is marked, and the mark is
    // the reference; the same selection again is the same mark
    let two = Some(((0, 1), (3, 1)));
    assert_eq!(server.term_addr(&node, w, two), Ok(format!("{name}:'m1\n")));
    assert_eq!(server.term_addr(&node, w, two), Ok(format!("{name}:'m1\n")));
    assert_eq!(server.term(t).unwrap().named.len(), 3);
    assert_eq!(server.term_edit(&node, w, "'m1 p", None).as_deref(), Ok("two"));
    // one that somebody marked by name is that mark's
    assert_eq!(server.term_addr(&node, w, Some(((4, 1), (9, 1)))), Ok(format!("{name}:'w\n")));
    // a caret is its line (there are no commands marked here), and no mark
    assert_eq!(server.term_addr(&node, w, Some(((2, 0), (2, 0)))), Ok(format!("{name}:1\n")));
    assert_eq!(server.term(t).unwrap().named.len(), 3);
    // =@ itself only prints: a selection with no mark is its range
    assert_eq!(server.term_edit(&node, w, "=@", Some(((0, 0), (2, 0)))), Ok(format!("{name}:#0,#2\n")));
    assert_eq!(server.term(t).unwrap().named.len(), 3);
    // the listing, in the text's order
    assert_eq!(server.term_edit(&node, w, "='", None), Ok(format!("{name}:'m1\ttwo\n{name}:'keep\ttwo words\n{name}:'w\twords\n")));
    // gone to as any address is
    assert_eq!(server.term_show(&node, w, "'keep"), Ok(()));
    assert_eq!(server.term_show(&node, w, "'nope").unwrap_err(), "'nope: no mark 'nope");

    // more is printed below: the marks are where they were
    std::fs::write(&g1, "").unwrap();
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| rows(n).contains("five")), "grid:\n{}", rows(&node));
    assert_eq!(server.term_edit(&node, w, "'keep p", None).as_deref(), Ok("two words\n"));
    assert_eq!(server.term_edit(&node, w, "'m1,'w p", None).as_deref(), Ok("two words"));
    assert_eq!(server.term_edit(&node, w, "'keep+1 p", None).as_deref(), Ok("three\n"));
    // taken away
    assert_eq!(server.term_edit(&node, w, "k -w", None).as_deref(), Ok(""));
    assert_eq!(server.term_edit(&node, w, "'w p", None).unwrap_err(), "no mark 'w");

    // thirty thousand lines on: the rows the marks were on are pruned,
    // and what is there now is not what was marked
    std::fs::write(&g2, "").unwrap();
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| rows(n).contains("done")), "grid:\n{}", rows(&node));
    assert!(!server.term(t).unwrap().body().contains("two words"));
    assert_eq!(server.term_edit(&node, w, "'keep p", None).unwrap_err(), "no mark 'keep");
    assert_eq!(server.term_edit(&node, w, "'m1 p", None).unwrap_err(), "no mark 'm1");
    assert_eq!(server.term_edit(&node, w, "='", None).as_deref(), Ok(""));
    // a number is not given again, though its mark is lost
    assert!(server.term_addr(&node, w, Some(((0, 3), (2, 3)))).unwrap().ends_with(":'m2\n"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_name_typed_into_the_tag_is_where_put_writes() {
    let (mut log, mut node, _col, mut server, _rx) = session();
    let dir = std::env::temp_dir().join(format!("apex-tagname-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    server.cwd = dir.clone();
    // an empty window, some text, a name typed into its tag
    node.exec(&mut log, ExecCtx::Top, "New").unwrap();
    let w = node.state.windows.keys().copied().max().expect("window");
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    node.set_content(&mut log, b, "hello\n").unwrap();
    assert_eq!(node.window_path(w), "");
    // renamed (as the path's field does, on a double-click in it)
    apex_server::perform(&mut node, &mut log, vec![Proposal::SetPath { window: w.into(), path: "notes.txt".into() }]);
    assert_eq!(node.window_path(w), "notes.txt");
    // Put writes it where the window is, and the name becomes absolute
    node.exec(&mut log, ExecCtx::Window(w), "Put").unwrap();
    poll(&mut server, &mut log, &mut node);
    let path = dir.join("notes.txt");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello\n");
    assert_eq!(node.window_path(w), path.display().to_string());
    assert!(!node.state.buffer(b).unwrap().dirty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A link followed in a page (a preview's): the page is where it went
/// from, by its window, and Back from the next page returns to it,
/// showing it, and taking no text selection there; Fwd goes back.
#[test]
fn back_and_fwd_go_between_pages() {
    let (mut log, mut node, col, _server, _rx) = session();
    let pa = perform(&mut node, &mut log, vec![Proposal::open_html(col, "/tmp/a.md", "<p>a</p>", None)]).expect("a's page");
    let src = node.new_window(&mut log, col, "/tmp/notes", "text").unwrap();
    node.seltext = Some(ViewId::Body(src));
    // the link in a's page to b.md: b's source, the jump from a's page
    let b = Loc { session: None, name: "/tmp/b.md".into(), pos: Pos::Line(3) };
    apex_server::proposal::apply(&mut node, &mut log, Proposal::Follow { loc: b, from: pa }).unwrap();
    assert_eq!(node.state.layout.nav_back.last().map(|l| l.name.clone()), Some(pa.0.to_string()), "from a's page, by its window");
    let _ = node.take_gotos();
    let pb = perform(&mut node, &mut log, vec![Proposal::open_html(col, "/tmp/b.md", "<p>b</p>", None)]).expect("b's page");
    // Back, asked in b's page: a's page shown; b's page is what Fwd returns to
    let r = apex_server::proposal::apply(&mut node, &mut log, Proposal::Nav { back: true, from: Some(pb) }).unwrap();
    assert_eq!(r, Some(pa));
    assert_eq!(node.seltext, Some(ViewId::Body(src)), "a page takes no text selection");
    assert_eq!(node.state.layout.nav_forward.last().map(|l| l.name.clone()), Some(pb.0.to_string()));
    let r = apex_server::proposal::apply(&mut node, &mut log, Proposal::Nav { back: false, from: Some(pa) }).unwrap();
    assert_eq!(r, Some(pb));
    // a's page closed: Back says so, and does not go looking for a file
    // named after its window
    node.exec(&mut log, ExecCtx::Window(pa), "Del").unwrap();
    let r = apex_server::proposal::apply(&mut node, &mut log, Proposal::Nav { back: true, from: Some(pb) });
    assert!(r.as_ref().is_err_and(|e| e.to_string().contains("closed")), "{r:?}");
    assert!(node.take_gotos().is_empty());
}

#[test]
fn jumps_stack_up_and_back_returns() {
    let (mut log, mut node, col, server, _rx) = session();
    let dir = std::env::temp_dir().join(format!("apex-nav-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    std::fs::write(dir.join("b.txt"), "x\ny\n").unwrap();
    // a.txt open, dot on line 2: the origin
    let p = server.open_file(col, None, &dir, "a.txt", None).unwrap();
    let a = perform(&mut node, &mut log, vec![p]).unwrap();
    node.select(&mut log, ViewId::Body(a), 4, 7).unwrap();
    node.seltext = Some(ViewId::Body(a));
    // a jump to b.txt:2, its window not open yet: the origin is recorded,
    // the place is left for whoever opens files
    let b_name = dir.join("b.txt").display().to_string();
    let r = apex_server::proposal::apply(&mut node, &mut log, apex_server::Proposal::Goto { loc: Loc { session: None, name: b_name.clone(), pos: Pos::Line(2) } }).unwrap();
    assert!(r.is_none());
    assert_eq!(node.state.layout.nav_back.len(), 1);
    assert_eq!(node.state.layout.nav_back[0].pos, Pos::Chars(4, 7));
    let gotos = node.take_gotos();
    assert_eq!(gotos.len(), 1);
    // opened (as the daemon or the app would), landing selects line 2
    let p = server.open_file(col, None, &dir, "b.txt", None).unwrap();
    let b = perform(&mut node, &mut log, vec![p]).unwrap();
    node.land(&mut log, &gotos[0]).unwrap();
    assert_eq!(node.selection(ViewId::Body(b)).unwrap(), (2, 4));
    assert_eq!(node.seltext, Some(ViewId::Body(b)));
    // Back: to a.txt at 4..7; where we were goes forward
    let r = apex_server::proposal::apply(&mut node, &mut log, apex_server::Proposal::Nav { back: true, from: None }).unwrap();
    assert_eq!(r, Some(a));
    assert_eq!(node.selection(ViewId::Body(a)).unwrap(), (4, 7));
    assert!(node.state.layout.nav_back.is_empty());
    assert_eq!(node.state.layout.nav_forward.len(), 1);
    // and Fwd returns
    let r = apex_server::proposal::apply(&mut node, &mut log, apex_server::Proposal::Nav { back: false, from: None }).unwrap();
    assert_eq!(r, Some(b));
    assert!(apex_server::proposal::apply(&mut node, &mut log, apex_server::Proposal::Nav { back: false, from: None }).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Back and Fwd are apex's own words, performed by the leader in any
/// window with no tool running; with nowhere to go they do nothing, and
/// say nothing.
#[test]
fn back_and_fwd_are_words_of_apexs_own_and_quiet_with_nowhere_to_go() {
    let (mut log, mut node, col, server, _rx) = session();
    let dir = std::env::temp_dir().join(format!("apex-navword-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    assert_eq!(Node::resolve("Back"), Handler::Leader);
    assert_eq!(Node::resolve("Fwd"), Handler::Leader);
    assert!(apex_core::plumb::is_builtin("Back") && apex_core::plumb::is_builtin("Fwd"));
    let p = server.open_file(col, None, &dir, "a.txt", None).unwrap();
    let a = perform(&mut node, &mut log, vec![p]).unwrap();
    // nowhere to go: done, not failed, and no window made to say so
    let windows = node.state.windows.len();
    for word in ["Back", "Fwd"] {
        assert!(matches!(node.exec(&mut log, ExecCtx::Window(a), word).unwrap(), Executed::Done(_)), "{word}");
        assert!(matches!(node.exec(&mut log, ExecCtx::Top, word).unwrap(), Executed::Done(_)), "{word} in the top row");
    }
    assert_eq!(node.state.windows.len(), windows, "nothing written anywhere");
    // a jump within the file, and the words walk the stack both ways
    node.select(&mut log, ViewId::Body(a), 4, 7).unwrap();
    node.seltext = Some(ViewId::Body(a));
    let name = dir.join("a.txt").display().to_string();
    apex_server::proposal::apply(&mut node, &mut log, apex_server::Proposal::Goto { loc: Loc { session: None, name, pos: Pos::Line(3) } }).unwrap();
    assert_eq!(node.selection(ViewId::Body(a)).unwrap(), (8, 14));
    node.exec(&mut log, ExecCtx::Window(a), "Back").unwrap();
    assert_eq!(node.selection(ViewId::Body(a)).unwrap(), (4, 7));
    node.exec(&mut log, ExecCtx::Top, "Fwd").unwrap();
    assert_eq!(node.selection(ViewId::Body(a)).unwrap(), (8, 14));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn osc8_hyperlinks_reach_the_grid() {
    let (mut log, mut node, _col, mut server, mut rx) = session();
    node.exec(&mut log, ExecCtx::Top, "Newterm").unwrap();
    poll(&mut server, &mut log, &mut node);
    let t = node.state.terms.keys().copied().next().expect("terminal");
    prompt(&mut log, &mut node, &mut server, &mut rx, t);
    // a link, as printf writes it: OSC 8 ; ; uri ST text OSC 8 ; ; ST
    let cmd = "printf '\\033]8;;http://x.example/z\\033\\\\LINKED\\033]8;;\\033\\\\ plain\\n'\r";
    for c in cmd.chars() {
        server.term_key(&mut log, t, &apex_server::TermKey { key: c.to_string(), text: Some(c.to_string()), shift: false, control: false, alt: false });
    }
    let linked = |n: &Node| -> Option<(String, bool)> {
        let term = n.state.terms.get(&t)?;
        for row in &term.grid {
            let text: String = row.iter().map(|c| c.ch).collect();
            if let Some(i) = text.find("LINKED plain") {
                let l = row[i];
                let p = row[i + "LINKED ".len()];
                let uri = if l.link == 0 { String::new() } else { term.links[l.link as usize - 1].clone() };
                return Some((uri, p.link == 0));
            }
        }
        None
    };
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| linked(n).is_some_and(|(u, _)| !u.is_empty())), "{:?}", linked(&node));
    let (uri, plain_unlinked) = linked(&node).unwrap();
    assert_eq!(uri, "http://x.example/z");
    assert!(plain_unlinked, "text after the link carries no link");
}

#[test]
fn the_wheel_reaches_programs_that_read_the_mouse() {
    let (mut log, mut node, _col, mut server, mut rx) = session();
    node.exec(&mut log, ExecCtx::Top, "Newterm").unwrap();
    poll(&mut server, &mut log, &mut node);
    let t = node.state.terms.keys().copied().next().expect("terminal");
    prompt(&mut log, &mut node, &mut server, &mut rx, t);
    let type_line = |server: &mut Server, log: &mut Log, line: &str| {
        for c in line.chars() {
            server.term_key(log, t, &apex_server::TermKey { key: c.to_string(), text: Some(c.to_string()), shift: false, control: false, alt: false });
        }
    };
    let grid_text = |n: &Node| n.state.terms.get(&t).map(|t| t.grid.iter().map(|r| r.iter().map(|c| c.ch).collect::<String>()).collect::<Vec<_>>().join("\n")).unwrap_or_default();
    // SGR mouse reporting on, then cat -v shows what the program reads
    type_line(&mut server, &mut log, "printf '\\033[?1000h\\033[?1006h'; cat -v\r");
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| grid_text(n).contains("cat -v")));
    std::thread::sleep(Duration::from_millis(200));
    // a wheel notch up at column 2, row 3: button 64 there, 1-based
    server.term_wheel(&mut log, t, -1, Some((2, 3)));
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| grid_text(n).contains("^[[<64;3;4M")), "{}", grid_text(&node));
    // from the scrollbar (no cell) the wheel is ours: nothing reaches cat
    server.term_wheel(&mut log, t, 1, None);
    std::thread::sleep(Duration::from_millis(200));
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |_| true));
    assert!(!grid_text(&node).contains("^[[<65"), "{}", grid_text(&node));
    // mouse off, alternate screen: the wheel is arrow keys (alternate scroll).
    // ^D twice: the first hands cat the pending report, the second is EOF
    type_line(&mut server, &mut log, "\u{4}\u{4}");
    type_line(&mut server, &mut log, "printf '\\033[?1000l\\033[?1006l\\033[?1049h'; echo READY; cat -v\r");
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| grid_text(n).contains("READY")), "{}", grid_text(&node));
    std::thread::sleep(Duration::from_millis(200));
    server.term_wheel(&mut log, t, 2, Some((0, 0)));
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| grid_text(n).contains("^[[B^[[B")), "{}", grid_text(&node));
    // and the scrollbar, with no history to scroll there, is a page: B1
    // up the bar Page Up, B3 down it Page Down, one each however far
    server.term_wheel(&mut log, t, -12, None);
    server.term_wheel(&mut log, t, 7, None);
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| grid_text(n).contains("^[[5~^[[6~")), "{}", grid_text(&node));
}

#[test]
fn a_page_at_an_address_is_named_by_where_it_is() {
    let (mut log, mut node, col, _server, _rx) = session();
    let w = apex_server::perform(&mut node, &mut log, vec![apex_server::Proposal::open_url(col, "https://example.com/")]).expect("a page");
    assert_eq!(node.window_path(w), "https://example.com/");
    assert_eq!(node.window_kind(w), WinKind::Page);
    assert!(node.state.window(w).unwrap().body_buffer().is_none());
    assert_eq!(node.window_verbs(w), vec!["Del", "Snarf", "Back", "Fwd", "Get"]);
    // it goes somewhere: the name follows; its history is its tool's, so
    // the session's back stack has nothing of it
    apex_server::perform(&mut node, &mut log, vec![apex_server::Proposal::Navigate { window: w.into(), url: "https://example.com/two".into() }]);
    assert_eq!(node.window_path(w), "https://example.com/two");
    assert!(node.state.layout.nav_back.is_empty());
    assert!(apex_core::is_url("https://example.com/") && apex_core::is_url("apexfile:///a") && !apex_core::is_url("/a/b") && !apex_core::is_url("a://"));
}

#[test]
fn html_windows_are_text_shown_as_a_page() {
    let (mut log, mut node, col, _server, _rx) = session();
    let w = apex_server::perform(&mut node, &mut log, vec![apex_server::Proposal::open_html(col, "/tmp/x/", "<h1>hi</h1>", Some("web".into()))]).expect("a window");
    let win = node.state.window(w).unwrap();
    let Body::Page(apex_core::Source::Buffer(b)) = win.body else { panic!("{:?}", win.body) };
    assert_eq!(win.body_buffer(), Some(b));
    assert_eq!(node.window_path(w), "/tmp/x/");
    assert_eq!(node.window_label(w).as_deref(), Some("web"));
    assert_eq!(node.window_kind(w), WinKind::Page);
    assert!(node.window_scratch(w));
    assert_eq!(node.state.buffer(b).unwrap().text.to_string(), "<h1>hi</h1>");
    // its text is edited as any buffer's: the page follows the version
    let version = node.state.buffer(b).unwrap().version;
    apex_server::perform(&mut node, &mut log, vec![apex_server::Proposal::ReplaceRange { select: false, dir: None, buffer: b, version, q0: 4, q1: 6, text: "yo".into() }]);
    assert_eq!(node.state.buffer(b).unwrap().text.to_string(), "<h1>yo</h1>");
    assert!(node.state.buffer(b).unwrap().version > version);
    // and it is placed in the column like any window, with body room
    let slot = node.state.layout.cols.iter().flat_map(|c| c.wins.iter()).find(|s| s.window == w).cloned().expect("placed");
    assert!(slot.body.dy() > 0, "{slot:?}");
}

#[test]
fn a_terminal_publishes_only_what_changed() {
    let (mut log, mut node, _col, mut server, mut rx) = session();
    node.exec(&mut log, ExecCtx::Top, "Newterm").unwrap();
    poll(&mut server, &mut log, &mut node);
    let t = node.state.terms.keys().copied().next().expect("terminal");
    let grid_text = |n: &Node| n.state.terms.get(&t).map(|t| t.grid.iter().map(|r| r.iter().map(|c| c.ch).collect::<String>()).collect::<Vec<_>>().join("\n")).unwrap_or_default();
    prompt(&mut log, &mut node, &mut server, &mut rx, t);
    // the prompt is up: publishing again, nothing having changed, adds nothing
    let before = log.last_seq(Shard::Term(t));
    server.publish_term(&mut log, t);
    server.publish_term(&mut log, t);
    assert_eq!(log.last_seq(Shard::Term(t)), before);
    // a line typed: the rows that changed go, not the whole grid
    for c in "echo diffed-rows\r".chars() {
        server.term_key(&mut log, t, &apex_server::TermKey { key: c.to_string(), text: Some(c.to_string()), shift: false, control: false, alt: false });
    }
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| grid_text(n).contains("diffed-rows\n") || grid_text(n).matches("diffed-rows").count() >= 2));
    let rows_published: usize = log.since(Shard::Term(t), before).iter().map(|e| match &e.op {
        apex_core::Op::Term(apex_core::TermOp::Rows { rows, .. }) => rows.len(),
        _ => 0,
    }).sum();
    let height = node.state.terms.get(&t).unwrap().rows as usize;
    assert!(rows_published > 0 && rows_published < height * 3, "{rows_published} rows for a few lines of change (height {height})");
}

#[test]
fn a_terminals_path_is_the_reported_directory_and_its_label_the_title() {
    use apex_server::term::place;
    let d = std::path::Path::new("/here");
    let at = |cwd: Option<&str>, title: Option<&str>| place(cwd.map(std::path::Path::new), title, d, "host");
    assert_eq!(at(None, None), ("/here/".to_string(), "host".to_string()));
    // a title before any directory is reported: where the terminal
    // started, and the title as the label, blanks and all
    assert_eq!(at(None, Some("my title here")), ("/here/".to_string(), "my title here".to_string()));
    assert_eq!(at(Some("/foo/bar/"), Some("my title here")), ("/foo/bar/".to_string(), "my title here".to_string()));
    assert_eq!(at(Some("/foo/bar"), Some("renaming... \u{2839} | proj")).1, "renaming... \u{2839} | proj");
    assert_eq!(at(Some("/foo/bar"), None), ("/foo/bar/".to_string(), "host".to_string()));
}

#[test]
fn b3_in_a_terminal_that_no_rule_takes_looks_nowhere_else() {
    // a text window holding the token was the last selected text
    // (seltext: where acme's look3 searches); B3 on the same token in
    // a terminal, taken by no rule, looks for it in the terminal (its
    // history, which the client searches), and must not search and
    // select it in that other window
    let (mut log, mut node, col, mut server, _rx) = session();
    let a = node.new_window(&mut log, col, "/tmp/smartlog", "commit D117573677 landed\n").unwrap();
    node.select(&mut log, ViewId::Body(a), 0, 0).unwrap();
    assert_eq!(node.seltext, Some(ViewId::Body(a)));
    node.exec(&mut log, ExecCtx::Top, "Newterm").unwrap();
    poll(&mut server, &mut log, &mut node);
    let term = node.state.windows.values().find(|w| matches!(w.body, Body::Term(_))).map(|w| w.id).expect("terminal window");
    let req = apex_server::PlumbReq { ctx: ExecCtx::Window(term), text: "D117573677".into(), dir: None, verb: "plumb".into(), edit_only: false, dry: false, exec: None, at: None, sel: None, alt: None, reverse: false, word: None };
    let (_, step) = server.plumb_start(&node, req);
    let props = match step {
        apex_server::PlumbStep::Refused { props, why } => {
            assert!(why.contains("no rule takes"), "{why}");
            props
        }
        other => panic!("{other:?}"),
    };
    assert!(props.iter().any(|p| matches!(p, Proposal::Look { ctx: ExecCtx::Window(w), .. } if *w == term)), "{props:?}");
    perform(&mut node, &mut log, props);
    assert_eq!(node.take_client_finds(), vec![(term, "D117573677".to_string(), false)], "looked for in the terminal");
    assert_eq!(node.selection(ViewId::Body(a)).unwrap(), (0, 0), "the other window's dot moved");
    // the same B3 from the text window itself still looks there
    let req = apex_server::PlumbReq { ctx: ExecCtx::Window(a), text: "D117573677".into(), dir: None, verb: "plumb".into(), edit_only: false, dry: false, exec: None, at: None, sel: None, alt: None, reverse: false, word: None };
    let (_, step) = server.plumb_start(&node, req);
    let props = match step {
        apex_server::PlumbStep::Refused { props, .. } => props,
        other => panic!("{other:?}"),
    };
    assert!(props.iter().any(|p| matches!(p, Proposal::Look { .. })), "{props:?}");
    perform(&mut node, &mut log, props);
    assert_eq!(node.selection(ViewId::Body(a)).unwrap(), (7, 17));
}

#[test]
fn a_resize_keeps_the_scrollback_position() {
    let (mut log, mut node, _col, mut server, mut rx) = session();
    node.exec(&mut log, ExecCtx::Top, "Newterm").unwrap();
    poll(&mut server, &mut log, &mut node);
    let t = node.state.terms.keys().next().copied().expect("terminal");
    prompt(&mut log, &mut node, &mut server, &mut rx, t);
    let key = |server: &mut Server, log: &mut Log, c: char| {
        server.term_key(log, t, &apex_server::TermKey { key: c.to_string(), text: Some(c.to_string()), shift: false, control: false, alt: false });
    };
    for c in "for i in $(seq 1 100); do echo line-$i; done\r".chars() {
        key(&mut server, &mut log, c);
    }
    let rows = |n: &Node| n.state.terms.get(&t).map(|t| t.grid.iter().map(|r| r.iter().map(|c| c.ch).collect::<String>().trim_end().to_string()).collect::<Vec<_>>()).unwrap_or_default();
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| rows(n).iter().any(|r| r == "line-100")), "grid:\n{}", rows(&node).join("\n"));
    server.term_scroll(&mut log, t, -30);
    node.catch_up(&log).unwrap();
    let top = node.state.terms[&t].top;
    let first = rows(&node)[0].clone();
    assert!(first.starts_with("line-"), "{first}");
    // wider: the same lines stay in view
    server.term_resize(&mut log, t, 100, 24);
    std::thread::sleep(Duration::from_millis(300));
    let deadline = Instant::now() + Duration::from_secs(1);
    pump_until(&mut log, &mut node, &mut server, &mut rx, |_| Instant::now() > deadline);
    assert_eq!(node.state.terms[&t].top, top, "top after a width change; first row {:?}", rows(&node)[0]);
    assert_eq!(rows(&node)[0], first);
    // taller by four: at most four more lines, from above, come into view
    server.term_resize(&mut log, t, 100, 28);
    std::thread::sleep(Duration::from_millis(300));
    let deadline = Instant::now() + Duration::from_secs(1);
    pump_until(&mut log, &mut node, &mut server, &mut rx, |_| Instant::now() > deadline);
    let top2 = node.state.terms[&t].top;
    assert!(top2 <= top && top - top2 <= 4, "top {top} -> {top2}; first row {:?}", rows(&node)[0]);
    let first2 = rows(&node)[0].clone();
    // shorter by twelve: the first line in view stays the first
    server.term_resize(&mut log, t, 100, 16);
    std::thread::sleep(Duration::from_millis(300));
    let deadline = Instant::now() + Duration::from_secs(1);
    pump_until(&mut log, &mut node, &mut server, &mut rx, |_| Instant::now() > deadline);
    assert_eq!(rows(&node)[0], first2, "after shrinking: top {} -> {}", top2, node.state.terms[&t].top);
    // narrower again, while scrolled back: still the same first line
    server.term_resize(&mut log, t, 60, 16);
    std::thread::sleep(Duration::from_millis(300));
    let deadline = Instant::now() + Duration::from_secs(1);
    pump_until(&mut log, &mut node, &mut server, &mut rx, |_| Instant::now() > deadline);
    assert_eq!(rows(&node)[0], first2, "after narrowing: top {}", node.state.terms[&t].top);
}

#[test]
fn clear_drops_a_terminals_scrollback_and_keeps_its_screen() {
    let (mut log, mut node, _col, mut server, mut rx) = session();
    server.install_default_rules(&mut log);
    node.catch_up(&log).unwrap();
    node.exec(&mut log, ExecCtx::Top, "Newterm").unwrap();
    poll(&mut server, &mut log, &mut node);
    let t = node.state.terms.keys().next().copied().expect("terminal");
    prompt(&mut log, &mut node, &mut server, &mut rx, t);
    let w = node.state.windows.values().find(|x| x.body == Body::Term(t)).map(|x| x.id).expect("its window");
    // the verb is offered in a terminal, by the server's rule
    assert!(apex_core::plumb::verbs_for(&node.state.meta.rules, &node.window_path(w), node.window_kind(w), Some(w.into()), apex_core::plumb::Said::none()).contains(&"Clear".to_string()));
    for c in "for i in $(seq 1 100); do echo line-$i; done\r".chars() {
        server.term_key(&mut log, t, &apex_server::TermKey { key: c.to_string(), text: Some(c.to_string()), shift: false, control: false, alt: false });
    }
    let rows = |n: &Node| n.state.terms.get(&t).map(|t| t.grid.iter().map(|r| r.iter().map(|c| c.ch).collect::<String>().trim_end().to_string()).collect::<Vec<_>>()).unwrap_or_default();
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| rows(n).iter().any(|r| r == "line-100")), "grid:\n{}", rows(&node).join("\n"));
    assert!(node.state.terms[&t].top > 0, "output scrolled into history");
    let screen = rows(&node);
    server.term_clear(&mut log, t);
    node.catch_up(&log).unwrap();
    assert_eq!(node.state.terms[&t].top, 0, "no history left");
    assert_eq!(rows(&node), screen, "the screen as it was");
}

#[test]
fn a_resize_while_scrolled_back_waits_for_the_bottom() {
    let (mut log, mut node, _col, mut server, mut rx) = session();
    node.exec(&mut log, ExecCtx::Top, "Newterm").unwrap();
    poll(&mut server, &mut log, &mut node);
    let t = node.state.terms.keys().next().copied().expect("terminal");
    prompt(&mut log, &mut node, &mut server, &mut rx, t);
    for c in "for i in $(seq 1 100); do echo line-$i; done\r".chars() {
        server.term_key(&mut log, t, &apex_server::TermKey { key: c.to_string(), text: Some(c.to_string()), shift: false, control: false, alt: false });
    }
    let rows = |n: &Node| n.state.terms.get(&t).map(|t| t.grid.iter().map(|r| r.iter().map(|c| c.ch).collect::<String>().trim_end().to_string()).collect::<Vec<_>>()).unwrap_or_default();
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| rows(n).iter().any(|r| r == "line-100")), "grid:\n{}", rows(&node).join("\n"));
    server.term_scroll(&mut log, t, -30);
    node.catch_up(&log).unwrap();
    let first = rows(&node)[0].clone();
    // the window changes size: the terminal, scrolled back, keeps its
    // size (the program hears nothing, so cannot redraw over the reading)
    server.term_resize(&mut log, t, 100, 40);
    let deadline = Instant::now() + Duration::from_millis(500);
    pump_until(&mut log, &mut node, &mut server, &mut rx, |_| Instant::now() > deadline);
    assert_eq!((node.state.terms[&t].cols, node.state.terms[&t].rows), (80, 24));
    assert_eq!(rows(&node)[0], first);
    // back at the bottom: the size applies, and the program is told
    server.term_scroll(&mut log, t, 100);
    let deadline = Instant::now() + Duration::from_millis(500);
    pump_until(&mut log, &mut node, &mut server, &mut rx, |_| Instant::now() > deadline);
    assert_eq!((node.state.terms[&t].cols, node.state.terms[&t].rows), (100, 40));
    assert_eq!(node.state.terms[&t].grid.len(), 40);
}

#[test]
fn a_program_asking_the_background_is_told_the_clients_colours() {
    let (mut log, mut node, _col, mut server, mut rx) = session();
    node.exec(&mut log, ExecCtx::Top, "Newterm").unwrap();
    poll(&mut server, &mut log, &mut node);
    let t = node.state.terms.keys().next().copied().expect("terminal");
    prompt(&mut log, &mut node, &mut server, &mut rx, t);
    let rows = |n: &Node| n.state.terms.get(&t).map(|t| t.grid.iter().map(|r| r.iter().map(|c| c.ch).collect::<String>().trim_end().to_string()).collect::<Vec<_>>().join("\n")).unwrap_or_default();
    let ask = |server: &mut Server, log: &mut Log| {
        // OSC 11 ?: the answer comes back as input, which the shell shows;
        // the last answer is still on the line, so ^U first
        server.term_key(log, t, &apex_server::TermKey { key: "u".into(), text: None, shift: false, control: true, alt: false });
        for c in "printf '\\033]11;?\\007'\r".chars() {
            server.term_key(log, t, &apex_server::TermKey { key: c.to_string(), text: Some(c.to_string()), shift: false, control: false, alt: false });
        }
    };
    // no UI has said: acme's paper
    ask(&mut server, &mut log);
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| rows(n).contains("rgb:ffff/ffff/eaea")), "grid:\n{}", rows(&node));
    // a dark UI's paper, once it has said
    server.term_colors = apex_server::proto::TermColors { bg: 0x1E1E14, ..apex_server::proto::TermColors::LIGHT };
    ask(&mut server, &mut log);
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| rows(n).contains("rgb:1e1e/1e1e/1414")), "grid:\n{}", rows(&node));
}

#[test]
fn focus_reaches_programs_that_asked_for_it() {
    let (mut log, mut node, _col, mut server, mut rx) = session();
    node.exec(&mut log, ExecCtx::Top, "Newterm").unwrap();
    poll(&mut server, &mut log, &mut node);
    let t = node.state.terms.keys().copied().next().expect("terminal");
    prompt(&mut log, &mut node, &mut server, &mut rx, t);
    let type_line = |server: &mut Server, log: &mut Log, line: &str| {
        for c in line.chars() {
            server.term_key(log, t, &apex_server::TermKey { key: c.to_string(), text: Some(c.to_string()), shift: false, control: false, alt: false });
        }
    };
    let grid_text = |n: &Node| n.state.terms.get(&t).map(|t| t.grid.iter().map(|r| r.iter().map(|c| c.ch).collect::<String>()).collect::<Vec<_>>().join("\n")).unwrap_or_default();
    // before a program asks, focus is nothing to it
    server.term_focus(t, true);
    // focus reporting on, then cat -v shows what the program reads
    type_line(&mut server, &mut log, "printf '\\033[?1004h'; cat -v\r");
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| grid_text(n).contains("cat -v")));
    std::thread::sleep(Duration::from_millis(200));
    server.term_focus(t, false);
    server.term_focus(t, true);
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| grid_text(n).contains("^[[O^[[I")), "{}", grid_text(&node));
}

#[test]
fn b2_in_a_terminal_types_the_text_to_the_program_there() {
    let (mut log, mut node, _col, mut server, mut rx) = session();
    node.exec(&mut log, ExecCtx::Top, "Newterm").unwrap();
    poll(&mut server, &mut log, &mut node);
    let w = node.state.windows.values().find(|w| matches!(w.body, Body::Term(_))).map(|w| w.id).expect("terminal window");
    let Body::Term(t) = node.state.window(w).unwrap().body else { unreachable!() };
    server.close_orphan_terms(&mut log, &node);
    let rows = |n: &Node| n.state.terms.get(&t).map(|t| t.grid.iter().map(|r| r.iter().map(|c| c.ch).collect::<String>()).collect::<Vec<_>>().join("\n")).unwrap_or_default();
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| !rows(n).trim().is_empty()), "a prompt");
    // a word swept and B2'd goes to the shell, not to a shell of its own
    node.exec(&mut log, ExecCtx::Window(w), "echo from-b2").unwrap();
    poll(&mut server, &mut log, &mut node);
    // the shell ran it: the output stands on a line of its own, which the
    // echo of what was typed never does
    let ran = |n: &Node| rows(n).lines().any(|l| l.trim() == "from-b2");
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, ran), "grid:\n{}", rows(&node));
    // and nothing was run beside it: no shell of its own, no +Errors
    assert!(errors_text(&node).is_empty(), "{}", errors_text(&node));
    // a verb offered here is still the rules': it is not typed
    let rule = PlumbRule { says: Vec::new(), start: None, lens: None,
        verb: "Zap".into(),
        owner: None,
        unlisted: false,
        tag: false,
        text: None,
        file: None,
        kind: Some(WinKind::Term),
        isfile: None,
        isdir: None,
        action: RuleAction::Tool("zapper".into()),
        win: None,
        to: None,
    };
    let (_, e) = log.install_rule(SERVER, 0, rule);
    node.state.apply(Shard::Meta, &e).unwrap();
    node.exec(&mut log, ExecCtx::Window(w), "Zap").unwrap();
    poll(&mut server, &mut log, &mut node);
    assert_eq!(server.take_plumb_starts().len(), 1, "the rule takes Zap");
    assert!(!rows(&node).contains("Zap"), "a verb is not typed to the shell: {}", rows(&node));
    // Send types the snarf buffer, which likewise runs (acme's sendx)
    node.append(&mut log, Shard::Layout, Op::Layout(LayoutOp::Snarf { text: "echo from-send".into() })).unwrap();
    node.exec(&mut log, ExecCtx::Window(w), "Send").unwrap();
    poll(&mut server, &mut log, &mut node);
    let sent = |n: &Node| rows(n).lines().any(|l| l.trim() == "from-send");
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, sent), "grid:\n{}", rows(&node));
}

#[test]
fn put_in_an_autoindent_window_trims_blanks_and_one_undo_brings_them_back() {
    let (mut log, mut node, col, mut server, _rx) = session();
    let dir = std::env::temp_dir().join(format!("apex-trim-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("f.txt");
    std::fs::write(&path, "").unwrap();
    let w = open(&server, &mut log, &mut node, col, &dir, "f.txt");
    // autoindent is the default: a new window has it
    assert!(node.state.window(w).unwrap().autoindent, "autoindent is on by default");
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    let blanks = "fn main() {  \n\tlet x = 1;\t\n    \n}  ";
    node.replace_text(&mut log, b, 0, 0, blanks).unwrap();
    // typing then Put: the file has no blanks at the ends of its lines
    node.exec(&mut log, ExecCtx::Window(w), "Put").unwrap();
    poll(&mut server, &mut log, &mut node);
    let trimmed = "fn main() {\n\tlet x = 1;\n\n}";
    assert_eq!(std::fs::read_to_string(&path).unwrap(), trimmed);
    // and nor does the buffer, which is clean: it is what is on disk
    assert_eq!(body_text(&node, w), trimmed);
    assert!(!node.state.buffer(b).unwrap().dirty(), "clean after Put");
    // the first Undo after Put brings every blank back at once, and the
    // window is dirty again, since the file does not have them
    node.exec(&mut log, ExecCtx::Window(w), "Undo").unwrap();
    assert_eq!(body_text(&node, w), blanks);
    assert!(node.state.buffer(b).unwrap().dirty(), "dirty once the blanks are back");
    // the next Undo is the typing itself
    node.exec(&mut log, ExecCtx::Window(w), "Undo").unwrap();
    assert_eq!(body_text(&node, w), "");

    // Indent off: Put writes what is there, blanks and all
    node.exec(&mut log, ExecCtx::Window(w), "Indent off").unwrap();
    node.replace_text(&mut log, b, 0, 0, "keep  \n").unwrap();
    node.exec(&mut log, ExecCtx::Window(w), "Put").unwrap();
    poll(&mut server, &mut log, &mut node);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "keep  \n");
    assert_eq!(body_text(&node, w), "keep  \n");
    assert!(!node.state.buffer(b).unwrap().dirty());

    // a line that is the file's own keeps its blanks: only what was made
    // or changed since it was read, or last put, is trimmed
    node.exec(&mut log, ExecCtx::Window(w), "Indent on").unwrap();
    node.replace_text(&mut log, b, 7, 7, "typed  \n\t\n").unwrap();
    node.exec(&mut log, ExecCtx::Window(w), "Put").unwrap();
    poll(&mut server, &mut log, &mut node);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "keep  \ntyped\n\n");
    assert_eq!(body_text(&node, w), "keep  \ntyped\n\n");
    // changed, it is the user's line, and tidied as any they made
    node.replace_text(&mut log, b, 0, 4, "kept").unwrap();
    node.exec(&mut log, ExecCtx::Window(w), "Put").unwrap();
    poll(&mut server, &mut log, &mut node);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "kept\ntyped\n\n");
    let len = body_text(&node, w).chars().count();
    node.replace_text(&mut log, b, 0, len, "keep  \n").unwrap();
    node.exec(&mut log, ExecCtx::Window(w), "Indent off").unwrap();
    node.exec(&mut log, ExecCtx::Window(w), "Put").unwrap();
    poll(&mut server, &mut log, &mut node);

    // nothing to trim: Put is as it always was, one Clean and no undo step
    node.exec(&mut log, ExecCtx::Window(w), "Indent on").unwrap();
    node.replace_text(&mut log, b, 0, 7, "tidy\n").unwrap();
    let undos = node.state.buffer(b).unwrap().undo.len();
    node.exec(&mut log, ExecCtx::Window(w), "Put").unwrap();
    poll(&mut server, &mut log, &mut node);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "tidy\n");
    assert_eq!(node.state.buffer(b).unwrap().undo.len(), undos, "no step added when nothing was trimmed");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn look_in_a_pages_or_a_terminals_tag_is_found_by_the_client() {
    let (mut log, mut node, col, mut server, _rx) = session();
    let page = perform(&mut node, &mut log, vec![Proposal::open_html(col, "/tmp/page", "<p>foo bar foo</p>", None)]).expect("a page");
    // Look foo in its tag: for the client to find in the page's view, not
    // searched for in the HTML the window holds
    node.exec(&mut log, ExecCtx::Window(page), "Look foo").unwrap();
    assert_eq!(node.take_client_finds(), vec![(page, "foo".to_string(), false)]);
    // B3 in its tag, when no rule takes the text: the same, either way
    perform(&mut node, &mut log, vec![Proposal::Look { ctx: ExecCtx::Window(page), text: "bar".into(), reverse: true }]);
    assert_eq!(node.take_client_finds(), vec![(page, "bar".to_string(), true)]);
    // a terminal's: the same, the client having the host find it in the
    // terminal's history (`TermFind`)
    node.exec(&mut log, ExecCtx::Top, "Newterm true").unwrap();
    poll(&mut server, &mut log, &mut node);
    let term = node.state.windows.values().find(|w| matches!(w.body, Body::Term(_))).map(|w| w.id).expect("a terminal");
    node.exec(&mut log, ExecCtx::Window(term), "Look foo").unwrap();
    assert_eq!(node.take_client_finds(), vec![(term, "foo".to_string(), false)]);
    perform(&mut node, &mut log, vec![Proposal::Look { ctx: ExecCtx::Window(term), text: "bar".into(), reverse: false }]);
    assert_eq!(node.take_client_finds(), vec![(term, "bar".to_string(), false)]);
    // a text window's Look is acme's still: its body searched, nothing queued
    let w = node.new_window(&mut log, col, "/tmp/text", "one foo two").unwrap();
    node.exec(&mut log, ExecCtx::Window(w), "Look foo").unwrap();
    assert!(node.take_client_finds().is_empty());
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    assert_eq!(node.state.buffer(b).unwrap().view(ViewId::Body(w)).q0, 4, "found in the text");
}

#[test]
fn b3_looks_in_the_window_it_was_in_not_the_one_last_selected() {
    // acme's look3 searches the body of the window B3 was in (its tag's
    // too); a window never selected in (`apex new`'s) is no exception
    let (mut log, mut node, col, _server, _rx) = session();
    let a = node.new_window(&mut log, col, "/tmp/selected-last", "alpha here\n").unwrap();
    node.select(&mut log, ViewId::Body(a), 0, 0).unwrap();
    assert_eq!(node.seltext, Some(ViewId::Body(a)));
    let b = node.new_window(&mut log, col, "", "one alpha two\nthree alpha\n").unwrap();
    let look = apex_server::Proposal::Look { ctx: ExecCtx::Window(b), text: "alpha".into(), reverse: false };
    let r = apex_server::proposal::apply(&mut node, &mut log, look).unwrap();
    assert_eq!(r, Some(b));
    assert_eq!(node.selection(ViewId::Body(b)).unwrap(), (4, 9));
    assert_eq!(node.selection(ViewId::Body(a)).unwrap(), (0, 0), "the other window is left alone");
}

#[test]
fn a_terminal_says_how_much_of_it_the_view_shows() {
    // the scrollbar draws the viewport against the whole screen, the
    // history and the viewport together, as a text window's does
    let (mut log, mut node, _col, mut server, mut rx) = session();
    node.exec(&mut log, ExecCtx::Top, "Newterm").unwrap();
    poll(&mut server, &mut log, &mut node);
    let t = node.state.terms.keys().copied().next().expect("terminal");
    let view = |n: &Node| n.state.terms.get(&t).map(|t| (t.top, t.total, t.rows as u64)).unwrap();
    let grid_text = |n: &Node| n.state.terms.get(&t).map(|t| t.grid.iter().map(|r| r.iter().map(|c| c.ch).collect::<String>()).collect::<Vec<_>>().join("\n")).unwrap_or_default();
    prompt(&mut log, &mut node, &mut server, &mut rx, t);
    // nothing has scrolled away: the view is the whole of it
    let (top, total, rows) = view(&node);
    assert_eq!((top, total), (0, rows), "a fresh terminal is all viewport");
    // output enough to fill the history: the view is a part of it now
    for c in "i=0; while [ $i -lt 60 ]; do echo line$i; i=$((i+1)); done\r".chars() {
        server.term_key(&mut log, t, &apex_server::TermKey { key: c.to_string(), text: Some(c.to_string()), shift: false, control: false, alt: false });
    }
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| grid_text(n).contains("line59")));
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| view(n).1 > view(n).2));
    let (top, total, rows) = view(&node);
    assert!(total > rows, "the history grew: {top} {total} {rows}");
    assert_eq!(top, total - rows, "at the bottom the view ends at the last row");
    // scrolled back, the view moves up the bar and keeps its size
    server.term_scroll(&mut log, t, -5);
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| view(n).0 == top - 5));
    let (up_top, up_total, up_rows) = view(&node);
    assert_eq!((up_top, up_rows), (top - 5, rows));
    assert!(up_total >= total, "the history did not shrink");
}

#[test]
fn a_program_at_work_pulses_its_windows_handle() {
    // OSC 9;4 (ConEmu's progress report): while a program says it is at
    // work, its window's handle pulses, as it does for a tool at work
    let (mut log, mut node, _col, mut server, mut rx) = session();
    node.exec(&mut log, ExecCtx::Top, "Newterm").unwrap();
    poll(&mut server, &mut log, &mut node);
    let t = node.state.terms.keys().copied().next().expect("terminal");
    let w = node.state.windows.values().find(|w| w.body == Body::Term(t)).map(|w| w.id).expect("its window");
    let grid_text = |n: &Node| n.state.terms.get(&t).map(|t| t.grid.iter().map(|r| r.iter().map(|c| c.ch).collect::<String>()).collect::<Vec<_>>().join("\n")).unwrap_or_default();
    prompt(&mut log, &mut node, &mut server, &mut rx, t);
    assert!(!node.window_working(w), "nothing is at work yet");
    let type_in = |server: &mut apex_server::Server, log: &mut Log, text: &str| {
        for c in text.chars() {
            server.term_key(log, t, &apex_server::TermKey { key: c.to_string(), text: Some(c.to_string()), shift: false, control: false, alt: false });
        }
    };
    // a program half way through its work
    type_in(&mut server, &mut log, "printf '\\033]9;4;1;50\\007'\r");
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| n.window_working(w)), "the handle pulses while it works");
    // and the terminal carries how far along, for the bar
    let progress = |n: &Node| n.state.terms.get(&t).map(|t| (t.working, t.progress)).unwrap();
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| progress(n) == (true, Some(50))), "{:?}", progress(&node));
    // no percentage given: at work, as far along as it says, which is
    // nothing
    type_in(&mut server, &mut log, "printf '\\033]9;4;3\\007'\r");
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| progress(n) == (true, None)), "{:?}", progress(&node));
    // and done: it stops
    type_in(&mut server, &mut log, "printf '\\033]9;4;0\\007'\r");
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| !n.window_working(w)), "and stops when the work is over");
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| progress(n) == (false, None)), "the bar goes with it: {:?}", progress(&node));
    // a program that ends while it says it is working stops too
    type_in(&mut server, &mut log, "printf '\\033]9;4;3\\007'\r");
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| n.window_working(w)));
    type_in(&mut server, &mut log, "exit\r");
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| !n.window_working(w)), "the shell went and took its work with it");
}

#[test]
fn a_shells_prompt_marks_reach_the_terminal() {
    // OSC 133, as a shell's integration writes it: A the prompt, C the
    // output, D the end with its status
    let (mut log, mut node, _col, mut server, mut rx) = session();
    node.exec(&mut log, ExecCtx::Top, "Newterm").unwrap();
    poll(&mut server, &mut log, &mut node);
    let t = node.state.terms.keys().copied().next().expect("terminal");
    prompt(&mut log, &mut node, &mut server, &mut rx, t);
    let cmd = "printf '\\033]133;A\\007> \\033]133;C\\007out\\n\\033]133;D;1\\007'\r";
    for c in cmd.chars() {
        server.term_key(&mut log, t, &apex_server::TermKey { key: c.to_string(), text: Some(c.to_string()), shift: false, control: false, alt: false });
    }
    let marked = |n: &Node| n.state.terms.get(&t).is_some_and(|t| t.marks.iter().any(|m| m.exit == Some(1)));
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, marked), "{:?}", node.state.terms[&t].marks);
    let m = node.state.terms[&t].marks.iter().find(|m| m.exit == Some(1)).unwrap().clone();
    // the output began on the prompt's line (the printf's '> ' then out),
    // and ended a line below it
    assert_eq!(m.output, Some(m.prompt));
    assert_eq!(m.end, Some(m.prompt + 1));
    // when it began and ended, the server's clock
    assert!(m.started.is_some_and(|s| m.ended.is_some_and(|e| e >= s)), "{m:?}");
}

/// A shell that marks where its prompt ends (OSC 133;B) and does not
/// say the command: the command is what is after the mark, whole, not
/// what follows the last thing on the line that looks like a prompt.
#[test]
fn a_command_is_read_from_where_the_prompt_was_marked_to_end() {
    let (mut log, mut node, _col, mut server, mut rx) = session();
    node.exec(&mut log, ExecCtx::Top, "Newterm").unwrap();
    poll(&mut server, &mut log, &mut node);
    let t = node.state.terms.keys().copied().next().expect("terminal");
    prompt(&mut log, &mut node, &mut server, &mut rx, t);
    let cmd = "printf '\\033]133;A\\007$ \\033]133;B\\007echo a > b\\n\\033]133;C\\007out\\n\\033]133;D;3\\007'\r";
    for c in cmd.chars() {
        server.term_key(&mut log, t, &apex_server::TermKey { key: c.to_string(), text: Some(c.to_string()), shift: false, control: false, alt: false });
    }
    let marked = |n: &Node| n.state.terms.get(&t).is_some_and(|t| t.marks.iter().any(|m| m.exit == Some(3)));
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, marked), "{:?}", node.state.terms[&t].marks);
    let m = node.state.terms[&t].marks.iter().find(|m| m.exit == Some(3)).unwrap().clone();
    assert_eq!(m.cmd.as_deref(), Some("echo a > b"), "{m:?}");
    // (read by its look, with no such mark, it is what follows the `> `)
    assert_eq!(apex_server::command_read("$ echo a > b").as_deref(), Some("b"));
}

#[test]
fn a_command_mark_says_what_ran_and_how_it_went() {
    let (mut log, mut node, _col, mut server, mut rx) = session();
    node.exec(&mut log, ExecCtx::Top, "Newterm").unwrap();
    poll(&mut server, &mut log, &mut node);
    let t = node.state.terms.keys().copied().next().expect("terminal");
    prompt(&mut log, &mut node, &mut server, &mut rx, t);
    // as fish and the zsh and bash integrations say it: C with the
    // command line, percent-encoded
    let cmd = "printf '\\033]133;A\\007$ \\033]133;C;cmdline_url=make%%20test%%3B%%20ls\\007out\\n\\033]133;D;0\\007'\r";
    for c in cmd.chars() {
        server.term_key(&mut log, t, &apex_server::TermKey { key: c.to_string(), text: Some(c.to_string()), shift: false, control: false, alt: false });
    }
    let marked = |n: &Node| n.state.terms.get(&t).is_some_and(|t| t.marks.iter().any(|m| m.cmd.as_deref() == Some("make test; ls") && m.ended.is_some()));
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, marked), "{:?}", node.state.terms[&t].marks);
    let m = node.state.terms[&t].marks.iter().find(|m| m.cmd.as_deref() == Some("make test; ls")).unwrap().clone();
    assert_eq!(m.exit, Some(0));
    let said = apex_server::run_said(&m, m.ended.unwrap() + 1000).unwrap();
    assert!(said.starts_with("just now › took "), "{said}");
}

#[test]
fn candidates_are_the_names_that_complete_a_path() {
    let (_log, _node, _col, server, _rx) = session();
    let dir = std::env::temp_dir().join(format!("apex-cands-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub/deeper")).unwrap();
    for f in ["alpha.txt", "alpine.txt", "beta", ".alphadot", "sub/one.rs"] {
        std::fs::write(dir.join(f), "").unwrap();
    }
    // sorted, directories said, dot files only when asked for
    assert_eq!(server.candidates(&dir, "al").unwrap(), vec![("alpha.txt".to_string(), false), ("alpine.txt".to_string(), false)]);
    assert_eq!(server.candidates(&dir, ".al").unwrap(), vec![(".alphadot".to_string(), false)]);
    assert_eq!(server.candidates(&dir, "s").unwrap(), vec![("sub".to_string(), true)]);
    // in the fragment's own directory
    assert_eq!(server.candidates(&dir, "sub/").unwrap(), vec![("deeper".to_string(), true), ("one.rs".to_string(), false)]);
    assert!(server.candidates(&dir, "nowhere/x").is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A scratch window at a directory (win's shell, a tool's pane) is in
/// that directory: B2 and B3 there resolve names in it, not its parent.
#[test]
fn a_window_at_a_directory_is_in_it() {
    let (mut log, mut node, col, server, _rx) = session();
    let dir = std::env::temp_dir().join(format!("apex-at-dir-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    let at = |d: &std::path::Path| format!("{}/", d.display());
    let w = perform(&mut node, &mut log, vec![Proposal::NewWindow { col, name: at(&dir), label: Some("sh".into()), scratch: true, diagnostic: false }]).expect("a window");
    assert_eq!(server.dir_of(&node, ExecCtx::Window(w)), dir);
    let f = perform(&mut node, &mut log, vec![Proposal::NewWindow { col, name: dir.join("sub/notes.txt").display().to_string(), label: None, scratch: false, diagnostic: false }]).expect("a window");
    assert_eq!(server.dir_of(&node, ExecCtx::Window(f)), dir.join("sub"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A full-screen program taking the alternate screen, and giving it
/// back: the terminal's state says so, for the UI to know its screen is
/// the program's to redraw.
#[test]
fn the_alternate_screen_is_the_terminals_state() {
    let (mut log, mut node, _col, mut server, mut rx) = session();
    node.exec(&mut log, ExecCtx::Top, "Newterm").unwrap();
    poll(&mut server, &mut log, &mut node);
    let t = node.state.terms.keys().next().copied().expect("terminal");
    prompt(&mut log, &mut node, &mut server, &mut rx, t);
    server.close_orphan_terms(&mut log, &node);
    assert!(!node.state.terms[&t].alt);
    let typed = |server: &mut Server, log: &mut Log, s: &str| {
        for c in s.chars() {
            server.term_key(log, t, &apex_server::TermKey { key: c.to_string(), text: Some(c.to_string()), shift: false, control: false, alt: false });
        }
    };
    typed(&mut server, &mut log, "printf '\\033[?1049h'\r");
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| n.state.terms[&t].alt), "the alternate screen");
    typed(&mut server, &mut log, "printf '\\033[?1049l'\r");
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| !n.state.terms[&t].alt), "back");
}

/// A file system that says nothing of its changes (EdenFS under Sapling):
/// the rescan finds them anyway -- a directory window's new entry, a
/// file's new text -- and finds nothing where nothing changed.
#[test]
fn a_rescan_finds_changes_no_watcher_reported() {
    let (mut log, mut node, col, mut server, _rx) = session();
    let dir = std::env::temp_dir().join(format!("apex-rescan-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    let d = perform(&mut node, &mut log, vec![server.open_file(col, None, &dir, ".", None).unwrap()]).expect("the directory's window");
    let f = perform(&mut node, &mut log, vec![server.open_file(col, None, &dir, "a.txt", None).unwrap()]).expect("the file's window");
    let text = |node: &Node, w: WindowId| node.state.window(w).ok().and_then(|x| x.body_buffer()).and_then(|b| node.state.buffer(b).ok()).map(|b| b.text.to_string()).unwrap_or_default();
    // a first look notes what is there; nothing new yet
    assert!(server.pump(&mut log, &node, ServerEvent::Rescan).is_empty());
    // changed behind the watcher's back (its events never delivered here)
    std::fs::write(dir.join("b.txt"), "").unwrap();
    std::thread::sleep(Duration::from_millis(1100)); // a modification time apart
    std::fs::write(dir.join("a.txt"), "two\n").unwrap();
    let props = server.pump(&mut log, &node, ServerEvent::Rescan);
    perform(&mut node, &mut log, props);
    assert!(text(&node, d).contains("b.txt"), "{:?}", text(&node, d));
    assert_eq!(text(&node, f), "two\n");
    // and again with nothing changed: nothing
    assert!(server.pump(&mut log, &node, ServerEvent::Rescan).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// B3 on a word in a window: found in it, and the word is the window's
/// Look's argument now (in its tag), for ⌘G and the marks.
#[test]
fn b3_puts_the_word_looked_for_in_the_tags_look() {
    let (mut log, mut node, col, _server, _rx) = session();
    let w = node.new_window(&mut log, col, "/tmp/b3-look", "one two one\n").unwrap();
    let tag = node.state.window(w).unwrap().tag;
    node.select(&mut log, ViewId::Tag(w), 0, 0).unwrap();
    node.insert(&mut log, ViewId::Tag(w), "Look ").unwrap();
    perform(&mut node, &mut log, vec![Proposal::Look { ctx: ExecCtx::Window(w), text: "one".into(), reverse: false }]);
    assert_eq!(node.selection(ViewId::Body(w)).unwrap(), (0, 3));
    assert_eq!(node.look_arg(w).map(|a| a.arg), Some("one".into()), "{:?}", node.state.buffer(tag).unwrap().text.to_string());
    assert!(node.state.buffer(tag).unwrap().text.to_string().starts_with("Look/one/"));
}

/// A write at a version the buffer has moved past is refused, and says
/// so (no silent success, no tool text in +Errors); a selecting write
/// selects in the window last selected in, a Zerox's twin included.
#[test]
fn a_stale_write_is_an_error_and_a_selecting_one_selects_where_it_ran() {
    let (mut log, mut node, col, _server, _rx) = session();
    let w = node.new_window(&mut log, col, "/tmp/twins", "one two\n").unwrap();
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    let old = node.state.buffer(b).unwrap().version;
    node.insert(&mut log, ViewId::Body(w), "x").unwrap();
    let r = apex_server::proposal::apply(&mut node, &mut log, Proposal::ReplaceRange { select: false, dir: None, buffer: b, version: old, q0: 0, q1: 0, text: "lost".into() });
    assert!(r.is_err(), "{r:?}");
    assert!(!node.state.buffer(b).unwrap().text.to_string().contains("lost"));
    let errs = node.state.buffers.values().find(|x| x.kind == WinKind::Errors).map(|x| x.text.to_string()).unwrap_or_default();
    assert!(!errs.contains("lost"), "a tool's text kept in +Errors: {errs:?}");
    // the twin last selected in has the selection
    let twin = node.zerox(&mut log, w).unwrap();
    node.select(&mut log, ViewId::Body(twin), 0, 0).unwrap();
    let version = node.state.buffer(b).unwrap().version;
    apex_server::proposal::apply(&mut node, &mut log, Proposal::ReplaceRange { select: true, dir: None, buffer: b, version, q0: 0, q1: 1, text: "Y".into() }).unwrap();
    assert_eq!(node.selection(ViewId::Body(twin)).unwrap(), (0, 1));
}

/// B3 on a manual page's name, `cat(1)`: the name and its section taken
/// whole, wherever the click is in it, and the page read into a window
/// of its own, as plan9port's plumbing shows one.
#[test]
fn b3_on_a_manual_pages_name_reads_the_page() {
    let (mut log, mut node, col, mut server, _rx) = session();
    server.install_default_rules(&mut log);
    node.catch_up(&log).unwrap();
    let w = node.new_window(&mut log, col, "/tmp/see-also", "see cat(1), git-log(1).\n").unwrap();
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    for (q, page) in [(4, "1 cat"), (8, "1 cat"), (14, "1 git-log")] {
        let req = apex_server::PlumbReq { ctx: ExecCtx::Window(w), text: String::new(), dir: None, verb: "plumb".into(), edit_only: false, dry: true, exec: None, at: Some(Span { buffer: b, q0: q, q1: q }), sel: None, alt: None, reverse: false, word: None };
        let (_, step) = server.plumb_start(&node, req);
        let apex_server::PlumbStep::Trace(lines) = step else { panic!("{step:?}") };
        let all = lines.join("\n");
        assert!(all.contains("a manual page"), "{all}");
        assert!(all.contains(&format!("would run MANPAGER=cat man {page} | col -b |")), "{all}");
    }
}

/// B3 on a path in a document, whose source escapes what markdown would
/// take for markup (`ref\\_.rs`, as a conversation has a prompt's
/// `ref_.rs`): the file, wherever on it the click is, as it is drawn.
/// In a block of code, and in a text, a backslash is one.
#[test]
fn b3_on_an_escaped_path_in_a_document_opens_the_file() {
    let dir = std::env::temp_dir().join(format!("apex-b3-doc-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("src")).unwrap();
    let dir = dir.canonicalize().unwrap();
    std::fs::write(dir.join("src/ref_.rs"), "x\n").unwrap();
    let file = dir.join("src/ref_.rs").display().to_string();
    let written = file.replace("ref_.rs", "ref\\_.rs");
    let (mut log, mut node, col, mut server, _rx) = session();
    server.install_default_rules(&mut log);
    node.catch_up(&log).unwrap();
    let text = format!(":::prompt\nwhat is one_reply here {written}:@OncePortRef\n:::\n\nIn **{written}:12** (and src/ref\\_.rs).\n\n```\n{written}:7\n```\n");
    let w = node.new_window(&mut log, col, &format!("{}/conversation", dir.display()), &text).unwrap();
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    let at = |needle: &str, n: usize| text.match_indices(needle).nth(n).unwrap().0 + 1;
    let mut took = |node: &Node, q: usize| {
        let req = apex_server::PlumbReq { ctx: ExecCtx::Window(w), text: String::new(), dir: None, verb: "plumb".into(), edit_only: false, dry: false, exec: None, at: Some(Span { buffer: b, q0: q, q1: q }), sel: None, alt: None, reverse: false, word: None };
        match server.plumb_start(node, req).1 {
            apex_server::PlumbStep::Done(p) => match &p[..] {
                // (the word `src` is the directory's name)
                [Proposal::Goto { loc }] => (loc.name == file).then(|| (loc.name.clone(), loc.pos.clone())),
                _ => panic!("{p:?}"),
            },
            apex_server::PlumbStep::Refused { .. } => None,
            s => panic!("{s:?}"),
        }
    };
    // as a text: the backslash is in the name, and there is no such file
    assert_eq!(took(&node, at("src", 0)), None);
    node.set_doc(&mut log, w, true).unwrap();
    for needle in ["src", "ref", "\\_", ".rs", "OncePort"] {
        assert_eq!(took(&node, at(needle, 0)), Some((file.clone(), Pos::Addr("@OncePortRef".into()))), "at {needle}");
    }
    assert_eq!(took(&node, at("src", 1)), Some((file.clone(), Pos::Line(12))), "in bold");
    assert_eq!(took(&node, at("src", 2)).map(|t| t.0), Some(file.clone()), "in parentheses, before a full stop");
    assert_eq!(took(&node, at("src", 3)), None, "in code, as written");
    assert_eq!(took(&node, at("one_reply", 0)), None, "a word is looked for");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// An outline lens's lines stand for the entries of the window under it
/// (`OutlineItem::of`): no outline of their own, and a command done
/// from one is the command it shows -- its output the window's.
#[test]
fn a_lens_line_is_the_command_it_shows() {
    let (mut log, mut node, col, _server, _rx) = session();
    let w = node.new_window(&mut log, col, "/tmp/-win", "% make\nbuilt\n% ").unwrap();
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    let (by, _) = log.attach(AttachmentKind::Tool, "win");
    node.catch_up(&log).unwrap();
    let run = OutlineItem { level: 1, title: "make".into(), at: 0, started: Some(1), ended: Some(2), exit: Some(2), output: Some((7, Some(13))), ..Default::default() };
    node.set_outline(&mut log, b, by, Some(vec![run])).unwrap();
    // the Outline face, a line for the command
    let (lby, _) = log.attach(AttachmentKind::Tool, "outline");
    node.catch_up(&log).unwrap();
    let made = apex_server::perform(&mut node, &mut log, vec![Proposal::Face { window: w, by: lby, body: apex_server::FaceBody::Scratch { name: "/tmp/-win+Outline".into(), text: "✗ make\n".into() }, name: "outline".into() }]).unwrap();
    assert_eq!(made, w, "the window it was put on: a face is no window");
    let lens = node.shown(w);
    let lb = node.pane(lens).unwrap().body_buffer().unwrap();
    node.set_outline(&mut log, lb, lby, Some(vec![OutlineItem { level: 1, title: "make".into(), at: 0, of: Some(0), ..Default::default() }])).unwrap();
    assert_eq!((node.under(lens), node.numbered_name(lens)), (Some(w.into()), format!("%{}%outline", w.0)));
    // no outline of its own: no stops, no sections, no outline of the outline
    assert!(apex_server::outline::of(&node, lens, 3).is_none());
    // and the window's own body has its outline still, under the face
    assert_eq!(apex_server::outline::of(&node, w.into(), 3).map(|e| e.len()), Some(1));
    // the command, from its line: the window's, its output the window's
    let r = apex_server::outline::run_of(&node, lens, 0).unwrap();
    assert_eq!(r.cmd, "make");
    assert_eq!(r.output, apex_server::outline::RunOutput::Text("built\n".into()));
}

#[test]
fn a_program_says_how_to_resume_it_and_the_session_keeps_it() {
    // program resume (OSC 7577): a program in a terminal reports the
    // command that brings it back, signed with the terminal's token, and
    // the session's dump keeps it with the terminal
    let (mut log, mut node, _col, mut server, mut rx) = session();
    node.exec(&mut log, ExecCtx::Top, "Newterm").unwrap();
    poll(&mut server, &mut log, &mut node);
    let t = node.state.terms.keys().copied().next().expect("terminal");
    prompt(&mut log, &mut node, &mut server, &mut rx, t);
    let type_in = |server: &mut apex_server::Server, log: &mut Log, text: &str| {
        for c in text.chars() {
            server.term_key(log, t, &apex_server::TermKey { key: c.to_string(), text: Some(c.to_string()), shift: false, control: false, alt: false });
        }
    };
    let pump_for = |log: &mut Log, node: &mut Node, server: &mut apex_server::Server, rx: &mut UnboundedReceiver<ServerEvent>, done: &dyn Fn(&apex_server::Server) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline && !done(server) {
            match rx.try_recv() {
                Ok(ev) => {
                    let props = server.pump(log, node, ev);
                    perform(node, log, props);
                }
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
            node.catch_up(log).unwrap();
        }
        done(server)
    };
    // as the spec's own wrapper does it, for the shell itself: the body,
    // its mac from the token, the sequence (argv claude --resume s1, in /tmp)
    let report = |argv: &str, token: &str| format!("b=\"pid=$$:time=$(date +%s):argv={argv}:cwd=L3RtcA==\"; m=$(printf '%s:%s' \"$b\" \"{token}\" | shasum -a 256 | cut -d' ' -f1); printf '\\033]7577;%s:mac=%s\\033\\\\' \"$b\" \"$m\"\r");
    let want = apex_core::dump::DumpResume { argv: vec!["claude".into(), "--resume".into(), "s1".into()], cwd: Some("/tmp".into()) };
    type_in(&mut server, &mut log, &report("Y2xhdWRl,LS1yZXN1bWU=,czE=", "$OSC7577_TOKEN"));
    assert!(pump_for(&mut log, &mut node, &mut server, &mut rx, &|s| s.term_resume(t).is_some()), "the report taken");
    assert_eq!(server.term_resume(t), Some(want.clone()));
    // and the terminal's state says it, for a client to offer the
    // terminal again once it is closed
    assert_eq!(node.state.terms.get(&t).and_then(|t| t.resume.clone()), Some(want.clone()));
    let d = server.dump(&node);
    assert!(d.windows.iter().any(|w| matches!(&w.body, apex_core::dump::DumpBody::Term { resume: Some(r), .. } if *r == want)), "kept with the terminal in the dump");
    // signed with another token: nothing changes
    type_in(&mut server, &mut log, &report("bnZpbQ==", "not-the-token-0123456789"));
    type_in(&mut server, &mut log, "echo marked\r");
    let text = |n: &Node| n.state.terms.get(&t).map(|t| t.grid.iter().map(|r| r.iter().map(|c| c.ch).collect::<String>()).collect::<Vec<_>>().join("\n")).unwrap_or_default();
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| text(n).lines().any(|l| l.trim() == "marked")));
    assert_eq!(server.term_resume(t), Some(want), "a forged report is no report");
    // genuine, but of a program not on the session's list: the record goes
    type_in(&mut server, &mut log, &report("bnZpbQ==", "$OSC7577_TOKEN"));
    assert!(pump_for(&mut log, &mut node, &mut server, &mut rx, &|s| s.term_resume(t).is_none()), "a program not to be resumed clears it");
    assert_eq!(node.state.terms.get(&t).and_then(|t| t.resume.clone()), None);
}

/// Type `text` at the start of window `w` and B2 `cmd` in it, the
/// server performing it.
fn type_and(server: &mut Server, log: &mut Log, node: &mut Node, w: WindowId, text: &str, cmd: &str) {
    if !text.is_empty() {
        node.select(log, ViewId::Body(w), 0, 0).unwrap();
        node.insert(log, ViewId::Body(w), text).unwrap();
    }
    node.exec(log, ExecCtx::Window(w), cmd).unwrap();
    poll(server, log, node);
}

/// Put asks the disk, not the watcher: a file changed since it was read
/// is not written over though no event has said so, and the warning is
/// for what was there when it was given -- a further change warns anew.
#[test]
fn a_put_over_a_file_changed_on_disk_warns_first() {
    let (mut log, mut node, col, mut server, _rx) = session();
    let dir = tempdir("put-changed");
    let path = dir.join("f.txt");
    std::fs::write(&path, "one\n").unwrap();
    let w = open(&server, &mut log, &mut node, col, &dir, "f.txt");
    // changed behind the buffer, and no event of it delivered
    std::fs::write(&path, "theirs\n").unwrap();
    type_and(&mut server, &mut log, &mut node, w, "mine ", "Put");
    assert!(matches!(exec_status(&node, w), ExecStatus::Failed(_)), "{:?}", exec_status(&node, w));
    assert!(errors_text(&node).contains("f.txt: changed on disk since it was read; Put again to overwrite, or Get to reload"), "{:?}", errors_text(&node));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "theirs\n");
    assert!(dirty(&node, w));
    // changed again since the warning: that is not what was warned of
    std::fs::write(&path, "theirs, later\n").unwrap();
    type_and(&mut server, &mut log, &mut node, w, "", "Put");
    assert!(matches!(exec_status(&node, w), ExecStatus::Failed(_)));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "theirs, later\n");
    // the same Put over the same thing writes
    type_and(&mut server, &mut log, &mut node, w, "", "Put");
    assert_eq!(exec_status(&node, w), ExecStatus::Done);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine one\n");
    assert!(!dirty(&node, w));
    // and the warning is spent: the next change is asked about again
    std::fs::write(&path, "theirs again\n").unwrap();
    type_and(&mut server, &mut log, &mut node, w, "more ", "Put");
    assert!(matches!(exec_status(&node, w), ExecStatus::Failed(_)));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "theirs again\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_put_to_another_name_that_is_a_file_warns_first() {
    let (mut log, mut node, col, mut server, _rx) = session();
    let dir = tempdir("put-other");
    std::fs::write(dir.join("f.txt"), "one\n").unwrap();
    std::fs::write(dir.join("other.txt"), "someone's\n").unwrap();
    let w = open(&server, &mut log, &mut node, col, &dir, "f.txt");
    type_and(&mut server, &mut log, &mut node, w, "mine ", "Put other.txt");
    assert!(errors_text(&node).contains("other.txt: already exists; Put again to overwrite it"), "{:?}", errors_text(&node));
    assert_eq!(std::fs::read_to_string(dir.join("other.txt")).unwrap(), "someone's\n");
    assert_eq!(node.window_path(w), dir.join("f.txt").to_string_lossy());
    type_and(&mut server, &mut log, &mut node, w, "", "Put other.txt");
    assert_eq!(std::fs::read_to_string(dir.join("other.txt")).unwrap(), "mine one\n");
    assert_eq!(std::fs::read_to_string(dir.join("f.txt")).unwrap(), "one\n");
    assert_eq!(node.window_path(w), dir.join("other.txt").to_string_lossy());
    // a name with nothing at it is written at once
    type_and(&mut server, &mut log, &mut node, w, "and ", "Put new.txt");
    assert_eq!(std::fs::read_to_string(dir.join("new.txt")).unwrap(), "and mine one\n");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A new window is `untitled`, a label, and lives where the window it
/// was made from is. Put makes a file of the two; one already there is
/// not written over unasked.
#[test]
fn a_new_window_is_untitled_where_it_was_made_and_put_names_it() {
    let (mut log, mut node, col, mut server, _rx) = session();
    let dir = tempdir("untitled");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("sub/f.txt"), "one\n").unwrap();
    let from = open(&server, &mut log, &mut node, col, &dir, "sub/f.txt");
    let new = |log: &mut Log, node: &mut Node| {
        node.exec(log, ExecCtx::Window(from), "New").unwrap();
        node.state.windows.keys().copied().max().expect("window")
    };
    let w = new(&mut log, &mut node);
    let sub = format!("{}/", dir.join("sub").display());
    assert_eq!((node.window_label(w).as_deref(), node.window_path(w).as_str(), node.where_of(w)), (Some("untitled"), "", sub.clone()));
    // nothing in it: nothing to put
    assert!(!node.window_verbs(w).contains(&"Put"));
    type_and(&mut server, &mut log, &mut node, w, "mine\n", "Put");
    let path = dir.join("sub/untitled");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine\n");
    // a file now: its name is what it is called, and it has no label
    assert_eq!((node.window_label(w), node.window_path(w)), (None, path.display().to_string()));
    // a second, relabelled, in a directory given it
    let w = new(&mut log, &mut node);
    apex_server::perform(&mut node, &mut log, vec![Proposal::label(w, Some("notes.md".into())), Proposal::SetPath { window: w.into(), path: format!("{}/", dir.display()) }]);
    assert_eq!((node.window_label(w).as_deref(), node.where_of(w)), (Some("notes.md"), format!("{}/", dir.display())));
    type_and(&mut server, &mut log, &mut node, w, "notes\n", "Put");
    assert_eq!(std::fs::read_to_string(dir.join("notes.md")).unwrap(), "notes\n");
    // a third, untitled where one already is: asked twice
    let w = new(&mut log, &mut node);
    type_and(&mut server, &mut log, &mut node, w, "other\n", "Put");
    assert!(errors_text(&node).contains("untitled: already exists; Put again to overwrite it"), "{:?}", errors_text(&node));
    assert_eq!((std::fs::read_to_string(&path).unwrap().as_str(), node.window_label(w).as_deref()), ("mine\n", Some("untitled")));
    type_and(&mut server, &mut log, &mut node, w, "", "Put");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "other\n");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A file that is not UTF-8 opens, with U+FFFD where it could not be
/// read, and says so; Put back over it is refused however often it is
/// asked, since it would write those over the bytes, and Put under
/// another name is the user's to make.
#[test]
fn a_file_that_is_not_utf8_is_shown_and_never_put_back() {
    let (mut log, mut node, col, mut server, _rx) = session();
    let dir = tempdir("latin1");
    let path = dir.join("cafe.txt");
    let bytes = b"caf\xe9 au lait\n".to_vec();
    std::fs::write(&path, &bytes).unwrap();
    let w = open(&server, &mut log, &mut node, col, &dir, "cafe.txt");
    assert_eq!(body_text(&node, w), "caf\u{fffd} au lait\n");
    poll(&mut server, &mut log, &mut node);
    assert!(errors_text(&node).contains("cafe.txt: not UTF-8: shown with \u{fffd} for what could not be read; Put is refused so the file is not damaged"), "{:?}", errors_text(&node));
    for _ in 0..2 {
        type_and(&mut server, &mut log, &mut node, w, "x", "Put");
        assert!(matches!(exec_status(&node, w), ExecStatus::Failed(_)), "{:?}", exec_status(&node, w));
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }
    assert!(errors_text(&node).contains("cafe.txt: not UTF-8: Put would damage it"), "{:?}", errors_text(&node));
    // an Edit w is a Put
    node.exec(&mut log, ExecCtx::Window(w), "Edit w").unwrap();
    poll(&mut server, &mut log, &mut node);
    let mut rx = _rx;
    assert!(pump_until(&mut log, &mut node, &mut server, &mut rx, |n| n.state.window(w).unwrap().execs.values().last().is_some_and(|e| e.status != ExecStatus::Pending)));
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    // said once, not at every look
    assert_eq!(open(&server, &mut log, &mut node, col, &dir, "cafe.txt"), w);
    poll(&mut server, &mut log, &mut node);
    assert_eq!(errors_text(&node).matches("shown with").count(), 1);
    // under another name it is the text shown, and the file is as it was
    type_and(&mut server, &mut log, &mut node, w, "y", "Put copy.txt");
    assert_eq!(std::fs::read_to_string(dir.join("copy.txt")).unwrap(), "yxxcaf\u{fffd} au lait\n");
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    // made UTF-8 and read again, it is a file like any other
    std::fs::write(&path, "café\n").unwrap();
    let again = open(&server, &mut log, &mut node, col, &dir, "cafe.txt");
    type_and(&mut server, &mut log, &mut node, again, "un ", "Put");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "un café\n");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Put leaves a new file where the old one was (never the old one cut
/// short), with its mode, and the watcher's word of it is not a change.
#[test]
fn a_put_replaces_the_file_whole_and_is_not_a_change_to_it() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let (mut log, mut node, col, mut server, _rx) = session();
    let dir = tempdir("put-whole");
    let path = dir.join("run.sh");
    std::fs::write(&path, "echo one\n").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o754)).unwrap();
    let was = std::fs::metadata(&path).unwrap().ino();
    let w = open(&server, &mut log, &mut node, col, &dir, "run.sh");
    type_and(&mut server, &mut log, &mut node, w, "# mine\n", "Put");
    let m = std::fs::metadata(&path).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "# mine\necho one\n");
    assert_eq!(m.mode() & 0o7777, 0o754);
    assert_ne!(m.ino(), was, "written in place");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "something left beside it");
    // the events of our own write, and a look: nothing to do
    assert!(server.pump(&mut log, &node, ServerEvent::File(path.clone())).is_empty());
    assert!(server.pump(&mut log, &node, ServerEvent::Rescan).is_empty());
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    assert!(!node.state.buffer(b).unwrap().stale() && !dirty(&node, w));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Putall tries every file: the ones that can be written are, and each
/// that cannot is said, one line apiece.
#[test]
fn putall_writes_what_it_can_and_says_what_it_could_not() {
    let (mut log, mut node, col, mut server, _rx) = session();
    let dir = tempdir("putall");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    for f in ["a.txt", "b.txt", "sub/c.txt", "d.txt"] {
        std::fs::write(dir.join(f), "one\n").unwrap();
    }
    let wins: Vec<WindowId> = ["a.txt", "b.txt", "sub/c.txt", "d.txt"].iter().map(|f| open(&server, &mut log, &mut node, col, &dir, f)).collect();
    for w in &wins {
        node.select(&mut log, ViewId::Body(*w), 0, 0).unwrap();
        node.insert(&mut log, ViewId::Body(*w), "mine ").unwrap();
    }
    // the first changed under its buffer, the third's directory made
    // somewhere nothing can be written
    std::fs::write(dir.join("a.txt"), "theirs\n").unwrap();
    std::fs::remove_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("sub"), "a file now\n").unwrap();
    node.exec(&mut log, ExecCtx::Top, "Putall").unwrap();
    poll(&mut server, &mut log, &mut node);
    assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "theirs\n");
    assert_eq!(std::fs::read_to_string(dir.join("b.txt")).unwrap(), "mine one\n");
    assert_eq!(std::fs::read_to_string(dir.join("d.txt")).unwrap(), "mine one\n");
    assert_eq!(wins.iter().map(|w| dirty(&node, *w)).collect::<Vec<_>>(), vec![true, false, true, false]);
    let errs: String = node.state.buffers.values().filter(|b| b.kind == WinKind::Errors).map(|b| b.text.to_string()).collect();
    assert!(errs.contains("a.txt: changed on disk since it was read"), "{errs:?}");
    assert!(errs.lines().any(|l| l.contains("sub/c.txt: ")), "{errs:?}");
    let status = node.state.layout.execs.values().last().map(|(_, e)| e.status.clone());
    assert!(matches!(status, Some(ExecStatus::Failed(ref why)) if why.contains("2 files")), "{status:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Stale is said of three things -- what the text was made from, what
/// it is, what is on disk -- and the disk's is recorded each time it
/// changes: a second change under the same edits is the one Put warns
/// of, and a file back as it was read is no longer stale, and is put
/// over unasked.
#[test]
fn a_file_changed_twice_under_edits_is_known_as_it_is_now() {
    let (mut log, mut node, col, mut server, _rx) = session();
    let dir = tempdir("twice");
    let path = dir.join("f.txt");
    std::fs::write(&path, "one\n").unwrap();
    let w = open(&server, &mut log, &mut node, col, &dir, "f.txt");
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    let base = node.state.buffer(b).unwrap().disk_hash.clone();
    node.insert_text(&mut log, b, 0, "mine ").unwrap();
    let change = |server: &mut Server, log: &mut Log, node: &mut Node, text: &str| {
        std::fs::write(&path, text).unwrap();
        let props = server.pump(log, node, ServerEvent::File(path.clone()));
        perform(node, log, props);
    };
    change(&mut server, &mut log, &mut node, "two\n");
    let first = node.state.buffer(b).unwrap().disk_hash.clone();
    assert!(node.state.buffer(b).unwrap().stale() && first != base);
    change(&mut server, &mut log, &mut node, "three\n");
    let buf = node.state.buffer(b).unwrap();
    assert!(buf.stale() && buf.disk_hash != first && buf.disk_hash != base, "the second change is the disk's");
    assert_eq!(buf.clean_hash, base, "and what the text was made from is as it was");
    // back as it was read: not stale, still dirty, and Put asks nothing
    change(&mut server, &mut log, &mut node, "one\n");
    assert!(!node.state.buffer(b).unwrap().stale() && dirty(&node, w));
    assert!(!node.window_verbs(w).contains(&"Get"));
    type_and(&mut server, &mut log, &mut node, w, "", "Put");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine one\n");
    assert!(!dirty(&node, w));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Put over a file that changed on disk since it was read: where what
/// was changed there and here are apart, both are kept -- the file and
/// the buffer are the merge, nothing asked, Undo the file as it was
/// there. Changed in the same lines, it is asked of once, as ever, and
/// the second Put writes over it.
#[test]
fn a_put_over_a_file_changed_elsewhere_keeps_both_changes() {
    let (mut log, mut node, col, mut server, _rx) = session();
    let dir = tempdir("merge");
    let path = dir.join("f.txt");
    let base = "one\ntwo\nthree\nfour\nfive\n";
    std::fs::write(&path, base).unwrap();
    let w = open(&server, &mut log, &mut node, col, &dir, "f.txt");
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    // (a text's hash is the id of the version its bytes are: what it
    // was made from is kept in the store under it)
    assert_eq!(node.state.buffer(b).unwrap().clean_hash.as_deref(), Some(apex_blob::Manifest::of(base.as_bytes()).0.id().hex().as_str()));
    // here: the first line; there: the last, told or not
    node.insert_text(&mut log, b, 0, "mine ").unwrap();
    std::fs::write(&path, "one\ntwo\nthree\nfour\nfive theirs\n").unwrap();
    type_and(&mut server, &mut log, &mut node, w, "", "Put");
    let merged = "mine one\ntwo\nthree\nfour\nfive theirs\n";
    assert_eq!(std::fs::read_to_string(&path).unwrap(), merged, "{:?}", errors_text(&node));
    assert_eq!(body_text(&node, w), merged);
    assert!(!dirty(&node, w) && !node.state.buffer(b).unwrap().stale());
    assert!(errors_text(&node).contains("f.txt: changed on disk since it was read: put with what was changed there"), "{:?}", errors_text(&node));
    // our own write, no change
    assert!(server.pump(&mut log, &node, ServerEvent::File(path.clone())).is_empty());
    // Undo: the file as it was there; again: the text as it was here
    node.undo(&mut log, ViewId::Body(w)).unwrap();
    assert_eq!(body_text(&node, w), "one\ntwo\nthree\nfour\nfive theirs\n");
    node.undo(&mut log, ViewId::Body(w)).unwrap();
    assert_eq!(body_text(&node, w), "mine one\ntwo\nthree\nfour\nfive\n");
    node.redo(&mut log, ViewId::Body(w)).unwrap();
    node.redo(&mut log, ViewId::Body(w)).unwrap();
    assert!(!dirty(&node, w));

    // the same line changed there and here: asked of, then written over
    node.insert_text(&mut log, b, 0, "again ").unwrap();
    std::fs::write(&path, "THEIRS one\ntwo\nthree\nfour\nfive theirs\n").unwrap();
    type_and(&mut server, &mut log, &mut node, w, "", "Put");
    assert!(errors_text(&node).contains("f.txt: changed on disk since it was read; Put again to overwrite, or Get to reload"), "{:?}", errors_text(&node));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "THEIRS one\ntwo\nthree\nfour\nfive theirs\n");
    assert!(dirty(&node, w));
    type_and(&mut server, &mut log, &mut node, w, "", "Put");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), format!("again {merged}"));
    assert!(!dirty(&node, w));

    // a merge that lands on a buffer changed meanwhile: the buffer is
    // told of the file, stale, and keeps what it holds to merge again
    let v = node.state.buffer(b).unwrap().version;
    node.insert_text(&mut log, b, 0, "typed ").unwrap();
    let was = body_text(&node, w);
    perform(&mut node, &mut log, vec![Proposal::Merged { buffer: b, version: v, theirs: apex_server::Read::text("x\n"), merged: "y\n".into(), hash: "merged".into() }]);
    assert_eq!(body_text(&node, w), was);
    assert!(node.state.buffer(b).unwrap().stale() && node.state.buffer(b).unwrap().disk_hash.as_deref() == Some("merged"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A file removed (or renamed away) under its window: the text stays, a
/// clean buffer's too; the window is flagged as one whose file changed,
/// its tag offers Put, and Put asks once before writing it back. A name that never had a
/// file is only a new file.
#[test]
fn a_file_deleted_under_a_window_is_flagged_and_keeps_its_text() {
    let (mut log, mut node, col, mut server, _rx) = session();
    let dir = tempdir("deleted");
    let path = dir.join("f.txt");
    std::fs::write(&path, "one\n").unwrap();
    let w = open(&server, &mut log, &mut node, col, &dir, "f.txt");
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    std::fs::remove_file(&path).unwrap();
    let props = server.pump(&mut log, &node, ServerEvent::File(path.clone()));
    perform(&mut node, &mut log, props);
    assert_eq!(body_text(&node, w), "one\n");
    assert!(node.state.buffer(b).unwrap().stale());
    // (its tag offers to put it back, and not to get what is not there)
    assert!(node.window_verbs(w).contains(&"Put") && !node.window_verbs(w).contains(&"Get"), "{:?}", node.window_verbs(w));
    // told again, nothing more to say
    assert!(server.pump(&mut log, &node, ServerEvent::File(path.clone())).is_empty());
    // Put: once refused, then the file is back
    type_and(&mut server, &mut log, &mut node, w, "mine ", "Put");
    assert!(errors_text(&node).contains("f.txt: no longer on disk; Put again to write it back"), "{:?}", errors_text(&node));
    assert!(!path.exists());
    type_and(&mut server, &mut log, &mut node, w, "", "Put");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine one\n");
    assert!(!node.state.buffer(b).unwrap().stale() && !dirty(&node, w));

    // gone and back as it was (a program that removes a file to write
    // it): as it was
    std::fs::remove_file(&path).unwrap();
    let props = server.pump(&mut log, &node, ServerEvent::File(path.clone()));
    perform(&mut node, &mut log, props);
    assert!(node.state.buffer(b).unwrap().stale());
    std::fs::write(&path, "mine one\n").unwrap();
    let props = server.pump(&mut log, &node, ServerEvent::File(path.clone()));
    perform(&mut node, &mut log, props);
    assert!(!node.state.buffer(b).unwrap().stale() && !dirty(&node, w));
    assert_eq!(body_text(&node, w), "mine one\n");

    // a new name, never a file: not flagged, and Put makes it unasked
    let fresh = dir.join("fresh.txt");
    node.exec(&mut log, ExecCtx::Window(w), "New fresh.txt").unwrap();
    poll(&mut server, &mut log, &mut node);
    let n = node.state.windows.keys().copied().find(|x| node.window_path(*x) == fresh.to_string_lossy()).expect("the new window");
    let nb = node.state.window(n).unwrap().body_buffer().unwrap();
    let props = server.pump(&mut log, &node, ServerEvent::File(fresh.clone()));
    perform(&mut node, &mut log, props);
    assert!(!node.state.buffer(nb).unwrap().stale());
    type_and(&mut server, &mut log, &mut node, n, "new\n", "Put");
    assert_eq!(std::fs::read_to_string(&fresh).unwrap(), "new\n");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A directory's names in columns to fit its window, as acme's
/// `textcolumnate` lays them, by the leader that measures them: on
/// opening and on each Get. The columns are no change to what is on
/// disk: the window is clean, typing and undoing it is clean again, and
/// the daemon looking again finds nothing new.
#[test]
fn a_directory_lists_its_names_in_columns_to_fit_its_window() {
    struct Measured;
    impl tiling::Info for Measured {
        fn font_height(&self) -> i32 {
            17
        }
        fn taglines(&self, _: WindowId, _: i32, maxlines: i32) -> i32 {
            tiling::taglines_rule(1, false, maxlines)
        }
        fn body_font_height(&self, _: WindowId) -> i32 {
            17
        }
        fn body_nlines(&self, _: WindowId, _: i32, maxlines: i32) -> i32 {
            maxlines
        }
        fn columnate(&self, text: &str, width: i32, _mono: bool, tabstop: u32) -> Option<String> {
            let w = |s: &str| s.chars().count() as f32 * 10.;
            Some(listing::columnate(text, width as f32, &listing::Measures { width: &w, zero: 10., space: 10., tabstop }))
        }
    }
    let (mut log, mut node, col, mut server, _rx) = session();
    node.tiling = Box::new(Measured);
    let dir = tempdir("columns");
    let names = ["alpha", "b", "charlie", "d", "echo/", "f"];
    for n in names {
        match n.strip_suffix('/') {
            Some(d) => std::fs::create_dir_all(dir.join(d)).unwrap(),
            None => std::fs::write(dir.join(n), "").unwrap(),
        }
    }
    let listed = names.iter().map(|n| format!("{n}\n")).collect::<String>();
    let w = open(&server, &mut log, &mut node, col, &dir, ".");
    let text = body_text(&node, w);
    assert!(text.contains('\t') && text.lines().count() < names.len(), "{text:?}");
    assert_eq!(listing::names(&text), listed);
    assert!(!dirty(&node, w));
    // the daemon's own listing is the same: nothing new
    let (_, disk) = server.read_path(&dir).unwrap();
    let b = node.state.window(w).unwrap().body_buffer().unwrap();
    assert_eq!(node.state.buffer(b).unwrap().disk_hash, Some(Text::new(&disk).content_hash()));
    // typed into and undone: clean again
    type_and(&mut server, &mut log, &mut node, w, "x", "Undo");
    assert!(!dirty(&node, w));
    // Get: in columns again, and clean
    type_and(&mut server, &mut log, &mut node, w, "", "Get");
    assert_eq!(body_text(&node, w), text);
    assert!(!dirty(&node, w));
    let _ = std::fs::remove_dir_all(&dir);
}

/// What comes of `path`, a file of bytes, having changed: it is read on
/// a thread once it is whole, and only then is anything proposed.
fn changed(server: &mut Server, log: &mut Log, node: &Node, rx: &mut futures::channel::mpsc::UnboundedReceiver<ServerEvent>, path: &std::path::Path) -> Vec<Proposal> {
    assert!(server.pump(log, node, ServerEvent::File(path.to_path_buf())).is_empty(), "read where everyone waits");
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        match rx.try_recv() {
            Ok(ev @ ServerEvent::Settled(_)) => return server.pump(log, node, ev),
            Ok(_) => {}
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    panic!("{}: never settled", path.display());
}

/// A file that is not text opens as itself: a PDF, an image, an SVG,
/// anything with a NUL in it. Its buffer holds its bytes, a version in
/// the host's store (`Buffer::bytes`), not the file as U+FFFD; a change
/// to them is dirty, undone, Put and Got as a text's is, and the file
/// changing on disk is followed or flagged as a text's is. Text in
/// another encoding is text still.
#[test]
fn a_file_that_is_not_text_opens_as_itself() {
    let (mut log, mut node, col, mut server, mut rx) = session();
    let dir = tempdir("media");
    std::fs::write(dir.join("paper.pdf"), b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n1 0 obj\n").unwrap();
    std::fs::write(dir.join("logo.svg"), "<svg xmlns=\"http://www.w3.org/2000/svg\"/>").unwrap();
    std::fs::write(dir.join("shot.png"), b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR").unwrap();
    std::fs::write(dir.join("blob.bin"), b"abc\0def").unwrap();
    std::fs::write(dir.join("latin.txt"), b"caf\xe9\n").unwrap();
    // an SVG is text, its window a picture drawn of it, read only there
    let svg = open(&server, &mut log, &mut node, col, &dir, "logo.svg");
    assert_eq!((body_text(&node, svg).as_str(), node.is_bytes(svg), node.is_picture(svg), dirty(&node, svg)), ("<svg xmlns=\"http://www.w3.org/2000/svg\"/>", false, true, false));
    assert!(node.read_only(ViewId::Body(svg)));
    for name in ["paper.pdf", "shot.png", "blob.bin"] {
        let w = open(&server, &mut log, &mut node, col, &dir, name);
        assert_eq!((node.window_kind(w), body_text(&node, w).as_str(), dirty(&node, w), node.is_bytes(w)), (WinKind::File, "", false, true), "{name}");
        let held = node.bytes_of(w).unwrap();
        let bytes = std::fs::read(dir.join(name)).unwrap();
        assert_eq!((held.id.clone(), held.len), (apex_blob::Manifest::of(&bytes).0.id().hex(), bytes.len() as u64), "{name}");
        assert_eq!(node.window_path(w), dir.join(name).display().to_string());
    }
    let latin = open(&server, &mut log, &mut node, col, &dir, "latin.txt");
    assert_eq!((node.window_kind(latin), body_text(&node, latin).as_str()), (WinKind::File, "caf\u{fffd}\n"));
    // B3 again finds the window there is
    let pdf = open(&server, &mut log, &mut node, col, &dir, "paper.pdf");
    assert_eq!(node.state.windows.values().filter(|w| node.window_path(w.id).ends_with("paper.pdf")).count(), 1);
    // `paper.pdf:3` is its page 3, as the client shows it (`Pane::scroll`),
    // however it is come to: opened at it, or gone to
    let scroll = |node: &Node| node.state.window(pdf).unwrap().pane.scroll;
    perform(&mut node, &mut log, vec![server.open_file(col, None, &dir, "paper.pdf", Some(3)).unwrap()]);
    assert_eq!(scroll(&node), Some(Scroll::Line(3)));
    let path = dir.join("paper.pdf").display().to_string();
    node.land(&mut log, &Loc { session: None, name: path.clone(), pos: Pos::Line(12) }).unwrap();
    assert_eq!(scroll(&node), Some(Scroll::Line(12)));
    // and what is written on it is untouched by it
    assert_eq!(body_text(&node, pdf), "");
    // a reference names it by its path
    assert_eq!(node.name_of(pdf), path);
    // its table of contents, as its client read it: its outline, each
    // entry at its page; `paper.pdf:@results` is that entry's page, and
    // its row's reference says so
    let item = |level: u8, title: &str, at: usize, id: &str| apex_core::OutlineItem { level, title: title.into(), at, id: Some(id.into()), ..Default::default() };
    let by = node.attachment;
    perform(&mut node, &mut log, vec![Proposal::PageOutline { window: pdf.into(), by, items: Some(vec![item(1, "Introduction", 1, "introduction"), item(1, "Results", 7, "results")]), show: Default::default() }]);
    let entries = apex_server::outline::of(&node, pdf.into(), 0).unwrap();
    assert_eq!(entries.iter().map(|e| e.at).collect::<Vec<_>>(), vec![apex_server::outline::At::Sheet(1), apex_server::outline::At::Sheet(7)]);
    node.land(&mut log, &Loc { session: None, name: path.clone(), pos: Pos::Addr("@results".into()) }).unwrap();
    assert_eq!(scroll(&node), Some(Scroll::Line(7)));
    assert_eq!(node.reference_to(pdf, entries[1].id.as_deref()).as_deref(), Some(format!("{path}:@results").as_str()));
    // (and what is written on it is no place its outline is)
    assert!(node.sections(pdf).is_empty());
    // what is written on it, `%notes`: text of its own beside it
    perform(&mut node, &mut log, vec![Proposal::Face { window: pdf, by, body: apex_server::proposal::FaceBody::Scratch { name: path.clone(), text: "1 the words\n".into() }, name: "notes".into() }]);
    let notes = node.state.window(pdf).unwrap().faces.iter().find(|f| f.name == "notes").map(|f| apex_core::FaceRef::of(pdf, f.id)).unwrap();
    assert!(node.is_bytes(pdf) && !node.is_bytes(notes) && node.kind_of(notes) == WinKind::File);
    perform(&mut node, &mut log, vec![Proposal::Unface { face: notes }]);
    // a change made in a client (a highlight): a version the host has,
    // the buffer's -- dirty, undone, done again, and put
    let b = node.state.window(pdf).unwrap().body_buffer().unwrap();
    let was = node.bytes_of(pdf).unwrap().clone();
    let marked = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n1 0 obj\n2 0 obj << /Subtype /Highlight >>\n".to_vec();
    let (id, _) = server.blobs.add(&marked).unwrap();
    let now = apex_core::buffer::Bytes { id: id.hex(), len: marked.len() as u64 };
    node.set_bytes(&mut log, b, now.clone()).unwrap();
    assert!(dirty(&node, pdf) && node.bytes_of(pdf) == Some(&now));
    node.undo(&mut log, ViewId::Body(pdf)).unwrap();
    assert!(!dirty(&node, pdf) && node.bytes_of(pdf) == Some(&was), "back to the file's");
    node.redo(&mut log, ViewId::Body(pdf)).unwrap();
    assert!(dirty(&node, pdf));
    type_and(&mut server, &mut log, &mut node, pdf, "", "Put");
    assert_eq!(std::fs::read(dir.join("paper.pdf")).unwrap(), marked);
    assert!(!dirty(&node, pdf), "{:?}", errors_text(&node));
    // a change made on the bytes, not in them (a mark): the buffer's at
    // once, dirty. The host cannot make the bytes of it, so Put asks a
    // client to (`pdfput`), and writes nothing; made into a version by
    // one (`Node::bake`), it is put
    let mark = apex_core::buffer::Made::Add(apex_core::buffer::Annot { page: 1, quote: "words".into(), note: String::new() });
    node.make(&mut log, b, mark).unwrap();
    assert!(dirty(&node, pdf) && node.bytes_of(pdf) == Some(&now));
    node.exec(&mut log, ExecCtx::Window(pdf), "Put").unwrap();
    let asked = server.poll_execs(&mut log, &node);
    assert!(asked.iter().any(|p| matches!(p, Proposal::ClientDo { verb, args } if verb == "pdfput" && *args == pdf.0.to_string())), "{asked:?}");
    perform(&mut node, &mut log, asked.into_iter().filter(|p| !matches!(p, Proposal::ClientDo { .. })).collect());
    assert_eq!(std::fs::read(dir.join("paper.pdf")).unwrap(), marked);
    let baked = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n1 0 obj\n2 0 obj << /Subtype /Highlight >>\n3 0 obj\n".to_vec();
    let (id, _) = server.blobs.add(&baked).unwrap();
    node.bake(&mut log, b, apex_core::buffer::Bytes { id: id.hex(), len: baked.len() as u64 }).unwrap();
    assert!(node.state.buffer(b).unwrap().made.is_empty() && dirty(&node, pdf));
    type_and(&mut server, &mut log, &mut node, pdf, "", "Put");
    assert_eq!(std::fs::read(dir.join("paper.pdf")).unwrap(), baked);
    assert!(!dirty(&node, pdf), "{:?}", errors_text(&node));
    // (Undo takes the mark back and its baking with it: the file's as it was)
    node.undo(&mut log, ViewId::Body(pdf)).unwrap();
    assert!(dirty(&node, pdf) && node.bytes_of(pdf) == Some(&now) && node.state.buffer(b).unwrap().made.is_empty());
    node.redo(&mut log, ViewId::Body(pdf)).unwrap();
    assert!(!dirty(&node, pdf));
    let now = node.bytes_of(pdf).unwrap().clone();
    // our own write is no change; another's, the buffer follows when it
    // is clean, and is flagged stale when it is not
    let file = dir.join("paper.pdf");
    assert!(changed(&mut server, &mut log, &node, &mut rx, &file).is_empty());
    std::fs::write(&file, b"%PDF-1.7\nrewritten on the host\n%%EOF\n").unwrap();
    let props = changed(&mut server, &mut log, &node, &mut rx, &file);
    perform(&mut node, &mut log, props);
    // (and again: one step back to the PDF marked here, however often)
    let steps = node.state.buffer(b).unwrap().undo.len();
    let between = node.bytes_of(pdf).unwrap().id.clone();
    std::fs::write(&file, b"%PDF-1.7\nrewritten again on the host\n%%EOF\n").unwrap();
    let props = changed(&mut server, &mut log, &node, &mut rx, &file);
    perform(&mut node, &mut log, props);
    let buf = node.state.buffer(b).unwrap();
    assert!(buf.undo.len() == steps && !buf.versions().contains(&between.as_str()) && buf.versions().contains(&now.id.as_str()));
    let on_disk = apex_blob::Manifest::of(&std::fs::read(&file).unwrap()).0.id().hex();
    assert!(!dirty(&node, pdf) && node.bytes_of(pdf).unwrap().id == on_disk);
    // one that never came to its end (what wrote it died): what is held
    // stays, and is stale; whole after all, it is followed
    let half = b"%PDF-1.7\nrewritten on the ho".to_vec();
    std::fs::write(&file, &half).unwrap();
    let (id, manifest) = server.blobs.add(&half).unwrap();
    let said = apex_server::settle::Settled { path: file.clone(), stamp: apex_server::settle::stamp(&file), said: apex_blob::wire::Said::Version { id, manifest }, whole: false, restless: false };
    let props = server.pump(&mut log, &node, ServerEvent::Settled(Box::new(said)));
    perform(&mut node, &mut log, props);
    assert!(node.state.buffer(b).unwrap().stale() && !dirty(&node, pdf) && node.bytes_of(pdf).unwrap().id == on_disk);
    std::fs::write(&file, b"%PDF-1.7\nrewritten again on the host\n%%EOF\n").unwrap();
    let props = changed(&mut server, &mut log, &node, &mut rx, &file);
    perform(&mut node, &mut log, props);
    assert!(!node.state.buffer(b).unwrap().stale() && node.bytes_of(pdf).unwrap().id == on_disk);
    node.set_bytes(&mut log, b, now.clone()).unwrap();
    std::fs::write(&file, b"%PDF-1.7\nand again\n%%EOF\n").unwrap();
    let props = changed(&mut server, &mut log, &node, &mut rx, &file);
    perform(&mut node, &mut log, props);
    assert!(node.state.buffer(b).unwrap().stale() && node.bytes_of(pdf) == Some(&now));
    // what the change here was made from is kept, the disk's moved on
    let theirs = apex_blob::Manifest::of(&std::fs::read(&file).unwrap()).0.id().hex();
    let buf = node.state.buffer(b).unwrap();
    assert_eq!((buf.clean_hash.as_deref(), buf.disk_hash.as_deref()), (Some(on_disk.as_str()), Some(theirs.as_str())));
    // a merge, as the client makes one (`PdfChange::Merge`): the disk's
    // version, clean, and the merged over it -- put with nothing to ask
    let merged = b"%PDF-1.7\nand again, and marked here\n".to_vec();
    let (mid, _) = server.blobs.add(&merged).unwrap();
    let len = std::fs::metadata(&file).unwrap().len();
    perform(&mut node, &mut log, vec![Proposal::Reread { buffer: b, version: None, read: apex_server::Read::Bytes(apex_core::buffer::Bytes { id: theirs.clone(), len }) }]);
    node.set_bytes(&mut log, b, apex_core::buffer::Bytes { id: mid.hex(), len: merged.len() as u64 }).unwrap();
    assert!(dirty(&node, pdf) && !node.state.buffer(b).unwrap().stale());
    type_and(&mut server, &mut log, &mut node, pdf, "", "Put");
    assert_eq!(std::fs::read(&file).unwrap(), merged, "{:?}", errors_text(&node));
    assert!(!dirty(&node, pdf) && node.state.buffer(b).unwrap().clean_hash.as_deref() == Some(mid.hex().as_str()));
    // Get: the file as it is, whatever was held
    type_and(&mut server, &mut log, &mut node, pdf, "", "Get");
    let on_disk = apex_blob::Manifest::of(&std::fs::read(&file).unwrap()).0.id().hex();
    assert!(!dirty(&node, pdf) && !node.state.buffer(b).unwrap().stale() && node.bytes_of(pdf).unwrap().id == on_disk);
    let _ = std::fs::remove_dir_all(&dir);
}
