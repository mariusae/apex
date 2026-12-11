//! apex lsp against a fake language server: documents open and sync
//! incrementally, diagnostics land in the server's diagnostic window at root/ (labelled with its name), B3 goes to the
//! definition, and verbs act.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use apex_core::*;
use apex_server::daemon::Daemon;
use apex_server::proto::ClientMsg;
use apex_server::remote::Remote;
use apex_server::Proposal;

fn daemon() -> PathBuf {
    // a socket a test, as the tests run side by side
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("apex-lsp-{}-{n}.sock", std::process::id()));
    let p = path.clone();
    std::thread::spawn(move || Daemon::run_with(&p, "main", None).unwrap());
    let deadline = Instant::now() + Duration::from_secs(5);
    while std::os::unix::net::UnixStream::connect(&path).is_err() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    path
}

fn until(c: &mut Remote, mut done: impl FnMut(&Node) -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if done(&c.node) {
            return true;
        }
        let _ = c.step(Duration::from_millis(50));
    }
    done(&c.node)
}

fn text_of(n: &Node, name: &str) -> Option<String> {
    n.state.buffers.values().find(|b| b.kind == WinKind::File && !b.scratch && b.name.ends_with(name)).map(|b| b.text.to_string())
}

/// The text of the window that is `pick`.
fn window_text(n: &Node, pick: impl Fn(&Node, WindowId) -> bool) -> Option<String> {
    let w = n.state.windows.keys().copied().find(|w| pick(n, *w))?;
    let b = n.state.window(w).ok()?.body_buffer()?;
    Some(n.state.buffer(b).ok()?.text.to_string())
}

fn errors_text(n: &Node) -> Option<String> {
    window_text(n, |n, w| n.window_kind(w) == WinKind::Errors)
}

