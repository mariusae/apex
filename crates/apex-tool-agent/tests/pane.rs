//! The pane against a daemon on a thread: an agent's log makes a block,
//! B3 in the block opens the agent's transcript, which follows the
//! transcript file and the hooks, and the agent's end takes it away.
//! Each change is waited for less long than the pane's slow pass, so
//! it is the watches that are seen to work.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use apex_tool_agent::event::{self, Event};
use apex_tool_agent::hook;
use apex_tool_agent::win::{Opts, Pane};
use apex_core::*;
use apex_server::daemon::Daemon;
use apex_server::proto::ClientMsg;
use apex_server::remote::Remote;
use apex_tool::Tool;

fn daemon() -> PathBuf {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("apex-tool-agent-test-{}-{n}.sock", std::process::id()));
    let p = path.clone();
    std::thread::spawn(move || Daemon::run_with(&p, "main", None).unwrap());
    let deadline = Instant::now() + Duration::from_secs(5);
    while !path.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    path
}

/// What the tests call a window: its path, its label in parentheses,
/// and its kind before them when it is not a file's (`errors `, the
/// session's errors window; `page DIR/ (claude 0b1c1425)`, a page). A
/// window's id is its own body; a face of one is called the same way.
fn name_of(c: &Remote, w: impl Into<FaceRef>) -> String {
    let (n, w) = (&c.node, w.into());
    let kind = match n.kind_of(w) {
        WinKind::File => String::new(),
        k => format!("{} ", k.name()),
    };
    let label = n.label_of(w).map(|l| format!(" ({l})")).unwrap_or_default();
    format!("{kind}{}{label}", n.path_of(w))
}

/// The conversation on window `w`, while it is the face showing.
fn conversation(c: &Remote, w: WindowId) -> Option<FaceRef> {
    c.node.state.window(w).ok().and_then(|x| x.top()).filter(|f| f.name == "conversation").map(|f| FaceRef::of(w, f.id))
}

/// The words in window `w`'s tag: those of the body it shows.
fn tag_of(c: &Remote, w: WindowId) -> String {
    let b = c.node.view_buffer(ViewId::Tag(w)).unwrap();
    c.node.state.buffer(b).unwrap().text.to_string()
}

/// The words offered in body `w`.
fn words_of(c: &Remote, w: impl Into<FaceRef>) -> Vec<String> {
    let w = w.into();
    apex_core::plumb::verbs_for(&c.node.state.meta.rules, &c.node.path_of(w), c.node.kind_of(w), Some(w), c.node.says_of(w))
}

fn window_named(c: &Remote, name: &str) -> Option<WindowId> {
    c.node.state.windows.keys().copied().find(|w| name_of(c, *w) == name)
}

/// Whether the window's body is dirty: written and not said to be whole.
fn dirty(c: &mut Remote, w: WindowId) -> bool {
    let _ = c.step(Duration::from_millis(50));
    let b = c.node.state.window(w).unwrap().body_buffer().unwrap();
    c.node.state.buffer(b).unwrap().dirty()
}

fn text_of(c: &Remote, w: impl Into<FaceRef>) -> String {
    let b = c.node.pane(w).unwrap().body_buffer().unwrap();
    c.node.state.buffer(b).unwrap().text.to_string()
}

/// The window's text once `ok` says so, and soon: sooner than the
/// pane's slow pass, so that it was the watch that saw the change.
fn wait_text(c: &mut Remote, name: &str, ok: impl Fn(&str) -> bool) -> String {
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut last = String::new();
    while Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
        if let Some(w) = window_named(c, name) {
            last = text_of(c, w);
            if ok(&last) {
                return last;
            }
        }
    }
    let all: Vec<(String, String)> = c.node.state.windows.keys().map(|w| (name_of(c, *w), text_of(c, *w))).collect();
    panic!("{name}: waited in vain; last saw {last:?}; windows: {all:?}");
}

fn wait_gone(c: &mut Remote, name: &str) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
        if window_named(c, name).is_none() {
            return;
        }
    }
    panic!("{name}: still there");
}

