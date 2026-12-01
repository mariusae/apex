//! Where this window stands with its session, said where it is seen. A
//! window leads its session (it holds the leases: what is typed takes),
//! watches it (another client leads, and nothing typed here takes), or
//! has lost it: stalled (the daemon has stopped answering, the link
//! still open), offline (the link closed, or an attach failed), or
//! coming back. Anything but leading is said by a chip after the
//! session's name -- a mark and a word, never colour alone -- and by a
//! banner under the title bar saying what it means and what to do:
//! watching names the client that leads and offers Take over.
//!
//! The lead is never taken from another client by itself: no link this
//! app makes on its own account means to lead (`pool`), so an app
//! launched on a second machine, a tab brought back in the background
//! and a link made again after a drop all watch where another client
//! leads. It is taken by the user, in one of two ways. A session that
//! watches because it stepped aside -- it was attached while the other
//! led -- takes the lead when the user acts in it, a key or a click:
//! showing it is only looking, and acting there is meaning it. One that
//! watches because the lead was taken from it asks, with Take over:
//! two clients each taking the lead back at a keystroke is worse than
//! one asking. And where nobody leads, acting takes it. Taking the lead
//! is attaching again, meaning to (the key or click that asked is not
//! itself carried over).
//!
//! A lost link is attached again by itself, sooner and then less often,
//! and at once after the Mac wakes or its network changes; but a link
//! that is only stalled while edits made here are not yet in the daemon
//! is waited for, as attaching again would drop them, and the banner
//! says which windows they are in. That is the watch every tab's link
//! has, shown or parked (`watch`, kept by the pool): the window ticks
//! it for the session it shows, whose link it holds (`link_tick`), and
//! what the chip, the banner, the card and the Offline page say is read
//! from it. Typing while watching shows the banner again rather than
//! doing nothing silently, and the carets are drawn hollow.
//!
//! While its link is not up -- stalled, or closed -- a session is
//! read-only, as a watching one is and by the same means: its log is
//! held (`Log::hold`), so nothing is sequenced here that could not reach
//! the daemon and would go with the replica when the link is made
//! again. A key that would change something beeps and the banner
//! flashes; a terminal takes no keys either. What was typed in the
//! moment before the loss was noticed, and never confirmed, is kept
//! when the link is let go and put in the session's `+Recovered` window
//! once it is attached again (`keep_unsent`, `Pool::landed`): nothing
//! typed is dropped in silence (DESIGN.md §4.4).

use std::time::{Duration, Instant};

use gpui::{div, prelude::*, px, rgb, AnyElement, Context, FontWeight, MouseButton, Window};

use apex_core::{Shard, SERVER};

use crate::app::{Acme, Backend};
use crate::pool::{Pool, State};
use crate::text_element::{ground, mix};

/// Where the window stands.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Standing {
    /// It leads its session (or runs it in process): nothing to say.
    Leading,
    /// Another client leads: its attachment's name; none when nobody
    /// does (the leases let go and not taken).
    Watching { leader: Option<String> },
    /// The daemon has not answered for a while; the link is open.
    Stalled,
    /// No link: it closed, or attaching failed, and why.
    Offline { why: Option<String> },
    /// A link is being made.
    Coming,
}

impl Standing {
    /// The word the chip, the tabs and the sidebar say.
    pub fn word(&self) -> Option<&'static str> {
        match self {
            Standing::Leading => None,
            Standing::Watching { .. } => Some("watching"),
            Standing::Stalled => Some("stalled"),
            Standing::Offline { .. } => Some("offline"),
            Standing::Coming => Some("connecting…"),
        }
    }
}

/// When the next attach is tried, and how many have been (the watch's).
pub use crate::watch::Retry;

/// How long typing while watching shows the banner's flash.
const FLASH: Duration = Duration::from_millis(700);
/// How long the note of edits a reconnect dropped stays.
const LOST_NOTE: Duration = Duration::from_secs(20);

/// An attach that failed for a reason trying again will not mend: a
/// daemon of another build, or a tab let go.
pub fn hopeless(why: &str) -> bool {
    // (and a tab never attached at all -- one of last time, nothing
    // reopened -- is attached when it is chosen, not by itself)
    why.contains("speaks apex protocol") || why.starts_with("let go") || why == "not attached"
}

