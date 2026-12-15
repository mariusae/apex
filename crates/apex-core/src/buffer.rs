//! A buffer (acme's `File`): text, version, undo history, and the views
//! (selections and origins) of the windows showing it. Views live here,
//! sequenced with the edits that move them, so every replica agrees.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::ids::*;
use crate::text::Text;

/// One window's selection and scroll origin on a buffer (acme's `Text`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct View {
    pub q0: usize,
    pub q1: usize,
    pub origin: usize,
}

/// A version of a file's bytes, as the host's store has it (DESIGN.md
/// "Bytes"): its id (`apex_blob::Hash`, in hex) and how long it is.
/// What a buffer of a file that is not text holds in place of text.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Bytes {
    pub id: String,
    pub len: u64,
}

/// A mark on a page of a file's bytes (a PDF's highlight or note): the
/// page, the words it is on (none: the page's own) and what is noted of
/// them.
#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct Annot {
    pub page: u32,
    pub quote: String,
    pub note: String,
}

/// A change made on a file's bytes that is not yet in them
/// (`Buffer::made`): what it does, not the bytes it makes. The log
/// holds it as it holds an edit of a text -- there at once, undone,
/// seen by every client -- and the bytes are made of it once, to be
/// put (`Node::bake`), by a client that can.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Made {
    /// A mark more.
    Add(Annot),
    /// These marks and no others.
    Set(Vec<Annot>),
}

/// One edit as recorded for undo: what was there and what replaced it
/// -- runes, or a buffer's bytes, one version for another, or a change
/// made on them.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Rec {
    pub q0: usize,
    pub deleted: String,
    pub inserted: String,
    /// The bytes before and after, where this was a change of them.
    #[serde(default)]
    pub bytes: Option<(Bytes, Bytes)>,
    /// The change made on the bytes, where this was one (`Buffer::made`
    /// one longer; undone, one shorter).
    #[serde(default)]
    pub made: Option<Made>,
    /// The changes made on the bytes before, which `bytes` after no
    /// longer has made on it: in it (baked) or let go (Get).
    #[serde(default)]
    pub unmade: Vec<Made>,
    /// The bytes after are the file's as it changed on disk, which the
    /// buffer followed (`Buffer::follow`): as it changes again, this
    /// step goes on to what it is then.
    #[serde(default)]
    pub followed: bool,
}

impl Rec {
    fn deleted_len(&self) -> usize {
        self.deleted.chars().count()
    }
    fn inserted_len(&self) -> usize {
        self.inserted.chars().count()
    }
}

/// The edits of one command or run of typing, undone together.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Group {
    pub id: GroupId,
    pub recs: Vec<Rec>,
}

/// An outline as its provider said it (`Buffer::outline` for a text,
/// `Window::outline` for a page): whose it is, and its items in the
/// order they come. What a window's outline is, whatever its body, is
/// `Node::outline`'s to say.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Outline {
    pub by: AttachmentId,
    pub items: Vec<OutlineItem>,
    /// How its provider would have it shown (`Show`).
    #[serde(default)]
    pub show: Show,
}

/// How an outline's provider would have its list shown: the means are
/// apex's, the choice the provider's, which knows what its entries are
/// (DESIGN.md "Names", its sections). Nothing said: titles whole from
/// their starts, in a list as wide as any.
#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct Show {
    /// What its titles begin with that need be said once: the directory
    /// a diff's files share. A title that begins with it is listed
    /// without it, and it is shown once, over the list. The title is
    /// the whole of it still, to what searches or addresses by it.
    #[serde(default)]
    pub lead: Option<String>,
    /// Its entries are to be read whole: the list is made as wide as
    /// its longest needs, where there is the room.
    #[serde(default)]
    pub wide: bool,
}

/// Where an entry's title is cut when it does not fit its row: what
/// its provider says of it, which knows where it says most.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash, Serialize, Deserialize)]
pub enum Crop {
    /// Its end is cut and its start kept: prose, a command.
    #[default]
    End,
    /// Its start is cut and its end kept: a path, by its file.
    Start,
    /// Its middle is cut and both ends kept.
    Middle,
}

impl Crop {
    /// As a tool or a page writes it: `start`, `middle`, `end`.
    pub fn named(s: &str) -> Option<Crop> {
        match s {
            "end" => Some(Crop::End),
            "start" => Some(Crop::Start),
            "middle" => Some(Crop::Middle),
            _ => None,
        }
    }
}

