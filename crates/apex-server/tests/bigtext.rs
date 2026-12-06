//! A large text over its chunks, end to end (DESIGN.md "Bytes", "A
//! large text over its chunks"): a daemon of its own process reads the
//! file and sends its chunks' names; a client has a chunk only when
//! something reads it, and edits, puts and follows the file without the
//! rest.

use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use apex_core::*;
use apex_server::proto::ClientMsg;
use apex_server::remote::Remote;

/// Pump messages until `done` or the deadline.
fn wait(r: &mut Remote, mut done: impl FnMut(&Remote) -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if done(r) {
            return true;
        }
        match r.step(Duration::from_millis(20)) {
            Ok(_) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => break,
        }
    }
    done(r)
}

/// The daemon, ended with the test.
struct Daemon(Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Numbered lines of words, about `n` bytes.
fn text(n: usize) -> String {
    let mut s = String::new();
    let mut x = 3u64;
    let mut i = 0;
    while s.len() < n {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        s.push_str(&format!("line {i}: {:x} söme wörds{}\n", x >> 20, " and more".repeat((x >> 60) as usize)));
        i += 1;
    }
    s
}

#[test]
fn a_large_text_is_had_a_chunk_at_a_time_edited_put_and_followed() {
    let dir = std::env::temp_dir().join(format!("apex-bigtext-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("home")).unwrap();
    // (this process's store of chunks is under its home: not the user's)
    unsafe { std::env::set_var("HOME", dir.join("home")) };
    let path = dir.join("big.txt");
    let mut want = text(6 << 20);
    std::fs::write(&path, &want).unwrap();
    let sock: PathBuf = dir.join("d.sock");
    let _d = Daemon(Command::new(env!("CARGO_BIN_EXE_apexd")).args(["--socket", &sock.to_string_lossy(), "--session", "main"]).env("HOME", dir.join("home")).spawn().unwrap());
    let deadline = Instant::now() + Duration::from_secs(10);
    while !sock.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut c = Remote::connect(&sock, "main", "ui").unwrap();
    let col = c.node.state.layout.cols[0].id;
    c.send(&ClientMsg::OpenFile { col, ctx: ExecCtx::Top, name: path.to_string_lossy().to_string() });
    assert!(wait(&mut c, |r| r.node.state.windows.len() == 1));
    let w = *c.node.state.windows.keys().next().unwrap();
    let b = c.node.view_buffer(ViewId::Body(w)).unwrap();
    let buf = |c: &Remote| c.node.state.buffer(b).unwrap().clone();

    // here: its length and lines, its version and so clean, and none of it
    let t = buf(&c).text;
    assert!(!t.is_here());
    assert_eq!((t.len(), t.line_count()), (want.chars().count(), want.lines().count() + 1));
    assert!(!buf(&c).dirty());
    assert!(!buf(&c).text.is_here());
    // a line read, from the host
    let n = t.line_count() / 2;
    assert_eq!(t.line(n), want.lines().nth(n).unwrap());
    assert!(!buf(&c).text.is_here(), "a line read had the whole text");

    // typed in where it was read, and put: the file is the text
    let at = t.line_start(n);
    let v = ViewId::Body(w);
    c.node.select(&mut c.log, v, at, at).unwrap();
    c.node.insert(&mut c.log, v, "mine ").unwrap();
    c.flush();
    assert!(buf(&c).dirty());
    let byte = want.char_indices().nth(at).unwrap().0;
    want.insert_str(byte, "mine ");
    c.node.exec(&mut c.log, ExecCtx::Window(w), "Put").unwrap();
    c.flush();
    assert!(wait(&mut c, |r| !r.node.state.buffer(b).unwrap().dirty()));
    let got = std::fs::read_to_string(&path).unwrap();
    if got != want {
        let i = got.bytes().zip(want.bytes()).position(|(a, b)| a != b).unwrap_or(got.len().min(want.len()));
        panic!("the file put is not the text: {} vs {} bytes, first differs at {i}: {:?} vs {:?}", got.len(), want.len(), &got[i.saturating_sub(40)..(i + 80).min(got.len())], &want[i.saturating_sub(40)..(i + 80).min(want.len())]);
    }
    assert!(!buf(&c).text.is_here(), "a Put had the whole text");

    // the file changed near its start: the text follows, by the chunks
    // that changed
    let byte = want.find("line 10:").unwrap();
    want.insert_str(byte, "theirs ");
    std::fs::write(&path, &want).unwrap();
    assert!(wait(&mut c, |r| r.node.state.buffer(b).unwrap().text.line(10).starts_with("theirs ")), "{:?}", buf(&c).text.line(10));
    let t = buf(&c).text;
    assert!(!t.is_here(), "following the file had the whole text");
    assert!(!buf(&c).dirty());
    assert!(t.to_string() == want, "the text followed is not the file");
    let _ = std::fs::remove_dir_all(&dir);
}