impl Acme {
    /// Where this window stands with its session.
    pub fn standing(&self, cx: &gpui::App) -> Standing {
        if self.waiting.is_some() {
            return match Pool::state(cx, self.tab) {
                State::Down(why) => Standing::Offline { why: Some(why) },
                _ => Standing::Coming,
            };
        }
        if !matches!(self.backend, Backend::Remote(_)) {
            return Standing::Leading;
        }
        if !self.connected {
            // a link that closed: with what its bridge said as it went
            // (ssh's own reason), when it said anything
            let words = match &self.backend {
                Backend::Remote(link) => link.last_words(),
                _ => None,
            };
            return if self.link_closed { Standing::Offline { why: words.map(|w| format!("the link closed: {w}")) } } else { Standing::Stalled };
        }
        if self.fenced() {
            return Standing::Watching { leader: self.leader() };
        }
        Standing::Leading
    }

    /// Who leads this session when this window does not: the name of the
    /// attachment holding the layout's lease.
    fn leader(&self) -> Option<String> {
        let l = self.log.lease(Shard::Layout)?;
        if l.released.is_some() || l.holder == SERVER {
            return None;
        }
        Some(self.node.state.meta.attachments.get(&l.holder).map(|a| a.name.clone()).unwrap_or_else(|| format!("client {}", l.holder)))
    }

    /// What this window wrote that the daemon has not yet said it has:
    /// for each shard it leads, how many entries; named as the user
    /// knows them.
    pub fn unconfirmed(&self) -> Vec<(String, u64)> {
        let Backend::Remote(link) = &self.backend else { return Vec::new() };
        let mut out = Vec::new();
        // (counted from what the daemon is known to have, the snapshot
        // this link attached with included: `Link::unconfirmed`)
        for (shard, ahead) in &link.unconfirmed(&self.log) {
            let ahead = *ahead;
            let name = match shard {
                Shard::Buffer(b) => self.node.state.buffer(*b).ok().map(|b| b.name.rsplit('/').next().unwrap_or(&b.name).to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| "a window".into()),
                Shard::Window(w) => self.node.window_path(*w).rsplit('/').next().unwrap_or("a window").to_string(),
                _ => "the layout".into(),
            };
            out.push((name, ahead));
        }
        out
    }

    /// The windows in `unconfirmed`, said once each.
    fn unconfirmed_said(&self) -> Option<String> {
        let mut names: Vec<String> = self.unconfirmed().into_iter().map(|(n, _)| n).collect();
        names.dedup();
        if names.is_empty() {
            return None;
        }
        let more = names.len().saturating_sub(3);
        names.truncate(3);
        Some(if more > 0 { format!("{} and {more} more", names.join(", ")) } else { names.join(", ") })
    }

