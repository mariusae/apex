//! A window's outline, read in one place (DESIGN.md "Names", its
//! sections). There is one form an outline has -- a list of
//! [`OutlineItem`]s -- and one way it comes to be: a provider says it.
//!
//! | body | who says it | where it is kept |
//! |---|---|---|
//! | a text | a tool (`Proposal::Outline`): Preview a markdown file's headings, the agent tool a conversation's turns, win its commands, lsp a file's symbols | `Buffer::outline` |
//! | a terminal | the daemon, which hosts it: the commands its shell marked | `Term::marks`, each a command once it is run ([`of_marks`]) |
//! | a page | the client showing it, which alone sees the page: its headings | `Pane::outline` |
//!
//! An outline is a body's: a window's own, or a face's (`FaceRef`).
//! [`Node::outline`] is the one reader. What draws an outline, searches
//! one, or addresses a text by one asks it, and does not know which of
//! these it was. Apex reads no outline out of a text for itself: a body
//! no provider has outlined has none.

use crate::buffer::OutlineItem;
use crate::entry::{Body, PromptMark};
use crate::ids::FaceRef;
use crate::node::Node;

/// A terminal's commands as an outline's items: the one place a prompt
/// mark becomes an entry. A mark is a command once something was run at
/// it (the prompt that waits for the next is a mark and no entry). Its
/// places are history rows: `at` its prompt's, `output` where its
/// output began and, once it ended, the row it ended on. Its id is its
/// number since the terminal began (`PromptMark::seq`), which trimming
/// leaves its own. It has no `end` of its own saying: a command runs to
/// the next command's prompt, so the last has the prompt after it.
pub fn of_marks(marks: &[PromptMark]) -> Vec<OutlineItem> {
    marks
        .iter()
        .filter(|m| m.started.is_some() || m.cmd.is_some())
        .map(|m| OutlineItem {
            level: 1,
            title: m.cmd.clone().unwrap_or_default(),
            at: m.prompt as usize,
            started: m.started,
            ended: m.ended,
            exit: m.exit,
            // (a shell that marks no output's start: the row after the prompt's)
            output: (m.output.is_some() || m.end.is_some()).then(|| (m.output.unwrap_or(m.prompt + 1) as usize, m.end.map(|e| e as usize))),
            of: None,
            end: None,
            id: (m.seq > 0).then(|| m.seq.to_string()),
            crop: Default::default(),
        })
        .collect()
}

/// The items, each with an id: its provider's, or, with none, its place
/// among them from 1. The one place an entry that was given no id gets
/// one.
pub fn numbered(mut items: Vec<OutlineItem>) -> Vec<OutlineItem> {
    for (i, it) in items.iter_mut().enumerate() {
        if it.id.is_none() {
            it.id = Some((i + 1).to_string());
        }
    }
    items
}

/// An outline's items as an Edit program's sections, in a text of `len`
/// runes: their places are the text's (a terminal's host has taken its
/// rows to them first). An item's extent is to the end it says, else
/// reckoned (`apex_edit::Outline::from_starts`).
pub fn sections(items: &[OutlineItem], len: usize) -> apex_edit::Outline {
    apex_edit::Outline::from_starts(items.iter().map(|it| (it.id.clone(), it.level.max(1), it.title.clone(), it.at, it.end)), len)
}

impl Node {
    /// Body `w`'s outline, whatever the body is and whoever said it:
    /// the one reader of outlines. Its entries in order, each with an
    /// id (its provider's, or its place from 1) and its places in the
    /// body's own unit (`OutlineItem`): runes of a text, history rows
    /// of a terminal, the entry's place in a page. None where the body
    /// has none -- nobody has outlined it, or whoever did has gone.
    ///
    /// An outline is a body's, so `w` says which: a window's own, a
    /// face's, or what the window shows (`Node::shown`). A text's is
    /// its buffer's, and every body on that text has it.
    ///
    /// The Outline face's lines, which stand for the entries of the
    /// body under it (`OutlineItem::of`), are no outline of its own,
    /// and are not here.
    pub fn outline(&self, w: impl Into<FaceRef>) -> Option<Vec<OutlineItem>> {
        let w = w.into();
        let win = self.pane(w)?;
        let items: Vec<OutlineItem> = match win.body {
            Body::Term(t) => of_marks(&self.state.terms.get(&t)?.marks),
            Body::Text(_) | Body::Page(_) => self.said_outline(w)?.items.iter().filter(|it| it.of.is_none()).cloned().collect(),
        };
        (!items.is_empty()).then(|| numbered(items))
    }

