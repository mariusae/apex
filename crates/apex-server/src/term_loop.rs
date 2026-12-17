//! The pty event loop: the bytes a program writes, read and given to
//! the terminal, with acme's `win` label scan in front of it, and the
//! keys and answers written back.
//!
//! plan9port's `win` watches its shell's output for `ESC ] ; label BEL`
//! (what its `label` and `awd` commands emit) and names the window after
//! it; we also take OSC 7, the working-directory report shells commonly
//! emit. Neither is for the parser, so they are cut out of the stream
//! here, before it sees them.

use std::io;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use ghostty_vt_sys::{Erase, Event as VtEvent, Progress, Terminal};

use crate::pty::Pty;

/// Read from the pty at once.
const READ_BUFFER_SIZE: usize = 0x10_000;
/// An unterminated OSC longer than this is not a label: it goes through.
const MAX_LABEL: usize = 4096;
/// The longest erasing of the screen, `CSI ? 2 J` and a few noughts.
const MAX_ERASE: usize = 8;

/// What the scan cut out of the shell's output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Label {
    /// `ESC ] ; text BEL`: the window's name (acme's win).
    Name(String),
    /// OSC 7: the shell's working directory, a `file://` URL or a path.
    Cwd(String),
    /// OSC 133 (a semantic prompt): `A` a prompt begins, `B` the command
    /// line begins, `C` its output begins (with the command line, when
    /// the shell says it), `D` it ended, with its status.
    Mark(u8, Option<i32>, Option<String>),
    /// OSC 7501 (the Program Status Protocol): a report's body, or `?`.
    Status(Vec<u8>),
    /// RIS (`ESC c`), a full reset: what the programs said goes with it.
    Reset,
    /// ED (`CSI J`) is next: the screen erased, or a part of it.
    Erase(Erase),
}

