//! The subject: what a key, a command or a click acts on. One rule
//! (MODEL.md): the ring and the pointer are always in the same window.
//! The mouse moved, and the ring follows it; apex moved the ring (a new
//! window, a Look, a close), and the pointer follows by a warp -- until
//! it lands, the subject is where the warp is headed.
//!
//! `decide` is the one place that says what the subject is, from where
//! the pointer is (`Place`, already resolved to what is there), where a
//! warp is taking it, what the subject was, and the last text selected
//! in. The app keeps what it said (`Acme::subject`): the ring and the
//! carets are drawn from it and every key asks it, so what is ringed is
//! what acts.

use apex_core::{TermId, ViewId, WindowId};

/// Where the pointer is, by what is there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// A text: a window's body, tag or input strip, a column's tag, the
    /// top row. `strip` is the input strip that takes what is typed over
    /// a body that is read-only (an agent's transcript).
    Text { view: ViewId, strip: Option<ViewId> },
    /// A terminal.
    Term(WindowId, TermId),
    /// A page: the keys are the page's own.
    Page(WindowId),
    /// A page's header or its scrollbar: the window's, with no text in
    /// it and none of the page's keys.
    PageEdge(WindowId),
    /// A toast, a panel, a list: the subject stays what it was.
    Overlay,
    /// No window: the ground between the cards, the sidebar, the title
    /// bar.
    Ground,
}

impl Place {
    /// The window a click here is in.
    pub fn window(self) -> Option<WindowId> {
        match self {
            Place::Text { view, .. } => view.window(),
            Place::Term(w, _) | Place::Page(w) | Place::PageEdge(w) => Some(w),
            Place::Overlay | Place::Ground => None,
        }
    }
}

/// What `decide` goes by.
#[derive(Clone, Copy, Debug)]
pub struct Inputs {
    /// Where the pointer is.
    pub place: Place,
    /// Where a warp is taking it: the pointer has been told to go, and
    /// no move there has been heard yet.
    pub heading: Option<Place>,
    /// A one-line field has the keyboard (an overlay's, a tag's being
    /// renamed).
    pub field: bool,
    /// The subject until now.
    pub was: Subject,
    /// The last text selected in.
    pub last: Option<ViewId>,
}

/// What the keys act on now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Subject {
    /// The window a command is for: the one ringed -- or, with none
    /// ringed, the last selected in, which nothing marks (`marked`).
    pub window: Option<WindowId>,
    /// `window` is ringed: the pointer is in it. What destroys or moves
    /// a window (Del, the stash), or writes its file, is done only to a
    /// marked one.
    pub marked: bool,
    /// The text with the caret, where typing goes: the strip, over a
    /// read-only body.
    pub view: Option<ViewId>,
    /// The read-only body the pointer is on while its strip has the
    /// caret: the keys that move through it or copy from it are its.
    pub over: Option<ViewId>,
    /// The terminal with the keys.
    pub term: Option<TermId>,
    /// The keys are a page's own.
    pub page: bool,
    /// A field has the keyboard: typing and the Edit menu are its, and
    /// no window is put away under it.
    pub field: bool,
    /// The pointer is on a toast or a panel, and this is what was the
    /// subject before it came there.
    pub kept: bool,
    /// The last text selected in: what a copy is taken from when no
    /// text has the caret.
    pub last: Option<ViewId>,
}

impl Subject {
    /// The window that is ringed.
    pub fn ringed(&self) -> Option<WindowId> {
        self.window.filter(|_| self.marked)
    }

    /// The text a key is for: one that changes it goes where the caret
    /// is; one that only moves through it or copies from it stays in the
    /// body the pointer is on.
    pub fn text(&self, changes: bool) -> Option<ViewId> {
        if changes {
            self.view
        } else {
            self.over.or(self.view)
        }
    }

    /// The pointer is on the strip that has the caret, not on the body
    /// above it (nor on a toast over either).
    pub fn on_strip(&self) -> Option<WindowId> {
        match self.view {
            Some(v) if v.is_input() && self.over.is_none() && !self.kept => v.window(),
            _ => None,
        }
    }
}

/// The subject, from where things are.
pub fn decide(i: Inputs) -> Subject {
    // a warp under way: where it is headed, whatever the pointer is
    // passing over or was left on
    let place = match i.heading {
        Some(to) if !matches!(to, Place::Overlay | Place::Ground) => to,
        _ => i.place,
    };
    let none = Subject::default();
    let mut s = match place {
        Place::Text { view, strip } => Subject { window: view.window(), marked: view.window().is_some(), view: Some(strip.unwrap_or(view)), over: strip.map(|_| view), ..none },
        Place::Term(w, t) => Subject { window: Some(w), marked: true, term: Some(t), ..none },
        Place::Page(w) => Subject { window: Some(w), marked: true, page: true, ..none },
        Place::PageEdge(w) => Subject { window: Some(w), marked: true, ..none },
        Place::Overlay => Subject { kept: true, ..i.was },
        Place::Ground => none,
    };
    s.field = i.field;
    s.last = i.last;
    // nothing ringed: the last window selected in, for what only looks
    // or opens something -- the one fallback there is
    if !s.marked {
        s.window = i.last.and_then(|v| v.window());
    }
    s
}