    /// How body `w`'s outline is to be shown, as its provider said
    /// (`Show`): nothing said, or no outline, nothing asked.
    pub fn outline_show(&self, w: impl Into<FaceRef>) -> crate::buffer::Show {
        self.said_outline(w).map(|o| o.show.clone()).unwrap_or_default()
    }

    /// Body `w`'s outline (`Node::outline`) as one number that is
    /// another when the outline is -- its entries' places, depths,
    /// titles and how each went -- and how many entries it has. For
    /// what keeps something made from an outline and asks at every
    /// frame whether to make it again: nothing is copied to say it.
    /// None where `outline` is.
    pub fn outline_stamp(&self, w: impl Into<FaceRef>) -> Option<(u64, usize)> {
        use std::hash::{Hash, Hasher};
        let w = w.into();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let win = self.pane(w)?;
        let n = match win.body {
            Body::Term(t) => {
                let marks = self.state.terms.get(&t)?.marks.iter().filter(|m| m.started.is_some() || m.cmd.is_some());
                marks.inspect(|m| (m.prompt, m.exit, m.seq, &m.cmd).hash(&mut h)).count()
            }
            Body::Text(_) | Body::Page(_) => {
                let items = self.said_outline(w)?.items.iter().filter(|it| it.of.is_none());
                let o = self.said_outline(w)?;
                (&o.show.lead, o.show.wide).hash(&mut h);
                items.inspect(|it| (it.at, it.level, it.exit, &it.id, &it.title, it.crop).hash(&mut h)).count()
            }
        };
        (n > 0).then(|| (h.finish(), n))
    }

    /// The entry of page `w`'s outline an address means, as the page
    /// counts them (`Scroll::Outline`): what a page is gone to by. A
    /// page has no text in the session, so the one address that means
    /// anything in it is a section by its id, `@ID`; any other is said
    /// to be none, as is an id the page has not.
    pub fn page_entry(&self, w: impl Into<FaceRef>, address: &str) -> Result<u32, String> {
        let id = address.trim().strip_prefix('@').filter(|id| crate::names::is_section_id(id)).ok_or_else(|| format!("{}: a page is gone to by a section, @ID: its text is not in the session", address.trim()))?;
        let found = self.outline(w).and_then(|items| items.into_iter().find(|it| it.id.as_deref() == Some(id)));
        found.map(|it| it.at as u32).ok_or_else(|| format!("no section @{id}"))
    }

    /// Body `w`'s sections, for an Edit program run over it (`@`,
    /// `=@`): its outline (`Node::outline`) where it is a text here,
    /// with its name as a reference writes it, and its marks
    /// (`Node::marks`), which are handed in beside them. A text nobody has
    /// outlined has none; nor has a page, whose text is not in the
    /// session, nor a terminal, whose text is its host's
    /// (`Server::term_sections` makes its sections, from this outline's
    /// own conversion).
    pub fn sections(&self, w: impl Into<FaceRef>) -> apex_edit::Outline {
        let w = w.into();
        let name = self.name_of(w);
        let text = match self.pane(w).map(|x| x.body) {
            // (a file shown as itself: its outline is at its pages, not
            // in the text written on it)
            Some(Body::Text(_)) if self.kind_of(w) == crate::WinKind::Media => None,
            Some(Body::Text(b)) => self.state.buffer(b).ok().map(|b| b.text.len()),
            _ => None,
        };
        let o = match (text, self.outline(w)) {
            (Some(len), Some(items)) => sections(&items, len),
            _ => apex_edit::Outline::none(),
        };
        o.named(name).marked(self.marks(w))
    }
}