/// One of an outline's items, the one form an outline's entry has
/// whoever says it (DESIGN.md "Names", its sections): how deep it is (1
/// the top), what it is called, and where it is; and, for a command
/// (win's, a terminal's), how it ran: when it began and ended by the
/// server's clock (ms since the epoch), and its status.
///
/// Its places -- `at`, `end`, `output` -- are in its body's own unit:
/// runes in a text, where they move with the edits; history rows in a
/// terminal, the oldest kept being 0; in a page, which has no text
/// here, `at` is the entry's place among the page's, from 0.
#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct OutlineItem {
    pub level: u8,
    pub title: String,
    pub at: usize,
    pub started: Option<u64>,
    pub ended: Option<u64>,
    pub exit: Option<i32>,
    /// A command's output: where it begins in the text, and, once it
    /// has ended, where it ends (moved with the edits as `at` is; text
    /// put in at its start goes in, as more output does, and at its end
    /// after it, as the next prompt does).
    pub output: Option<(usize, Option<usize>)>,
    /// A face's line standing for an entry of the body under it in its
    /// window (the outline lens's): that entry's place in that body's
    /// outline. Such
    /// items are no outline of their own; what is done to one (a
    /// command's dot) is done to the entry.
    pub of: Option<usize>,
    /// Where the entry's extent ends, when its provider says: a
    /// function's body's end, which is not where the next symbol
    /// starts. None, and it is reckoned: to the next entry at its level
    /// or a shallower one (`apex_edit::Outline::from_starts`). Moved
    /// with the edits as an output's end is.
    #[serde(default)]
    pub end: Option<usize>,
    /// What the entry is addressed by as a section (`@ID`; DESIGN.md
    /// "Names"), which its provider keeps the same while the text
    /// changes: a command's number since its shell began, a turn's
    /// number, a heading's slug. None: its place in the outline as it
    /// stands, from 1.
    #[serde(default)]
    pub id: Option<String>,
    /// Where its title is cut when it is too long for its row (`Crop`).
    #[serde(default)]
    pub crop: Crop,
}

/// A mark: a range of the text with a name, which an address finds it
/// by (`'NAME`; DESIGN.md "Names", its marks) and which stays on the
/// text it was set on as the text round it is edited. Sam's mark, with
/// a name: set by `k NAME`, or by `Addr` for a selection it makes a
/// reference to.
///
/// It moves as an outline's entry does (`Buffer::adjust_views`): text
/// put in before it moves it, text put in inside it is in it, and text
/// put in at either of its edges is outside it -- before its start,
/// after its end -- so that it stays what was marked. What is deleted
/// of it is gone from it, and a deletion that takes all of it leaves it
/// a caret where it was: it is not removed.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Mark {
    /// Its name: an id as a section's is, or empty, sam's one mark (`'`
    /// alone). One apex named for a reference is `m` and a number
    /// (`apex_edit::minted`).
    pub name: String,
    pub q0: usize,
    pub q1: usize,
    /// Who set it, and when by that one's clock (ms since the epoch).
    pub by: AttachmentId,
    pub at: u64,
}

/// How many marks a buffer keeps. One more set, the oldest of those
/// apex named (`m3`) goes; a mark somebody named is never dropped for
/// room, and with none of apex's to drop the new mark is refused
/// (`Node::set_mark`).
pub const MAX_MARKS: usize = 256;

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Buffer {
    pub id: BufferId,
    pub name: String,
    /// What it is: a file's text, a directory's, errors, a preview's.
    pub kind: crate::entry::WinKind,
    /// No file behind it (a transcript, a tool's window, errors, a
    /// preview): nothing to Put, nothing for Del to ask about.
    pub scratch: bool,
    pub text: Text,
    /// The version of the file's bytes it holds, for a file that is not
    /// text (`BufferOp::Bytes`): drawn as what they are, its text then
    /// nothing. Dirty, Undo, Put and Get are of these as of a text.
    #[serde(default)]
    pub bytes: Option<Bytes>,
    /// Changes made on `bytes` and not in them yet, the oldest first
    /// (`BufferOp::Made`): what is shown and put is the bytes with
    /// these made on them.
    #[serde(default)]
    pub made: Vec<Made>,
    /// Number of modifying entries applied.
    pub version: Version,
    /// Version at the last load or Put.
    pub clean_version: Version,
    pub disk_hash: Option<String>,
    /// `disk_hash` as of the last load or Put, which a change on disk
    /// (`BufferOp::Disk`) does not move: what the buffer's changes since
    /// were made from. With `disk_hash` and the content these are the
    /// three of a merge -- base, theirs, ours -- and `stale` is said of
    /// them, not kept.
    #[serde(default)]
    pub clean_hash: Option<String>,
    /// Changed, as far as Put cares, though the text may not have:
    /// acme's 1-2 chord with nothing selected. The next load or Put
    /// clears it.
    #[serde(default)]
    pub marked: bool,
    pub views: BTreeMap<ViewId, View>,
    /// An outline a tool gives the text (`BufferOp::Outline`): its
    /// symbols, a language server's, each at a place that moves with the
    /// edits as a view's dot does.
    #[serde(default)]
    pub outline: Option<Outline>,
    /// The text's marks (`BufferOp::SetMark`), in the order they were
    /// set, the oldest first; at most `MAX_MARKS`.
    #[serde(default)]
    pub marks: Vec<Mark>,
    /// The highest number a mark apex named has had here (`m3`: 3): the
    /// next is one more, so a number is never another mark's while the
    /// buffer lives.
    #[serde(default)]
    pub minted: u64,
    /// The hit list in the text, where it has had one (`crate::hits`):
    /// which run of it, and the hit it is at.
    #[serde(default)]
    pub hits: Option<crate::hits::Listed>,
    pub undo: Vec<Group>,
    pub redo: Vec<Group>,
    /// The text's content hash at `version`, worked out when asked
    /// (`dirty`), not sent or compared.
    #[serde(skip)]
    hashed: Memo,
}

/// The text's hash at one version, kept so `dirty` hashes the text once
/// per version. Nothing of the state: a copy starts without it, and two
/// buffers are alike whatever theirs hold.
#[derive(Default)]
struct Memo(std::sync::Mutex<Option<(Version, String)>>);

