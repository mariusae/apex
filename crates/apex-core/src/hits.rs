//! Hits: the places a command or a tool found, gone through one at a
//! time (DESIGN.md "Hits").
//!
//! A **hit** is a line that begins with a place, `path:line` or
//! `path:line:col` (`place`): grep's lines, a compiler's, a language
//! server's references. A **hit list** is the hits of one run -- what
//! one command printed -- or, in a window that keeps no runs, of all its
//! text. One list is the session's **current** one, and it has been
//! gone to one of its hits, or to none yet. `Next` and `Prev` go from
//! there, wherever they are run.
//!
//! What makes a list current is one of two things: it was just printed
//! (`Node::output`, `Node::errors`, a shell's command that has ended; a
//! run with no hits in it changes nothing), or one of its hits was gone
//! to (B3 on it). Nothing else does, and nothing else moves the hit it
//! is at: what is selected in the list is only what is selected.
//!
//! The session's layout says which body the list is in (`Layout::hits`),
//! and that body's buffer which part of its text the list is and the hit
//! it is at (`Buffer::hits`), both of which move with the edits: a list
//! may be pruned as it is gone through. The hits themselves are not
//! kept but read of the text. A list whose window is closed, or whose
//! text is cut, is none.
//!
//! A terminal's text is its host's, which reads a command's hits of it
//! as the command ends, or as one is gone to, and puts them in the
//! terminal's state (`Term::hits`). They change no more, so which the
//! list is at is a number, and is kept in the layout: whoever leads it
//! steps without asking the host.

use serde::{Deserialize, Serialize};

use crate::buffer::OutlineItem;
use crate::entry::{Body, BufferOp, LayoutOp, Op, WinKind};
use crate::ids::{BufferId, FaceRef, Shard};
use crate::log::Log;
use crate::node::{Node, Result};

/// The hit list in a buffer, where it has one (`Buffer::hits`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct Listed {
    /// The run it is: the range of its text. None: all the text,
    /// whatever it comes to be (a language server's diagnostics).
    pub run: Option<(usize, usize)>,
    /// The hit last gone to, its place's range: a caret where one was
    /// that has been cut. None: none yet.
    pub at: Option<(usize, usize)>,
}

/// Where the session's current list is (`Layout::hits`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Current {
    pub at: FaceRef,
    /// In a terminal, the hit last gone to: which command's (its id,
    /// `PromptMark::seq`), and which of them. Of another command than
    /// the terminal's hits are now, it says nothing.
    pub term: Option<(u64, u32)>,
}

/// The hits a terminal's command printed, as its host read them
/// (`Term::hits`).
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct TermHits {
    /// Which of the terminal's commands (`PromptMark::seq`).
    pub run: u64,
    /// The places, in order; the first `MAX_TERM_HITS` of them.
    pub places: Vec<String>,
}

/// How many of a command's hits a terminal keeps.
pub const MAX_TERM_HITS: usize = 1000;

impl TermHits {
    /// Command `run`'s, `text` being what it printed; none, none.
    pub fn of(run: u64, text: &str) -> Option<TermHits> {
        let places: Vec<String> = text.lines().filter_map(|l| place(l).map(|(a, b)| l.chars().skip(a).take(b - a).collect())).take(MAX_TERM_HITS).collect();
        (run > 0 && !places.is_empty()).then_some(TermHits { run, places })
    }
}

/// A hit: its place, and where that is in its body's text (none in a
/// terminal, whose text is its host's).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Hit {
    pub place: String,
    pub span: Option<(usize, usize)>,
}

/// The current list as it stands (`Node::hits`).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Hits {
    /// The body it is in.
    pub at: FaceRef,
    /// Its hits in order, never none.
    pub hits: Vec<Hit>,
    /// The terminal's command it is, where it is in one.
    pub run: Option<u64>,
    /// The one last gone to.
    pub now: Option<usize>,
    /// The ones `Next` and `Prev` go to: none at the list's end and its
    /// beginning.
    pub next: Option<usize>,
    pub prev: Option<usize>,
}

/// The place `line` begins with, in characters from its start: a name
/// with no blank or colon in it, a colon, a line's number, and a
/// column's after another colon when there is one. An arrow may be
/// before it, as rustc has it (`  --> src/lane.rs:12:7`). None for a
/// line that begins with anything else (prose, a run's own line,
/// `error: ...`), a time of day among them: a log is no list.
pub fn place(line: &str) -> Option<(usize, usize)> {
    let cs: Vec<char> = line.chars().collect();
    let blanks = cs.iter().take_while(|c| **c == ' ').count();
    let from = if cs[blanks..].starts_with(&['-', '-', '>', ' ']) { blanks + 4 } else { 0 };
    let name = from + cs[from..].iter().position(|c| *c == ':' || c.is_whitespace())?;
    if name == from || cs[name] != ':' || cs[from..name].iter().all(|c| c.is_ascii_digit() || matches!(c, '-' | '/' | 'T')) {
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
    Some((from, end))
}

/// The hits in `text`, each its place's range in it.
pub fn places(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        if let Some((a, b)) = place(line) {
            out.push((at + a, at + b));
        }
        at += line.chars().count();
    }
    out
}