/// `%XX` escapes decoded (a malformed one left as it is).
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// Cut labels out of `new` (with what an earlier call held back in
/// `carry`): the bytes for the parser, and the labels found. An OSC that
/// has not ended yet is held back, so a label split across reads is still
/// one label.
pub fn scan(carry: &mut Vec<u8>, new: &[u8]) -> (Vec<u8>, Vec<(usize, Label)>) {
    let mut data = std::mem::take(carry);
    data.extend_from_slice(new);
    let mut out = Vec::with_capacity(data.len());
    let mut labels = Vec::new();
    let mut i = 0;
    while i < data.len() {
        if data[i] != 0x1b {
            out.push(data[i]);
            i += 1;
            continue;
        }
        if i + 1 == data.len() {
            carry.push(0x1b); // a lone ESC: the rest is still to come
            break;
        }
        if data[i + 1] == b'c' {
            // a full reset: noted, and the terminal resets as ever
            labels.push((out.len(), Label::Reset));
            out.extend_from_slice(&data[i..i + 2]);
            i += 2;
            continue;
        }
        if data[i + 1] == b'[' {
            // an erasing of the screen: noted, and the terminal erases as
            // ever (`?`: what is not protected)
            let n = data[i + 2..].iter().take(MAX_ERASE).take_while(|c| c.is_ascii_digit() || **c == b'?').count();
            match data.get(i + 2 + n) {
                None => {
                    carry.extend_from_slice(&data[i..]); // the rest is to come
                    break;
                }
                Some(b'J') => {
                    let said = &data[i + 2..i + 2 + n];
                    let said = said.strip_prefix(b"?").unwrap_or(said);
                    let how = match std::str::from_utf8(said).ok().filter(|s| !s.is_empty()).map_or(Ok(0), str::parse::<u32>) {
                        Ok(0) => Some(Erase::Below),
                        Ok(1) => Some(Erase::Above),
                        Ok(2) => Some(Erase::All),
                        _ => None, // 3: the history, whose rows the terminal says are gone
                    };
                    labels.extend(how.map(|how| (out.len(), Label::Erase(how))));
                }
                Some(_) => {}
            }
        }
        if data[i + 1] != b']' {
            out.push(data[i]);
            i += 1;
            continue;
        }
        // an OSC: it ends at BEL or ESC \ (an ESC before anything else aborts it)
        let start = i + 2;
        let mut j = start;
        let mut end = None; // (body end, next byte)
        let mut aborted = false;
        while j < data.len() {
            match data[j] {
                7 => {
                    end = Some((j, j + 1));
                    break;
                }
                0x1b if j + 1 == data.len() => break, // unterminated so far
                0x1b if data[j + 1] == b'\\' => {
                    end = Some((j, j + 2));
                    break;
                }
                0x1b => {
                    aborted = true;
                    break;
                }
                _ => j += 1,
            }
        }
        match end {
            Some((body_end, next)) => {
                let body = &data[start..body_end];
                let lossy = |b: &[u8]| String::from_utf8_lossy(b).to_string();
                // each label where it fell in what the parser is given
                if let Some(t) = body.strip_prefix(b";") {
                    labels.push((out.len(), Label::Name(lossy(t))));
                } else if let Some(t) = body.strip_prefix(b"7;") {
                    labels.push((out.len(), Label::Cwd(lossy(t))));
                } else if let Some(t) = body.strip_prefix(b"7501;") {
                    labels.push((out.len(), Label::Status(t.to_vec())));
                } else if let Some(t) = body.strip_prefix(b"133;") {
                    let mut parts = t.split(|&c| c == b';');
                    let kind = parts.next().and_then(|k| k.first().copied()).unwrap_or(0);
                    let rest: Vec<&[u8]> = parts.collect();
                    let exit = rest.first().and_then(|e| std::str::from_utf8(e).ok()).and_then(|e| e.trim().parse().ok());
                    // `C`'s command line: `cmdline_url=` (percent-encoded,
                    // fish's and ghostty's), else `cmdline=` as it is --
                    // the rest of the mark, its semicolons too (rc's
                    // `rcmain` says it so: `echo a; echo b`)
                    let cmd = rest.iter().enumerate().find_map(|(i, p)| {
                        let p = lossy(p);
                        if let Some(u) = p.strip_prefix("cmdline_url=") {
                            Some(percent_decode(u))
                        } else {
                            p.strip_prefix("cmdline=").map(|_| {
                                let all = lossy(&rest[i..].join(&b';'));
                                all["cmdline=".len()..].to_string()
                            })
                        }
                    });
                    labels.push((out.len(), Label::Mark(kind, exit, cmd)));
                } else {
                    out.extend_from_slice(&data[i..next]);
                }
                i = next;
            }
            None if !aborted && data.len() - i <= MAX_LABEL => {
                carry.extend_from_slice(&data[i..]);
                break;
            }
            None => {
                out.extend_from_slice(&data[i..j]);
                i = j;
            }
        }
    }
    (out, labels)
}

/// What the loop is told to do.
#[derive(Debug)]
pub enum Msg {
    /// Bytes for the program.
    Input(Vec<u8>),
    /// The window is a different size.
    Resize { cols: u16, rows: u16 },
    /// Stop the loop (the terminal is closing).
    Shutdown,
}

/// What the loop reports: the labels the scan took, what the program
/// asked for, and the end of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Report {
    Label(Label),
    /// A prompt mark (OSC 133), the place the cursor was at then
    /// (`Terminal::track`), the status a `D` gave, and the command line a
    /// `C` gave.
    Mark(u8, u64, Option<i32>, Option<String>),
    /// OSC 133;B: the prompt ended and what is typed begins, at this
    /// place.
    Input(u64),
    /// The program erased the screen, or a part of it, and these places
    /// were in it (`Terminal::erase`).
    Erased(Vec<u64>),
    /// The title (OSC 0, OSC 2).
    Title(String),
    /// OSC 52: text for the snarf buffer.
    Clipboard(String),
    Bell,
    /// OSC 9;4: how the program's work goes, and how far along when it
    /// says.
    Progress(Progress, Option<u8>),
    /// OSC 7577: a program resume report's body, not yet believed.
    Resume(String),
    /// The screen changed: what is drawn is behind it.
    Wakeup,
    /// The program ended.
    Exit(i32),
}

