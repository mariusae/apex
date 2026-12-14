//! Looking as you type, acme's way: the query is the first `Look`'s
//! argument in a window's tag, the result the window's selection. Only
//! an argument written `Look/word` is looked for as typed; the slash says
//! so in the text (a word typed after a bare `Look ` may be a command).
//! While the caret is in that argument, every change to it looks again from
//! where the selection was when the typing began (its anchor): a letter
//! more narrows to the same place or one further on, a letter less goes
//! back; empty, the selection is where it began; nothing found, it stays,
//! and the argument is struck through. Escape ends it, the selection a
//! caret at its end and the pointer there, to edit where it found (while
//! typing, the pointer stays: the keys go where it is). ⌘F takes the
//! caret (and the pointer, as acme's moves) to the argument, making it
//! `Look/…/` (the closing slash lets it have spaces); ⌘G and ⌘⇧G
//! look for it again forwards and back, the pointer on what they find as
//! B3's is. Every place the word is in the window is
//! washed faintly while a look goes on there -- while the argument is
//! live, or the selection is one of them (after ⌘G, or B3, which puts
//! its word in the argument too); once the selection is elsewhere, the
//! marks are gone. Escape in the body while the selection is one of them
//! ends the look as Escape in the argument does, the selection a caret
//! at its end: what a look found is not cut by the key that says the
//! looking is over. (Any other selection Escape cuts, as acme's does.)
//! Escape once more, with no click or key between, empties the argument
//! (`Look//` is left): the search is cleared, as a find bar's is, and
//! its marks with it.
//!
//! A page and a terminal have no buffer to look in: a page is looked in
//! by its view, as the browser finds (its places marked there), and a
//! terminal in its screen and history, which only the host has
//! (`TermFind`), what is found its selection and the view moved to it.
//!
//! The places are in the window's scrollbar too, as ticks down its lane
//! (`lane`): every one in the text, not only those in view, each as far
//! down as it is through the text, and the one the selection is on
//! wider. A page says where its places are (`web::Looks`); of a
//! terminal's the client knows only the one found, and ticks that.

use std::rc::Rc;

use gpui::{Context, Window};

use apex_core::text::{find_all, find_match};
use apex_core::*;

use crate::app::{Acme, Backend};
use apex_server::proto::ClientMsg;

/// A look going on in a window's tag: where the body's selection was when
/// the typing began, what was last looked for, and whether it was found.
pub struct Live {
    pub window: WindowId,
    pub anchor: (usize, usize),
    /// A terminal's anchor: where its selection began, else the top of
    /// its view (`(column, history line)`).
    pub term_at: Option<(u16, u64)>,
    pub arg: String,
    pub failed: bool,
}

/// Where a Look in a window is done when it has no buffer to look in.
enum Elsewhere {
    Page,
    Term,
    /// A PDF: its text is its view's to look in (`pdf.rs`).
    Pdf,
}

impl Acme {
    /// A key in window `w`'s tag: the caret in its Look's argument, the
    /// argument changed, looked for again from the anchor; out of it, the
    /// look over.
    pub fn live_look(&mut self, w: WindowId) {
        let Some(LookArg { start, end, arg, .. }) = self.node.look_arg(w).filter(|a| a.live) else {
            if self.looking.as_ref().is_some_and(|l| l.window == w) {
                self.looking = None;
            }
            return;
        };
        let caret = self.node.selection(ViewId::Tag(w)).unwrap_or((usize::MAX, 0));
        if caret.0 != caret.1 || caret.0 < start || caret.0 > end {
            if self.looking.as_ref().is_some_and(|l| l.window == w) {
                self.looking = None;
            }
            return;
        }
        let (anchor, term_at) = match self.looking.as_ref().filter(|l| l.window == w) {
            Some(l) if l.arg == arg => return, // the caret moved, the word did not
            Some(l) => (l.anchor, l.term_at),
            None => (self.look_anchor(w), self.term_anchor(w)),
        };
        self.looking = Some(Live { window: w, anchor, term_at, arg: arg.clone(), failed: false });
        let failed = match self.elsewhere(w) {
            Some(Elsewhere::Page) => {
                self.webs.find_typed(self.node.shown(w), &arg);
                false
            }
            // from the page it was on when the typing began
            Some(Elsewhere::Pdf) => !self.pdfs.find_typed(self.node.shown(w), &arg),
            // what it finds comes back (`term_found`), and says then
            Some(Elsewhere::Term) => {
                if !arg.is_empty() {
                    self.term_look(w, &arg, false, term_at);
                }
                return;
            }
            None => !self.look_from(w, &arg, anchor, false),
        };
        if let Some(l) = self.looking.as_mut() {
            l.failed = failed;
        }
    }