/// Which of `places` is the one at, and which are after and before it,
/// `at` being where the list is. None yet: after it is the first, and
/// before it the last.
fn about(places: &[(usize, usize)], at: Option<(usize, usize)>) -> (Option<usize>, Option<usize>, Option<usize>) {
    let n = places.len();
    let Some((q0, q1)) = at else { return (None, (n > 0).then_some(0), n.checked_sub(1)) };
    // (a caret is where a hit was that is cut: what is there now is the
    // one after it)
    let now = if q1 > q0 { places.iter().position(|p| p.0 == q0) } else { None };
    let next = match now {
        Some(i) => Some(i + 1),
        None => places.iter().position(|p| p.0 >= q0),
    };
    (now, next.filter(|i| *i < n), places.iter().rposition(|p| p.0 < q0))
}

impl Node {
    /// The session's current hit list as it stands; none, or one with no
    /// hits left in it, is `None`.
    pub fn hits(&self) -> Option<Hits> {
        let Current { at, term } = self.state.layout.hits?;
        if let Body::Term(t) = self.pane(at)?.body {
            let TermHits { run, places } = self.state.terms.get(&t)?.hits.as_ref()?;
            let hits: Vec<Hit> = places.iter().map(|p| Hit { place: p.clone(), span: None }).collect();
            let now = term.filter(|(of, i)| of == run && (*i as usize) < hits.len()).map(|(_, i)| i as usize);
            let next = Some(now.map_or(0, |i| i + 1)).filter(|i| *i < hits.len());
            let prev = now.unwrap_or(hits.len()).checked_sub(1);
            return Some(Hits { at, hits, run: Some(*run), now, next, prev });
        }
        let b = self.listing_buffer(at)?;
        let buf = self.state.buffer(b).ok()?;
        let listed = buf.hits?;
        let len = buf.text.len();
        let (from, to) = listed.run.map_or((0, len), |(a, b)| (a.min(len), b.min(len)));
        let text = buf.text.slice(from, to.max(from));
        let found: Vec<(usize, usize)> = places(&text).into_iter().map(|(a, b)| (a + from, b + from)).collect();
        if found.is_empty() {
            return None;
        }
        let (now, next, prev) = about(&found, listed.at);
        let hits = found.into_iter().map(|(a, b)| Hit { place: buf.text.slice(a, b), span: Some((a, b)) }).collect();
        Some(Hits { at, hits, run: None, now, next, prev })
    }

    /// The buffer of body `at`, where it is a text's.
    fn listing_buffer(&self, at: FaceRef) -> Option<BufferId> {
        match self.pane(at)?.body {
            Body::Text(b) if !self.is_bytes(at) => Some(b),
            _ => None,
        }
    }

    /// `text` was just printed at `from..to` of body `at`: with a hit in
    /// it, it is the current list, none of its hits gone to yet.
    pub(crate) fn hits_printed(&mut self, log: &mut Log, at: FaceRef, from: usize, to: usize, text: &str) -> Result<()> {
        if text.split_inclusive('\n').any(|l| place(l).is_some()) {
            self.set_hits(log, at, Listed { run: Some((from, to)), at: None })?;
        }
        Ok(())
    }

