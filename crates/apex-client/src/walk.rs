//! Next and Prev: a list of places gone through one at a time.
//!
//! What a command printed is in its directory's output window
//! (`Node::output`), a run of it an entry there; and much of what is
//! asked for is a list of places -- grep's lines, a language server's
//! references, a compiler's complaints sent the same way -- each a line
//! that begins `path:line`, or `path:line:col`. B3 on one goes there.
//! `Next` goes to the one after the one last gone to, and `Prev` to the
//! one before, wherever the keys are: the list need not be in sight, and
//! there is no going back to it for each. The place gone to is selected
//! in the list, which is how the list says where the walk is, and where
//! it goes on from; a click in the list moves it.
//!
//! The walk is in one run: the one the list's selection is in, which is
//! the run last printed until the user selects in another. The list is
//! the output window last printed to or last acted in (`Acme::walked`).

use apex_core::{ExecCtx, FaceRef, Span, WinKind, WindowId};
use gpui::Context;

use crate::app::Acme;

/// How many of `line`'s characters, from its start, are a place: a name
/// with no blank or colon in it, a colon, a line's number, and a
/// column's after another colon when there is one. None for a line that
/// begins with anything else (prose, a run's own line, `error: ...`).
pub fn place(line: &str) -> Option<usize> {
    let cs: Vec<char> = line.chars().collect();
    let name = cs.iter().position(|c| *c == ':' || c.is_whitespace())?;
    if name == 0 || cs[name] != ':' {
        return None;
    }
    let digits = |from: usize| cs[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    let line_no = digits(name + 1);
    if line_no == 0 {
        return None;
    }
    let mut end = name + 1 + line_no;
    if cs.get(end) == Some(&':') {
        let col = digits(end + 1);
        if col > 0 {
            end += 1 + col;
        }
    }
    Some(end)
}

/// The place to go to next in `run` (a run's text), the list's
/// selection being `dot` (in the run's own characters; before it or
/// after it, clamped by who asks): the range of the place's text.
///
/// With a place selected -- where the walk is -- the next is the one
/// after it, or `back` the one before. With anything else selected, the
/// walk begins: forward at the first place at or after the selection's
/// start, back at the last that begins before its end (so the run just
/// printed, selected whole, begins at its first place, or its last).
/// None at the run's end.
pub fn step(run: &str, dot: (usize, usize), back: bool) -> Option<(usize, usize)> {
    let mut places = Vec::new();
    let mut at = 0;
    for line in run.split_inclusive('\n') {
        if let Some(n) = place(line) {
            places.push((at, at + n));
        }
        at += line.chars().count();
    }
    let on = places.iter().position(|p| *p == dot);
    match (on, back) {
        (Some(i), false) => places.get(i + 1).copied(),
        (Some(i), true) => i.checked_sub(1).map(|i| places[i]),
        (None, false) => places.iter().find(|p| p.0 >= dot.0).copied(),
        (None, true) => places.iter().rev().find(|p| p.0 < dot.1).copied(),
    }
}

impl Acme {
    /// The output windows as they stand, looked at after every sync:
    /// the one just printed to is the one `Next` walks.
    pub fn output_news(&mut self) {
        let ws: Vec<(WindowId, usize)> = self
            .node
            .state
            .windows
            .keys()
            .filter(|w| self.node.window_kind(**w) == WinKind::Output)
            .filter_map(|w| Some((*w, self.node.state.buffer(self.node.state.window(*w).ok()?.body_buffer()?).ok()?.text.len())))
            .collect();
        self.output_seen.retain(|w, _| ws.iter().any(|(x, _)| x == w));
        if self.walked.is_some_and(|w| !ws.iter().any(|(x, _)| *x == w)) {
            self.walked = None;
        }
        for (w, len) in ws {
            let was = self.output_seen.insert(w, len);
            if was.is_none_or(|was| len > was) {
                self.walked = Some(w);
            }
        }
    }

    /// The user acted in body `at` (B3 there, a word run there): if it
    /// is an output window, it is the one walked from now on.
    pub fn walk_here(&mut self, at: Option<FaceRef>) {
        if let Some(w) = at.filter(|at| at.face.is_none() && self.node.window_kind(at.window) == WinKind::Output).map(|at| at.window) {
            self.walked = Some(w);
        }
    }

    /// `Next`, or `Prev` (`back`), run from `ctx`: to the next place of
    /// the list being walked (`step`), which is selected there and gone
    /// to as B3 on it goes. With no list, or at its end, a beep.
    pub fn walk(&mut self, back: bool, ctx: ExecCtx, cx: &mut Context<Self>) {
        self.walk_here(ctx.at());
        let Some(w) = self.walked else { return crate::attention::beep() };
        let face = FaceRef::body(w);
        let view = face.view();
        let Some(b) = self.node.state.window(w).ok().and_then(|x| x.body_buffer()) else { return crate::attention::beep() };
        let Ok((q0, q1)) = self.node.selection(view) else { return crate::attention::beep() };
        // the run the selection is in: the last, for one after them all
        let runs: Vec<(usize, usize)> = self.node.sections(face).sections.iter().map(|s| (s.start, s.end)).collect();
        let Some(&(from, to)) = runs.iter().find(|r| r.0 <= q0 && q0 < r.1).or(runs.last()) else { return crate::attention::beep() };
        let Ok(text) = self.node.state.buffer(b).map(|b| b.text.slice(from, to)) else { return crate::attention::beep() };
        let dot = (q0.clamp(from, to) - from, q1.clamp(from, to) - from);
        let Some((p0, p1)) = step(&text, dot, back) else { return crate::attention::beep() };
        let (p0, p1) = (from + p0, from + p1);
        let place: String = text.chars().skip(p0 - from).take(p1 - p0).collect();
        let _ = self.node.select(&mut self.log, view, p0, p1);
        self.want_visible.insert(view);
        let span = Span { buffer: b, q0: p0, q1: p1 };
        self.look_at(ExecCtx::Window(w), &place, Some(span), Some(span), None, false, None);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_that_begins_with_a_file_and_a_line_is_a_place() {
        assert_eq!(place("src/lane.rs:12:    let x = 1;\n"), Some(14));
        assert_eq!(place("src/lane.rs:12:7: let x = 1;\n"), Some(16));
        assert_eq!(place("/abs/a b.rs:3: x\n"), None, "a name with a blank is not one word");
        assert_eq!(place("lane.rs:12\n"), Some(10));
        // a file with no line, prose, a run's own line, nothing
        for not in ["lane.rs: binary file matches\n", "error: no such thing\n", "% grep -n foo *.rs\n", ":12: x\n", "\n", ""] {
            assert_eq!(place(not), None, "{not:?}");
        }
        // (a number for a name is a name: `12:34` is line 34 of the file 12)
        assert_eq!(place("12:34\n"), Some(5));
    }

    #[test]
    fn next_and_prev_go_through_a_runs_places_and_stop_at_its_ends() {
        let run = "% grep -n foo *.rs\na.rs:3:foo\nwarning: skipped\nb.rs:9:2: foo\nc.rs:1:foo\n";
        let places = [(19, 25), (47, 55), (61, 67)];
        // the run just printed, its output selected: the first, or the last
        let fresh = (19, run.chars().count());
        assert_eq!(step(run, fresh, false), Some(places[0]));
        assert_eq!(step(run, fresh, true), Some(places[2]));
        // from one to the next, over what is no place, and back
        assert_eq!(step(run, places[0], false), Some(places[1]));
        assert_eq!(step(run, places[1], false), Some(places[2]));
        assert_eq!(step(run, places[2], true), Some(places[1]));
        // at an end there is no more
        assert_eq!(step(run, places[2], false), None);
        assert_eq!(step(run, places[0], true), None);
        // a click in the list moves the walk: a caret in the second
        // place's line goes on to the third, and back to the first
        assert_eq!(step(run, (50, 50), false), Some(places[2]));
        assert_eq!(step(run, (50, 50), true), Some(places[1]));
        assert_eq!(step(run, (47, 47), true), Some(places[0]));
        // a caret at the run's start: the first
        assert_eq!(step(run, (0, 0), false), Some(places[0]));
        assert_eq!(step(run, (0, 0), true), None);
        // a run with no places
        assert_eq!(step("% date\nnow\n", (7, 11), false), None);
    }
}