    /// A window that shows what is no buffer to look in, and what is
    /// looked in instead.
    fn elsewhere(&self, w: WindowId) -> Option<Elsewhere> {
        if self.pdfs.has(self.node.shown(w)) {
            return Some(Elsewhere::Pdf);
        }
        let shows = self.node.state.window(w).ok()?.showing();
        match shows.body {
            Body::Term(_) => Some(Elsewhere::Term),
            _ if shows.is_page() => Some(Elsewhere::Page),
            _ => None,
        }
    }

    /// Where a look as it is typed in window `w` begins: its body's
    /// selection; in a PDF, the page it shows (both of the pair).
    fn look_anchor(&self, w: WindowId) -> (usize, usize) {
        let at = self.node.shown(w);
        if self.pdfs.has(at) {
            let page = self.pdfs.page(at).unwrap_or(1) as usize;
            return (page, page);
        }
        self.node.selection(self.node.body_view(w)).unwrap_or((0, 0))
    }

    /// Where a look in terminal window `w` begins: its selection's start,
    /// else the top of its view.
    fn term_anchor(&self, w: WindowId) -> Option<(u16, u64)> {
        let t = self.term_of(w)?;
        match self.term_sel {
            Some((sw, a, b)) if sw == w => {
                let a = if (a.1, a.0) <= (b.1, b.0) { a } else { b };
                Some((a.0 as u16, a.1))
            }
            _ => Some((0, self.node.state.terms.get(&t)?.top)),
        }
    }

    /// `text` looked for in terminal window `w`'s screen and history by the
    /// host (`TermFind`): from `from`, else past the selection (before it,
    /// `reverse`), else from the top of the view. An empty text is the
    /// selection's. What is found comes back to `term_found`.
    pub fn term_look(&mut self, w: WindowId, text: &str, reverse: bool, from: Option<(u16, u64)>) {
        let Some(t) = self.term_of(w) else { return };
        let sel = self.term_sel.filter(|(sw, _, _)| *sw == w).map(|(_, a, b)| if (a.1, a.0) <= (b.1, b.0) { (a, b) } else { (b, a) });
        let text = if text.is_empty() { sel.and_then(|(a, b)| self.term_grid_text(w, a, b)).unwrap_or_default() } else { text.to_string() };
        if text.is_empty() {
            return;
        }
        let top = self.node.state.terms.get(&t).map_or(0, |x| x.top);
        let from = from.unwrap_or(match (sel, reverse) {
            (Some((a, _)), true) => (a.0 as u16, a.1),
            (Some((_, b)), false) => (b.0 as u16, b.1),
            (None, _) => (0, top),
        });
        match &mut self.backend {
            Backend::Local(server) => {
                let at = server.term_find(&mut self.log, t, &text, from, reverse);
                let _ = self.node.catch_up(&self.log);
                self.term_found(t, at);
            }
            Backend::Remote(link) => link.send(&ClientMsg::TermFind { term: t, text, from, reverse }),
        }
    }

    /// What a `TermFind` found in terminal `t`: its selection, and a live
    /// look there told whether it was found.
    pub fn term_found(&mut self, t: TermId, at: Option<((u16, u64), (u16, u64))>) {
        let Some(w) = self.node.state.windows.iter().find(|(_, x)| x.body == Body::Term(t)).map(|(w, _)| *w) else { return };
        if let Some((a, b)) = at {
            self.term_sel = Some((w, (a.0 as usize, a.1), (b.0 as usize, b.1)));
            // and a tick in its scrollbar, while it is the selection
            self.term_hit = self.term_sel;
        }
        // ⌘G's, and nowhere: the key found nothing to do
        if self.look_key.take() == Some(w) && at.is_none() {
            crate::attention::beep();
        }
        if let Some(l) = self.looking.as_mut().filter(|l| l.window == w) {
            l.failed = at.is_none();
        }
    }

