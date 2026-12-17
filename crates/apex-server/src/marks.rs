//! A terminal's commands as its shell marks them (OSC 133), and the rows
//! they are on.
//!
//! A mark is said in history rows (`PromptMark`), and a row's number is
//! not its own: the history is pruned from the top, or emptied (`CSI 3
//! J`, which `clear` sends), a resize wraps the lines anew. So what is
//! kept of a mark is places the terminal follows (`Terminal::track`),
//! and its rows are read from them whenever the marks are to be said
//! (`settle`).
//!
//! Nor is a row its command's for good: a program erases the screen and
//! draws again on the same rows. The loop says what each erasing took
//! (`Report::Erased`), in its turn among the marks, and here a command
//! that was over goes with its prompt. The prompt that waits is drawn
//! again where the erasing began (^L), and the command that erased goes
//! on printing there, so those two are moved there.

use apex_core::PromptMark;
use ghostty_vt_sys::{Mode, Terminal};

/// The most commands kept, the latest.
const MOST: usize = 1000;

/// The places of a mark's rows, by the terminal's numbers for them.
#[derive(Clone, Copy, Debug)]
struct Places {
    prompt: u64,
    output: Option<u64>,
    end: Option<u64>,
}

#[derive(Default)]
pub struct Marks {
    /// The commands, the latest last, their rows as `settle` last read
    /// them.
    list: Vec<PromptMark>,
    /// Each one's places, in the same order.
    at: Vec<Places>,
    /// Where the shell said its prompt ended (OSC 133;B), until the
    /// command typed there is run: what the command is read from.
    input: Option<u64>,
    /// The last place heard of: the loop may have made later ones, whose
    /// marks are still to come.
    heard: u64,
    /// How many commands have been run in the terminal since it began:
    /// the next one's number is one more (`PromptMark::seq`), whatever
    /// scrollback and marks have gone since.
    ran: u64,
}

impl Marks {
    pub fn list(&self) -> &[PromptMark] {
        &self.list
    }

    pub fn ran(&self) -> u64 {
        self.ran
    }

    /// All of them gone.
    pub fn clear(&mut self) {
        self.list.clear();
        self.at.clear();
        self.input = None;
    }

    /// OSC 133;B, at place `at`: the prompt ended.
    pub fn input(&mut self, at: u64) {
        self.heard = self.heard.max(at);
        self.input = Some(at);
    }

