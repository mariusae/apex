//! A pty and the shell on it, as alacritty's `tty` module did it: a
//! pseudoterminal, a child in its own session with the slave for its
//! controlling terminal, and the master read and written here.
//!
//! Ghostty's VT library parses the stream and keeps the screen, but it
//! opens no pty and starts no program (it makes no threads at all), so
//! this is apex's.

use std::collections::HashMap;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// A shell on a pty: the master to read and write, and the child.
pub struct Pty {
    master: OwnedFd,
    child: Child,
    /// Set once the child has been waited for; its status is kept.
    exited: Option<i32>,
}

/// How long a shell hung up has to go before it is killed.
const HANGUP_GRACE: std::time::Duration = std::time::Duration::from_millis(500);

/// How long one killed is waited for to be gone.
const KILLED_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

/// What to run, where, and with what in the environment.
pub struct Options {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub dir: PathBuf,
    pub env: HashMap<String, String>,
}

impl Pty {
    /// A pty of `cols` by `rows` with the program running on it.
    pub fn spawn(opts: &Options, cols: u16, rows: u16) -> io::Result<Pty> {
        notify_ready();
        let pty = rustix_openpty::openpty(None, None)?;
        let (master, slave) = (pty.controller, pty.user);
        // the reader never blocks: the loop polls and drains
        set_nonblocking(&master)?;
        set_size(&master, cols, rows)?;

        let mut cmd = Command::new(&opts.program);
        cmd.args(&opts.args)
            .current_dir(&opts.dir)
            .stdin(Stdio::from(slave.try_clone()?))
            .stdout(Stdio::from(slave.try_clone()?))
            .stderr(Stdio::from(slave.try_clone()?))
            // apex is not its child's terminal: what the shell inherits
            // about a terminal is the pty's, and nothing of ours
            .env_remove("XDG_ACTIVATION_TOKEN")
            .env_remove("DESKTOP_STARTUP_ID")
            // the daemon's mark, not theirs (`agent`)
            .env_remove(crate::agent::BRIDGED);
        for (k, v) in &opts.env {
            cmd.env(k, v);
        }
        let slave_fd = slave.as_raw_fd();
        // SAFETY: after fork, in the child, before exec: only these calls,
        // none of which allocate or touch our state.
        unsafe {
            cmd.pre_exec(move || {
                // its own session, with the slave as its controlling
                // terminal, so job control and ^C reach it and not us
                if libc::setsid() < 0 {
                    return Err(io::Error::last_os_error());
                }
                if libc::ioctl(slave_fd, libc::TIOCSCTTY as _, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
                // the signals a shell expects to handle itself
                libc::signal(libc::SIGCHLD, libc::SIG_DFL);
                libc::signal(libc::SIGHUP, libc::SIG_DFL);
                libc::signal(libc::SIGINT, libc::SIG_DFL);
                libc::signal(libc::SIGQUIT, libc::SIG_DFL);
                libc::signal(libc::SIGTERM, libc::SIG_DFL);
                libc::signal(libc::SIGPIPE, libc::SIG_DFL);
                Ok(())
            });
        }
        let child = cmd.spawn()?;
        drop(slave); // the child holds it now; ours would keep it open
        Ok(Pty { master, child, exited: None })
    }

    pub fn fd(&self) -> i32 {
        self.master.as_raw_fd()
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Bytes from the program; `Ok(0)` at end of file.
    pub fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        // SAFETY: a read of `buf.len()` into `buf`.
        let n = unsafe { libc::read(self.fd(), buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(n as usize)
    }

    /// Bytes to the program; as much as the pty took.
    pub fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        // SAFETY: a write of `buf.len()` from `buf`.
        let n = unsafe { libc::write(self.fd(), buf.as_ptr() as *const libc::c_void, buf.len()) };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(n as usize)
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        let _ = set_size(&self.master, cols, rows);
    }

    /// The child's status, once it has ended.
    pub fn exit(&mut self) -> Option<i32> {
        if self.exited.is_none() {
            if let Ok(Some(status)) = self.child.try_wait() {
                // killed by a signal: 128 and its number, as a shell says
                use std::os::unix::process::ExitStatusExt;
                self.exited = Some(status.code().unwrap_or_else(|| 128 + status.signal().unwrap_or(0)));
            }
        }
        self.exited
    }

    /// Hang up: the shell sees its terminal go, as closing a window does,
    /// and has a moment to act on it (its history written, its jobs hung
    /// up in their turn); one that has not gone by then is killed. The
    /// wait is the terminal's own thread's (`EventLoop::run`), no one
    /// else's.
    pub fn hangup(&mut self) {
        if self.exit().is_some() {
            return;
        }
        // the shell leads a session of its own (`spawn`), so its pid
        // names its group: what it runs in the foreground hears it too
        let group = -(self.child.id() as i32);
        // SAFETY: a signal to the group of a child not yet waited for
        // (so the pid is still its own).
        unsafe {
            libc::kill(group, libc::SIGHUP);
            // (stopped, it would not hear it)
            libc::kill(group, libc::SIGCONT);
        }
        let deadline = std::time::Instant::now() + HANGUP_GRACE;
        while std::time::Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_)) | Err(_)) {
                self.exited = Some(0);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // SAFETY: as above.
        unsafe {
            libc::kill(group, libc::SIGKILL);
        }
        let _ = self.child.kill();
        // (what it last wrote read, for no one: macOS keeps a process
        // from being gone while its terminal holds what it wrote, and
        // this is who reads that. A shell says "Killed" of what it ran)
        let deadline = std::time::Instant::now() + KILLED_GRACE;
        while matches!(self.child.try_wait(), Ok(None)) && std::time::Instant::now() < deadline {
            // (no more than so much at a time: something it left behind may
            // be writing still)
            for _ in 0..64 {
                if !matches!(self.read(&mut [0; 4096]), Ok(n) if n > 0) {
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        self.exited = Some(0);
    }
}

/// macOS's notification library, set up in this process before any
/// fork for a shell. The child of a fork sets it up again (its atfork
/// handler), and when another thread was half way through setting it up
/// at the moment of the fork, the child finds that half-done and is
/// killed (SIGKILL, before exec): a shell that "exits" at once, signal 9,
/// with nothing on its screen -- threads forking together (restored
/// terminals, the tests) met it. Set up here first, it is done, never
/// half done, whenever a fork comes.
#[cfg(target_os = "macos")]
pub fn notify_ready() {
    extern "C" {
        fn notify_register_check(name: *const std::os::raw::c_char, token: *mut i32) -> u32;
        fn notify_cancel(token: i32) -> u32;
    }
    static READY: std::sync::Once = std::sync::Once::new();
    READY.call_once(|| {
        let mut token = 0;
        // SAFETY: a registration with a static name, then its cancel.
        unsafe {
            if notify_register_check(c"org.apex.pty".as_ptr(), &mut token) == 0 {
                notify_cancel(token);
            }
        }
    });
}

#[cfg(not(target_os = "macos"))]
pub fn notify_ready() {}

fn set_nonblocking(fd: &OwnedFd) -> io::Result<()> {
    // SAFETY: plain fcntl on a file descriptor we own.
    let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL, 0) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: as above.
    if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The window size the program reads (`TIOCGWINSZ`), pixels included so
/// that a program asking gets the cell size apex draws with.
fn set_size(fd: &OwnedFd, cols: u16, rows: u16) -> io::Result<()> {
    let size = libc::winsize { ws_row: rows, ws_col: cols, ws_xpixel: cols * 8, ws_ypixel: rows * 16 };
    // SAFETY: TIOCSWINSZ takes a winsize, which is what is passed.
    if unsafe { libc::ioctl(fd.as_raw_fd(), libc::TIOCSWINSZ as _, &size) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// What every program on a pty of ours is told, as alacritty's
/// `tty::setup_env` does: the terminal apex draws.
pub fn setup_env() {
    std::env::set_var("TERM", "xterm-256color");
    std::env::set_var("COLORTERM", "truecolor");
    std::env::set_var("TERM_PROGRAM", "apex");
    std::env::set_var("TERM_FEATURES", "T3UBCwHP");
}

/// Where a program's `$SHELL` is, or a plain one.
pub fn shell_path(shell: Option<&str>) -> PathBuf {
    match shell.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => PathBuf::from(s),
        None => match std::env::var_os("SHELL") {
            Some(s) if !s.is_empty() => PathBuf::from(s),
            _ => PathBuf::from("/bin/sh"),
        },
    }
}

/// The name a window takes from the program it runs.
pub fn program_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hangup_is_a_hangup_and_the_shell_can_act_on_it() {
        let dir = std::env::temp_dir().join(format!("apex-pty-hup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let script = "trap 'echo hup > heard; exit 0' HUP; echo > ready; while :; do sleep 0.05; done";
        let opts = Options { program: "/bin/sh".into(), args: vec!["-c".into(), script.into()], dir: dir.clone(), env: HashMap::new() };
        let mut pty = Pty::spawn(&opts, 80, 24).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !dir.join("ready").exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(dir.join("ready").exists(), "the shell never started");
        pty.hangup();
        assert_eq!(std::fs::read_to_string(dir.join("heard")).unwrap_or_default(), "hup\n");
        // and one that will not hear is killed all the same
        let script = "trap '' HUP; echo > deaf; while :; do sleep 0.05; done";
        let opts = Options { program: "/bin/sh".into(), args: vec!["-c".into(), script.into()], dir: dir.clone(), env: HashMap::new() };
        let mut pty = Pty::spawn(&opts, 80, 24).unwrap();
        while !dir.join("deaf").exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let pid = pty.pid() as i32;
        pty.hangup();
        // SAFETY: asks whether the process is there.
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A shell killed with output no one has read goes all the same.
    #[test]
    fn one_that_is_still_writing_when_it_is_killed_is_gone() {
        let dir = std::env::temp_dir();
        let script = "trap '' HUP; while :; do echo still here; done";
        let opts = Options { program: "/bin/sh".into(), args: vec!["-c".into(), script.into()], dir, env: HashMap::new() };
        let mut pty = Pty::spawn(&opts, 80, 24).unwrap();
        // (its terminal full, and it waiting to write more)
        std::thread::sleep(std::time::Duration::from_millis(500));
        let pid = pty.pid() as i32;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            pty.hangup();
            let _ = tx.send(());
        });
        rx.recv_timeout(std::time::Duration::from_secs(20)).expect("hung up, and never done with");
        // SAFETY: asks whether the process is there.
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    }
}
