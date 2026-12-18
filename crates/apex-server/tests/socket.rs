//! The attach protocol end to end: a daemon on a thread, clients over a
//! Unix socket.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use apex_core::*;
use apex_server::daemon::Daemon;
use apex_server::proto::ClientMsg;
use apex_server::remote::Remote;

fn daemon() -> PathBuf {
    let path = socket_path();
    let p = path.clone();
    std::thread::spawn(move || Daemon::run_with(&p, "main", None).unwrap());
    let deadline = Instant::now() + Duration::from_secs(5);
    while !path.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    path
}

/// A socket path no other test uses.
fn socket_path() -> PathBuf {
    // pid plus a counter: the clock is too coarse to tell parallel tests apart
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    std::env::temp_dir().join(format!("apex-socket-test-{}-{n}.sock", std::process::id()))
}

/// Pump messages until `done` or the deadline.
fn wait(r: &mut Remote, mut done: impl FnMut(&Remote) -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if done(r) {
            return true;
        }
        match r.step(Duration::from_millis(20)) {
            Ok(_) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => break,
        }
    }
    done(r)
}

fn body(r: &Remote, w: WindowId) -> String {
    let b = r.node.state.window(w).unwrap().body_buffer().unwrap();
    r.node.state.buffer(b).unwrap().text.to_string()
}

#[test]
fn attach_edit_ack_and_reattach() {
    let sock = daemon();
    let mut c = Remote::connect(&sock, "main", "c1").unwrap();
    assert_eq!(c.attachment(), AttachmentId(1));
    // the daemon laid the session out; the UI leads Layout from here
    let col = c.node.state.layout.cols[0].id;
    let w = c.node.new_window(&mut c.log, col, "scratch", "hello\n").unwrap();
    let v = ViewId::Body(w);
    c.node.select(&mut c.log, v, 5, 5).unwrap();
    c.node.insert(&mut c.log, v, " world").unwrap();
    c.flush();
    let b = c.node.view_buffer(v).unwrap();
    let want = c.log.last_seq(Shard::Buffer(b));
    assert!(wait(&mut c, |r| r.acked(Shard::Buffer(b)) == want), "ack for {want}");
    // the metalog came back: our leases are recorded there too
    assert!(wait(&mut c, |r| r.node.state.meta.leases.get(&Shard::Buffer(b)).map(|l| l.holder) == Some(AttachmentId(1))));

    // a second client attaches and sees the same buffers and windows
    let c2 = Remote::connect(&sock, "main", "c2").unwrap();
    assert_eq!(c2.attachment(), AttachmentId(2));
    assert_eq!(body(&c2, w), "hello world\n");
    assert_eq!(c2.node.state.windows.keys().collect::<Vec<_>>(), c.node.state.windows.keys().collect::<Vec<_>>());
    // it holds the leases now; the first client is fenced at the server
    assert_eq!(c2.log.lease(Shard::Buffer(b)).unwrap().holder, AttachmentId(2));
    let mut c2 = c2;
    c2.node.select(&mut c2.log, v, 0, 0).unwrap();
    c2.node.insert(&mut c2.log, v, "> ").unwrap();
    c2.flush();
    let want = c2.log.last_seq(Shard::Buffer(b));
    assert!(wait(&mut c2, |r| r.acked(Shard::Buffer(b)) == want));
    assert_eq!(body(&c2, w), "> hello world\n");
}