#[test]
fn documents_sync_diagnostics_show_and_verbs_act() {
    let sock = daemon();
    let root = std::env::temp_dir().join(format!("apex-lsp-root-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("go.mod"), "module x\n").unwrap();
    let main = root.join("main.go");
    std::fs::write(&main, "package main\nfunc f() {}\n").unwrap();
    let fake = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fake-lsp.py");
    // a tool (the test) sets the server and opens the file
    let mut c = Remote::connect_as(&sock, "main", "test", AttachmentKind::Tool).unwrap();
    c.send(&ClientMsg::Set { key: "lsp.go".into(), value: format!("python3 {} --delay-initialize --hold-indexing", fake.display()), attachment: None });
    let col = c.node.state.layout.cols[0].id;
    c.send(&ClientMsg::OpenFile { col, ctx: ExecCtx::Top, name: main.display().to_string() });
    assert!(until(&mut c, |n| text_of(n, "main.go").is_some()), "file opened");
    // the tool
    let s2 = sock.clone();
    std::thread::spawn(move || {
        let _ = apex_tool_lsp::run(&s2, "main", false);
    });
    // the verbs come only once the (deliberately delayed) initialize has
    // been answered; Back and Fwd are apex's own, and no rule of the tool's
    assert!(until(&mut c, |n| n.state.meta.attachments.values().any(|a| a.name == "lsp")), "the tool attached");
    assert!(!c.node.state.meta.rules.values().any(|r| r.rule.verb == "Fmt"), "verbs before ready");
    assert!(until(&mut c, |n| n.state.meta.rules.values().any(|r| r.rule.verb == "Fmt")), "verbs installed once ready");
    // the server's diagnostic window, made stashed as it started,
    // labelled with its name: working (ready now, it indexes), as far
    // as its indexing says, and done when that ends
    let diag = |n: &Node| n.state.windows.keys().copied().find(|w| n.window_diagnostic(*w) && n.window_label(*w).as_deref() == Some("fake-lsp.py"));
    assert!(until(&mut c, |n| diag(n).is_some()), "the server's window");
    let d = diag(&c.node).unwrap();
    assert!(until(&mut c, |n| n.state.layout.is_stashed(d)), "made stashed");
    assert!(until(&mut c, |n| n.window_working(d)), "working");
    assert!(until(&mut c, |n| n.window_progress(d) == Some(30)), "indexing: {:?}", c.node.window_progress(d));
    assert!(until(&mut c, |n| !n.window_working(d)), "indexing done");
    let (b, _) = c.node.state.buffers.values().find(|b| b.name.ends_with("main.go")).map(|b| (b.id, b.version)).unwrap();
    let w = c.node.state.windows.keys().copied().find(|w| c.node.window_path(*w).ends_with("main.go")).unwrap();
    // The diagnostics window then contains the opened text's length.
    let lsp = |n: &Node| window_text(n, |n, w| n.window_label(w).as_deref() == Some("fake-lsp.py")).unwrap_or_default();
    // what it said for the user, below its diagnostics
    assert!(until(&mut c, |n| lsp(n).contains("fake-lsp.py: fake ready")), "message: {}", lsp(&c.node));
    assert!(until(&mut c, |n| lsp(n).contains("len=25 first=package")), "diagnostics: {}", lsp(&c.node));
    assert!(lsp(&c.node).contains("main.go:1:1: warning:"), "{}", lsp(&c.node));
    // an edit syncs incrementally: the server sees the new length
    let version = c.node.state.buffer(b).unwrap().version;
    c.propose(Proposal::ReplaceRange { select: false, dir: None, buffer: b, version, q0: 25, q1: 25, text: "// more\n".into() }, Duration::from_secs(5)).unwrap();
    assert!(until(&mut c, |n| lsp(n).contains("len=33")), "synced: {}", lsp(&c.node));
    // Once initialized, cmd-B3 (the Def verb at the pointer) goes to the definition.
    c.propose(Proposal::Select { view: ViewId::Body(w), q0: 0, q1: 0 }, Duration::from_secs(5)).unwrap();
    c.send(&ClientMsg::Plumb { ctx: ExecCtx::Window(w), text: "f".into(), dir: None, edit_only: false, dry: false, at: Some(Span { buffer: b, q0: 18, q1: 18 }), sel: Some(Span { buffer: b, q0: 18, q1: 19 }), alt: None, reverse: false, verb: Some("Def".into()) });
    assert!(until(&mut c, |n| n.selection(ViewId::Body(w)).ok() == Some((18, 19))), "selection: {:?}", c.node.selection(ViewId::Body(w)));
    // Hov: the hover text lands in the errors window
    c.propose(Proposal::Exec { ctx: ExecCtx::Window(w), text: "Hov".into() }, Duration::from_secs(5)).unwrap();
    assert!(until(&mut c, |n| errors_text(n).unwrap_or_default().contains("hover: f is a func")), "hover: {:?}", errors_text(&c.node));
    // Refs: the references are a run in the directory's output window,
    // under what was asked: a place a line, with the line's text
    c.propose(Proposal::Exec { ctx: ExecCtx::Window(w), text: "Refs".into() }, Duration::from_secs(5)).unwrap();
    let output = |n: &Node| window_text(n, |n, w| n.window_kind(w) == WinKind::Output).unwrap_or_default();
    assert!(until(&mut c, |n| output(n).contains(":1:1: package main\n")), "refs: {:?}", output(&c.node));
    let refs = output(&c.node);
    assert!(refs.starts_with("% Refs f\n") && refs.contains("main.go:2:6: func f() {}\n"), "{refs:?}");
    assert!(!errors_text(&c.node).unwrap_or_default().contains("main.go:2:6"));
    // Fmt: the server's edit replaces the text
    c.propose(Proposal::Exec { ctx: ExecCtx::Window(w), text: "Fmt".into() }, Duration::from_secs(5)).unwrap();
    assert!(until(&mut c, |n| text_of(n, "main.go").as_deref() == Some("package main\n\nfunc f() {}\n")), "formatted: {:?}", text_of(&c.node, "main.go"));
    // what the verbs menu would offer this window: the lsp's (Outline,
    // every window's, aside)
    let verbs: Vec<String> = apex_core::plumb::verbs_for(&c.node.state.meta.rules, &c.node.window_path(w), c.node.window_kind(w), Some(w.into()), apex_core::plumb::Said::none()).into_iter().filter(|v| v != "Outline").collect();
    let want: Vec<String> = apex_tool_lsp::VERBS.iter().map(|s| s.to_string()).collect();
    assert_eq!(verbs, want);
    // Def recorded where we came from: Back, apex's own word, returns there
    c.propose(Proposal::Select { view: ViewId::Body(w), q0: 0, q1: 0 }, Duration::from_secs(5)).unwrap();
    // (the f moved by one with the formatting; the server reads the text there)
    c.send(&ClientMsg::Plumb { ctx: ExecCtx::Window(w), text: "f".into(), dir: None, edit_only: false, dry: false, at: Some(Span { buffer: b, q0: 19, q1: 19 }), sel: Some(Span { buffer: b, q0: 19, q1: 20 }), alt: None, reverse: false, verb: Some("Def".into()) });
    // (the formatted text's line 1 is empty: the server's column clamps to its start)
    assert!(until(&mut c, |n| n.selection(ViewId::Body(w)).ok() == Some((13, 13))), "def again: {:?}", c.node.selection(ViewId::Body(w)));
    assert!(until(&mut c, |n| !n.state.layout.nav_back.is_empty()), "stack");
    c.propose(Proposal::Exec { ctx: ExecCtx::Window(w), text: "Back".into() }, Duration::from_secs(5)).unwrap();
    assert!(until(&mut c, |n| n.selection(ViewId::Body(w)).ok() == Some((0, 0))), "back: {:?}", c.node.selection(ViewId::Body(w)));
    let _ = std::fs::remove_dir_all(&root);
}

/// A file's symbols, its outline, as a language server says them: each
/// a section that is the symbol's whole range, under its qualified
/// name, a child a level under its parent; asked again once an edit
/// settles. So a function is addressed by its name, and a line is in
/// the function it is in.
#[test]
fn a_files_symbols_are_its_outline_and_its_sections() {
    let sock = daemon();
    let root = std::env::temp_dir().join(format!("apex-lsp-outline-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("go.mod"), "module x\n").unwrap();
    let main = root.join("main.go");
    std::fs::write(&main, "package main\nfunc f() {\n\tvar x int\n}\nfunc g() {}\n").unwrap();
    let fake = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fake-lsp.py");
    let mut c = Remote::connect_as(&sock, "main", "test", AttachmentKind::Tool).unwrap();
    c.send(&ClientMsg::Set { key: "lsp.go".into(), value: format!("python3 {}", fake.display()), attachment: None });
    let col = c.node.state.layout.cols[0].id;
    c.send(&ClientMsg::OpenFile { col, ctx: ExecCtx::Top, name: main.display().to_string() });
    assert!(until(&mut c, |n| text_of(n, "main.go").is_some()), "file opened");
    let s2 = sock.clone();
    std::thread::spawn(move || {
        let _ = apex_tool_lsp::run(&s2, "main", false);
    });
    let win = |n: &Node| n.state.windows.keys().copied().find(|w| n.window_path(*w).ends_with("main.go"));
    assert!(until(&mut c, |n| win(n).is_some()), "its window");
    let w = win(&c.node).unwrap();
    // through the one reader of outlines, as every consumer has it
    let outline = |n: &Node| n.outline(w).unwrap_or_default().into_iter().map(|i| (i.level, i.title, i.id.unwrap(), i.at, i.end)).collect::<Vec<_>>();
    assert!(until(&mut c, |n| outline(n).len() == 3), "the outline: {:?}", outline(&c.node));
    let e = |level: u8, title: &str, id: &str, at: usize, end: usize| (level, title.to_string(), id.to_string(), at, Some(end));
    // each its whole lines: f through its closing brace, x its line in f
    assert_eq!(outline(&c.node), vec![e(1, "f", "f", 13, 37), e(2, "x", "f.x", 24, 35), e(1, "g", "g", 37, 49)]);
    // a function by its name, and the function a line is in
    let b = c.node.state.window(w).unwrap().body_buffer().unwrap();
    let path = main.display().to_string();
    let run = |n: &Node, program: &str| {
        let text = &n.state.buffer(b).unwrap().text;
        apex_edit::Edit::new().run_over(text, &n.sections(w), (0, 0), None, program, &mut apex_edit::NoHost).map(|o| o.output_string()).map_err(|e| e.0)
    };
    assert_eq!(run(&c.node, "@f p").unwrap(), "func f() {\n\tvar x int\n}\n");
    assert_eq!(run(&c.node, "@g p").unwrap(), "func g() {}\n");
    assert_eq!(run(&c.node, "@f.x p").unwrap(), "\tvar x int\n");
    assert_eq!(run(&c.node, "3@ =@").unwrap(), format!("{path}:@f.x\n"), "the innermost symbol line 3 is in");
    assert_eq!(run(&c.node, "4@ =@").unwrap(), format!("{path}:@f\n"));
    assert_eq!(run(&c.node, "1@ p").unwrap_err(), "no section here", "the package line is in no symbol");
    // a caret in a function is that function's reference
    c.propose(Proposal::Select { view: ViewId::Body(w), q0: 40, q1: 40 }, Duration::from_secs(5)).unwrap();
    assert_eq!(c.node.reference_of(w), Some(format!("{path}:@g")));
    // a function put in at the top: the outline moves at once, and is
    // asked again, the new one in it
    let version = c.node.state.buffer(b).unwrap().version;
    c.propose(Proposal::ReplaceRange { select: false, dir: None, buffer: b, version, q0: 13, q1: 13, text: "func e() {}\n".into() }, Duration::from_secs(5)).unwrap();
    // (text put in where an entry starts goes before it; the ends go on)
    assert_eq!(outline(&c.node).iter().map(|i| (i.3, i.4)).collect::<Vec<_>>(), vec![(25, Some(49)), (36, Some(47)), (49, Some(61))], "moved with the edit");
    assert!(until(&mut c, |n| outline(n).len() == 4), "asked again: {:?}", outline(&c.node));
    assert_eq!(outline(&c.node).first(), Some(&e(1, "e", "e", 13, 25)));
    assert_eq!(run(&c.node, "@f p").unwrap(), "func f() {\n\tvar x int\n}\n");
    let _ = std::fs::remove_dir_all(&root);
}

/// The tool goes when its daemon does. Its loop asks the link for what
/// has come without waiting, and "the link is gone" was taken for
/// "nothing yet": it went round for ever, and `apex tool lsp` -- with
/// every language server it had started -- outlived the daemon.
#[test]
fn the_tool_ends_when_its_daemon_is_gone() {
    let sock = daemon();
    // attached, and settled into its loop
    let (tx, rx) = std::sync::mpsc::channel();
    let s2 = sock.clone();
    std::thread::spawn(move || {
        let _ = apex_tool_lsp::run(&s2, "main", false);
        let _ = tx.send(());
    });
    // (long enough for it to attach and settle into its loop)
    std::thread::sleep(Duration::from_millis(500));
    assert!(rx.try_recv().is_err(), "and is running");
    // the daemon stopped, as `apex stop` stops it
    apex_server::remote::stop_any(&sock).unwrap();
    assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok(), "the tool went with its daemon");
}

/// Lean's goal window: `Goal` in a Lean file makes it at the project's
/// root, labelled, and from then on it is the goal where the caret is,
/// with that line's messages, asked again as the caret moves.
#[test]
fn the_goal_window_follows_the_caret_in_a_lean_file() {
    let sock = daemon();
    let root = std::env::temp_dir().join(format!("apex-lsp-lean-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("lean-toolchain"), "stable\n").unwrap();
    let file = root.join("T.lean");
    std::fs::write(&file, "theorem t : True := by\n  trivial\n").unwrap();
    let fake = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fake-lsp.py");
    let mut c = Remote::connect_as(&sock, "main", "test", AttachmentKind::Tool).unwrap();
    c.send(&ClientMsg::Set { key: "lsp.lean".into(), value: format!("python3 {}", fake.display()), attachment: None });
    let col = c.node.state.layout.cols[0].id;
    c.send(&ClientMsg::OpenFile { col, ctx: ExecCtx::Top, name: file.display().to_string() });
    assert!(until(&mut c, |n| text_of(n, "T.lean").is_some()), "file opened");
    let s2 = sock.clone();
    std::thread::spawn(move || {
        let _ = apex_tool_lsp::run(&s2, "main", false);
    });
    // Lean's windows have Goal beside every language's verbs
    assert!(until(&mut c, |n| n.state.meta.rules.values().any(|r| r.rule.verb == "Goal")), "Goal offered");
    let w = c.node.state.windows.keys().copied().find(|w| c.node.window_path(*w).ends_with("T.lean")).unwrap();
    let goal = |n: &Node| n.state.windows.keys().copied().find(|w| n.window_label(*w).as_deref() == Some("Goal"));
    let text = |n: &Node| window_text(n, |n, w| n.window_label(w).as_deref() == Some("Goal")).unwrap_or_default();
    assert!(goal(&c.node).is_none(), "no goal window until it is asked for");
    c.propose(Proposal::Select { view: ViewId::Body(w), q0: 3, q1: 3 }, Duration::from_secs(5)).unwrap();
    c.propose(Proposal::Exec { ctx: ExecCtx::Window(w), text: "Goal".into() }, Duration::from_secs(5)).unwrap();
    // at the root, labelled, laid out (no diagnostic window, which is stashed)
    assert!(until(&mut c, |n| goal(n).is_some()), "the goal window");
    let g = goal(&c.node).unwrap();
    let root_name = format!("{}/", std::fs::canonicalize(&root).unwrap_or(root.clone()).display());
    assert!(c.node.window_path(g) == root_name || c.node.window_path(g) == format!("{}/", root.display()), "at the root: {}", c.node.window_path(g));
    assert!(!c.node.window_diagnostic(g) && !c.node.state.layout.is_stashed(g));
    // the place, the goal there, and that line's messages
    assert!(until(&mut c, |n| text(n).contains("⊢ fake")), "goal: {}", text(&c.node));
    assert!(until(&mut c, |n| text(n).starts_with("T.lean:1:4\n\nh : at 0 3\n⊢ fake\n\nMessages\nwarning: len=")), "goal: {}", text(&c.node));
    // the caret moves: asked again, and line 2 has no messages
    c.propose(Proposal::Select { view: ViewId::Body(w), q0: 25, q1: 25 }, Duration::from_secs(5)).unwrap();
    assert!(until(&mut c, |n| text(n) == "T.lean:2:3\n\nh : at 1 2\n⊢ fake\n"), "moved: {}", text(&c.node));
    // the text changes under a caret that stays: asked again (the
    // message is the new text's)
    c.propose(Proposal::Select { view: ViewId::Body(w), q0: 0, q1: 0 }, Duration::from_secs(5)).unwrap();
    assert!(until(&mut c, |n| text(n).contains("len=33")), "back on line 1: {}", text(&c.node));
    let b = c.node.state.window(w).unwrap().body_buffer().unwrap();
    let version = c.node.state.buffer(b).unwrap().version;
    c.propose(Proposal::ReplaceRange { select: false, dir: None, buffer: b, version, q0: 33, q1: 33, text: "-- more\n".into() }, Duration::from_secs(5)).unwrap();
    assert!(until(&mut c, |n| text(n).contains("len=41")), "edited: {}", text(&c.node));
    // Goal again makes no second window
    c.propose(Proposal::Exec { ctx: ExecCtx::Window(w), text: "Goal".into() }, Duration::from_secs(5)).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let _ = c.step(Duration::from_millis(50));
    assert_eq!(c.node.state.windows.keys().filter(|w| c.node.window_label(**w).as_deref() == Some("Goal")).count(), 1);
    let _ = std::fs::remove_dir_all(&root);
}

/// The same against Lean itself (`lake serve`, by elan): run with
/// `--ignored` where Lean is installed.
#[test]
#[ignore = "needs Lean (lake) on the PATH"]
fn lean_itself_says_the_goal_at_the_caret() {
    let sock = daemon();
    let root = std::env::temp_dir().join(format!("apex-lsp-lean-real-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("lean-toolchain"), "stable\n").unwrap();
    let file = root.join("T.lean");
    let src = "theorem foo (p q : Prop) (hp : p) (hq : q) : p ∧ q := by\n  constructor\n  · exact hp\n  · exact hq\n\n#eval 1 + 1\n";
    std::fs::write(&file, src).unwrap();
    let mut c = Remote::connect_as(&sock, "main", "test", AttachmentKind::Tool).unwrap();
    let col = c.node.state.layout.cols[0].id;
    c.send(&ClientMsg::OpenFile { col, ctx: ExecCtx::Top, name: file.display().to_string() });
    assert!(until(&mut c, |n| text_of(n, "T.lean").is_some()), "file opened");
    let s2 = sock.clone();
    std::thread::spawn(move || {
        let _ = apex_tool_lsp::run(&s2, "main", false);
    });
    let until = |c: &mut Remote, done: &dyn Fn(&Node) -> bool| (0..8).any(|_| until(c, |n| done(n)));
    assert!(until(&mut c, &|n| n.state.meta.rules.values().any(|r| r.rule.verb == "Goal")), "Goal offered");
    let w = c.node.state.windows.keys().copied().find(|w| c.node.window_path(*w).ends_with("T.lean")).unwrap();
    let text = |n: &Node| window_text(n, |n, w| n.window_label(w).as_deref() == Some("Goal")).unwrap_or_default();
    let at = |s: &str| src.chars().count() - src[src.find(s).unwrap()..].chars().count();
    // after `constructor`: both goals
    let q = at("constructor") + "constructor".len();
    c.propose(Proposal::Select { view: ViewId::Body(w), q0: q, q1: q }, Duration::from_secs(5)).unwrap();
    c.propose(Proposal::Exec { ctx: ExecCtx::Window(w), text: "Goal".into() }, Duration::from_secs(5)).unwrap();
    assert!(until(&mut c, &|n| text(n).contains("case right")), "goals: {}", text(&c.node));
    assert!(text(&c.node).starts_with("T.lean:2:14\n\ncase left\np q : Prop\nhp : p\nhq : q\n⊢ p\n\ncase right\n"), "{}", text(&c.node));
    // on the #eval: its answer, the line's message
    let q = at("#eval");
    c.propose(Proposal::Select { view: ViewId::Body(w), q0: q, q1: q }, Duration::from_secs(5)).unwrap();
    assert!(until(&mut c, &|n| text(n) == "T.lean:6:1\n\nMessages\ninfo: 2\n"), "eval: {}", text(&c.node));
    let _ = std::fs::remove_dir_all(&root);
}