/// Does the key that says `word` want a window that is ringed? What
/// cannot be taken back, or goes to a file or comes from one, does:
/// `Del`, `Put`, `Get` (and the stash, which asks `ringed` itself). The
/// rest (`Look`, `New`, the palette) may go to the last selected in.
pub fn wants_mark(word: &str) -> bool {
    matches!(word, "Del" | "Put" | "Get")
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_core::{ColumnId, FaceRef};

    const W: WindowId = WindowId(7);
    const OTHER: WindowId = WindowId(3);
    const LAST: ViewId = ViewId::Body(OTHER);
    /// A face of `W`, showing.
    const FACE: FaceRef = FaceRef { window: W, face: Some(apex_core::FaceId(1)) };

    fn at(place: Place) -> Subject {
        decide(Inputs { place, heading: None, field: false, was: Subject::default(), last: Some(LAST) })
    }

    fn text(view: ViewId) -> Place {
        Place::Text { view, strip: None }
    }

    /// What each actor finds: the window a click at `place` is in, the
    /// one ringed, the one a key that destroys is done to, and the one a
    /// command that only looks is for.
    fn actors(place: Place, s: Subject) -> [Option<WindowId>; 4] {
        // ⌘W, ⌘S, ⌘R (`menu_command`) and ⌘M (`stash_key`)
        let destroys = ["Del", "Put", "Get"].map(|word| s.window.filter(|_| s.marked || !wants_mark(word)));
        assert!(destroys.iter().all(|w| *w == s.ringed()));
        // a command where the pointer is: B2 on a word there runs in
        // the window the word is in
        let command = match place {
            Place::Overlay => s.ringed(),
            p => p.window(),
        };
        [place.window(), s.ringed(), destroys[0], command]
    }

    #[test]
    fn what_is_ringed_is_what_a_key_a_command_and_a_click_act_on() {
        let term = TermId(2);
        // each kind of place the pointer can be: the window that is
        // ringed there, the text with the caret, the terminal with the
        // keys, whether a page has them
        let places: &[(&str, Place, Option<WindowId>, Option<ViewId>, Option<TermId>, bool)] = &[
            ("a body", text(ViewId::Body(W)), Some(W), Some(ViewId::Body(W)), None, false),
            ("a tag", text(ViewId::Tag(W)), Some(W), Some(ViewId::Tag(W)), None, false),
            ("an input strip", text(ViewId::Input(W)), Some(W), Some(ViewId::Input(W)), None, false),
            ("a read-only body over its strip", Place::Text { view: ViewId::Body(W), strip: Some(ViewId::Input(W)) }, Some(W), Some(ViewId::Input(W)), None, false),
            ("a terminal", Place::Term(W, term), Some(W), None, Some(term), false),
            ("a page", Place::Page(W), Some(W), None, None, true),
            ("a page's header", Place::PageEdge(W), Some(W), None, None, false),
            // a face showing: its body and its strip are the window's
            // texts while it does, and the ring is the window's still
            // (⌘W is `Del` in the window, all of it)
            ("a face's body", text(FACE.view()), Some(W), Some(FACE.view()), None, false),
            ("a face's input strip", text(FACE.input()), Some(W), Some(FACE.input()), None, false),
            ("a face's read-only body over its strip", Place::Text { view: FACE.view(), strip: Some(FACE.input()) }, Some(W), Some(FACE.input()), None, false),
            // (a stashed window's card peeked at is its body or its tag,
            // found as any is)
            // no window's: typed into, and no window ringed
            ("a column's tag", text(ViewId::ColTag(ColumnId(1))), None, Some(ViewId::ColTag(ColumnId(1))), None, false),
            ("the top row", text(ViewId::Top), None, Some(ViewId::Top), None, false),
            ("the ground", Place::Ground, None, None, None, false),
        ];
        for &(name, place, ringed, view, t, page) in places {
            let s = at(place);
            assert_eq!(s.ringed(), ringed, "{name}: the ring");
            assert_eq!((s.view, s.term, s.page), (view, t, page), "{name}: the keys");
            // the click, the ring, the key and the command: one window
            let [click, ring, key, command] = actors(place, s);
            assert_eq!([ring, key, command], [click; 3], "{name}");
            // and with none ringed, the one fallback: the last selected
            // in, unmarked
            if ringed.is_none() {
                assert_eq!((s.window, s.marked), (Some(OTHER), false), "{name}");
            }
        }
    }

    #[test]
    fn what_destroys_refuses_a_window_nothing_marks() {
        for place in [Place::Ground, text(ViewId::Top), text(ViewId::ColTag(ColumnId(1)))] {
            let s = at(place);
            // the last selected in is there for a Look or the palette
            assert_eq!(s.window, Some(OTHER));
            assert!(!s.marked);
            for word in ["Del", "Put", "Get"] {
                assert!(wants_mark(word) && !s.marked, "{word} on {place:?} beeps");
            }
            assert_eq!(s.ringed(), None, "and nothing is stashed");
            for word in ["Look", "New", "View", "Back"] {
                assert!(!wants_mark(word), "{word} may go to the last selected in");
            }
            // cut, paste and undo are done where the caret is, and on
            // the ground it is nowhere
            if place == Place::Ground {
                assert_eq!(s.text(true), None);
            }
        }
        // nothing selected in yet: no window at all
        let s = decide(Inputs { place: Place::Ground, heading: None, field: false, was: Subject::default(), last: None });
        assert_eq!(s, Subject::default());
    }

    #[test]
    fn over_a_read_only_body_the_strip_is_typed_into_and_the_body_copied_from() {
        let s = at(Place::Text { view: ViewId::Body(W), strip: Some(ViewId::Input(W)) });
        assert_eq!(s.text(true), Some(ViewId::Input(W)));
        assert_eq!(s.text(false), Some(ViewId::Body(W)));
        // ⌘↩ sends from the strip itself whatever is in it; from the
        // body only when something is typed (`strip_waiting`)
        assert_eq!(s.on_strip(), None);
        assert_eq!(at(text(ViewId::Input(W))).on_strip(), Some(W));
        // and so with a face's: its strip typed into, its body copied
        // from -- the views are the face's own, the window the one ringed
        let s = at(Place::Text { view: FACE.view(), strip: Some(FACE.input()) });
        assert_eq!((s.text(true), s.text(false)), (Some(FACE.input()), Some(FACE.view())));
        assert_eq!((s.on_strip(), s.ringed()), (None, Some(W)));
        assert_eq!(s.text(true).and_then(|v| v.face()), Some(FACE), "the keys are in the face");
        assert_eq!(at(text(FACE.input())).on_strip(), Some(W));
    }

    #[test]
    fn on_a_toast_the_subject_stays_what_it_was() {
        let was = at(Place::Term(W, TermId(2)));
        let s = decide(Inputs { place: Place::Overlay, heading: None, field: false, was, last: Some(LAST) });
        assert_eq!((s.ringed(), s.term, s.kept), (Some(W), Some(TermId(2)), true));
        // from the ground onto a toast: still nothing ringed
        let s = decide(Inputs { place: Place::Overlay, heading: None, field: false, was: at(Place::Ground), last: Some(LAST) });
        assert_eq!((s.ringed(), s.window, s.view), (None, Some(OTHER), None));
        // a strip's toast is not its strip
        let s = decide(Inputs { place: Place::Overlay, heading: None, field: false, was: at(text(ViewId::Input(W))), last: None });
        assert_eq!((s.view, s.on_strip()), (Some(ViewId::Input(W)), None));
    }

    #[test]
    fn a_field_with_the_keyboard_is_said_and_the_ring_stays() {
        let s = decide(Inputs { place: text(ViewId::Body(W)), heading: None, field: true, was: Subject::default(), last: None });
        assert!(s.field);
        assert_eq!(s.ringed(), Some(W));
    }

    #[test]
    fn under_a_warp_the_subject_is_where_it_is_headed() {
        // the pointer still in the window left, or passing over others
        for place in [text(ViewId::Body(OTHER)), Place::Term(OTHER, TermId(1)), Place::Ground, Place::Overlay] {
            let s = decide(Inputs { place, heading: Some(text(ViewId::Body(W))), field: false, was: at(place), last: Some(LAST) });
            assert_eq!((s.ringed(), s.view, s.term), (Some(W), Some(ViewId::Body(W)), None), "{place:?}");
            // to a terminal: the keys are its, not the text's left behind
            let s = decide(Inputs { place, heading: Some(Place::Term(W, TermId(4))), field: false, was: at(place), last: Some(LAST) });
            assert_eq!((s.ringed(), s.view, s.term), (Some(W), None, Some(TermId(4))), "{place:?}");
        }
        // a warp to nowhere (a window gone meanwhile) is none
        let s = decide(Inputs { place: text(ViewId::Tag(W)), heading: Some(Place::Ground), field: false, was: Subject::default(), last: None });
        assert_eq!(s.ringed(), Some(W));
    }
}