    /// Escape in the argument: the look over, the selection made a caret
    /// at its end and the pointer taken there, as B3's is -- the keys
    /// following it into the text, to edit where the look found.
    pub fn look_done(&mut self, w: WindowId) {
        self.looking = None;
        self.look_ended = Some(w);
        // a page's or a terminal's: what was found stays as it is
        if self.elsewhere(w).is_some() {
            self.after();
            return;
        }
        let v = self.node.body_view(w);
        let (_, q1) = self.node.selection(v).unwrap_or((0, 0));
        let _ = self.node.select(&mut self.log, v, q1, q1);
        self.node.warp = Some(apex_core::tiling::Warp::Sel(v));
        self.show_at.insert(v, (q1, 1));
        self.after();
    }

    /// Escape again, a look just ended in `w` (`look_ended`): its Look's
    /// argument emptied, `Look//` left to type the next in, and with the
    /// word gone the places it marked, in the text and down the
    /// scrollbar; a page's, a PDF's, with them. The selection and the
    /// pointer stay where the look left them. False where there was no
    /// argument to empty, and the key is whatever else it is.
    pub fn look_clear(&mut self, w: WindowId) -> bool {
        if !self.node.clear_look_arg(&mut self.log, w).unwrap_or(false) {
            return false;
        }
        match self.elsewhere(w) {
            Some(Elsewhere::Page) => self.webs.find_typed(self.node.shown(w), ""),
            Some(Elsewhere::Pdf) => {
                self.pdfs.find_typed(self.node.shown(w), "");
            }
            _ => {}
        }
        self.after();
        true
    }

    /// `arg` looked for in the body window `w` shows from `from` (forwards from its
    /// start, or back from it), selected and brought into view; empty, the
    /// selection put back at `from`. False when it is nowhere.
    fn look_from(&mut self, w: WindowId, arg: &str, from: (usize, usize), reverse: bool) -> bool {
        let v = self.node.body_view(w);
        let (q0, q1) = if arg.is_empty() {
            from
        } else {
            let Some(text) = self.node.view_buffer(v).ok().and_then(|b| self.node.state.buffer(b).ok()).map(|b| b.text.to_string()) else { return false };
            match find_match(&text, arg, from.0, reverse) {
                Some(i) => (i, i + arg.chars().count()),
                None => return false,
            }
        };
        let seltext = self.node.seltext;
        let _ = self.node.select(&mut self.log, v, q0, q1);
        // the keys stay where they were going (the tag, while typing)
        self.node.seltext = seltext.or(Some(v));
        self.show_at.insert(v, (q0, 1));
        true
    }