impl Clone for Memo {
    fn clone(&self) -> Memo {
        Memo::default()
    }
}

impl PartialEq for Memo {
    fn eq(&self, _: &Memo) -> bool {
        true
    }
}

impl std::fmt::Debug for Memo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Memo")
    }
}

/// Bound on undo history, in groups.
pub const MAX_UNDO: usize = 1000;

impl Buffer {
    pub fn new(id: BufferId, name: &str, text: impl Into<Text>, disk_hash: Option<String>) -> Buffer {
        Buffer {
            id,
            name: name.to_string(),
            kind: crate::entry::WinKind::File,
            scratch: false,
            text: text.into(),
            bytes: None,
            made: Vec::new(),
            version: 0,
            clean_version: 0,
            clean_hash: disk_hash.clone(),
            disk_hash,
            marked: false,
            views: BTreeMap::new(),
            outline: None,
            marks: Vec::new(),
            minted: 0,
            hits: None,
            undo: Vec::new(),
            redo: Vec::new(),
            hashed: Memo::default(),
        }
    }

    /// The hash of the text as the disk would have it, what `disk_hash`
    /// is compared with: a directory's names, however its columns lay
    /// them out (`listing::names`), else the text itself.
    pub fn disk_form_hash(&self) -> String {
        if let Some(b) = &self.bytes {
            // (with changes made on them they are no version yet, and
            // so not the disk's)
            return if self.made.is_empty() { b.id.clone() } else { format!("{}+{}", b.id, self.made.len()) };
        }
        if self.kind == crate::entry::WinKind::Dir {
            Text::new(&crate::listing::names(&self.text.to_string())).content_hash()
        } else {
            self.text.content_hash()
        }
    }

    /// Changed since it was loaded or put -- and not back to what is on
    /// disk: typing and undoing it all is clean again, as in acme (whose
    /// undo takes the file's sequence back to where Put left it; here the
    /// version only goes forward, and the text is held to the disk's
    /// hash instead). Marked (`marked`) is dirty whatever the text.
    pub fn dirty(&self) -> bool {
        if self.marked {
            return true;
        }
        if self.version == self.clean_version {
            return false;
        }
        self.differs()
    }

    /// The file changed on disk (or went) under what is here: the disk
    /// is no longer what this was made from (`clean_hash`), and is not
    /// what this is either. Worked out, as `dirty` is: the file back as
    /// it was, or the text made the disk's, and it is not stale.
    pub fn stale(&self) -> bool {
        self.disk_hash != self.clean_hash && self.differs()
    }

    /// The versions this names: of a file's bytes (`Bytes::id`), the
    /// one held, those Undo and Redo go to, the one it was made from
    /// and the disk's; of a text, the one it was made from. The host's store is to keep them while it does (a
    /// change not put is nowhere else, and a merge wants its base).
    pub fn versions(&self) -> Vec<&str> {
        // (a text's: what it was made from, for a Put over a file that
        // changed to merge with -- the host keeps a text it read, §9)
        let Some(b) = &self.bytes else { return self.clean_hash.as_deref().into_iter().collect() };
        let mut out = vec![b.id.as_str()];
        out.extend(self.clean_hash.as_deref());
        out.extend(self.disk_hash.as_deref());
        for r in self.undo.iter().chain(&self.redo).flat_map(|g| &g.recs) {
            if let Some((a, b)) = &r.bytes {
                out.extend([a.id.as_str(), b.id.as_str()]);
            }
        }
        out
    }

    /// The content is not the disk's (`disk_hash`; none: no file there).
    fn differs(&self) -> bool {
        let Some(disk) = &self.disk_hash else { return true };
        let mut memo = self.hashed.0.lock().unwrap_or_else(|e| e.into_inner());
        if memo.as_ref().is_none_or(|(v, _)| *v != self.version) {
            let h = self.disk_form_hash();
            // (a text's version not to be had yet, drawing: changed, as it
            // was, until it is -- and not kept)
            if h.is_empty() {
                return true;
            }
            *memo = Some((self.version, h));
        }
        memo.as_ref().is_none_or(|(_, h)| h != disk)
    }

    /// Apply a concrete edit and record it under `group`.
    pub fn edit(&mut self, q0: usize, nd: usize, text: &str, group: GroupId) {
        let rec = self.splice(q0, nd, text);
        match self.undo.last_mut() {
            Some(g) if g.id == group => g.recs.push(rec),
            _ => {
                self.undo.push(Group { id: group, recs: vec![rec] });
                if self.undo.len() > MAX_UNDO {
                    self.undo.remove(0);
                }
            }
        }
        self.redo.clear();
        self.version += 1;
    }

    /// `change` made on the bytes, a step under `group` (undone as an
    /// edit is).
    pub fn make(&mut self, change: Made, group: GroupId) {
        self.made.push(change.clone());
        self.record(Rec { q0: 0, deleted: String::new(), inserted: String::new(), bytes: None, made: Some(change), unmade: Vec::new(), followed: false }, group);
    }

    /// The group a version of the bytes with the changes made on them
    /// in it (`Node::bake`) is a step of: the last change's, so Undo
    /// after a Put takes back that change, not only the making of it.
    pub fn bake_group(&self) -> Option<GroupId> {
        self.undo.last().filter(|g| g.recs.last().is_some_and(|r| r.made.is_some())).map(|g| g.id)
    }