#[test]
fn an_agents_log_is_a_block_and_b3_on_it_opens_the_transcript() {
    let sock = daemon();
    let tmp = std::env::temp_dir().join(format!("apex-tool-agent-pane-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let logs = tmp.join("agent");
    let proj = tmp.join("proj");
    std::fs::create_dir_all(proj.join("src")).unwrap();
    // the agent's directory is a git repository, for Changes
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git").args(args).current_dir(&proj).env("GIT_AUTHOR_NAME", "t").env("GIT_AUTHOR_EMAIL", "t@t").env("GIT_COMMITTER_NAME", "t").env("GIT_COMMITTER_EMAIL", "t@t").output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    git(&["init", "-q"]);
    std::fs::write(proj.join("src/a.rs"), "a\nb\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "one"]);
    let rev = git(&["rev-parse", "HEAD"]);
    // and the directory has had a session before, for History
    let claude_home = tmp.join("claude-home");
    let past_dir = claude_home.join("projects").join(apex_tool_agent::history::claude_project(&tmp.display().to_string()));
    std::fs::create_dir_all(&past_dir).unwrap();
    std::fs::write(past_dir.join("deadbeef-1111.jsonl"), "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"an old prompt\"}}\n{\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"an old answer\"}]}}\n").unwrap();
    let muse_home = tmp.join("muse-home");
    let mday = muse_home.join("sessions/2026/09/14");
    std::fs::create_dir_all(mday.join("feedface-2222")).unwrap();
    std::fs::write(
        mday.join("feedface-2222/session.jsonl"),
        format!(
            "{{\"payload_type\":\"runtime.session.metadata\",\"payload\":{{\"record\":{{\"workspace_root\":\"{}\"}}}}}}\n{{\"payload_type\":\"runtime.session\",\"payload\":{{\"kind\":\"run\",\"event\":{{\"kind\":\"started\",\"prompt\":\"an old muse prompt\"}}}}}}\n{{\"payload_type\":\"runtime.session\",\"payload\":{{\"kind\":\"run\",\"event\":{{\"kind\":\"assistant_message_committed\",\"text\":\"an old muse answer\"}}}}}}\n",
            tmp.display()
        ),
    )
    .unwrap();
    let transcript = tmp.join("0b1c1425-aaaa.jsonl");
    std::fs::write(
        &transcript,
        concat!(
            "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"what is in hosts?\"}}\n",
            "{\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"tool_use\",\"id\":\"t1\",\"name\":\"Read\",\"input\":{\"file_path\":\"/etc/hosts\"}}]}}\n"
        ),
    )
    .unwrap();
    let ev = |event: &str| Event { ms: event::now_ms(), agent: "claude".into(), event: event.into(), session: "0b1c1425-aaaa".into(), cwd: proj.display().to_string(), transcript: Some(transcript.display().to_string()), ..Event::default() };
    event::append(&logs, &Event { kind: Some("startup".into()), rev: Some(rev.clone()), ..ev("SessionStart") }).unwrap();
    event::append(&logs, &Event { text: Some("what is in hosts?".into()), ..ev("UserPromptSubmit") }).unwrap();
    event::append(&logs, &Event { call: Some("t1".into()), tool: Some("Read".into()), title: Some("Read: /etc/hosts".into()), ..ev("PreToolUse") }).unwrap();

    let mut t = Tool::attach_to(&sock, "main", "agent").unwrap();
    // the page's converter: the markdown itself, so the test can read it
    t.set("Preview.md", "cat");
    let pane = Pane::start(t, Opts { pane: true, all: true, claude_home: claude_home.clone(), codex_home: tmp.join("codex-home"), muse_home: muse_home.clone(), agy_home: tmp.join("agy-home"), ..Opts::new(tmp.clone(), logs.clone()) }).unwrap();
    let served = std::thread::spawn(move || {
        let mut pane = pane;
        let r = pane.serve();
        if let Err(e) = &r {
            eprintln!("serve: {}", e.0);
        }
        r
    });
    let pane_name = format!("{}/ (agent)", tmp.display());
    let mut c = Remote::connect_as(&sock, "main", "watch", AttachmentKind::Tool).unwrap();
    let text = wait_text(&mut c, &pane_name, |t| t.contains("Read: /etc/hosts"));
    let home = std::env::var("HOME").unwrap_or_default();
    let dir = match proj.display().to_string().strip_prefix(&home) {
        Some(rest) if !home.is_empty() => format!("~{rest}"),
        _ => proj.display().to_string(),
    };
    assert_eq!(text, format!("– 1 agent\n\n▶ claude  {dir}  0b1c1425\n  what is in hosts?\n  ▶ Read: /etc/hosts\n"));

    // written while an agent works, the pane is dirty and pulsing
    let w = window_named(&c, &pane_name).unwrap();
    assert!(dirty(&mut c, w));

    // B3 on the agent's name: its transcript, beside the pane, named
    // for the agent's own directory
    let b = c.node.state.window(w).unwrap().body_buffer().unwrap();
    let chars: Vec<char> = text.chars().collect();
    let at = chars.windows(6).position(|w| w.iter().collect::<String>() == "claude").unwrap();
    let span = Span { buffer: b, q0: at, q1: at + 6 };
    c.send(&ClientMsg::Plumb { ctx: ExecCtx::Window(w), text: "claude".into(), dir: None, edit_only: false, dry: false, at: Some(span), sel: Some(span), alt: None, reverse: false, verb: None });
    let detail_name = format!("{}/ (claude 0b1c1425)", proj.display());
    let text = wait_text(&mut c, &detail_name, |t| t.contains("Read"));
    // the call the hooks said was running is marked so, though the
    // transcript only knows it was made
    assert_eq!(text, "~\n\nwhat is in hosts?\n\n▶ Read: /etc/hosts\n");

    // the result lands in the transcript and the hook says the call ended
    let mut f = std::fs::OpenOptions::new().append(true).open(&transcript).unwrap();
    std::io::Write::write_all(&mut f, b"{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"t1\",\"content\":\"127.0.0.1 localhost\"}]}}\n{\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"It names localhost.\"}]}}\n").unwrap();
    event::append(&logs, &Event { call: Some("t1".into()), ..ev("PostToolUse") }).unwrap();
    event::append(&logs, &Event { text: Some("It names localhost.".into()), ..ev("Stop") }).unwrap();
    let since = Instant::now();
    let text = wait_text(&mut c, &detail_name, |t| t.contains("localhost."));
    let took = since.elapsed();
    assert!(took < Duration::from_millis(1500), "the watch took {took:?} to say so");
    eprintln!("the watch said so in {took:?}");
    assert_eq!(text, "~\n\nwhat is in hosts?\n\n✓ Read: /etc/hosts\n    127.0.0.1 localhost\n• It names localhost.\n");
    let text = wait_text(&mut c, &pane_name, |t| t.contains("\n~ claude"));
    assert_eq!(text, format!("– 1 agent\n\n~ claude  {dir}  0b1c1425\n  what is in hosts?\n  • It names localhost.\n"));
    // no agent busy: the pane is clean
    let since = Instant::now();
    while dirty(&mut c, w) && since.elapsed() < Duration::from_secs(3) {}
    assert!(!dirty(&mut c, w), "the pane stayed dirty with no agent busy");
    eprintln!("the pane was clean in {:?}", since.elapsed());

    // Preview with dot in the block: the last exchange as a page, what
    // was asked quoted and then the answer; written again as the next
    // turn ends
    c.propose(apex_server::Proposal::Select { view: ViewId::Body(w), q0: at, q1: at }, Duration::from_secs(5)).unwrap();
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(w), text: "Preview".into() }, Duration::from_secs(5)).unwrap();
    let page_name = format!("page {detail_name}");
    let text = wait_text(&mut c, &page_name, |t| t.contains("localhost"));
    assert_eq!(text, "> what is in hosts?\n\nIt names localhost.\n");
    event::append(&logs, &Event { text: Some("and /etc/passwd?".into()), ..ev("UserPromptSubmit") }).unwrap();
    event::append(&logs, &Event { text: Some("Users, one a line.".into()), ..ev("Stop") }).unwrap();
    let text = wait_text(&mut c, &page_name, |t| t.contains("passwd"));
    assert_eq!(text, "> and /etc/passwd?\n\nUsers, one a line.\n");
    let page = window_named(&c, &page_name).unwrap();
    let tag = c.node.state.window(page).ok().and_then(|w| c.node.state.buffer(w.tag).ok()).map(|b| b.text.to_string()).unwrap();
    assert_eq!(tag, "Look Back Fwd Latest ");
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(page), text: "Back".into() }, Duration::from_secs(5)).unwrap();
    let text = wait_text(&mut c, &page_name, |t| t.contains("hosts"));
    assert_eq!(text, "> what is in hosts?\n\nIt names localhost.\n");
    // A new reply does not interrupt an older one being read.
    event::append(&logs, &Event { text: Some("and /etc/groups?".into()), ..ev("UserPromptSubmit") }).unwrap();
    event::append(&logs, &Event { text: Some("Groups, one a line.".into()), ..ev("Stop") }).unwrap();
    wait_text(&mut c, &pane_name, |t| t.contains("Groups, one a line."));
    assert_eq!(text_of(&c, page), "> what is in hosts?\n\nIt names localhost.\n");
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(page), text: "Fwd".into() }, Duration::from_secs(5)).unwrap();
    let text = wait_text(&mut c, &page_name, |t| t.contains("passwd"));
    assert_eq!(text, "> and /etc/passwd?\n\nUsers, one a line.\n");
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(page), text: "Latest".into() }, Duration::from_secs(5)).unwrap();
    let text = wait_text(&mut c, &page_name, |t| t.contains("groups"));
    assert_eq!(text, "> and /etc/groups?\n\nGroups, one a line.\n");
    // Preview again closes it
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(w), text: "Preview 0b1c".into() }, Duration::from_secs(5)).unwrap();
    wait_gone(&mut c, &page_name);

    // Goto with dot in the block: this agent was started outside apex,
    // and +Errors says so rather than going nowhere
    c.propose(apex_server::Proposal::Select { view: ViewId::Body(w), q0: at, q1: at }, Duration::from_secs(5)).unwrap();
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(w), text: "Goto".into() }, Duration::from_secs(5)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut said = String::new();
    while Instant::now() < deadline && !said.contains("not started in an apex window") {
        let _ = c.step(Duration::from_millis(20));
        said = c.node.state.windows.keys().filter(|x| c.node.window_kind(**x) == WinKind::Errors).map(|x| text_of(&c, *x)).collect();
    }
    assert!(said.contains("Goto 0b1c1425: claude was not started in an apex window"), "{said:?}");
    // a question: the block offers the words that answer it, +Errors
    // says nothing (the window's status is what says it asks), and the
    // hook waits on the log for the answer
    event::append(&logs, &Event { apex: Some("main".into()), win: Some(1), call: Some("t7".into()), title: Some("Bash: Remove the build directory".into()), ..ev("PermissionRequest") }).unwrap();
    let text = wait_text(&mut c, &pane_name, |t| t.contains("\n? claude"));
    assert!(text.contains("  ? Bash: Remove the build directory  Allow Deny Ask\n"), "{text}");
    let errs: String = c.node.state.windows.keys().filter(|x| c.node.window_kind(**x) == WinKind::Errors).map(|x| text_of(&c, *x)).collect();
    assert!(!errs.contains("asks:"), "{errs:?}");
    let from = std::fs::metadata(event::log_path(&logs, "0b1c1425-aaaa")).unwrap().len();
    let log = event::log_path(&logs, "0b1c1425-aaaa");
    let asked = std::thread::spawn(move || hook::await_decision(&log, from, "t7", Duration::from_secs(5)));
    let at = text.chars().collect::<Vec<char>>().windows(5).position(|w| w.iter().collect::<String>() == "Allow").unwrap();
    c.propose(apex_server::Proposal::Select { view: ViewId::Body(w), q0: at, q1: at }, Duration::from_secs(5)).unwrap();
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(w), text: "Allow".into() }, Duration::from_secs(5)).unwrap();
    assert_eq!(asked.join().unwrap(), Some("allow".to_string()));
    let text = wait_text(&mut c, &pane_name, |t| t.contains("\n▶ claude"));
    assert!(!text.contains("Allow Deny Ask"), "{text}");
    event::append(&logs, &Event { call: Some("t7".into()), ..ev("PostToolUse") }).unwrap();
    event::append(&logs, &Event { text: Some("Removed.".into()), ..ev("Stop") }).unwrap();
    wait_text(&mut c, &pane_name, |t| t.contains("Removed."));

    // Changes: the repository's diff since the session began, in a
    // window at its root, drawn as a diff
    std::fs::write(proj.join("src/a.rs"), "a\nB\nb\n").unwrap();
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(w), text: "Changes 0b1c".into() }, Duration::from_secs(5)).unwrap();
    let diff_name = format!("{}/ (claude 0b1c1425 diff)", proj.display());
    let text = wait_text(&mut c, &diff_name, |t| t.contains("@@"));
    assert!(text.starts_with(&format!("– changes in {} since the session began ({})\n\n M src/a.rs\n\n", proj.display(), &rev[..12])), "{text}");
    assert!(text.contains("+++ src/a.rs\n@@ -1,2 +1,3 @@\n a\n+B\n b\n"), "{text}");
    let dw = window_named(&c, &diff_name).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !c.node.pane(dw).is_some_and(|p| p.diff) && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert!(c.node.pane(dw).is_some_and(|p| p.diff), "the changes are drawn as a diff");

    // History: the directory's past sessions; B3 on an id opens its transcript
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(w), text: "History".into() }, Duration::from_secs(5)).unwrap();
    let hist_name = format!("{}/ (agent history)", tmp.display());
    let text = wait_text(&mut c, &hist_name, |t| t.contains("deadbeef-1111"));
    assert!(text.contains("  deadbeef-1111  "), "{text}");
    assert!(text.contains("  claude  an old prompt\n"), "{text}");
    assert!(text.contains("  muse  an old muse prompt\n"), "{text}");
    let hw = window_named(&c, &hist_name).unwrap();
    let hb = c.node.state.window(hw).unwrap().body_buffer().unwrap();
    let at = text.chars().collect::<Vec<char>>().windows(8).position(|x| x.iter().collect::<String>() == "deadbeef").unwrap();
    let span = Span { buffer: hb, q0: at, q1: at + 8 };
    c.send(&ClientMsg::Plumb { ctx: ExecCtx::Window(hw), text: "deadbeef".into(), dir: None, edit_only: false, dry: false, at: Some(span), sel: Some(span), alt: None, reverse: false, verb: None });
    let past_name = format!("{}/ (claude deadbeef)", tmp.display());
    let text = wait_text(&mut c, &past_name, |t| t.contains("old answer"));
    assert!(text.starts_with("– a past session, last worked in "), "{text}");
    assert!(text.ends_with("~\n\nan old prompt\n\n• an old answer\n"), "{text}");
    // and a muse session's, read from its log in its own shape
    let text = text_of(&c, hw);
    let at = text.chars().collect::<Vec<char>>().windows(8).position(|x| x.iter().collect::<String>() == "feedface").unwrap();
    let span = Span { buffer: hb, q0: at, q1: at + 8 };
    c.send(&ClientMsg::Plumb { ctx: ExecCtx::Window(hw), text: "feedface".into(), dir: None, edit_only: false, dry: false, at: Some(span), sel: Some(span), alt: None, reverse: false, verb: None });
    let mpast_name = format!("{}/ (muse feedface)", tmp.display());
    let text = wait_text(&mut c, &mpast_name, |t| t.contains("old muse answer"));
    assert!(text.starts_with("– a past session, last worked in "), "{text}");
    assert!(text.ends_with("~\n\nan old muse prompt\n\n• an old muse answer\n"), "{text}");

    // told where it was started, Goto has somewhere to go, and says nothing
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(w), text: "Goto 0b1c".into() }, Duration::from_secs(5)).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let _ = c.step(Duration::from_millis(20));
    let said: String = c.node.state.windows.keys().filter(|x| c.node.window_kind(**x) == WinKind::Errors).map(|x| text_of(&c, *x)).collect();
    assert_eq!(said.matches("Goto").count(), 1, "{said:?}");
    // an agent in a terminal of this very session: its verbs are offered
    // on that window too, and the three that answer while it asks
    let col = c.node.state.layout.cols.first().map(|x| x.id).unwrap();
    let tw = c.propose(apex_server::Proposal::NewWindow { col, name: format!("{}/", proj.display()), label: Some("term".into()), scratch: true, diagnostic: false }, Duration::from_secs(5)).unwrap().unwrap();
    let sid = c.node.state.meta.id.clone();
    assert!(!sid.is_empty());
    // the window's tools menu, once every verb wanted is in it (or,
    // wanting none, once Allow has gone)
    let menu = |c: &mut Remote, w: WindowId, want: &[&str]| -> Vec<String> {
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut v = Vec::new();
        while Instant::now() < deadline {
            let _ = c.step(Duration::from_millis(20));
            v = apex_core::plumb::verbs_for(&c.node.state.meta.rules, &c.node.window_path(w), c.node.window_kind(w), Some(w.into()), c.node.window_says(w));
            if (want.is_empty() && !v.iter().any(|x| x == "Allow")) || (!want.is_empty() && want.iter().all(|x| v.iter().any(|y| y == x))) {
                break;
            }
        }
        v
    };
    event::append(&logs, &Event { apex: Some(sid.clone()), win: Some(tw.0), ..ev("UserPromptSubmit") }).unwrap();
    let v = menu(&mut c, tw, &["Transcript", "Preview", "Changes"]);
    assert!(["Transcript", "Preview", "Changes"].iter().all(|x| v.iter().any(|y| y == x)), "{v:?}");
    assert!(!v.iter().any(|x| x == "Allow"), "{v:?}");
    // Preview in the agent's window is that agent's page
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(tw), text: "Preview".into() }, Duration::from_secs(5)).unwrap();
    wait_text(&mut c, &page_name, |t| t.contains("Removed."));
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(tw), text: "Preview".into() }, Duration::from_secs(5)).unwrap();
    wait_gone(&mut c, &page_name);
    // asking: Allow Deny Ask come to the window, and Allow there answers
    event::append(&logs, &Event { call: Some("t8".into()), title: Some("Bash: rm -rf target".into()), ..ev("PermissionRequest") }).unwrap();
    let v = menu(&mut c, tw, &["Allow", "Deny", "Ask"]);
    assert!(["Allow", "Deny", "Ask"].iter().all(|x| v.iter().any(|y| y == x)), "{v:?}");
    let log = event::log_path(&logs, "0b1c1425-aaaa");
    let from = std::fs::metadata(&log).unwrap().len();
    let asked = std::thread::spawn(move || hook::await_decision(&log, from, "t8", Duration::from_secs(5)));
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(tw), text: "Deny".into() }, Duration::from_secs(5)).unwrap();
    assert_eq!(asked.join().unwrap(), Some("deny".to_string()));
    let v = menu(&mut c, tw, &[]);
    assert!(!v.iter().any(|x| x == "Allow") && v.iter().any(|x| x == "Transcript"), "{v:?}");
    event::append(&logs, &Event { call: Some("t8".into()), ..ev("PostToolUse") }).unwrap();
    event::append(&logs, &Event { text: Some("Left it.".into()), ..ev("Stop") }).unwrap();
    wait_text(&mut c, &pane_name, |t| t.contains("Left it."));

    // Send with nothing to type into is said too: the agent's window is
    // one of this session's, typed into by the tool itself, and here it
    // is no terminal
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(w), text: "Send 0b1c hello".into() }, Duration::from_secs(5)).unwrap();
    let said = wait_text(&mut c, "errors ", |t| t.contains("Send:"));
    assert!(said.contains(&format!("Send: window {} is not a terminal", tw.0)), "{said:?}");

    // CopyContext in a file's window: its selection, or the line at dot
    // with no selection, with where it is, into the snarf buffer
    let fw = c.propose(apex_server::Proposal::NewWindow { col, name: proj.join("src/a.rs").display().to_string(), label: None, scratch: false, diagnostic: false }, Duration::from_secs(5)).unwrap().unwrap();
    let v = menu(&mut c, fw, &["CopyContext"]);
    assert!(v.iter().any(|x| x == "CopyContext"), "{v:?}");
    let fb = c.node.state.window(fw).unwrap().body_buffer().unwrap();
    let version = c.node.state.buffers[&fb].version;
    c.propose(apex_server::Proposal::Insert { buffer: fb, version, at: 0, text: "one\ntwo\n".into(), follow: false }, Duration::from_secs(5)).unwrap();
    c.propose(apex_server::Proposal::Select { view: ViewId::Body(fw), q0: 5, q1: 5 }, Duration::from_secs(5)).unwrap();
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(fw), text: "CopyContext".into() }, Duration::from_secs(5)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while !c.node.state.layout.snarf.contains(":2:") && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert_eq!(c.node.state.layout.snarf, format!("{}:2:\n```\ntwo\n```", proj.join("src/a.rs").display()));
    // A real selection still wins over the line at dot.
    c.propose(apex_server::Proposal::Select { view: ViewId::Body(fw), q0: 0, q1: 3 }, Duration::from_secs(5)).unwrap();
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(fw), text: "CopyContext".into() }, Duration::from_secs(5)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while !c.node.state.layout.snarf.contains(":1:") && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert_eq!(c.node.state.layout.snarf, format!("{}:1:\n```\none\n```", proj.join("src/a.rs").display()));

    // the session ends: the block goes, the log with it, and the
    // transcript window says so and stays
    event::append(&logs, &ev("SessionEnd")).unwrap();
    let text = wait_text(&mut c, &pane_name, |t| t.starts_with("– no agents"));
    assert!(!text.contains("0b1c1425"), "{text}");
    let since = Instant::now();
    while dirty(&mut c, w) && since.elapsed() < Duration::from_secs(3) {}
    assert!(!dirty(&mut c, w), "the pane stayed dirty with no agents");
    let text = wait_text(&mut c, &detail_name, |t| t.contains("gone"));
    let all: Vec<(String, String)> = c.node.state.windows.keys().map(|w| (name_of(&c, *w), text_of(&c, *w))).collect();
    assert!(text.ends_with("• It names localhost.\n– the agent is gone\n"), "{text:?}; windows: {all:?}");
    let deadline = Instant::now() + Duration::from_secs(3);
    while event::log_path(&logs, "0b1c1425-aaaa").exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!event::log_path(&logs, "0b1c1425-aaaa").exists());

    // Del on the pane ends the tool
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(w), text: "Del".into() }, Duration::from_secs(5)).unwrap();
    wait_gone(&mut c, &pane_name);
    served.join().unwrap().unwrap();
    let _ = std::fs::remove_dir_all(&tmp);
}

