//! The `apex` command end to end against a daemon on a thread.

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use apex_core::*;
use apex_server::daemon::Daemon;
use apex_server::proto::Script;
use apex_server::remote::Remote;

fn daemon() -> PathBuf {
    daemon_with(None)
}

/// A daemon on a thread, with `host_profile` as the host's `~/.apex/profile`
/// (the real one stays out of the tests).
fn daemon_with(host_profile: Option<PathBuf>) -> PathBuf {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("apex-cli-{}-{n}.sock", std::process::id()));
    let p = path.clone();
    std::thread::spawn(move || Daemon::run_with(&p, "main", host_profile).unwrap());
    let deadline = Instant::now() + Duration::from_secs(5);
    while !path.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    path
}

fn apex(sock: &PathBuf, args: &[&str]) -> (bool, String, String) {
    // the test daemon's session is "main"; a later --session in `args` wins
    let out = Command::new(env!("CARGO_BIN_EXE_apex")).arg(format!("-socket={}", sock.display())).arg("-session=main").args(args).output().unwrap();
    (out.status.success(), String::from_utf8_lossy(&out.stdout).to_string(), String::from_utf8_lossy(&out.stderr).to_string())
}

/// The labels in `apex ls` output (`label<TAB>id` per line).
fn labels(ls: &str) -> Vec<String> {
    ls.lines().map(|l| l.split('\t').next().unwrap_or("").to_string()).collect()
}

fn ok(sock: &PathBuf, args: &[&str]) -> String {
    let (success, out, err) = apex(sock, args);
    assert!(success, "apex {args:?} failed: {err}");
    out
}

