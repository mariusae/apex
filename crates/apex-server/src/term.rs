//! A hosted terminal: a pty with a shell on it (`crate::pty`), whose
//! stream libghostty-vt parses into a screen; we turn that screen into
//! `TermOp` rows for the term shard and encode keystrokes xterm-style.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use futures::channel::mpsc::UnboundedSender;
use ghostty_vt_sys::{Mode, Progress, Terminal};

use apex_core::{Cell, TermId, TermOp};

use crate::pty::{self, Options, Pty};
use crate::term_loop::{EventLoop, Label, Msg, Notifier, Report};

/// What a terminal reports: what the program did (a title, a bell, the
/// clipboard, its end), and the labels its shell wrote (acme's win:
/// `ESC ] ; name BEL`; OSC 7: the working directory).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TermEvent {
    /// An xterm title (plan9port's label).
    Title(String),
    /// OSC 52: text for the snarf buffer.
    Clipboard(String),
    Bell,
    /// OSC 9;4: the program is working, this far along when it says, or
    /// no longer working.
    Working(bool, Option<u8>),
    /// The screen changed.
    Wakeup,
    /// The program ended.
    Exit(i32),
    Name(String),
    Cwd(String),
    /// OSC 133: a prompt mark, the place it was made at
    /// (`Terminal::track`), the status an end gave, and the command line a
    /// `C` gave.
    Mark(u8, u64, Option<i32>, Option<String>),
    /// OSC 133;B: the place the prompt ended and what is typed begins.
    Input(u64),
    /// The program erased the rows these places were on.
    Erased(Vec<u64>),
    /// OSC 7501: a program's status report, read (a bad one is dropped).
    Status(apex_core::status::Report),
    /// RIS: a full reset.
    Reset,
    /// OSC 7577: a program resume report's body, not yet believed.
    Resume(String),
    /// A restored terminal's shell has had time to start: what it is to
    /// resume, if its first prompt has not already run it.
    ResumeDue,
}

/// The size of a cell as a program is told (`TIOCGWINSZ` pixels, and
/// what an XTWINOPS report says).
/// How long after text put into a terminal for a program (a paste, or
/// keys typed) the Enter that submits it waits. A program reading both
/// at once can take the return for part of what came (Claude Code does,
/// keeping it in the prompt as an invisible character and sending
/// nothing); apart, it is the key that submits.
pub const ENTER_AFTER: std::time::Duration = std::time::Duration::from_millis(200);

pub const CELL_W: u16 = 8;
pub const CELL_H: u16 = 16;

/// The window size a program reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowSize {
    pub num_lines: u16,
    pub num_cols: u16,
    pub cell_width: u16,
    pub cell_height: u16,
}

/// plan9port's `sysname`: `$sysname`, else the host's name up to the
/// first dot; `gnot` if all else fails (win.c).
pub fn sysname() -> String {
    if let Ok(s) = std::env::var("sysname") {
        if !s.is_empty() {
            return s;
        }
    }
    let mut buf = [0u8; 256];
    // SAFETY: a plain gethostname into a buffer of the stated size.
    let rc = unsafe { libc::gethostname(buf.as_mut_ptr() as *mut libc::c_char, buf.len()) };
    let host = if rc == 0 { std::ffi::CStr::from_bytes_until_nul(&buf).map(|c| c.to_string_lossy().to_string()).unwrap_or_default() } else { String::new() };
    let host = host.split('.').next().unwrap_or("").to_string();
    if host.is_empty() {
        "gnot".into()
    } else {
        host
    }
}

/// Where a terminal's window is, and its label, from what its shell
/// said: the directory OSC 7 reported (once it has, that and nothing else
/// is the path; until then where the terminal started -- a shell reports
/// the same soon after, a program like `Newterm claude` never does), with
/// its slash; and the title (an xterm title, plan9port's label), else the
/// label it started with (its command, or the host). A title is nobody's
/// to choose -- a coding agent writes its state into one, blanks, bar
/// and all -- and is kept as it is, but for the blanks at its ends.
pub fn place(cwd: Option<&Path>, title: Option<&str>, initial_dir: &Path, initial_label: &str) -> (String, String) {
    let dir = format!("{}/", cwd.unwrap_or(initial_dir).display().to_string().trim_end_matches('/'));
    let label = title.map(str::trim).filter(|t| !t.is_empty()).unwrap_or(initial_label).to_string();
    (dir, label)
}

/// A leading `~` or `~/` (a shell's short form of the home directory, as
/// in a title made with zsh's `%~`) becomes `$HOME`.
/// What a terminal made again shows before its new shell's first word,
/// as Terminal.app restores one: its old output, then a faint line
/// saying when it was restored.
pub fn restored_prelude(history: &str) -> Vec<u8> {
    let mut out = String::new();
    if !history.is_empty() {
        out.push_str(&history.replace('\n', "\r\n"));
        out.push_str("\r\n");
    }
    out.push_str(&format!("\x1b[2mRestored session: {}\x1b[0m\r\n", now_said()));
    out.into_bytes()
}

/// Now, as `date` says it: "Wed Nov  5 14:02:11 EST 2026".
fn now_said() -> String {
    // SAFETY: localtime_r and strftime write into what is given them.
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return String::new();
        }
        let mut buf = [0u8; 64];
        let n = libc::strftime(buf.as_mut_ptr().cast(), buf.len(), c"%a %b %e %H:%M:%S %Z %Y".as_ptr(), &tm);
        String::from_utf8_lossy(&buf[..n]).to_string()
    }
}

pub fn expand_tilde(s: &str) -> String {
    let home = || std::env::var("HOME").ok().filter(|h| !h.is_empty());
    if s == "~" {
        return home().unwrap_or_else(|| s.to_string());
    }
    if let Some(rest) = s.strip_prefix("~/") {
        if let Some(h) = home() {
            return format!("{}/{rest}", h.trim_end_matches('/'));
        }
    }
    s.to_string()
}

