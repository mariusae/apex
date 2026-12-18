//! A body drawn as a diff (DESIGN.md "Diffs"), in the app: what a
//! press on it does. The drawing is `text_element::diffs`; the diff as
//! read, `apex_diff::view`.
//!
//! The view is always its text and no more. The lines a diff leaves out
//! between its hunks are brought by writing them into the text, as the
//! context they are: the pill between two hunks reads the file as it is
//! now on the host and, when that is still the file the diff left
//! (`apex_diff::view::expand` checks every line the hunk has of it),
//! the text is a diff with more context. A file that has changed since
//! has no more to show, and the press beeps.

use std::sync::{Arc, Mutex};

use gpui::{Pixels, Point};

use apex_core::{BufferId, FaceRef, Loc, Pos, Version};
use apex_server::{perform, Proposal};

use crate::app::{Acme, Backend, Region, Target};
use crate::text_element::DiffExpand;

/// A file read for a pill: whose diff, as it stood, what was asked, and
/// the file's text (none: it could not be read).
type Read = (FaceRef, BufferId, Version, DiffExpand, Option<String>);

/// The files being read for pills, and those read (`Acme::diff_land`);
/// and the diffs whose outline this client has said, each as of which
/// version of its text (`Acme::diff_outlines`).
#[derive(Default)]
pub struct Reads {
    landed: Arc<Mutex<Vec<Read>>>,
    said: std::collections::HashMap<BufferId, Version>,
}

/// A diff's outline: its files, each where its header is, by its name.
/// The list is shown as a diff page's is (DESIGN.md "Names", how a list
/// is shown): what the names share said once, each cut at its start
/// where it is too long, and room made for them. A diff of one file has
/// none: there is nowhere to go.
pub fn outline(view: &apex_diff::view::View) -> (Option<Vec<apex_core::OutlineItem>>, apex_core::buffer::Show) {
    use apex_core::buffer::{Crop, Show};
    if view.files.len() < 2 {
        return (None, Show::default());
    }
    let items = view.files.iter().map(|f| apex_core::OutlineItem { level: 1, title: f.name().to_string(), at: view.lines.get(f.head).map_or(0, |l| l.start), crop: Crop::Start, ..Default::default() }).collect();
    let lead = apex_diff::shared_dir(view.files.iter().map(|f| f.name()));
    (Some(items), Show { lead: (!lead.is_empty()).then(|| lead.to_string()), wide: true })
}

thread_local! {
    /// Each diff's files as `files` read them, as of which version of
    /// its text.
    static FILES: std::cell::RefCell<std::collections::HashMap<BufferId, (Version, std::rc::Rc<Vec<(usize, String)>>)>> = Default::default();
}

/// The files of the diff in `buffer`: each where its header is, in
/// runes, by its name. Read once a version of the text, and kept for a
/// few diffs: a window's name is asked for every frame, by its tag and
/// by every list it is in.
fn files(buffer: BufferId, buf: &apex_core::buffer::Buffer) -> std::rc::Rc<Vec<(usize, String)>> {
    FILES.with(|f| {
        let mut f = f.borrow_mut();
        if let Some((v, files)) = f.get(&buffer) {
            if *v == buf.version {
                return files.clone();
            }
        }
        let view = apex_diff::view::view(&buf.text.to_string());
        let files = std::rc::Rc::new(view.files.iter().map(|x| (view.lines.get(x.head).map_or(0, |l| l.start), x.name().to_string())).collect::<Vec<_>>());
        if f.len() >= 32 {
            f.clear();
        }
        f.insert(buffer, (buf.version, files.clone()));
        files
    })
}

/// What a diff's window is called while nobody has called it anything:
/// `diff: ` and the file it is showing -- the one whose header is the
/// last at or over the top of its view, as its outline has it; the
/// first, over them all -- by its name's last part, as a file's window
/// is called. None for a body that is no diff, for a diff of no files,
/// and for a window whose label is no longer the one it was made with
/// (`apex_diff::LABEL`): that is its user's, and is what it is called.
pub fn title(node: &apex_core::Node, at: FaceRef) -> Option<String> {
    let pane = node.pane(at).filter(|p| p.diff)?;
    if pane.label().is_some_and(|l| l != apex_diff::LABEL) {
        return None;
    }
    let b = pane.body_buffer()?;
    let buf = node.state.buffer(b).ok()?;
    let files = files(b, buf);
    let line = |at: usize| buf.text.line_of(at.min(buf.text.len()));
    let top = line(buf.views.get(&at.view()).map_or(0, |v| v.origin));
    let (_, name) = files.iter().rev().find(|(start, _)| line(*start) <= top).or(files.first())?;
    Some(format!("diff: {}", crate::sidebar::split_name(name).0))
}