    fn set_hits(&mut self, log: &mut Log, at: FaceRef, listed: Listed) -> Result<()> {
        let Some(b) = self.listing_buffer(at) else { return Ok(()) };
        if self.state.buffer(b)?.hits != Some(listed) {
            self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::Hits { hits: Some(listed) }))?;
        }
        self.hits_in(log, Current { at, term: None })
    }

    /// The current list is where `hits` says.
    pub fn hits_in(&mut self, log: &mut Log, hits: Current) -> Result<()> {
        if self.state.layout.hits != Some(hits) {
            self.append(log, Shard::Layout, Op::Layout(LayoutOp::Hits { hits: Some(hits) }))?;
        }
        Ok(())
    }

    /// Buffer `b`'s outline is now `items`, which were `was`: a command
    /// in a shell's window (win's) that is ended, and was not there so,
    /// has printed what it will.
    pub(crate) fn runs_ended(&mut self, log: &mut Log, b: BufferId, was: &[OutlineItem], items: &[OutlineItem]) -> Result<()> {
        let ended = |it: &&OutlineItem| it.started.is_some() && it.ended.is_some() && !was.iter().any(|w| w.started == it.started && w.ended.is_some());
        let Some((from, to)) = items.iter().rev().find(ended).and_then(|it| it.output).and_then(|(a, z)| Some((a, z?))) else { return Ok(()) };
        let Some(at) = self.state.windows.values().find_map(|w| w.bodies().find(|(_, p)| p.body == Body::Text(b)).map(|(at, _)| at)) else { return Ok(()) };
        let text = self.state.buffer(b)?.text.slice(from, to.max(from));
        self.hits_printed(log, at, from, to, &text)
    }

    /// `q0..q1` of body `at` was gone to (B3 there): where that is a
    /// hit's place, in what a command printed or a tool reports, the
    /// list it is in is the current one, and is at it. Whether it was.
    pub fn hit_taken(&mut self, log: &mut Log, at: FaceRef, q0: usize, q1: usize) -> Result<bool> {
        let Some(b) = self.listing_buffer(at) else { return Ok(false) };
        let text = &self.state.buffer(b)?.text;
        let Some((l0, l1)) = text.line_range(text.line_of(q0.min(text.len()))) else { return Ok(false) };
        let Some((a, z)) = place(&text.slice(l0, l1)).map(|(a, z)| (l0 + a, l0 + z)) else { return Ok(false) };
        // (a click on the line's words is about them, not the place)
        if q1 < a || q0 > z {
            return Ok(false);
        }
        let Some(run) = self.run_listing(at, b, a) else { return Ok(false) };
        self.set_hits(log, at, Listed { run, at: Some((a, z)) })?;
        Ok(true)
    }

    /// The list place `q` of body `at` is in, as `Listed::run` has it;
    /// none where the body is no listing (a file, a transcript).
    fn run_listing(&self, at: FaceRef, b: BufferId, q: usize) -> Option<Option<(usize, usize)>> {
        let buf = self.state.buffer(b).ok()?;
        let len = buf.text.len();
        // what a command printed, where the body keeps its commands: to
        // its end, or as far as it has come
        let items = self.outline(at).unwrap_or_default();
        let printed = |(i, it): (usize, &OutlineItem)| {
            let (from, end) = it.output?;
            let to = end.or(it.end).or_else(|| items.get(i + 1).map(|n| n.at)).unwrap_or(len).min(len);
            (from <= q && q < to).then_some((from, to))
        };
        if let Some(run) = items.iter().enumerate().find_map(printed) {
            return Some(Some(run));
        }
        // the list last printed here; else all a window of errors, or a
        // tool's report, has to say
        if let Some(run) = buf.hits.and_then(|h| h.run).filter(|r| r.0 <= q && q < r.1) {
            return Some(Some(run));
        }
        let report = matches!(self.kind_of(at), WinKind::Errors | WinKind::Output) || self.meta(at, crate::meta::DIAGNOSTIC).is_some();
        report.then_some(None)
    }

    /// Hit `i` of the current list is the one it is at, and is selected
    /// there, which is how the list shows it.
    pub fn hit_at(&mut self, log: &mut Log, hits: &Hits, i: usize) -> Result<()> {
        if let Some(run) = hits.run {
            return self.hits_in(log, Current { at: hits.at, term: Some((run, i as u32)) });
        }
        let Some((q0, q1)) = hits.hits.get(i).and_then(|h| h.span) else { return Ok(()) };
        let Some(b) = self.listing_buffer(hits.at) else { return Ok(()) };
        let run = self.state.buffer(b)?.hits.and_then(|h| h.run);
        self.set_hits(log, hits.at, Listed { run, at: Some((q0, q1)) })?;
        self.select(log, hits.at.view(), q0, q1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_that_begins_with_a_file_and_a_line_is_a_hit() {
        assert_eq!(place("src/lane.rs:12:    let x = 1;\n"), Some((0, 14)));
        assert_eq!(place("src/lane.rs:12:7: let x = 1;\n"), Some((0, 16)));
        assert_eq!(place("/abs/a b.rs:3: x\n"), None, "a name with a blank is not one word");
        assert_eq!(place("lane.rs:12\n"), Some((0, 10)));
        assert_eq!(place("  --> src/lane.rs:12:7\n"), Some((6, 22)), "rustc's");
        // a file with no line, prose, a run's own line, nothing
        for not in ["lane.rs: binary file matches\n", "error: no such thing\n", "% grep -n foo *.rs\n", ":12: x\n", "\n", "", "  --> \n", "    |\n", "  a.rs:3: x\n"] {
            assert_eq!(place(not), None, "{not:?}");
        }
        // a time, which a log's lines begin with
        for not in ["10:59:12 started\n", "2026-12-15T10:59:12 started\n", "12:34\n"] {
            assert_eq!(place(not), None, "{not:?}");
        }
    }

    #[test]
    fn next_and_prev_are_about_where_the_list_is() {
        let p = [(19, 25), (47, 55), (61, 67)];
        assert_eq!(about(&p, None), (None, Some(0), Some(2)), "none yet: the first, or the last");
        assert_eq!(about(&p, Some((19, 25))), (Some(0), Some(1), None));
        assert_eq!(about(&p, Some((47, 55))), (Some(1), Some(2), Some(0)));
        assert_eq!(about(&p, Some((61, 67))), (Some(2), None, Some(1)));
        // the one it was at is cut, and the next has come up to its place
        assert_eq!(about(&p, Some((47, 47))), (None, Some(1), Some(0)));
        assert_eq!(about(&p, Some((70, 70))), (None, None, Some(2)));
        assert_eq!(about(&[], None), (None, None, None));
    }
}