/// What a program wrote, as `scan` left it, given to the terminal: what
/// it did there (None if the terminal is no more).
///
/// The bytes go in up to each prompt mark, so its place is the cursor's
/// there and then, and up to each erasing, for what it is about to take.
/// What the program asked is answered in `answers` in the order it
/// asked: the Program Status query's before the terminal's own (a DA
/// asked after it says, by coming first, that there is none).
pub fn feed(terminal: &Mutex<Terminal>, bytes: &[u8], labels: Vec<(usize, Label)>, answers: &mut Vec<u8>, report: &mut dyn FnMut(Report)) -> Option<Vec<VtEvent>> {
    let mut events = Vec::new();
    let mut fed = 0;
    let mut upto = |at: usize, events: &mut Vec<VtEvent>| {
        let mut t = terminal.lock().ok()?;
        t.write(&bytes[fed..at]);
        events.extend(t.events());
        fed = at;
        Some(t)
    };
    for (at, l) in labels {
        match l {
            Label::Status(body) if apex_core::status::is_query(&body) => answers.extend_from_slice(b"\x1b]7501;?\x1b\\"),
            Label::Mark(kind, exit, cmd) => {
                let place = upto(at, &mut events)?.track();
                // `B`, the prompt's end: where what is typed begins
                report(if kind == b'B' { Report::Input(place) } else { Report::Mark(kind, place, exit, cmd) });
            }
            Label::Erase(how) => {
                let gone = upto(at, &mut events)?.erase(how);
                if !gone.is_empty() {
                    report(Report::Erased(gone));
                }
            }
            l => report(Report::Label(l)),
        }
    }
    drop(upto(bytes.len(), &mut events)?);
    Some(events)
}

/// Sends to a loop, and wakes it from its wait.
#[derive(Clone)]
pub struct Notifier(pub Sender<Msg>, Arc<Waker>);

impl Notifier {
    pub fn send(&self, msg: Msg) {
        if self.0.send(msg).is_ok() {
            self.1.wake();
        }
    }

    pub fn notify(&self, bytes: Vec<u8>) {
        self.send(Msg::Input(bytes));
    }
}

/// A pipe the loop waits on beside the pty, so a message interrupts the
/// wait (the pty itself may be silent for hours).
struct Waker {
    read: i32,
    write: i32,
}

impl Waker {
    fn new() -> io::Result<Waker> {
        let mut fds = [0i32; 2];
        // SAFETY: pipe fills two descriptors.
        if unsafe { libc::pipe(fds.as_mut_ptr()) } < 0 {
            return Err(io::Error::last_os_error());
        }
        for fd in fds {
            // SAFETY: plain fcntl on our own descriptors.
            unsafe {
                let flags = libc::fcntl(fd, libc::F_GETFL, 0);
                libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
            }
        }
        Ok(Waker { read: fds[0], write: fds[1] })
    }

    fn wake(&self) {
        // SAFETY: one byte into the pipe; a full pipe is a wake already sent.
        unsafe { libc::write(self.write, [1u8].as_ptr() as *const libc::c_void, 1) };
    }

    fn drain(&self) {
        let mut buf = [0u8; 64];
        // SAFETY: a read into our own buffer, non-blocking.
        while unsafe { libc::read(self.read, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) } > 0 {}
    }
}

impl Drop for Waker {
    fn drop(&mut self) {
        // SAFETY: ours to close, once.
        unsafe {
            libc::close(self.read);
            libc::close(self.write);
        }
    }
}

/// The pty, the terminal it feeds, and whoever hears about it.
pub struct EventLoop {
    pty: Pty,
    terminal: Arc<Mutex<Terminal>>,
    rx: Receiver<Msg>,
    tx: Sender<Msg>,
    waker: Arc<Waker>,
    report: Box<dyn FnMut(Report) + Send>,
    carry: Vec<u8>,
}

impl EventLoop {
    pub fn new(terminal: Arc<Mutex<Terminal>>, pty: Pty, report: Box<dyn FnMut(Report) + Send>) -> io::Result<EventLoop> {
        let (tx, rx) = mpsc::channel();
        Ok(EventLoop { pty, terminal, rx, tx, waker: Arc::new(Waker::new()?), report, carry: Vec::new() })
    }