    /// Attach this window again (Reconnect, ⌘⇧R, the banner's buttons):
    /// asked first when that would leave out edits a link that is still
    /// open may yet deliver in place; said after, when they went to
    /// `+Recovered` instead.
    pub fn ask_reconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lost = self.unconfirmed_said();
        if lost.is_some() && !self.link_closed && !self.confirm_drop && self.waiting.is_none() {
            self.confirm_drop = true;
            cx.notify();
            return;
        }
        self.reconnect_now(lost, window, cx);
    }

    /// Take the lead from the client that has it: attach again, meaning
    /// to lead (`Pool::mean_to_lead`), which no other attach of this
    /// app's does. Only ever the user's doing: the button, or acting in
    /// a session that stepped aside (`acted_watching`).
    pub fn take_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        crate::shell::log_line(&format!("{}: taking over from {}", self.url, self.leader().unwrap_or_else(|| "nobody".into())));
        Pool::mean_to_lead(cx, self.tab);
        self.reconnect_now(None, window, cx);
    }

    /// Whether acting in this window, which watches, takes the lead:
    /// nobody leads; or it stepped aside for the client that does, and
    /// did not have the lead taken from it (the module's doc).
    fn acting_takes_lead(&self, cx: &gpui::App) -> bool {
        let Backend::Remote(link) = &self.backend else { return false };
        self.fenced() && self.connected && self.waiting.is_none() && takes_on_acting(self.leader().is_some(), link.joined_watching, Pool::stepped_aside(cx, self.tab))
    }

    fn reconnect_now(&mut self, lost: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_drop = false;
        if let Some(names) = lost {
            self.lost_note = Some((format!("Edits in {names} had not reached the daemon. What was typed is in +Recovered, unless it arrived after all; look them over."), Instant::now()));
        }
        self.reconnect(window, cx);
        cx.notify();
    }

    /// This window's link is about to be let go: the text typed on it
    /// that its daemon never said it had is kept (`Pool::keep_unsent`),
    /// for `+Recovered` in the session once it is attached again.
    pub fn keep_unsent(&mut self, cx: &mut gpui::App) {
        if let Backend::Remote(link) = &self.backend {
            Pool::keep_unsent(cx, self.tab, link.unsent(&self.log, &self.node));
        }
    }

    /// Whether this window's session is read-only: another client leads
    /// it, or its link is not up. The carets are hollow, and what is
    /// typed does not take.
    pub fn read_only(&self) -> bool {
        self.fenced() || self.log.held()
    }

    /// A key or a paste for a terminal: refused -- a beep, the banner
    /// flashing -- while the link is not up, since it could only be
    /// queued behind a link that may never deliver it, or deliver it
    /// long after it was meant.
    pub fn refuses_input(&mut self) -> bool {
        if !self.log.held() {
            return false;
        }
        self.refused();
        true
    }

    /// Something typed was refused, the link not being up: a beep (one
    /// for a key held down), and the banner says why again.
    fn refused(&mut self) {
        if self.fence_flash.is_none_or(|f| f.elapsed() > FLASH) {
            crate::attention::beep();
        }
        self.fence_flash = Some(Instant::now());
    }

    /// How this window's link stands, for its watch: none for a session
    /// in this process, which has no link to lose.
    fn link_stands(&self, cx: &gpui::App) -> Option<crate::watch::Link> {
        use crate::watch::Link;
        if self.wake.is_none() {
            return None;
        }
        // a daemon being restarted is on its way, whatever the tab says
        if self.restarting {
            return Some(Link::Coming);
        }
        if self.waiting.is_some() {
            return Some(match Pool::state(cx, self.tab) {
                State::Down(why) => Link::Down { hopeless: hopeless(&why) },
                _ => Link::Coming,
            });
        }
        match &self.backend {
            Backend::Remote(_) if self.link_closed => Some(Link::Down { hopeless: false }),
            Backend::Remote(link) => Some(Link::Open { pong: link.last_pong, unconfirmed: !link.unconfirmed(&self.log).is_empty() }),
            _ => None,
        }
    }

    /// The tick's part (every 100 ms): this window's link watched, as
    /// every tab's is (`watch`; the pool keeps the watch, and notices a
    /// wake or a change of network for all of them) -- a ping sent, the
    /// daemon found not to be answering or to be answering again, a
    /// lost link attached again when its time comes. Whether to draw
    /// again.
    pub fn link_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(stands) = self.link_stands(cx) else { return false };
        let now = Instant::now();
        let mut changed = false;
        let was = Pool::watch_of(cx, self.tab);
        let (act, watch) = Pool::step(cx, self.tab, now, stands);
        if let Backend::Remote(link) = &self.backend {
            if act.ping {
                link.send(&apex_server::proto::ClientMsg::Ping { t: 0 });
            }
        }
        // stalled, or answering again: the window's own word for it
        if matches!(stands, crate::watch::Link::Open { .. }) {
            // (stalled already when it was shown, too: a parked session's
            // watch comes with it)
            if watch.stalled() && self.connected {
                crate::shell::log_line(&format!("{}: the daemon is not answering", self.url));
                self.connected = false;
                changed = true;
            } else if !watch.stalled() && was.stalled() && !self.connected {
                crate::shell::log_line(&format!("{}: the daemon answers again", self.url));
                self.connected = true;
                changed = true;
            }
        }
        let ms = watch.rtt.map(|r| r.as_millis() as u64);
        if ms.is_some() && self.ping_ms != ms {
            self.ping_ms = ms;
        }
        if self.retry != watch.retry {
            self.retry = watch.retry;
            changed = true;
        }
        // whether the lead was taken from this session, or it stepped
        // aside: what acting in it does while it watches
        if let (Backend::Remote(link), true) = (&self.backend, self.connected) {
            Pool::note_standing(cx, self.tab, self.fenced(), link.joined_watching);
        }
        // read-only while the link is not up: nothing is sequenced here
        // that could not reach the daemon (`Log::hold`)
        let held = matches!(self.backend, Backend::Remote(_)) && !self.connected;
        if self.log.held() != held {
            self.log.hold(held);
            changed = true;
        }
        if act.attach {
            let lost = if self.waiting.is_none() { self.unconfirmed_said() } else { None };
            crate::shell::log_line(&format!("{}: attaching again by itself (try {})", self.url, watch.retry.map_or(1, |r| r.step)));
            self.reconnect_now(lost, window, cx);
            changed = true;
        }
        // the countdown, said in seconds: drawn again as each second goes
        let said = self.retry_said();
        if said != self.retry_shown {
            self.retry_shown = said;
            changed = true;
        }
        // asked whether to drop edits that have since arrived: no question
        if self.confirm_drop && (self.connected || self.unconfirmed().is_empty()) {
            self.confirm_drop = false;
            changed = true;
        }
        if self.fence_flash.is_some_and(|f| now.duration_since(f) < FLASH + Duration::from_millis(200)) {
            changed = true;
        }
        if self.lost_note.as_ref().is_some_and(|(_, at)| now.duration_since(*at) > LOST_NOTE) {
            self.lost_note = None;
            changed = true;
        }
        changed
    }

    /// A click while watching: the lead taken, where acting takes it
    /// (`acting_takes_lead`); else the banner says again that nothing
    /// done here takes.
    pub fn flash_watching(&mut self, cx: &mut Context<Self>) {
        // the link is not up: the banner says again that nothing takes
        if self.log.held() {
            self.fence_flash = Some(Instant::now());
            cx.notify();
            return;
        }
        if !self.fenced() {
            return;
        }
        if self.acting_takes_lead(cx) {
            self.take_over_soon(cx);
            return;
        }
        self.fence_flash = Some(Instant::now());
        cx.notify();
    }

    /// A key in the text while watching: as a click (`flash_watching`),
    /// but a key that only reads -- copying, selecting it all -- is no
    /// act, and takes nothing from anyone.
    pub fn typed_watching(&mut self, ks: &gpui::Keystroke, cx: &mut Context<Self>) {
        // the link is not up: a key that would change something is
        // refused aloud (the log is held, and takes none of it)
        if self.log.held() {
            if acts(ks) {
                self.refused();
                cx.notify();
            }
            return;
        }
        if !self.fenced() {
            return;
        }
        if acts(ks) && self.acting_takes_lead(cx) {
            self.take_over_soon(cx);
            return;
        }
        self.fence_flash = Some(Instant::now());
        cx.notify();
    }

    /// `take_over`, from where there is no window to hand (a key's
    /// handler): once this update is done.
    fn take_over_soon(&mut self, cx: &mut Context<Self>) {
        let mine = cx.entity_id();
        cx.defer(move |cx| {
            for h in cx.windows().into_iter().filter_map(|w| w.downcast::<Acme>()) {
                let _ = h.update(cx, |acme, window, cx| {
                    // (still watching: two keys before the first is acted
                    // on are one taking)
                    if cx.entity_id() == mine && acme.fenced() {
                        acme.take_over(window, cx);
                    }
                });
            }
        });
    }

    /// When the next try is, said: "in 4 s", or "now".
    fn retry_said(&self) -> Option<String> {
        let r = self.retry?;
        let left = r.at.saturating_duration_since(Instant::now()).as_secs_f32().ceil() as u64;
        Some(if left == 0 { "now".into() } else { format!("in {left} s") })
    }

    /// The chip after the session's name: a mark and the word, while the
    /// window does anything but lead. A click opens its card.
    pub fn standing_chip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let standing = self.standing(cx);
        let word = standing.word()?;
        let t = crate::theme::theme();
        let (mark, tint) = self.standing_look(&standing);
        let under = ground(&t);
        Some(
            div()
                .id("standing-chip")
                .flex_none()
                .h(px(20.))
                .px(px(7.))
                .rounded(px(10.))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.))
                .bg(rgb(mix(tint, under, 0.82)))
                .text_size(px(12.))
                .font_weight(crate::fonts::weight(FontWeight::MEDIUM))
                .text_color(rgb(t.text))
                .cursor_default()
                .child(mark)
                .child(word)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.standing_card = !this.standing_card;
                        cx.notify();
                        cx.stop_propagation();
                    }),
                )
                .into_any_element(),
        )
    }

    /// A standing's mark and its colour: an eye in blue for watching, a
    /// broken link in gold for a lost one -- the blue-yellow axis, which
    /// red-green colour blindness keeps apart -- and the spinner while
    /// one comes.
    fn standing_look(&self, s: &Standing) -> (AnyElement, u32) {
        let t = crate::theme::theme();
        // fixed, not the palette's accent (one palette's accent is a gold);
        // checked under a deuteranopia simulation: the marks ΔE ≈ 130 apart,
        // the chips and banners 20 to 30, the text on them 4:1 or better
        let dark = crate::theme::is_dark();
        let (blue, gold) = if dark { (0x539BF5, 0xE6B422) } else { (0x0969DA, 0xB88A00) };
        match s {
            Standing::Watching { .. } => (eye(blue).into_any_element(), blue),
            Standing::Coming => (spinner(t.text_dim).into_any_element(), t.text_dim),
            _ => (broken(gold).into_any_element(), gold),
        }
    }

    /// The banner under the title bar: what the standing means and what
    /// to do about it; or, after a reconnect left edits out, which, and
    /// where they went.
    pub fn standing_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.waiting.is_some() {
            return None; // the page says it, whole
        }
        let standing = self.standing(cx);
        let (mark, tint) = self.standing_look(&standing);
        let lost = self.unconfirmed_said();
        let (say, buttons): (String, Vec<(&'static str, Action)>) = if self.confirm_drop {
            (
                format!("Edits in {} have not reached the daemon. Attaching again now puts what was typed in +Recovered, not where it was typed; waiting may yet deliver it.", lost.clone().unwrap_or_else(|| "this window".into())),
                vec![("Reconnect anyway", Action::ReconnectAnyway), ("Wait", Action::Wait)],
            )
        } else {
            match &standing {
                Standing::Leading | Standing::Coming => {
                    let (note, _) = self.lost_note.as_ref()?;
                    let (mark, tint) = self.standing_look(&Standing::Offline { why: None });
                    return Some(self.banner(mark, tint, note.clone(), vec![("Dismiss", Action::Dismiss)], false, cx));
                }
                Standing::Watching { leader } => {
                    let who = match leader {
                        Some(who) => format!("{who} leads"),
                        None => "nobody leads".into(),
                    };
                    // what acting here does: takes the lead, or nothing
                    let then = if self.acting_takes_lead(cx) { "Typing or clicking here takes the lead." } else { "What is typed here does not take." };
                    (format!("Watching: {who} this session. {then}"), vec![("Take over", Action::TakeOver)])
                }
                Standing::Stalled => {
                    let mut s = "The daemon is not answering; this session is read-only until it does.".to_string();
                    match (&lost, self.retry_said()) {
                        (Some(names), _) => s.push_str(&format!(" Waiting for it: edits in {names} have not reached it yet.")),
                        (None, Some(when)) => s.push_str(&format!(" Attaching again {when}.")),
                        (None, None) => s.push_str(" Waiting for it."),
                    }
                    (s, vec![("Reconnect", Action::Reconnect)])
                }
                Standing::Offline { why } => {
                    let mut s = match why {
                        Some(why) => format!("Offline: {why}."),
                        None => "Offline: the link to the daemon closed.".to_string(),
                    };
                    s.push_str(" This session is read-only until it is back.");
                    if let Some(when) = self.retry_said() {
                        s.push_str(&format!(" Attaching again {when}."));
                    }
                    if let Some(names) = &lost {
                        s.push_str(&format!(" Edits in {names} did not reach it; what was typed goes to +Recovered."));
                    }
                    (s, vec![("Reconnect now", Action::Reconnect)])
                }
            }
        };
        let flash = self.fence_flash.is_some_and(|f| f.elapsed() < FLASH) && !matches!(standing, Standing::Leading | Standing::Coming);
        Some(self.banner(mark, tint, say, buttons, flash, cx))
    }

    fn banner(&self, mark: AnyElement, tint: u32, say: String, buttons: Vec<(&'static str, Action)>, flash: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = crate::theme::theme();
        let bg = mix(tint, t.body_bg, if flash { 0.62 } else { 0.86 });
        let mut row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.))
            .max_w(px(760.))
            .px(px(12.))
            .py(px(6.))
            .rounded(px(9.))
            .bg(rgb(bg))
            .border_1()
            .border_color(rgb(mix(tint, t.body_bg, 0.55)))
            .shadow(vec![gpui::BoxShadow { color: gpui::hsla(0., 0., 0., 0.14), offset: gpui::point(px(0.), px(2.)), blur_radius: px(8.), spread_radius: px(0.), inset: false }])
            .font_family(crate::fonts::ui())
            .text_size(px(13.))
            .text_color(rgb(t.text))
            .child(self.overlay_mark_by(px(0.)))
            .child(mark)
            .child(div().flex_1().min_w_0().child(say));
        for (i, (label, act)) in buttons.into_iter().enumerate() {
            let primary = i == 0;
            row = row.child(
                div()
                    .id(("standing-button", i))
                    .flex_none()
                    .h(px(24.))
                    .px(px(10.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .font_weight(crate::fonts::weight(if primary { FontWeight::SEMIBOLD } else { FontWeight::NORMAL }))
                    .when(primary, |d| d.bg(rgb(t.accent)).text_color(rgb(0xFFFFFF)))
                    .when(!primary, |d| d.border_1().border_color(rgb(mix(tint, t.body_bg, 0.4))))
                    .cursor_default()
                    .child(label)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.standing_act(act, window, cx);
                            cx.stop_propagation();
                        }),
                    ),
            );
        }
        div().absolute().top(px(self.bar_h() + 6.)).left(px(0.)).w_full().flex().justify_center().child(row).into_any_element()
    }

    fn standing_act(&mut self, act: Action, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Action::TakeOver => self.take_over(window, cx),
            Action::Reconnect => self.ask_reconnect(window, cx),
            Action::ReconnectAnyway => {
                let lost = self.unconfirmed_said();
                self.reconnect_now(lost, window, cx);
            }
            Action::Wait => self.confirm_drop = false,
            Action::Dismiss => self.lost_note = None,
            Action::RestartDaemon => self.restart_daemon_asked(window, cx),
        }
        self.standing_card = false;
        cx.notify();
    }

    /// The chip's card: the session, its daemon, how it answers, who
    /// leads, and what can be done.
    pub fn standing_card_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.standing_card {
            return None;
        }
        let standing = self.standing(cx);
        let t = crate::theme::theme();
        let dim = |s: String| div().text_color(rgb(t.panel_dim)).child(s);
        let meta = &self.node.state.meta;
        let mut card = crate::shell::popover()
            .id("standing-card")
            .absolute()
            .top(px(self.bar_h() - 4.))
            .left(px(0.))
            .w(px(320.))
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .text_size(px(12.5))
            .text_color(rgb(t.panel_text))
            .child(self.overlay_mark())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().font_weight(crate::fonts::weight(FontWeight::SEMIBOLD)).child(self.url.describe()))
            .when(!meta.host.is_empty(), |d| d.child(dim(format!("daemon on {}", meta.host))));
        let state = match &standing {
            Standing::Leading => "Leading: this window's edits take.".to_string(),
            Standing::Watching { leader: Some(who) } => format!("Watching: {who} leads."),
            Standing::Watching { leader: None } => "Watching: nobody leads.".into(),
            Standing::Stalled => "Stalled: the daemon is not answering. Read-only until it does.".into(),
            Standing::Offline { why: Some(why) } if self.waiting.is_none() => format!("Offline: {why}. Read-only until it is back."),
            Standing::Offline { why: Some(why) } => format!("Offline: {why}"),
            Standing::Offline { why: None } => "Offline: the link closed. Read-only until it is back.".into(),
            Standing::Coming => "Attaching…".into(),
        };
        card = card.child(div().child(state));
        if let Some(ms) = self.ping_ms.filter(|_| self.connected) {
            card = card.child(dim(format!("answers in {ms} ms")));
        }
        if let Some(when) = self.retry_said() {
            card = card.child(dim(format!("attaching again {when}")));
        }
        if let Some(names) = self.unconfirmed_said() {
            card = card.child(dim(format!("not yet in the daemon: edits in {names}")));
        }
        let mut acts: Vec<(&'static str, Action)> = Vec::new();
        if matches!(standing, Standing::Watching { .. }) {
            acts.push(("Take over", Action::TakeOver));
        }
        if self.wake.is_some() {
            acts.push(("Reconnect", Action::Reconnect));
        }
        if matches!(&standing, Standing::Offline { why: Some(w) } if w.contains("speaks apex protocol")) {
            acts.push((crate::restart::RESTART, Action::RestartDaemon));
        }
        let mut row = div().flex().flex_row().gap(px(6.)).mt(px(6.));
        for (i, (label, act)) in acts.into_iter().enumerate() {
            row = row.child(
                div()
                    .id(("standing-card-button", i))
                    .h(px(24.))
                    .px(px(10.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .when(i == 0, |d| d.bg(rgb(t.accent)).text_color(rgb(0xFFFFFF)).font_weight(crate::fonts::weight(FontWeight::SEMIBOLD)))
                    .when(i > 0, |d| d.border_1().border_color(rgb(t.panel_border)))
                    .cursor_default()
                    .child(label)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.standing_act(act, window, cx);
                            cx.stop_propagation();
                        }),
                    ),
            );
        }
        Some(gpui::deferred(crate::shell::fade_in("standing-card", card.child(row))).with_priority(2).into_any_element())
    }

    /// The page shown while there is no link: under what it says, when
    /// the next try is and the buttons -- Reconnect now, and Restart
    /// Daemon for one of another build.
    pub fn waiting_actions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.restarting || self.choosing {
            return None;
        }
        let Standing::Offline { why } = self.standing(cx) else { return None };
        let t = crate::theme::theme();
        let wrong_build = why.as_deref().is_some_and(|w| w.contains("speaks apex protocol"));
        let mut acts = vec![("Reconnect now", Action::Reconnect)];
        if wrong_build {
            acts.push((crate::restart::RESTART, Action::RestartDaemon));
        }
        let mut row = div().flex().flex_row().gap(px(8.)).items_center().font_family(crate::fonts::ui()).text_size(px(13.));
        if let Some(when) = self.retry_said() {
            row = row.child(div().text_color(rgb(t.text_dim)).child(format!("Trying again {when}.")));
        }
        for (i, (label, act)) in acts.into_iter().enumerate() {
            row = row.child(
                div()
                    .id(("waiting-button", i))
                    .h(px(26.))
                    .px(px(12.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .when(i == 0, |d| d.bg(rgb(t.accent)).text_color(rgb(0xFFFFFF)).font_weight(crate::fonts::weight(FontWeight::SEMIBOLD)))
                    .when(i > 0, |d| d.border_1().border_color(rgb(t.body_border)).text_color(rgb(t.text)))
                    .cursor_default()
                    .child(label)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.standing_act(act, window, cx);
                            cx.stop_propagation();
                        }),
                    ),
            );
        }
        Some(row.into_any_element())
    }
}