    /// The bytes now `bytes`, with no changes made on them, a step
    /// under `group` (undone as an edit is).
    pub fn set_bytes(&mut self, bytes: Bytes, group: GroupId) {
        let was = self.bytes.replace(bytes.clone()).unwrap_or(Bytes { id: String::new(), len: 0 });
        let unmade = std::mem::take(&mut self.made);
        self.record(Rec { q0: 0, deleted: String::new(), inserted: String::new(), bytes: Some((was, bytes)), made: None, unmade, followed: false }, group);
    }

    /// The bytes now `bytes`, the file's as it changed on disk. Nobody
    /// here made that change, and it is nothing to undo: with no step
    /// before it, it is none, and the version it was is let go of.
    /// After changes made here it is one step, under `group`, however
    /// often the file changes: Undo is back to what was made here,
    /// which the file may no longer have, and not to each the file was.
    pub fn follow(&mut self, bytes: Bytes, group: GroupId) {
        if self.undo.is_empty() && self.made.is_empty() {
            self.bytes = Some(bytes);
            self.redo.clear();
            self.version += 1;
            return;
        }
        if let Some(Rec { bytes: Some((_, now)), followed: true, .. }) = self.undo.last_mut().and_then(|g| g.recs.last_mut()) {
            *now = bytes.clone();
            self.bytes = Some(bytes);
            self.redo.clear();
            self.version += 1;
            return;
        }
        self.set_bytes(bytes, group);
        if let Some(r) = self.undo.last_mut().and_then(|g| g.recs.last_mut()) {
            r.followed = true;
        }
    }

    fn record(&mut self, rec: Rec, group: GroupId) {
        match self.undo.last_mut() {
            Some(g) if g.id == group => g.recs.push(rec),
            _ => {
                self.undo.push(Group { id: group, recs: vec![rec] });
                if self.undo.len() > MAX_UNDO {
                    self.undo.remove(0);
                }
            }
        }
        self.redo.clear();
        self.version += 1;
    }

    /// Splice the text and adjust every view; returns the record.
    fn splice(&mut self, q0: usize, nd: usize, text: &str) -> Rec {
        let q0 = q0.min(self.text.len());
        let nd = nd.min(self.text.len() - q0);
        let deleted = self.text.slice(q0, q0 + nd);
        self.text.replace(q0, nd, text);
        let ni = text.chars().count();
        self.adjust_views(q0, nd, ni);
        Rec { q0, deleted, inserted: text.to_string(), bytes: None, made: None, unmade: Vec::new(), followed: false }
    }

    /// Mark `name` set to `q0..q1` by `by` at `at`, in place of the one
    /// of that name: the newest of the marks. Over `MAX_MARKS`, the
    /// oldest of those apex named goes.
    pub fn set_mark(&mut self, name: &str, q0: usize, q1: usize, by: AttachmentId, at: u64) {
        let n = self.text.len();
        let q0 = q0.min(n);
        self.marks.retain(|m| m.name != name);
        self.marks.push(Mark { name: name.to_string(), q0, q1: q1.min(n).max(q0), by, at });
        if let Some(k) = apex_edit::minted(name) {
            self.minted = self.minted.max(k);
        }
        while self.marks.len() > MAX_MARKS {
            // (never the one just set, which is last)
            let Some(i) = self.marks[..self.marks.len() - 1].iter().position(|m| apex_edit::minted(&m.name).is_some()) else { break };
            self.marks.remove(i);
        }
    }

    /// Mark `name` taken away, if there is one.
    pub fn clear_mark(&mut self, name: &str) -> bool {
        let had = self.marks.len();
        self.marks.retain(|m| m.name != name);
        self.marks.len() != had
    }

    pub fn mark(&self, name: &str) -> Option<&Mark> {
        self.marks.iter().find(|m| m.name == name)
    }