/// A muse agent's log is a block too, and B3 on it opens the
/// transcript -- found by the session, since Muse says nothing of
/// where its log is -- which follows the log as it grows.
#[test]
fn a_muse_agents_log_is_a_block_and_b3_on_it_opens_the_transcript() {
    let sock = daemon();
    let tmp = std::env::temp_dir().join(format!("apex-tool-agent-pane-muse-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let logs = tmp.join("agent");
    let proj = tmp.join("proj");
    let muse_home = tmp.join("muse-home");
    let transcript = muse_home.join("sessions/2026/10/05/01a10deb-2222/session.jsonl");
    std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::write(
        &transcript,
        format!(
            "{{\"payload_type\":\"runtime.session.metadata\",\"payload\":{{\"record\":{{\"workspace_root\":\"{}\"}}}}}}\n{{\"payload_type\":\"runtime.session\",\"payload\":{{\"kind\":\"run\",\"event\":{{\"kind\":\"started\",\"prompt\":\"what is in hosts?\"}}}}}}\n{{\"payload_type\":\"runtime.session\",\"payload\":{{\"kind\":\"run\",\"event\":{{\"kind\":\"assistant_tool_calls_committed\",\"tool_calls\":[{{\"name\":\"bash\",\"args\":\"{{\\\"command\\\":\\\"cat /etc/hosts\\\",\\\"description\\\":\\\"Read hosts\\\"}}\",\"call_id\":\"c1\"}}]}}}}}}\n",
            proj.display()
        ),
    )
    .unwrap();
    // no transcript path, as Muse has it: the pane looks the log up
    let ev = |event: &str| Event { ms: event::now_ms(), agent: "muse".into(), event: event.into(), session: "01a10deb-2222".into(), cwd: proj.display().to_string(), ..Event::default() };
    event::append(&logs, &Event { kind: Some("startup".into()), ..ev("SessionStart") }).unwrap();
    event::append(&logs, &Event { text: Some("what is in hosts?".into()), ..ev("UserPromptSubmit") }).unwrap();
    event::append(&logs, &Event { call: Some("c1".into()), tool: Some("bash".into()), title: Some("bash: Read hosts".into()), ..ev("PreToolUse") }).unwrap();

    let mut t = Tool::attach_to(&sock, "main", "agent").unwrap();
    t.set("Preview.md", "cat");
    let pane = Pane::start(t, Opts { pane: true, all: true, muse_home: muse_home.clone(), ..Opts::new(tmp.clone(), logs.clone()) }).unwrap();
    let served = std::thread::spawn(move || {
        let mut pane = pane;
        pane.serve()
    });
    let pane_name = format!("{}/ (agent)", tmp.display());
    let mut c = Remote::connect_as(&sock, "main", "watch", AttachmentKind::Tool).unwrap();
    let text = wait_text(&mut c, &pane_name, |t| t.contains("bash: Read hosts"));
    let home = std::env::var("HOME").unwrap_or_default();
    let dir = match proj.display().to_string().strip_prefix(&home) {
        Some(rest) if !home.is_empty() => format!("~{rest}"),
        _ => proj.display().to_string(),
    };
    assert_eq!(text, format!("– 1 agent\n\n▶ muse  {dir}  01a10deb\n  what is in hosts?\n  ▶ bash: Read hosts\n"));

    let w = window_named(&c, &pane_name).unwrap();
    let b = c.node.state.window(w).unwrap().body_buffer().unwrap();
    let chars: Vec<char> = text.chars().collect();
    let at = chars.windows(4).position(|w| w.iter().collect::<String>() == "muse").unwrap();
    let span = Span { buffer: b, q0: at, q1: at + 4 };
    c.send(&ClientMsg::Plumb { ctx: ExecCtx::Window(w), text: "muse".into(), dir: None, edit_only: false, dry: false, at: Some(span), sel: Some(span), alt: None, reverse: false, verb: None });
    let detail_name = format!("{}/ (muse 01a10deb)", proj.display());
    let text = wait_text(&mut c, &detail_name, |t| t.contains("bash"));
    assert_eq!(text, "~\n\nwhat is in hosts?\n\n▶ bash: Read hosts\n    cat /etc/hosts\n");

    // the result lands and the turn ends: the transcript and the block
    // say so, and the page has the answer
    let mut f = std::fs::OpenOptions::new().append(true).open(&transcript).unwrap();
    std::io::Write::write_all(&mut f, b"{\"payload_type\":\"runtime.session\",\"payload\":{\"kind\":\"run\",\"event\":{\"kind\":\"tool_result_batch_committed\",\"results\":[{\"tool_call_id\":\"c1\",\"text\":\"{\\\"output\\\":\\\"127.0.0.1 localhost\\\",\\\"exit_code\\\":0}\"}]}}}\n{\"payload_type\":\"runtime.session\",\"payload\":{\"kind\":\"run\",\"event\":{\"kind\":\"assistant_message_committed\",\"text\":\"It names localhost.\"}}}\n").unwrap();
    event::append(&logs, &Event { call: Some("c1".into()), ..ev("PostToolUse") }).unwrap();
    event::append(&logs, &Event { text: Some("It names localhost.".into()), ..ev("Stop") }).unwrap();
    let text = wait_text(&mut c, &detail_name, |t| t.contains("localhost."));
    assert_eq!(text, "~\n\nwhat is in hosts?\n\n✓ bash: Read hosts\n    cat /etc/hosts\n    127.0.0.1 localhost\n• It names localhost.\n");
    let text = wait_text(&mut c, &pane_name, |t| t.contains("\n~ muse"));
    assert_eq!(text, format!("– 1 agent\n\n~ muse  {dir}  01a10deb\n  what is in hosts?\n  • It names localhost.\n"));

    // Preview with dot in the block: the last exchange as a page
    c.propose(apex_server::Proposal::Select { view: ViewId::Body(w), q0: at, q1: at }, Duration::from_secs(5)).unwrap();
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(w), text: "Preview".into() }, Duration::from_secs(5)).unwrap();
    let page_name = format!("page {detail_name}");
    let text = wait_text(&mut c, &page_name, |t| t.contains("localhost"));
    assert_eq!(text, "> what is in hosts?\n\nIt names localhost.\n");

    // the session ends: the block goes, the log with it, and the
    // transcript window says so and stays
    event::append(&logs, &ev("SessionEnd")).unwrap();
    let text = wait_text(&mut c, &pane_name, |t| t.starts_with("– no agents"));
    assert!(text.contains("Start muse"), "{text}");
    assert!(!text.contains("01a10deb"), "{text}");
    let text = wait_text(&mut c, &detail_name, |t| t.contains("gone"));
    assert!(text.ends_with("• It names localhost.\n– the agent is gone\n"), "{text:?}");

    // Del on the pane ends the tool
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(w), text: "Del".into() }, Duration::from_secs(5)).unwrap();
    wait_gone(&mut c, &pane_name);
    served.join().unwrap().unwrap();
    let _ = std::fs::remove_dir_all(&tmp);
}