/// Whether acting in a session that watches takes the lead: where nobody
/// leads it does; where another client does, only if this one stepped
/// aside for it on this link (`joined_watching`) and has not had the lead
/// taken from it (`stepped_aside` false: it asks, with Take over).
fn takes_on_acting(led_by_another: bool, joined_watching: bool, stepped_aside: bool) -> bool {
    !led_by_another || (joined_watching && stepped_aside)
}

/// Whether a key in the text is an act -- something it means to change
/// -- or only reads: ⌘C copies and ⌘A selects, and looking at a session
/// another client leads takes nothing from it.
fn acts(ks: &gpui::Keystroke) -> bool {
    !(ks.modifiers.platform && matches!(ks.key.as_str(), "c" | "a"))
}

/// What a banner's or a card's button does.
#[derive(Clone, Copy, Debug)]
enum Action {
    TakeOver,
    Reconnect,
    ReconnectAnyway,
    Wait,
    Dismiss,
    RestartDaemon,
}

/// An eye, 14 across: watching.
fn eye(ink: u32) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let c = b.center();
            let ink: gpui::Hsla = rgb(ink).into();
            let mut p = gpui::PathBuilder::stroke(px(1.4));
            p.move_to(gpui::point(c.x - px(6.), c.y));
            p.curve_to(gpui::point(c.x + px(6.), c.y), gpui::point(c.x, c.y - px(7.)));
            p.curve_to(gpui::point(c.x - px(6.), c.y), gpui::point(c.x, c.y + px(7.)));
            if let Ok(path) = p.build() {
                window.paint_path(path, ink);
            }
            let r = px(2.);
            window.paint_quad(gpui::fill(gpui::Bounds::new(gpui::point(c.x - r, c.y - r), gpui::size(r * 2., r * 2.)), ink).corner_radii(r));
        },
    )
    .flex_none()
    .size(px(14.))
}