    /// ⌘F: the caret in the Look's argument of the subject's window (the
    /// one ringed, else the last selected in: a look changes nothing, and
    /// may go there), made `Look/…/` (`Look// ` typed first when its tag has none),
    /// the argument selected to type over, and the pointer on it. With
    /// no window to look in, a beep: a key with nothing to do says so
    /// that way, and writes nothing.
    pub fn find_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.subject(window, cx).window else {
            crate::attention::beep();
            return;
        };
        if self.node.look_arg(w).is_none() {
            let _ = self.node.select(&mut self.log, ViewId::Tag(w), 0, 0);
            let _ = self.node.insert(&mut self.log, ViewId::Tag(w), "Look// ");
        }
        let _ = self.node.make_look_live(&mut self.log, w);
        let Some(LookArg { start, end, arg, .. }) = self.node.look_arg(w) else { return };
        let _ = self.node.select(&mut self.log, ViewId::Tag(w), start, end);
        self.node.warp = Some(apex_core::tiling::Warp::Sel(ViewId::Tag(w)));
        let anchor = self.look_anchor(w);
        let term_at = self.term_anchor(w);
        self.looking = Some(Live { window: w, anchor, term_at, arg, failed: false });
        self.after();
        cx.notify();
    }

    /// ⌘L: the keys in the tag of the subject's window, the caret at its
    /// end (where a word is typed to be run: a tag ends in a space), and
    /// the pointer on it. Nothing of the tag is changed. With no window,
    /// a beep.
    pub fn tag_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tag = self.subject(window, cx).window.and_then(|w| Some((w, self.node.state.window(w).ok()?.showing().tag)));
        let Some((w, end)) = tag.and_then(|(w, tag)| Some((w, self.node.state.buffer(tag).ok()?.text.to_string().chars().count()))) else {
            crate::attention::beep();
            return;
        };
        let _ = self.node.select(&mut self.log, ViewId::Tag(w), end, end);
        self.node.warp = Some(apex_core::tiling::Warp::Sel(ViewId::Tag(w)));
        self.after();
        cx.notify();
    }

    /// ⌘G (or ⌘⇧G, `reverse`): the Look's argument looked for again in
    /// the subject's window, past the selection (or before it).
    /// With none, the selection is looked for, and is the argument then.
    /// No window, nothing to look for, or nowhere it is: a beep.
    pub fn find_next(&mut self, reverse: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.subject(window, cx).window else {
            crate::attention::beep();
            return;
        };
        let v = self.node.body_view(w);
        // a page: the browser's find, again; a terminal: the host's, past
        // its selection
        match self.elsewhere(w) {
            Some(Elsewhere::Page) => {
                let arg = self.node.look_arg(w).map(|a| a.arg).unwrap_or_default();
                self.webs.find(self.node.shown(w), &arg, reverse);
                self.after();
                cx.notify();
                return;
            }
            Some(Elsewhere::Term) => {
                let mut arg = self.node.look_arg(w).map(|a| a.arg).unwrap_or_default();
                if arg.is_empty() {
                    let sel = self.term_sel.filter(|(sw, _, _)| *sw == w).map(|(_, a, b)| if (a.1, a.0) <= (b.1, b.0) { (a, b) } else { (b, a) });
                    arg = sel.and_then(|(a, b)| self.term_grid_text(w, a, b)).unwrap_or_default();
                    let _ = self.node.set_look_arg(&mut self.log, w, &arg);
                }
                if arg.is_empty() {
                    crate::attention::beep();
                    return;
                }
                // what the host finds comes back (`term_found`), which
                // beeps for this key if it is nowhere
                self.look_key = Some(w);
                self.term_look(w, &arg, reverse, None);
                self.after();
                cx.notify();
                return;
            }
            // a PDF: its view's next find (or the one before), round from
            // the end; with no argument what is selected there, which
            // is the argument then
            Some(Elsewhere::Pdf) => {
                let at = self.node.shown(w);
                let mut arg = self.node.look_arg(w).map(|a| a.arg).unwrap_or_default();
                if arg.is_empty() {
                    arg = self.pdfs.selection(at).map(|s| crate::pdf::one_line(&s)).unwrap_or_default();
                    let _ = self.node.set_look_arg(&mut self.log, w, &arg);
                }
                let found = !arg.is_empty() && self.pdfs.find(at, &arg, reverse);
                if !found {
                    crate::attention::beep();
                }
                if let Some(l) = self.looking.as_mut().filter(|l| l.window == w) {
                    l.failed = !found;
                }
                self.after();
                cx.notify();
                return;
            }
            None => {}
        }
        let mut arg = self.node.look_arg(w).map(|a| a.arg).unwrap_or_default();
        if arg.is_empty() {
            arg = self.node.selected_text(v).unwrap_or_default();
            let _ = self.node.set_look_arg(&mut self.log, w, &arg);
        }
        if arg.is_empty() {
            crate::attention::beep();
            return;
        }
        let (q0, q1) = self.node.selection(v).unwrap_or((0, 0));
        let from = if reverse { (q0, q0) } else { (q1, q1) };
        let found = self.look_from(w, &arg, from, reverse);
        if let Some(l) = self.looking.as_mut().filter(|l| l.window == w) {
            l.failed = !found;
            l.anchor = self.node.selection(v).unwrap_or(l.anchor);
        }
        // the pointer onto what was found, as B3 takes it
        if found {
            self.node.warp = Some(apex_core::tiling::Warp::Sel(v));
        } else {
            crate::attention::beep();
        }
        self.after();
        cx.notify();
    }

    /// Where its window's Look's word is in body `at`, to be washed: every
    /// place, while a look goes on there (live, or the selection one of
    /// them); else none -- and none in a body that is not the one its
    /// window shows, which the tag's Look is not looking in. Found once a version and word, in the whole
    /// text however long it is, and kept -- and only while a look does
    /// go on: a selection that is not the word is none of its places,
    /// so typing in the body, which leaves a caret, looks for nothing.
    /// The places are the scrollbar's ticks too (`look_ticks`).
    pub fn look_marks(&mut self, at: FaceRef) -> Rc<Vec<(usize, usize)>> {
        let none = Rc::new(Vec::new());
        let w = at.window;
        if self.node.shown(w) != at {
            return none;
        }
        let Some(arg) = self.node.look_arg(w).map(|a| a.arg).filter(|a| !a.is_empty()) else { return none };
        let Some(buf) = self.node.pane(at).and_then(|x| x.body_buffer()).and_then(|b| self.node.state.buffer(b).ok()) else { return none };
        let sel = self.node.selection(at.view()).unwrap_or((0, 0));
        let live = self.looking.as_ref().is_some_and(|l| l.window == w);
        if !live && !(sel.0 < sel.1 && sel.1 <= buf.text.len() && sel.1 - sel.0 == arg.chars().count() && buf.text.slice(sel.0, sel.1) == arg) {
            return none;
        }
        let marks = match self.look_cache.get(&at) {
            Some((a, v, m)) if *a == arg && *v == buf.version => m.clone(),
            _ => {
                let m = Rc::new(find_all(&buf.text.to_string(), &arg));
                self.look_cache.insert(at, (arg, buf.version, m.clone()));
                m
            }
        };
        if live || on_mark(&marks, sel) {
            marks
        } else {
            none
        }
    }

    /// Body `w`'s `marks` (`look_marks`, places in a text of `len`
    /// runes) as ticks down its scrollbar's lane, `height` high
    /// (`lane::ticks`): every place in the text, each as far down the
    /// lane as it is through the text, which is how the bar is placed.
    /// Made once a word, a version and a lane, and kept: a frame takes
    /// them as they are.
    pub fn look_ticks(&mut self, w: FaceRef, marks: &[(usize, usize)], len: usize, height: f32, scale: f32) -> Rc<Vec<(f32, f32)>> {
        let Some((word, version, _)) = self.look_cache.get(&w) else { return Default::default() };
        let key = crate::lane::TickKey::new(word, *version, height, scale);
        self.look_ticks.entry(w).or_default().of(key, || crate::lane::ticks(marks.iter().map(|m| crate::lane::share(m.0, len)), height, scale))
    }

    /// Is body `w`'s selection what its window's look found -- one of the
    /// places its Look's word is (`look_marks`)? Escape there ends the
    /// look and cuts nothing.
    pub fn look_found(&mut self, w: FaceRef) -> bool {
        let sel = self.node.selection(w.view()).unwrap_or((0, 0));
        on_mark(&self.look_marks(w), sel)
    }

    /// Window `w`'s Look's argument, struck through: a live look that
    /// found nothing.
    pub fn look_strike(&self, w: WindowId) -> Option<(usize, usize)> {
        self.looking.as_ref().filter(|l| l.window == w && l.failed && !l.arg.is_empty())?;
        self.node.look_arg(w).map(|a| (a.start, a.end))
    }
}