/// Every notification raised, in the queue's order: who raised it, and
/// the window it is on.
fn flags(c: &Remote) -> Vec<(String, WindowId)> {
    c.node.notifications().map(|n| (c.node.state.meta.attachments.get(&n.by).map(|a| a.name.clone()).unwrap_or_default(), n.window)).collect()
}

fn wait_flags(c: &mut Remote, ok: impl Fn(&[(String, WindowId)]) -> bool) -> Vec<(String, WindowId)> {
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut last = Vec::new();
    while Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
        last = flags(c);
        if ok(&last) {
            return last;
        }
    }
    panic!("the notifications waited in vain; last saw {last:?}");
}

/// Without `-a` there is no window of the tool's own: it serves the
/// session's terminals, and says an agent wants you with a
/// notification on the terminal it runs in, one an agent, raised as
/// the turn ends and lowered as the next one begins.
#[test]
fn with_no_pane_a_ready_agent_raises_a_notification_at_its_own_window() {
    let sock = daemon();
    let tmp = std::env::temp_dir().join(format!("apex-tool-agent-flags-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let logs = tmp.join("agent");
    let proj = tmp.join("proj");
    std::fs::create_dir_all(&proj).unwrap();

    let mut c = Remote::connect_as(&sock, "main", "watch", AttachmentKind::Tool).unwrap();
    let sid = c.node.state.meta.id.clone();
    assert!(!sid.is_empty());
    // the terminal the agent runs in
    let col = c.node.state.layout.cols.first().map(|x| x.id).unwrap();
    let tw = c.propose(apex_server::Proposal::NewWindow { col, name: format!("{}/", proj.display()), label: Some("term".into()), scratch: true, diagnostic: false }, Duration::from_secs(5)).unwrap().unwrap();

    let ev = |event: &str| Event {
        ms: event::now_ms(),
        agent: "claude".into(),
        event: event.into(),
        session: "0b1c1425-aaaa".into(),
        cwd: proj.display().to_string(),
        apex: Some(sid.clone()),
        win: Some(tw.0),
        ..Event::default()
    };
    event::append(&logs, &Event { kind: Some("startup".into()), ..ev("SessionStart") }).unwrap();
    event::append(&logs, &Event { text: Some("what is in hosts?".into()), ..ev("UserPromptSubmit") }).unwrap();

    let t = Tool::attach_to(&sock, "main", "agent").unwrap();
    let pane = Pane::start(t, Opts { claude_home: tmp.join("claude-home"), codex_home: tmp.join("codex-home"), ..Opts::new(tmp.clone(), logs.clone()) }).unwrap();
    // it is served until the session is over, which the test does not
    // wait for: nothing to Del, and nothing to join
    std::thread::spawn(move || {
        let mut pane = pane;
        if let Err(e) = pane.serve() {
            eprintln!("serve: {}", e.0);
        }
    });

    // the agent's verbs are on its own window, and there is no window
    // of the tool's own
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut menu = Vec::new();
    while Instant::now() < deadline && !["Transcript", "Preview", "Changes"].iter().all(|x| menu.iter().any(|y| y == x)) {
        let _ = c.step(Duration::from_millis(20));
        menu = apex_core::plumb::verbs_for(&c.node.state.meta.rules, &c.node.window_path(tw), c.node.window_kind(tw), Some(tw.into()), c.node.window_says(tw));
    }
    assert!(["Transcript", "Preview", "Changes"].iter().all(|x| menu.iter().any(|y| y == x)), "{menu:?}");
    assert!(window_named(&c, &format!("{}/ (agent)", tmp.display())).is_none(), "no pane was asked for");
    // at work, it wants nothing
    assert_eq!(flags(&c), Vec::new());

    // the turn ends: it wants you, and its terminal is notified
    event::append(&logs, &Event { text: Some("It names localhost.".into()), ..ev("Stop") }).unwrap();
    assert_eq!(wait_flags(&mut c, |f| !f.is_empty()), vec![("agent".to_string(), tw)]);

    // the next turn begins: the flag goes
    event::append(&logs, &Event { text: Some("and /etc/passwd?".into()), ..ev("UserPromptSubmit") }).unwrap();
    wait_flags(&mut c, |f| f.is_empty());

    // a question is wanting you too, and so is a turn that failed
    event::append(&logs, &Event { call: Some("t7".into()), title: Some("Bash: rm -rf target".into()), ..ev("PermissionRequest") }).unwrap();
    assert_eq!(wait_flags(&mut c, |f| !f.is_empty()), vec![("agent".to_string(), tw)]);

    // the user takes it: it is not raised again while the agent goes on
    // wanting the same thing
    let mut ui = Remote::connect_as(&sock, "main", "ui", AttachmentKind::Ui).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while ui.node.state.meta.notifications.is_empty() && Instant::now() < deadline {
        let _ = ui.step(Duration::from_millis(20));
    }
    ui.send(&ClientMsg::Unnotify { window: tw });
    wait_flags(&mut c, |f| f.is_empty());
    // (the UI goes, as one that has done its part: one left attached and
    // never stepped would be the leader no proposal is answered by)
    drop(ui);
    event::append(&logs, &Event { call: Some("t7".into()), kind: Some("deny".into()), ..ev("Decision") }).unwrap();
    std::thread::sleep(Duration::from_secs(1));
    let _ = c.step(Duration::from_millis(50));
    assert_eq!(flags(&c), Vec::new(), "a notification the user took came back");

    // back to work, and wanting you afresh: raised again
    event::append(&logs, &Event { call: Some("t7".into()), ..ev("PostToolUse") }).unwrap();
    event::append(&logs, &Event { text: Some("Left it.".into()), ..ev("Stop") }).unwrap();
    assert_eq!(wait_flags(&mut c, |f| !f.is_empty()), vec![("agent".to_string(), tw)]);

    // the agent goes, and so does its flag
    event::append(&logs, &ev("SessionEnd")).unwrap();
    wait_flags(&mut c, |f| f.is_empty());
    let _ = std::fs::remove_dir_all(&tmp);
}

/// An agent that says what it is doing itself (OSC 7501, as Claude Code
/// does) has its terminal marked by apex from that: the tool leaves the
/// window be, raising no notification of its own as a turn ends, and
/// putting no mark of its own on its handle.
#[test]
fn an_agent_saying_what_it_is_doing_is_left_to_apex() {
    let sock = daemon();
    let tmp = std::env::temp_dir().join(format!("apex-tool-agent-osc7501-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let logs = tmp.join("agent");
    let proj = tmp.join("proj");
    std::fs::create_dir_all(&proj).unwrap();

    let mut c = Remote::connect_as(&sock, "main", "watch", AttachmentKind::Tool).unwrap();
    let sid = c.node.state.meta.id.clone();
    // the agent's terminal, its program saying it is at work, then idle
    let say = r#"sh -c 'printf "\033]7501;state=working:app=claude\033\\\\"; sleep 30'"#;
    c.propose(apex_server::Proposal::Exec { ctx: apex_core::ExecCtx::Top, text: format!("Newterm {say}") }, Duration::from_secs(5)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let term = |c: &Remote| c.node.state.windows.values().find(|w| matches!(w.body, apex_core::Body::Term(_))).map(|w| w.id);
    let status = |c: &Remote, w: WindowId| match c.node.state.window(w).map(|x| x.body) {
        Ok(apex_core::Body::Term(t)) => c.node.state.terms.get(&t).map(|x| x.status.len()).unwrap_or(0),
        _ => 0,
    };
    while Instant::now() < deadline && !term(&c).is_some_and(|w| status(&c, w) > 0) {
        let _ = c.step(Duration::from_millis(20));
    }
    let tw = term(&c).expect("a terminal");
    assert!(status(&c, tw) > 0, "the program said it");

    let ev = |event: &str| Event {
        ms: event::now_ms(),
        agent: "claude".into(),
        event: event.into(),
        session: "0b1c1425-cccc".into(),
        cwd: proj.display().to_string(),
        apex: Some(sid.clone()),
        win: Some(tw.0),
        ..Event::default()
    };
    event::append(&logs, &Event { kind: Some("startup".into()), ..ev("SessionStart") }).unwrap();
    event::append(&logs, &Event { text: Some("what is in hosts?".into()), ..ev("UserPromptSubmit") }).unwrap();
    let t = Tool::attach_to(&sock, "main", "agent").unwrap();
    let pane = Pane::start(t, Opts { claude_home: tmp.join("claude-home"), codex_home: tmp.join("codex-home"), ..Opts::new(tmp.clone(), logs.clone()) }).unwrap();
    std::thread::spawn(move || {
        let mut pane = pane;
        let _ = pane.serve();
    });
    // the hooks say the turn ended: the tool, which would have raised a
    // notification, raises none -- the program's word is apex's to show
    event::append(&logs, &Event { text: Some("It names localhost.".into()), ..ev("Stop") }).unwrap();
    let until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < until {
        let _ = c.step(Duration::from_millis(20));
    }
    assert!(!flags(&c).iter().any(|(by, _)| by == "agent"), "{:?}", flags(&c));
    // and its window's status is apex's (the program at work), not the
    // tool's
    let by = c.node.window_status(tw).map(|s| (s.by, s.state));
    assert_eq!(by, Some((apex_core::SERVER, apex_core::status::State::Working)), "the window's status is the program's word, through apex");
}

/// ⌘↩ (`View`) in an agent's terminal: its conversation a lens on the
/// terminal -- a face of the terminal's window, and no window of its
/// own -- a document (a text of markdown, drawn as what it says), an
/// input strip under it; Send types the strip's text into the terminal;
/// View again gives the terminal back, and a draft left in the strip is
/// there the next time. What the agent is doing is its window's status,
/// not a line of the text.
#[test]
fn view_in_an_agents_terminal_is_its_conversation_with_a_prompt_under_it() {
    let sock = daemon();
    let tmp = std::env::temp_dir().join(format!("apex-tool-agent-lens-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let logs = tmp.join("agent");
    let proj = tmp.join("proj");
    std::fs::create_dir_all(&proj).unwrap();

    let mut c = Remote::connect_as(&sock, "main", "watch", AttachmentKind::Tool).unwrap();
    let sid = c.node.state.meta.id.clone();
    // the terminal the agent runs in: a real one, sh in it
    c.send(&ClientMsg::Set { key: "Newterm.shell".into(), value: "/bin/sh".into(), attachment: None });
    let _ = c.step(Duration::from_millis(50));
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Top, text: "Newterm".into() }, Duration::from_secs(5)).unwrap();
    let term = |c: &Remote| c.node.state.windows.values().find(|w| matches!(w.body, Body::Term(_))).map(|w| w.id);
    let deadline = Instant::now() + Duration::from_secs(5);
    while term(&c).is_none() && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    let tw = term(&c).expect("a terminal");
    let ev = |event: &str| Event { ms: event::now_ms(), agent: "claude".into(), event: event.into(), session: "0b1c1425-aaaa".into(), cwd: proj.display().to_string(), apex: Some(sid.clone()), win: Some(tw.0), ..Event::default() };
    event::append(&logs, &Event { kind: Some("startup".into()), ..ev("SessionStart") }).unwrap();
    event::append(&logs, &Event { text: Some("what is in hosts?".into()), ..ev("UserPromptSubmit") }).unwrap();
    event::append(&logs, &Event { text: Some("It names localhost.".into()), ..ev("Stop") }).unwrap();

    let t = Tool::attach_to(&sock, "main", "agent").unwrap();
    let pane = Pane::start(t, Opts { claude_home: tmp.join("claude-home"), codex_home: tmp.join("codex-home"), ..Opts::new(tmp.clone(), logs.clone()) }).unwrap();
    // what the window is and how its agent stands are said by the start
    // itself: the first pass may be the slow one, seconds off, when no
    // watch fires
    let deadline = Instant::now() + Duration::from_secs(5);
    while (c.node.window_icon(tw).is_none() || c.node.status_of(tw).is_none()) && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert!(c.node.window_icon(tw).is_some(), "the agent's icon, before any pass");
    assert!(c.node.status_of(tw).is_some(), "the agent's status, before any pass");
    std::thread::spawn(move || {
        let mut pane = pane;
        if let Err(e) = pane.serve() {
            eprintln!("serve: {}", e.0);
        }
    });
    // View on the terminal, once the agent's words are offered there
    let deadline = Instant::now() + Duration::from_secs(5);
    while !apex_core::plumb::claims_verb(&c.node.state.meta.rules, "View", &c.node.window_path(tw), c.node.window_kind(tw), tw.into(), apex_core::plumb::Said::none()) && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    let lensed = |c: &Remote| conversation(c, tw).filter(|l| c.node.pane(*l).is_some_and(|p| p.input.is_some()));
    let view = |c: &mut Remote| {
        c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(tw), text: "View".into() }, Duration::from_secs(5)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while lensed(c).is_none() && Instant::now() < deadline {
            let _ = c.step(Duration::from_millis(20));
        }
        lensed(c).expect("the conversation a lens on the terminal, with a strip")
    };
    let windows: Vec<WindowId> = c.node.state.windows.keys().copied().collect();
    let own_tag = tag_of(&c, tw);
    let own_words = words_of(&c, tw);
    let lens = view(&mut c);
    // one window still, the terminal's, where it was: the conversation
    // is a face of it, the one showing, and is named from it
    assert_eq!(c.node.state.windows.keys().copied().collect::<Vec<_>>(), windows, "no window made for it");
    assert!(c.node.state.layout.place_of(tw).is_some(), "the terminal's window keeps its place");
    assert_eq!(lens.window, tw);
    assert_eq!(c.node.shown(tw), lens, "the conversation shows");
    assert_eq!(c.node.state.window(tw).unwrap().faces.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["conversation"]);
    assert_eq!(c.node.name_of(lens), format!("{}%conversation", c.node.name_of(tw)));
    assert!(matches!(c.node.state.window(tw).unwrap().body, Body::Term(_)), "the window's own body is the terminal still");
    // what the window is, its icon says: the agent's own, a set the
    // tool gave the session (its maker's mark, which has no filled
    // drawing) -- the window's, whatever lens is on it
    let deadline = Instant::now() + Duration::from_secs(5);
    while c.node.window_icon(tw).is_none() && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    let (name, outline, filled) = c.node.window_icon(tw).expect("the agent's icon");
    assert_eq!(name, "agent-claude");
    assert!(outline.starts_with("<svg") && filled.is_none());
    assert_eq!((c.node.meta(tw, "icon"), c.node.meta(lens, "icon")), (Some("agent-claude"), None));
    // a text window of the tool's, drawn as a document: the markdown,
    // named in the agent's directory for the agent, labelled as its
    // transcript is
    let deadline = Instant::now() + Duration::from_secs(5);
    while !c.node.pane(lens).is_some_and(|w| w.doc && w.live.is_some()) && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    let lw = c.node.pane(lens).unwrap();
    assert!(matches!(lw.body, Body::Text(_)) && lw.doc && lw.live.is_some() && lw.owner.is_some(), "a document, the tool's");
    // (called nothing of its own: the tag is the terminal's, and says
    // the lens after its path)
    assert_eq!((name_of(&c, lens), c.node.label_of(lens)), (format!("{}/", proj.display()), None));
    assert_eq!(text_of(&c, lens), ":::prompt\nwhat is in hosts?\n:::\n\nIt names localhost.\n");
    // its words: the terminal's Changes among them, in its tag to be
    // B2'd, which is the agent's changes in a window of their own
    let words = words_of(&c, lens);
    assert!(["View", "Send", "Changes", "Stop"].iter().all(|x| words.iter().any(|y| y == x)), "{words:?}");
    assert!(!words.iter().any(|x| x == "Allow"), "nothing is asked: {words:?}");
    // they are the face's: the terminal's own body has the words it had,
    // the conversation's not among them. And the window's tag says the
    // words of the body that shows
    assert_eq!(words_of(&c, tw), own_words, "the terminal's own words are as they were");
    assert!(!own_words.iter().any(|x| x == "Send" || x == "Stop"), "{own_words:?}");
    let deadline = Instant::now() + Duration::from_secs(5);
    while tag_of(&c, tw) != "Look Changes Stop " && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert_eq!(tag_of(&c, tw), "Look Changes Stop ", "the tag follows the face");
    assert_ne!(own_tag, "Look Changes Stop ");
    c.propose(apex_server::Proposal::Exec { ctx: lens.ctx(), text: "Changes".into() }, Duration::from_secs(5)).unwrap();
    let diff = format!("{}/ (claude 0b1c1425 diff)", proj.display());
    wait_text(&mut c, &diff, |t| t.starts_with("–"));
    // its outline its turns, each at what was asked
    let outline = |c: &Remote| c.node.pane(lens).and_then(|w| w.body_buffer()).and_then(|b| c.node.state.buffer(b).ok()).and_then(|b| b.outline.clone()).map(|o| o.items.iter().map(|i| (i.at, i.title.clone())).collect::<Vec<_>>());
    let deadline = Instant::now() + Duration::from_secs(5);
    while outline(&c).is_none() && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert_eq!(outline(&c), Some(vec![(10, "what is in hosts?".to_string())]));
    // a prompt written in the strip and sent: typed into the terminal,
    // the strip empty
    let strip = |c: &Remote| c.node.pane(lens).and_then(|w| w.input).and_then(|b| c.node.state.buffer(b).ok()).map(|b| (b.id, b.version, b.text.to_string()));
    let (ib, version, _) = strip(&c).unwrap();
    c.propose(apex_server::Proposal::ReplaceRange { select: false, dir: None, buffer: ib, version, q0: 0, q1: 0, text: "echo hello-lens".into() }, Duration::from_secs(5)).unwrap();
    c.propose(apex_server::Proposal::Exec { ctx: lens.ctx(), text: "Send".into() }, Duration::from_secs(5)).unwrap();
    let Body::Term(tid) = c.node.state.window(tw).unwrap().body else { unreachable!() };
    let screen = |c: &Remote| c.node.state.terms.get(&tid).map(|t| t.grid.iter().map(|r| r.iter().map(|x| x.ch).collect::<String>()).collect::<Vec<_>>().join("\n")).unwrap_or_default();
    let deadline = Instant::now() + Duration::from_secs(8);
    while !screen(&c).lines().any(|l| l.trim() == "hello-lens") && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert!(screen(&c).lines().any(|l| l.trim() == "hello-lens"), "the prompt typed and entered: {}", screen(&c));
    assert_eq!(strip(&c).map(|s| s.2).as_deref(), Some(""));
    // and in the conversation at once, the prompt it will be when the
    // agent has it: the agent had nothing to do, so it is not queued
    let sent = ":::prompt\nwhat is in hosts?\n:::\n\nIt names localhost.\n\n:::prompt\necho hello-lens\n:::\n";
    let deadline = Instant::now() + Duration::from_secs(3);
    while text_of(&c, lens) != sent && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert_eq!(text_of(&c, lens), sent);
    assert_eq!(outline(&c).map(|o| o.len()), Some(1), "no turn of the outline until it is one");
    // `Send TEXT`: the text sent, a draft in the strip left as it is
    let (ib, version, _) = strip(&c).unwrap();
    c.propose(apex_server::Proposal::ReplaceRange { select: false, dir: None, buffer: ib, version, q0: 0, q1: 0, text: "a draft".into() }, Duration::from_secs(5)).unwrap();
    c.propose(apex_server::Proposal::Exec { ctx: lens.ctx(), text: "Send echo resent-lens".into() }, Duration::from_secs(5)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    while !screen(&c).lines().any(|l| l.trim() == "resent-lens") && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert!(screen(&c).lines().any(|l| l.trim() == "resent-lens"), "the text sent: {}", screen(&c));
    assert_eq!(strip(&c).map(|s| s.2).as_deref(), Some("a draft"), "the draft left");
    // sent behind one not yet taken: queued, and says so
    let deadline = Instant::now() + Duration::from_secs(3);
    while !text_of(&c, lens).ends_with(":::prompt\necho hello-lens\n:::\n\n:::aside\nQueued\n:::\n\n:::prompt\necho resent-lens\n:::\n") && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert!(text_of(&c, lens).ends_with(":::prompt\necho hello-lens\n:::\n\n:::aside\nQueued\n:::\n\n:::prompt\necho resent-lens\n:::\n"), "{}", text_of(&c, lens));
    let (ib, version, _) = strip(&c).unwrap();
    c.propose(apex_server::Proposal::ReplaceRange { select: false, dir: None, buffer: ib, version, q0: 0, q1: 7, text: String::new() }, Duration::from_secs(5)).unwrap();
    // a prompt of several lines, to Claude: typed, its lines broken with
    // ^J, not pasted (Claude Code makes a paste `<pasted_content>`) --
    // what the terminal's program reads shown as cat -v has it, the
    // program asking for bracketed paste as Claude Code does
    let (ib, version, _) = strip(&c).unwrap();
    c.propose(apex_server::Proposal::ReplaceRange { select: false, dir: None, buffer: ib, version, q0: 0, q1: 0, text: "printf '\\033[?2004h'; stty -icanon -echo; cat -v".into() }, Duration::from_secs(5)).unwrap();
    c.propose(apex_server::Proposal::Exec { ctx: lens.ctx(), text: "Send".into() }, Duration::from_secs(5)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    let (ib, version, _) = strip(&c).unwrap();
    c.propose(apex_server::Proposal::ReplaceRange { select: false, dir: None, buffer: ib, version, q0: 0, q1: 0, text: "first-line\nsecond-line".into() }, Duration::from_secs(5)).unwrap();
    c.propose(apex_server::Proposal::Exec { ctx: lens.ctx(), text: "Send".into() }, Duration::from_secs(5)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    while !screen(&c).lines().any(|l| l.trim() == "second-line") && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    let shown = screen(&c);
    assert!(shown.lines().any(|l| l.trim() == "first-line") && shown.lines().any(|l| l.trim() == "second-line"), "typed, a line each: {shown}");
    assert!(!shown.contains("200~") && !shown.contains("201~"), "not pasted: {shown}");
    // sent, it is no draft: View, View, and the strip is empty
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    c.propose(apex_server::Proposal::Exec { ctx: lens.ctx(), text: "View".into() }, Duration::from_secs(5)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while c.node.pane(lens).is_some() && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    let lens = view(&mut c);
    let strip = |c: &Remote| c.node.pane(lens).and_then(|w| w.input).and_then(|b| c.node.state.buffer(b).ok()).map(|b| (b.id, b.version, b.text.to_string()));
    assert_eq!(strip(&c).map(|s| s.2).as_deref(), Some(""), "a prompt sent came back as a draft");
    // a draft left in the strip, and View: the terminal back
    let (ib, version, _) = strip(&c).unwrap();
    c.propose(apex_server::Proposal::ReplaceRange { select: false, dir: None, buffer: ib, version, q0: 0, q1: 0, text: "half a thought".into() }, Duration::from_secs(5)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    c.propose(apex_server::Proposal::Exec { ctx: lens.ctx(), text: "View".into() }, Duration::from_secs(5)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while c.node.pane(lens).is_some() && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert!(c.node.pane(lens).is_none() && c.node.shown(tw) == FaceRef::body(tw) && c.node.state.window(tw).unwrap().faces.is_empty(), "the terminal back");
    assert!(c.node.state.window(tw).is_ok() && c.node.state.layout.place_of(tw).is_some(), "the face taken away, and not the window");
    assert_eq!(tag_of(&c, tw), own_tag, "the tag is the terminal's own again");
    assert_eq!(words_of(&c, tw), own_words);
    // and View again: the draft where it was
    let lens = view(&mut c);
    assert_eq!(c.node.pane(lens).and_then(|w| w.input).and_then(|b| c.node.state.buffer(b).ok()).map(|b| b.text.to_string()).as_deref(), Some("half a thought"));
    // scrolled, View, View: a conversation come back to is where it was
    // left, though the face is another
    let origin = |c: &Remote, l: FaceRef| c.node.pane(l).and_then(|w| w.body_buffer()).and_then(|b| c.node.state.buffer(b).ok()).and_then(|b| b.views.get(&l.view()).map(|v| v.origin));
    // (once the tool has put it where it was, which it does after the
    // face is up)
    let deadline = Instant::now() + Duration::from_secs(1);
    while Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    c.propose(apex_server::Proposal::Origin { view: lens.view(), at: 10 }, Duration::from_secs(5)).unwrap();
    c.propose(apex_server::Proposal::Exec { ctx: lens.ctx(), text: "View".into() }, Duration::from_secs(5)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while c.node.pane(lens).is_some() && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    let was = lens;
    let lens = view(&mut c);
    assert_ne!(lens, was, "a face put on anew");
    let deadline = Instant::now() + Duration::from_secs(5);
    while origin(&c, lens) != Some(10) && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert_eq!(origin(&c, lens), Some(10), "where it was left");
    assert_eq!(c.node.pane(lens).and_then(|w| w.input).and_then(|b| c.node.state.buffer(b).ok()).map(|b| b.text.to_string()).as_deref(), Some("half a thought"), "and its draft with it");
    // the agent, its turn over, took none of what was sent (they were
    // commands for the shell in its place): they go from the
    // conversation, a while after it was last heard from
    let settled = ":::prompt\nwhat is in hosts?\n:::\n\nIt names localhost.\n";
    let deadline = Instant::now() + Duration::from_secs(20);
    while text_of(&c, lens) != settled && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert_eq!(text_of(&c, lens), settled, "what was never taken is gone");
    // a prompt sent that it does take: there at once, and the same text
    // when the agent says it has it -- nothing written again
    c.propose(apex_server::Proposal::Exec { ctx: lens.ctx(), text: "Send build it".into() }, Duration::from_secs(5)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while !text_of(&c, lens).ends_with(":::prompt\nbuild it\n:::\n") && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert_eq!(text_of(&c, lens), ":::prompt\nwhat is in hosts?\n:::\n\nIt names localhost.\n\n:::prompt\nbuild it\n:::\n");
    // the next turn: what was asked put after what was there, and what
    // the agent is doing said by its window's status -- the terminal's,
    // which is its place's, and so the foot of the document -- and not
    // in the text
    event::append(&logs, &Event { text: Some("build it".into()), ..ev("UserPromptSubmit") }).unwrap();
    event::append(&logs, &Event { call: Some("c1".into()), title: Some("Bash: make".into()), ..ev("PreToolUse") }).unwrap();
    let said = |c: &Remote| c.node.window_status(tw).map(|s| (s.state, s.msg));
    let deadline = Instant::now() + Duration::from_secs(8);
    while !(said(&c) == Some((apex_core::status::State::Working, Some("Running make".into()))) && text_of(&c, lens).ends_with("build it\n:::\n")) && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert_eq!(said(&c), Some((apex_core::status::State::Working, Some("Running make".into()))));
    assert_eq!(text_of(&c, lens), ":::prompt\nwhat is in hosts?\n:::\n\nIt names localhost.\n\n:::prompt\nbuild it\n:::\n");
    let outline = |c: &Remote| c.node.pane(lens).and_then(|w| w.body_buffer()).and_then(|b| c.node.state.buffer(b).ok()).and_then(|b| b.outline.clone()).map(|o| o.items.iter().map(|i| (i.at, i.title.clone())).collect::<Vec<_>>());
    let deadline = Instant::now() + Duration::from_secs(5);
    while outline(&c).is_none_or(|o| o.len() < 2) && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert_eq!(outline(&c), Some(vec![(10, "what is in hosts?".to_string()), (64, "build it".to_string())]));
    // the call over: between its calls it is working, and says so
    event::append(&logs, &Event { call: Some("c1".into()), ..ev("PostToolUse") }).unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    while said(&c) != Some((apex_core::status::State::Working, Some("Working".into()))) && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert_eq!(said(&c), Some((apex_core::status::State::Working, Some("Working".into()))));
    assert!(!text_of(&c, lens).contains("Working") && !text_of(&c, lens).contains("Running"), "how it stands is not in the text");

    // it asks leave for a call: the question is the end of the
    // conversation, with the words that answer it, and those are words
    // of the conversation for as long as it asks -- its hook waiting,
    // as Claude Code's does, on a call of its own naming
    let words = |c: &Remote| words_of(c, lens);
    assert!(!words(&c).iter().any(|x| x == "Allow" || x == "Deny" || x == "Ask"), "nothing asked yet: {:?}", words(&c));
    event::append(&logs, &Event { call: Some("c2".into()), title: Some("Bash: rm -rf target".into()), ..ev("PreToolUse") }).unwrap();
    event::append(&logs, &Event { call: Some("claude-0badf00d".into()), title: Some("Bash: rm -rf target".into()), ..ev("PermissionRequest") }).unwrap();
    let asked = ":::prompt\nbuild it\n:::\n\n:::aside\n**It asks:** Bash: rm -rf target\n\nAllow Deny Ask\n:::\n";
    let deadline = Instant::now() + Duration::from_secs(8);
    while !(text_of(&c, lens).ends_with(asked) && ["Allow", "Deny", "Ask"].iter().all(|x| words(&c).iter().any(|y| y == x)) && said(&c).is_some_and(|s| s.0 == apex_core::status::State::Blocked)) && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert!(text_of(&c, lens).ends_with(asked), "{}", text_of(&c, lens));
    assert!(["Allow", "Deny", "Ask"].iter().all(|x| words(&c).iter().any(|y| y == x)), "{:?}", words(&c));
    assert_eq!(said(&c), Some((apex_core::status::State::Blocked, Some("Bash: rm -rf target — Allow, Deny or Ask".into()))), "how it is answered, and not that its terminal answers it");
    // B2 on Allow there: the answer the hook is waiting for
    let log = event::log_path(&logs, "0b1c1425-aaaa");
    let from = std::fs::metadata(&log).unwrap().len();
    let hook = std::thread::spawn(move || hook::await_decision(&log, from, "claude-0badf00d", Duration::from_secs(5)));
    c.propose(apex_server::Proposal::Exec { ctx: lens.ctx(), text: "Allow".into() }, Duration::from_secs(5)).unwrap();
    assert_eq!(hook.join().unwrap(), Some("allow".to_string()));
    // answered: the line says what was decided, and the words are gone
    // from the conversation's own
    let record = ":::prompt\nbuild it\n:::\n\n:::aside\nAllowed: Bash: rm -rf target\n:::\n";
    let deadline = Instant::now() + Duration::from_secs(8);
    while !(text_of(&c, lens).ends_with(record) && !words(&c).iter().any(|x| x == "Allow")) && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert!(text_of(&c, lens).ends_with(record), "{}", text_of(&c, lens));
    assert!(!words(&c).iter().any(|x| x == "Allow" || x == "Deny" || x == "Ask") && words(&c).iter().any(|x| x == "Stop"), "{:?}", words(&c));
    let _ = std::fs::remove_dir_all(&tmp);
}

/// A session resumed in a terminal (`claude --resume`, `/resume`): its
/// lens is its whole conversation, from its transcript -- what came
/// before the hooks said anything -- and, the terminal resuming another,
/// that one's.
#[test]
fn a_resumed_sessions_lens_is_its_whole_transcript() {
    let sock = daemon();
    let tmp = std::env::temp_dir().join(format!("apex-tool-agent-resumed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let logs = tmp.join("agent");
    let proj = tmp.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let claude = |prompt: &str, call: &str, answer: &str| {
        format!(
            "{{\"type\":\"user\",\"message\":{{\"role\":\"user\",\"content\":\"{prompt}\"}}}}\n{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"tool_use\",\"id\":\"t1\",\"name\":\"Bash\",\"input\":{{\"command\":\"{call}\"}}}}]}}}}\n{{\"type\":\"user\",\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"t1\",\"content\":\"ok\"}}]}}}}\n{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"text\",\"text\":\"{answer}\"}}]}}}}\n"
        )
    };
    let one = tmp.join("1111aaaa-0000.jsonl");
    std::fs::write(&one, claude("the old question", "ls old", "the old answer")).unwrap();
    let two = tmp.join("2222bbbb-0000.jsonl");
    std::fs::write(&two, claude("another question", "ls other", "another answer")).unwrap();

    let mut c = Remote::connect_as(&sock, "main", "watch", AttachmentKind::Tool).unwrap();
    let sid = c.node.state.meta.id.clone();
    let col = c.node.state.layout.cols.first().map(|x| x.id).unwrap();
    let tw = c.propose(apex_server::Proposal::NewWindow { col, name: format!("{}/", proj.display()), label: Some("term".into()), scratch: true, diagnostic: false }, Duration::from_secs(5)).unwrap().unwrap();
    let ev = |session: &str, path: &std::path::Path, event: &str| Event { ms: event::now_ms(), agent: "claude".into(), event: event.into(), session: session.into(), cwd: proj.display().to_string(), transcript: Some(path.display().to_string()), apex: Some(sid.clone()), win: Some(tw.0), ..Event::default() };
    // resumed: the hooks say only that it started again
    event::append(&logs, &Event { kind: Some("resume".into()), ..ev("1111aaaa-0000", &one, "SessionStart") }).unwrap();

    let mut t = Tool::attach_to(&sock, "main", "agent").unwrap();
    t.set("Preview.md", "cat");
    let pane = Pane::start(t, Opts { claude_home: tmp.join("claude-home"), codex_home: tmp.join("codex-home"), ..Opts::new(tmp.clone(), logs.clone()) }).unwrap();
    std::thread::spawn(move || {
        let mut pane = pane;
        if let Err(e) = pane.serve() {
            eprintln!("serve: {}", e.0);
        }
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !apex_core::plumb::claims_verb(&c.node.state.meta.rules, "View", &c.node.window_path(tw), c.node.window_kind(tw), tw.into(), apex_core::plumb::Said::none()) && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(tw), text: "View".into() }, Duration::from_secs(5)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while conversation(&c, tw).is_none() && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    let lens = conversation(&c, tw).expect("the conversation");
    let has = |c: &Remote, s: &str| c.node.pane(lens).is_some() && text_of(c, lens).contains(s);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !has(&c, "the old answer") && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    let text = text_of(&c, lens);
    assert!(text.contains(":::prompt\nthe old question\n:::\n") && text.contains(":::fold Ran a command\n- Bash: ls old\n:::\n") && text.contains("the old answer"), "{text}");
    // the terminal resumes another session: the lens is that one's
    std::thread::sleep(Duration::from_millis(20));
    event::append(&logs, &Event { kind: Some("resume".into()), ..ev("2222bbbb-0000", &two, "SessionStart") }).unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    while !has(&c, "another answer") && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    let text = text_of(&c, lens);
    assert!(text.contains("another answer") && !text.contains("the old answer"), "{text}");
    // and it follows the transcript as it grows
    let mut f = std::fs::OpenOptions::new().append(true).open(&two).unwrap();
    use std::io::Write;
    writeln!(f, "{{\"type\":\"user\",\"message\":{{\"role\":\"user\",\"content\":\"and then?\"}}}}").unwrap();
    // and what is typed while it works (steering) is a prompt too, as the
    // terminal shows it; another agent's message is not
    writeln!(f, "{{\"type\":\"attachment\",\"attachment\":{{\"type\":\"queued_command\",\"prompt\":\"no, the other one\",\"commandMode\":\"prompt\",\"origin\":{{\"kind\":\"human\"}}}}}}").unwrap();
    writeln!(f, "{{\"type\":\"attachment\",\"attachment\":{{\"type\":\"queued_command\",\"prompt\":\"from a peer\",\"commandMode\":\"prompt\",\"origin\":{{\"kind\":\"peer\"}}}}}}").unwrap();
    event::append(&logs, &Event { text: Some("and then?".into()), ..ev("2222bbbb-0000", &two, "UserPromptSubmit") }).unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    while !has(&c, ":::prompt\nno, the other one\n:::") && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert!(has(&c, ":::prompt\nand then?\n:::") && has(&c, ":::prompt\nno, the other one\n:::") && !has(&c, "from a peer"), "{}", text_of(&c, lens));
    let _ = std::fs::remove_dir_all(&tmp);
}

/// An Antigravity (`agy`) agent's log is a block too, its PreInvocation
/// starts a turn, B3 opens its transcript with live glyphs keyed by
/// `stepIdx`, and History finds past sessions via `history.jsonl`.
#[test]
fn an_agy_agents_log_is_a_block_and_b3_on_it_opens_the_transcript() {
    let sock = daemon();
    let tmp = std::env::temp_dir().join(format!("apex-tool-agent-pane-agy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let logs = tmp.join("agent");
    let proj = tmp.join("proj");
    let agy_home = tmp.join("agy-home");
    let transcript = agy_home.join("brain/82316aaa-3333/.system_generated/logs/transcript.jsonl");
    std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::write(
        &transcript,
        concat!(
            "{\"step_index\":0,\"source\":\"USER_EXPLICIT\",\"type\":\"USER_INPUT\",\"status\":\"DONE\",\"content\":\"<USER_REQUEST>\\nwhat is in hosts?\\n</USER_REQUEST>\"}\n",
            "{\"step_index\":1,\"source\":\"MODEL\",\"type\":\"PLANNER_RESPONSE\",\"status\":\"DONE\",\"tool_calls\":[{\"name\":\"run_command\",\"args\":{\"CommandLine\":\"\\\"cat /etc/hosts\\\"\",\"toolSummary\":\"\\\"Read hosts\\\"\"}}]}\n"
        ),
    )
    .unwrap();
    let past_transcript = agy_home.join("brain/cafebabe-4444/.system_generated/logs/transcript.jsonl");
    std::fs::create_dir_all(past_transcript.parent().unwrap()).unwrap();
    std::fs::write(
        &past_transcript,
        concat!(
            "{\"step_index\":0,\"source\":\"USER_EXPLICIT\",\"type\":\"USER_INPUT\",\"status\":\"DONE\",\"content\":\"<USER_REQUEST>\\nan old agy prompt\\n</USER_REQUEST>\"}\n",
            "{\"step_index\":1,\"source\":\"MODEL\",\"type\":\"PLANNER_RESPONSE\",\"status\":\"DONE\",\"content\":\"an old agy answer\"}\n"
        ),
    )
    .unwrap();
    std::fs::write(
        agy_home.join("history.jsonl"),
        format!("{{\"conversationId\":\"cafebabe-4444\",\"workspace\":\"{}\",\"display\":\"an old agy prompt\",\"timestamp\":1000}}\n", tmp.display()),
    )
    .unwrap();

    let ev = |event: &str| Event {
        ms: event::now_ms(),
        agent: "agy".into(),
        event: event.into(),
        session: "82316aaa-3333".into(),
        cwd: proj.display().to_string(),
        transcript: Some(transcript.display().to_string()),
        ..Event::default()
    };
    event::append(&logs, &ev("SessionStart")).unwrap();
    event::append(&logs, &Event { text: Some("what is in hosts?".into()), ..ev("PreInvocation") }).unwrap();
    event::append(&logs, &Event { call: Some("step-2".into()), tool: Some("run_command".into()), title: Some("run_command: Read hosts".into()), ..ev("PreToolUse") }).unwrap();

    let mut t = Tool::attach_to(&sock, "main", "agent").unwrap();
    t.set("Preview.md", "cat");
    let pane = Pane::start(
        t,
        Opts { pane: true, all: true, claude_home: tmp.join("claude-home"), codex_home: tmp.join("codex-home"), muse_home: tmp.join("muse-home"), pi_home: tmp.join("pi-home"), agy_home: agy_home.clone(), ..Opts::new(tmp.clone(), logs.clone()) },
    )
    .unwrap();
    let served = std::thread::spawn(move || {
        let mut pane = pane;
        pane.serve()
    });
    let pane_name = format!("{}/ (agent)", tmp.display());
    let mut c = Remote::connect_as(&sock, "main", "watch", AttachmentKind::Tool).unwrap();
    let text = wait_text(&mut c, &pane_name, |t| t.contains("run_command: Read hosts"));
    let home = std::env::var("HOME").unwrap_or_default();
    let dir = match proj.display().to_string().strip_prefix(&home) {
        Some(rest) if !home.is_empty() => format!("~{rest}"),
        _ => proj.display().to_string(),
    };
    assert_eq!(text, format!("– 1 agent\n\n▶ agy  {dir}  82316aaa\n  what is in hosts?\n  ▶ run_command: Read hosts\n"));

    let w = window_named(&c, &pane_name).unwrap();
    let b = c.node.state.window(w).unwrap().body_buffer().unwrap();
    let chars: Vec<char> = text.chars().collect();
    let at = chars.windows(3).position(|w| w.iter().collect::<String>() == "agy").unwrap();
    let span = Span { buffer: b, q0: at, q1: at + 3 };
    c.send(&ClientMsg::Plumb { ctx: ExecCtx::Window(w), text: "agy".into(), dir: None, edit_only: false, dry: false, at: Some(span), sel: Some(span), alt: None, reverse: false, verb: None });
    let detail_name = format!("{}/ (agy 82316aaa)", proj.display());
    let text = wait_text(&mut c, &detail_name, |t| t.contains("run_command"));
    assert_eq!(text, "~\n\nwhat is in hosts?\n\n▶ run_command: Read hosts\n    cat /etc/hosts\n");

    let mut f = std::fs::OpenOptions::new().append(true).open(&transcript).unwrap();
    std::io::Write::write_all(
        &mut f,
        b"{\"step_index\":2,\"source\":\"MODEL\",\"type\":\"GENERIC\",\"status\":\"DONE\",\"content\":\"Created At: 2026-11-25T13:17:01-05:00\\n127.0.0.1 localhost\"}\n{\"step_index\":3,\"source\":\"MODEL\",\"type\":\"PLANNER_RESPONSE\",\"status\":\"DONE\",\"content\":\"It names localhost.\"}\n",
    )
    .unwrap();
    event::append(&logs, &Event { call: Some("step-2".into()), ..ev("PostToolUse") }).unwrap();
    event::append(&logs, &Event { text: Some("It names localhost.".into()), ..ev("Stop") }).unwrap();
    let text = wait_text(&mut c, &detail_name, |t| t.contains("localhost."));
    assert_eq!(text, "~\n\nwhat is in hosts?\n\n✓ run_command: Read hosts\n    cat /etc/hosts\n    127.0.0.1 localhost\n• It names localhost.\n");
    let text = wait_text(&mut c, &pane_name, |t| t.contains("\n~ agy"));
    assert_eq!(text, format!("– 1 agent\n\n~ agy  {dir}  82316aaa\n  what is in hosts?\n  • It names localhost.\n"));

    // Preview with dot in the block
    c.propose(apex_server::Proposal::Select { view: ViewId::Body(w), q0: at, q1: at }, Duration::from_secs(5)).unwrap();
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(w), text: "Preview".into() }, Duration::from_secs(5)).unwrap();
    let page_name = format!("page {detail_name}");
    let text = wait_text(&mut c, &page_name, |t| t.contains("localhost"));
    assert_eq!(text, "> what is in hosts?\n\nIt names localhost.\n");

    // History lists the past agy session and B3 opens its transcript
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(w), text: "History".into() }, Duration::from_secs(5)).unwrap();
    let hist_name = format!("{}/ (agent history)", tmp.display());
    let text = wait_text(&mut c, &hist_name, |t| t.contains("cafebabe-4444"));
    assert!(text.contains("  agy  an old agy prompt\n"), "{text}");
    let hw = window_named(&c, &hist_name).unwrap();
    let hb = c.node.state.window(hw).unwrap().body_buffer().unwrap();
    let hat = text.chars().collect::<Vec<char>>().windows(8).position(|x| x.iter().collect::<String>() == "cafebabe").unwrap();
    let span = Span { buffer: hb, q0: hat, q1: hat + 8 };
    c.send(&ClientMsg::Plumb { ctx: ExecCtx::Window(hw), text: "cafebabe".into(), dir: None, edit_only: false, dry: false, at: Some(span), sel: Some(span), alt: None, reverse: false, verb: None });
    let past_name = format!("{}/ (agy cafebabe)", tmp.display());
    let text = wait_text(&mut c, &past_name, |t| t.contains("old agy answer"));
    assert!(text.ends_with("~\n\nan old agy prompt\n\n• an old agy answer\n"), "{text}");

    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(w), text: "Del".into() }, Duration::from_secs(5)).unwrap();
    wait_gone(&mut c, &pane_name);
    served.join().unwrap().unwrap();
    let _ = std::fs::remove_dir_all(&tmp);
}