    /// acme's `textdelete` then `textinsert` rules, for every view; and
    /// the outline's places, an item in what went at where it went, and
    /// one where text went in after it; and the marks and the hit list,
    /// by the same rule as an item and its end.
    fn adjust_views(&mut self, q0: usize, nd: usize, ni: usize) {
        let listed = self.hits.iter_mut().flat_map(|h| h.run.iter_mut().chain(h.at.iter_mut())).map(|r| (&mut r.0, &mut r.1));
        for (a, b) in self.marks.iter_mut().map(|m| (&mut m.q0, &mut m.q1)).chain(listed) {
            if nd > 0 {
                if q0 < *a {
                    *a -= nd.min(*a - q0);
                }
                if q0 < *b {
                    *b -= nd.min(*b - q0);
                }
            }
            if ni > 0 {
                // text put in at its start is before it, and at its end
                // after it; a mark that is a caret has only an end, and
                // stays before what is put in at it
                let before = q0 < *a || (q0 == *a && *a < *b);
                if q0 < *b {
                    *b += ni;
                }
                if before {
                    *a += ni;
                }
            }
        }
        if let Some(o) = self.outline.as_mut() {
            for it in &mut o.items {
                if nd > 0 && q0 < it.at {
                    it.at -= nd.min(it.at - q0);
                }
                // (text put in at an item's place is before it: the item
                // is where its symbol starts)
                if ni > 0 && q0 <= it.at {
                    it.at += ni;
                }
                // its output's ends, and its own: none moves for text
                // put in at it
                let output = it.output.as_mut().map(|(a, b)| std::iter::once(a).chain(b.as_mut()));
                {
                    for p in output.into_iter().flatten().chain(it.end.as_mut()) {
                        if nd > 0 && q0 < *p {
                            *p -= nd.min(*p - q0);
                        }
                        if ni > 0 && q0 < *p {
                            *p += ni;
                        }
                    }
                }
            }
            // a run of output all of whose text is gone is no entry (an
            // output window's: `Node::output`; what was cut of it)
            if nd > 0 && self.kind == crate::entry::WinKind::Output {
                o.items.retain(|it| it.end.is_none_or(|e| e > it.at));
            }
        }
        for v in self.views.values_mut() {
            if nd > 0 {
                if q0 < v.q0 {
                    v.q0 -= nd.min(v.q0 - q0);
                }
                if q0 < v.q1 {
                    v.q1 -= nd.min(v.q1 - q0);
                }
                if q0 + nd <= v.origin {
                    v.origin -= nd;
                } else if q0 < v.origin {
                    v.origin = q0;
                }
            }
            if ni > 0 {
                if q0 < v.q1 {
                    v.q1 += ni;
                }
                if q0 < v.q0 {
                    v.q0 += ni;
                }
                if q0 < v.origin {
                    v.origin += ni;
                }
            }
        }
    }

    /// Undo the most recent group. Returns the range of the last record
    /// restored (acme selects that) so the leader can select it, or `None`
    /// if there was nothing to undo.
    pub fn undo(&mut self) -> Option<(usize, usize)> {
        let g = self.undo.pop()?;
        let mut range = (0, 0);
        for rec in g.recs.iter().rev() {
            if let Some((was, _)) = &rec.bytes {
                self.bytes = Some(was.clone());
                self.made = rec.unmade.clone();
                continue;
            }
            if rec.made.is_some() {
                self.made.pop();
                continue;
            }
            self.text.replace(rec.q0, rec.inserted_len(), &rec.deleted);
            self.adjust_views(rec.q0, rec.inserted_len(), rec.deleted_len());
            range = (rec.q0, rec.q0 + rec.deleted_len());
        }
        self.redo.push(g);
        self.version += 1;
        Some(range)
    }

    pub fn redo(&mut self) -> Option<(usize, usize)> {
        let g = self.redo.pop()?;
        let mut range = (0, 0);
        for rec in &g.recs {
            if let Some((_, now)) = &rec.bytes {
                self.bytes = Some(now.clone());
                self.made.clear();
                continue;
            }
            if let Some(m) = &rec.made {
                self.made.push(m.clone());
                continue;
            }
            self.text.replace(rec.q0, rec.deleted_len(), &rec.inserted);
            self.adjust_views(rec.q0, rec.deleted_len(), rec.inserted_len());
            range = (rec.q0, rec.q0 + rec.inserted_len());
        }
        self.undo.push(g);
        self.version += 1;
        Some(range)
    }

    pub fn view(&self, id: ViewId) -> View {
        self.views.get(&id).copied().unwrap_or_default()
    }

    pub fn set_select(&mut self, id: ViewId, q0: usize, q1: usize) {
        let n = self.text.len();
        let v = self.views.entry(id).or_default();
        v.q0 = q0.min(n);
        v.q1 = q1.min(n).max(v.q0);
    }

    pub fn set_origin(&mut self, id: ViewId, origin: usize) {
        let n = self.text.len();
        self.views.entry(id).or_default().origin = origin.min(n);
    }

