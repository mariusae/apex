//! A window's outline as it is shown and gone to: what the scrollbar's
//! outline lists and what a tool reads (`apex_tool::Tool::outline`) to
//! compose outlines of its own -- the outline lens (`apex tool
//! outline`), say.
//!
//! What the outline *is* is not decided here. `Node::outline`
//! (`apex_core::outline`) is the one reader of outlines, whoever said
//! them: a tool a text's, the daemon a terminal's commands, the client
//! showing it a page's headings. `of` is that outline with the words a
//! list shows beside an entry -- a command's when and how long -- and
//! each entry's place in the terms `reveal` goes back to (`At`): a
//! place in the text, which moves with the edits; a history line of
//! the terminal; the page's nth entry.

use apex_core::{Body, FaceRef, Node};

/// Where an outline's entry is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum At {
    /// A place in the text (chars).
    Text(usize),
    /// A history line of the terminal, the oldest kept being 0.
    Term(u64),
    /// The page's nth entry, as its outline counts them.
    Page(u32),
    /// A page of a file shown as itself (a PDF's), from 1.
    Sheet(u32),
}

/// One of a window's outline's entries.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Entry {
    /// How deep: 1 the top.
    pub level: u8,
    pub title: String,
    /// What else there is to say about it: a command's when and how
    /// long ("18m ago › took 2m 52s").
    pub detail: Option<String>,
    /// It went wrong: a command that failed.
    pub failed: bool,
    pub at: At,
    /// What it is addressed by as a section (`@ID`): its provider's id,
    /// or its place in the outline (`Node::outline` gives every entry
    /// one).
    pub id: Option<String>,
    /// Where its title is cut when it does not fit, as its provider
    /// said (`apex_core::buffer::Crop`).
    pub crop: apex_core::buffer::Crop,
}

/// Window `w`'s outline (`Node::outline`), as it is shown at `now_ms`
/// (milliseconds since the epoch, for a command's "18m ago"); `None`
/// when it has none. Its entries are the outline's, one for one and in
/// its order.
pub fn of(node: &Node, w: FaceRef, now_ms: u64) -> Option<Vec<Entry>> {
    let win = node.pane(w)?;
    let items = node.outline(w)?;
    let media = node.kind_of(w) == apex_core::WinKind::Media;
    let len = match win.body {
        Body::Text(b) => node.state.buffer(b).ok()?.text.len(),
        _ => 0,
    };
    let entries = items
        .into_iter()
        .map(|it| Entry {
            level: it.level.clamp(1, 4),
            detail: crate::run_said_of(it.started, it.ended, it.exit, now_ms),
            failed: it.exit.is_some_and(|x| x != 0),
            at: match win.body {
                Body::Text(_) if media => At::Sheet(it.at as u32),
                Body::Text(_) => At::Text(it.at.min(len)),
                Body::Term(_) => At::Term(it.at as u64),
                Body::Page(_) => At::Page(it.at as u32),
            },
            id: it.id,
            crop: it.crop,
            // (a command the shell did not say the words of)
            title: if it.title.is_empty() && matches!(win.body, Body::Term(_)) { "a command".into() } else { it.title },
        })
        .collect();
    Some(entries)
}

/// A command in a window's outline (a terminal's, or a text's that a
/// shell's tool keeps: win's): what was run, and where its output is.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Run {
    pub cmd: String,
    pub output: RunOutput,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum RunOutput {
    /// A text's: the output as the text has it now.
    Text(String),
    /// A terminal's: its history lines `from` to `to`, both in, which
    /// only the host has (`TermHost::text`); none when it printed nothing.
    Rows { term: apex_core::TermId, from: u64, to: u64 },
    None,
}

/// The `i`th of body `w`'s outline's entries (as `of` lists them), if
/// it is a command: a terminal's, or a text's item with a run. Its output runs to its end, or, still running, to where the
/// output stands now.
pub fn run_of(node: &Node, w: FaceRef, i: usize) -> Option<Run> {
    let win = node.pane(w)?;
    // the Outline face's line: the entry it stands for, of the body
    // under it in the same window
    if let (Some(j), Some(under)) = (node.said_outline(w).and_then(|o| o.items.get(i)).and_then(|it| it.of), node.under(w)) {
        return run_of(node, under, j);
    }
    let it = node.outline(w)?.into_iter().nth(i)?;
    match win.body {
        Body::Text(b) => {
            it.started?;
            let text = &node.state.buffer(b).ok()?.text;
            let len = text.len();
            let output = match it.output {
                Some((a, end)) => {
                    let a = a.min(len);
                    let z = end.unwrap_or(len).clamp(a, len);
                    RunOutput::Text(text.slice(a, z))
                }
                None => RunOutput::None,
            };
            Some(Run { cmd: it.title, output })
        }
        Body::Term(t) => {
            let term = node.state.terms.get(&t)?;
            let from = it.output.map_or(it.at as u64 + 1, |o| o.0 as u64);
            // to the line before its end (where the next prompt is), else,
            // still running, to the last line there is
            let to = match it.output.and_then(|o| o.1) {
                Some(e) => (e as u64).checked_sub(1),
                None => term.total.checked_sub(1),
            };
            let output = match to {
                Some(to) if to >= from => RunOutput::Rows { term: t, from, to },
                _ => RunOutput::None,
            };
            Some(Run { cmd: it.title, output })
        }
        Body::Page(_) => None,
    }
}

/// A command and its output as copied: `$ ` and the command, a line,
/// then the output, its trailing blank lines left off, ending in a
/// newline (whatever the shell's prompt was).
pub fn transcript(cmd: &str, output: &str) -> String {
    let out = output.trim_end_matches(|c: char| c == '\n' || c == '\r' || c == ' ' || c == '\t');
    if out.is_empty() {
        format!("$ {cmd}\n")
    } else {
        format!("$ {cmd}\n{out}\n")
    }
}

/// Which of body `w`'s `entries` it is showing, as best the state
/// says: the last at or before the top of a text's or terminal's view.
/// A page's scroll is the client's alone, so `None` for a page.
pub fn current(node: &Node, w: FaceRef, entries: &[Entry]) -> Option<usize> {
    let win = node.pane(w)?;
    match win.body {
        Body::Text(b) => {
            let buf = node.state.buffer(b).ok()?;
            let origin = buf.views.get(&w.view()).map(|v| v.origin).unwrap_or(0).min(buf.text.len());
            let top = buf.text.line_of(origin);
            // the first entry on the line at the top counts as shown
            let first = entries.iter().position(|e| matches!(e.at, At::Text(a) if buf.text.line_of(a.min(buf.text.len())) >= top));
            match first {
                Some(i) if matches!(entries[i].at, At::Text(a) if buf.text.line_of(a.min(buf.text.len())) == top) => Some(i),
                Some(0) => Some(0),
                Some(i) => Some(i - 1),
                None => entries.len().checked_sub(1),
            }
        }
        Body::Term(t) => {
            let term = node.state.terms.get(&t)?;
            // the screen's end: the last command
            if term.top + term.rows as u64 >= term.total {
                return entries.len().checked_sub(1);
            }
            entries.iter().rposition(|e| matches!(e.at, At::Term(l) if l <= term.top)).or(Some(0))
        }
        Body::Page(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_transcript_is_dollar_the_command_then_its_output() {
        assert_eq!(transcript("make; ls", "built\nok\n\n  \n"), "$ make; ls\nbuilt\nok\n");
        assert_eq!(transcript("true", ""), "$ true\n");
        assert_eq!(transcript("echo", "no newline"), "$ echo\nno newline\n");
    }
}
