//! apex as xclip and wl-paste in a session's terminal, end to end: the
//! binary run by those names, the daemon, and an app (a UI attachment
//! of the test's) whose clipboard they read and write.

use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

use apex_core::*;
use apex_server::daemon::Daemon;
use apex_server::proto::ClientMsg;
use apex_server::remote::Remote;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR-not-really-but-binary\n\x00\xff";

fn daemon() -> PathBuf {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("apex-clip-test-{}-{n}.sock", std::process::id()));
    let p = path.clone();
    std::thread::spawn(move || Daemon::run_with(&p, "main", None).unwrap());
    let deadline = Instant::now() + Duration::from_secs(5);
    while !path.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    path
}

/// The tools, as links to the binary named as each.
fn tools() -> PathBuf {
    let d = std::env::temp_dir().join(format!("apex-clip-tools-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&d);
    for t in ["apex", "xclip", "wl-paste", "wl-copy", "xsel"] {
        let _ = symlink(env!("CARGO_BIN_EXE_apex"), d.join(t));
    }
    d
}

fn run(sock: &PathBuf, tool: &str, args: &[&str], stdin: &[u8]) -> Output {
    let mut c = Command::new(tools().join(tool))
        .args(args)
        .env("APEX_SOCKET", sock)
        .env("apexsession", "main")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    c.stdin.take().unwrap().write_all(stdin).unwrap();
    c.wait_with_output().unwrap()
}

/// What the app was told, as it heard it.
#[derive(Debug, PartialEq)]
enum Heard {
    Text(String),
    Image(String, Vec<u8>),
}

/// The app: a UI attached to the session, its clipboard an image and some
/// text, answering the daemon's reads as apex's app does (on a paced
/// stream of its own) and saying what programs put there. It sends a key
/// to a terminal when told (`key`), as the user pressing ^V would.
fn app(sock: &PathBuf) -> (Sender<()>, Receiver<Heard>) {
    let (key_tx, key_rx) = channel::<()>();
    let (heard_tx, heard_rx) = channel();
    let mut ui = Remote::connect_as(sock, "main", "app", AttachmentKind::Ui).unwrap();
    std::thread::spawn(move || loop {
        let _ = ui.step(Duration::from_millis(10));
        if key_rx.try_recv().is_ok() {
            let key = apex_server::term::TermKey { key: "v".into(), text: Some("\u{16}".into()), shift: false, control: true, alt: false };
            let _ = ui.link.send(&ClientMsg::TermKey { term: TermId(1), key });
        }
        for (id, want) in std::mem::take(&mut ui.link.clip_asks) {
            let (status, body): (&str, Vec<u8>) = match want.as_str() {
                "TARGETS" => ("200", b"image/png\ntext".to_vec()),
                "image/png" => ("200", PNG.to_vec()),
                "text" => ("200", b"from the mac".to_vec()),
                _ => ("404", Vec::new()),
            };
            let plane = ui.io_plane();
            std::thread::spawn(move || {
                let _ = plane.put_paced("PUT", &format!("apex-clip-answer:{id}"), &[("Status", status)], &body, Duration::from_secs(10));
            });
        }
        for t in std::mem::take(&mut ui.link.clips) {
            let _ = heard_tx.send(Heard::Text(t));
        }
        for (w, b) in std::mem::take(&mut ui.link.clip_puts) {
            let _ = heard_tx.send(Heard::Image(w, b));
        }
    });
    (key_tx, heard_rx)
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[test]
fn claude_codes_paste_reads_the_macs_image_just_after_a_key() {
    let sock = daemon();
    let (key, _) = app(&sock);
    // no key yet: not read, and said so
    let o = run(&sock, "xclip", &["-selection", "clipboard", "-t", "TARGETS", "-o"], b"");
    assert_eq!(o.status.code(), Some(1));
    assert!(text(&o.stderr).contains("just after a key"), "{}", text(&o.stderr));
    // ^V pressed in a terminal: Claude Code's two calls, as it makes them
    key.send(()).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let o = run(&sock, "xclip", &["-selection", "clipboard", "-t", "TARGETS", "-o"], b"");
    assert_eq!((o.status.code(), text(&o.stdout)), (Some(0), "TARGETS\nimage/png\nUTF8_STRING\nTEXT\nSTRING\ntext/plain;charset=utf-8\ntext/plain\n".into()), "{}", text(&o.stderr));
    let o = run(&sock, "xclip", &["-selection", "clipboard", "-t", "image/png", "-o"], b"");
    assert_eq!((o.status.code(), o.stdout.as_slice()), (Some(0), PNG), "{}", text(&o.stderr));
    // and through wl-paste, as on Wayland
    let o = run(&sock, "wl-paste", &["--list-types"], b"");
    assert!(text(&o.stdout).starts_with("image/png\ntext/plain;charset=utf-8\n"), "{}", text(&o.stdout));
    let o = run(&sock, "wl-paste", &["--type", "image/png"], b"");
    assert_eq!(o.stdout, PNG);
    let o = run(&sock, "wl-paste", &[], b"");
    assert_eq!(o.stdout, b"from the mac\n");
    // a target there is none of
    let o = run(&sock, "xclip", &["-selection", "clipboard", "-t", "image/jpeg", "-o"], b"");
    assert_eq!((o.status.code(), text(&o.stderr)), (Some(1), "Error: target image/jpeg not available\n".into()));
}

#[test]
fn what_a_program_copies_goes_to_the_mac() {
    let sock = daemon();
    let (_, heard) = app(&sock);
    let o = run(&sock, "xclip", &["-selection", "clipboard"], b"copied on the host");
    assert_eq!(o.status.code(), Some(0), "{}", text(&o.stderr));
    assert_eq!(heard.recv_timeout(Duration::from_secs(5)).unwrap(), Heard::Text("copied on the host".into()));
    let o = run(&sock, "wl-copy", &[], PNG);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o.stderr));
    assert_eq!(heard.recv_timeout(Duration::from_secs(5)).unwrap(), Heard::Image("image/png".into(), PNG.to_vec()));
}

/// `apex ARGS`, which must succeed: what it printed.
fn apex(sock: &PathBuf, args: &[&str], stdin: &[u8]) -> String {
    let o = run(sock, "apex", args, stdin);
    assert_eq!(o.status.code(), Some(0), "{args:?}: {}", text(&o.stderr));
    text(&o.stdout)
}

/// `apex ARGS`, which must not: what it said, having printed nothing.
fn refused(sock: &PathBuf, args: &[&str], stdin: &[u8]) -> String {
    let o = run(sock, "apex", args, stdin);
    assert_ne!(o.status.code(), Some(0), "{args:?}");
    assert_eq!(text(&o.stdout), "", "{args:?}");
    text(&o.stderr)
}

#[test]
fn apex_paste_has_what_the_users_paste_has() {
    let sock = daemon();
    let (key, _) = app(&sock);
    apex(&sock, &["snarf"], b"the session's");
    // nobody at a key: refused, and the snarf buffer is not given for it
    let said = refused(&sock, &["paste"], b"");
    assert!(said.contains("just after a key") && said.contains("apex paste -snarf"), "{said}");
    assert_eq!(apex(&sock, &["paste", "-snarf"], b""), "the session's");
    key.send(()).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(apex(&sock, &["paste"], b""), "from the mac", "as it is, no newline added");
    assert_eq!(apex(&sock, &["paste", "-types"], b""), "image/png\ntext\n");
    assert_eq!(run(&sock, "apex", &["paste", "-type=image/png"], b"").stdout, PNG);
    let said = refused(&sock, &["paste", "-type=image/jpeg"], b"");
    assert!(said.contains("no image/jpeg is copied; there is image/png and text"), "{said}");
    // in a window: over its selection, then at its end; one undo each
    let w = apex(&sock, &["new"], b"one two three\n");
    let w = w.trim();
    apex(&sock, &["sel", w, "4", "7"], b"");
    apex(&sock, &["paste", w], b"");
    assert_eq!(apex(&sock, &["text", "read", w], b""), "one from the mac three\n");
    apex(&sock, &["paste", "-snarf", &format!("{w}:$")], b"");
    assert_eq!(apex(&sock, &["text", "read", w], b""), "one from the mac three\nthe session's");
    apex(&sock, &["exec", w, "Undo"], b"");
    assert_eq!(apex(&sock, &["text", "read", w], b""), "one from the mac three\n");
}

#[test]
fn apex_paste_where_no_app_is_says_so() {
    let sock = daemon();
    apex(&sock, &["snarf"], b"kept");
    let said = refused(&sock, &["paste"], b"");
    assert!(said.contains("no app is attached"), "{said}");
    assert_eq!(apex(&sock, &["paste", "-snarf"], b""), "kept");
}

#[test]
fn apex_snarf_copies_to_the_session_and_the_mac() {
    let sock = daemon();
    let (_, heard) = app(&sock);
    let next = || heard.recv_timeout(Duration::from_secs(5)).unwrap();
    let w = apex(&sock, &["new"], b"one\ntwo\nthree\n");
    let w = w.trim();
    // nothing selected, nothing on stdin: what was there stays
    apex(&sock, &["snarf"], b"first");
    assert_eq!(next(), Heard::Text("first".into()));
    assert!(refused(&sock, &["snarf"], b"").contains("nothing to snarf"));
    apex(&sock, &["sel", w, "0", "0"], b"");
    assert!(refused(&sock, &["snarf", w], b"").contains("nothing is selected"));
    assert_eq!(apex(&sock, &["paste", "-snarf"], b""), "first");
    // a selection; what a reference names, added
    apex(&sock, &["sel", w, "0", "3"], b"");
    apex(&sock, &["snarf", w], b"");
    assert_eq!(next(), Heard::Text("one".into()));
    apex(&sock, &["snarf", "-a", &format!("{w}:2")], b"");
    assert_eq!(next(), Heard::Text("onetwo\n".into()));
    // a reference, which reads back as what it names
    apex(&sock, &["snarf", "-ref", &format!("{w}:2,3")], b"");
    let Heard::Text(r) = next() else { panic!() };
    assert_eq!(apex(&sock, &["text", "read", &r], b""), "two\nthree\n", "{r}");
    // an image is the clipboard's alone
    apex(&sock, &["snarf"], PNG);
    assert_eq!(next(), Heard::Image("image/png".into(), PNG.to_vec()));
    assert_eq!(apex(&sock, &["paste", "-snarf"], b""), r);
    assert!(refused(&sock, &["snarf", "-a"], PNG).contains("not added to text"));
}