    pub fn hash_into(&self, h: &mut blake3::Hasher) {
        h.update(&self.id.0.to_le_bytes());
        h.update(self.name.as_bytes());
        h.update(&[0, self.kind as u8, self.scratch as u8]);
        self.text.hash_into(h);
        if let Some(b) = &self.bytes {
            h.update(b.id.as_bytes());
            h.update(&b.len.to_le_bytes());
        }
        for m in &self.made {
            h.update(format!("{m:?}").as_bytes());
        }
        h.update(&self.version.to_le_bytes());
        h.update(&self.clean_version.to_le_bytes());
        h.update(&[self.marked as u8]);
        if let Some(d) = &self.clean_hash {
            h.update(b"c");
            h.update(d.as_bytes());
        }
        if let Some(d) = &self.disk_hash {
            h.update(d.as_bytes());
        }
        for (id, v) in &self.views {
            h.update(format!("{id}").as_bytes());
            h.update(&v.q0.to_le_bytes());
            h.update(&v.q1.to_le_bytes());
            h.update(&v.origin.to_le_bytes());
        }
        h.update(&postcard::to_stdvec(&self.outline).unwrap_or_default());
        h.update(&postcard::to_stdvec(&(&self.marks, self.minted)).unwrap_or_default());
        for stack in [&self.undo, &self.redo] {
            h.update(&(stack.len() as u64).to_le_bytes());
            for g in stack {
                h.update(&g.id.0.to_le_bytes());
                for r in &g.recs {
                    h.update(&r.q0.to_le_bytes());
                    h.update(r.deleted.as_bytes());
                    h.update(&[0]);
                    h.update(r.inserted.as_bytes());
                    h.update(&[0]);
                    if let Some((a, b)) = &r.bytes {
                        h.update(a.id.as_bytes());
                        h.update(b.id.as_bytes());
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buf(s: &str) -> Buffer {
        Buffer::new(BufferId(1), "x", s, None)
    }

    #[test]
    fn typing_and_undoing_it_all_is_clean_again() {
        let disk = Text::new("abc").content_hash();
        let mut b = Buffer::new(BufferId(1), "x", "abc", Some(disk));
        assert!(!b.dirty());
        b.edit(1, 0, "X", GroupId(1));
        assert!(b.dirty());
        b.undo();
        assert!(!b.dirty(), "back to what is on disk");
        b.redo();
        assert!(b.dirty());
        // the same text typed again by hand is what is on disk too
        b.edit(1, 1, "", GroupId(2));
        assert!(!b.dirty());
        // with no disk to hold it to, any change is a change
        let mut n = buf("abc");
        n.edit(1, 0, "X", GroupId(1));
        n.undo();
        assert!(n.dirty());
    }

    #[test]
    fn views_follow_edits_like_acme() {
        let mut b = buf("hello world");
        let v = ViewId::Body(WindowId(1));
        b.set_select(v, 6, 11); // "world"
        b.edit(0, 0, "XX", GroupId(1)); // insert before
        assert_eq!(b.view(v), View { q0: 8, q1: 13, origin: 0 });
        b.edit(0, 2, "", GroupId(2)); // delete it again
        assert_eq!(b.view(v), View { q0: 6, q1: 11, origin: 0 });
        b.edit(11, 0, "!", GroupId(3)); // insert after: unchanged
        assert_eq!(b.view(v), View { q0: 6, q1: 11, origin: 0 });
        b.edit(8, 2, "", GroupId(4)); // delete inside: shrinks
        assert_eq!(b.view(v), View { q0: 6, q1: 9, origin: 0 });
        // insertion exactly at q0 does not move it (strict <), as in acme
        b.set_select(v, 3, 3);
        b.edit(3, 0, "abc", GroupId(5));
        assert_eq!(b.view(v), View { q0: 3, q1: 3, origin: 0 });
    }

    fn marked(s: &str, q0: usize, q1: usize) -> Buffer {
        let mut b = buf(s);
        b.set_mark("a", q0, q1, AttachmentId(1), 7);
        b
    }

    fn at(b: &Buffer) -> (usize, usize) {
        let m = b.mark("a").unwrap();
        (m.q0, m.q1)
    }

    #[test]
    fn a_mark_moves_with_text_put_in_before_it_and_not_with_text_after() {
        let mut b = marked("hello world", 6, 11); // "world"
        b.edit(0, 0, "XX", GroupId(1));
        assert_eq!(at(&b), (8, 13));
        assert_eq!(b.text.slice(8, 13), "world");
        b.edit(14, 0, "!", GroupId(2)); // past its end
        assert_eq!(at(&b), (8, 13));
        b.edit(0, 2, "", GroupId(3)); // text before it deleted
        assert_eq!(at(&b), (6, 11));
    }

    #[test]
    fn text_put_inside_a_mark_is_in_it() {
        let mut b = marked("hello world", 6, 11);
        b.edit(8, 0, "XX", GroupId(1));
        assert_eq!(at(&b), (6, 13));
        assert_eq!(b.text.slice(6, 13), "woXXrld");
    }

    #[test]
    fn text_put_at_a_marks_edges_is_outside_it() {
        // at its start, before it: the mark is still what was marked
        let mut b = marked("hello world", 6, 11);
        b.edit(6, 0, "big ", GroupId(1));
        assert_eq!(at(&b), (10, 15));
        assert_eq!(b.text.slice(10, 15), "world");
        // at its end, after it
        b.edit(15, 0, "!", GroupId(2));
        assert_eq!(at(&b), (10, 15));
        // a selection on the same range takes what is typed at its
        // start (acme's rule); a mark does not
        let v = ViewId::Body(WindowId(1));
        let mut b = marked("hello world", 6, 11);
        b.set_select(v, 6, 11);
        b.edit(6, 0, "big ", GroupId(1));
        assert_eq!((b.view(v).q0, b.view(v).q1), (6, 15));
        assert_eq!(at(&b), (10, 15));
        // a mark that is a caret stays before what is put in at it
        let mut b = marked("hello world", 5, 5);
        b.edit(5, 0, ",", GroupId(1));
        assert_eq!(at(&b), (5, 5));
    }

    #[test]
    fn a_deletion_takes_what_it_covers_from_a_mark_and_never_the_mark() {
        // part of it, from inside
        let mut b = marked("hello world", 6, 11);
        b.edit(8, 2, "", GroupId(1));
        assert_eq!(at(&b), (6, 9));
        // across its start, and across its end
        let mut b = marked("hello world", 6, 11);
        b.edit(4, 4, "", GroupId(1)); // "o wo"
        assert_eq!(at(&b), (4, 7));
        assert_eq!(b.text.slice(4, 7), "rld");
        let mut b = marked("hello world!!", 6, 11);
        b.edit(9, 3, "", GroupId(1)); // "ld!"
        assert_eq!(at(&b), (6, 9));
        // across all of it: a caret where it was, and still a mark
        let mut b = marked("hello world!!", 6, 11);
        b.edit(4, 8, "", GroupId(1));
        assert_eq!(at(&b), (4, 4));
        // undone, the text is back and the mark is the caret before it:
        // what a mark covered is not remembered
        b.undo();
        assert_eq!(b.text.to_string(), "hello world!!");
        assert_eq!(at(&b), (4, 4));
        // one replacement of all of it is a deletion and then text put
        // in at the caret left: after it
        let mut b = marked("hello world", 6, 11);
        b.edit(6, 5, "there", GroupId(1));
        assert_eq!(at(&b), (6, 6));
    }

    #[test]
    fn a_mark_is_set_replaced_and_cleared_by_its_name() {
        let mut b = marked("hello world", 0, 5);
        b.set_mark("b", 6, 11, AttachmentId(2), 8);
        assert_eq!(b.marks.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        // set again it is the newest, where it was last set, clamped to the text
        b.set_mark("a", 3, 99, AttachmentId(2), 9);
        assert_eq!(b.marks.iter().map(|m| (m.name.as_str(), m.q0, m.q1, m.by, m.at)).collect::<Vec<_>>(), [("b", 6, 11, AttachmentId(2), 8), ("a", 3, 11, AttachmentId(2), 9)]);
        assert!(b.clear_mark("b"));
        assert!(!b.clear_mark("b"));
        assert_eq!(b.marks.len(), 1);
        // the mark with no name is a mark like another
        b.set_mark("", 1, 2, AttachmentId(1), 1);
        assert_eq!(b.mark("").map(|m| (m.q0, m.q1)), Some((1, 2)));
    }

    #[test]
    fn the_cap_drops_the_oldest_mark_apex_named_and_never_one_somebody_named() {
        let mut b = buf("0123456789");
        b.set_mark("mine", 0, 1, AttachmentId(1), 0);
        for i in 1..=MAX_MARKS as u64 {
            b.set_mark(&format!("m{i}"), 1, 2, AttachmentId(1), i);
        }
        // one over: m1, the oldest of apex's, went
        assert_eq!(b.marks.len(), MAX_MARKS);
        assert!(b.mark("m1").is_none() && b.mark("m2").is_some() && b.mark("mine").is_some());
        assert_eq!(b.minted, MAX_MARKS as u64, "and its number is not given again");
        // a named one over the cap drops another of apex's
        b.set_mark("yours", 2, 3, AttachmentId(1), 0);
        assert!(b.mark("m2").is_none() && b.mark("yours").is_some());
        assert_eq!(b.marks.len(), MAX_MARKS);
        // a name of apex's form somebody set counts as apex's, and its
        // number is taken
        b.set_mark("m900", 0, 0, AttachmentId(1), 0);
        assert_eq!(b.minted, 900);
        // with none of apex's to drop, nothing is: the refusal is the
        // leader's (`Node::set_mark`)
        let mut b = buf("0123456789");
        for i in 0..=MAX_MARKS {
            b.set_mark(&format!("n{i}"), 0, 1, AttachmentId(1), 0);
        }
        assert_eq!(b.marks.len(), MAX_MARKS + 1);
    }

    /// A change made on a file's bytes is in the buffer, not the bytes:
    /// dirty at once, undone and done again as an edit is. Made into a
    /// version (a bake) it is no step of its own -- Undo after takes
    /// the change back with it -- and another version (Get) lets the
    /// changes go, which Undo brings back.
    #[test]
    fn a_change_made_on_bytes_is_the_buffers_until_it_is_baked() {
        let v = |id: &str| Bytes { id: id.into(), len: 3 };
        let add = |q: &str| Made::Add(Annot { page: 1, quote: q.into(), note: String::new() });
        let mut b = Buffer::new(BufferId(1), "/a.pdf", "", Some("one".into()));
        b.bytes = Some(v("one"));
        b.make(add("a"), GroupId(1));
        b.make(add("b"), GroupId(2));
        assert!(b.dirty() && b.bytes == Some(v("one")) && b.made == [add("a"), add("b")]);
        b.undo();
        assert_eq!(b.made, [add("a")]);
        b.undo();
        assert!(b.made.is_empty() && !b.dirty(), "back to what is on disk");
        b.redo();
        b.redo();
        assert_eq!(b.made, [add("a"), add("b")]);
        // baked: a step of the last change's, and put
        assert_eq!(b.bake_group(), Some(GroupId(2)));
        b.set_bytes(v("baked"), GroupId(2));
        assert!(b.made.is_empty() && b.bytes == Some(v("baked")) && b.undo.len() == 2);
        b.clean_version = b.version;
        b.disk_hash = Some("baked".into());
        b.clean_hash = b.disk_hash.clone();
        assert!(!b.dirty() && b.bake_group().is_none());
        b.undo();
        assert!(b.bytes == Some(v("one")) && b.made == [add("a")] && b.dirty(), "the last change and its baking, both");
        b.redo();
        assert!(b.bytes == Some(v("baked")) && b.made.is_empty() && !b.dirty());
        // another version over changes made (Get): they go, and come back
        b.make(add("c"), GroupId(3));
        b.set_bytes(v("disk"), GroupId(4));
        assert!(b.made.is_empty());
        b.undo();
        assert!(b.bytes == Some(v("baked")) && b.made == [add("c")]);
    }

    /// A file followed as it changes on disk is nothing to undo, and
    /// none of what it was is held; after a change made here it is one
    /// step however often it changes, and Undo is that change.
    #[test]
    fn a_file_followed_is_no_step_and_after_a_change_here_one() {
        let v = |id: &str| Bytes { id: id.into(), len: 3 };
        let add = |q: &str| Made::Add(Annot { page: 1, quote: q.into(), note: String::new() });
        // (as `Proposal::Reread` has it: taken, then clean)
        let mut groups = 10;
        let mut disk = |b: &mut Buffer, id: &str| {
            groups += 1;
            b.follow(v(id), GroupId(groups));
            b.clean_version = b.version;
            b.disk_hash = Some(id.into());
            b.clean_hash = b.disk_hash.clone();
        };
        let named = |b: &Buffer| {
            let mut ids: Vec<String> = b.versions().into_iter().map(str::to_string).collect();
            ids.sort();
            ids.dedup();
            ids
        };
        let mut b = Buffer::new(BufferId(1), "/a.pdf", "", Some("0".into()));
        b.bytes = Some(v("0"));
        for i in 1..=5 {
            disk(&mut b, &i.to_string());
        }
        assert!(b.version == 5 && !b.dirty() && b.undo.is_empty() && b.bytes == Some(v("5")));
        assert_eq!(named(&b), ["5"]);
        // marked, and put; then the file made anew, without the mark
        b.make(add("a"), GroupId(1));
        b.set_bytes(v("5a"), b.bake_group().unwrap());
        b.clean_version = b.version;
        b.disk_hash = Some("5a".into());
        b.clean_hash = b.disk_hash.clone();
        for i in 6..=9 {
            disk(&mut b, &i.to_string());
        }
        assert!(b.undo.len() == 2 && b.bytes == Some(v("9")) && !b.dirty());
        assert_eq!(named(&b), ["5", "5a", "9"]);
        b.undo();
        assert!(b.bytes == Some(v("5a")) && b.dirty(), "as it was marked here");
        b.redo();
        assert!(b.bytes == Some(v("9")) && !b.dirty());
        // a change made here is a step of its own, and the file's after
        // it another
        b.make(add("b"), GroupId(2));
        b.undo();
        disk(&mut b, "10");
        assert!(b.undo.len() == 2 && b.redo.is_empty());
        b.make(add("c"), GroupId(3));
        b.set_bytes(v("10c"), b.bake_group().unwrap());
        disk(&mut b, "11");
        disk(&mut b, "12");
        assert_eq!((b.undo.len(), b.bytes.clone()), (4, Some(v("12"))));
        b.undo();
        assert_eq!(b.bytes, Some(v("10c")));
        b.undo();
        assert!(b.bytes == Some(v("10")) && b.made.is_empty());
        b.undo();
        b.undo();
        assert!(b.bytes == Some(v("5")) && b.made.is_empty() && b.undo.is_empty());
    }

    #[test]
    fn bytes_are_changed_undone_and_clean_as_a_text_is() {
        let v = |id: &str| Bytes { id: id.into(), len: 3 };
        let mut b = Buffer::new(BufferId(1), "/a.pdf", "", Some("one".into()));
        b.bytes = Some(v("one"));
        assert!(!b.dirty());
        b.set_bytes(v("two"), GroupId(1));
        assert!(b.dirty() && b.bytes == Some(v("two")));
        b.undo();
        assert_eq!(b.bytes, Some(v("one")));
        assert!(!b.dirty(), "back to what is on disk");
        b.redo();
        assert_eq!(b.bytes, Some(v("two")));
        // every version it names, for the store to hold: the one held,
        // the one it was made from, the disk's, and Undo's
        b.set_bytes(v("three"), GroupId(2));
        b.undo();
        b.disk_hash = Some("theirs".into());
        assert!(b.stale());
        let mut named = b.versions();
        named.sort();
        named.dedup();
        assert_eq!(named, ["one", "theirs", "three", "two"]);
        assert_eq!(Buffer::new(BufferId(2), "/a.txt", "text", Some("h".into())).versions(), ["h"], "a text, what it was made from");
        b.clean_version = b.version;
        b.disk_hash = Some("two".into());
        assert!(!b.dirty());
    }

    #[test]
    fn undo_redo_round_trip() {
        let mut b = buf("abc");
        b.edit(1, 1, "XY", GroupId(1));
        b.edit(3, 0, "Z", GroupId(1)); // same group
        assert_eq!(b.text.to_string(), "aXYZc");
        assert_eq!(b.undo(), Some((1, 2)));
        assert_eq!(b.text.to_string(), "abc");
        assert_eq!(b.redo(), Some((3, 4))); // the last record redone
        assert_eq!(b.text.to_string(), "aXYZc");
        assert_eq!(b.version, 4);
        assert!(b.dirty());
    }

    #[test]
    fn origin_tracks_deletions() {
        let mut b = buf("0123456789");
        let v = ViewId::Body(WindowId(1));
        b.set_origin(v, 5);
        b.edit(0, 2, "", GroupId(1));
        assert_eq!(b.view(v).origin, 3);
        b.edit(2, 5, "", GroupId(2)); // deletion spans the origin
        assert_eq!(b.view(v).origin, 2);
    }
}