    pub fn channel(&self) -> Notifier {
        Notifier(self.tx.clone(), self.waker.clone())
    }

    pub fn spawn(mut self) -> JoinHandle<()> {
        std::thread::Builder::new().name("pty".into()).spawn(move || self.run()).expect("the pty thread")
    }

    fn run(&mut self) {
        let mut buf = vec![0u8; READ_BUFFER_SIZE];
        let mut pending: Vec<u8> = Vec::new();
        loop {
            if !self.messages(&mut pending) {
                self.pty.hangup();
                return;
            }
            self.flush(&mut pending);
            let mut fds = [
                libc::pollfd { fd: self.pty.fd(), events: libc::POLLIN | if pending.is_empty() { 0 } else { libc::POLLOUT }, revents: 0 },
                libc::pollfd { fd: self.waker.read, events: libc::POLLIN, revents: 0 },
            ];
            // SAFETY: two descriptors of ours, waited on until one is ready.
            let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, 1000) };
            if n < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
            if fds[1].revents != 0 {
                self.waker.drain();
            }
            if fds[0].revents & (libc::POLLIN | libc::POLLHUP) != 0 && !self.read(&mut buf) {
                break;
            }
            // the program ended: say so, once what it last wrote is read
            if let Some(status) = self.pty.exit() {
                let mut buf2 = vec![0u8; READ_BUFFER_SIZE];
                let _ = self.read(&mut buf2);
                (self.report)(Report::Exit(status));
                return;
            }
        }
        (self.report)(Report::Exit(0));
    }

    /// What was asked of the loop; false once it is to stop.
    fn messages(&mut self, pending: &mut Vec<u8>) -> bool {
        loop {
            match self.rx.try_recv() {
                Ok(Msg::Input(bytes)) => pending.extend_from_slice(&bytes),
                Ok(Msg::Resize { cols, rows }) => {
                    self.pty.resize(cols, rows);
                    if let Ok(mut t) = self.terminal.lock() {
                        t.resize(cols, rows);
                    }
                    (self.report)(Report::Wakeup);
                }
                Ok(Msg::Shutdown) => return false,
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => return false,
            }
        }
    }

    /// As much of what is waiting as the pty takes.
    fn flush(&mut self, pending: &mut Vec<u8>) {
        while !pending.is_empty() {
            match self.pty.write(pending) {
                Ok(0) => return,
                Ok(n) => {
                    pending.drain(..n);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::Interrupted => return,
                Err(_) => {
                    pending.clear();
                    return;
                }
            }
        }
    }

    /// Everything the program has written: the labels out of it, the rest
    /// to the terminal, and what it asked for answered.
    fn read(&mut self, buf: &mut [u8]) -> bool {
        let mut any = false;
        loop {
            let got = match self.pty.read(buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::Interrupted => break,
                Err(_) => return false,
            };
            any = true;
            let (bytes, labels) = scan(&mut self.carry, &buf[..got]);
            let mut answers: Vec<u8> = Vec::new();
            let Some(events) = feed(&self.terminal, &bytes, labels, &mut answers, &mut self.report) else { return false };
            for e in events {
                match e {
                    VtEvent::WritePty(b) => answers.extend_from_slice(&b),
                    VtEvent::Title(t) => (self.report)(Report::Title(t)),
                    VtEvent::Clipboard(t) => (self.report)(Report::Clipboard(t)),
                    VtEvent::Bell => (self.report)(Report::Bell),
                    VtEvent::Progress(p, at) => (self.report)(Report::Progress(p, at)),
                    VtEvent::Resume(body) => (self.report)(Report::Resume(body)),
                }
            }
            if !answers.is_empty() {
                self.flush(&mut answers);
            }
            if got < buf.len() {
                break;
            }
        }
        if any {
            (self.report)(Report::Wakeup);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(chunks: &[&[u8]]) -> (Vec<u8>, Vec<Label>) {
        let mut carry = Vec::new();
        let mut out = Vec::new();
        let mut labels = Vec::new();
        for c in chunks {
            let (o, l) = scan(&mut carry, c);
            out.extend(o);
            labels.extend(l.into_iter().map(|(_, l)| l));
        }
        out.extend(carry);
        (out, labels)
    }

    #[test]
    fn a_commands_mark_says_its_command_line() {
        let (_, labels) = run(&[b"\x1b]133;C;cmdline_url=make%20test%3B%20ls\x07out"]);
        assert_eq!(labels, vec![Label::Mark(b'C', None, Some("make test; ls".into()))]);
        let (_, labels) = run(&[b"\x1b]133;D;2\x07"]);
        assert_eq!(labels, vec![Label::Mark(b'D', Some(2), None)]);
        // as it is, semicolons and all
        let (_, labels) = run(&[b"\x1b]133;C;cmdline=echo a; echo b\x07"]);
        assert_eq!(labels, vec![Label::Mark(b'C', None, Some("echo a; echo b".into()))]);
        let (_, labels) = run(&[b"\x1b]133;C\x07"]);
        assert_eq!(labels, vec![Label::Mark(b'C', None, None)]);
        assert_eq!(percent_decode("a%2"), "a%2");
    }

    #[test]
    fn labels_leave_the_stream() {
        let (out, labels) = run(&[b"hi \x1b];/tmp/-x\x07there"]);
        assert_eq!(out, b"hi there");
        assert_eq!(labels, vec![Label::Name("/tmp/-x".into())]);
        let (out, labels) = run(&[b"\x1b]7;file://h/tmp\x1b\\ok"]);
        assert_eq!(out, b"ok");
        assert_eq!(labels, vec![Label::Cwd("file://h/tmp".into())]);
    }

    #[test]
    fn other_sequences_pass_through() {
        let (out, labels) = run(&[b"\x1b]2;title\x07\x1b[31mred\x1b[0m\x1b"]);
        assert_eq!(out, b"\x1b]2;title\x07\x1b[31mred\x1b[0m\x1b");
        assert!(labels.is_empty());
    }

    #[test]
    fn program_status_leaves_the_stream_and_a_reset_is_noted() {
        // OSC 7501 is the terminal's to read, the query too; RIS goes on to
        // the terminal, and is noted
        let (out, labels) = run(&[b"a\x1b]7501;state=working\x1b\\b\x1b]750", b"1;?\x07c\x1bcd"]);
        assert_eq!(out, b"abc\x1bcd");
        assert_eq!(labels, vec![Label::Status(b"state=working".to_vec()), Label::Status(b"?".to_vec()), Label::Reset]);
    }

    #[test]
    fn a_label_split_across_reads_is_one_label() {
        let (out, labels) = run(&[b"a\x1b];/tmp", b"/-x", b"\x07b"]);
        assert_eq!(out, b"ab");
        assert_eq!(labels, vec![Label::Name("/tmp/-x".into())]);
        // an ESC that aborts the sequence lets everything through
        let (out, labels) = run(&[b"\x1b];oops\x1b[0m"]);
        assert_eq!(out, b"\x1b];oops\x1b[0m");
        assert!(labels.is_empty());
    }

    #[test]
    fn an_erasing_of_the_screen_is_noted_and_goes_on_to_the_terminal() {
        let (out, labels) = run(&[b"\x1b[H\x1b[2J\x1b[3Ja\x1b[Jb\x1b[1J\x1b[?0J\x1b[2K"]);
        assert_eq!(out, b"\x1b[H\x1b[2J\x1b[3Ja\x1b[Jb\x1b[1J\x1b[?0J\x1b[2K");
        assert_eq!(labels, [Erase::All, Erase::Below, Erase::Above, Erase::Below].map(Label::Erase));
        // split anywhere
        for at in 1..4 {
            let s = b"\x1b[2Jx";
            let (out, labels) = run(&[&s[..at], &s[at..]]);
            assert_eq!((out, labels), (s.to_vec(), vec![Label::Erase(Erase::All)]), "{at}");
        }
        // where it fell: before its bytes
        assert_eq!(scan(&mut Vec::new(), b"ab\x1b[2Jc").1, [(2, Label::Erase(Erase::All))]);
    }
}