    /// OSC 133;A, C or D, at place `at` of `t`.
    pub fn mark(&mut self, t: &mut Terminal, kind: u8, at: u64, exit: Option<i32>, cmd: Option<String>, now_ms: u64) {
        match kind {
            b'A' => {
                self.input = None;
                self.settle(t);
                let row = t.place(at).map(|p| p.1);
                // a prompt at or above a command's: the cursor was taken
                // back over it, and this is drawn where it was (the
                // command `clear` was; a prompt marked twice). The
                // alternate screen's rows are no history's
                if let Some(row) = row.filter(|_| !t.mode(Mode::AltScreen)) {
                    while self.list.last().is_some_and(|m| m.prompt >= row) {
                        self.list.pop();
                        self.at.pop();
                    }
                }
                self.list.push(PromptMark { prompt: row.unwrap_or(0), output: None, end: None, exit: None, cmd: None, started: None, ended: None, seq: 0 });
                self.at.push(Places { prompt: at, output: None, end: None });
                // a long history keeps its latest commands
                let over = self.list.len().saturating_sub(MOST);
                self.list.drain(..over);
                self.at.drain(..over);
            }
            b'C' => {
                // what was run: as the shell said it; else what is after
                // the prompt's end, where the shell marked that (`B`);
                // else as the prompt's line reads, the prompt left off by
                // its look
                let typed = self.input.take().and_then(|i| t.place(i));
                let (Some(m), Some(p)) = (self.list.last_mut(), self.at.last_mut()) else { return };
                let row = t.place(at).map_or(m.prompt, |p| p.1);
                if let Some(p) = t.place(p.prompt) {
                    m.prompt = p.1;
                }
                let cols = t.screen().cols;
                let read = match typed {
                    _ if m.cmd.is_some() || cmd.is_some() => None,
                    Some(from) if from.1 >= m.prompt => Some(crate::term::grid_text(t, cols, from, (0, row))),
                    _ => crate::command_read(&crate::term::grid_text(t, cols, (0, m.prompt), (0, row))),
                };
                // run: the next of its terminal's commands
                if m.seq == 0 {
                    self.ran += 1;
                    m.seq = self.ran;
                }
                m.output = Some(row);
                p.output = Some(at);
                m.started = Some(now_ms);
                m.cmd = cmd.or(read).map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).or(m.cmd.take());
            }
            b'D' => {
                let (Some(m), Some(p)) = (self.list.last_mut(), self.at.last_mut()) else { return };
                if m.end.is_none() {
                    m.end = Some(t.place(at).map_or(m.prompt, |p| p.1));
                    p.end = Some(at);
                    m.exit = exit;
                    m.ended = Some(now_ms);
                }
            }
            _ => {}
        }
        // (only now: its place is a mark's, where one was made)
        self.heard = self.heard.max(at);
        self.settle(t);
    }

    /// The program erased the rows these places were on (they have been
    /// moved to where the erasing began): a command that was over, and
    /// whose prompt was there, is gone. What is left of one whose prompt
    /// was above ends where the erasing began.
    pub fn erased(&mut self, places: &[u64]) {
        if self.input.is_some_and(|i| places.contains(&i)) {
            self.input = None;
        }
        let last = self.list.len().saturating_sub(1);
        let over: Vec<bool> = (0..self.list.len()).map(|i| (i < last || self.list[i].end.is_some()) && places.contains(&self.at[i].prompt)).collect();
        self.drop_where(&over);
    }

    /// Every mark's rows read from its places, as the terminal has them
    /// now; those whose rows are no longer kept are dropped. One whose
    /// prompt went off the top with its output still coming, or still
    /// there, is what is left of it: it starts at the first row.
    pub fn settle(&mut self, t: &mut Terminal) {
        let last = self.list.len().saturating_sub(1);
        let mut over = vec![false; self.list.len()];
        for (i, (m, p)) in self.list.iter_mut().zip(&self.at).enumerate() {
            let end = p.end.and_then(|e| t.place(e)).map(|e| e.1);
            let Some(row) = t.place(p.prompt).map(|p| p.1).or(end.filter(|e| *e > 0).map(|_| 0)).or((i == last && m.end.is_none()).then_some(0)) else {
                over[i] = true;
                continue;
            };
            m.prompt = row;
            m.output = p.output.map(|o| t.place(o).map_or(row, |o| o.1));
            m.end = p.end.map(|_| end.unwrap_or(row));
        }
        self.drop_where(&over);
        // what no mark is at is followed no longer
        let used: std::collections::HashSet<u64> = self.at.iter().flat_map(|p| [Some(p.prompt), p.output, p.end]).flatten().chain(self.input).collect();
        let heard = self.heard;
        t.keep_places(|id| id > heard || used.contains(&id));
    }

    fn drop_where(&mut self, over: &[bool]) {
        if over.contains(&true) {
            let mut i = over.iter();
            self.list.retain(|_| !i.next().unwrap());
            let mut i = over.iter();
            self.at.retain(|_| !i.next().unwrap());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term_loop::{feed, scan, Report};
    use std::sync::Mutex;

    struct Term(Mutex<Terminal>, Marks);

    impl Term {
        fn new(cols: u16, rows: u16, scrollback: usize) -> Term {
            Term(Mutex::new(Terminal::new(cols, rows, scrollback).unwrap()), Marks::default())
        }

        /// What a program writes, all read at once and then heard: what
        /// is heard is behind the screen, as it is in the daemon.
        fn write(&mut self, s: &str) {
            let (bytes, labels) = scan(&mut Vec::new(), s.replace('\n', "\r\n").as_bytes());
            let mut said = Vec::new();
            feed(&self.0, &bytes, labels, &mut Vec::new(), &mut |r| said.push(r)).unwrap();
            let t = &mut self.0.lock().unwrap();
            for r in said {
                match r {
                    Report::Mark(kind, at, exit, cmd) => self.1.mark(t, kind, at, exit, cmd, 1),
                    Report::Input(at) => self.1.input(at),
                    Report::Erased(places) => self.1.erased(&places),
                    _ => {}
                }
            }
            self.1.settle(t);
        }

        /// Each command run, with the text of its prompt's row; and what
        /// it printed, where it is over.
        fn marks(&mut self) -> Vec<(String, String, Option<String>)> {
            let t = &mut self.0.lock().unwrap();
            let cols = t.screen().cols;
            let m = self.1.list().iter().filter(|m| m.seq > 0);
            m.map(|m| {
                let row = crate::term::grid_text(t, cols, (0, m.prompt), (cols, m.prompt));
                let out = m.end.map(|e| crate::term::grid_text(t, cols, (0, m.output.unwrap()), (0, e)));
                (m.cmd.clone().unwrap_or_default(), row.trim_end().to_string(), out)
            })
            .collect()
        }
    }

    const A: &str = "\x1b]133;A\x07";
    const B: &str = "\x1b]133;B\x07";
    /// `clear`, as ncurses has it for xterm and for ghostty.
    const CLEAR: &str = "\x1b[H\x1b[2J\x1b[3J";

    fn prompt() -> String {
        format!("{A}\x1b[J$ {B}")
    }

    fn run(cmd: &str, out: &str) -> String {
        format!("{cmd}\n\x1b]133;C\x07{out}\x1b]133;D;0\x07{}", prompt())
    }

    fn is(cmd: &str, out: &str) -> (String, String, Option<String>) {
        (cmd.into(), format!("$ {cmd}"), Some(out.into()))
    }

    #[test]
    fn commands_go_with_the_screen_they_were_cleared_from() {
        let mut t = Term::new(20, 6, 100);
        t.write(&prompt());
        t.write(&run("one", "1\n"));
        t.write(&run("two", "2\n"));
        assert_eq!(t.marks(), [is("one", "1\n"), is("two", "2\n")]);
        // `clear`: its own prompt too is gone, and the next command is
        // marked where it is
        for clear in [CLEAR, "\x1b[H\x1b[2J", "\x1b[H\x1b[J", "\x1b[2J\x1b[H", "\x1bc"] {
            t.write(&run("clear", clear));
            assert_eq!(t.marks(), [], "{clear:?}");
            t.write(&run("three", "3\n"));
            assert_eq!(t.marks(), [is("three", "3\n")], "{clear:?}");
        }
        assert_eq!(t.1.ran(), 12, "the numbers go on");
    }

    #[test]
    fn a_clear_heard_with_what_is_around_it_is_taken_in_its_turn() {
        let mut t = Term::new(20, 6, 100);
        t.write(&[prompt(), run("one", "1\n"), run("clear", CLEAR), run("two", "2\n"), run("three", "3\n")].concat());
        assert_eq!(t.marks(), [is("two", "2\n"), is("three", "3\n")]);
    }

    #[test]
    fn the_history_keeps_its_commands_where_only_the_screen_is_cleared() {
        let mut t = Term::new(20, 4, 100);
        t.write(&prompt());
        t.write(&run("one", "1\n"));
        t.write(&run("long", "a\nb\nc\nd\n"));
        // ^L, the prompt drawn again with no mark of its own: zsh's
        t.write("\x1b[H\x1b[2J$ ");
        // `long`'s prompt is in the history, and its output to there
        assert_eq!(t.marks(), [is("one", "1\n"), is("long", "a\n")]);
        t.write(&run("two", "2\n"));
        assert_eq!(t.marks(), [is("one", "1\n"), is("long", "a\n"), is("two", "2\n")]);
        // the history alone dropped
        t.write("\x1b[3J");
        assert_eq!(t.marks(), [is("two", "2\n")]);
    }

    #[test]
    fn a_program_that_clears_the_screen_goes_on_where_it_draws() {
        let mut t = Term::new(20, 5, 100);
        t.write(&prompt());
        t.write(&run("one", "1\n"));
        t.write("watch\n\x1b]133;C\x07");
        for i in 0..3 {
            t.write(&format!("{CLEAR}tick {i}\nmore\n"));
            assert_eq!(t.marks(), [("watch".into(), format!("tick {i}"), None)]);
        }
        t.write(&format!("\x1b]133;D;0\x07{}", prompt()));
        assert_eq!(t.marks(), [("watch".into(), "tick 2".into(), Some("tick 2\nmore\n".into()))]);
    }

    #[test]
    fn the_alternate_screen_leaves_the_marks_where_they_were() {
        let mut t = Term::new(20, 6, 100);
        t.write(&prompt());
        t.write(&run("one", "1\n"));
        t.write(&run("vi", "\x1b[?1049h\x1b[H\x1b[2Jtext\x1b[3;1H\x1b[J\x1b[?1049l"));
        assert_eq!(t.marks(), [is("one", "1\n"), is("vi", "")]);
    }

    #[test]
    fn marks_follow_their_rows_as_history_is_pruned_and_lines_wrap_anew() {
        let mut t = Term::new(40, 10, 200);
        t.write(&prompt());
        for i in 0..900 {
            t.write(&run(&format!("echo {i}"), &format!("{i}\n")));
        }
        let marks = t.marks();
        assert!((50..900).contains(&marks.len()), "{}", marks.len());
        for (m, i) in marks.iter().rev().zip((0..900).rev()) {
            assert_eq!(*m, is(&format!("echo {i}"), &format!("{i}\n")));
        }
        t.0.lock().unwrap().resize(6, 10);
        t.write("");
        let marks = t.marks();
        assert!(!marks.is_empty() && marks.iter().all(|m| m.1 == "$ echo" && m.0.ends_with(m.2.as_deref().unwrap().trim())), "{marks:?}");
        // one that prints more than is kept starts at the first row
        // (pages of rows this narrow are long ones)
        let lines: String = (0..40_000).map(|i| format!("{i}\n")).collect();
        t.write("seq\n\x1b]133;C\x07");
        t.write(&format!("{lines}\x1b]133;D;0\x07{}", prompt()));
        assert!(t.0.lock().unwrap().size().1 < 40_000);
        let (m, n) = (t.1.list()[0].clone(), t.1.list().len());
        assert_eq!((n, m.prompt, m.output, m.cmd.as_deref()), (2, 0, Some(0), Some("seq")));
        assert_eq!(m.end, t.1.list().last().map(|m| m.prompt));
    }

    #[test]
    fn places_no_mark_is_at_are_followed_no_longer() {
        let mut t = Term::new(20, 5, 100);
        t.write(&prompt());
        for _ in 0..50 {
            t.write(&run("clear", CLEAR));
        }
        assert_eq!(t.0.lock().unwrap().places(), 2, "the prompt's that waits: its start and its end");
    }
}