/// The edit that makes `old` into `new`, the least there is at one
/// place: what both begin and end with left as it is. Runes.
pub fn edit(old: &str, new: &str) -> (usize, usize, String) {
    let (a, b): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let most = a.len().min(b.len()) - head;
    let tail = a.iter().rev().zip(b.iter().rev()).take(most).take_while(|(x, y)| x == y).count();
    (head, a.len() - tail, b[head..b.len() - tail].iter().collect())
}

impl Acme {
    /// The diff's body under `pos`, and its view.
    fn diff_at(&self, pos: Point<Pixels>) -> Option<(FaceRef, apex_core::ViewId)> {
        let Some((Target::View(v), Region::Text(_))) = self.locate(pos) else { return None };
        let at = v.face().filter(|_| v.is_body())?;
        self.node.pane(at).filter(|p| p.diff)?;
        Some((at, v))
    }

    /// B1 at `pos` on a pill between a diff's hunks: more of what is
    /// not shown there is asked for -- the file read, off this thread,
    /// and the diff written with it when it lands (`diff_land`). Was
    /// the press a pill's.
    pub fn diff_press(&mut self, pos: Point<Pixels>) -> bool {
        let Some((at, v)) = self.diff_at(pos) else { return false };
        // a file's chevron: its lines shut, or shown again
        if let Some(q) = self.layouts.get(&v).and_then(|l| l.chevron_at(pos)) {
            let name = self.diff_of(at).and_then(|view| {
                let l = view.lines.iter().find(|l| l.start == q)?;
                let apex_diff::view::What::Head(f) = l.what else { return None };
                Some(view.files.get(f)?.name().to_string())
            });
            if let Some(name) = name {
                let key = (at, name);
                if !self.diff_shut.remove(&key) {
                    self.diff_shut.insert(key);
                }
            }
            return true;
        }
        let Some(ask) = self.layouts.get(&v).and_then(|l| l.pill_at(pos)) else { return false };
        let (Some(view), Some(b)) = (self.diff_of(at), self.node.pane(at).and_then(|p| p.body_buffer())) else { return true };
        let Some(version) = self.node.state.buffer(b).ok().map(|b| b.version) else { return true };
        let Some(name) = view.files.get(ask.file).and_then(|f| f.new.clone()) else {
            crate::attention::beep();
            return true;
        };
        let dir = apex_core::node::base_of(&self.node.path_of(at));
        let path = if name.starts_with('/') { name } else { format!("{dir}{name}") };
        let plane = match &self.backend {
            Backend::Remote(link) => Some(link.io_plane()),
            Backend::Local(_) => None,
        };
        let (landed, wake) = (self.diff_reads.landed.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let text = crate::hostfiles::read(plane, &path, 64 << 20, &mut |_, _| {}).ok().and_then(|(_, b)| String::from_utf8(b).ok());
            landed.lock().unwrap().push((at, b, version, ask, text));
            if let Some(wake) = wake {
                wake();
            }
        });
        true
    }

    /// The files read for pills, each written into its diff as the
    /// context it is -- when the diff is still the one the pill was
    /// pressed in, and the file still the one the diff left. Else a
    /// beep: there is no more of it to show.
    pub fn diff_land(&mut self) {
        self.diff_outlines();
        let landed = std::mem::take(&mut *self.diff_reads.landed.lock().unwrap());
        for (at, b, version, ask, file) in landed {
            let Ok(buf) = self.node.state.buffer(b) else { continue };
            if buf.version != version || self.node.pane(at).and_then(|p| p.body_buffer()) != Some(b) {
                continue;
            }
            let old = buf.text.to_string();
            match file.ok_or(String::new()).and_then(|f| apex_diff::view::expand(&old, ask.file, ask.hunk, ask.how, &f)) {
                Ok(new) if new != old => {
                    let (q0, q1, text) = edit(&old, &new);
                    perform(&mut self.node, &mut self.log, vec![Proposal::ReplaceRange { select: false, dir: None, buffer: b, version, q0, q1, text }]);
                }
                Ok(_) => {}
                Err(_) => crate::attention::beep(),
            }
        }
    }

    /// A diff's outline said to the session, as a page's is by the
    /// client showing it (`outline`): its files. Said once a version of
    /// the diff's text, and not over an outline a tool has said of it.
    fn diff_outlines(&mut self) {
        let me = self.node.attachment;
        let said = &self.diff_reads.said;
        let fresh: Vec<_> = self.diff_cache.values().filter(|(b, v, _)| said.get(b) != Some(v)).map(|(b, v, view)| (*b, *v, view.clone())).collect();
        for (b, v, view) in fresh {
            self.diff_reads.said.insert(b, v);
            let Ok(buf) = self.node.state.buffer(b) else { continue };
            if buf.outline.as_ref().is_some_and(|o| o.by != me && self.node.state.meta.attachments.contains_key(&o.by)) {
                continue;
            }
            let (items, show) = outline(&view);
            if items.is_none() && buf.outline.is_none() {
                continue;
            }
            perform(&mut self.node, &mut self.log, vec![Proposal::Outline { buffer: b, by: me, items, show }]);
        }
        let cached: std::collections::HashSet<BufferId> = self.diff_cache.values().map(|c| c.0).collect();
        self.diff_reads.said.retain(|b, _| cached.contains(b));
    }

    /// B3 at `pos` on a line's number in a diff: the file gone to, at
    /// that line of it (`text_element::diffs::target`). Was the press a
    /// number's.
    pub fn diff_goto(&mut self, pos: Point<Pixels>) -> bool {
        let Some((at, v)) = self.diff_at(pos) else { return false };
        let Some(off) = self.layouts.get(&v).and_then(|l| l.number_at(pos)) else { return false };
        let (Some(view), Some(b)) = (self.diff_of(at), self.node.pane(at).and_then(|p| p.body_buffer())) else { return true };
        let Some(n) = self.node.state.buffer(b).ok().map(|b| b.text.line_of(off.min(b.text.len()))) else { return true };
        match crate::text_element::diff_target(&view, n) {
            Some((name, line)) => {
                let dir = apex_core::node::base_of(&self.node.path_of(at));
                let name = if name.starts_with('/') { name } else { format!("{dir}{name}") };
                self.goto(Loc { session: None, name, pos: Pos::Line(line) });
            }
            None => crate::attention::beep(),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_diffs_outline_is_its_files_listed_as_paths_are() {
        use apex_core::buffer::{Crop, Show};
        let two = "diff --git a/src/a/x.rs b/src/a/x.rs\n--- a/src/a/x.rs\n+++ b/src/a/x.rs\n@@ -1 +1 @@\n-a\n+b\ndiff --git a/src/b/y.rs b/src/b/y.rs\n--- a/src/b/y.rs\n+++ b/src/b/y.rs\n@@ -1 +1 @@\n-a\n+b\n";
        let (items, show) = outline(&apex_diff::view::view(two));
        let items = items.unwrap();
        assert_eq!(items.iter().map(|i| (i.level, i.title.as_str(), i.crop)).collect::<Vec<_>>(), vec![(1, "src/a/x.rs", Crop::Start), (1, "src/b/y.rs", Crop::Start)]);
        assert_eq!(items[0].at, 0);
        assert_eq!(two.chars().skip(items[1].at).take(10).collect::<String>(), "diff --git", "each where its header is");
        assert_eq!(show, Show { lead: Some("src/".into()), wide: true });
        // one file: nowhere to go
        let one = &two[..two.find("diff --git a/src/b").unwrap()];
        assert_eq!(outline(&apex_diff::view::view(one)), (None, Show::default()));
    }

    #[test]
    fn the_edit_between_two_texts_is_the_least_at_one_place() {
        assert_eq!(edit("abcdef", "abXYef"), (2, 4, "XY".into()));
        assert_eq!(edit("abc", "abc"), (3, 3, String::new()));
        assert_eq!(edit("abc", "abcd"), (3, 3, "d".into()));
        assert_eq!(edit("abc", "xabc"), (0, 0, "x".into()));
        assert_eq!(edit("aaa", "aa"), (2, 3, String::new()), "what repeats is not counted twice");
        assert_eq!(edit("héllo", "héllö"), (4, 5, "ö".into()), "runes");
        assert_eq!(edit("", "x"), (0, 0, "x".into()));
    }
}