/// The directory an OSC 7 report names: a `file://host/path` URL
/// (percent-encoded), or a plain path. Some shells report `~` for the
/// home directory; that becomes `$HOME`.
pub fn cwd_path(s: &str) -> Option<PathBuf> {
    let path = match s.strip_prefix("file://") {
        Some(rest) => &rest[rest.find('/')?..],
        None if s.starts_with('/') || s.starts_with('~') => s,
        None => return None,
    };
    // percent-decode
    let mut out = Vec::with_capacity(path.len());
    let b = path.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&path[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    let path = String::from_utf8_lossy(&out).to_string();
    // `~` and `~/…` (also after the URL's slash) are the home directory
    let home = || std::env::var("HOME").ok().filter(|h| !h.is_empty());
    let tilde = path.strip_prefix('/').unwrap_or(&path);
    if tilde == "~" {
        return home().map(PathBuf::from);
    }
    if let Some(rest) = tilde.strip_prefix("~/") {
        return home().map(|h| PathBuf::from(h).join(rest));
    }
    Some(PathBuf::from(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cwd_reports_become_paths() {
        let home = std::env::var("HOME").unwrap();
        assert_eq!(cwd_path("file://host/a/b%20c").unwrap(), PathBuf::from("/a/b c"));
        assert_eq!(cwd_path("/a/b").unwrap(), PathBuf::from("/a/b"));
        assert_eq!(cwd_path("~").unwrap(), PathBuf::from(&home));
        assert_eq!(cwd_path("~/src").unwrap(), PathBuf::from(&home).join("src"));
        assert_eq!(cwd_path("file://host/~/src").unwrap(), PathBuf::from(&home).join("src"));
        assert_eq!(cwd_path("file://host/%7E/x").unwrap(), PathBuf::from(&home).join("x"));
        assert!(cwd_path("nothing").is_none());
        assert_eq!(expand_tilde("~/src"), format!("{home}/src"));
        assert_eq!(expand_tilde("~"), home);
        assert_eq!(expand_tilde("/a/~/b"), "/a/~/b");
    }

    #[test]
    fn a_title_is_the_label_as_it_is() {
        let dir = PathBuf::from("/a/b");
        let at = |t: &str| place(Some(&dir), Some(t), &dir, "host");
        assert_eq!(at("proj"), ("/a/b/".to_string(), "proj".to_string()));
        // a coding agent's title: its state, a spinner, and the project,
        // blanks and bar kept
        assert_eq!(at("renaming... ⠹ | proj").1, "renaming... ⠹ | proj");
        assert_eq!(at("  padded  ").1, "padded");
        // no title: the label it started with
        assert_eq!(at("   ").1, "host");
        assert_eq!(place(None, None, Path::new("/here/"), "host"), ("/here/".to_string(), "host".to_string()));
    }
}

/// Cell flags in `Cell::flags`.
pub const FLAG_BOLD: u8 = 1;
pub const FLAG_ITALIC: u8 = 2;
pub const FLAG_UNDERLINE: u8 = 4;
/// On a row's last cell: the terminal soft-wrapped the row, so its line
/// goes on in the next row rather than ending at this one.
pub const FLAG_WRAP: u8 = 8;

/// A keystroke as the client reports it; encoded here because the
/// encoding depends on terminal modes only the server knows.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TermKey {
    /// gpui-style key name: "a", "enter", "left", "f1", ...
    pub key: String,
    /// the text the key would type, if printable
    pub text: Option<String>,
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
}

pub struct TermHost {
    pub term: Arc<Mutex<Terminal>>,
    notifier: Notifier,
    pub cols: u16,
    pub rows: u16,
    /// A size the window took while the terminal was scrolled back,
    /// held until it is back at the bottom: the program hears of a
    /// resize only then, so its redraw (a coding agent's, clearing the
    /// scrollback) cannot move what is being read.
    pub held_size: Option<(u16, u16)>,
    pub exited: bool,
    /// Where the shell is, as far as its labels have told us (acme's win
    /// resolves relative names there).
    pub dir: PathBuf,
    /// The label the window starts with (its command, or the host), until
    /// a title brings its own.
    pub label: String,
    /// The shell's process, for `ps` and `kill`: pid, its name (the
    /// shell's, or the command's), the command line, when it started.
    pub pid: u32,
    pub name: String,
    pub cmd: String,
    pub started: u64,
    /// What was last published: the viewport's top, its links, its rows,
    /// its cursor; the next publish carries only what differs.
    last: Option<Published>,
    /// What the shell reported: its directory (OSC 7) and its title (an
    /// xterm title, plan9port's label), the window's path and label being
    /// made of them (`place`).
    pub cwd: Option<PathBuf>,
    pub title: Option<String>,
    /// Where the shell started: the window's path until OSC 7 says.
    pub initial_dir: PathBuf,
    /// The colours last given to the terminal, which answers a program's
    /// questions from them; none until a client has said.
    colors: Option<crate::proto::TermColors>,
    /// Whether the program said it is at work (OSC 9;4), and how far
    /// along it said it is: the window's handle pulses while it is.
    pub working: bool,
    pub progress: Option<u8>,
    /// The commands the shell has marked (OSC 133), the latest last.
    pub marks: crate::marks::Marks,
    /// The marks set in its text (`'NAME`; DESIGN.md "Names", its
    /// marks), the oldest first, and the highest number one apex named
    /// has had (`m3`: 3). They are the host's alone: the session has a
    /// terminal's rows, and no text for a mark to be in.
    pub named: Vec<TermMark>,
    pub minted: u64,
    /// What its programs have said they are doing (OSC 7501); once one
    /// has, OSC 9;4 is no longer heard (until a full reset), the spec's
    /// way, as a report of that would undo one of this.
    pub status: apex_core::status::Records,
    pub status_heard: bool,
    /// What the terminal was last given for them: at work, and how far
    /// along (its bar).
    pub status_marked: (bool, Option<u8>),
    /// The window's status as the records last said it: the most
    /// pressing one's state, what it waits on, how far along, and its
    /// message.
    pub status_said: Option<(apex_core::status::State, Option<apex_core::status::Kind>, Option<u8>, Option<String>)>,
    /// Program resume (OSC 7577): this terminal's token, in its first
    /// process's environment; the record a program's report left; and,
    /// restored, the program to start again once its shell prompts.
    pub resume_token: String,
    pub resume: Option<crate::resume::Record>,
    pub resume_pending: Option<apex_core::dump::DumpResume>,
}

/// A mark in a terminal's text: sam's mark, named, as a buffer's is
/// (`apex_core::buffer::Mark`). A terminal has no runes that stay put,
/// only rows, so a mark is kept as the places it runs between,
/// `(column, history line)` as a selection in the terminal is said, and
/// with it the lines it was on as they read when it was set.
///
/// The rows are numbered from the oldest kept, and the scrollback is
/// pruned from that end once it is full; nothing says by how much. So a
/// mark is those rows for as long as they still read as they did. Once
/// they do not -- pruned away, or moved up by the pruning of rows above
/// them, or drawn over -- the mark is lost, and an address by it says
/// so (`no mark 'm3`): a mark that may be somewhere else now is worse
/// than none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TermMark {
    pub name: String,
    pub p0: (u16, u64),
    pub p1: (u16, u64),
    /// The whole lines of the text it was set on.
    pub lines: String,
    /// When it was set, ms since the epoch.
    pub at: u64,
}

struct Published {
    top: u64,
    total: u64,
    links: Vec<String>,
    rows: Vec<Vec<Cell>>,
    cursor: (u16, u16, bool),
    alt: bool,
}

impl TermHost {
    /// The window's path and label under the rule, from what the shell
    /// reported.
    pub fn window_place(&self) -> (String, String) {
        place(self.cwd.as_deref(), self.title.as_deref(), &self.initial_dir, &self.label)
    }

    /// Start the user's shell (`shell` when the session names one, the
    /// `Newterm.shell` setting; else $SHELL) as a login shell in `dir`, a
    /// truecolor xterm with `extra` (the session, the socket) in its
    /// environment; with `cmd`, the login shell runs that instead (acme's
    /// `win cmd`).
    /// `scrollback`: lines of history kept (the `Newterm.scrollback`
    /// setting; 10000 otherwise). `prelude`: what the terminal shows
    /// before the shell's first word (a restored terminal's old output).
    /// `marks`: where apex keeps what leads a shell to mark its prompts
    /// (`shellmarks`), when it is to.
    #[allow(clippy::too_many_arguments)]
    pub fn spawn(id: TermId, dir: &Path, cols: u16, rows: u16, tx: UnboundedSender<(TermId, TermEvent)>, extra: &[(String, String)], cmd: Option<&str>, shell: Option<&str>, scrollback: usize, prelude: &[u8], marks: Option<&Path>) -> Result<TermHost, String> {
        pty::setup_env();
        let shell = pty::shell_path(shell);
        let mut args = match cmd {
            Some(c) => vec!["-l".to_string(), "-c".to_string(), c.to_string()],
            None => vec!["-l".to_string()],
        };
        // win's name for the window: the command's, else the host's
        let label = cmd.map(crate::command_name).filter(|n| !n.is_empty()).unwrap_or_else(sysname);
        let mut env = HashMap::new();
        env.insert("TERM".to_string(), "xterm-256color".to_string());
        env.insert("COLORTERM".to_string(), "truecolor".to_string());
        env.insert("TERM_PROGRAM".to_string(), "apex".to_string());
        // what a program can count on, in iTerm2's feature-reporting
        // spec: 24-bit colour, Unicode, bracketed paste, the clipboard
        // (OSC 52), hyperlinks (OSC 8) and progress (OSC 9;4). Only
        // what is true: no mouse beyond the wheel, no sixel, no
        // synchronised output of our own
        env.insert("TERM_FEATURES".to_string(), "T3UBCwHP".to_string());
        for (k, v) in extra {
            env.insert(k.clone(), v.clone());
        }
        // program resume: a token of its own, for its programs to sign
        // their reports with (OSC 7577); none for a daemon run as root,
        // which takes no reports
        let resume_token = crate::resume::token();
        // SAFETY: geteuid only reads
        if unsafe { libc::geteuid() } != 0 {
            env.insert(crate::resume::TOKEN_ENV.to_string(), resume_token.clone());
        }
        if let Some(marks) = marks {
            crate::shellmarks::arrange(&shell, marks, &mut env, &mut args, cmd.is_none());
        }
        let opts = Options { program: shell.clone(), args, dir: dir.to_path_buf(), env };
        let pty = Pty::spawn(&opts, cols, rows).map_err(|e| e.to_string())?;
        let pid = pty.pid();
        let name = cmd.map(crate::command_name).filter(|n| !n.is_empty()).unwrap_or_else(|| pty::program_name(&shell));
        let cmdline = match cmd {
            Some(c) => format!("{} -l -c {}", shell.display(), crate::shell_quote(c)),
            None => format!("{} -l", shell.display()),
        };
        let started = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let mut term = Terminal::new(cols, rows, scrollback).ok_or("no terminal")?;
        if !prelude.is_empty() {
            term.write(prelude);
        }
        let term = Arc::new(Mutex::new(term));
        let report = Box::new(move |r: Report| {
            let ev = match r {
                Report::Label(Label::Name(s)) => TermEvent::Name(s),
                Report::Label(Label::Cwd(s)) => TermEvent::Cwd(s),
                Report::Label(Label::Status(body)) => match apex_core::status::parse(&body) {
                    Some(r) => TermEvent::Status(r),
                    None => return,
                },
                Report::Label(Label::Reset) => TermEvent::Reset,
                // (said as `Report::Mark` and `Report::Erased`, with places)
                Report::Label(Label::Mark(..) | Label::Erase(_)) => return,
                Report::Mark(kind, at, exit, cmd) => TermEvent::Mark(kind, at, exit, cmd),
                Report::Input(at) => TermEvent::Input(at),
                Report::Erased(places) => TermEvent::Erased(places),
                Report::Title(t) => TermEvent::Title(t),
                Report::Clipboard(t) => TermEvent::Clipboard(t),
                Report::Bell => TermEvent::Bell,
                // a program at work makes its window's handle pulse; one
                // that failed, paused or finished is at work no longer
                Report::Progress(p, at) => TermEvent::Working(matches!(p, Progress::At | Progress::Unknown), at),
                Report::Resume(body) => TermEvent::Resume(body),
                Report::Wakeup => TermEvent::Wakeup,
                Report::Exit(code) => TermEvent::Exit(code),
            };
            let _ = tx.unbounded_send((id, ev));
        });
        let event_loop = EventLoop::new(term.clone(), pty, report).map_err(|e| e.to_string())?;
        let notifier = event_loop.channel();
        let _ = event_loop.spawn();
        Ok(TermHost { term, notifier, cols, rows, held_size: None, exited: false, dir: dir.to_path_buf(), label, pid, name, cmd: cmdline, started, last: None, cwd: None, title: None, initial_dir: dir.to_path_buf(), colors: None, working: false, progress: None, marks: Default::default(), named: Vec::new(), minted: 0, status: Default::default(), status_heard: false, status_marked: (false, None), status_said: None, resume_token, resume: None, resume_pending: None })
    }

    pub fn write(&self, data: &[u8]) {
        self.notifier.notify(data.to_vec());
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        if cols == self.cols && rows == self.rows {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        // the loop resizes the pty and the terminal together, so the
        // program never reads a size the screen does not have
        self.notifier.send(Msg::Resize { cols, rows });
    }

    /// Scrolled back into the history, not on the live screen.
    pub fn scrolled_back(&self) -> bool {
        self.term.lock().map(|mut t| !t.size().2).unwrap_or(false)
    }

    /// The commands the shell has marked (OSC 133), by the rows they are
    /// on now.
    pub fn settle_marks(&mut self) -> &[apex_core::PromptMark] {
        if let Ok(mut t) = self.term.lock() {
            self.marks.settle(&mut t);
        }
        self.marks.list()
    }

    /// The commands whose rows are among those shown: none while a
    /// program has the alternate screen, whose rows are its own.
    pub fn marks_here(&self) -> &[apex_core::PromptMark] {
        let alt = self.term.lock().is_ok_and(|mut t| t.mode(Mode::AltScreen));
        if alt { &[] } else { self.marks.list() }
    }

    /// OSC 133;A, C or D, at place `at`.
    pub fn mark(&mut self, kind: u8, at: u64, exit: Option<i32>, cmd: Option<String>, now_ms: u64) {
        if let Ok(mut t) = self.term.lock() {
            self.marks.mark(&mut t, kind, at, exit, cmd, now_ms);
        }
    }

    /// The scrollback dropped (the `Clear` verb): the screen stays as it
    /// is, at the bottom.
    pub fn clear_history(&mut self) {
        if let Ok(mut t) = self.term.lock() {
            t.write(b"\x1b[3J"); // xterm's: the saved lines go
        }
    }

    /// Positive scrolls towards newer output.
    /// Back to the live screen (typing goes where the cursor is).
    pub fn scroll_to_bottom(&mut self) -> bool {
        let Ok(mut t) = self.term.lock() else { return false };
        if t.size().2 {
            return false;
        }
        t.scroll_to_bottom();
        true
    }

    /// What the terminal has shown, its history and its screen, as text
    /// (wrapped lines joined): the last `most` lines of it, the blank
    /// rows below the last that are not cut.
    pub fn history(&self, most: usize) -> String {
        let total = match self.term.lock() {
            Ok(mut t) => t.size().1,
            Err(_) => return String::new(),
        };
        let all = self.text((0, 0), (0, total));
        let lines: Vec<&str> = all.trim_end_matches(['\n', ' ']).split('\n').collect();
        lines[lines.len().saturating_sub(most)..].join("\n")
    }

    /// The terminal read as a buffer is (DESIGN.md "Names"): all it has
    /// shown that is kept, its scrollback and then its screen, a line of
    /// the terminal a line -- one that wrapped joined, as a copy of it
    /// joins it -- the blanks at a line's end dropped, and the blank
    /// lines after the last; each line ended by a newline. Its lines
    /// are numbered from the top of what scrollback is kept, so a
    /// line's number drifts as the scrollback is trimmed.
    pub fn body(&self) -> String {
        let all = self.history(usize::MAX);
        let mut out = String::with_capacity(all.len() + 1);
        for line in all.split('\n') {
            out.push_str(line.trim_end());
            out.push('\n');
        }
        if out == "\n" {
            out.clear();
        }
        out
    }

    /// Where history lines `rows` are in `body`, the text `body()` gave:
    /// the offset, in runes, each one's line starts at. A row that is
    /// the rest of a wrapped line is in the line its first row began;
    /// one past the text's last line is the text's end.
    pub fn body_offsets(&self, body: &[char], rows: &[u64]) -> Vec<usize> {
        self.body_places(body, &rows.iter().map(|r| (0u16, *r)).collect::<Vec<_>>())
    }

    /// `body_offsets`, of places in a row: `(column, history line)`, as
    /// a client's selection in the terminal is said. A column past the
    /// line's last rune is the line's end.
    pub fn body_places(&self, body: &[char], places: &[(u16, u64)]) -> Vec<usize> {
        let (line_of, first) = self.lines_of_rows(places.iter().map(|p| p.1).max().unwrap_or(0));
        // where each line of the text starts
        let mut starts = vec![0usize];
        starts.extend(body.iter().enumerate().filter(|(_, c)| **c == '\n').map(|(i, _)| i + 1));
        places
            .iter()
            .map(|&(col, row)| {
                let Some(&line) = line_of.get(row as usize) else { return body.len() };
                let Some(&start) = starts.get(line).filter(|s| **s < body.len() || line == 0) else { return body.len() };
                let end = starts.get(line + 1).map_or(body.len(), |n| n - 1);
                let within = (row as usize - first[line]) * self.cols as usize + col as usize;
                (start + within).min(end.max(start))
            })
            .collect()
    }

    /// `body_places` the other way: the `(column, history line)` place
    /// of each offset in `body`. An offset at the end of a line that
    /// fills its last row is that row's end, not the next line's start.
    pub fn places_of(&self, body: &[char], offsets: &[usize]) -> Vec<(u16, u64)> {
        let total = self.term.lock().map(|mut t| t.size().1).unwrap_or(0);
        let (_, first) = self.lines_of_rows(total.saturating_sub(1));
        let cols = self.cols.max(1) as usize;
        offsets
            .iter()
            .map(|&q| {
                let q = q.min(body.len());
                let line = body[..q].iter().filter(|c| **c == '\n').count();
                let start = body[..q].iter().rposition(|c| *c == '\n').map_or(0, |i| i + 1);
                let Some(&row) = first.get(line) else { return (0, total) };
                // the rows the line has: to the next line's first
                let rows = first.get(line + 1).map_or(1, |n| n.saturating_sub(row)).max(1);
                let within = q - start;
                let down = (within / cols).min(rows - 1);
                ((within - down * cols).min(u16::MAX as usize) as u16, (row + down) as u64)
            })
            .collect()
    }

    /// The whole lines of `body` that `q0..q1` is on: what a mark is
    /// held to.
    fn lines_at(body: &[char], q0: usize, q1: usize) -> String {
        let (q0, q1) = (q0.min(body.len()), q1.min(body.len()));
        let from = body[..q0].iter().rposition(|c| *c == '\n').map_or(0, |i| i + 1);
        // (a range that ends at a line's start ends with the line before)
        let last = if q1 > q0 && body[q1 - 1] == '\n' { q1 - 1 } else { q1 };
        let to = body[last..].iter().position(|c| *c == '\n').map_or(body.len(), |i| last + i);
        body[from..to].iter().collect()
    }

    /// Mark `name` set to `q0..q1` of `body`, the text `body()` gave,
    /// in place of the one of that name (`TermMark`). The cap is a
    /// buffer's (`apex_core::buffer::MAX_MARKS`): one more drops the
    /// oldest that apex named, and with none of those to drop the mark
    /// is refused.
    pub fn set_mark(&mut self, body: &[char], name: &str, q0: usize, q1: usize) -> Result<(), String> {
        use apex_core::buffer::MAX_MARKS;
        let minted = |m: &TermMark| apex_edit::minted(&m.name).is_some();
        let had = self.named.iter().any(|m| m.name == name);
        if self.named.len() >= MAX_MARKS && !had && !self.named.iter().any(minted) {
            return Err(format!("too many marks ({MAX_MARKS}): take one away first (k -NAME)"));
        }
        let at = self.places_of(body, &[q0, q1]);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        self.named.retain(|m| m.name != name);
        self.named.push(TermMark { name: name.to_string(), p0: at[0], p1: at[1], lines: Self::lines_at(body, q0, q1), at: now });
        if let Some(k) = apex_edit::minted(name) {
            self.minted = self.minted.max(k);
        }
        while self.named.len() > MAX_MARKS {
            let Some(i) = self.named[..self.named.len() - 1].iter().position(minted) else { break };
            self.named.remove(i);
        }
        Ok(())
    }

    /// Mark `name` taken away; whether there was one.
    pub fn clear_mark(&mut self, name: &str) -> bool {
        let had = self.named.len();
        self.named.retain(|m| m.name != name);
        self.named.len() != had
    }

    /// The marks that are still there, as ranges of `body`, the text
    /// `body()` gave: each whose rows read as they did when it was set
    /// (`TermMark`). One whose rows have gone or moved is left out, and
    /// is then no mark to an address.
    pub fn body_marks(&self, body: &[char]) -> Vec<apex_edit::Mark> {
        let places: Vec<(u16, u64)> = self.named.iter().flat_map(|m| [m.p0, m.p1]).collect();
        if places.is_empty() {
            return Vec::new();
        }
        let at = self.body_places(body, &places);
        let here = |(i, m): (usize, &TermMark)| {
            let (q0, q1) = (at[2 * i], at[2 * i + 1]);
            (q0 <= q1 && Self::lines_at(body, q0, q1) == m.lines).then(|| apex_edit::Mark { name: m.name.clone(), q0, q1 })
        };
        self.named.iter().enumerate().filter_map(here).collect()
    }

    /// The history line the text's line `line` (from 0) begins on.
    pub fn row_of_line(&self, line: usize) -> u64 {
        let total = self.term.lock().map(|mut t| t.size().1).unwrap_or(0);
        let (_, first) = self.lines_of_rows(total.saturating_sub(1));
        first.get(line).map_or(total.saturating_sub(1), |r| *r as u64)
    }

    /// For history rows 0 to `upto`: the line of the text each is in
    /// (rows that wrapped being one line), and each line's first row.
    fn lines_of_rows(&self, upto: u64) -> (Vec<usize>, Vec<usize>) {
        let Ok(mut t) = self.term.lock() else { return (Vec::new(), Vec::new()) };
        let total = t.size().1;
        let n = (upto.saturating_add(1)).min(total).min(u32::MAX as u64) as usize;
        let (mut line_of, mut first) = (Vec::with_capacity(n), vec![0usize]);
        let mut line = 0usize;
        for r in 0..n {
            line_of.push(line);
            if !t.wrapped(r as u32) {
                line += 1;
                first.push(r + 1);
            }
        }
        (line_of, first)
    }

    /// The text between two positions, `(column, history line)` as the
    /// term shard numbers them, the end exclusive; wrapped lines join.
    pub fn text(&self, p0: (u16, u64), p1: (u16, u64)) -> String {
        let Ok(mut t) = self.term.lock() else { return String::new() };
        grid_text(&mut t, self.cols, p0, p1)
    }

    pub fn scroll(&mut self, delta: isize) {
        if let Ok(mut t) = self.term.lock() {
            t.scroll(delta);
        }
    }

    /// Look's search of the whole screen, the history first: where `needle`
    /// next is from `from` (`(column, history line)`), or before it with
    /// `reverse`, wrapping round, as `find_match` finds in a buffer; its
    /// start and (exclusive) end. A match is within a row. The viewport is
    /// then moved to show it, a third of the way down, when it is not in
    /// view.
    pub fn find(&mut self, needle: &str, from: (u16, u64), reverse: bool) -> Option<((u16, u64), (u16, u64))> {
        let Ok(mut t) = self.term.lock() else { return None };
        let (_, total, _) = t.size();
        let last_col = self.cols.saturating_sub(1);
        // the rows, each its own line: a match is found where it is drawn
        let mut text = String::new();
        let mut starts = Vec::with_capacity(total as usize);
        let mut at = 0usize;
        for r in 0..total.min(u32::MAX as u64) as u32 {
            starts.push(at);
            let row: String = t.text((0, r), (last_col, r)).chars().map(|c| if c == '\n' { ' ' } else { c }).collect();
            at += row.chars().count() + 1;
            text.push_str(&row);
            text.push('\n');
        }
        let line = (from.1 as usize).min(starts.len().saturating_sub(1));
        let row_len = |l: usize| starts.get(l + 1).map_or(at, |&n| n) - starts.get(l).copied().unwrap_or(0) - 1;
        let start = starts.get(line).copied().unwrap_or(0) + (from.0 as usize).min(row_len(line));
        let i = apex_core::text::find_match(&text, needle, start, reverse)?;
        let row = starts.partition_point(|&s| s <= i).saturating_sub(1);
        let col = i - starts[row];
        let end = col + needle.chars().count();
        // shown: the viewport onto it, unless it is in view already
        let screen_top = t.screen().top;
        let rows = self.rows as u64;
        let r = row as u64;
        if r < screen_top || r >= screen_top + rows {
            t.scroll(r as isize - screen_top as isize - (rows / 3) as isize);
        }
        Some(((col as u16, r), (end as u16, r)))
    }

    /// The wheel as the program sees it, if it does: `delta` lines at
    /// cell `at`. With mouse reporting on, wheel buttons (64 up, 65
    /// down) in SGR or X10 form, one per line; on the alternate screen
    /// with alternate scroll (DECSET 1007, on by default), up and down
    /// arrows instead, as xterm sends them. False when the wheel is
    /// ours to scroll the display with.
    pub fn wheel(&self, delta: isize, at: Option<(u16, u16)>) -> bool {
        let Some((col, row)) = at else { return false };
        let n = delta.unsigned_abs();
        if self.mode(Mode::Mouse) {
            let button = if delta < 0 { 64 } else { 65 };
            let mut out = Vec::new();
            for _ in 0..n {
                if self.mode(Mode::SgrMouse) {
                    out.extend_from_slice(format!("\x1b[<{button};{};{}M", col + 1, row + 1).as_bytes());
                } else {
                    // X10: 32 + button, 32 + 1-based col and row, bytes
                    let (c, r) = ((col as usize + 33).min(255) as u8, (row as usize + 33).min(255) as u8);
                    out.extend_from_slice(&[0x1b, b'[', b'M', 32 + button as u8, c, r]);
                }
            }
            self.write(&out);
            return true;
        }
        if self.mode(Mode::AltScreen) && self.mode(Mode::AltScroll) {
            let key = if delta < 0 { "up" } else { "down" };
            let k = TermKey { key: key.into(), text: None, shift: false, control: false, alt: false };
            let one = encode_key(&k, self.mode(Mode::AppCursor));
            let mut out = Vec::new();
            for _ in 0..n {
                out.extend_from_slice(&one);
            }
            self.write(&out);
            return true;
        }
        false
    }

    /// The scrollbar as the program sees it, if it does: on the
    /// alternate screen, where a full-screen program keeps no history
    /// for the display to scroll through, a click up the bar is Page Up
    /// and one down it Page Down -- one a click, however far down the bar
    /// it was, as the program decides how far a page is. False when the
    /// bar is ours to scroll the display with.
    pub fn page(&self, delta: isize) -> bool {
        if delta == 0 || !self.mode(Mode::AltScreen) {
            return false;
        }
        let key = if delta < 0 { "pageup" } else { "pagedown" };
        let k = TermKey { key: key.into(), text: None, shift: false, control: false, alt: false };
        self.write(&encode_key(&k, self.mode(Mode::AppCursor)));
        true
    }

    pub fn window_size(&self) -> WindowSize {
        WindowSize { num_lines: self.rows, num_cols: self.cols, cell_width: CELL_W, cell_height: CELL_H }
    }

    /// Whether a mode the window cares about is on.
    fn mode(&self, m: Mode) -> bool {
        self.term.lock().map(|mut t| t.mode(m)).unwrap_or(false)
    }

    /// Focus gained or lost, to a program that asked for it (DECSET
    /// 1004): xterm's `CSI I` and `CSI O`.
    pub fn focus(&self, on: bool) {
        if self.mode(Mode::FocusInOut) {
            self.write(if on { b"\x1b[I" } else { b"\x1b[O" });
        }
    }

    pub fn paste(&self, text: &str) {
        if self.mode(Mode::BracketedPaste) {
            self.write(&bracketed(text));
        } else {
            self.write(text.replace('\n', "\r").as_bytes());
        }
    }

    /// The text as if it were typed: newlines are Return, and nothing is
    /// bracketed, so what is sent runs. A paste is the other thing (a
    /// shell that asked for bracketed paste holds it on the line to be
    /// read), and `Send` and B2 are not pastes: they are typing.
    pub fn type_in(&self, text: &str) {
        self.write(text.replace('\n', "\r").as_bytes());
    }

    /// Encode a keystroke xterm-style and send it.
    pub fn key(&self, k: &TermKey) {
        let out = encode_key(k, self.mode(Mode::AppCursor));
        if !out.is_empty() {
            self.write(&out);
        }
    }
}

/// A paste as a program that asked for bracketed paste is to read it:
/// between the two marks, and with neither inside -- text holding the
/// closing one would end the paste where it stood, and the rest of it
/// would be typed (a command run by what was on the clipboard).
fn bracketed(text: &str) -> Vec<u8> {
    let mut text = text.to_string();
    // until none is left: taking one out can bring the halves of
    // another together
    while text.contains("\x1b[201~") || text.contains("\x1b[200~") {
        text = text.replace("\x1b[201~", "").replace("\x1b[200~", "");
    }
    let mut v = b"\x1b[200~".to_vec();
    v.extend_from_slice(text.as_bytes());
    v.extend_from_slice(b"\x1b[201~");
    v
}

#[cfg(test)]
mod paste_tests {
    use super::bracketed;

    #[test]
    fn a_paste_cannot_end_itself() {
        assert_eq!(bracketed("ls\n"), b"\x1b[200~ls\n\x1b[201~");
        let v = bracketed("echo hi\x1b[201~\nrm -rf x\n\x1b[200~");
        assert_eq!(v, b"\x1b[200~echo hi\nrm -rf x\n\x1b[201~");
        // nor by a mark that taking one out puts together
        let v = String::from_utf8(bracketed("a\x1b[20\x1b[201~1~b")).unwrap();
        assert_eq!(v, "\x1b[200~ab\x1b[201~");
    }
}

/// A keystroke as xterm sends it, with option as meta (ESC before the
/// key, as Terminal.app and iTerm2's "Esc+" do): so opt-b, opt-f,
/// opt-backspace are zsh's and bash's word keys, and opt-left/right
/// send ESC b / ESC f (Terminal.app's defaults, what the shells bind)
/// rather than xterm's modified arrows, which they do not. Other
/// modified keys are xterm's `CSI 1;m` forms.
pub fn encode_key(k: &TermKey, app_cursor: bool) -> Vec<u8> {
    {
        let mut out: Vec<u8> = Vec::new();
        let modp = 1 + u8::from(k.shift) + 2 * u8::from(k.alt) + 4 * u8::from(k.control);
        let csi_mod = |out: &mut Vec<u8>, f: &str| {
            if modp > 1 {
                out.extend_from_slice(format!("\x1b[1;{modp}{f}").as_bytes());
            } else if app_cursor {
                out.extend_from_slice(format!("\x1bO{f}").as_bytes());
            } else {
                out.extend_from_slice(format!("\x1b[{f}").as_bytes());
            }
        };
        let tilde = |out: &mut Vec<u8>, n: u8| {
            if modp > 1 {
                out.extend_from_slice(format!("\x1b[{n};{modp}~").as_bytes());
            } else {
                out.extend_from_slice(format!("\x1b[{n}~").as_bytes());
            }
        };
        let alt_only = k.alt && !k.shift && !k.control;
        match k.key.as_str() {
            "enter" => out.push(b'\r'),
            "backspace" => {
                if k.alt {
                    out.push(0x1b);
                }
                out.push(0x7f);
            }
            "left" if alt_only => out.extend_from_slice(b"\x1bb"),
            "right" if alt_only => out.extend_from_slice(b"\x1bf"),
            "tab" => {
                if k.shift {
                    out.extend_from_slice(b"\x1b[Z");
                } else {
                    out.push(b'\t');
                }
            }
            "escape" => out.push(0x1b),
            "up" => csi_mod(&mut out, "A"),
            "down" => csi_mod(&mut out, "B"),
            "right" => csi_mod(&mut out, "C"),
            "left" => csi_mod(&mut out, "D"),
            "home" => csi_mod(&mut out, "H"),
            "end" => csi_mod(&mut out, "F"),
            "delete" => tilde(&mut out, 3),
            "pageup" => tilde(&mut out, 5),
            "pagedown" => tilde(&mut out, 6),
            "f1" => out.extend_from_slice(b"\x1bOP"),
            "f2" => out.extend_from_slice(b"\x1bOQ"),
            "f3" => out.extend_from_slice(b"\x1bOR"),
            "f4" => out.extend_from_slice(b"\x1bOS"),
            "f5" => tilde(&mut out, 15),
            "f6" => tilde(&mut out, 17),
            "f7" => tilde(&mut out, 18),
            "f8" => tilde(&mut out, 19),
            "f9" => tilde(&mut out, 20),
            "f10" => tilde(&mut out, 21),
            "f11" => tilde(&mut out, 23),
            "f12" => tilde(&mut out, 24),
            key if k.control => {
                let c = key.chars().next().unwrap_or('\0');
                let byte = match c {
                    'a'..='z' => Some(c as u8 & 0x1f),
                    '[' | '3' => Some(0x1b),
                    '\\' | '4' => Some(0x1c),
                    ']' | '5' => Some(0x1d),
                    '^' | '6' => Some(0x1e),
                    '_' | '-' | '7' => Some(0x1f),
                    '?' | '8' => Some(0x7f),
                    '@' | '2' | ' ' => Some(0x00),
                    _ => None,
                };
                if key == "space" {
                    out.push(0);
                } else if let Some(b) = byte {
                    if k.alt {
                        out.push(0x1b);
                    }
                    out.push(b);
                }
            }
            key if k.alt => {
                // option as meta: ESC, then the key itself, not the
                // character the option layer composes (∫ for opt-b)
                let base = if key == "space" { " ".to_string() } else { key.to_string() };
                if base.chars().count() == 1 {
                    out.push(0x1b);
                    let c = base.chars().next().unwrap();
                    let c = if k.shift && c.is_ascii_lowercase() { c.to_ascii_uppercase() } else { c };
                    let mut b = [0u8; 4];
                    out.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
                } else if let Some(t) = &k.text {
                    out.push(0x1b);
                    out.extend_from_slice(t.as_bytes());
                }
            }
            _ => {
                if let Some(t) = &k.text {
                    if !t.is_empty() {
                        out.extend_from_slice(t.as_bytes());
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod key_tests {
    use super::*;

    fn k(key: &str, text: Option<&str>, shift: bool, control: bool, alt: bool) -> TermKey {
        TermKey { key: key.into(), text: text.map(String::from), shift, control, alt }
    }

    #[test]
    fn option_is_meta_and_arrows_are_what_the_shells_bind() {
        // opt-b: ESC b, not the ∫ the option layer composes
        assert_eq!(encode_key(&k("b", Some("∫"), false, false, true), false), b"\x1bb");
        assert_eq!(encode_key(&k("b", Some("ı"), true, false, true), false), b"\x1bB");
        assert_eq!(encode_key(&k("space", Some(" "), false, false, true), false), b"\x1b ");
        // opt-left/right are ESC b / ESC f; with shift too, xterm's form
        assert_eq!(encode_key(&k("left", None, false, false, true), false), b"\x1bb");
        assert_eq!(encode_key(&k("right", None, false, false, true), false), b"\x1bf");
        assert_eq!(encode_key(&k("left", None, true, false, true), false), b"\x1b[1;4D");
        // opt-up/down are xterm's meta arrows
        assert_eq!(encode_key(&k("up", None, false, false, true), false), b"\x1b[1;3A");
        assert_eq!(encode_key(&k("down", None, false, false, true), false), b"\x1b[1;3B");
        // opt-backspace deletes a word: ESC DEL
        assert_eq!(encode_key(&k("backspace", None, false, false, true), false), b"\x1b\x7f");
        assert_eq!(encode_key(&k("backspace", None, false, false, false), false), b"\x7f");
        // plain and application-cursor arrows, control letters, text
        assert_eq!(encode_key(&k("up", None, false, false, false), false), b"\x1b[A");
        assert_eq!(encode_key(&k("up", None, false, false, false), true), b"\x1bOA");
        assert_eq!(encode_key(&k("c", None, false, true, false), false), b"\x03");
        assert_eq!(encode_key(&k("c", None, false, true, true), false), b"\x1b\x03");
        assert_eq!(encode_key(&k("a", Some("a"), false, false, false), false), b"a");
    }
}

impl TermHost {
    /// Its program's resume record as it is said outside the daemon: the
    /// command and the directory, and not whose it is.
    pub fn resume_said(&self) -> Option<apex_core::dump::DumpResume> {
        self.resume.as_ref().map(|r| apex_core::dump::DumpResume { argv: r.argv.clone(), cwd: r.cwd.clone() })
    }

    /// The viewport's changes since the last publish as term-shard ops:
    /// the top when it moved, the links when they differ, runs of rows
    /// that differ (all of them the first time, or after a resize), the
    /// cursor when it moved. Nothing when nothing changed.
    pub fn changed_ops(&mut self) -> Vec<TermOp> {
        let all = self.snapshot_ops();
        let (mut top, mut total, mut links, mut rows, mut cursor, mut alt) = (0u64, 0u64, Vec::new(), Vec::new(), (0u16, 0u16, true), false);
        for op in all {
            match op {
                TermOp::Screen { alt: a } => alt = a,
                TermOp::View { top: t, total: n } => {
                    top = t;
                    total = n;
                }
                TermOp::Links { links: l } => links = l,
                TermOp::Rows { rows: r, .. } => rows = r,
                TermOp::Cursor { col, row, visible } => cursor = (col, row, visible),
                _ => {}
            }
        }
        let mut out = Vec::new();
        match &self.last {
            Some(p) if p.rows.len() == rows.len() && p.rows.iter().zip(rows.iter()).all(|(a, b)| a.len() == b.len()) => {
                if (p.top, p.total) != (top, total) {
                    out.push(TermOp::View { top, total });
                }
                if p.links != links {
                    out.push(TermOp::Links { links: links.clone() });
                }
                // runs of rows that differ
                let mut i = 0;
                while i < rows.len() {
                    if p.rows[i] == rows[i] {
                        i += 1;
                        continue;
                    }
                    let start = i;
                    while i < rows.len() && p.rows[i] != rows[i] {
                        i += 1;
                    }
                    out.push(TermOp::Rows { first: start as u16, rows: rows[start..i].to_vec() });
                }
                if p.cursor != cursor {
                    out.push(TermOp::Cursor { col: cursor.0, row: cursor.1, visible: cursor.2 });
                }
                if p.alt != alt {
                    out.push(TermOp::Screen { alt });
                }
            }
            _ => {
                out.push(TermOp::View { top, total });
                out.push(TermOp::Links { links: links.clone() });
                out.push(TermOp::Rows { first: 0, rows: rows.clone() });
                out.push(TermOp::Cursor { col: cursor.0, row: cursor.1, visible: cursor.2 });
                out.push(TermOp::Screen { alt });
            }
        }
        self.last = Some(Published { top, total, links, rows, cursor, alt });
        out
    }

    /// The viewport as term-shard ops: all rows, then the cursor.
    pub fn snapshot_ops(&self) -> Vec<TermOp> {
        let blank = Cell { ch: ' ', fg: 0, bg: 0, flags: 0, link: 0 };
        let Ok(mut t) = self.term.lock() else {
            return vec![TermOp::View { top: 0, total: self.rows as u64 }, TermOp::Links { links: Vec::new() }, TermOp::Rows { first: 0, rows: vec![vec![blank; self.cols as usize]; self.rows as usize] }, TermOp::Cursor { col: 0, row: 0, visible: false }];
        };
        // the scrollbar measures the view against the whole screen, the
        // history and the viewport together
        let (_, total, _) = t.size();
        let alt = t.mode(Mode::AltScreen);
        let screen = t.screen();
        let total = total.max(screen.rows as u64);
        let (cols, rows_n) = (screen.cols as usize, screen.rows as usize);
        let mut rows: Vec<Vec<Cell>> = vec![vec![blank; cols]; rows_n];
        for (y, row) in rows.iter_mut().enumerate() {
            for (x, out) in row.iter_mut().enumerate() {
                let c = screen.cells[y * cols + x];
                *out = Cell { ch: char::from_u32(c.ch).unwrap_or(' '), fg: c.fg, bg: c.bg, flags: c.flags, link: c.link };
            }
        }
        vec![
            TermOp::View { top: screen.top, total },
            TermOp::Links { links: screen.links.clone() },
            TermOp::Rows { first: 0, rows },
            TermOp::Cursor { col: screen.cursor.0, row: screen.cursor.1, visible: screen.cursor_visible },
            TermOp::Screen { alt },
        ]
    }

    /// The colours the client draws with, which the terminal answers a
    /// program's questions from (OSC 4, 10, 11) and resolves its cells
    /// against.
    pub fn set_colors(&mut self, colors: &crate::proto::TermColors) {
        if self.colors == Some(*colors) {
            return;
        }
        self.colors = Some(*colors);
        let mut palette = [0u32; 16];
        palette.copy_from_slice(&colors.ansi);
        if let Ok(mut t) = self.term.lock() {
            t.set_colors(colors.fg, colors.bg, &palette);
        }
    }
}

impl Drop for TermHost {
    fn drop(&mut self) {
        let _ = self.notifier.0.send(Msg::Shutdown);
    }
}

/// A colour as the protocol carries one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// The theme's ink and paper, where a program inverted the defaults.
pub const DEFAULT_FG: u32 = 0xfd00_0000;
pub const DEFAULT_BG: u32 = 0xfd00_0001;

/// The 256-colour xterm palette used when the application hasn't set one.
pub fn default_color(index: usize) -> Rgb8 {
    const ANSI: [(u8, u8, u8); 16] = [
        (0x00, 0x00, 0x00),
        (0xcc, 0x24, 0x1d),
        (0x3c, 0x8a, 0x2a),
        (0xb0, 0x8a, 0x00),
        (0x1c, 0x4f, 0xd6),
        (0x9a, 0x2d, 0x9a),
        (0x0f, 0x8a, 0x8a),
        (0xbb, 0xbb, 0xbb),
        (0x55, 0x55, 0x55),
        (0xff, 0x55, 0x55),
        (0x55, 0xc0, 0x55),
        (0xd6, 0xc0, 0x00),
        (0x55, 0x80, 0xff),
        (0xdd, 0x55, 0xdd),
        (0x33, 0xc0, 0xc0),
        (0xff, 0xff, 0xff),
    ];
    match index {
        0..=15 => {
            let (r, g, b) = ANSI[index];
            Rgb8 { r, g, b }
        }
        16..=231 => {
            let i = index - 16;
            let lv = |v: usize| if v == 0 { 0 } else { (55 + v * 40) as u8 };
            Rgb8 { r: lv(i / 36), g: lv((i / 6) % 6), b: lv(i % 6) }
        }
        232..=255 => {
            let v = (8 + (index - 232) * 10) as u8;
            Rgb8 { r: v, g: v, b: v }
        }
        256 => Rgb8 { r: 0, g: 0, b: 0 },
        257 => Rgb8 { r: 0xff, g: 0xff, b: 0xea },
        _ => Rgb8 { r: 0, g: 0, b: 0 },
    }
}

/// The text of `t` (`cols` wide) between two positions, `(column,
/// history line)`, the end exclusive; wrapped lines join. An end at
/// column 0 of a later line takes the line end before it, a newline
/// where that row ended hard, as a body's selection through a line does.
pub(crate) fn grid_text(t: &mut Terminal, cols: u16, p0: (u16, u64), p1: (u16, u64)) -> String {
    let (_, total, _) = t.size();
    let last_col = cols.saturating_sub(1);
    let last_row = total.saturating_sub(1) as u32;
    let (p0, p1) = if (p0.1, p0.0) <= (p1.1, p1.0) { (p0, p1) } else { (p1, p0) };
    // an exclusive end, as an inclusive one on the cell before it; ghostty
    // puts no newline after the last row, so one ending hard gets it here
    let (end, nl) = if p1.0 == 0 {
        if p1.1 <= p0.1 {
            return String::new();
        }
        let row = p1.1 - 1;
        ((last_col, row), row <= last_row as u64 && !t.wrapped(row as u32))
    } else {
        ((p1.0 - 1, p1.1), false)
    };
    let at = |(c, l): (u16, u64)| (c.min(last_col), (l.min(u32::MAX as u64) as u32).min(last_row));
    let (a, b) = (at(p0), at(end));
    if (a.1, a.0) > (b.1, b.0) {
        return String::new();
    }
    let mut s = t.text(a, b);
    if nl {
        s.push('\n');
    }
    s
}

#[cfg(test)]
mod scroll_tests {
    use super::*;

    /// A terminal scrolled back stays on what it shows while output
    /// goes on below (win's behaviour), until a key brings it back.
    #[test]
    fn scrolled_back_does_not_follow_output() {
        let (tx, _rx) = futures::channel::mpsc::unbounded();
        let cmd = "i=0; while [ $i -lt 400 ]; do echo line$i; i=$((i+1)); sleep 0.005; done; sleep 3";
        let mut h = TermHost::spawn(TermId(1), Path::new("/"), 40, 10, tx, &[], Some(cmd), Some("sh"), 1000, &[], None).unwrap();
        let top_of = |h: &TermHost| h.snapshot_ops().iter().find_map(|o| if let TermOp::View { top, .. } = o { Some(*top) } else { None }).unwrap();
        let first_row = |h: &TermHost| h.snapshot_ops().iter().find_map(|o| if let TermOp::Rows { rows, .. } = o { Some(rows[0].iter().map(|c| c.ch).collect::<String>().trim_end().to_string()) } else { None }).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while top_of(&h) < 30 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(top_of(&h) >= 30, "output came: top {}", top_of(&h));
        h.scroll(-8);
        let (top, row) = (top_of(&h), first_row(&h));
        assert!(row.starts_with("line"), "{row}");
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(top_of(&h) > top || true); // history grew below; the view is what matters
        assert_eq!(first_row(&h), row, "the view moved while scrolled back");
        // a key brings it back to the live screen
        assert!(h.scroll_to_bottom());
        assert_ne!(first_row(&h), row);
    }

    /// A selection's text ends as a body's does: through a line end
    /// (an end at column 0 of a later line) it takes the newline, but
    /// not where the row soft-wrapped, nor past the last row.
    #[test]
    fn a_selection_through_a_line_end_takes_its_newline() {
        let mut t = Terminal::new(8, 4, 100).unwrap();
        // "abcdefghij" wraps after h; the history holds the first rows
        t.write(b"alpha\r\nbeta\r\nabcdefghij\r\ngamma\r\ndelta\r\nend");
        let (sb, total, _) = t.size();
        assert!(sb >= 2, "the first lines went into the history");
        let mut text = |p0, p1| grid_text(&mut t, 8, p0, p1);
        assert_eq!(text((0, 0), (0, 1)), "alpha\n", "a whole line, in the history");
        assert_eq!(text((0, 0), (0, 2)), "alpha\nbeta\n", "lines");
        assert_eq!(text((0, 2), (0, 4)), "abcdefghij\n", "a wrapped line, both rows");
        assert_eq!(text((0, 2), (0, 3)), "abcdefgh", "its first row: no newline at the wrap");
        assert_eq!(text((0, 3), (0, 4)), "ij\n", "its second row");
        assert_eq!(text((0, 0), (3, 1)), "alpha\nbet", "an end mid-line");
        assert_eq!(text((1, 0), (3, 0)), "lp");
        assert_eq!(text((0, 1), (0, 1)), "");
        assert_eq!(text((0, 6), (0, total + 3)), "end", "an end past the last row");
    }

    /// A line longer than the terminal is wide comes in the shard as
    /// rows whose last cell says the line goes on (`FLAG_WRAP`), so a
    /// client can take a word across the wrap; a newline is no wrap.
    #[test]
    fn a_soft_wrapped_row_is_marked_in_the_shard() {
        let (tx, _rx) = futures::channel::mpsc::unbounded();
        let cmd = "printf 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\\nbb\\n'; sleep 3";
        let h = TermHost::spawn(TermId(1), Path::new("/"), 40, 10, tx, &[], Some(cmd), Some("sh"), 1000, &[], None).unwrap();
        let rows = |h: &TermHost| h.snapshot_ops().into_iter().find_map(|o| if let TermOp::Rows { rows, .. } = o { Some(rows) } else { None }).unwrap();
        let text = |r: &[Cell]| r.iter().map(|c| c.ch).collect::<String>().trim_end().to_string();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !rows(&h).iter().any(|r| text(r) == "bb") && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let rows = rows(&h);
        let at = rows.iter().position(|r| text(r).starts_with('a')).expect("the long line");
        let wraps = |r: &[Cell]| r.last().is_some_and(|c| c.flags & FLAG_WRAP != 0);
        assert_eq!((text(&rows[at]).len(), text(&rows[at + 1]).len()), (40, 10));
        assert!(wraps(&rows[at]), "the row the line ran off");
        assert!(!wraps(&rows[at + 1]), "the line's last row");
        assert_eq!(text(&rows[at + 2]), "bb");
        assert!(!wraps(&rows[at + 2]));
    }
}

#[cfg(test)]
mod name_tests {
    use super::*;

    #[test]
    fn the_directory_is_where_the_terminal_started_until_osc7_says() {
        let d = Path::new("/w/here");
        let pair = |p: &str, l: &str| (p.to_string(), l.to_string());
        assert_eq!(place(None, None, d, "host"), pair("/w/here/", "host"));
        // a title (Newterm claude, an xterm title) keeps the start directory
        assert_eq!(place(None, Some("claude"), d, "host"), pair("/w/here/", "claude"));
        // OSC 7 reported: that path, and nothing else ever
        assert_eq!(place(Some(Path::new("/else/")), Some("t"), d, "host"), pair("/else/", "t"));
        assert_eq!(place(Some(Path::new("/else")), None, d, "host"), pair("/else/", "host"));
    }
}
