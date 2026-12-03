//! Marks: a text's named ranges (DESIGN.md "Names", its marks), which
//! an address finds by name (`'NAME`) and which move with the text
//! (`Buffer::marks`). Set by the Edit language's `k`, and by `Addr`,
//! which marks a selection so that the reference it copies survives
//! the edits that would make a line number wrong.
//!
//! A mark is a body's, as a dot is: a window's own text's or a face's
//! (`FaceRef`), kept on the buffer, so two bodies on one text -- a file
//! and its preview drawn as a document -- have the same marks, as they
//! have the same sections. A terminal's text is its host's, and so are
//! its marks (`apex_server`'s `TermHost`); a page has no text here and
//! no marks.

use crate::buffer::MAX_MARKS;
use crate::entry::{Body, BufferOp, Op};
use crate::ids::{BufferId, FaceRef, Shard};
use crate::log::Log;
use crate::node::{CoreError, Node, Result};

/// What `Addr` does in a body (`Node::addr_of`): the whole decision,
/// made of the state and changing none of it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Addr {
    /// The reference is said as things stand, by what `Edit =@` prints:
    /// a section, a mark that is already exactly the selection, a
    /// caret's line, a page's name.
    Said(String),
    /// The selection is to be marked first, under this name, and the
    /// reference is then the mark's (`NAME:'m3`).
    Mark { name: String, q0: usize, q1: usize },
}

/// Is a reference to `q0..q1`, in a text whose sections and marks are
/// `o`'s, made by marking it first: a selection, not a caret, that is
/// exactly no section and exactly no mark anybody named? The one rule
/// for a text here and a terminal's at its host.
pub fn wants_mark(o: &apex_edit::Outline, q0: usize, q1: usize) -> bool {
    q0 != q1 && o.exactly(q0, q1).is_none() && !o.marks.iter().any(|m| !m.name.is_empty() && m.q0 == q0 && m.q1 == q1)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

impl Node {
    /// The buffer body `w`'s marks are kept on: its text's. None for a
    /// terminal, a page, and a body that is not there.
    fn marked_buffer(&self, w: FaceRef) -> Option<BufferId> {
        match self.pane(w)?.body {
            Body::Text(b) => Some(b),
            _ => None,
        }
    }

    /// Body `w`'s marks as an Edit program is handed them
    /// (`apex_edit::Outline::marks`), in the order they were set. A
    /// terminal's are its host's to say, and a page has none.
    pub fn marks(&self, w: impl Into<FaceRef>) -> Vec<apex_edit::Mark> {
        let b = self.marked_buffer(w.into()).and_then(|b| self.state.buffer(b).ok());
        b.map(|b| b.marks.iter().map(|m| apex_edit::Mark { name: m.name.clone(), q0: m.q0, q1: m.q1 }).collect()).unwrap_or_default()
    }

    /// Mark `name` of body `w` set to `q0..q1`, in place of the one of
    /// that name; the mark with no name is sam's (`'`). The text is not
    /// changed, so this is allowed where writing is not: in a document
    /// a tool keeps, as selecting in it is.
    ///
    /// A buffer keeps `MAX_MARKS`: one more drops the oldest that apex
    /// named (`m3`), and where every one was named by somebody the new
    /// mark is refused, for one of them to be taken away first.
    pub fn set_mark(&mut self, log: &mut Log, w: impl Into<FaceRef>, name: &str, q0: usize, q1: usize) -> Result<()> {
        let w = w.into();
        if !name.is_empty() && !apex_edit::is_id(name) {
            return Err(CoreError::Missing(format!("bad mark name {name}")));
        }
        let b = self.marked_buffer(w).ok_or_else(|| CoreError::Missing(format!("{}: no text to mark", self.name_of(w))))?;
        let buf = self.state.buffer(b)?;
        let full = buf.marks.len() >= MAX_MARKS && buf.mark(name).is_none() && !buf.marks.iter().any(|m| apex_edit::minted(&m.name).is_some());
        if full {
            return Err(CoreError::Missing(format!("too many marks ({MAX_MARKS}): take one away first (k -NAME)")));
        }
        let by = self.attachment;
        self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::SetMark { name: name.to_string(), q0, q1, by, at: now_ms() }))?;
        Ok(())
    }

    /// Mark `name` of body `w` taken away; whether there was one.
    pub fn clear_mark(&mut self, log: &mut Log, w: impl Into<FaceRef>, name: &str) -> Result<bool> {
        let Some(b) = self.marked_buffer(w.into()) else { return Ok(false) };
        if self.state.buffer(b)?.mark(name).is_none() {
            return Ok(false);
        }
        self.append(log, Shard::Buffer(b), Op::Buffer(BufferOp::ClearMark { name: name.to_string() }))?;
        Ok(true)
    }

    /// What an Edit program's `k`s did (`apex_edit::Outcome::marks`),
    /// done to body `w`: before the program's changes are made, which
    /// then move the marks as any edit does.
    pub fn marking(&mut self, log: &mut Log, w: impl Into<FaceRef>, marks: &[apex_edit::Marking]) -> Result<()> {
        let w = w.into();
        for m in marks {
            match m.range {
                Some((q0, q1)) => self.set_mark(log, w, &m.name, q0, q1)?,
                None => {
                    self.clear_mark(log, w, &m.name)?;
                }
            }
        }
        Ok(())
    }

    /// What `Addr` is to do in body `w`, of the state as it is. A caret
    /// in a section, or a selection that is exactly one, is that
    /// section (`NAME:@ID`); a selection a mark already covers exactly
    /// is that mark, so asking twice is one mark and one reference; a
    /// caret elsewhere is its line, which is what was meant; a page is
    /// its name. Any other selection is to be marked, under the next of
    /// its buffer's numbers. None for a terminal, whose host decides
    /// the same of its own text, and for a body that is not there.
    pub fn addr_of(&self, w: impl Into<FaceRef>) -> Option<Addr> {
        let w = w.into();
        let said = self.reference_of(w)?;
        let Some(b) = self.marked_buffer(w) else { return Some(Addr::Said(said)) };
        let (q0, q1) = self.selection(w.view()).unwrap_or((0, 0));
        if !wants_mark(&self.sections(w), q0, q1) {
            return Some(Addr::Said(said));
        }
        let n = self.state.buffer(b).ok()?.minted + 1;
        Some(Addr::Mark { name: format!("m{n}"), q0, q1 })
    }

    /// `Addr` in body `w`: the reference to what is selected there,
    /// the selection marked first where `addr_of` says to. Where the
    /// mark cannot be set (the buffer is another's to write, or full of
    /// named marks) the reference is the range as it stands.
    pub fn addr(&mut self, log: &mut Log, w: impl Into<FaceRef>) -> Option<String> {
        let w = w.into();
        match self.addr_of(w)? {
            Addr::Said(r) => Some(r),
            Addr::Mark { name, q0, q1 } => {
                let _ = self.set_mark(log, w, &name, q0, q1);
                self.reference_of(w)
            }
        }
    }
}