/// Two links of a chain apart, 14 across: the link lost.
fn broken(ink: u32) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let c = b.center();
            let ink: gpui::Hsla = rgb(ink).into();
            for (dx, dy) in [(-3.0f32, 2.0f32), (3.0, -2.0)] {
                let o = gpui::Bounds::new(gpui::point(c.x + px(dx) - px(3.5), c.y + px(dy) - px(2.5)), gpui::size(px(7.), px(5.)));
                window.paint_quad(gpui::quad(o, px(2.5), gpui::transparent_black(), px(1.4), ink, gpui::BorderStyle::Solid));
            }
        },
    )
    .flex_none()
    .size(px(14.))
}

/// The spinner, small: a link on its way.
fn spinner(ink: u32) -> impl IntoElement {
    gpui::canvas(|_, _, _| {}, move |b, _, window, _| crate::text_element::paint_spinner(window, b.center(), 5., 1.5, rgb(ink).into())).flex_none().size(px(14.))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_daemon_of_another_build_is_not_tried_again() {
        assert!(hopeless("the daemon speaks apex protocol 47 (build x), this is protocol 48 (build y); …"));
        assert!(hopeless("let go: 8 sessions are as many as stay attached"));
        assert!(!hopeless("connection refused"));
    }

    #[test]
    fn acting_takes_the_lead_from_nobody_or_from_one_stepped_aside_for() {
        // nobody leads: acting takes it, however this window came to watch
        assert!(takes_on_acting(false, false, false));
        assert!(takes_on_acting(false, true, true));
        // another leads, and this session stepped aside for it (a tab
        // brought back while the other led): acting here takes the lead
        assert!(takes_on_acting(true, true, true));
        // the lead was taken from this one: it asks, and a key takes nothing
        assert!(!takes_on_acting(true, false, false));
        // ... still, after its link dropped and came back watching
        assert!(!takes_on_acting(true, true, false));
        // a key that only reads is no act
        let key = |k: &str, platform| gpui::Keystroke { modifiers: gpui::Modifiers { platform, ..Default::default() }, key: k.into(), key_char: None };
        assert!(acts(&key("x", false)) && acts(&key("v", true)) && acts(&key("backspace", false)));
        assert!(!acts(&key("c", true)) && !acts(&key("a", true)));
    }

    #[test]
    fn only_leading_says_nothing() {
        assert_eq!(Standing::Leading.word(), None);
        assert_eq!(Standing::Watching { leader: None }.word(), Some("watching"));
        assert_eq!(Standing::Offline { why: None }.word(), Some("offline"));
    }
}