#[test]
fn execs_and_terminals_over_the_socket() {
    let sock = daemon();
    let mut c = Remote::connect(&sock, "main", "c1").unwrap();
    let col = c.node.state.layout.cols[0].id;
    let dir = std::env::temp_dir().join(format!("apex-socket-files-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("f.txt");
    std::fs::write(&path, "one\ntwo\n").unwrap();

    // open a file: a proposal comes back and the client makes the window
    c.send(&ClientMsg::OpenFile { col, ctx: ExecCtx::Top, name: path.to_string_lossy().to_string() });
    assert!(wait(&mut c, |r| r.node.state.windows.len() == 1));
    let w = *c.node.state.windows.keys().next().unwrap();
    assert_eq!(body(&c, w), "one\ntwo\n");

    // edit and Put: the server writes the file and proposes Clean
    let v = ViewId::Body(w);
    c.node.select(&mut c.log, v, 0, 0).unwrap();
    c.node.insert(&mut c.log, v, "zero\n").unwrap();
    c.node.exec(&mut c.log, ExecCtx::Window(w), "Put").unwrap();
    c.flush();
    let b = c.node.view_buffer(v).unwrap();
    assert!(wait(&mut c, |r| !r.node.state.buffer(b).unwrap().dirty()));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "zero\none\ntwo\n");

    // a pipe through the shell
    c.node.select(&mut c.log, v, 0, 13).unwrap();
    c.node.exec(&mut c.log, ExecCtx::Window(w), "|sort").unwrap();
    c.flush();
    assert!(wait(&mut c, |r| body(r, w) == "one\ntwo\nzero\n"), "body: {}", body(&c, w));

    // a terminal: pinned shard led by the server, streamed to us
    c.node.exec(&mut c.log, ExecCtx::Top, "Newterm").unwrap();
    c.flush();
    assert!(wait(&mut c, |r| r.node.state.windows.values().any(|w| matches!(w.body, Body::Term(_)))));
    let t = c.node.state.windows.values().find_map(|w| match w.body {
        Body::Term(t) => Some(t),
        _ => None,
    }).unwrap();
    for ch in "echo apex-sock-$((6*7))\r".chars() {
        c.send(&ClientMsg::TermKey { term: t, key: apex_server::TermKey { key: ch.to_string(), text: Some(ch.to_string()), shift: false, control: false, alt: false } });
    }
    let grid = |r: &Remote| {
        r.node.state.terms.get(&t).map(|t| t.grid.iter().map(|r| r.iter().map(|c| c.ch).collect::<String>()).collect::<Vec<_>>().join("\n")).unwrap_or_default()
    };
    assert!(wait(&mut c, |r| grid(r).contains("apex-sock-42")), "grid:\n{}\nterms: {:?} applied: {:?} leases: {:?}", grid(&c), c.node.state.terms.keys().collect::<Vec<_>>(), c.node.state.applied, c.log.lease(Shard::Term(t)));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A terminal copy puts the text on the clipboard of the UI that copied,
/// every time, even when the snarf buffer holds it already; another UI
/// on the session keeps its own clipboard.
#[test]
fn a_terminal_copy_reaches_the_copiers_clipboard_alone() {
    let sock = daemon();
    let mut a = Remote::connect(&sock, "main", "a").unwrap();
    let mut b = Remote::connect(&sock, "main", "b").unwrap();
    // b attached last and leads: the terminal is made through it
    b.node.exec(&mut b.log, ExecCtx::Top, "Newterm").unwrap();
    b.flush();
    let term = |r: &Remote| r.node.state.windows.values().find_map(|w| match w.body {
        Body::Term(t) => Some(t),
        _ => None,
    });
    assert!(wait(&mut b, |r| term(r).is_some()));
    assert!(wait(&mut a, |r| term(r).is_some()));
    let t = term(&a).unwrap();
    for ch in "echo tt-copy-$((6*7))\r".chars() {
        a.send(&ClientMsg::TermKey { term: t, key: apex_server::TermKey { key: ch.to_string(), text: Some(ch.to_string()), shift: false, control: false, alt: false } });
    }
    // the output's row, as a history line
    let line = |r: &Remote| {
        let term = r.node.state.terms.get(&t)?;
        let row = term.grid.iter().position(|row| row.iter().map(|c| c.ch).collect::<String>().trim_end() == "tt-copy-42")?;
        Some(term.top + row as u64)
    };
    assert!(wait(&mut a, |r| line(r).is_some()));
    let l = line(&a).unwrap();
    for _ in 0..2 {
        a.send(&ClientMsg::TermText { term: t, p0: (0, l), p1: (0, l + 1) });
        assert!(wait(&mut a, |r| !r.link.clips.is_empty()));
        assert_eq!(a.link.clips.drain(..).collect::<Vec<_>>(), vec!["tt-copy-42\n".to_string()]);
        assert!(wait(&mut b, |r| r.node.state.layout.snarf == "tt-copy-42\n"));
    }
    // b has seen both snarfs land; nothing came for its clipboard
    assert!(wait(&mut a, |r| r.node.state.layout.snarf == "tt-copy-42\n"));
    b.step(Duration::from_millis(100)).ok();
    assert!(b.link.clips.is_empty(), "b's clips: {:?}", b.link.clips);
}

#[test]
fn a_tool_works_on_a_headless_session_and_a_ui_takes_over() {
    use apex_server::Proposal;
    let sock = daemon();
    // no UI: the daemon leads; a tool attaches and proposes
    let mut tool = Remote::connect_as(&sock, "main", "tool", AttachmentKind::Tool).unwrap();
    let ten = Duration::from_secs(10);
    // a third column (a session starts with two), through the leader
    // (the daemon)
    tool.propose(Proposal::Exec { ctx: ExecCtx::Top, text: "Newcol".into() }, ten).unwrap();
    assert!(wait(&mut tool, |r| r.node.state.layout.cols.len() == 3));
    let col = tool.node.state.layout.cols[2].id;
    let dir = std::env::temp_dir().join(format!("apex-headless-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("h.txt");
    std::fs::write(&path, "b\na\n").unwrap();
    tool.send(&ClientMsg::OpenFile { col, ctx: ExecCtx::Top, name: path.to_string_lossy().to_string() });
    // (Newcol made an empty window too, as acme's does)
    let named = |r: &Remote| r.node.state.windows.keys().copied().find(|w| r.node.window_path(*w).ends_with("h.txt"));
    assert!(wait(&mut tool, |r| named(r).is_some()));
    let w = named(&tool).unwrap();
    // an Edit program, then Put, both by proposal
    let made = tool.propose(Proposal::Edit { window: w.into(), program: ",x/a/ c/A/".into() }, ten).unwrap();
    assert_eq!(made, Some(w));
    assert!(wait(&mut tool, |r| body(r, w) == "b\nA\n"), "body: {:?}", body(&tool, w));
    tool.propose(Proposal::Exec { ctx: ExecCtx::Window(w), text: "Put".into() }, ten).unwrap();
    assert!(wait(&mut tool, |_| std::fs::read_to_string(&path).unwrap() == "b\nA\n"));
    // now a UI attaches: it takes the leases and sees the tool's work
    let mut ui = Remote::connect(&sock, "main", "ui").unwrap();
    assert_eq!(body(&ui, w), "b\nA\n");
    assert_eq!(ui.log.lease(Shard::Buffer(ui.node.view_buffer(ViewId::Body(w)).unwrap())).unwrap().holder, ui.attachment());
    // the tool's next proposal goes through the UI, which applies it and
    // answers; the tool sees the selection stream back
    let v = ViewId::Body(w);
    let id = tool.link.propose(Proposal::Select { view: v, q0: 0, q1: 1 });
    assert!(wait(&mut ui, |r| r.node.selection(v).ok() == Some((0, 1))));
    assert!(wait(&mut tool, |r| r.link.applied.contains_key(&id)));
    // a Select names no window: moving dot is not a look into it
    assert_eq!(tool.link.applied.remove(&id).unwrap(), Ok(None));
    assert!(wait(&mut tool, |r| r.node.selection(v).ok() == Some((0, 1))));
    // the UI goes away: leases return to the daemon, which leads again
    drop(ui);
    assert!(wait(&mut tool, |r| r.node.state.meta.leases.get(&Shard::Layout).map(|l| l.holder) == Some(SERVER)));
    tool.propose(Proposal::Exec { ctx: ExecCtx::Window(w), text: "Del".into() }, ten).unwrap();
    assert!(wait(&mut tool, |r| named(r).is_none()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sessions_are_listed_and_made() {
    let sock = daemon();
    let mut c = Remote::connect_as(&sock, "main", "t", AttachmentKind::Tool).unwrap();
    c.send(&ClientMsg::ListSessions);
    assert!(wait(&mut c, |r| r.link.sessions.as_ref().is_some_and(|v| v.iter().map(|s| s.label.as_str()).collect::<Vec<_>>() == ["main"])));
    c.send(&ClientMsg::NewSession { name: "two".into(), dir: None });
    assert!(wait(&mut c, |r| r.link.sessions.as_ref().map(|s| s.len()) == Some(2)));
    let mut two = Remote::connect(&sock, "two", "ui").unwrap();
    let col = two.node.state.layout.cols[0].id;
    two.node.new_window(&mut two.log, col, "only-in-two", "").unwrap();
    two.flush();
    assert!(wait(&mut two, |r| r.acked(Shard::Layout) >= 1));
    // "main" is untouched
    assert!(wait(&mut c, |r| r.node.state.windows.is_empty()));
}

#[test]
fn the_watcher_reloads_clean_buffers_and_flags_dirty_ones() {
    let sock = daemon();
    let mut c = Remote::connect(&sock, "main", "ui").unwrap();
    let col = c.node.state.layout.cols[0].id;
    let dir = std::env::temp_dir().join(format!("apex-watch-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("w.txt");
    std::fs::write(&path, "one\n").unwrap();
    c.send(&ClientMsg::OpenFile { col, ctx: ExecCtx::Top, name: path.to_string_lossy().to_string() });
    assert!(wait(&mut c, |r| r.node.state.windows.len() == 1));
    let w = *c.node.state.windows.keys().next().unwrap();
    let b = c.node.view_buffer(ViewId::Body(w)).unwrap();
    // clean buffer, disk changes: the buffer follows. At once, before
    // the OS has started the watch on a new directory: a change the
    // watch missed is found when the file is next looked at
    std::fs::write(&path, "two\n").unwrap();
    assert!(wait(&mut c, |r| body(r, w) == "two\n"), "{:?}, stale: {}", body(&c, w), c.node.state.buffer(b).unwrap().stale());
    assert_eq!(body(&c, w), "two\n");
    assert!(!c.node.state.buffer(b).unwrap().dirty());

    // dirty buffer, disk changes: stale, and Put refuses once
    let v = ViewId::Body(w);
    c.node.select(&mut c.log, v, 0, 0).unwrap();
    c.node.insert(&mut c.log, v, "mine ").unwrap();
    c.flush();
    std::fs::write(&path, "three\n").unwrap();
    assert!(wait(&mut c, |r| r.node.state.buffer(b).unwrap().stale()));
    assert_eq!(body(&c, w), "mine two\n");
    c.node.exec(&mut c.log, ExecCtx::Window(w), "Put").unwrap();
    c.flush();
    assert!(wait(&mut c, |r| r.node.state.buffers.values().any(|b| b.kind == apex_core::WinKind::Errors && b.text.to_string().contains("changed on disk since it was read"))));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "three\n");
    c.node.exec(&mut c.log, ExecCtx::Window(w), "Put").unwrap();
    c.flush();
    assert!(wait(&mut c, |r| !r.node.state.buffer(b).unwrap().dirty()));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine two\n");
    assert!(!c.node.state.buffer(b).unwrap().stale());
    // our own write did not bounce back as a change
    std::thread::sleep(Duration::from_millis(500));
    let _ = c.step(Duration::from_millis(100));
    assert_eq!(body(&c, w), "mine two\n");
    assert!(!c.node.state.buffer(b).unwrap().stale());
    // Get on a stale buffer reloads it
    std::fs::write(&path, "four\n").unwrap();
    c.node.select(&mut c.log, v, 0, 0).unwrap();
    c.node.insert(&mut c.log, v, "x").unwrap();
    c.flush();
    assert!(wait(&mut c, |r| r.node.state.buffer(b).unwrap().stale()));
    // acme's get: a dirty window is asked once ("modified"), then reloads
    c.node.exec(&mut c.log, ExecCtx::Window(w), "Get").unwrap();
    c.flush();
    assert!(wait(&mut c, |r| r.node.state.buffers.values().any(|b| b.kind == apex_core::WinKind::Errors && b.text.to_string().contains("w.txt modified"))));
    assert_ne!(body(&c, w), "four\n");
    c.node.exec(&mut c.log, ExecCtx::Window(w), "Get").unwrap();
    c.flush();
    assert!(wait(&mut c, |r| body(r, w) == "four\n" && !r.node.state.buffer(b).unwrap().stale()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn selection_and_scroll_position_survive_reattach() {
    let sock = daemon();
    let mut c = Remote::connect(&sock, "main", "first").unwrap();
    let col = c.node.state.layout.cols[0].id;
    let text: String = (0..200).map(|i| format!("line {i}\n")).collect();
    let w = c.node.new_window(&mut c.log, col, "long", &text).unwrap();
    let v = ViewId::Body(w);
    c.node.select(&mut c.log, v, 700, 712).unwrap();
    let origin = c.node.state.buffer(c.node.view_buffer(v).unwrap()).unwrap().text.line_start(100);
    c.node.set_origin(&mut c.log, v, origin).unwrap();
    // what the UI does on every frame
    c.flush();
    let b = c.node.view_buffer(v).unwrap();
    let want = c.log.last_seq(Shard::Buffer(b));
    assert!(wait(&mut c, |r| r.acked(Shard::Buffer(b)) == want));
    drop(c);

    let again = Remote::connect(&sock, "main", "second").unwrap();
    assert_eq!(again.node.selection(v).unwrap(), (700, 712));
    let view = again.node.state.buffer(b).unwrap().views[&v];
    assert_eq!(view.origin, origin);
    assert_eq!(again.node.state.layout.cols[0].wins.len(), 1);
}

#[test]
fn the_daemon_says_its_build_first_and_stops_when_told() {
    let sock = daemon();
    // the first frame on any connection is the build id
    let mut s = std::os::unix::net::UnixStream::connect(&sock).unwrap();
    apex_server::proto::write_frame(&mut s, &apex_server::proto::ClientMsg::ListSessions).unwrap();
    let mut r = std::io::BufReader::new(s);
    let first = apex_server::proto::read_frame::<_, apex_server::proto::ServerMsg>(&mut r).unwrap().unwrap();
    match first {
        apex_server::proto::ServerMsg::Build { protocol, id } => {
            assert_eq!(protocol, apex_server::proto::PROTOCOL);
            assert_eq!(id, apex_server::BUILD_ID);
        }
        other => panic!("first frame: {other:?}"),
    }
    drop(r);
    // stop: the daemon goes, and takes its socket with it
    apex_server::remote::stop(&sock).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::os::unix::net::UnixStream::connect(&sock).is_ok() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(std::os::unix::net::UnixStream::connect(&sock).is_err(), "daemon still answers");
}

/// A daemon started on a path another daemon serves refuses, and leaves
/// the one there reachable; so does one started where something that
/// holds no lock (an older apex) answers.
#[test]
fn a_second_daemon_on_a_live_socket_refuses() {
    let sock = daemon();
    let e = Daemon::run_with(&sock, "second", None).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::AddrInUse);
    assert_eq!(e.to_string(), format!("a daemon is already serving {}", sock.display()));
    let labels: Vec<String> = apex_server::remote::list_sessions(&sock).unwrap().into_iter().map(|s| s.label).collect();
    assert_eq!(labels, vec!["main".to_string()]);
    apex_server::remote::stop(&sock).unwrap();

    let other = socket_path();
    let _l = std::os::unix::net::UnixListener::bind(&other).unwrap();
    let e = Daemon::run_with(&other, "second", None).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::AddrInUse);
    assert!(std::os::unix::net::UnixStream::connect(&other).is_ok(), "the listener's socket was taken");
    let _ = std::fs::remove_file(&other);
}

/// A socket file nobody listens on is stale: a daemon takes its place.
#[test]
fn a_daemon_replaces_a_stale_socket() {
    let sock = socket_path();
    drop(std::os::unix::net::UnixListener::bind(&sock).unwrap());
    assert!(sock.exists());
    let p = sock.clone();
    let d = std::thread::spawn(move || Daemon::run_with(&p, "main", None));
    let deadline = Instant::now() + Duration::from_secs(5);
    while apex_server::remote::list_sessions(&sock).is_err() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    let labels: Vec<String> = apex_server::remote::list_sessions(&sock).unwrap().into_iter().map(|s| s.label).collect();
    assert_eq!(labels, vec!["main".to_string()]);
    apex_server::remote::stop(&sock).unwrap();
    d.join().unwrap().unwrap();
    assert!(!sock.exists());
}

/// A daemon on its way out removes its socket path only while the path
/// still names its own socket.
#[test]
fn a_stopping_daemon_leaves_a_socket_not_its_own() {
    use std::os::unix::net::{UnixListener, UnixStream};
    let sock = socket_path();
    let p = sock.clone();
    let d = std::thread::spawn(move || Daemon::run_with(&p, "main", None));
    let deadline = Instant::now() + Duration::from_secs(5);
    while UnixStream::connect(&sock).is_err() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut conn = UnixStream::connect(&sock).unwrap();
    // someone else's socket on the path now
    std::fs::remove_file(&sock).unwrap();
    let theirs = UnixListener::bind(&sock).unwrap();
    apex_server::proto::write_frame(&mut conn, &ClientMsg::Stop).unwrap();
    d.join().unwrap().unwrap();
    assert!(sock.exists(), "the daemon removed a socket not its own");
    assert!(UnixStream::connect(&sock).is_ok());
    drop(theirs);
    let _ = std::fs::remove_file(&sock);
}

/// acme's B3 expansion happens on the server: a click anywhere in
/// `sub/f.txt:2:1` opens sub/f.txt at line 2 (the name before the colon
/// is a file here), and a click on a word that names no file looks.
#[test]
fn b3_expands_as_acme_does_where_the_files_are() {
    let dir = std::env::temp_dir().join(format!("apex-expand-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("sub/f.txt"), "l1\nl2\nl3\n").unwrap();
    let notes = dir.join("notes");
    std::fs::write(&notes, "see sub/f.txt:2:1 here\nplain words\n").unwrap();
    let sock = daemon();
    let mut ui = Remote::connect(&sock, "main", "ui").unwrap();
    let col = ui.node.state.layout.cols[0].id;
    ui.send(&ClientMsg::OpenFile { col, ctx: ExecCtx::Top, name: notes.display().to_string() });
    let find = |r: &Remote, suffix: &str| r.node.state.windows.keys().copied().find(|w| r.node.window_path(*w).ends_with(suffix));
    assert!(wait(&mut ui, |r| find(r, "/notes").is_some()));
    let w = find(&ui, "/notes").unwrap();
    let b = ui.node.state.window(w).unwrap().body_buffer().unwrap();
    // the target open already (a bare Remote does not open files on a
    // Goto; the app does), its selection at the top
    ui.send(&ClientMsg::OpenFile { col, ctx: ExecCtx::Top, name: dir.join("sub/f.txt").display().to_string() });
    assert!(wait(&mut ui, |r| find(r, "sub/f.txt").is_some()));
    let f = find(&ui, "sub/f.txt").unwrap();
    // a click on "sub", on "f.txt", on "2": the file, at line 2
    for q in [5, 10, 14] {
        ui.propose(apex_server::Proposal::Select { view: ViewId::Body(f), q0: 0, q1: 0 }, Duration::from_secs(5)).unwrap();
        ui.send(&ClientMsg::Plumb { ctx: ExecCtx::Window(w), text: "x".into(), dir: None, edit_only: false, dry: false, at: Some(Span { buffer: b, q0: q, q1: q }), sel: None, alt: None, reverse: false, verb: None });
        assert!(wait(&mut ui, |r| r.node.selection(ViewId::Body(f)).ok().map(|s| s.0) == Some(3)), "at {q}: line 2, selection {:?}", ui.node.selection(ViewId::Body(f)));
    }
    // a word naming no file is looked for: the next "words" is selected
    ui.propose(apex_server::Proposal::Select { view: ViewId::Body(w), q0: 0, q1: 0 }, Duration::from_secs(5)).unwrap();
    ui.send(&ClientMsg::Plumb { ctx: ExecCtx::Window(w), text: "x".into(), dir: None, edit_only: false, dry: false, at: Some(Span { buffer: b, q0: 30, q1: 30 }), sel: None, alt: None, reverse: false, verb: None });
    assert!(wait(&mut ui, |r| r.node.selection(ViewId::Body(w)).ok() == Some((29, 34))), "looked: {:?}", ui.node.selection(ViewId::Body(w)));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A directory window lists the directory anew when it changes, as a
/// clean file follows the disk; edited, it goes stale instead (the
/// orange handle, Get in the tag), and Get lists it again.
#[test]
fn directory_windows_refresh_or_go_stale() {
    let sock = daemon();
    let mut c = Remote::connect(&sock, "main", "ui").unwrap();
    let col = c.node.state.layout.cols[0].id;
    let dir = std::env::temp_dir().join(format!("apex-dirwatch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    c.send(&ClientMsg::OpenFile { col, ctx: ExecCtx::Top, name: dir.to_string_lossy().to_string() });
    assert!(wait(&mut c, |r| r.node.state.windows.len() == 1));
    let w = *c.node.state.windows.keys().next().unwrap();
    let b = c.node.view_buffer(ViewId::Body(w)).unwrap();
    assert_eq!(body(&c, w), "a.txt\n");
    std::thread::sleep(Duration::from_millis(300));
    // clean: a new entry appears on its own (the watch takes the OS a
    // moment to start, so the change is made again until it is seen)
    let deadline = Instant::now() + Duration::from_secs(15);
    while body(&c, w) != "a.txt\nb.txt\n" && Instant::now() < deadline {
        std::fs::write(dir.join("b.txt"), "b\n").unwrap();
        let until = Instant::now() + Duration::from_millis(700);
        while body(&c, w) != "a.txt\nb.txt\n" && Instant::now() < until {
            let _ = c.step(Duration::from_millis(50));
        }
    }
    assert_eq!(body(&c, w), "a.txt\nb.txt\n");
    assert!(!c.node.state.buffer(b).unwrap().dirty());
    // dirty: the listing stays, flagged stale
    let v = ViewId::Body(w);
    c.node.select(&mut c.log, v, 0, 0).unwrap();
    c.node.insert(&mut c.log, v, "note ").unwrap();
    c.flush();
    std::fs::write(dir.join("c.txt"), "c\n").unwrap();
    assert!(wait(&mut c, |r| r.node.state.buffer(b).unwrap().stale()));
    assert_eq!(body(&c, w), "note a.txt\nb.txt\n");
    // Get: listed anew, clean again
    c.node.exec(&mut c.log, ExecCtx::Window(w), "Get").unwrap();
    c.flush();
    assert!(wait(&mut c, |r| body(r, w) == "a.txt\nb.txt\nc.txt\n"), "{}", body(&c, w));
    assert!(!c.node.state.buffer(b).unwrap().stale() && !c.node.state.buffer(b).unwrap().dirty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A place in another session: a Goto or Switch naming one is not
/// landed here but handed to the UI as a switch (`take_switches`),
/// with the window to land on; `apex B session.N:line` makes such a
/// Goto, and Back from there leads back across sessions.
#[test]
fn places_in_other_sessions_become_switches_for_the_ui() {
    let sock = daemon();
    let mut ui = Remote::connect(&sock, "main", "ui").unwrap();
    let here = ui.node.state.meta.id.clone();
    assert_eq!(here.len(), 36);
    // a second session, by its identity
    ui.send(&ClientMsg::NewSession { name: "side".into(), dir: None });
    assert!(wait(&mut ui, |r| r.link.sessions.is_some()), "no session list came");
    let side = ui.link.sessions.take().unwrap().into_iter().find(|s| s.label == "side").expect("side listed").id;
    assert_ne!(side, here);
    // a tool proposes a Switch: the UI, leading, gets it as a switch
    let mut tool = Remote::connect_as(&sock, "main", "t", AttachmentKind::Tool).unwrap();
    // (proposed without waiting: the UI must step to apply it)
    tool.link.propose(apex_server::Proposal::Switch { session: side.clone(), window: Some(WindowId(7)) });
    assert!(wait(&mut ui, |r| !r.node.switches.is_empty()));
    let sw = ui.node.take_switches();
    assert_eq!(sw, vec![Loc { session: Some(side.clone()), name: "7".into(), pos: Pos::Keep }]);
    // a Goto with a session (apex B side.7:12): the same, with the line
    let b = format!("{}.7:12", &side[..8]);
    tool.send(&ClientMsg::Plumb { ctx: ExecCtx::Top, text: b, dir: None, edit_only: true, dry: false, at: None, sel: None, alt: None, reverse: false, verb: None });
    assert!(wait(&mut ui, |r| !r.node.switches.is_empty()));
    let sw = ui.node.take_switches();
    assert_eq!(sw, vec![Loc { session: Some(side[..8].to_string()), name: "7".into(), pos: Pos::Line(12) }]);
    // a Goto to this session by its own id lands here, as any Goto does
    // (each proposal waited for, both sides stepping: the UI applies)
    let settled = |ui: &mut Remote, tool: &mut Remote, pid: u64| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !tool.link.applied.contains_key(&pid) && Instant::now() < deadline {
            let _ = ui.step(Duration::from_millis(10));
            let _ = tool.step(Duration::from_millis(10));
        }
        tool.link.applied.remove(&pid).expect("answered").expect("applied")
    };
    let col = ui.node.state.layout.cols[0].id;
    let w = ui.node.new_window(&mut ui.log, col, "/tmp/here", "").unwrap();
    let w2 = ui.node.new_window(&mut ui.log, col, "/tmp/there", "").unwrap();
    ui.flush();
    let pid = tool.link.propose(apex_server::Proposal::Goto { loc: Loc { session: Some(here.clone()), name: w.0.to_string(), pos: Pos::Keep } });
    settled(&mut ui, &mut tool, pid);
    assert_eq!(ui.node.seltext, Some(ViewId::Body(w)));
    assert!(ui.node.switches.is_empty());
    // the place left by a jump is on the stack with its session: Back
    // from elsewhere would come here
    let pid = tool.link.propose(apex_server::Proposal::Goto { loc: Loc { session: None, name: w2.0.to_string(), pos: Pos::Keep } });
    settled(&mut ui, &mut tool, pid);
    assert_eq!(ui.node.seltext, Some(ViewId::Body(w2)));
    let back = ui.node.state.layout.nav_back.last().cloned();
    assert!(back.as_ref().is_some_and(|l| l.session.as_deref() == Some(here.as_str()) && l.name == "/tmp/here"), "{:?}", ui.node.state.layout.nav_back);
}

/// A click in an errors window on `./dir/file.rs:183:1:impl Foo {` -- a
/// compiler's line, as a toast plumbs it now: the file at its line, the
/// `./` and the text run on after the column no matter.
#[test]
fn a_click_on_a_dot_slash_file_line_with_text_run_on_opens_it_there() {
    let dir = std::env::temp_dir().join(format!("apex-dotslash-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("sub/f.txt"), "one\ntwo\nthree\n").unwrap();
    let sock = daemon();
    let mut ui = Remote::connect(&sock, "main", "ui").unwrap();
    let col = ui.node.state.layout.cols[0].id;
    // an errors window at the directory, with the line in it
    let at = format!("{}/", dir.display());
    let w = ui.propose(apex_server::Proposal::Errors { dir: Some(dir.display().to_string()), text: "warning: x\n --> ./sub/f.txt:2:1:impl Foo {\n".into() }, Duration::from_secs(5)).ok().flatten();
    let errs = |r: &Remote| r.node.state.windows.keys().copied().find(|w| r.node.window_kind(*w) == WinKind::Errors && r.node.window_path(*w) == at);
    assert!(wait(&mut ui, |r| errs(r).is_some()), "errors window ({w:?})");
    let e = errs(&ui).unwrap();
    let b = ui.node.state.window(e).unwrap().body_buffer().unwrap();
    let text = ui.node.state.buffer(b).unwrap().text.to_string();
    ui.send(&ClientMsg::OpenFile { col, ctx: ExecCtx::Top, name: dir.join("sub/f.txt").display().to_string() });
    let find = |r: &Remote| r.node.state.windows.keys().copied().find(|w| r.node.window_path(*w).ends_with("sub/f.txt"));
    assert!(wait(&mut ui, |r| find(r).is_some()));
    let f = find(&ui).unwrap();
    ui.propose(apex_server::Proposal::Select { view: ViewId::Body(f), q0: 0, q1: 0 }, Duration::from_secs(5)).unwrap();
    // a click on "sub" in it
    let q = text[..text.find("sub/").unwrap()].chars().count() + 1;
    ui.send(&ClientMsg::Plumb { ctx: ExecCtx::Window(e), text: "sub".into(), dir: None, edit_only: false, dry: false, at: Some(Span { buffer: b, q0: q, q1: q }), sel: None, alt: None, reverse: false, verb: None });
    assert!(wait(&mut ui, |r| r.node.selection(ViewId::Body(f)).ok().map(|s| s.0) == Some(4)), "line 2: {:?}", ui.node.selection(ViewId::Body(f)));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A page's owner is asked where a link in it goes, and says; one that
/// has not said it answers is answered for, at once; with no owner, no
/// one answers. What happens in the page reaches the owner too.
#[test]
fn a_pages_owner_is_asked_where_its_links_go_and_told_what_happened() {
    use apex_server::proto::{Answer, NavAnswer, Request, WindowEvent};
    use apex_server::Proposal;
    let sock = daemon();
    let mut owner = Remote::connect_as(&sock, "main", "web", AttachmentKind::Tool).unwrap();
    let mut client = Remote::connect_as(&sock, "main", "asker", AttachmentKind::Tool).unwrap();
    let col = owner.node.state.layout.cols[0].id;
    let w = owner.propose(Proposal::open_url(col, "https://example.com/"), Duration::from_secs(5)).unwrap().unwrap();
    let me = owner.link.attachment;
    owner.propose(Proposal::Own { window: w.into(), by: Some(me) }, Duration::from_secs(5)).unwrap();
    assert!(wait(&mut client, |c| c.node.state.window(w).is_ok_and(|x| x.owner == Some(me))));
    // not said it answers: the owner's link answers Default at once
    let id = client.link.ask(Request::Navigate { window: w.into(), url: "https://example.com/a".into() });
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && client.link.answered.is_empty() {
        let _ = owner.step(Duration::from_millis(10));
        let _ = client.step(Duration::from_millis(10));
    }
    assert_eq!(client.link.answered.pop(), Some((id, Some(Answer::Navigate(NavAnswer::Default)))));
    // said it answers: it is asked, and its answer comes back
    owner.link.answers_navigation = true;
    owner.link.wants_window_events = true;
    let id = client.link.ask(Request::Navigate { window: w.into(), url: "https://example.com/b".into() });
    assert!(wait(&mut owner, |o| !o.link.asks.is_empty()));
    let (aid, request) = owner.link.asks.remove(0);
    assert_eq!(request, Request::Navigate { window: w.into(), url: "https://example.com/b".into() });
    owner.answer(aid, Answer::Navigate(NavAnswer::Redirect("https://example.com/c".into())));
    assert!(wait(&mut client, |c| !c.link.answered.is_empty()));
    assert_eq!(client.link.answered.pop(), Some((id, Some(Answer::Navigate(NavAnswer::Redirect("https://example.com/c".into()))))));
    // an event in the page: to its owner
    client.link.window_event(w.into(), WindowEvent::Title { title: "Example".into() });
    assert!(wait(&mut owner, |o| !o.link.window_events.is_empty()));
    assert_eq!(owner.link.window_events.pop(), Some((w.into(), WindowEvent::Title { title: "Example".into() })));
    // a window nobody owns: nobody to ask
    let other = owner.propose(Proposal::open_url(col, "https://example.org/"), Duration::from_secs(5)).unwrap().unwrap();
    assert!(wait(&mut client, |c| c.node.state.window(other).is_ok()));
    let id = client.link.ask(Request::Navigate { window: other.into(), url: "https://example.org/x".into() });
    assert!(wait(&mut client, |c| !c.link.answered.is_empty()));
    assert_eq!(client.link.answered.pop(), Some((id, None)));
}

/// A page's owner posts to its script: the client that leads is handed
/// the message to deliver; anyone else's post goes nowhere.
#[test]
fn a_pages_owner_posts_to_its_script_through_the_leading_client() {
    use apex_server::proto::ClientMsg;
    use apex_server::Proposal;
    let sock = daemon();
    // the page made and owned while the daemon leads; then a UI comes
    let mut owner = Remote::connect_as(&sock, "main", "agent", AttachmentKind::Tool).unwrap();
    let other = Remote::connect_as(&sock, "main", "other", AttachmentKind::Tool).unwrap();
    let col = owner.node.state.layout.cols[0].id;
    let w = owner.propose(Proposal::open_html(col, "/tmp/agent", "<p>hi</p>", None), Duration::from_secs(5)).unwrap().unwrap();
    let me = owner.link.attachment;
    owner.propose(Proposal::Own { window: w.into(), by: Some(me) }, Duration::from_secs(5)).unwrap();
    let mut ui = Remote::connect_as(&sock, "main", "ui", AttachmentKind::Ui).unwrap();
    assert!(wait(&mut ui, |u| u.node.state.window(w).is_ok_and(|x| x.owner == Some(me))));
    other.send(&ClientMsg::PostToPage { window: w.into(), json: "\"not yours\"".into() });
    owner.send(&ClientMsg::PostToPage { window: w.into(), json: "{\"hello\":1}".into() });
    assert!(wait(&mut ui, |u| !u.link.page_posts.is_empty()));
    assert_eq!(ui.link.page_posts, vec![(w.into(), "{\"hello\":1}".to_string())]);
}

/// `end-session` without -f counts what would be lost: text with no
/// file to its name as well as files not put, and says what is running.
#[test]
fn ending_a_session_counts_unnamed_text_and_says_what_runs() {
    let sock = daemon();
    let mut c = Remote::connect(&sock, "main", "ui").unwrap();
    let col = c.node.state.layout.cols[0].id;
    // nothing unsaved but text in a window with no name
    let w = c.node.new_window(&mut c.log, col, "", "").unwrap();
    c.node.insert(&mut c.log, ViewId::Body(w), "notes, nowhere else\n").unwrap();
    c.node.exec(&mut c.log, ExecCtx::Top, "Newterm").unwrap();
    c.flush();
    assert!(wait(&mut c, |r| r.node.state.windows.values().any(|w| matches!(w.body, Body::Term(_)))));
    let b = c.node.view_buffer(ViewId::Body(w)).unwrap();
    let want = c.log.last_seq(Shard::Buffer(b));
    assert!(wait(&mut c, |r| r.acked(Shard::Buffer(b)) == want));
    // (the shell starts once its window is seen)
    let said = |sock: &PathBuf| apex_server::remote::end_session(sock, "main", false).err().map(|e| e.to_string()).unwrap_or_default();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !said(&sock).contains("terminal") && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert!(said(&sock).contains("1 unsaved window (1 with no file), 1 terminal running; Put them, or end it with -f"), "{:?}", said(&sock));
    apex_server::remote::end_session(&sock, "main", true).unwrap();
}

/// Who leads the layout, as this replica has it.
fn leader(r: &Remote) -> Option<AttachmentId> {
    r.log.lease(Shard::Layout).filter(|l| l.released.is_none()).map(|l| l.holder)
}

#[test]
fn a_ui_that_does_not_mean_to_lead_leaves_the_one_that_does_leading() {
    use apex_server::remote::{Attach, Link};
    use apex_server::Proposal;
    let sock = daemon();
    // the desk's app leads the session, and types
    let mut desk = Remote::connect_yielding(&sock, "main", "apex on desk", "desk").unwrap();
    assert_eq!(leader(&desk), Some(desk.attachment()), "nobody led: the first UI does, asked to or not");
    assert!(!desk.link.joined_watching);
    let col = desk.node.state.layout.cols[0].id;
    let w = desk.node.new_window(&mut desk.log, col, "notes", "one\n").unwrap();
    desk.flush();
    // the laptop's app launches and brings the session back as a tab
    // nobody is looking at: it watches, and the desk is not fenced
    let mut laptop = Remote::connect_yielding(&sock, "main", "apex on laptop", "laptop").unwrap();
    assert!(laptop.link.joined_watching);
    assert_eq!(leader(&laptop), Some(desk.attachment()));
    assert!(wait(&mut laptop, |r| r.node.state.windows.contains_key(&w)));
    let v = ViewId::Body(w);
    let b = desk.node.view_buffer(v).unwrap();
    desk.node.insert_text(&mut desk.log, b, 4, "two\n").unwrap();
    desk.flush();
    assert!(wait(&mut desk, |r| r.acked(Shard::Buffer(b)) > 0), "the desk's edit was not taken: it was fenced");
    assert!(wait(&mut laptop, |r| body(r, w) == "one\ntwo\n"));
    assert_eq!(leader(&desk), Some(desk.attachment()));
    // what only a leader answers goes to the desk, not the watcher: a
    // tool's proposal
    let mut tool = Remote::connect_as(&sock, "main", "tool", AttachmentKind::Tool).unwrap();
    let id = tool.link.propose(Proposal::Select { view: v, q0: 0, q1: 3 });
    assert!(wait(&mut desk, |r| r.node.selection(v).ok() == Some((0, 3))));
    assert!(wait(&mut tool, |r| r.link.applied.contains_key(&id)));
    assert!(wait(&mut laptop, |r| r.node.selection(v).ok() == Some((0, 3))));
    assert!(laptop.link.client_asks.is_empty() && laptop.link.take_made().is_empty());
    // the laptop's link drops and is made again by itself: still watching
    drop(laptop);
    let mut laptop = Remote::connect_yielding(&sock, "main", "apex on laptop", "laptop").unwrap();
    assert!(laptop.link.joined_watching);
    assert_eq!(leader(&laptop), Some(desk.attachment()));
    // the session is shown on the laptop and the lead taken there: the
    // same attach, meaning to lead, as Take over has always been
    drop(laptop);
    let (link, log, node) = Link::attach_socket(&sock, Attach { session: "main", create: None, name: "apex on laptop", kind: AttachmentKind::Ui, wake: None, lead: true, client: "laptop" }).unwrap();
    let mut laptop = Remote { log, node, link };
    assert!(!laptop.link.joined_watching);
    assert_eq!(leader(&laptop), Some(laptop.attachment()));
    assert!(wait(&mut desk, |r| leader(r) == Some(laptop.attachment())), "the desk was not told it watches now");
    // the desk's link goes quiet without closing (the daemon still has
    // its attachment) and the desk attaches again: it does not take the
    // lead back by itself
    let mut desk2 = Remote::connect_yielding(&sock, "main", "apex on desk", "desk").unwrap();
    assert!(desk2.link.joined_watching);
    assert_eq!(leader(&desk2), Some(laptop.attachment()));
    // but a client's own attachment left behind is no other UI: the
    // laptop's link made again while the daemon still holds its old one
    // leads as it did
    let laptop2 = Remote::connect_yielding(&sock, "main", "apex on laptop", "laptop").unwrap();
    assert!(!laptop2.link.joined_watching);
    assert_eq!(leader(&laptop2), Some(laptop2.attachment()));
    // and when whoever leads goes, the next to attach leads, unasked
    drop(laptop2);
    drop(laptop);
    assert!(wait(&mut desk2, |r| leader(r) == Some(SERVER)));
    let desk3 = Remote::connect_yielding(&sock, "main", "apex on desk", "desk").unwrap();
    assert_eq!(leader(&desk3), Some(desk3.attachment()));
    drop((desk, desk2, desk3, tool));
}

#[test]
fn what_the_daemon_has_not_said_it_has_is_only_what_it_was_sent_since() {
    let sock = daemon();
    let mut c = Remote::connect(&sock, "main", "ui").unwrap();
    let col = c.node.state.layout.cols[0].id;
    let w = c.node.new_window(&mut c.log, col, "notes", "one\n").unwrap();
    let b = c.node.view_buffer(ViewId::Body(w)).unwrap();
    // made here and not yet acked: unconfirmed, the buffer among it
    c.flush();
    assert!(c.link.unconfirmed(&c.log).iter().any(|(s, _)| *s == Shard::Buffer(b)));
    assert!(wait(&mut c, |r| r.link.unconfirmed(&r.log).is_empty()), "left: {:?}", c.link.unconfirmed(&c.log));
    // attached again: what the snapshot holds is the daemon's own, with
    // no ack to say so -- a link just made has nothing in doubt, though
    // every shard it leads has a history
    drop(c);
    let mut c = Remote::connect(&sock, "main", "ui").unwrap();
    assert!(c.log.last_seq(Shard::Buffer(b)) > 0 && c.link.acked.is_empty());
    assert_eq!(c.link.unconfirmed(&c.log), Vec::new());
    assert_eq!(c.link.confirmed(Shard::Buffer(b)), c.log.last_seq(Shard::Buffer(b)));
    // an edit made and not flushed is in doubt, by its count; flushed
    // and acked, not
    c.node.insert_text(&mut c.log, b, 4, "two\n").unwrap();
    assert_eq!(c.link.unconfirmed(&c.log), vec![(Shard::Buffer(b), 1)]);
    c.flush();
    assert!(wait(&mut c, |r| r.link.unconfirmed(&r.log).is_empty()));
}

#[test]
fn what_was_typed_and_never_reached_the_daemon_is_put_in_recovered() {
    use apex_server::remote::recovered;
    use apex_server::Proposal;
    let sock = daemon();
    let mut c = Remote::connect(&sock, "main", "ui").unwrap();
    let col = c.node.state.layout.cols[0].id;
    let w = c.node.new_window(&mut c.log, col, "/tmp/notes.txt", "one\n").unwrap();
    let b = c.node.view_buffer(ViewId::Body(w)).unwrap();
    c.flush();
    assert!(wait(&mut c, |r| r.link.unconfirmed(&r.log).is_empty()));
    assert_eq!(c.link.unsent(&c.log, &c.node), Vec::new());
    // typed, and sent, and the link drops before the ack is read: when
    // the session is attached again the text is there, and nothing is
    // said of it
    c.node.insert_text(&mut c.log, b, 4, "two\n").unwrap();
    c.flush();
    let unsent = c.link.unsent(&c.log, &c.node);
    assert_eq!(unsent.len(), 1);
    assert_eq!((unsent[0].name.as_str(), unsent[0].runs[0].1.as_str()), ("/tmp/notes.txt", "two\n"));
    assert!(wait(&mut c, |r| r.link.unconfirmed(&r.log).is_empty()));
    let mut again = Remote::connect(&sock, "main", "ui").unwrap();
    assert_eq!(recovered(&unsent, &again.node, "apex on desk"), None);
    drop(again);
    // typed, and the link drops before it is sent at all: the replica it
    // was typed into goes, and the session never had it
    c.node.insert_text(&mut c.log, b, 8, "three").unwrap();
    c.node.insert_text(&mut c.log, b, 13, "!").unwrap();
    let unsent = c.link.unsent(&c.log, &c.node);
    drop(c);
    let mut c = Remote::connect(&sock, "main", "ui").unwrap();
    assert_eq!(body(&c, w), "one\ntwo\n");
    let text = recovered(&unsent, &c.node, "apex on desk").expect("nothing to recover");
    assert_eq!(text, "Typed in apex on desk and not received by the session before the link dropped; it is not in the windows named:\n\n/tmp/notes.txt\nthree!\n\n");
    // it goes to the session's +Recovered window, made for it, by the
    // way anything is asked of a session: whoever leads applies it
    let made = c.propose(Proposal::Recovered { text: text.clone() }, Duration::from_secs(5)).unwrap().expect("no window");
    assert_eq!(c.node.window_path(made), "+Recovered");
    assert_eq!(body(&c, made), text);
    assert_eq!(c.node.recovered_window(), Some(made));
    // a second time, the same window, after what it had
    let more = c.propose(Proposal::Recovered { text: "more\n".into() }, Duration::from_secs(5)).unwrap();
    assert_eq!(more, Some(made));
    assert_eq!(body(&c, made), format!("{text}more\n"));
}

#[test]
fn a_session_is_found_by_what_it_says_of_itself_whatever_it_is_called() {
    use apex_server::remote::{list_sessions, rename_session, session_for, sessions_saying};
    let sock = daemon();
    let kv = |k: &str, v: &str| (k.to_string(), v.to_string());
    let ids = |said: &[(String, String)]| sessions_saying(&sock, said).unwrap().into_iter().map(|s| s.id).collect::<Vec<_>>();
    let key = kv("work.path", "/tmp/w1");
    // none says it: one is made, saying it and what else it was made with
    let a = session_for(&sock, "w1", None, &[kv("work.kind", "worktree")], Some(&key)).unwrap();
    assert_eq!(ids(std::slice::from_ref(&key)), [a.clone()]);
    assert_eq!(ids(&[key.clone(), kv("work.kind", "worktree")]), [a.clone()]);
    assert!(ids(&[kv("work.path", "/tmp/other")]).is_empty() && ids(&[key.clone(), kv("work.kind", "review")]).is_empty());
    assert_eq!(ids(&[]).len(), 2, "and with nothing asked, every session");
    // (`KEY=`: those that say nothing under it, which names none)
    assert_eq!(sessions_saying(&sock, &[kv("work.path", "")]).unwrap().into_iter().map(|s| s.label).collect::<Vec<_>>(), ["main"]);
    assert!(Remote::connect_as(&sock, "work.path=", "t", AttachmentKind::Tool).is_err() && session_for(&sock, "z", None, &[], Some(&kv("work.path", ""))).is_err());
    // renamed, it is the one still: found, and no second made
    rename_session(&sock, "w1", "renamed").unwrap();
    assert_eq!(session_for(&sock, "w1", None, &[], Some(&key)).unwrap(), a);
    assert_eq!(list_sessions(&sock).unwrap().into_iter().map(|s| s.label).collect::<Vec<_>>(), ["main", "renamed"]);
    // and it is named by what it says wherever a session is named
    let c = Remote::connect_as(&sock, "work.path=/tmp/w1", "t", AttachmentKind::Tool).unwrap();
    assert_eq!(c.node.state.meta.id, a);
    assert!(Remote::connect_as(&sock, "work.path=/tmp/none", "t", AttachmentKind::Tool).is_err());
    // one of the label that says nothing under the key is the one, and
    // says it from now on
    let main = session_for(&sock, "main", None, &[], Some(&kv("work.path", "/tmp/main"))).unwrap();
    assert_eq!(ids(&[kv("work.path", "/tmp/main")]), [main.clone()]);
    assert_eq!(list_sessions(&sock).unwrap().len(), 2);
    // one that says another thing under it is not: an error, nothing made
    let e = session_for(&sock, "main", None, &[], Some(&kv("work.path", "/tmp/x"))).unwrap_err().to_string();
    assert!(e.contains("session main says work.path=/tmp/main"), "{e}");
    assert_eq!(list_sessions(&sock).unwrap().len(), 2);
    // with no key it is NewSession: one that exists is left as it is
    assert_eq!(session_for(&sock, "main", None, &[kv("a.b", "c")], None).unwrap(), main);
    assert!(ids(&[kv("a.b", "c")]).is_empty());
    assert!(session_for(&sock, "Not A Label", None, &[], None).is_err() && session_for(&sock, "x", None, &[kv("no key", "v")], None).is_err());
    // what a session says later (apex set) counts as what it was made
    // saying does; and two that say one thing are neither named by it
    let mut m = Remote::connect_as(&sock, "main", "t", AttachmentKind::Tool).unwrap();
    m.send(&ClientMsg::Set { key: "work.kind".into(), value: "worktree".into(), attachment: None });
    assert!(wait(&mut m, |r| r.node.state.meta.settings.get(&SERVER).is_some_and(|s| s.contains_key("work.kind"))));
    assert_eq!(ids(&[kv("work.kind", "worktree")]).len(), 2);
    assert!(Remote::connect_as(&sock, "work.kind=worktree", "t", AttachmentKind::Tool).is_err());
    let e = session_for(&sock, "y", None, &[], Some(&kv("work.kind", "worktree"))).unwrap_err().to_string();
    assert!(e.contains("2 sessions say work.kind=worktree"), "{e}");
}