/// Is the selection `sel` exactly one of `marks` (in order, as `find_all`
/// gives them)? A caret is none of them, nor is a selection that only
/// overlaps one.
pub fn on_mark(marks: &[(usize, usize)], sel: (usize, usize)) -> bool {
    sel.0 < sel.1 && marks.binary_search(&sel).is_ok()
}

#[cfg(test)]
mod tests {
    use super::on_mark;
    use apex_core::text::find_all;

    #[test]
    fn escape_ends_a_look_only_where_the_selection_is_what_it_found() {
        let text = "let word = word(words);";
        let marks = find_all(text, "word");
        assert_eq!(marks, vec![(4, 8), (11, 15), (16, 20)]);
        // what ⌘G or B3 selected: each place the word is
        for m in &marks {
            assert!(on_mark(&marks, *m), "{m:?}");
        }
        // a selection of the user's own is acme's to cut: more than the
        // word, less than it, the same length somewhere else
        assert!(!on_mark(&marks, (4, 9)), "the word and a blank");
        assert!(!on_mark(&marks, (5, 8)), "part of it");
        assert!(!on_mark(&marks, (0, 4)), "another four runes");
        // a caret is no selection, though it sits at a mark's start
        assert!(!on_mark(&marks, (4, 4)));
        // no look, no marks: nothing is what it found
        assert!(!on_mark(&[], (4, 8)));
    }
}