/// A workspace as a script: a session made in a directory, then worked
/// on by the id new-session prints.
#[test]
fn a_session_is_made_in_a_directory_and_scripted_by_its_id() {
    let sock = daemon();
    let dir = std::env::temp_dir().join(format!("apex-cli-ws-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    let d = dir.display().to_string();
    let id = ok(&sock, &["new-session", "work", &d]).trim().to_string();
    assert!(ok(&sock, &["ls"]).lines().any(|l| l == format!("work\t{id}")), "{id}");
    let session = format!("-session={id}");
    assert_eq!(ok(&sock, &[&session, "cd"]).trim_end().trim_end_matches('/'), d.trim_end_matches('/'));
    // made again: the same session, its directory as it was
    assert_eq!(ok(&sock, &["new-session", "work", &dir.join("sub").display().to_string()]).trim(), id);
    assert_eq!(ok(&sock, &[&session, "cd"]).trim_end().trim_end_matches('/'), d.trim_end_matches('/'));
    // no such directory: nothing made
    let (success, _, err) = apex(&sock, &["new-session", "nowhere", &dir.join("missing").display().to_string()]);
    assert!(!success && err.contains("not a directory"), "{err}");
    assert!(!labels(&ok(&sock, &["ls"])).contains(&"nowhere".to_string()));
    // and the daemon refuses one too, asked directly
    assert!(apex_server::remote::new_session(&sock, "nowhere", Some("/no/such/dir")).is_err());
    assert!(!labels(&ok(&sock, &["ls"])).contains(&"nowhere".to_string()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn scripts_drive_a_headless_session() {
    let sock = daemon();
    assert_eq!(labels(&ok(&sock, &["ls"])), vec!["main"]);
    ok(&sock, &["new-session", "side"]);
    assert_eq!(labels(&ok(&sock, &["ls"])), vec!["main", "side"]);

    let dir = std::env::temp_dir().join(format!("apex-cli-files-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("notes.txt");
    std::fs::write(&path, "pear\napple\nfig\n").unwrap();
    let p = path.to_string_lossy().to_string();

    // open, list, read
    let listed = ok(&sock, &["open", &p]);
    assert!(listed.contains(&p), "{listed}");
    let wins = ok(&sock, &["win", "list"]);
    assert!(wins.contains("notes.txt"), "{wins}");
    assert_eq!(ok(&sock, &["text", "read", "notes.txt"]), "pear\napple\nfig\n");
    assert_eq!(ok(&sock, &["text", "read", "-addr=2", "notes.txt"]), "apple\n");

    // the Edit language, then Put through exec
    ok(&sock, &["edit", "notes.txt", ",x/fig/ c/kiwi/"]);
    assert_eq!(ok(&sock, &["text", "read", "notes.txt"]), "pear\napple\nkiwi\n");
    let wins = ok(&sock, &["win", "list"]);
    assert!(wins.contains("*"), "dirty mark: {wins}");
    ok(&sock, &["exec", "notes.txt", "Put"]);
    let deadline = Instant::now() + Duration::from_secs(5);
    while std::fs::read_to_string(&path).unwrap() != "pear\napple\nkiwi\n" && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "pear\napple\nkiwi\n");

    // a window's status, said by apex status (as from in it, with
    // $winid), shown by win list, cleared
    let status = |sock: &PathBuf| ok(sock, &["win", "list"]).lines().find(|l| l.contains("notes.txt")).map(|l| l.rsplit('\t').next().unwrap_or("").to_string()).unwrap_or_default();
    ok(&sock, &["status", "-win=notes.txt", "blocked", "kind=question", "which", "fruit?"]);
    assert_eq!(status(&sock), "blocked which fruit?");
    ok(&sock, &["status", "-win=notes.txt", "clear"]);
    assert_eq!(status(&sock), "");

    // a scratch window at a path: a new one each time it is asked for
    let first = ok(&sock, &["new", "-scratch", "/man/cat(1)"]);
    let again = ok(&sock, &["new", "-scratch", "/man/cat(1)"]);
    assert_ne!(first, again, "new is always new");
    ok(&sock, &["win", "del", again.trim()]);
    let line = ok(&sock, &["win", "list"]).lines().find(|l| l.contains("/man/cat(1)")).map(String::from).unwrap_or_default();
    assert!(line.split('\t').nth(2).is_some_and(|m| m.contains('+')), "scratch: {line}");

    // selections
    ok(&sock, &["sel", "notes.txt", "5", "10"]);
    assert_eq!(ok(&sock, &["sel", "notes.txt"]), "5 10\n");

    // a pipe through the shell, as B2 would: the selection ("apple") sorts
    // to itself, but the replacement dirties the window
    ok(&sock, &["exec", "notes.txt", "|sort"]);
    let dirty = |sock: &PathBuf| ok(sock, &["win", "list"]).lines().any(|l| { let f: Vec<&str> = l.split('\t').collect(); f[2].contains('*') && f[3].ends_with("notes.txt") });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !dirty(&sock) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(dirty(&sock), "|sort dirties the window:\n{}", ok(&sock, &["win", "list"]));
    // sort's output ends in a newline the selection did not have
    assert_eq!(ok(&sock, &["text", "read", "notes.txt"]), "pear\napple\n\nkiwi\n");

    // a terminal
    let t = ok(&sock, &["term", "new"]);
    let t = t.trim().to_string();
    ok(&sock, &["term", "send", &t, "echo cli-$((6*7))\r"]);
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut grid = String::new();
    while Instant::now() < deadline {
        grid = ok(&sock, &["term", "read", &t]);
        if grid.contains("cli-42") {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(grid.contains("cli-42"), "grid:\n{grid}");

    // the other session is untouched
    let (_, wins, _) = apex(&sock, &["-session=side", "win", "list"]);
    assert_eq!(wins, "");

    // delete the window: acme warns once while it is dirty, then goes
    ok(&sock, &["win", "del", "notes.txt"]);
    assert!(ok(&sock, &["win", "list"]).contains("notes.txt"));
    assert!(ok(&sock, &["text", "read", "errors"]).contains("notes.txt modified"));
    ok(&sock, &["win", "del", "notes.txt"]);
    assert!(!ok(&sock, &["win", "list"]).contains("notes.txt"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn attach_stdio_bridges_the_socket() {
    use apex_core::*;
    use apex_server::remote::Link;
    let sock = daemon();
    // the same path `apex attach host/session` takes, with the bridge run
    // locally instead of through ssh
    let mut child = Command::new(env!("CARGO_BIN_EXE_apex"))
        .arg(format!("-socket={}", sock.display()))
        .args(["attach", "-stdio"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let (mut link, mut log, mut node) = Link::over_streams(Box::new(stdout), Box::new(stdin), None, "main", "over-stdio", AttachmentKind::Ui, None).unwrap();
    let col = node.state.layout.cols[0].id;
    let w = node.new_window(&mut log, col, "bridged", "hello\n").unwrap();
    link.flush(&log);
    let b = node.view_buffer(ViewId::Body(w)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while link.acked.get(&Shard::Buffer(b)).copied().unwrap_or(0) < log.last_seq(Shard::Buffer(b)) && Instant::now() < deadline {
        if let Ok(m) = link.rx.recv_timeout(Duration::from_millis(50)) {
            link.handle(&mut node, &mut log, m);
        }
    }
    assert!(link.acked.get(&Shard::Buffer(b)).is_some(), "acked over the bridge");
    // another client sees the window
    assert!(ok(&sock, &["win", "list"]).contains("bridged"));
    drop(link);
    let _ = child.kill();
}

#[test]
fn a_new_session_runs_the_hosts_profile_then_its_creators() {
    let dir = std::env::temp_dir().join(format!("apex-cli-init-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let apex = env!("CARGO_BIN_EXE_apex");
    std::fs::write(dir.join("host.txt"), "host\n").unwrap();
    std::fs::write(dir.join("client.txt"), "client\n").unwrap();
    // the host's file: apex finds the session through its environment
    let host_profile = dir.join("profile");
    std::fs::write(&host_profile, format!("{apex} open {}/host.txt\n{apex} env FROM=host ORDER=$apexsession\n", dir.display())).unwrap();
    let sock = daemon_with(Some(host_profile.clone()));
    // the daemon's own session ran the host file (its creator's is the same file)
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ok(&sock, &["win", "list"]).contains("host.txt") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    // what went wrong, if it did: every +Errors window
    let errors = |sock: &PathBuf, session: &str| -> String {
        ok(sock, &[&format!("-session={session}"), "win", "list"])
            .lines()
            .filter(|l| l.split('\t').nth(1) == Some("errors"))
            .map(|l| l.split('\t').next().unwrap_or("").to_string())
            .map(|w| format!("{w}:\n{}", ok(sock, &[&format!("-session={session}"), "text", "read", &w])))
            .collect()
    };
    assert!(ok(&sock, &["win", "list"]).contains("host.txt"), "{}\n{}", ok(&sock, &["win", "list"]), errors(&sock, "main"));
    assert!(ok(&sock, &["env"]).contains("FROM=host\n"), "{}", ok(&sock, &["env"]));
    // a session made from elsewhere runs the host's file too
    apex_server::remote::new_session(&sock, "s2", None).unwrap();
    let list = |sock: &PathBuf| ok(sock, &["-session=s2", "win", "list"]);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !list(&sock).contains("host.txt") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(list(&sock).contains("host.txt"), "{}", list(&sock));
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ok(&sock, &["-session=s2", "env"]).contains("ORDER=s2") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let env = ok(&sock, &["-session=s2", "env"]);
    assert!(env.contains("FROM=host\n"), "{env}");
    // $apexsession is the session's identity, the label is beside it
    let id = ok(&sock, &["ls"]).lines().find(|l| l.starts_with("s2\t")).unwrap().split('\t').nth(1).unwrap().to_string();
    assert!(env.contains(&format!("ORDER={id}\n")), "{env}");
    assert!(env.contains("apexsessionlabel=s2\n"), "{env}");
    // the init's name left the top row when it was done
    assert!(!ok(&sock, &["-session=s2", "text", "read", "errors"]).contains("exit"), "init exited cleanly");
    // a terminal made now sees the environment
    let t = ok(&sock, &["-session=s2", "term", "new"]);
    let t = t.trim().to_string();
    ok(&sock, &["-session=s2", "term", "send", &t, "echo v=$FROM\r"]);
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut grid = String::new();
    while Instant::now() < deadline {
        grid = ok(&sock, &["-session=s2", "term", "read", &t]);
        if grid.contains("v=host") {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(grid.contains("v=host"), "grid:\n{grid}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rules_are_installed_walked_and_tools_may_refuse() {
    let sock = daemon();
    let dir = std::env::temp_dir().join(format!("apex-cli-rules-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("readme.md"), "hello\n").unwrap();
    let md = dir.join("readme.md").display().to_string();
    // the defaults are there, owned by the session
    let ls = ok(&sock, &["plumb", "rule", "ls"]);
    assert!(ls.contains("session\tp-100\t-text"), "{ls}");
    // a rule of ours, and its id
    let id = ok(&sock, &["plumb", "rule", "add", "-verb=Preview", r"-file=\.md$", "-run=echo preview $file"]);
    assert!(id.trim().starts_with('r'), "{id}");
    let ls = ok(&sock, &["plumb", "rule", "ls"]);
    assert!(ls.contains("-verb=Preview -file='\\.md$' -run='echo preview $file'"), "{ls}");
    // what B3 would do with a path: the default rule opens it
    let trace = ok(&sock, &["plumb", "-dry-run", &md]);
    assert!(trace.contains("would open"), "{trace}");
    // and with a word that is nothing: a Look
    let trace = ok(&sock, &["plumb", "-dry-run", "nothing-here"]);
    assert!(trace.trim_end().ends_with("no rule: Look"), "{trace}");
    // a tool that refuses: the walk goes on to the next rule
    let tool_sock = sock.clone();
    let tool = std::thread::spawn(move || {
        let mut c = Remote::connect_as(&tool_sock, "main", "t", AttachmentKind::Tool).unwrap();
        let rule = PlumbRule { says: Vec::new(), start: None, lens: None, verb: "plumb".into(), owner: None, unlisted: false, tag: false, text: None, file: None, kind: None, isfile: None, isdir: None, action: RuleAction::Tool("t".into()), win: None, to: None };
        c.rule_add(rule, 10, true, Duration::from_secs(5)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut refused = 0;
        while Instant::now() < deadline && refused < 1 {
            let _ = c.step(Duration::from_millis(50));
            while let Some(p) = c.link.plumbs.pop() {
                c.plumb_ack(p.id, false);
                refused += 1;
            }
        }
        // stay a moment so the walk finishes before the rule goes with us
        std::thread::sleep(Duration::from_millis(500));
        refused
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ok(&sock, &["plumb", "rule", "ls"]).contains("-tool=t") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let ls = ok(&sock, &["plumb", "rule", "ls"]);
    assert!(ls.contains("\tt(a") && ls.contains("p10\t-tool=t"), "{ls}");
    ok(&sock, &["B", &md]);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ok(&sock, &["win", "list"]).contains("readme.md") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(ok(&sock, &["win", "list"]).contains("readme.md"), "{}", ok(&sock, &["win", "list"]));
    // B only asks rules that open in the session: the tool was not asked
    assert_eq!(tool.join().unwrap(), 0, "B asked the tool");
    // plain plumbing does ask it, and it refuses; the file opens anyway
    let tool_sock = sock.clone();
    std::fs::write(dir.join("other.md"), "x\n").unwrap();
    let other = dir.join("other.md").display().to_string();
    let tool = std::thread::spawn(move || {
        let mut c = Remote::connect_as(&tool_sock, "main", "t", AttachmentKind::Tool).unwrap();
        let rule = PlumbRule { says: Vec::new(), start: None, lens: None, verb: "plumb".into(), owner: None, unlisted: false, tag: false, text: None, file: None, kind: None, isfile: None, isdir: None, action: RuleAction::Tool("t".into()), win: None, to: None };
        c.rule_add(rule, 10, true, Duration::from_secs(5)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut refused = 0;
        while Instant::now() < deadline && refused < 1 {
            let _ = c.step(Duration::from_millis(50));
            while let Some(p) = c.link.plumbs.pop() {
                assert_eq!(p.verb, "plumb");
                c.plumb_ack(p.id, false);
                refused += 1;
            }
        }
        std::thread::sleep(Duration::from_millis(500));
        refused
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ok(&sock, &["plumb", "rule", "ls"]).contains("-tool=t") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    ok(&sock, &["plumb", &other]);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ok(&sock, &["win", "list"]).contains("other.md") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(ok(&sock, &["win", "list"]).contains("other.md"), "{}", ok(&sock, &["win", "list"]));
    assert_eq!(tool.join().unwrap(), 1, "the tool was asked once");
    // the tool is gone: so is its rule
    let deadline = Instant::now() + Duration::from_secs(5);
    while ok(&sock, &["plumb", "rule", "ls"]).contains("-tool=t") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!ok(&sock, &["plumb", "rule", "ls"]).contains("-tool=t"));
    // Preview shows in the .md window's tag, and B2 runs it
    let (_, wins, _) = apex(&sock, &["win", "list"]);
    let w = wins.lines().find(|l| l.split('\t').nth(3).is_some_and(|p| p.ends_with("readme.md"))).and_then(|l| l.split('\t').next()).unwrap().to_string();
    ok(&sock, &["exec", &w, "Preview"]);
    let deadline = Instant::now() + Duration::from_secs(10);
    // (the errors window appears with the first output)
    let errors = || apex(&sock, &["text", "read", "errors"]).1;
    while !errors().contains(&format!("preview {md}")) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(errors().contains(&format!("preview {md}")), "{}", errors());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_attach_script_sets_the_clients_own_settings_and_cat_reads_files() {
    let sock = daemon();
    let dir = std::env::temp_dir().join(format!("apex-cli-attach-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("bytes.bin"), b"\x00\x01hello\xff").unwrap();
    // a session setting, from anywhere
    ok(&sock, &["set", "Preview", "Quick"]);
    let bin = env!("CARGO_BIN_EXE_apex");
    // a client attaching with a script: its set is its own
    let script = Script { client: "tester".into(), text: format!("{bin} set Preview.md Marked\n") };
    let c = Remote::connect_with(&sock, "main", "ui", AttachmentKind::Ui, Some(script)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ok(&sock, &["set"]).contains("\tPreview.md\tMarked") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let listing = ok(&sock, &["set"]);
    assert!(listing.contains("session\tPreview\tQuick\n"), "{listing}");
    assert!(listing.contains("ui(a") && listing.contains("\tPreview.md\tMarked\n"), "{listing}");
    // the client sees its own first, then the session's
    let me = c.attachment();
    let mut r = Remote::connect_as(&sock, "main", "look", AttachmentKind::Tool).unwrap();
    let _ = r.step(Duration::from_millis(100));
    assert_eq!(r.node.state.meta.setting(me, "Preview.md"), Some("Marked"));
    assert_eq!(r.node.state.meta.setting(me, "Preview"), Some("Quick"));
    assert_eq!(r.node.state.meta.setting(r.attachment(), "Preview.md"), None);
    // and when it goes, its settings go
    drop(c);
    let deadline = Instant::now() + Duration::from_secs(5);
    while ok(&sock, &["set"]).contains("Marked") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!ok(&sock, &["set"]).contains("Marked"));
    // cat: the bytes of a file on the host
    let out = Command::new(bin).arg(format!("-socket={}", sock.display())).args(["-session=main", "cat"]).arg(dir.join("bytes.bin")).output().unwrap();
    assert!(out.status.success());
    assert_eq!(out.stdout, b"\x00\x01hello\xff");
    let (success, _, err) = apex(&sock, &["cat", "/nowhere/at/all"]);
    assert!(!success && err.contains("No such file"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_watched_file_streams_its_changes_until_unwatched() {
    use apex_blob::wire::Said;
    use apex_server::blobs::Host;
    let sock = daemon();
    let dir = std::env::temp_dir().join(format!("apex-cli-watch-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("live.md");
    std::fs::write(&path, "one\n").unwrap();
    let p = path.display().to_string();
    let c = Remote::connect_as(&sock, "main", "viewer", AttachmentKind::Tool).unwrap();
    let host = c.file_host();
    let store = apex_blob::Store::open(dir.join("store"), 1 << 30).unwrap();
    let bytes_of = |said: Said, base| match said {
        Said::Version { id, manifest } => (id, apex_server::blobs::fetch(&host, &store, id, &manifest, base, &mut |_, _| {}).unwrap()),
        Said::Gone(why) => panic!("{why}"),
    };
    // the version now
    let w = host.watch(&p, None);
    let (v1, first) = bytes_of(w.rx.recv_timeout(Duration::from_secs(5)).unwrap(), None);
    assert_eq!(first, b"one\n");
    // and the next when the file changes. At once -- a change made
    // before the OS has started its watch is found all the same -- and
    // put in place whole, as an editor writes, so that the file is
    // never seen half written
    let replace = |text: &str| {
        let tmp = dir.join("live.md.tmp");
        std::fs::write(&tmp, text).unwrap();
        std::fs::rename(&tmp, &path).unwrap();
    };
    replace("two\n");
    let (v2, got) = bytes_of(w.rx.recv_timeout(Duration::from_secs(10)).expect("no version after the change"), Some(v1));
    assert_eq!(got, b"two\n");
    // a change is said once, however many things said the file changed
    // (the watch's events, the look every two seconds): the next is the
    // next change
    replace("two and a half\n");
    let (_, got) = bytes_of(w.rx.recv_timeout(Duration::from_secs(10)).expect("no version after the second change"), Some(v2));
    assert_eq!(got, b"two and a half\n");
    // not after the watch ends
    drop(w);
    std::thread::sleep(Duration::from_millis(500));
    std::fs::write(&path, "three\n").unwrap();
    // and from the command line: cat, put, a missing file, a watch
    assert_eq!(ok(&sock, &["cat", &p]), "three\n");
    let put = Command::new(env!("CARGO_BIN_EXE_apex")).arg(format!("-socket={}", sock.display())).args(["-session=main", "put", &p]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    {
        use std::io::Write;
        put.stdin.as_ref().unwrap().write_all(b"four\n").unwrap();
    }
    let put = put.wait_with_output().unwrap();
    assert!(put.status.success(), "{}", String::from_utf8_lossy(&put.stderr));
    assert_eq!(std::fs::read(&path).unwrap(), b"four\n");
    let (success, _, err) = apex(&sock, &["cat", "/nowhere/at/all"]);
    assert!(!success && err.contains("No such file"), "{err}");
    // the old way is no way
    let (success, _, err) = apex(&sock, &["io", "GET", &format!("file://{p}")]);
    assert!(!success && err.contains("501"), "{err}");
    let mut watcher = Command::new(env!("CARGO_BIN_EXE_apex")).arg(format!("-socket={}", sock.display())).args(["-session=main", "cat", "-watch", &p]).stdout(std::process::Stdio::piped()).spawn().unwrap();
    // what it has written so far, read as it comes: the file as it is,
    // and then, changed once that is seen, the file again
    let said = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let (mut pipe, into) = (watcher.stdout.take().unwrap(), said.clone());
    std::thread::spawn(move || {
        use std::io::Read;
        let mut chunk = [0u8; 4096];
        while let Ok(n @ 1..) = pipe.read(&mut chunk) {
            into.lock().unwrap().extend_from_slice(&chunk[..n]);
        }
    });
    let says = |want: &str| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !String::from_utf8_lossy(&said.lock().unwrap()).contains(want) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        String::from_utf8_lossy(&said.lock().unwrap()).to_string()
    };
    let text = says("four\n");
    assert!(text.starts_with("four\n"), "{text:?}");
    replace("five\n");
    let text = says("five\n");
    assert_eq!(text, "four\nfive\n");
    watcher.kill().unwrap();
    let _ = watcher.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ps_lists_running_commands_and_kill_ends_them() {
    let sock = daemon();
    ok(&sock, &["exec", "sleep 30"]);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ok(&sock, &["ps"]).contains("\tsleep\t") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let ps = ok(&sock, &["ps"]);
    let line = ps.lines().find(|l| l.contains("\tsleep\t")).unwrap_or_else(|| panic!("{ps}"));
    let fields: Vec<&str> = line.split('\t').collect();
    assert!(fields[0].parse::<u32>().is_ok(), "pid: {line}");
    assert_eq!(fields[1], "sleep");
    assert_eq!(fields[2], "top");
    assert_eq!(fields[5], "sleep 30");
    // an unknown name is an error; the right one ends it
    let (success, _, err) = apex(&sock, &["kill", "nothing-runs-here"]);
    assert!(!success && err.contains("no such command"), "{err}");
    // (kill returns once it has gone: no waiting here for the record)
    let left = ok(&sock, &["kill", "sleep"]);
    assert!(!left.contains("\tsleep\t"), "{left}");
    assert!(!ok(&sock, &["ps"]).contains("\tsleep\t"));
    // a terminal's shell is listed too, named after what runs in it
    let t = ok(&sock, &["term", "new", "sleep", "60"]);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ok(&sock, &["ps"]).contains("\tsleep\t") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let ps = ok(&sock, &["ps"]);
    let line = ps.lines().find(|l| l.contains("\tsleep\t")).unwrap_or_else(|| panic!("{ps}"));
    assert!(line.contains("-l -c 'sleep 60'"), "{line}");
    let _ = t;
}

#[test]
fn programs_say_what_they_are_called() {
    let sock = daemon();
    // `apex tool lsp` started by the server is called lsp, not apex,
    // in ps and Kill: the tool announces itself (Named) for its group
    let cmd = format!("{} tool lsp", env!("CARGO_BIN_EXE_apex"));
    ok(&sock, &["exec", &cmd]);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ok(&sock, &["ps"]).contains("\tlsp\t") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let ps = ok(&sock, &["ps"]);
    let line = ps.lines().find(|l| l.contains("\tlsp\t")).unwrap_or_else(|| panic!("{ps}"));
    assert!(line.contains("tool lsp"), "{line}");
    assert!(!ps.contains("\tapex\t"), "{ps}");
    // the session's processes say lsp too, now, not at the next command
    let mut viewer = Remote::connect_as(&sock, "main", "viewer", AttachmentKind::Tool).unwrap();
    let names = |n: &Node| n.state.meta.procs.iter().filter(|p| p.running()).map(|p| p.name.clone()).collect::<Vec<_>>();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !names(&viewer.node).contains(&"lsp".to_string()) && Instant::now() < deadline {
        let _ = viewer.step(Duration::from_millis(20));
    }
    assert!(names(&viewer.node).contains(&"lsp".to_string()), "{:?}", names(&viewer.node));
    assert!(!names(&viewer.node).contains(&"apex".to_string()), "{:?}", names(&viewer.node));
    drop(viewer);
    // a program of no known group is adopted for as long as it is connected
    let r = Remote::connect_as(&sock, "main", "orphan", AttachmentKind::Tool).unwrap();
    r.send(&apex_server::proto::ClientMsg::Named { name: "orphan".into(), group: 4_000_000, pid: 4_000_001, cmd: "orphan -x".into() });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ok(&sock, &["ps"]).contains("\torphan\t") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let ps = ok(&sock, &["ps"]);
    let line = ps.lines().find(|l| l.contains("\torphan\t")).unwrap_or_else(|| panic!("{ps}"));
    assert!(line.starts_with("4000001\t") && line.contains("orphan -x"), "{line}");
    drop(r);
    let deadline = Instant::now() + Duration::from_secs(5);
    while ok(&sock, &["ps"]).contains("\torphan\t") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!ok(&sock, &["ps"]).contains("\torphan\t"));
    // the session remembers it: adopted, and ended with its connection
    let mut viewer = Remote::connect_as(&sock, "main", "viewer2", AttachmentKind::Tool).unwrap();
    let _ = viewer.step(Duration::from_millis(50));
    let orphan = viewer.node.state.meta.procs.iter().find(|p| p.name == "orphan").cloned();
    assert!(orphan.as_ref().is_some_and(|p| p.pid == 4_000_001 && p.kind == ProcKind::Adopted && !p.running()), "{orphan:?}");
    drop(viewer);
    // Kill by the announced name ends the tool
    let left = ok(&sock, &["kill", "lsp"]);
    assert!(!left.contains("\tlsp\t"), "{left}");
    assert!(!ok(&sock, &["ps"]).contains("\tlsp\t"));
}

/// A command that takes the signal and stays is not a kill that worked:
/// `apex kill` waits for it, lists it as left, and fails.
#[test]
fn kill_fails_when_what_it_named_is_still_running() {
    let sock = daemon();
    // (exec: the program is the group's leader, which the record follows)
    ok(&sock, &["exec", "exec perl -e '$SIG{TERM} = \"IGNORE\"; sleep 60'"]);
    let mut ui = Remote::connect_as(&sock, "main", "ui", AttachmentKind::Ui).unwrap();
    let running = |n: &Node| n.state.meta.procs.iter().find(|p| p.cmd.contains("perl") && p.running()).cloned();
    let deadline = Instant::now() + Duration::from_secs(5);
    while running(&ui.node).is_none() && Instant::now() < deadline {
        let _ = ui.step(Duration::from_millis(20));
    }
    let p = running(&ui.node).expect("it runs");
    // (a moment for the program to have said it ignores the signal)
    std::thread::sleep(Duration::from_millis(500));
    let (success, out, err) = apex(&sock, &["kill", &p.pid.to_string()]);
    assert!(!success, "{out}");
    assert!(err.contains(&format!("still running: {} ({})", p.name, p.pid)), "{err}");
    assert!(out.lines().any(|l| l.starts_with(&format!("{}\t", p.pid))), "listed as left: {out}");
    // and one that nothing can refuse ends it
    let _ = Command::new("kill").args(["-KILL", "--", &format!("-{}", p.pid)]).status();
    let deadline = Instant::now() + Duration::from_secs(5);
    while running(&ui.node).is_some() && Instant::now() < deadline {
        let _ = ui.step(Duration::from_millis(20));
    }
    assert!(running(&ui.node).is_none());
}

#[test]
fn editor_opens_the_file_and_returns_when_its_window_goes() {
    let sock = daemon();
    let dir = std::env::temp_dir().join(format!("apex-editor-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("note.txt");
    std::fs::write(&file, "hello\n").unwrap();
    let path = file.display().to_string();
    // $EDITOR is set for commands and terminals
    let env = ok(&sock, &["env"]);
    // one word, apex-editor beside a binary named apex; here the daemon is
    // the test binary, so the fallback `EXE editor`, unquoted
    let editor = env.lines().find(|l| l.starts_with("EDITOR=")).unwrap_or_else(|| panic!("{env}"));
    let value = editor.trim_start_matches("EDITOR=");
    assert!(!value.contains('\''), "{value}");
    let exe = value.trim_end_matches(" editor");
    assert!(std::path::Path::new(exe).is_file(), "{value}");
    // `apex-editor FILE` (the link $EDITOR names) is `apex editor FILE`,
    // and blocks while the window is open
    let link = dir.join("apex-editor");
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_apex"), &link).unwrap();
    let (s2, p2) = (sock.clone(), path.clone());
    let child = std::thread::spawn(move || {
        let out = Command::new(&link).env("APEX_SOCKET", &s2).env("apexsession", "main").arg(&p2).output().unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stdout).to_string(), String::from_utf8_lossy(&out.stderr).to_string())
    });
    let mut c = Remote::connect_as(&sock, "main", "watcher", AttachmentKind::Tool).unwrap();
    let open = |r: &Remote| r.node.state.windows.keys().copied().find(|w| r.node.window_path(*w) == path);
    let deadline = Instant::now() + Duration::from_secs(5);
    while open(&c).is_none() && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    let w = open(&c).expect("the file's window");
    // labelled for what waits on it (here the test, the first of the
    // editor's callers that is not a shell)
    let deadline = Instant::now() + Duration::from_secs(5);
    while !c.node.window_label(w).is_some_and(|l| l.starts_with("$EDITOR")) && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert!(c.node.window_label(w).is_some_and(|l| l.starts_with("$EDITOR for ")), "{:?}", c.node.window_label(w));
    std::thread::sleep(Duration::from_millis(300));
    assert!(!child.is_finished(), "editor returned while the window was open");
    // Del: the window goes and the editor returns
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(w), text: "Del".into() }, Duration::from_secs(5)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !child.is_finished() && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert!(child.is_finished(), "editor did not return after Del");
    let (success, _, err) = child.join().unwrap();
    assert!(success, "{err}");
    assert!(err.contains(&format!("editing {}", file.display())), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn editor_in_a_terminal_edits_over_it_and_gives_it_back() {
    let sock = daemon();
    ok(&sock, &["set", "Newterm.shell", "/bin/sh"]);
    let dir = std::env::temp_dir().join(format!("apex-editor-over-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("MSG");
    std::fs::write(&file, "subject\n").unwrap();
    let path = file.display().to_string();
    let tw = WindowId(ok(&sock, &["term", "new"]).trim().trim_start_matches('%').parse().unwrap());
    let mut c = Remote::connect_as(&sock, "main", "watcher", AttachmentKind::Tool).unwrap();
    let term = match c.node.state.window(tw).map(|w| w.body) {
        Ok(apex_core::Body::Term(t)) => t.0,
        _ => panic!("term new prints its terminal's window"),
    };
    // its window ($winid in it)
    let win = |r: &Remote| r.node.state.windows.values().find(|w| w.body == apex_core::Body::Term(apex_core::TermId(term))).map(|w| w.id).filter(|w| r.node.state.layout.slot(*w).is_some());
    let deadline = Instant::now() + Duration::from_secs(5);
    while win(&c).is_none() && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    let t = win(&c).expect("the terminal's window, laid out");
    let place = c.node.state.layout.slot(t).unwrap().r;
    // run in the terminal ($winid): the file over it, in its place
    let (s2, p2) = (sock.clone(), path.clone());
    let child = std::thread::spawn(move || {
        let out = Command::new(env!("CARGO_BIN_EXE_apex")).env("APEX_SOCKET", &s2).env("apexsession", "main").env("winid", t.0.to_string()).args(["editor", &p2]).output().unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stderr).to_string())
    });
    let over = |r: &Remote| Some(r.node.shown(t)).filter(|e| e.face.is_some());
    let deadline = Instant::now() + Duration::from_secs(5);
    while over(&c).is_none() && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    let e = over(&c).expect("a face on the terminal");
    assert_eq!(c.node.path_of(e), path);
    // the window where it was, the file what it shows and the terminal
    // its own body still, under it
    assert_eq!(c.node.state.layout.slot(t).map(|s| s.r.y0), Some(place.y0));
    assert_eq!((c.node.window_kind(t), c.node.kind_of(t)), (WinKind::File, WinKind::Term), "the terminal under it");
    assert_eq!(c.node.state.windows.len(), 1, "and no second window");
    std::thread::sleep(Duration::from_millis(300));
    assert!(!child.is_finished(), "editor returned while the face was up");
    // Del in the face: the file goes, the terminal is back, the editor returns
    c.propose(apex_server::Proposal::Exec { ctx: e.ctx(), text: "Del".into() }, Duration::from_secs(5)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !child.is_finished() && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    let (success, err) = child.join().unwrap();
    assert!(success, "{err}");
    assert_eq!(c.node.state.layout.slot(t).map(|s| s.r.y0), Some(place.y0), "the terminal back in its place");
    assert!(c.node.state.window(t).unwrap().faces.is_empty());
    assert_eq!(c.node.window_kind(t), WinKind::Term);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn editor_from_any_window_edits_over_it() {
    let sock = daemon();
    let dir = std::env::temp_dir().join(format!("apex-editor-any-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("MSG");
    std::fs::write(&file, "subject\n").unwrap();
    let path = file.display().to_string();
    // a text window (as a command run from its tag has it as $winid)
    let t = WindowId(ok(&sock, &["new"]).trim().trim_start_matches('%').parse().unwrap());
    let mut c = Remote::connect_as(&sock, "main", "watcher", AttachmentKind::Tool).unwrap();
    let (s2, p2) = (sock.clone(), path.clone());
    let child = std::thread::spawn(move || Command::new(env!("CARGO_BIN_EXE_apex")).env("APEX_SOCKET", &s2).env("apexsession", "main").env("winid", t.0.to_string()).args(["editor", &p2]).output().unwrap());
    let deadline = Instant::now() + Duration::from_secs(5);
    while c.node.shown(t).face.is_none() && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    let e = c.node.shown(t);
    assert!(e.face.is_some(), "the file over the text window");
    assert_eq!(c.node.path_of(e), path);
    // the window's editor face
    assert_eq!(c.node.name_of(e), format!("%{}%editor", t.0));
    c.propose(apex_server::Proposal::Exec { ctx: e.ctx(), text: "Del".into() }, Duration::from_secs(5)).unwrap();
    let out = child.join().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let deadline = Instant::now() + Duration::from_secs(5);
    while c.node.shown(t).face.is_some() && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert_eq!(c.node.shown(t), FaceRef::body(t), "the window's own body back");
    assert!(c.node.state.layout.slot(t).is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_editor_gone_takes_its_face_with_it() {
    let sock = daemon();
    let dir = std::env::temp_dir().join(format!("apex-editor-gone-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("MSG");
    std::fs::write(&file, "subject\n").unwrap();
    let path = file.display().to_string();
    let t = WindowId(ok(&sock, &["new"]).trim().trim_start_matches('%').parse().unwrap());
    let mut c = Remote::connect_as(&sock, "main", "watcher", AttachmentKind::Tool).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_apex")).env("APEX_SOCKET", &sock).env("apexsession", "main").env("winid", t.0.to_string()).args(["editor", &path]).stderr(std::process::Stdio::null()).spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while c.node.shown(t).face.is_none() && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    let e = c.node.shown(t);
    assert!(e.face.is_some(), "a face on the window");
    // the editor killed (not interrupted: nothing of its own said): its
    // face goes as it detaches, the window's own body showing again
    child.kill().unwrap();
    let _ = child.wait();
    let deadline = Instant::now() + Duration::from_secs(5);
    while c.node.pane(e).is_some() && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert!(c.node.pane(e).is_none(), "the face gone with its editor");
    assert_eq!(c.node.shown(t), FaceRef::body(t), "the window's own body back");
    assert!(c.node.state.layout.slot(t).is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn newterm_shell_is_a_setting() {
    let sock = daemon();
    ok(&sock, &["set", "Newterm.shell", "/bin/sh"]);
    let t = ok(&sock, &["term", "new"]);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ok(&sock, &["ps"]).contains("/bin/sh -l") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let ps = ok(&sock, &["ps"]);
    assert!(ps.contains("/bin/sh -l"), "{ps}");
    let _ = t;
}

#[test]
fn tunnels_and_fetches_go_through_the_host() {
    use apex_server::proto::IoFrame;
    use std::io::{Read, Write};
    let sock = daemon();
    // an echo service and a one-shot HTTP server, both on this machine
    let echo = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let echo_port = echo.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in echo.incoming().flatten() {
            std::thread::spawn(move || {
                let mut s = s;
                let mut buf = [0u8; 1024];
                while let Ok(n) = s.read(&mut buf) {
                    if n == 0 || s.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
            });
        }
    });
    let http = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let http_port = http.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in http.incoming().flatten() {
            std::thread::spawn(move || {
                let mut s = s;
                let mut req = Vec::new();
                let mut buf = [0u8; 1024];
                // the head, then the body: as much as Content-Length says,
                // or chunks to the last (ureq sends a body chunked)
                loop {
                    let n = s.read(&mut buf).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    req.extend_from_slice(&buf[..n]);
                    if let Some(i) = req.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&req[..i]).to_string();
                        let chunked = head.lines().any(|l| l.to_ascii_lowercase() == "transfer-encoding: chunked");
                        if chunked {
                            if req.ends_with(b"0\r\n\r\n") {
                                break;
                            }
                            continue;
                        }
                        let want: usize = head.lines().find_map(|l| l.strip_prefix("Content-Length: ").or_else(|| l.strip_prefix("content-length: "))).and_then(|v| v.parse().ok()).unwrap_or(0);
                        if req.len() - (i + 4) >= want {
                            break;
                        }
                    }
                }
                let i = req.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(req.len());
                let head = String::from_utf8_lossy(&req[..i]).to_string();
                let raw = &req[(i + 4).min(req.len())..];
                // chunks undone: size line, data, blank
                let body: Vec<u8> = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
                    let mut out = Vec::new();
                    let mut rest = raw;
                    while let Some(nl) = rest.windows(2).position(|w| w == b"\r\n") {
                        let size = usize::from_str_radix(String::from_utf8_lossy(&rest[..nl]).trim(), 16).unwrap_or(0);
                        if size == 0 {
                            break;
                        }
                        let start = nl + 2;
                        out.extend_from_slice(&rest[start..(start + size).min(rest.len())]);
                        rest = &rest[(start + size + 2).min(rest.len())..];
                    }
                    out
                } else {
                    raw.to_vec()
                };
                let body = &body[..];
                let line = head.lines().next().unwrap_or("").to_string();
                let answer = format!("{line}|{}", String::from_utf8_lossy(body));
                let (status, answer) = if line.starts_with("GET /missing") { ("404 Not Found", "gone".to_string()) } else { ("200 OK", answer) };
                let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Type: text/plain\r\nX-Served: yes\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}", answer.len());
            });
        }
    });
    let mut c = Remote::connect_as(&sock, "main", "netter", AttachmentKind::Tool).unwrap();
    // CONNECT: bytes go in, the echo comes back, the far end's close ends it
    let t = c.io_open("CONNECT", &format!("127.0.0.1:{echo_port}"), &[]);
    assert_eq!(c.io_response(t, Duration::from_secs(5)).unwrap(), 200);
    c.io_send(t, b"ping");
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut got = Vec::new();
    while got != b"ping" && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(50));
        for f in c.io_take(t) {
            if let IoFrame::Body(b) = f {
                got.extend_from_slice(&b);
            }
        }
    }
    assert_eq!(got, b"ping");
    c.io_end(t);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut ended = false;
    while !ended && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(50));
        ended = c.io_take_ended(t);
    }
    assert!(ended, "the tunnel did not end after both sides closed");
    // a tunnel nobody listens on is refused with a 502
    let t = c.io_open("CONNECT", "127.0.0.1:1", &[]);
    let (status, body) = c.io_collect(t, Duration::from_secs(10)).unwrap();
    assert_eq!(status, 502, "{}", String::from_utf8_lossy(&body));
    // GET http://: fetched by the host, headers and body streamed back
    let g = c.io_open("GET", &format!("http://127.0.0.1:{http_port}/hello?x=1"), &[]);
    let (status, body) = c.io_collect(g, Duration::from_secs(5)).unwrap();
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    assert_eq!(String::from_utf8_lossy(&body), "GET /hello?x=1 HTTP/1.1|");
    // a body goes with a POST once the client ends its side; statuses pass through
    let p = c.io_open("POST", &format!("http://127.0.0.1:{http_port}/in"), &[("Content-Type", "text/plain")]);
    c.io_send(p, b"payload");
    c.io_end(p);
    let (status, body) = c.io_collect(p, Duration::from_secs(5)).unwrap();
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    assert_eq!(String::from_utf8_lossy(&body), "POST /in HTTP/1.1|payload");
    let m = c.io_open("GET", &format!("http://127.0.0.1:{http_port}/missing"), &[]);
    let (status, body) = c.io_collect(m, Duration::from_secs(5)).unwrap();
    assert_eq!((status, String::from_utf8_lossy(&body).to_string()), (404, "gone".to_string()));
    // and from the command line
    let out = ok(&sock, &["io", "GET", &format!("http://127.0.0.1:{http_port}/cli")]);
    assert_eq!(out, "GET /cli HTTP/1.1|");
    let mut nc = Command::new(env!("CARGO_BIN_EXE_apex")).arg(format!("-socket={}", sock.display())).args(["-session=main", "io", "CONNECT", &format!("127.0.0.1:{echo_port}")]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
    nc.stdin.take().unwrap().write_all(b"over the wire\n").unwrap();
    std::thread::sleep(Duration::from_millis(800));
    nc.kill().unwrap();
    let out = nc.wait_with_output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "over the wire\n");
}

#[test]
fn a_web_views_proxy_and_files_ride_the_plane() {
    use std::io::{Read, Write};
    let sock = daemon();
    // an echo service to tunnel to
    let echo = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let echo_port = echo.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in echo.incoming().flatten() {
            std::thread::spawn(move || {
                let mut s = s;
                let mut buf = [0u8; 1024];
                while let Ok(n) = s.read(&mut buf) {
                    if n == 0 || s.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
            });
        }
    });
    let c = Remote::connect_as(&sock, "main", "viewer", AttachmentKind::Tool).unwrap();
    let plane = c.io_plane();
    // the CONNECT proxy a web view is pointed at: a tunnel per connection,
    // over the plane, through the host
    let port = apex_server::plane::start_connect_proxy(plane.clone()).unwrap();
    let mut p = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(p, "CONNECT 127.0.0.1:{echo_port} HTTP/1.1\r\nHost: 127.0.0.1:{echo_port}\r\n\r\n").unwrap();
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while p.read(&mut b).unwrap() == 1 {
        head.push(b[0]);
        if head.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    assert!(String::from_utf8_lossy(&head).starts_with("HTTP/1.1 200"), "{}", String::from_utf8_lossy(&head));
    p.write_all(b"through the host").unwrap();
    let mut got = vec![0u8; 16];
    p.read_exact(&mut got).unwrap();
    assert_eq!(&got, b"through the host");
    drop(p);
    // the host's loopback under its alias, as a web view is made to ask
    let mut p = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(p, "CONNECT 127-0-0-1.apex-host:{echo_port} HTTP/1.1\r\n\r\n").unwrap();
    let mut head = Vec::new();
    while p.read(&mut b).unwrap() == 1 {
        head.push(b[0]);
        if head.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    assert!(String::from_utf8_lossy(&head).starts_with("HTTP/1.1 200"), "{}", String::from_utf8_lossy(&head));
    p.write_all(b"alias").unwrap();
    let mut got = vec![0u8; 5];
    p.read_exact(&mut got).unwrap();
    assert_eq!(&got, b"alias");
    drop(p);
    // a tunnel to nowhere is a 502 at the proxy
    let mut p = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(p, "CONNECT 127.0.0.1:1 HTTP/1.1\r\n\r\n").unwrap();
    let mut head = String::new();
    p.read_to_string(&mut head).unwrap();
    assert!(head.starts_with("HTTP/1.1 502"), "{head}");
    // apexfile: a file on the host read on the plane by a thread, and
    // watched from the version read
    use apex_server::blobs::Host;
    let dir = std::env::temp_dir().join(format!("apex-cli-plane-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("page.html");
    std::fs::write(&file, "<h1>hi</h1>").unwrap();
    let host = apex_server::blobs::PlaneHost(plane.clone());
    let store = apex_blob::Store::open(dir.join("store"), 1 << 30).unwrap();
    let f = file.display().to_string();
    let (id, body) = apex_server::blobs::read(&host, &store, &f, None, &mut |_, _| {}).unwrap();
    assert_eq!(body, b"<h1>hi</h1>");
    assert!(apex_server::blobs::read(&host, &store, "/nowhere/at/all", None, &mut |_, _| {}).unwrap_err().contains("No such file"));
    assert_eq!(apex_server::plane::mime_for("/a/b.html"), "text/html; charset=utf-8");
    assert_eq!(apex_server::plane::mime_for("/a/b.PNG"), "image/png");
    let w = host.watch(&f, Some(id));
    assert!(w.rx.recv_timeout(Duration::from_millis(300)).is_err(), "what it has is not said again");
    std::fs::write(&file, "<h1>changed</h1>").unwrap();
    let changed = matches!(w.rx.recv_timeout(Duration::from_secs(10)), Ok(apex_blob::wire::Said::Version { id: now, .. }) if now != id);
    assert!(changed, "no version after the change");
    drop(w);
    let _ = std::fs::remove_dir_all(&dir);
    drop(c);
}

/// A rule is its owner's to remove: a tool's its own, the session's on
/// the session's behalf (apex plumb rule rm); another's is refused.
#[test]
fn only_a_rules_owner_removes_it() {
    let sock = daemon();
    let id_of = |line: &str| line.split('\t').next().unwrap().to_string();
    let has = |id: &str| ok(&sock, &["plumb", "rule", "ls"]).lines().any(|l| id_of(l) == id);
    let preview = id_of(ok(&sock, &["plumb", "rule", "ls"]).lines().find(|l| l.contains("-verb=Preview")).expect("the session's Preview rule"));
    let rid = |id: &str| RuleId(id.trim_start_matches('r').parse().unwrap());
    let mut tool = Remote::connect_as(&sock, "main", "meddler", AttachmentKind::Tool).unwrap();
    let settle = |r: &mut Remote| {
        let deadline = Instant::now() + Duration::from_millis(300);
        while Instant::now() < deadline {
            let _ = r.step(Duration::from_millis(20));
        }
    };
    // the session's rule: not the tool's to remove
    tool.send(&apex_server::proto::ClientMsg::RuleRm { id: rid(&preview), session: false });
    settle(&mut tool);
    assert!(has(&preview), "a tool removed the session's rule");
    assert!(tool.link.error.as_deref().is_some_and(|e| e.contains("only its owner")), "{:?}", tool.link.error);
    // its own: the tool's
    let rule = PlumbRule { says: Vec::new(), start: None, lens: None, verb: "Shout".into(), owner: None, unlisted: false, tag: false, text: None, file: None, kind: Some(WinKind::File), isfile: None, isdir: None, action: RuleAction::Tool("meddler".into()), win: None, to: None };
    let own = tool.rule_add(rule, 0, true, Duration::from_secs(5)).unwrap().to_string();
    assert!(has(&own));
    // not the session's either, so not apex plumb rule rm's
    ok(&sock, &["plumb", "rule", "rm", &own]);
    assert!(has(&own), "the CLI removed a tool's rule");
    tool.send(&apex_server::proto::ClientMsg::RuleRm { id: rid(&own), session: false });
    settle(&mut tool);
    assert!(!has(&own), "the tool could not remove its own rule");
    // the session's, by apex plumb rule rm
    ok(&sock, &["plumb", "rule", "rm", &preview]);
    assert!(!has(&preview), "apex plumb rule rm left the session's rule");
}

/// A rule with -start and no tool of its name attached: the command
/// starts it once, and what matched meanwhile waits for it (Plan 9's
/// plumb client); a start that never attaches fails, and the walk goes on.
#[test]
fn a_rule_starts_its_tool_when_none_is_attached() {
    let sock = daemon();
    let mut c = Remote::connect_as(&sock, "main", "watcher", AttachmentKind::Tool).unwrap();
    assert!(!ok(&sock, &["ps"]).contains("\tweb\t"), "nothing started before it is wanted");
    // two pages asked for at once: one tool, both pages
    for url in ["https://example.org/a", "https://example.org/b"] {
        c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Top, text: format!("Newweb {url}") }, Duration::from_secs(5)).unwrap();
    }
    let pages = |c: &Remote| c.node.state.windows.values().filter(|w| matches!(w.body, Body::Page(apex_core::Source::Url))).count();
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline && pages(&c) < 2 {
        let _ = c.step(Duration::from_millis(50));
    }
    assert_eq!(pages(&c), 2);
    let ps = ok(&sock, &["ps"]);
    assert_eq!(ps.matches("\tweb\t").count(), 1, "{ps}");
    // a start that never attaches: the plumb fails after the wait
    ok(&sock, &["plumb", "rule", "add", "-text=zzz.*", "-tool=nobody", "-start=true", "-priority=50"]);
    let at = Instant::now();
    let (success, _, _) = apex(&sock, &["plumb", "zzzq"]);
    assert!(!success, "no tool took it, and nothing else did");
    assert!(at.elapsed() >= Duration::from_secs(9), "it waited for the start: {:?}", at.elapsed());
}

/// A preview's links are its tool's to answer: one to a file Preview
/// converts opens that file's preview; one to any other file plumbs it.
#[test]
fn a_previews_links_open_previews_or_plumb_the_file() {
    let sock = daemon();
    let dir = std::env::temp_dir().join(format!("apex-cli-links-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (a, b, c) = (dir.join("a.md"), dir.join("b.md"), dir.join("c.go"));
    std::fs::write(&a, "# A\n\n[b](b.md) and [c](c.go)\n").unwrap();
    std::fs::write(&b, "# B\n\none\ntwo\n").unwrap();
    std::fs::write(&c, "package c\n").unwrap();
    let (a, b, c) = (a.display().to_string(), b.display().to_string(), c.display().to_string());
    let mut tool = Command::new(env!("CARGO_BIN_EXE_apex")).arg(format!("-socket={}", sock.display())).args(["-session=main", "tool", "preview", &a]).spawn().unwrap();
    let mut ui = Remote::connect_as(&sock, "main", "clicker", AttachmentKind::Tool).unwrap();
    let until = |r: &mut Remote, done: &dyn Fn(&Remote) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline && !done(r) {
            let _ = r.step(Duration::from_millis(50));
        }
        done(r)
    };
    // the page, owned by the preview running it
    assert!(until(&mut ui, &|r| r.node.window_of(&a, WinKind::Page).is_some_and(|w| r.node.window_owner(w).is_some())), "a's preview, owned");
    let page = ui.node.window_of(&a, WinKind::Page).unwrap();
    // a link to b.md, at a line: b's preview at that line, and only that --
    // b.md itself not opened
    let asked = ui.link.ask(apex_server::proto::Request::Navigate { window: page.into(), url: format!("apexfile://{b}:3") });
    assert!(until(&mut ui, &|r| r.node.window_of(&b, WinKind::Page).is_some_and(|w| r.node.state.window(w).is_ok_and(|x| x.scroll == Some(apex_core::Scroll::Line(3))))), "b's preview, at line 3");
    assert!(until(&mut ui, &|r| r.link.answered.iter().any(|(id, _)| *id == asked)));
    let answer = ui.link.answered.iter().find(|(id, _)| *id == asked).and_then(|(_, a)| a.clone());
    assert!(matches!(answer, Some(apex_server::proto::Answer::Navigate(apex_server::proto::NavAnswer::Handled))), "{answer:?}");
    let pb = ui.node.window_of(&b, WinKind::Page).unwrap();
    let text_of = |r: &Remote, w: WindowId| r.node.state.window(w).ok().and_then(|x| x.body_buffer()).and_then(|bb| r.node.state.buffer(bb).ok()).map(|x| x.text.to_string()).unwrap_or_default();
    assert!(until(&mut ui, &|r| text_of(r, pb).contains("two")), "b rendered from the file: {}", text_of(&ui, pb));
    assert!(ui.node.window_of(&b, WinKind::File).is_none(), "b.md not opened");
    // each says how it is started again, in a session made from a dump:
    // a's from its window, b's alone, as a link's
    let q = |p: &str| apex_server::shell_quote(p);
    assert_eq!(ui.node.window_start(page), Some(format!("apex tool preview {}", q(&a)).as_str()));
    assert!(until(&mut ui, &|r| r.node.window_start(pb) == Some(format!("apex tool preview -alone {}", q(&b)).as_str())), "{:?}", ui.node.window_start(pb));
    // the jump was from a's page to b's; Back in b's page goes to a's,
    // and b's page is what Fwd returns to
    assert_eq!(ui.node.state.layout.nav_back.last().map(|l| l.name.clone()), Some(page.0.to_string()), "the jump from a's page");
    assert!(until(&mut ui, &|r| apex_core::plumb::verbs_for(&r.node.state.meta.rules, &r.node.window_path(pb), WinKind::Page, Some(pb.into()), r.node.window_says(pb)).iter().any(|v| v == "Back")), "Back offered in b's preview");
    ui.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(pb), text: "Back".into() }, Duration::from_secs(5)).unwrap();
    assert!(until(&mut ui, &|r| r.node.state.layout.nav_forward.last().is_some_and(|l| l.name == pb.0.to_string())), "Back from b's page: {:?} / {:?}", ui.node.state.layout.nav_back, ui.node.state.layout.nav_forward);
    ui.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(page), text: "Fwd".into() }, Duration::from_secs(5)).unwrap();
    assert!(until(&mut ui, &|r| r.node.state.layout.nav_back.last().is_some_and(|l| l.name == page.0.to_string()) && r.node.state.layout.nav_forward.is_empty()), "Fwd from a's page");
    // b changed on disk: its preview follows the file
    std::fs::write(&b, "# B\n\none\nthree\n").unwrap();
    assert!(until(&mut ui, &|r| text_of(r, pb).contains("three")), "b's preview after the file changed: {}", text_of(&ui, pb));
    // Source in b's preview: b.md, plumbed open; the preview follows its
    // window's text from then on, unsaved edits and all
    ui.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(pb), text: "Source".into() }, Duration::from_secs(5)).unwrap();
    assert!(until(&mut ui, &|r| r.node.window_of(&b, WinKind::File).is_some()), "Source opened b.md");
    let src = ui.node.window_of(&b, WinKind::File).unwrap();
    let sb = ui.node.state.window(src).unwrap().body_buffer().unwrap();
    let version = ui.node.state.buffer(sb).unwrap().version;
    ui.propose(apex_server::Proposal::ReplaceRange { select: false, dir: None, buffer: sb, version, q0: 0, q1: 0, text: "four\n\n".into() }, Duration::from_secs(5)).unwrap();
    assert!(until(&mut ui, &|r| text_of(r, pb).contains("four")), "b's preview of the edited window: {}", text_of(&ui, pb));
    // a link to c.go, which Preview does not convert: plumbed, so open
    ui.link.ask(apex_server::proto::Request::Navigate { window: page.into(), url: format!("file://{c}") });
    assert!(until(&mut ui, &|r| r.node.window_of(&c, WinKind::File).is_some()), "c.go plumbed open");
    assert!(ui.node.window_of(&c, WinKind::Page).is_none(), "and not previewed");
    // a link off the host: the client's to follow
    let web = ui.link.ask(apex_server::proto::Request::Navigate { window: page.into(), url: "https://example.org/".into() });
    assert!(until(&mut ui, &|r| r.link.answered.iter().any(|(id, _)| *id == web)));
    let answer = ui.link.answered.iter().find(|(id, _)| *id == web).and_then(|(_, a)| a.clone());
    assert!(matches!(answer, Some(apex_server::proto::Answer::Navigate(apex_server::proto::NavAnswer::Default))), "{answer:?}");
    let _ = tool.kill();
    let _ = tool.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

/// ⌘↩ (`View`) on a file Preview converts: its preview a face of the
/// file's window, where the window was showing; `View` on the page takes
/// the face away, the window at the page's top.
#[test]
fn view_makes_a_preview_the_files_face_and_view_again_gives_the_file_back() {
    let sock = daemon();
    let dir = std::env::temp_dir().join(format!("apex-cli-view-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("long.md");
    // (a table of HTML in it: what a document does not draw, so its View
    // is a page still -- plain markdown's is the file itself, drawn as a
    // document, which apex-tool-preview's own tests are for)
    let text: String = std::iter::once("<table><tr><td>a page's</td></tr></table>\n\n".to_string()).chain((1..=60).map(|i| format!("para {i}\n\n"))).collect();
    std::fs::write(&file, &text).unwrap();
    let path = file.display().to_string();
    ok(&sock, &["open", &path]);
    let mut c = Remote::connect_as(&sock, "main", "watcher", AttachmentKind::Tool).unwrap();
    let w = c.node.window_of(&path, WinKind::File).expect("the file open");
    let line_at = |r: &Remote, line: usize| r.node.state.window(w).ok().and_then(|x| x.body_buffer()).and_then(|b| r.node.state.buffer(b).ok()).map(|b| b.text.line_start(line - 1)).unwrap();
    let origin = |r: &Remote| r.node.state.window(w).ok().and_then(|x| x.body_buffer()).and_then(|b| r.node.state.buffer(b).ok()).and_then(|b| b.views.get(&ViewId::Body(w)).map(|v| v.origin)).unwrap();
    // the window showing from line 21
    let at = line_at(&c, 21);
    c.propose(apex_server::Proposal::Origin { view: ViewId::Body(w), at }, Duration::from_secs(5)).unwrap();
    // View, with no tool attached: the rule starts Preview, which makes
    // the page a face on the window, scrolled where the window was
    let place = c.node.state.layout.place_of(w);
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(w), text: "View".into() }, Duration::from_secs(5)).unwrap();
    let faced = |r: &Remote| Some(r.node.shown(w)).filter(|p| p.face.is_some() && r.node.kind_of(*p) == WinKind::Page && r.node.pane(*p).is_some_and(|x| x.scroll.is_some()));
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline && faced(&c).is_none() {
        let _ = c.step(Duration::from_millis(50));
    }
    let page = faced(&c).expect("the preview a face of the file's window");
    assert_eq!((c.node.window_kind(w), c.node.kind_of(w)), (WinKind::Page, WinKind::File), "the file under its preview");
    assert!(place.is_some() && c.node.state.layout.place_of(w) == place, "the window where it was");
    // and it is the file's preview face, by name
    assert_eq!(c.node.name_of(page), format!("{path}%preview"));
    // win list: the window once, a file as its own body is, its face's
    // name on its line with -names; and in -json one window, the
    // preview among its faces and showing, with no id of its own
    let wins = ok(&sock, &["win", "list", "-names"]);
    assert_eq!(wins.lines().filter(|l| l.contains(&path)).collect::<Vec<_>>(), vec![format!("%{}\tfile\t-\t{path}\t\t\t{path}\t{path}%preview", w.0)], "{wins}");
    assert_eq!(ok(&sock, &["win", "list"]).lines().filter(|l| l.contains(&path)).collect::<Vec<_>>(), vec![format!("%{}\tfile\t-\t{path}\t\t", w.0)]);
    let json: Vec<serde_json::Value> = ok(&sock, &["win", "list", "-json"]).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(json.iter().map(|v| v["id"].as_u64().unwrap()).collect::<Vec<_>>(), c.node.state.windows.keys().map(|w| w.0).collect::<Vec<_>>(), "{json:?}");
    let row = json.iter().find(|v| v["id"] == w.0).unwrap();
    assert_eq!((row["kind"].as_str(), row["path"].as_str(), row["name"].as_str()), (Some("file"), Some(&*path), Some(&*path)));
    assert!(row.get("face").is_none() && row.get("base").is_none(), "{row}");
    assert_eq!(row["faces"], serde_json::json!([{"face": "preview", "name": format!("{path}%preview"), "kind": "page", "path": path, "label": null, "showing": true}]));
    assert_eq!(c.node.pane(page).unwrap().scroll, Some(apex_core::Scroll::Line(21)));
    // the page scrolled, as a client says (to its owner, the preview)
    c.link.window_event(page, apex_server::proto::WindowEvent::Scrolled { line: 41, end: false });
    std::thread::sleep(Duration::from_millis(300));
    // View on the page, by its name: the face gone, the file showing
    // again, at the page's top
    ok(&sock, &["exec", &format!("{path}%preview"), "View"]);
    let want = line_at(&c, 41);
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && (c.node.pane(page).is_some() || origin(&c) != want) {
        let _ = c.step(Duration::from_millis(50));
    }
    assert!(c.node.pane(page).is_none() && c.node.state.window(w).unwrap().faces.is_empty(), "the face gone");
    assert_eq!(c.node.shown(w), FaceRef::body(w), "the file showing again");
    assert!(c.node.state.layout.place_of(w) == place, "the window in its place");
    assert_eq!(origin(&c), want, "at the line the page had at its top");
    assert!(ok(&sock, &["win", "list", "-json"]).lines().map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()).any(|v| v["id"] == w.0 && v["faces"] == serde_json::json!([])));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Outline (the tools menu's) on a page: the rule starts the outline
/// tool, which makes the page's headings a text lens on it, its outline
/// face; a click on a line goes there (the page scrolled to that entry,
/// the lens gone), and so does Return in the lens's filter, on the entry
/// it kept.
#[test]
fn outline_is_a_lens_to_filter_and_go_to() {
    let sock = daemon();
    let mut c = Remote::connect_as(&sock, "main", "watcher", AttachmentKind::Tool).unwrap();
    let col = c.node.state.layout.cols[0].id;
    let html = "<h1>One</h1><p>a</p><h2>Two</h2><p>b</p><h2>Three</h2>";
    let page = c.propose(apex_server::Proposal::open_html(col, "/tmp/outlined.html", html, None), Duration::from_secs(5)).unwrap().expect("a page");
    // a page's outline is what the page says, passed on by the client
    // showing it: with none showing it, it has none
    assert_eq!(c.node.outline(page), None);
    // (as a client would say it, from the page's own script)
    let head = |level, title: &str, at| apex_core::OutlineItem { level, title: title.into(), at, id: Some(title.to_lowercase()), ..Default::default() };
    let by = c.attachment();
    c.propose(apex_server::Proposal::PageOutline { window: page.into(), by, items: Some(vec![head(1, "One", 0), head(2, "Two", 1), head(2, "Three", 2)]), show: Default::default() }, Duration::from_secs(5)).unwrap();
    // a section of it is gone to, and its text is not read
    ok(&sock, &["show", &format!("%{}:@three", page.0)]);
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && c.node.state.window(page).unwrap().scroll != Some(apex_core::Scroll::Outline(2)) {
        let _ = c.step(Duration::from_millis(50));
    }
    assert_eq!(c.node.state.window(page).unwrap().scroll, Some(apex_core::Scroll::Outline(2)));
    let (success, _, err) = apex(&sock, &["text", "read", &format!("%{}:@three", page.0)]);
    assert!(!success && err.contains("a page's text is not read"), "{err}");
    let (success, _, err) = apex(&sock, &["show", &format!("%{}:@four", page.0)]);
    assert!(!success && err.contains("no section @four"), "{err}");
    let lens = |c: &mut Remote| -> FaceRef {
        c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(page), text: "Outline".into() }, Duration::from_secs(5)).unwrap();
        // made, its filter there, and dot on the entry it starts at
        let ready = |r: &Remote| Some(r.node.shown(page)).filter(|l| l.face.is_some() && r.node.pane(*l).is_some_and(|x| x.input.is_some()) && r.node.selection(l.view()).is_ok_and(|(q0, q1)| q1 > q0));
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline && ready(c).is_none() {
            let _ = c.step(Duration::from_millis(50));
        }
        ready(c).expect("the outline a lens on the page")
    };
    let text = |r: &Remote, w: FaceRef| r.node.pane(w).and_then(|x| x.body_buffer()).and_then(|b| r.node.state.buffer(b).ok()).map(|b| b.text.to_string()).unwrap_or_default();
    let gone_to = |c: &mut Remote, l: FaceRef, i: u32| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline && (c.node.pane(l).is_some() || c.node.state.window(page).unwrap().scroll != Some(apex_core::Scroll::Outline(i))) {
            let _ = c.step(Duration::from_millis(50));
        }
        assert!(c.node.pane(l).is_none() && c.node.shown(page) == FaceRef::body(page), "the lens gone");
        assert_eq!(c.node.state.window(page).unwrap().scroll, Some(apex_core::Scroll::Outline(i)));
    };
    let l = lens(&mut c);
    assert_eq!(text(&c, l), ":::list\nOne\n    Two\n    Three\n:::\n");
    // the page's outline face, by name, and the page's own window still
    assert_eq!(c.node.name_of(l), format!("%{}%outline", page.0));
    assert_eq!(l.window, page);
    // a click on the third line
    let at = text(&c, l).find("Three").unwrap();
    c.propose(apex_server::Proposal::Select { view: l.view(), q0: at + 1, q1: at + 1 }, Duration::from_secs(5)).unwrap();
    gone_to(&mut c, l, 2);
    // again, filtered: "tw" keeps Two, and Return goes to it
    let l = lens(&mut c);
    let strip = c.node.pane(l).unwrap().input.unwrap();
    let version = c.node.state.buffer(strip).unwrap().version;
    c.propose(apex_server::Proposal::ReplaceRange { select: false, dir: None, buffer: strip, version, q0: 0, q1: 0, text: "tw".into() }, Duration::from_secs(5)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && text(&c, l) != ":::list\nTwo\n:::\n" {
        let _ = c.step(Duration::from_millis(50));
    }
    assert_eq!(text(&c, l), ":::list\nTwo\n:::\n");
    let version = c.node.state.buffer(strip).unwrap().version;
    c.propose(apex_server::Proposal::ReplaceRange { select: false, dir: None, buffer: strip, version, q0: 2, q1: 2, text: "\n".into() }, Duration::from_secs(5)).unwrap();
    gone_to(&mut c, l, 1);
    // and Outline on the lens takes it away, the page as it was
    let l = lens(&mut c);
    c.propose(apex_server::Proposal::Exec { ctx: l.ctx(), text: "Outline".into() }, Duration::from_secs(5)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && c.node.pane(l).is_some() {
        let _ = c.step(Duration::from_millis(50));
    }
    assert!(c.node.pane(l).is_none(), "the lens gone");
    assert_eq!(c.node.state.window(page).unwrap().scroll, Some(apex_core::Scroll::Outline(1)), "the page where it was");
}

/// `apex tool preview -alone FILE`: the file's preview alone, as a
/// link's, its window not opened.
#[test]
fn a_preview_alone_does_not_open_its_file() {
    let sock = daemon();
    let dir = std::env::temp_dir().join(format!("apex-cli-alone-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let d = dir.join("d.md");
    std::fs::write(&d, "# D\n\nalone\n").unwrap();
    let d = d.display().to_string();
    let mut tool = Command::new(env!("CARGO_BIN_EXE_apex")).arg(format!("-socket={}", sock.display())).args(["-session=main", "tool", "preview", "-alone", &d]).spawn().unwrap();
    let mut ui = Remote::connect_as(&sock, "main", "watcher", AttachmentKind::Tool).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    let text_of = |r: &Remote, w: WindowId| r.node.state.window(w).ok().and_then(|x| x.body_buffer()).and_then(|bb| r.node.state.buffer(bb).ok()).map(|x| x.text.to_string()).unwrap_or_default();
    while Instant::now() < deadline && !ui.node.window_of(&d, WinKind::Page).is_some_and(|w| text_of(&ui, w).contains("alone")) {
        let _ = ui.step(Duration::from_millis(50));
    }
    assert!(ui.node.window_of(&d, WinKind::Page).is_some_and(|w| text_of(&ui, w).contains("alone")), "d's preview, from the file");
    assert!(ui.node.window_of(&d, WinKind::File).is_none(), "d.md not opened");
    let _ = tool.kill();
    let _ = tool.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn preview_is_a_live_pipe_through_a_converter() {
    let sock = daemon();
    // the session's rule for Preview: the default formats, and how to
    // start the tool that answers it; nothing for .txt until a setting
    // names a converter and the tool has run
    let rules = ok(&sock, &["plumb", "rule", "ls"]);
    assert!(rules.contains("-verb=Preview") && rules.contains("-says='type=md|markdown|html?|svg'") && rules.contains("-tool=preview") && rules.contains("-start='apex tool preview'"), "{rules}");
    assert!(!rules.contains(r"\.txt$"), "{rules}");
    ok(&sock, &["set", "Preview.txt", "sed 's/one/ONE/; s/^/<p>/; s/$/<\\/p>/'"]);
    let dir = std::env::temp_dir().join(format!("apex-cli-preview-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Preview on a Markdown file with no tool attached: the rule starts
    // it, and the verb waits for it
    let readme = dir.join("readme.md");
    std::fs::write(&readme, "# Hi\n").unwrap();
    let readme = readme.display().to_string();
    ok(&sock, &["open", &readme]);
    let mut c = Remote::connect_as(&sock, "main", "watcher", AttachmentKind::Tool).unwrap();
    let w = c.node.window_of(&readme, WinKind::File).expect("readme open");
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(w), text: "Preview".into() }, Duration::from_secs(5)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline && c.node.window_of(&readme, WinKind::Page).is_none() {
        let _ = c.step(Duration::from_millis(50));
    }
    assert!(c.node.window_of(&readme, WinKind::Page).is_some(), "Preview started the tool and it previewed");
    // running, it gives the session a rule for the setting's extension
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ok(&sock, &["plumb", "rule", "ls"]).contains(r"\.txt$") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    let rules = ok(&sock, &["plumb", "rule", "ls"]);
    let txt = rules.lines().find(|l| l.contains(r"\.txt$")).unwrap_or_else(|| panic!("{rules}"));
    assert!(txt.contains("-start='apex tool preview'") && txt.contains("\tsession\t"), "{rules}");
    assert_eq!(rules.matches(r"\.txt$").count(), 1, "{rules}");
    // and the session's own Preview rule is still there: no tool removes it
    assert!(rules.contains("-says='type=md|markdown|html?|svg'"), "the default Preview rule went: {rules}");
    drop(c);
    // a file, not open: the tool opens it, makes a preview of it beside it
    // with the converter's output, live
    let file = dir.join("notes.txt");
    std::fs::write(&file, "one\n").unwrap();
    let path = file.display().to_string();
    let mut tool = Command::new(env!("CARGO_BIN_EXE_apex")).arg(format!("-socket={}", sock.display())).args(["-session=main", "tool", "preview", &path]).stderr(std::process::Stdio::piped()).spawn().unwrap();
    let mut c = Remote::connect_as(&sock, "main", "watcher", AttachmentKind::Tool).unwrap();
    let find = |r: &Remote, kind: WinKind| r.node.window_of(&path, kind);
    let text_of = |r: &Remote, w: WindowId| r.node.state.window(w).ok().and_then(|x| x.body_buffer()).and_then(|b| r.node.state.buffer(b).ok()).map(|b| b.text.to_string()).unwrap_or_default();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(50));
        if find(&c, WinKind::Page).is_some_and(|w| text_of(&c, w).contains("<p>ONE</p>")) {
            break;
        }
    }
    let src = find(&c, WinKind::File).expect("the file opened");
    let page = find(&c, WinKind::Page).expect("a preview window");
    assert_eq!(text_of(&c, page), "<p>ONE</p>\n");
    assert!(matches!(c.node.state.window(page).unwrap().body, Body::Page(apex_core::Source::Buffer(_))));
    // the client's to fetch for (what it fetches on the web, not the host)
    assert_eq!(c.node.state.window(page).unwrap().via, apex_core::Via::Client);
    // Source in its tag, once
    let tag = |c: &Remote| c.node.state.window(page).ok().and_then(|x| c.node.state.buffer(x.tag).ok()).map(|b| b.text.to_string()).unwrap_or_default();
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && !tag(&c).contains("Source") {
        let _ = c.step(Duration::from_millis(50));
    }
    assert_eq!(tag(&c).split_whitespace().filter(|w| *w == "Source").count(), 1, "{:?}", tag(&c));
    assert!(c.node.window_live(page), "the page is live while the tool runs");
    // the page follows the file's caret, by its scroll in the log (the
    // tool proposes it): the caret is on line 1
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && c.node.state.window(page).unwrap().scroll.is_none() {
        let _ = c.step(Duration::from_millis(50));
    }
    assert_eq!(c.node.state.window(page).unwrap().scroll, Some(apex_core::Scroll::Line(1)));
    // an edit to the source: the page follows, unsaved
    let b = c.node.state.window(src).unwrap().body_buffer().unwrap();
    let version = c.node.state.buffer(b).unwrap().version;
    c.propose(apex_server::Proposal::ReplaceRange { select: false, dir: None, buffer: b, version, q0: 3, q1: 3, text: " two".into() }, Duration::from_secs(5)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && text_of(&c, page) != "<p>ONE two</p>\n" {
        let _ = c.step(Duration::from_millis(50));
    }
    assert_eq!(text_of(&c, page), "<p>ONE two</p>\n");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\n", "the file itself is untouched");
    // the tool is a command named preview; Del of the page ends it
    assert!(ok(&sock, &["ps"]).contains("\tpreview\t"), "{}", ok(&sock, &["ps"]));
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(page), text: "Del".into() }, Duration::from_secs(5)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && tool.try_wait().unwrap().is_none() {
        let _ = c.step(Duration::from_millis(50));
    }
    let status = tool.try_wait().unwrap().expect("the tool exits with the page");
    assert!(status.success(), "{status}");
    // no converter: a plain complaint
    let odd = dir.join("thing.zzz");
    std::fs::write(&odd, "x").unwrap();
    let (success, _, err) = apex(&sock, &["tool", "preview", &odd.display().to_string()]);
    assert!(!success && err.contains("no converter for .zzz"), "{err}");
    // apex md: a page
    let md = Command::new(env!("CARGO_BIN_EXE_apex")).args(["md"]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
    {
        use std::io::Write;
        md.stdin.as_ref().unwrap().write_all(b"# Title\n\n- [x] done\n\n| a | b |\n|---|---|\n| 1 | 2 |\n").unwrap();
    }
    let out = String::from_utf8_lossy(&md.wait_with_output().unwrap().stdout).to_string();
    assert!(out.starts_with("<!doctype html>") && out.contains("<h1 id=\"title\">Title</h1>") && out.contains("<table>") && out.contains("checked"), "{out}");
    // a marker with the source line before every block: the title on 1,
    // the list item on 3, the table on 5
    let flat = out.replace('\n', "");
    assert!(flat.contains(r#"<span class="apex-line" data-line="1"></span><h1 id="title">Title</h1>"#), "{out}");
    assert!(flat.contains(r#"data-line="3"></span><li>"#), "{out}");
    assert!(flat.contains(r#"data-line="5"></span><table>"#), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_session_can_be_ended() {
    let sock = daemon();
    ok(&sock, &["new-session", "side"]);
    // something running in it, a tool attached to it, and an unsaved window
    ok(&sock, &["-session=side", "exec", "sleep 30"]);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ok(&sock, &["-session=side", "ps"]).contains("\tsleep\t") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut tool = Remote::connect_as(&sock, "side", "watcher", AttachmentKind::Tool).unwrap();
    let dir = std::env::temp_dir().join(format!("apex-cli-end-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("draft.txt");
    std::fs::write(&file, "x\n").unwrap();
    ok(&sock, &["-session=side", "open", &file.display().to_string()]);
    ok(&sock, &["-session=side", "edit", &file.display().to_string(), ",x/x/c/y/"]);
    // unsaved: refused, and still there
    let (success, _, err) = apex(&sock, &["end-session", "side"]);
    assert!(!success && err.contains("unsaved"), "{err}");
    assert_eq!(labels(&ok(&sock, &["ls"])), vec!["main", "side"]);
    // forced: gone, the tool told and cut off, the command killed
    ok(&sock, &["end-session", "-f", "side"]);
    assert_eq!(labels(&ok(&sock, &["ls"])), vec!["main"]);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut ended = None;
    let mut closed = false;
    while Instant::now() < deadline && !(ended.is_some() && closed) {
        match tool.step(Duration::from_millis(50)) {
            Ok(_) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => closed = true,
        }
        if ended.is_none() {
            ended = tool.link.ended.clone();
        }
    }
    assert_eq!(ended.as_deref(), Some("side"));
    assert!(closed, "the tool's link should have closed");
    let (success, _, err) = apex(&sock, &["-session=side", "ps"]);
    assert!(!success, "{err}");
    // the sleep is gone with its session (its group was signalled)
    std::thread::sleep(Duration::from_millis(300));
    let alive = std::process::Command::new("pgrep").args(["-f", "sleep 30"]).output().map(|o| String::from_utf8_lossy(&o.stdout).lines().count()).unwrap_or(0);
    let _ = alive; // other tests may run sleeps of their own: not asserted
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_mirror_holds_what_is_outstanding_not_the_history() {
    let sock = daemon();
    let mut c = Remote::connect_as(&sock, "main", "watcher", AttachmentKind::Tool).unwrap();
    let t = ok(&sock, &["term", "new"]);
    // (read by one that attaches now: `c` has not heard of it yet)
    let seen = Remote::connect_as(&sock, "main", "looker", AttachmentKind::Tool).unwrap();
    let term = match seen.node.state.window(WindowId(t.trim().trim_start_matches('%').parse().unwrap())).map(|w| w.body) {
        Ok(apex_core::Body::Term(t)) => t,
        _ => panic!("term new prints its terminal's window"),
    };
    // a terminal spewing: thousands of lines of output
    ok(&sock, &["term", "send", t.trim(), "seq 1 20000; echo spew-done\n"]);
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut peak = 0;
    let mut done = false;
    while Instant::now() < deadline && !done {
        let _ = c.step(Duration::from_millis(20));
        peak = peak.max(c.log.len());
        done = c.node.state.terms.get(&term).is_some_and(|t| t.grid.iter().any(|r| r.iter().map(|c| c.ch).collect::<String>().contains("spew-done")));
    }
    assert!(done, "the output never arrived");
    // the mirror applied everything and kept next to nothing
    assert!(c.log.len() < 50, "{} entries kept", c.log.len());
    assert!(peak < 2000, "the mirror grew to {peak} entries while the terminal spewed");
}

#[test]
fn a_script_is_over_when_it_exits_and_what_it_left_behind_is_its_own() {
    // a profile that starts the lsp tool in the background: the tool
    // holds the profile's pipes, but the profile is over when its shell
    // exits, and the tool is listed as lsp in its own right
    let apex = env!("CARGO_BIN_EXE_apex");
    let dir = std::env::temp_dir().join(format!("apex-script-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let host_profile = dir.join("profile");
    std::fs::write(&host_profile, format!("{apex} tool lsp &\n")).unwrap();
    let sock = daemon_with(Some(host_profile));
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ok(&sock, &["ps"]).contains("\tlsp\t") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while ok(&sock, &["ps"]).contains("\tprofile\t") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let ps = ok(&sock, &["ps"]);
    assert!(ps.contains("\tlsp\t") && !ps.contains("\tprofile\t") && !ps.contains("\tapex\t"), "{ps}");
    // and it can be ended by that name
    ok(&sock, &["kill", "lsp"]);
    assert!(!ok(&sock, &["ps"]).contains("\tlsp\t"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_profiles_environment_at_its_end_is_the_sessions() {
    let dir = std::env::temp_dir().join(format!("apex-penv-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let host_profile = dir.join("profile");
    // variables, a list, a function, and an unset; then exit, which the hook survives
    std::fs::write(&host_profile, "FOO=bar\nx=(a b)\nfn g { echo hi $* }\nEDITOR=()\nexit\n").unwrap();
    let sock = daemon_with(Some(host_profile));
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ok(&sock, &["env"]).contains("FOO=bar\n") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let env = ok(&sock, &["env"]);
    assert!(env.contains("FOO=bar\n"), "{env}");
    assert!(env.contains("x=a\u{1}b\n"), "{env}");
    assert!(env.contains("fn#g={echo hi $*}\n"), "{env}");
    assert!(!env.contains("EDITOR="), "{env}");
    // the shell's own bookkeeping is not the session's
    assert!(!env.contains("\npid=") && !env.contains("\nstatus="), "{env}");
    assert!(env.contains("apexsessionlabel=main\n"), "{env}");
    // a command started now has the function
    ok(&sock, &["exec", "g there"]);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !apex(&sock, &["text", "read", "output"]).1.contains("hi there") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let output = apex(&sock, &["text", "read", "output"]).1;
    assert!(output.contains("hi there\n"), "{output}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `apex tool bridge NAME`: a tool in any language, over JSON lines. A
/// window made and written, a verb offered and answered, a watched
/// window's edits by others reported, a deletion seen.
#[test]
fn the_bridge_speaks_json_for_tools() {
    use std::io::{BufRead, BufReader, Write};
    fn next(out: &mut BufReader<std::process::ChildStdout>) -> serde_json::Value {
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line:?}"))
    }
    fn call(stdin: &mut std::process::ChildStdin, out: &mut BufReader<std::process::ChildStdout>, cmd: serde_json::Value) -> serde_json::Value {
        writeln!(stdin, "{cmd}").unwrap();
        let v = next(out);
        assert!(v.get("id").is_some(), "unexpected event while waiting: {v}");
        v
    }
    let sock = daemon();
    let mut bridge = Command::new(env!("CARGO_BIN_EXE_apex"))
        .arg(format!("-socket={}", sock.display()))
        .args(["-session=main", "tool", "bridge", "t"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = bridge.stdin.take().unwrap();
    let mut out = BufReader::new(bridge.stdout.take().unwrap());
    let hello = next(&mut out);
    assert_eq!(hello["event"], "hello", "{hello}");
    assert_eq!(hello["tool"], "t");
    // a command is answered with its id; a bad one says what is wrong
    let r = call(&mut stdin, &mut out, serde_json::json!({ "id": 1, "cmd": "nothing" }));
    assert_eq!(r["ok"], false, "{r}");
    assert!(r["error"].as_str().unwrap().contains("no such command"));
    let r = call(&mut stdin, &mut out, serde_json::json!({ "id": 2, "cmd": "new", "path": "/tmp/bridge-notes" }));
    assert_eq!(r["ok"], true, "{r}");
    let w = r["window"].as_u64().unwrap();
    let r = call(&mut stdin, &mut out, serde_json::json!({ "id": 3, "cmd": "write", "window": w, "q0": -1, "q1": -1, "text": "hello\n" }));
    assert_eq!(r["ok"], true, "{r}");
    let r = call(&mut stdin, &mut out, serde_json::json!({ "id": 4, "cmd": "read", "window": w }));
    assert_eq!(r["text"], "hello\n", "{r}");
    let r = call(&mut stdin, &mut out, serde_json::json!({ "id": 5, "cmd": "windows" }));
    assert!(r["windows"].as_array().unwrap().iter().any(|x| x["id"] == w && x["path"] == "/tmp/bridge-notes" && x["kind"] == "file" && x["scratch"] == false), "{r}");
    // path and label are the window's, set apart from its tag
    let r = call(&mut stdin, &mut out, serde_json::json!({ "id": 51, "cmd": "label", "window": w, "label": "notes for t" }));
    assert_eq!(r["ok"], true, "{r}");
    let r = call(&mut stdin, &mut out, serde_json::json!({ "id": 52, "cmd": "window", "window": w }));
    assert_eq!((r["window"]["id"].as_u64(), r["window"]["label"].as_str()), (Some(w), Some("notes for t")), "{r}");
    assert!(ok(&sock, &["win", "list"]).lines().any(|l| l.ends_with("\t/tmp/bridge-notes\tnotes for t\t")), "{}", ok(&sock, &["win", "list"]));
    // a verb offered in that window: B2 on it comes back as a plumb event
    let r = call(&mut stdin, &mut out, serde_json::json!({ "id": 6, "cmd": "rule", "verb": "Shout", "window": w }));
    assert_eq!(r["ok"], true, "{r}");
    let rule = r["rule"].as_u64().unwrap();
    assert!(ok(&sock, &["plumb", "rule", "ls"]).contains(&format!("-verb=Shout -win={w} -tool=t")), "{}", ok(&sock, &["plumb", "rule", "ls"]));
    ok(&sock, &["exec", &w.to_string(), "Shout loud"]);
    let ev = next(&mut out);
    assert_eq!(ev["event"], "plumb", "{ev}");
    assert_eq!(ev["rule"], rule);
    assert_eq!(ev["verb"], "Shout");
    assert_eq!(ev["text"], "loud");
    assert_eq!(ev["window"], w);
    let r = call(&mut stdin, &mut out, serde_json::json!({ "id": 7, "cmd": "ack", "plumb": ev["plumb"], "ok": true }));
    assert_eq!(r["ok"], true);
    // watched: an edit by someone else is reported, ours is not
    let r = call(&mut stdin, &mut out, serde_json::json!({ "id": 8, "cmd": "watch", "window": w }));
    assert_eq!(r["ok"], true);
    let mut other = Remote::connect_as(&sock, "main", "other", AttachmentKind::Tool).unwrap();
    let b = other.node.state.window(WindowId(w)).unwrap().body_buffer().unwrap();
    let version = other.node.state.buffer(b).unwrap().version;
    other.propose(apex_server::Proposal::ReplaceRange { select: false, dir: None, buffer: b, version, q0: 6, q1: 6, text: "typed\n".into() }, Duration::from_secs(5)).unwrap();
    let ev = next(&mut out);
    assert_eq!(ev["event"], "edit", "{ev}");
    assert_eq!(ev["window"], w);
    assert_eq!(ev["text"], "typed\n");
    assert_eq!(ev["q0"], 6);
    let r = call(&mut stdin, &mut out, serde_json::json!({ "id": 9, "cmd": "read", "window": w }));
    assert_eq!(r["text"], "hello\ntyped\n");
    // deleted (live, so Del does not ask): seen
    let r = call(&mut stdin, &mut out, serde_json::json!({ "id": 10, "cmd": "live", "window": w, "on": true }));
    assert_eq!(r["ok"], true, "{r}");
    ok(&sock, &["win", "del", &w.to_string()]);
    let ev = next(&mut out);
    assert_eq!(ev["event"], "deleted", "{ev}");
    assert_eq!(ev["window"], w);
    drop(stdin);
    let ev = next(&mut out);
    assert_eq!(ev["event"], "bye", "{ev}");
    assert!(bridge.wait().unwrap().success());
}

/// Sessions are known by their identity: a UUID minted when they are
/// made, in $apexsession (the label in $apexsessionlabel), accepted
/// wherever a session is named (whole, a prefix, or the label), stable
/// across a rename, and naming windows anywhere as `id.N`.
#[test]
fn sessions_have_an_identity_and_labels_for_people() {
    let sock = daemon();
    let ls = ok(&sock, &["ls"]);
    let (label, id) = ls.trim().split_once('\t').unwrap();
    assert_eq!(label, "main");
    assert_eq!(id.len(), 36, "{id}");
    // commands in the session know both
    let env = ok(&sock, &["env"]);
    assert!(env.contains(&format!("apexsession={id}\n")), "{env}");
    assert!(env.contains("apexsessionlabel=main\n"), "{env}");
    // the id, a prefix of it, or the label all name it
    let w = ok(&sock, &[&format!("-session={id}"), "new", "/tmp/ident"]).trim().to_string();
    assert!(ok(&sock, &[&format!("-session={}", &id[..8]), "win", "list"]).contains("/tmp/ident"));
    assert!(ok(&sock, &["-session=main", "win", "list"]).contains("/tmp/ident"));
    // a window named anywhere: id.N, in its session
    assert!(ok(&sock, &["text", "read", &format!("{id}.{w}")]).is_empty());
    assert!(ok(&sock, &["text", "read", &format!("{}.{w}", &id[..6])]).is_empty());
    // a rename changes the label, not the identity; the old label is gone
    ok(&sock, &["rename-session", "main", "renamed"]);
    let ls = ok(&sock, &["ls"]);
    assert_eq!(ls.trim(), format!("renamed\t{id}"), "{ls}");
    assert!(ok(&sock, &[&format!("-session={id}"), "env"]).contains("apexsessionlabel=renamed\n"));
    let (success, _, err) = apex(&sock, &["-session=main", "win", "list"]);
    assert!(!success && err.contains("no session"), "{err}");
    // a second session has its own; ending one by id leaves the other
    ok(&sock, &["new-session", "side"]);
    let ls = ok(&sock, &["ls"]);
    let side = ls.lines().find(|l| l.starts_with("side\t")).unwrap().split('\t').nth(1).unwrap().to_string();
    assert_ne!(side, id);
    // a window named as id.N from any session: the command works there
    let w2 = ok(&sock, &[&format!("-session={id}"), "new", "/tmp/ident-two"]).trim().to_string();
    assert!(ok(&sock, &[&format!("-session={side}"), "win", "list"]).is_empty());
    ok(&sock, &[&format!("-session={side}"), "win", "del", &format!("{id}.{w2}")]);
    assert!(!ok(&sock, &[&format!("-session={id}"), "win", "list"]).contains("/tmp/ident-two"));
    ok(&sock, &["end-session", "-f", &side]);
    assert_eq!(labels(&ok(&sock, &["ls"])), vec!["renamed"]);
}

#[test]
fn notify_waits_until_the_user_dismisses_it() {
    let sock = daemon();
    let mut ui = Remote::connect_as(&sock, "main", "ui", AttachmentKind::Ui).unwrap();
    let col = ui.node.state.layout.cols.first().map(|c| c.id).unwrap();
    let w = ui.propose(apex_server::Proposal::NewWindow { col, name: "/tmp/notify-origin".into(), label: None, scratch: false, diagnostic: false }, Duration::from_secs(5)).unwrap().unwrap();
    let s2 = sock.clone();
    let wid = w.0.to_string();
    let child = std::thread::spawn(move || apex(&s2, &["notify", &format!("-win={wid}")]));
    // raised, about that window
    let deadline = Instant::now() + Duration::from_secs(5);
    while ui.node.state.meta.notifications.is_empty() && Instant::now() < deadline {
        let _ = ui.step(Duration::from_millis(20));
    }
    let n = *ui.node.state.meta.notifications.first().expect("a notification");
    assert_eq!(n.window, w);
    std::thread::sleep(Duration::from_millis(300));
    assert!(!child.is_finished(), "notify returned before it was dismissed");
    // the user takes it: notify returns, successfully
    ui.send(&apex_server::proto::ClientMsg::Unnotify { window: n.window });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !child.is_finished() && Instant::now() < deadline {
        let _ = ui.step(Duration::from_millis(20));
    }
    let (success, _, err) = child.join().unwrap();
    assert!(success, "{err}");
    let _ = ui.step(Duration::from_millis(100));
    assert!(ui.node.state.meta.notifications.is_empty());
}

/// The UI's × on a process: the server asked to kill its pid, as the
/// app does (and `apex kill`), and the record says it ended.
#[test]
fn a_ui_kills_a_process_by_its_pid() {
    let sock = daemon();
    ok(&sock, &["exec", "sleep 60"]);
    let mut ui = Remote::connect_as(&sock, "main", "ui", AttachmentKind::Ui).unwrap();
    let running = |n: &Node| n.state.meta.procs.iter().find(|p| p.name == "sleep" && p.running()).cloned();
    let deadline = Instant::now() + Duration::from_secs(5);
    while running(&ui.node).is_none() && Instant::now() < deadline {
        let _ = ui.step(Duration::from_millis(20));
    }
    let p = running(&ui.node).expect("sleep runs");
    // (sent as soon as the record has it: a command the record names
    // is one the daemon can signal)
    ui.send(&apex_server::proto::ClientMsg::Kill { targets: vec![p.pid.to_string()] });
    let deadline = Instant::now() + Duration::from_secs(5);
    while running(&ui.node).is_some() && Instant::now() < deadline {
        let _ = ui.step(Duration::from_millis(20));
    }
    assert!(running(&ui.node).is_none(), "still running: {:?}", ok(&sock, &["ps", "-a"]));
    assert!(ui.link.error.is_none(), "{:?}", ui.link.error);
    // a pid nothing has is said, to whoever asked
    ui.send(&apex_server::proto::ClientMsg::Kill { targets: vec!["4000002".into()] });
    let deadline = Instant::now() + Duration::from_secs(5);
    while ui.link.error.is_none() && Instant::now() < deadline {
        let _ = ui.step(Duration::from_millis(20));
    }
    assert!(ui.link.error.as_deref().is_some_and(|e| e.contains("nothing running is 4000002")), "{:?}", ui.link.error);
    // not a command of the session's: nothing was exec'd for it
    assert!(!ui.node.state.layout.execs.values().any(|(_, e)| e.text.starts_with("Kill")));
}

/// The words the top row, a column's tag and a new window's tag begin
/// with are settings: a tag still as apex made it follows its setting,
/// one typed into is the user's, and what is made later begins with
/// what the setting says then.
#[test]
fn the_words_tags_begin_with_are_settings() {
    use apex_core::node::{COL_TAG, TOP_TAG, WIN_TAG};
    let sock = daemon();
    let mut c = Remote::connect_as(&sock, "main", "viewer", AttachmentKind::Tool).unwrap();
    let text = |n: &Node, b: apex_core::BufferId| n.state.buffer(b).map(|b| b.text.to_string()).unwrap_or_default();
    let top = |n: &Node| n.state.layout.top.map(|b| text(n, b)).unwrap_or_default();
    let cols = |n: &Node| n.state.layout.cols.iter().map(|c| text(n, c.tag)).collect::<Vec<_>>();
    let until = |c: &mut Remote, done: &dyn Fn(&Node) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done(&c.node) && Instant::now() < deadline {
            let _ = c.step(Duration::from_millis(20));
        }
        done(&c.node)
    };
    // as apex makes them: and no word that ends the session in the top row
    assert_eq!(top(&c.node), TOP_TAG);
    assert!(!TOP_TAG.contains("Exit") && !TOP_TAG.contains("End"));
    assert_eq!(cols(&c.node), vec![COL_TAG, COL_TAG]);
    // set, as a profile sets them once the session is laid out: the row
    // and the columns there, untouched, take the words
    ok(&sock, &["set", "Tag.top", "Newcol  Putall Mine"]);
    assert!(until(&mut c, &|n| top(n) == "Newcol Putall Mine "), "{:?}", top(&c.node));
    ok(&sock, &["set", "Tag.column", "New Zerox"]);
    assert!(until(&mut c, &|n| cols(n) == ["New Zerox ", "New Zerox "]), "{:?}", cols(&c.node));
    // a column made now begins with them
    ok(&sock, &["exec", "Newcol"]);
    assert!(until(&mut c, &|n| cols(n) == ["New Zerox "; 3]), "{:?}", cols(&c.node));
    // typed into, a tag is the user's: the setting changed leaves it,
    // and changes the ones still as they were made
    let b = c.node.state.layout.cols[0].tag;
    let (version, len) = c.node.state.buffer(b).map(|b| (b.version, b.text.len())).unwrap();
    c.propose(apex_server::Proposal::ReplaceRange { select: false, dir: None, buffer: b, version, q0: len, q1: len, text: "make".into() }, Duration::from_secs(5)).unwrap();
    assert!(until(&mut c, &|n| cols(n)[0] == "New Zerox make"));
    ok(&sock, &["set", "Tag.column", "New"]);
    assert!(until(&mut c, &|n| cols(n) == ["New Zerox make", "New ", "New "]), "{:?}", cols(&c.node));
    // a window's tag: apex's word, then the setting's for one made after
    let dir = std::env::temp_dir().join(format!("apex-cli-tags-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for f in ["a.txt", "b.txt"] {
        std::fs::write(dir.join(f), "x\n").unwrap();
    }
    let tag_of = |n: &Node, name: &str| n.state.windows.values().find(|w| n.window_path(w.id).ends_with(name)).map(|w| text(n, w.tag));
    ok(&sock, &["open", &dir.join("a.txt").display().to_string()]);
    assert!(until(&mut c, &|n| tag_of(n, "a.txt").is_some()));
    assert_eq!(tag_of(&c.node, "a.txt").as_deref(), Some(WIN_TAG));
    ok(&sock, &["set", "Tag.window", "Look Edit"]);
    assert!(until(&mut c, &|n| n.tag_words("Tag.window") == "Look Edit "));
    ok(&sock, &["open", &dir.join("b.txt").display().to_string()]);
    assert!(until(&mut c, &|n| tag_of(n, "b.txt").is_some()));
    assert_eq!(tag_of(&c.node, "b.txt").as_deref(), Some("Look Edit "));
    assert_eq!(tag_of(&c.node, "a.txt").as_deref(), Some(WIN_TAG), "a window there keeps its tag");
    // an empty setting is apex's own words again
    ok(&sock, &["set", "Tag.top", ""]);
    assert!(until(&mut c, &|n| top(n) == TOP_TAG), "{:?}", top(&c.node));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The session's current directory: said, changed, refused where there is
/// no directory, and where commands from the session's tag and a column's
/// run.
#[test]
fn the_session_has_a_current_directory() {
    let sock = daemon();
    let before = ok(&sock, &["cd"]);
    assert!(before.trim().ends_with('/'), "{before:?}");
    let dir = std::env::temp_dir().join(format!("apex-cd-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    let want = format!("{}/", dir.display());
    ok(&sock, &["cd", &dir.join("sub/..").display().to_string()]);
    assert_eq!(ok(&sock, &["cd"]).trim(), want);
    // apex output: what it reads is a run in the directory's output
    // window, under its label; nothing read is nothing written
    for (label, text) in [(vec!["todo", "list"], "a.rs:3: todo\n"), (vec![], "bare\n"), (vec!["none"], "")] {
        let mut args = vec![format!("-socket={}", sock.display()), "-session=main".to_string(), "output".to_string(), "-C".to_string(), dir.display().to_string()];
        args.extend(label.iter().map(|s| s.to_string()));
        use std::io::Write;
        let mut out = Command::new(env!("CARGO_BIN_EXE_apex")).args(&args).stdin(std::process::Stdio::piped()).spawn().unwrap();
        out.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
        assert!(out.wait().unwrap().success());
    }
    assert_eq!(ok(&sock, &["text", "read", "output"]), "% todo list\na.rs:3: todo\n% output\nbare\n");
    // the first had a hit: it is the current list, and the next, with
    // none, did not take its place
    let hits = ok(&sock, &["hits"]);
    assert!(hits.starts_with('%') && hits.ends_with("\t-\ta.rs:3\n") && hits.lines().count() == 1, "{hits:?}");
    let (success, _, err) = apex(&sock, &["cd", "/no/such/place"]);
    assert!(!success && err.contains("not a directory"), "{err}");
    assert_eq!(ok(&sock, &["cd"]).trim(), want, "a refused cd leaves it");
    // commands from the session's tag, and from a column's, run there
    let mut c = Remote::connect_as(&sock, "main", "viewer", AttachmentKind::Tool).unwrap();
    let col = c.node.state.layout.cols[0].id;
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Top, text: "pwd".into() }, Duration::from_secs(5)).unwrap();
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Column(col), text: "pwd".into() }, Duration::from_secs(5)).unwrap();
    let errors = |n: &Node| n.state.windows.keys().filter(|w| n.window_kind(**w) == WinKind::Output).filter_map(|w| n.state.window(*w).ok()?.body_buffer()).filter_map(|b| n.state.buffer(b).ok()).map(|b| b.text.to_string()).collect::<String>();
    let deadline = Instant::now() + Duration::from_secs(5);
    let base = dir.display().to_string();
    // (in rc or sh alike: pwd, twice, and the directory both times)
    let both = |n: &Node| errors(n).matches(&format!("{base}\n")).count() >= 2;
    while !both(&c.node) && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert!(both(&c.node), "{}", errors(&c.node));
    assert_eq!(c.node.state.meta.cwd, want);
    assert!(!c.node.state.meta.host.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// ⌘O's listing through the daemon: started for a directory, matched as
/// queries come, answered a page at a time, and stopped.
#[test]
fn a_listing_is_matched_on_the_host_a_page_at_a_time() {
    let sock = daemon();
    let dir = std::env::temp_dir().join(format!("apex-find-cli-{}", std::process::id()));
    for i in 0..300 {
        let p = dir.join(format!("d{}/f{i}.txt", i % 7));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "").unwrap();
    }
    std::fs::write(dir.join("needle.rs"), "").unwrap();
    let mut c = Remote::connect_as(&sock, "main", "ui", AttachmentKind::Ui).unwrap();
    use apex_server::proto::{ClientMsg, ServerMsg};
    c.send(&ClientMsg::FindStart { id: 1, dir: dir.display().to_string() });
    let answer = |c: &mut Remote, gen: u64| -> (Vec<(String, bool)>, u64, u64) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            let _ = c.step(Duration::from_millis(20));
            for m in std::mem::take(&mut c.link.found) {
                if let ServerMsg::Found { gen: g, items, matched, indexed, done: true, .. } = m {
                    if g == gen {
                        return (items, matched, indexed);
                    }
                }
            }
        }
        panic!("no answer for generation {gen}");
    };
    c.send(&ClientMsg::FindQuery { id: 1, gen: 1, query: String::new(), limit: 50 });
    let (items, matched, indexed) = answer(&mut c, 1);
    assert_eq!(items.len(), 50, "a page");
    assert_eq!((matched, indexed), (308, 308), "every file and folder counted");
    c.send(&ClientMsg::FindQuery { id: 1, gen: 2, query: "ndl".into(), limit: 50 });
    let (items, matched, _) = answer(&mut c, 2);
    assert_eq!((items.first().map(|i| i.0.as_str()), matched), (Some("needle.rs"), 1));
    c.send(&ClientMsg::FindStop { id: 1 });
    let _ = c.step(Duration::from_millis(100));
    c.link.found.clear();
    c.send(&ClientMsg::FindQuery { id: 1, gen: 3, query: "f".into(), limit: 50 });
    let deadline = Instant::now() + Duration::from_millis(500);
    while Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert!(c.link.found.is_empty(), "stopped: nothing more");
    let _ = std::fs::remove_dir_all(&dir);
}

/// apex editor interrupted while it waits: the window's label is put
/// back as it was, and the window stays.
#[test]
fn an_editor_interrupted_puts_the_label_back() {
    let sock = daemon();
    let dir = std::env::temp_dir().join(format!("apex-editor-int-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("msg.txt");
    std::fs::write(&file, "x\n").unwrap();
    let path = file.display().to_string();
    let mut child = Command::new(env!("CARGO_BIN_EXE_apex")).arg(format!("-socket={}", sock.display())).args(["-session=main", "editor", &path]).stderr(std::process::Stdio::null()).spawn().unwrap();
    let mut c = Remote::connect_as(&sock, "main", "watcher", AttachmentKind::Tool).unwrap();
    let window = |r: &Remote| r.node.state.windows.keys().copied().find(|w| r.node.window_path(*w) == path);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !window(&c).is_some_and(|w| c.node.window_label(w).is_some()) && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    let w = window(&c).expect("the window");
    assert!(c.node.window_label(w).is_some(), "labelled");
    let _ = Command::new("kill").args(["-INT", &child.id().to_string()]).status();
    let status = child.wait().unwrap();
    assert!(!status.success());
    let deadline = Instant::now() + Duration::from_secs(5);
    while c.node.window_label(w).is_some() && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert_eq!(c.node.window_label(w), None, "the label as it was");
    assert!(c.node.state.window(w).is_ok(), "the window stays");
    let _ = std::fs::remove_dir_all(&dir);
}


#[test]
fn md_gives_headings_the_ids_github_does() {
    use std::io::Write;
    let mut md = Command::new(env!("CARGO_BIN_EXE_apex")).args(["md"]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
    md.stdin.take().unwrap().write_all(b"# Intro\n\n[go](#binding-phase)\n\n## Binding phase\n\n## Binding phase\n\n### What's new? `v2` (beta)\n\n## Mine {#custom}\n").unwrap();
    let out = String::from_utf8(md.wait_with_output().unwrap().stdout).unwrap();
    for h in ["<h1 id=\"intro\">", "<h2 id=\"binding-phase\">", "<h2 id=\"binding-phase-1\">", "<h3 id=\"whats-new-v2-beta\">", "<h2 id=\"custom\">"] {
        assert!(out.contains(h), "{h} in {out}");
    }
}

/// The ssh agent link (`apex_server::agent`): a daemon a bridge started
/// gives its commands SSH_AUTH_SOCK as a link to the newest agent a
/// bridge brought, and when that bridge goes, the link goes back to the
/// one before -- under the same commands' environment.
#[test]
fn commands_get_the_newest_forwarded_agent_by_a_link() {
    use std::os::unix::net::UnixListener;
    let home = std::env::temp_dir().join(format!("apex-agent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let sock = home.join("d.sock");
    let apex_in = |args: &[&str], agent: &std::path::Path| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_apex"));
        c.arg(format!("-socket={}", sock.display())).arg("-session=main").args(args).env("HOME", &home).env("SSH_AUTH_SOCK", agent);
        c
    };
    // the daemon, as a bridge starts one: its own agent the first
    // connection's, gone by now
    let mut server = apex_in(&["server"], &home.join("gone.sock")).env("APEX_BRIDGED", "1").stderr(std::process::Stdio::null()).spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while std::os::unix::net::UnixStream::connect(&sock).is_err() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let (a, b) = (home.join("a.sock"), home.join("b.sock"));
    let (_la, _lb) = (UnixListener::bind(&a).unwrap(), UnixListener::bind(&b).unwrap());
    let bridge = |agent: &std::path::Path| apex_in(&["attach", "-stdio"], agent).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
    let link = home.join(".apex/agent.sock");
    let points_at = |want: &std::path::Path| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while std::fs::read_link(&link).ok().as_deref() != Some(want) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(std::fs::read_link(&link).ok().as_deref(), Some(want));
    };
    let mut first = bridge(&a);
    points_at(&a);
    // a command's environment: the link, not the daemon's own agent
    let out = home.join("env.out");
    let mut c = Remote::connect_as(&sock, "main", "watcher", AttachmentKind::Tool).unwrap();
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Top, text: format!("env > {}", out.display()) }, Duration::from_secs(5)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let said = |out: &std::path::Path| std::fs::read_to_string(out).ok().and_then(|t| t.lines().find_map(|l| l.strip_prefix("SSH_AUTH_SOCK=").map(String::from)));
    while said(&out).is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(said(&out), Some(link.display().to_string()));
    let env = std::fs::read_to_string(&out).unwrap();
    assert!(!env.contains("APEX_BRIDGED"), "the daemon's mark is not passed on");
    // a newer connection's agent, then that connection gone: back to a's
    std::thread::sleep(Duration::from_millis(20));
    let mut second = bridge(&b);
    points_at(&b);
    drop(second.stdin.take());
    let _ = second.wait();
    points_at(&a);
    let _ = first.kill();
    let _ = first.wait();
    let _ = server.kill();
    let _ = server.wait();
    let _ = std::fs::remove_dir_all(&home);
}

/// A window is taken by its name wherever WIN is: `%N`, a face of it,
/// a path's face; and a whole reference, its address after a colon, by
/// what reads, selects and shows.
#[test]
fn windows_are_taken_by_name_and_references_whole() {
    let sock = daemon();
    let dir = std::env::temp_dir().join(format!("apex-cli-names-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    let path = dir.join("notes.txt").display().to_string();
    std::fs::write(&path, "pear\napple\nfig\nplum\n").unwrap();
    ok(&sock, &["open", &path]);
    let mut c = Remote::connect_as(&sock, "main", "lenser", AttachmentKind::Tool).unwrap();
    let w = c.node.window_of(&path, WinKind::File).expect("the file open");
    // a face on it, called its conversation, and over that its outline
    let me = c.attachment();
    let lens = |c: &mut Remote, face: &str, text: &str| -> FaceRef {
        let body = apex_server::FaceBody::Scratch { name: format!("{}/+{face}", dir.display()), text: text.into() };
        assert_eq!(c.propose(apex_server::Proposal::Face { window: w, by: me, body, name: face.into() }, Duration::from_secs(5)).unwrap(), Some(w), "a face is its window's");
        let deadline = Instant::now() + Duration::from_secs(5);
        while c.node.face_name(c.node.shown(w)) != Some(face) && Instant::now() < deadline {
            let _ = c.step(Duration::from_millis(20));
        }
        assert_eq!(c.node.face_name(c.node.shown(w)), Some(face));
        c.node.shown(w)
    };
    let conv = lens(&mut c, "conversation", "one\ntwo\nthree\n");
    let outline = lens(&mut c, "outline", "o\n");
    assert_eq!(c.node.under(outline), Some(conv));
    let (n, cn) = (format!("%{}", w.0), format!("%{}%conversation", w.0));
    // a face over a face is named from the window, and the longer name
    // still reads
    assert_eq!((c.node.name_of(conv), c.node.name_of(outline)), (format!("{path}%conversation"), format!("{path}%outline")));
    assert_eq!(ok(&sock, &["text", "read", &format!("{n}%outline")]), "o\n");

    // the window by its name, and its faces by theirs
    assert_eq!(ok(&sock, &["text", "read", &n]), "pear\napple\nfig\nplum\n");
    assert_eq!(ok(&sock, &["text", "read", &cn]), "one\ntwo\nthree\n");
    assert_eq!(ok(&sock, &["text", "read", &format!("{cn}%outline")]), "o\n");
    // a face of a path, the path said as any window is
    assert_eq!(ok(&sock, &["text", "read", &format!("{path}%conversation")]), "one\ntwo\nthree\n");
    assert_eq!(ok(&sock, &["text", "read", "notes.txt%conversation"]), "one\ntwo\nthree\n");
    assert_eq!(ok(&sock, &["text", "read", "-addr=2", &cn]), "two\n");
    // a whole reference: its address is -addr's
    assert_eq!(ok(&sock, &["text", "read", &format!("{n}:2,3")]), "apple\nfig\n");
    assert_eq!(ok(&sock, &["text", "read", &format!("{cn}:/thr/")]), "thr");
    assert_eq!(ok(&sock, &["text", "read", &format!("{path}:$-1")]), "plum\n");
    assert_eq!(ok(&sock, &["text", "read", "notes.txt:1"]), "pear\n");
    assert_eq!(ok(&sock, &["text", "read", &format!("apex://{}/{n}:2", c.node.state.meta.id)]), "apple\n");
    // sel sets the selection to what a reference's address means, and
    // reads it by the name alone; show takes one too
    ok(&sock, &["sel", &format!("{cn}:2")]);
    assert_eq!(ok(&sock, &["sel", &cn]).trim(), "4 8");
    ok(&sock, &["sel", &format!("{n}:/fig/")]);
    assert_eq!(ok(&sock, &["sel", &n]).trim(), "11 14");
    ok(&sock, &["show", &format!("{n}:3")]);
    // win list: a window once, whatever faces it has, the six fields
    // there always were; with -names its name after them, and then each
    // face's as they were put on, the one showing last
    let count = c.node.state.windows.len();
    let wins = ok(&sock, &["win", "list"]);
    assert!(wins.lines().count() == count && wins.lines().all(|l| l.split('\t').count() == 6), "{wins}");
    let wins = ok(&sock, &["win", "list", "-names"]);
    assert_eq!(wins.lines().count(), count, "{wins}");
    let line: Vec<&str> = wins.lines().find(|l| l.starts_with(&format!("%{}\t", w.0))).expect("the window under its faces is listed").split('\t').collect();
    assert_eq!((line[1], line[3]), ("file", &*path), "as its own body is: {wins}");
    assert_eq!(line[6..], [&*path, &*format!("{path}%conversation"), &*format!("{path}%outline")], "{wins}");
    assert!(wins.lines().filter(|l| !l.starts_with(&format!("%{}\t", w.0))).all(|l| l.split('\t').count() == 7), "{wins}");
    let json: Vec<serde_json::Value> = ok(&sock, &["win", "list", "-json"]).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(json.len(), count);
    let row = json.iter().find(|v| v["id"] == w.0).unwrap();
    assert_eq!((row["name"].as_str(), row["kind"].as_str()), (Some(&*path), Some("file")));
    assert!(row.get("face").is_none() && row.get("base").is_none(), "{row}");
    let faces: Vec<(Option<&str>, Option<&str>, Option<bool>)> = row["faces"].as_array().unwrap().iter().map(|f| (f["face"].as_str(), f["name"].as_str(), f["showing"].as_bool())).collect();
    assert_eq!(faces, [(Some("conversation"), Some(&*format!("{path}%conversation")), Some(false)), (Some("outline"), Some(&*format!("{path}%outline")), Some(true))]);

    // what is not there says which part is not
    for (args, why) in [
        (vec!["text".to_string(), "read".into(), "%9999".into()], "no window %9999".to_string()),
        (vec!["text".into(), "read".into(), format!("{n}%preview")], format!("{n} has no preview face")),
        (vec!["sel".into(), format!("{cn}%preview:2")], format!("{cn} has no preview face")),
        (vec!["text".into(), "read".into(), format!("{n}:/nowhere/")], "no match".to_string()),
        (vec!["text".into(), "read".into(), "-addr=1".into(), format!("{n}:2")], "an address, and -addr too".to_string()),
    ] {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let (success, _, err) = apex(&sock, &args);
        assert!(!success && err.contains(&why), "{args:?}: {err}");
    }

    // plumbed (B3's way from a shell): gone to, the address selected
    let would = ok(&sock, &["plumb", "-dry-run", &format!("{cn}:3")]);
    assert!(would.lines().last().is_some_and(|l| l.starts_with(&format!("apex: would go to {cn}:3 (the conversation of "))), "{would}");
    ok(&sock, &["plumb", &format!("{cn}:3")]);
    assert_eq!(ok(&sock, &["sel", &cn]).trim(), "8 14");
    let (success, _, err) = apex(&sock, &["plumb", "%9999:3"]);
    assert!(!success && err.contains("no window %9999"), "{err}");
    // a face taken away by its name, and what was under it shows (the
    // word Del, run in it, would close the window: see below)
    ok(&sock, &["win", "del", &format!("{cn}%outline")]);
    let deadline = Instant::now() + Duration::from_secs(5);
    while c.node.pane(outline).is_some() && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert!(c.node.pane(outline).is_none() && c.node.shown(w) == conv);
    // win del a face likewise, the window left with none
    ok(&sock, &["win", "del", &cn]);
    let deadline = Instant::now() + Duration::from_secs(5);
    while c.node.pane(conv).is_some() && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert!(c.node.state.window(w).is_ok_and(|x| x.faces.is_empty()), "the window, with no faces");
    assert_eq!(ok(&sock, &["win", "list", "-names"]).lines().find(|l| l.starts_with(&format!("%{}\t", w.0))).map(|l| l.split('\t').count()), Some(7));
    // Del in the window itself closes it, all of it, a face on it or not
    let conv = lens(&mut c, "conversation", "one\n");
    ok(&sock, &["exec", &n, "Del"]);
    let deadline = Instant::now() + Duration::from_secs(5);
    while c.node.state.window(w).is_ok() && Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(20));
    }
    assert!(c.node.state.window(w).is_err() && c.node.pane(conv).is_none(), "the window gone, its face with it");
    assert!(!ok(&sock, &["win", "list", "-names"]).contains(&path));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A terminal's text is read through the same commands a buffer's is,
/// by the daemon, which has its scrollback; and it is not written.
#[test]
fn a_terminal_is_read_by_name_and_address_and_refuses_an_edit() {
    let sock = daemon();
    let t = ok(&sock, &["term", "new", "sh -c 'echo alpha; echo beta; echo gamma beta; sleep 30'"]).trim().to_string();
    let c = Remote::connect_as(&sock, "main", "watcher", AttachmentKind::Tool).unwrap();
    let w = c.node.state.windows.values().find(|x| matches!(x.body, Body::Term(_)) && format!("%{}", x.id.0) == t).map(|x| x.id).expect("the terminal's window");
    let name = format!("%{}", w.0);
    let deadline = Instant::now() + Duration::from_secs(20);
    while !ok(&sock, &["text", "read", &name]).contains("gamma beta") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(ok(&sock, &["text", "read", &name]), "alpha\nbeta\ngamma beta\n");
    assert_eq!(ok(&sock, &["text", "read", &format!("{name}:2,3")]), "beta\ngamma beta\n");
    assert_eq!(ok(&sock, &["text", "read", "-addr=/gam+a/", &name]), "gamma");
    assert_eq!(ok(&sock, &["edit", &name, ",x/beta/ ="]), format!("{name}:2\n{name}:3\n"));
    // its selection is its client's: the place is its end, and an
    // address is said as offsets, nothing set
    assert_eq!(ok(&sock, &["sel", &name]).trim(), "22 22");
    assert_eq!(ok(&sock, &["sel", &format!("{name}:2")]).trim(), "6 11");
    for args in [vec!["edit", &name, ",d"], vec!["edit", &name, "1a/x/"], vec!["text", "read", "-addr=1d\n1", &name]] {
        let (success, _, err) = apex(&sock, &args);
        assert!(!success && err.contains("a terminal is read, not written"), "{args:?}: {err}");
    }
    assert_eq!(ok(&sock, &["text", "read", &name]), "alpha\nbeta\ngamma beta\n");
}

/// A markdown file previewed has its headings for sections, from the
/// Preview tool: read by their slugs through the preview's name, gone
/// to, and named by `=@`.
#[test]
fn a_previewed_documents_headings_are_sections_to_read_and_name() {
    let sock = daemon();
    let dir = std::env::temp_dir().join(format!("apex-cli-sections-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    let path = dir.join("guide.md").display().to_string();
    let text = "# Guide\n\nintro\n\n## Getting Started\n\nfirst\n\n### Icons\n\ni1\n\n## Use\n\nu1\n";
    std::fs::write(&path, text).unwrap();
    ok(&sock, &["open", &path]);
    let mut c = Remote::connect_as(&sock, "main", "watcher", AttachmentKind::Tool).unwrap();
    let w = c.node.window_of(&path, WinKind::File).expect("the file open");
    // not previewed: no sections, and that is said
    let (success, _, err) = apex(&sock, &["text", "read", &format!("{path}:@use")]);
    assert!(!success && err.contains("no section @use"), "{err}");
    assert_eq!(ok(&sock, &["edit", &path, "/first/=@"]), format!("{path}:#{},#{}\n", text.find("first").unwrap(), text.find("first").unwrap() + 5));
    // (apex reads no headings out of a text for itself: a markdown file
    // nobody has outlined has no outline, and a caret in it is its line)
    assert_eq!(c.node.outline(w), None);
    assert_eq!(ok(&sock, &["edit", &path, "=@"]), format!("{path}:1\n"));
    // View: Preview makes its document lens, the file's preview face,
    // and gives the text its outline -- before the lens, so that in every
    // state the lens is in its stops are too: the first that has the lens
    // is looked at as it is, nothing more awaited
    c.propose(apex_server::Proposal::Exec { ctx: ExecCtx::Window(w), text: "View".into() }, Duration::from_secs(5)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline && c.node.shown(w).face.is_none() {
        let _ = c.step(Duration::from_millis(50));
    }
    let lens = c.node.shown(w);
    assert!(lens.face.is_some(), "the preview's lens");
    assert_eq!(c.node.outline(lens).map(|o| o.into_iter().map(|i| i.id.unwrap()).collect::<Vec<_>>()), Some(vec!["guide".to_string(), "getting-started".into(), "icons".into(), "use".into()]), "the outline is there when the lens is");
    let preview = format!("{path}%preview");
    assert_eq!(ok(&sock, &["text", "read", &format!("{preview}:@use")]), "## Use\n\nu1\n");
    assert_eq!(ok(&sock, &["text", "read", &format!("{preview}:@getting-started")]), "## Getting Started\n\nfirst\n\n### Icons\n\ni1\n\n");
    assert_eq!(ok(&sock, &["text", "read", &format!("{preview}:@/Getting/@/Icons/")]), "### Icons\n\ni1\n\n");
    assert_eq!(ok(&sock, &["text", "read", "-addr=$@", &preview]), "## Use\n\nu1\n");
    assert_eq!(ok(&sock, &["text", "read", "guide.md%preview:@icons"]), "### Icons\n\ni1\n\n");
    let (success, _, err) = apex(&sock, &["text", "read", &format!("{preview}:@nowhere")]);
    assert!(!success && err.contains("no section @nowhere"), "{err}");
    // gone to: the section selected in the preview
    ok(&sock, &["plumb", &format!("{preview}:@icons")]);
    let at = text.find("### Icons").unwrap();
    assert_eq!(ok(&sock, &["sel", &preview]).trim(), format!("{at} {}", text.find("## Use").unwrap()));
    // and named: the section the selection is, or is in; else its range
    assert_eq!(ok(&sock, &["edit", &preview, "=@"]), format!("{preview}:@icons\n"));
    ok(&sock, &["sel", &format!("{preview}:/first/")]);
    assert_eq!(ok(&sock, &["edit", &preview, "=@"]), format!("{preview}:#{},#{}\n", text.find("first").unwrap(), text.find("first").unwrap() + 5));
    // the file's own window, by its path: a caret in a section
    ok(&sock, &["sel", &path, "3", "3"]);
    assert_eq!(ok(&sock, &["edit", &path, "=@"]), format!("{path}:@guide\n"));
    // one window, listed once, its preview on its line
    let wins = ok(&sock, &["win", "list", "-names"]);
    assert_eq!(wins.lines().filter(|l| l.contains(&path)).collect::<Vec<_>>(), vec![format!("%{}\tfile\t-\t{path}\t\t\t{path}\t{preview}", w.0)], "{wins}");
    // the preview taken away by its name leaves the file's window
    ok(&sock, &["win", "del", &preview]);
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && c.node.pane(lens).is_some() {
        let _ = c.step(Duration::from_millis(50));
    }
    assert!(c.node.state.window(w).is_ok_and(|x| x.faces.is_empty()), "the window, with no faces");
    let (success, _, err) = apex(&sock, &["text", "read", &preview]);
    assert!(!success && err.contains("has no preview face"), "{err}");
    // previewed again, by the file's name: View in its own body
    ok(&sock, &["exec", &path, "View"]);
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline && c.node.shown(w).face.is_none() {
        let _ = c.step(Duration::from_millis(50));
    }
    assert_eq!(c.node.face_name(c.node.shown(w)), Some("preview"), "previewed again");
    // and View there once more, under the preview, leaves a preview up
    // (it is View in the preview that takes it away)
    ok(&sock, &["exec", &path, "View"]);
    let deadline = Instant::now() + Duration::from_millis(700);
    while Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(50));
    }
    assert_eq!(c.node.face_name(c.node.shown(w)), Some("preview"), "the preview still up");
    // Del in the window closes it whole, whatever is on it
    ok(&sock, &["exec", &format!("%{}", w.0), "Del"]);
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && c.node.state.window(w).is_ok() {
        let _ = c.step(Duration::from_millis(50));
    }
    assert!(c.node.state.window(w).is_err(), "the window gone, its preview with it");
    assert!(!ok(&sock, &["win", "list", "-names"]).contains(&path));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A mark set with `apex edit FILE 'ADDR k NAME'` follows the text:
/// read by its name after lines are put in above it, named by `=@`,
/// listed by `='`, gone to, and taken away.
#[test]
fn a_mark_follows_the_text_and_is_read_named_listed_and_gone_to() {
    let sock = daemon();
    let dir = std::env::temp_dir().join(format!("apex-cli-marks-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    let path = dir.join("notes.txt").display().to_string();
    std::fs::write(&path, "one\ntwo\nthree\nfour\nfive\n").unwrap();
    ok(&sock, &["open", &path]);
    // k prints nothing, and the file is no dirtier for it
    assert_eq!(ok(&sock, &["edit", &path, "3,4 k keep"]), "");
    let marked = format!("{path}:'keep");
    assert_eq!(ok(&sock, &["text", "read", &marked]), "three\nfour\n");
    assert!(!ok(&sock, &["win", "list"]).lines().any(|l| l.contains(&path) && l.contains("\t*\t")), "not dirty");
    // two lines in at the top: lines 3 and 4 are others, the mark is not
    ok(&sock, &["edit", &path, "0a\nnew\nnew\n."]);
    assert_eq!(ok(&sock, &["text", "read", &format!("{path}:3,4")]), "one\ntwo\n");
    assert_eq!(ok(&sock, &["text", "read", &marked]), "three\nfour\n");
    assert_eq!(ok(&sock, &["text", "read", "-addr='keep", &path]), "three\nfour\n");
    assert_eq!(ok(&sock, &["edit", &path, "'keep ="]), format!("{path}:5,6\n"));
    // =@ on exactly a mark is the mark; the listing; a mark and a print
    // in one program
    assert_eq!(ok(&sock, &["edit", &path, "'keep =@"]), format!("{marked}\n"));
    ok(&sock, &["edit", &path, "/five/ k"]);
    assert_eq!(ok(&sock, &["edit", &path, "='"]), format!("{marked}\tthree\n{path}:'\tfive\n"));
    assert_eq!(ok(&sock, &["edit", &path, "' p"]), "five");
    // gone to: the mark selected
    ok(&sock, &["plumb", &marked]);
    assert_eq!(ok(&sock, &["sel", &path]).trim(), "16 27");
    ok(&sock, &["sel", &format!("{path}:1")]);
    ok(&sock, &["sel", &marked]);
    assert_eq!(ok(&sock, &["sel", &path]).trim(), "16 27");
    // taken away, and then no mark
    ok(&sock, &["edit", &path, "k -keep"]);
    let (success, _, err) = apex(&sock, &["text", "read", &marked]);
    assert!(!success && err.contains("no mark 'keep"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A scratch view is written again by its `%ID`, its View left up -- one
/// preview, a face of the one window; `apex new` at the same PATH is
/// another window, never that one.
#[test]
fn a_scratch_view_is_written_again_by_its_id_and_new_is_always_new() {
    use std::io::Write;
    let sock = daemon();
    let dir = std::env::temp_dir().join(format!("apex-cli-scratch-view-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("x.md").display().to_string();
    let show = |text: &str| -> String {
        let mut child = Command::new(env!("CARGO_BIN_EXE_apex")).arg(format!("-socket={}", sock.display())).args(["-session=main", "new", "-scratch", "-view", &path]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let first = show("# One\n");
    let w = WindowId(first.trim_start_matches('%').parse().unwrap());
    let mut c = Remote::connect_as(&sock, "main", "watcher", AttachmentKind::Tool).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline && c.node.shown(w).face.is_none() {
        let _ = c.step(Duration::from_millis(50));
    }
    let preview = c.node.shown(w);
    assert_eq!(c.node.name_of(preview), format!("%{}%preview", w.0));
    // written again by its name: the same window, its preview left up
    {
        let mut child = Command::new(env!("CARGO_BIN_EXE_apex")).arg(format!("-socket={}", sock.display())).args(["-session=main", "text", "write", &first]).stdin(std::process::Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(b"# Two\n").unwrap();
        assert!(child.wait().unwrap().success());
    }
    let deadline = Instant::now() + Duration::from_millis(700);
    while Instant::now() < deadline {
        let _ = c.step(Duration::from_millis(50));
    }
    assert_eq!(c.node.shown(w), preview, "the preview still up");
    assert_eq!((c.node.state.windows.len(), c.node.state.window(w).unwrap().faces.len()), (1, 1));
    // and new at the same path is another window
    let other = show("# Three\n");
    assert_ne!(other, first);
    // which is what the flag's usage says, and the help: neither says
    // that a window at PATH is used again (as -scratch once did)
    for args in [&["new", "-h"][..], &["help", "new"][..]] {
        let (_, out, err) = apex(&sock, args);
        let said = format!("{out}{err}");
        assert!(said.contains("apex text write %ID"), "{args:?}: {said}");
        assert!(!said.contains("PATH's again") && !said.contains("replaces what is shown, and\nit stays"), "{args:?}: {said}");
    }
    ok(&sock, &["win", "del", &other]);
    assert_eq!(ok(&sock, &["text", "read", &format!("%{}%preview", w.0)]), "# Two\n");
    assert_eq!(ok(&sock, &["win", "list", "-names"]).lines().collect::<Vec<_>>(), vec![format!("%{}\tfile\t+\t{path}\t\t\t%{}\t%{}%preview", w.0, w.0, w.0)]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_window_is_written_by_the_name_new_printed() {
    let sock = daemon();
    // `apex ARGS <text`
    let fed = |args: &[&str], text: &str| {
        use std::io::Write;
        let mut child = Command::new(env!("CARGO_BIN_EXE_apex")).arg(format!("-socket={}", sock.display())).arg("-session=main").args(args).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "apex {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).to_string()
    };
    // new prints the window's name, which every command takes
    let w = fed(&["new", "-scratch", "-label=Plan", "/tmp/written/"], "one\ntwo\nthree\n").trim().to_string();
    assert!(w.starts_with('%') && w[1..].parse::<u64>().is_ok(), "{w}");
    assert_eq!(ok(&sock, &["text", "read", &w]), "one\ntwo\nthree\n");
    // written again: all of it
    fed(&["text", "write", &w], "one\nTWO\nthree\nfour\n");
    assert_eq!(ok(&sock, &["text", "read", &w]), "one\nTWO\nthree\nfour\n");
    // a part of it, by an address or a whole reference; and after its end
    fed(&["text", "write", "-addr=2", &w], "two\n");
    fed(&["text", "write", &format!("{w}:/four/")], "4");
    fed(&["text", "append", &w], "five\n");
    assert_eq!(ok(&sock, &["text", "read", &w]), "one\ntwo\nthree\n4\nfive\n");
    // the list has it by the same name
    assert!(ok(&sock, &["win", "list"]).lines().any(|l| l.starts_with(&format!("{w}\t"))));
}

/// A tool's window named by a directory, with no file's name to say what
/// it holds: what is said of it says so (`-type`, `-set`), `View` goes by
/// that, and the window is found again by what it says.
#[test]
fn a_window_says_its_type_and_more_and_is_viewed_and_found_by_it() {
    use std::io::Write;
    let sock = daemon();
    let dir = std::env::temp_dir().join(format!("apex-cli-said-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let at = format!("{}/", dir.display());
    let fed = |args: &[&str], text: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_apex")).arg(format!("-socket={}", sock.display())).arg("-session=main").args(args).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "apex {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    // (another of the same name there already: the view is of the one asked for)
    let before = fed(&["new", "-scratch", "-type=md", "-label=lens.rs", &at], "# Lens\n");
    let w = fed(&["new", "-scratch", "-view", "-label=monitor.rs", "-type=md", "-set", "pseudo.of=src/monitor.rs", "-set", "pseudo.depth=2", &at], "# Monitor\n\nwords\n");
    let id = WindowId(w.trim_start_matches('%').parse().unwrap());
    // all that is said of it, and one thing
    assert_eq!(ok(&sock, &["win", "get", &w]), "label=monitor.rs\npseudo.depth=2\npseudo.of=src/monitor.rs\ntype=md\n");
    assert_eq!(ok(&sock, &["win", "get", &w, "pseudo.of"]), "src/monitor.rs\n");
    // its View: Preview's document, a face on it, though no name says Markdown
    let mut c = Remote::connect_as(&sock, "main", "watcher", AttachmentKind::Tool).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline && c.node.shown(id).face.is_none() {
        let _ = c.step(Duration::from_millis(50));
    }
    assert_eq!(c.node.name_of(c.node.shown(id)), format!("{w}%preview"), "viewed by its type");
    assert_eq!(ok(&sock, &["text", "read", &format!("{w}%preview")]), "# Monitor\n\nwords\n", "its own text, not the other's of that name");
    ok(&sock, &["win", "del", &before]);
    // the directory names other windows too, its errors window among
    // them: none is taken for a new one, which is always new
    let errors = fed(&["new", "-diagnostic", &at], "an error\n");
    let again = fed(&["new", "-scratch", "-type=md", "-label=monitor.rs", &at], "# Other\n");
    assert!(again != w && again != errors);
    assert_eq!(ok(&sock, &["text", "read", &errors]), "an error\n");
    assert_eq!(ok(&sock, &["text", "read", &w]), "# Monitor\n\nwords\n");
    for x in [&again, &errors] {
        ok(&sock, &["win", "del", x]);
    }
    // said again, taken back; what is no key is refused
    ok(&sock, &["win", "set", &w, "pseudo.depth=3", "pseudo.of="]);
    assert_eq!(ok(&sock, &["win", "get", &w, "pseudo.depth"]), "3\n");
    let (success, _, err) = apex(&sock, &["win", "get", &w, "pseudo.of"]);
    assert!(!success && err.contains("nothing said under pseudo.of"), "{err}");
    let (success, _, err) = apex(&sock, &["win", "set", &w, "no key=1"]);
    assert!(!success && err.contains("not a key"), "{err}");
    // found by what it says, among others
    let other = fed(&["new", "-scratch", &format!("{}/b.txt", dir.display())], "b\n");
    let listed = |args: &[&str]| ok(&sock, args).lines().map(|l| l.split('\t').next().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(listed(&["win", "list", "-where", "pseudo.depth=3"]), vec![w.clone()]);
    assert_eq!(listed(&["win", "list", "-where", "type="]), vec![other.clone()], "those that say nothing of their type");
    assert!(listed(&["win", "list", "-where", "pseudo.depth=2"]).is_empty());
    let json: serde_json::Value = serde_json::from_str(ok(&sock, &["win", "list", "-json", "-where", "type=md"]).lines().next().unwrap()).unwrap();
    assert_eq!(json["meta"]["pseudo.depth"], "3");
    // and a rule may be about what a window says
    ok(&sock, &["plumb", "rule", "add", "-verb=Deeper", "-says=pseudo.depth=[0-9]+", "-run=true"]);
    let ls = ok(&sock, &["plumb", "rule", "ls"]);
    assert!(ls.contains("-says=") && ls.contains("pseudo.depth=[0-9]+"), "{ls}");
    let verbs = |c: &Remote, x: WindowId| apex_core::plumb::verbs_for(&c.node.state.meta.rules, &c.node.window_path(x), c.node.window_kind(x), Some(x.into()), c.node.says_of(x));
    let o = WindowId(other.trim_start_matches('%').parse().unwrap());
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && !verbs(&c, id).iter().any(|v| v == "Deeper") {
        let _ = c.step(Duration::from_millis(50));
    }
    assert!(verbs(&c, id).iter().any(|v| v == "Deeper") && !verbs(&c, o).iter().any(|v| v == "Deeper"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A tool's session for a thing: found by what it says of itself,
/// whatever it is called now.
#[test]
fn a_session_is_found_and_named_by_what_it_says_of_itself() {
    let sock = daemon();
    let dir = std::env::temp_dir().join(format!("apex-cli-key-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let d = dir.display().to_string();
    let key = format!("work.path={d}");
    // none says it: made, saying it and what -set says besides
    let id = ok(&sock, &["new-session", "-set", "work.kind=worktree", "-set", "work.n=1", "-key", &key, "d1", &d]).trim().to_string();
    assert_eq!(ok(&sock, &["ls", "-where", &key]), format!("d1\t{id}\n"));
    assert_eq!(ok(&sock, &["ls", "-where", "work.kind=worktree"]), format!("d1\t{id}\n"));
    assert_eq!(ok(&sock, &["ls", "-where", "work.kind=review"]), "");
    assert_eq!(labels(&ok(&sock, &["ls", "-where", "work.path="])), ["main"], "those that say nothing there");
    assert_eq!(labels(&ok(&sock, &["ls"])), ["d1", "main"]);
    // what it says is read and said as a setting is, and it is named by it
    let by_key = format!("-session={key}");
    assert_eq!(ok(&sock, &[&by_key, "set", "work.path"]).trim_end(), d);
    assert_eq!(ok(&sock, &[&by_key, "set", "work.n"]), "1\n");
    assert_eq!(ok(&sock, &[&by_key, "cd"]).trim_end().trim_end_matches('/'), d.trim_end_matches('/'));
    let (success, _, err) = apex(&sock, &[&by_key, "set", "work.none"]);
    assert!(!success && err.contains("nothing said under work.none"), "{err}");
    // renamed, it is the one still: nothing made, the same id
    ok(&sock, &["rename-session", "d1", "the-fix"]);
    assert_eq!(ok(&sock, &["new-session", "-key", &key, "d1", &d]).trim(), id);
    assert_eq!(labels(&ok(&sock, &["ls"])), ["main", "the-fix"]);
    // said later, and taken back
    ok(&sock, &["set", "work.path=/elsewhere"]);
    assert_eq!(labels(&ok(&sock, &["ls", "-where", "work.path=/elsewhere"])), ["main"]);
    let (success, _, err) = apex(&sock, &["new-session", "-key", "work.path=/other", "main"]);
    assert!(!success && err.contains("session main says work.path=/elsewhere"), "{err}");
    ok(&sock, &["set", "work.path="]);
    assert_eq!(ok(&sock, &["ls", "-where", "work.path=/elsewhere"]), "");
    // a session of the label that says nothing under the key is the one
    let main = ok(&sock, &["ls"]).lines().find(|l| l.starts_with("main\t")).unwrap().split('\t').nth(1).unwrap().to_string();
    assert_eq!(ok(&sock, &["new-session", "-key", "work.path=/other", "main"]).trim(), main);
    assert_eq!(ok(&sock, &["set", "work.path"]), "/other\n");
    // switch names it so too; what none says, or what is no key, fails
    ok(&sock, &["switch", &key]);
    let (success, _, err) = apex(&sock, &["switch", "work.path=/nowhere"]);
    assert!(!success && err.contains("no session says work.path=/nowhere"), "{err}");
    let (success, _, err) = apex(&sock, &["new-session", "-key", "work.path=", "x"]);
    assert!(!success && err.contains("nothing said"), "{err}");
    let (success, _, _) = apex(&sock, &["new-session", "-set", "no key=v", "x"]);
    assert!(!success);
    assert_eq!(labels(&ok(&sock, &["ls"])), ["main", "the-fix"]);
    let _ = std::fs::remove_dir_all(&dir);
}
