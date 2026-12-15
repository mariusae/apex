//! Next, Prev and Hits: the current hit list gone through
//! (`apex_core::hits`, which says what it is, what makes a list it and
//! where it stands).
//!
//! `Next` goes to the hit after the one last gone to, and `Prev` to the
//! one before, wherever the keys are: the list need not be in sight, and
//! there is no going back to it for each. A hit is gone to as B3 on it
//! in its list goes, and is selected there. `Hits` goes to the list
//! itself. B4's menu has the three under its verbs (`hit_items`).

use apex_core::{Body, ExecCtx, FaceRef, Span, Warp, WindowId};
use apex_server::proto::ClientMsg;
use gpui::Context;

use crate::app::{Acme, Backend};
use crate::menu::Item;

/// The most runes of a place in B4's menu.
const PLACE: usize = 36;

impl Acme {
    /// B3 took `at` of body `ctx` (`sel`, where it was more than a
    /// click): on a hit, its list is the current one, and is at it.
    pub fn hit_looked_at(&mut self, ctx: ExecCtx, at: Option<Span>, sel: Option<Span>) {
        let (Some(body), Some(s)) = (ctx.at(), sel.or(at)) else { return };
        if self.node.view_buffer(body.view()).is_ok_and(|b| b == s.buffer) {
            let _ = self.node.hit_taken(&mut self.log, body, s.q0, s.q1);
        }
    }

    /// B3 in terminal `w` on the line of `chars` that starts at history
    /// line `row`, at character `at` of it: on the place it begins with,
    /// the host is told, which has the rest of what the command printed.
    pub fn term_hit_looked_at(&mut self, w: WindowId, chars: &[char], at: usize, row: u64) {
        let line: String = chars.iter().collect();
        if !apex_core::hits::place(&line).is_some_and(|(a, b)| a <= at && at < b) {
            return;
        }
        let Some(term) = self.term_of(w) else { return };
        match &mut self.backend {
            Backend::Local(server) => {
                let said = server.term_hit(&mut self.log, &self.node, term, row);
                let _ = self.node.catch_up(&self.log);
                apex_server::perform(&mut self.node, &mut self.log, said.into_iter().collect());
            }
            Backend::Remote(link) => link.send(&ClientMsg::TermHit { term, row }),
        }
    }

    /// `Next`, or `Prev` (`back`): to that hit of the current list, as
    /// B3 on it goes. With no list, or at its end, a beep.
    pub fn walk(&mut self, back: bool, cx: &mut Context<Self>) {
        let Some(hits) = self.node.hits() else { return crate::attention::beep() };
        let Some(i) = (if back { hits.prev } else { hits.next }) else { return crate::attention::beep() };
        let _ = self.node.hit_at(&mut self.log, &hits, i);
        let hit = &hits.hits[i];
        if hit.span.is_some() {
            self.want_visible.insert(hits.at.view());
        }
        let span = hit.span.and_then(|(q0, q1)| Some(Span { buffer: self.node.view_buffer(hits.at.view()).ok()?, q0, q1 }));
        self.look_at(hits.at.ctx(), &hit.place, span, span, None, false, None);
        cx.notify();
    }

    /// `Hits`: to the current list, wherever its window has been put, at
    /// the hit last gone to, or at its first.
    pub fn hits_go(&mut self, cx: &mut Context<Self>) {
        let Some(hits) = self.node.hits() else { return crate::attention::beep() };
        let FaceRef { window, .. } = hits.at;
        let i = hits.now.or(hits.next).unwrap_or(0);
        let hit = &hits.hits[i];
        let _ = self.node.reveal(&mut self.log, window);
        if let Some((q0, q1)) = hit.span {
            let view = hits.at.view();
            let _ = self.node.select(&mut self.log, view, q0, q1);
            self.node.seltext = Some(view);
            self.want_visible.insert(view);
        } else if let Some(Body::Term(t)) = self.node.pane(hits.at).map(|p| p.body) {
            // (found by its words, from where its command's output is)
            let from = self.node.state.terms.get(&t).and_then(|t| t.marks.iter().find(|m| Some(m.seq) == hits.run)?.output);
            if let Some(row) = from {
                self.term_look(window, &hit.place, false, Some((0, row)));
            }
        }
        self.node.warp = Some(Warp::Sel(hits.at.view()));
        self.after();
        cx.notify();
    }

    /// What B4's menu has under its verbs, over window `w`: the ways
    /// through the current hit list, each the place it goes to, and
    /// `Hits` with where it stands. At an end of it the way on is there
    /// still, by its word and dimmed -- gone, what a click repeats would
    /// be something else. Over a page that answers `Next` and `Prev`
    /// itself (a diff's, by its changes) the two are its own, and say no
    /// place: only the page knows it.
    pub fn hit_items(&self, w: WindowId) -> Vec<Item> {
        use crate::icons::{CHEVRON, CHEVRON_LEFT};
        let item = |word: &str, says: Option<String>, there: bool| Item { word: word.into(), says, note: None, dim: !there, go: true, icon: Some(if word == "Next" { CHEVRON } else { CHEVRON_LEFT }) };
        if self.page_has_verb(self.node.shown(w), "Next") {
            return vec![item("Next", None, true), item("Prev", None, true)];
        }
        let Some(h) = self.node.hits() else { return Vec::new() };
        let n = h.hits.len();
        let note = h.now.map_or(format!("{n}"), |i| format!("{}/{n}", i + 1));
        // (a place in the session's directory, from there)
        let cwd = &self.node.state.meta.cwd;
        let place = |i: Option<usize>| {
            let p = &h.hits[i?].place;
            let p = p.strip_prefix(cwd.as_str()).filter(|r| !cwd.is_empty() && !r.is_empty()).unwrap_or(p);
            Some(crate::menu::contracted(p.strip_prefix("./").unwrap_or(p), PLACE))
        };
        vec![
            item("Next", place(h.next), h.next.is_some()),
            item("Prev", place(h.prev), h.prev.is_some()),
            Item { word: "Hits".into(), says: None, note: Some(note), dim: false, go: true, icon: None },
        ]
    }
}
