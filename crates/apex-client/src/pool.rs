//! The tabs, and the sessions behind them.
//!
//! A tab is the app's own: it is made when the user makes one, brought
//! back at launch, and goes only when the user closes it. What it names
//! is a session somewhere, and a session's own identity is not the app's
//! to lean on -- end one, attach to its label again, and the host makes
//! a new session with a new id, so two attaches can disagree about which
//! session a name means. The app therefore names its tabs itself
//! (`TabId`, made here and never changing) and keeps the session's own
//! name beside it (`Tab::url`), filled in and corrected as attaches say
//! more. Everything -- a window, a key, a click, a notification -- means
//! a tab by its id, and only `Pool::open` turns a url into one.
//!
//! A session a window switched away from stays attached, its link tended
//! here, so showing it again is instant: parked, under the same tab.
//! Parked sessions keep their lead: the daemon goes on forwarding tools'
//! proposals to them, and they apply them, refresh their tags and open
//! what their gotos ask for. Nothing is parked across a launch.
//!
//! Every tab's link is watched here (`watch`), shown or parked, by one
//! mechanism: pinged every few seconds, judged stalled when the daemon
//! stops answering, given up on and made again -- soon, then less often
//! -- and asked at once when the Mac wakes or its network changes. The
//! pool does it for the sessions it holds (`watch_all`, a tick a
//! second) and the window, with the same watch, for the one it shows
//! (`Pool::step`, from `standing`). A parked session whose link is
//! stalled, gone or being made again says so by its tab's word, as the
//! shown one does, and what its replica last held -- its marks, what
//! waits there -- is not offered as how things stand: it is not shown
//! at all until the link is up again and the replica caught up.
//!
//! No link made here means to take the lead from another client: a tab
//! coming back at launch, one attached in the background, one attached
//! again after its link dropped all say so in their hello (`connect`),
//! and lead only where no other UI does -- else they watch, parked or
//! shown, and the client that leads is left leading. The lead is taken
//! from another only by the user (`mean_to_lead`: Take over, or acting
//! in a session that stepped aside -- `standing`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use gpui::{App, Global};

use apex_core::*;
use apex_server::proto::ClientMsg;
use apex_server::providers::SessionUrl;
use apex_server::remote::{Attach, Link, Wake};
use apex_server::{perform, Proposal};

use crate::app::{client_do, Live};
use crate::watch::{self, Watch};

/// How many sessions stay parked; the least recently parked goes first.
/// A tab beyond that keeps its place, with no link under it, until it is
/// shown again.
const CAP: usize = 8;

/// A tab, as the app names it: made here, never reused, and meaning
/// nothing anywhere else. What the session on the other end calls itself
/// is its own affair, and can change under the tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TabId(pub u64);

impl std::fmt::Display for TabId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "tab {}", self.0)
    }
}

/// A tab: the app's handle on a session, where that session is as far as
/// the app knows, and what the link under it is doing.
#[derive(Clone, Debug)]
pub struct Tab {
    pub id: TabId,
    /// The host and the label always; the session's own identity once an
    /// attach has said what it is.
    pub url: SessionUrl,
    pub state: State,
}

/// What a tab is doing, when it is not simply up. A tab still connecting
/// keeps its place in the bar, and one whose link has gone says so
/// instead of vanishing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// A link is being made, and why.
    Coming(Why),
    /// Attached: shown in the window, or parked here.
    Up,
    /// Attached and parked, the daemon not answering: the link is open
    /// and what the replica holds is as old as its last word. (The
    /// window says this of the session it shows itself: `standing`.)
    Stalled,
    /// No link, and why (the tab's card says it in full).
    Down(String),
}

impl State {
    pub fn word(&self) -> Option<&str> {
        match self {
            State::Coming(why) => Some(why.word()),
            State::Up => None,
            State::Stalled => Some("stalled"),
            State::Down(_) => Some("offline"),
        }
    }
}

/// Why a link is being made: a word for the tab, and a sentence for the
/// blank page of the tab while it waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// A tab the user has just asked for.
    Attaching,
    /// A tab of last time, coming back at launch.
    Restoring,
    /// A tab whose link was lost, attached again by itself.
    Again,
}

impl Why {
    pub fn word(self) -> &'static str {
        match self {
            Why::Attaching | Why::Again => "connecting…",
            Why::Restoring => "restoring…",
        }
    }

    pub fn sentence(self, url: &SessionUrl) -> String {
        match self {
            Why::Attaching => format!("attaching to {}…", url.describe()),
            Why::Restoring => format!("restoring {}…", url.describe()),
            Why::Again => format!("attaching to {} again…", url.describe()),
        }
    }
}

/// Whether two urls name one session: the same identity, or -- while
/// either side has none, or holds one the session has left behind -- the
/// same label on the same host. Only `Pool::open` asks this, where a url
/// has to become a tab; everything else goes by `TabId`.
fn one_session(a: &SessionUrl, b: &SessionUrl) -> bool {
    a == b || (a.provider == b.provider && a.arg == b.arg && a.session == b.session)
}

/// Where a link's wake goes: the window showing the session, or the
/// pool while it is parked. The reader thread holds the forwarding
/// closure; the target behind it moves.
#[derive(Clone)]
pub struct WakeTarget(Arc<Mutex<Wake>>);

impl WakeTarget {
    pub fn new(wake: Wake) -> WakeTarget {
        WakeTarget(Arc::new(Mutex::new(wake)))
    }

    /// The wake a link is made with: whatever the target is at the time.
    pub fn forwarding(&self) -> Wake {
        let t = self.0.clone();
        Arc::new(move || {
            let w = t.lock().unwrap().clone();
            w();
        })
    }

    pub fn set(&self, wake: Wake) {
        *self.0.lock().unwrap() = wake;
    }
}

/// A session as a window holds it, off the window.
pub struct Parked {
    pub link: Link,
    pub log: Log,
    pub node: Node,
    pub url: SessionUrl,
    pub target: WakeTarget,
    pub previews: Vec<crate::app::Previewing>,
    pub live: HashMap<String, Live>,
    pub snarfouts: Vec<(u64, TermId, u64)>,
    pub pending_goto: Option<Loc>,
    pub parked_at: Instant,
    /// What the window had seen of the session when it was put aside
    /// (`Seen`): none for one never shown.
    pub seen: Option<Seen>,
}

/// What a window has seen of a session's news, kept with it while it is
/// parked, so showing it again says only what came meanwhile: each
/// diagnostic window's text (its toasts), and when each notification
/// came (its handle's ping).
pub struct Seen {
    pub diag: HashMap<WindowId, String>,
    pub noted: HashMap<(WindowId, Seq), Instant>,
}

pub struct Pool {
    /// Every tab the app has, in the order the bar shows them.
    tabs: Vec<Tab>,
    /// The sessions attached but not shown, by the tab each belongs to.
    parked: HashMap<TabId, Parked>,
    /// The tabs a window has settled on, the most recent first: where it
    /// stopped, not where ctrl-tab passed through (an application
    /// switcher's order). `by_recency` follows it, so the next ctrl-tab
    /// after settling goes back to the tab left.
    settled: Vec<TabId>,
    /// The next tab's id.
    next: u64,
    /// Wakes the tending task.
    wake: Wake,
    /// What the pool keeps of a tab beside what the bar shows (`More`).
    more: HashMap<TabId, More>,
    /// When the watch last ticked, by the wall clock (a long gap is the
    /// Mac asleep), and what the network looked like then.
    ticked: Option<SystemTime>,
    network: u64,
    /// When a change of network was last acted on: one that goes on
    /// changing is acted on once in a while, not at every change.
    moved: Option<Instant>,
}

/// What the pool keeps of a tab that is nobody's to draw.
#[derive(Clone, Debug, Default)]
struct More {
    /// The next link made for the tab means to lead (`mean_to_lead`):
    /// the user took the lead there. Said once, in that link's hello.
    take: bool,
    /// Another client took the lead from this tab's session while it
    /// led: it is taken back only when asked for (`Pool::stepped_aside`).
    displaced: bool,
    /// The watch on the tab's link, whoever holds the link.
    watch: Watch,
    /// Text typed into the tab's session on a link since let go, which
    /// that link's daemon never said it had (`keep_unsent`): put in the
    /// session's `+Recovered` by the next link made for the tab, unless
    /// it turns out to have arrived.
    unsent: Vec<apex_server::remote::Unsent>,
}

/// How often the pool's watch ticks.
const EVERY: Duration = Duration::from_secs(1);

impl Global for Pool {}

impl Pool {
    /// Make the pool and the task that tends what is parked whenever a
    /// parked link has something to say.
    pub fn install(cx: &mut App) {
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<()>();
        let wake: Wake = Arc::new(move || {
            let _ = tx.unbounded_send(());
        });
        // the tabs of last time, in their order: made now, with no link
        // under them until `restore` makes one, so the bar is what it was
        // from the first frame
        let text = std::fs::read_to_string(Self::tabs_file()).unwrap_or_default();
        let mut next = 0;
        let tabs: Vec<Tab> = text
            .lines()
            .filter_map(SessionUrl::parse)
            .filter(|u| u.id.is_some())
            .map(|url| {
                next += 1;
                Tab { id: TabId(next), url, state: State::Down("not attached".into()) }
            })
            .collect();
        cx.set_global(Pool { tabs, parked: HashMap::new(), settled: Vec::new(), next, wake, more: HashMap::new(), ticked: None, network: apex_server::remote::network(), moved: None });
        cx.spawn(async move |cx| {
            use futures::StreamExt;
            while rx.next().await.is_some() {
                cx.update(|cx| Pool::tend(cx));
            }
        })
        .detach();
        // the watch on every link the pool holds, and the look for a
        // wake or a change of network, which is every tab's
        cx.spawn(async move |cx| loop {
            cx.background_executor().timer(EVERY).await;
            cx.update(|cx| Pool::watch_all(cx));
        })
        .detach();
    }

    /// The watch's tick (`EVERY`). A wake or a change of network is
    /// noticed here, for every tab: each link is asked at once, each try
    /// that was waiting is made now, and the hosts the sidebar had given
    /// up asking are asked again. Then every tab no window shows is
    /// ticked: its link pinged, called stalled or up as it answers, and
    /// attached again when it is given up on or its time to be tried
    /// comes. (The tab a window shows is ticked by the window, which
    /// holds its link: `Pool::step`.)
    fn watch_all(cx: &mut App) {
        if cx.try_global::<Pool>().is_none() {
            return;
        }
        // which tabs are a window's to tick: every window must say, or
        // this tick is passed over -- a tab taken for unshown while its
        // window holds its link would be given a second one
        let mut shown = Vec::new();
        for h in cx.windows().into_iter().filter_map(|w| w.downcast::<crate::app::Acme>()) {
            match h.read(cx) {
                Ok(a) => shown.push(a.tab),
                Err(_) => return,
            }
        }
        // what the links have said is read first: a link is not judged
        // silent with its answer waiting
        Self::tend(cx);
        let (now, wall, network) = (Instant::now(), SystemTime::now(), apex_server::remote::network());
        let pool = cx.global_mut::<Pool>();
        let slept = pool.ticked.is_some_and(|t| watch::slept(t, wall, EVERY));
        let moved = network != pool.network && pool.moved.is_none_or(|at| now.duration_since(at) > Duration::from_secs(10));
        pool.ticked = Some(wall);
        if moved {
            pool.network = network;
            pool.moved = Some(now);
        }
        if slept || moved {
            crate::shell::log_line(if slept { "the Mac woke: every link is asked, and what was down tried now" } else { "the network changed: every link is asked, and what was down tried now" });
            for t in &pool.tabs {
                pool.more.entry(t.id).or_default().watch.woke(now);
            }
            crate::sidebar::ask_all_again();
        }
        let mut again = Vec::new();
        for t in pool.tabs.iter_mut().filter(|t| !shown.contains(&t.id)) {
            let parked = pool.parked.get(&t.id);
            let link = match (parked, &t.state) {
                (Some(p), _) => watch::Link::Open { pong: p.link.last_pong, unconfirmed: !p.link.unconfirmed(&p.log).is_empty() },
                (None, State::Coming(_)) => watch::Link::Coming,
                (None, State::Down(why)) => watch::Link::Down { hopeless: crate::standing::hopeless(why) },
                // said to be up, and nothing holds a link for it (the
                // window left it while it was stalled, and a link that
                // does not answer is not parked): it is down
                (None, State::Up | State::Stalled) => {
                    t.state = State::Down("the daemon was not answering".into());
                    watch::Link::Down { hopeless: false }
                }
            };
            let w = &mut pool.more.entry(t.id).or_default().watch;
            let act = w.tick(now, link);
            if let Some(p) = parked {
                if act.ping {
                    p.link.send(&ClientMsg::Ping { t: 0 });
                }
                let state = if w.stalled() { State::Stalled } else { State::Up };
                if t.state != state {
                    crate::shell::log_line(&format!("{} ({}): {}", t.id, t.url, if w.stalled() { "the daemon is not answering" } else { "the daemon answers again" }));
                    t.state = state;
                }
            }
            if act.attach {
                again.push(t.id);
            }
        }
        for id in again {
            Self::again(cx, id);
        }
    }

    /// Attach a tab no window shows again, by itself: the link it has (a
    /// stalled one given up on) is let go, and another made -- to the
    /// session that is there, never a new one of its name, and without
    /// meaning to lead. One ssh for a session elsewhere (`connect`).
    fn again(cx: &mut App, id: TabId) {
        let pool = cx.global_mut::<Pool>();
        let step = pool.more.get(&id).and_then(|m| m.watch.retry).map_or(1, |r| r.step);
        if let Some(mut p) = pool.parked.remove(&id) {
            p.link.close();
        }
        if let Some(t) = pool.tabs.iter_mut().find(|t| t.id == id) {
            crate::shell::log_line(&format!("{id} ({}): attaching again by itself (try {step})", t.url));
            if !matches!(t.state, State::Down(_)) {
                t.state = State::Down("the daemon was not answering".into());
            }
        }
        Self::start(cx, id, Why::Again, true, Vec::new());
    }

    /// The watch on a tab's link ticked by the window that shows it,
    /// which holds the link and says how it stands: what to do, and the
    /// watch as it is after (stalled or not, when the next try is).
    pub fn step(cx: &mut App, id: TabId, now: Instant, link: watch::Link) -> (watch::Do, Watch) {
        if cx.try_global::<Pool>().is_none() {
            return (watch::Do::default(), Watch::default());
        }
        let w = &mut cx.global_mut::<Pool>().more.entry(id).or_default().watch;
        let act = w.tick(now, link);
        (act, *w)
    }

    /// The watch on a tab's link, as it stands.
    pub fn watch_of(cx: &App, id: TabId) -> Watch {
        cx.try_global::<Pool>().and_then(|p| p.more.get(&id)).map(|m| m.watch).unwrap_or_default()
    }

    /// The tab for this session: the one the app already has for it, or
    /// a new one. The only place a url becomes a tab -- a name from the
    /// picker, a launch target, a place in another session -- and so the
    /// only place two urls are ever weighed against each other.
    pub fn open(cx: &mut App, url: &SessionUrl) -> TabId {
        if cx.try_global::<Pool>().is_none() {
            return TabId(0);
        }
        let pool = cx.global_mut::<Pool>();
        if let Some(t) = pool.tabs.iter().find(|t| one_session(&t.url, url)) {
            return t.id;
        }
        pool.next += 1;
        let id = TabId(pool.next);
        pool.tabs.push(Tab { id, url: url.clone(), state: State::Down("not attached".into()) });
        pool.save_tabs();
        crate::shell::log_line(&format!("{id} is {url}"));
        id
    }

    /// The tabs, in the order the bar shows them.
    pub fn tabs(cx: &App) -> Vec<Tab> {
        cx.try_global::<Pool>().map(|p| p.tabs.clone()).unwrap_or_default()
    }

    /// One tab, while the app still has it.
    pub fn tab(cx: &App, id: TabId) -> Option<Tab> {
        cx.try_global::<Pool>()?.tabs.iter().find(|t| t.id == id).cloned()
    }

    /// Where a tab's session is, as far as the app knows.
    pub fn url_of(cx: &App, id: TabId) -> Option<SessionUrl> {
        Self::tab(cx, id).map(|t| t.url)
    }

    /// What a tab is doing.
    pub fn state(cx: &App, id: TabId) -> State {
        Self::tab(cx, id).map(|t| t.state).unwrap_or(State::Up)
    }

    fn set(cx: &mut App, id: TabId, s: State) {
        if cx.try_global::<Pool>().is_none() {
            return;
        }
        if let Some(t) = cx.global_mut::<Pool>().tabs.iter_mut().find(|t| t.id == id) {
            t.state = s;
        }
    }

    /// The session a tab holds is this one, as the session itself says.
    /// Only for a url that came off a link, or off a window that has
    /// one: the identity it carries is the one that answered.
    pub fn named(cx: &mut App, id: TabId, url: &SessionUrl) {
        if cx.try_global::<Pool>().is_none() {
            return;
        }
        let pool = cx.global_mut::<Pool>();
        let Some(t) = pool.tabs.iter_mut().find(|t| t.id == id) else { return };
        if t.url == *url && t.url.session == url.session && t.url.id == url.id {
            return;
        }
        crate::shell::log_line(&format!("{id}: {} is {url}", t.url));
        t.url = url.clone();
        pool.save_tabs();
    }

    /// A window is showing this tab, attached: its session is what the
    /// window says it is, and the tab is up.
    pub fn note_open(cx: &mut App, id: TabId, url: &SessionUrl) {
        Self::named(cx, id, url);
        Self::set(cx, id, State::Up);
    }

    /// The tabs, one URL a line, for next time.
    fn tabs_file() -> std::path::PathBuf {
        crate::shell::state_file().with_file_name("open-sessions")
    }

    fn save_tabs(&self) {
        let p = Self::tabs_file();
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let text: String = self.tabs.iter().map(|t| format!("{}\n", t.url)).collect();
        let _ = std::fs::write(p, text);
    }

    /// The tabs of last time, attached again in the background: each as
    /// it was named then, by identity, so one whose session is gone is
    /// dropped rather than made anew. The tab a window already holds is
    /// the window's own to attach.
    pub fn restore(cx: &mut App) {
        let Some(pool) = cx.try_global::<Pool>() else { return };
        let shown = Self::shown_tabs(cx);
        let mine: Vec<TabId> = pool.tabs.iter().map(|t| t.id).filter(|id| !shown.contains(id)).collect();
        crate::shell::log_line(&format!("restoring {} tab(s) of last time; {} shown already", mine.len(), shown.len()));
        for id in mine {
            // the tab is in the bar from this moment, saying what it is
            // doing: waiting for the link is not a reason to hide it
            Self::start(cx, id, Why::Restoring, true, Vec::new());
        }
    }

    /// Bring a tab up: the link is made on a thread, and the tab says
    /// what is happening until it lands. What lands goes to the window
    /// when the window is on that tab, and is parked otherwise, so
    /// switching away from a tab still connecting leaves it coming.
    /// `existing` attaches to a session that must be there already (a
    /// tab of last time); else one of that name is made if it is gone.
    /// A tab already coming up is left to come.
    pub fn start(cx: &mut App, id: TabId, why: Why, existing: bool, files: Vec<String>) {
        let Some(pool) = cx.try_global::<Pool>() else { return };
        let Some(tab) = pool.tabs.iter().find(|t| t.id == id) else { return };
        if matches!(tab.state, State::Coming(_)) {
            return;
        }
        let (url, wake) = (tab.url.clone(), pool.wake.clone());
        Self::set(cx, id, State::Coming(why));
        // meant to lead or not, said once: in this link's hello
        let lead = cx.global_mut::<Pool>().more.get_mut(&id).is_some_and(|m| std::mem::take(&mut m.take));
        crate::shell::log_line(&format!("{id} ({url}): {}{}", why.word(), if lead { " (to lead)" } else { "" }));
        let (u, w) = (url.clone(), wake);
        let connecting = cx.background_executor().spawn(async move { connect(&u, w, existing, lead) });
        cx.spawn(async move |cx| {
            let r = connecting.await;
            let _ = cx.update(|cx| Pool::landed(cx, id, url, r, files));
        })
        .detach();
    }

    /// A tab's link has come, or has not. The window on that tab takes
    /// it; otherwise it is parked, under that tab. A session that is
    /// gone takes its tab with it (nothing is there to come back to);
    /// any other failure leaves the tab where it is, saying why.
    fn landed(cx: &mut App, id: TabId, asked: SessionUrl, r: std::io::Result<(Link, Log, Node, WakeTarget)>, files: Vec<String>) {
        if Self::tab(cx, id).is_none() {
            // closed while its link was being made: the link goes with it
            if let Ok((mut link, ..)) = r {
                crate::shell::log_line(&format!("{id}: closed while coming; the link goes"));
                link.close();
            }
            return;
        }
        // what the daemon said of itself, for Apex ▸ Restart Daemon
        let said = crate::restart::said_by(&r.as_ref().map(|(link, ..)| link.build.clone()).map_err(|e| std::io::Error::new(e.kind(), e.to_string())));
        if let Some(said) = said {
            if crate::restart::note(asked.dest(), &crate::restart::host_name(&asked), said) {
                cx.set_menus(crate::shell::menus());
            }
        }
        match r {
            Ok((link, log, node, target)) => {
                // whatever session answered, it is this tab's session
                let real = crate::app::identified(&asked, &node);
                Self::named(cx, id, &real);
                Self::set(cx, id, State::Up);
                // a new link: watched from the start
                let more = cx.global_mut::<Pool>().more.entry(id).or_default();
                more.watch.fresh();
                // and what the last one took with it, typed and never
                // received, goes to the session's +Recovered: asked of
                // whoever leads it, which may not be this link
                let unsent = std::mem::take(&mut more.unsent);
                let mut link = link;
                if let Some(text) = apex_server::remote::recovered(&unsent, &node, &crate::app::ui_name()) {
                    crate::shell::log_line(&format!("{id} ({real}): text not received before the link dropped, put in +Recovered: {}", unsent.iter().map(|u| u.name.as_str()).collect::<Vec<_>>().join(", ")));
                    link.propose(Proposal::Recovered { text });
                }
                match Self::waiting_on(cx, id) {
                    Some(h) => {
                        crate::shell::log_line(&format!("{id} ({real}): attached, shown"));
                        let bad = h
                            .update(cx, |acme, window, cx| {
                                let bad = acme.adopt(link, log, node, target, &real, files, window).err().map(|e| e.to_string());
                                if let Some(why) = &bad {
                                    acme.wait_failed(why);
                                }
                                cx.notify();
                                bad
                            })
                            .ok()
                            .flatten();
                        if let Some(why) = bad {
                            Self::set(cx, id, State::Down(why));
                        }
                    }
                    None => {
                        crate::shell::log_line(&format!("{id} ({real}): attached, parked"));
                        let parked = Parked { link, log, node, url: real, target, previews: Vec::new(), live: HashMap::new(), snarfouts: Vec::new(), pending_goto: None, parked_at: Instant::now(), seen: None };
                        Pool::park(cx, id, parked);
                    }
                }
            }
            Err(e) => {
                let why = e.to_string();
                crate::shell::log_line(&format!("{id} ({asked}): {why}"));
                // this machine's server is from another version: offer to
                // restart it (once a launch), in the window on this tab or
                // any other
                if e.kind() == std::io::ErrorKind::Unsupported && asked.is_local() {
                    let h = Self::waiting_on(cx, id).or_else(|| cx.windows().into_iter().find_map(|w| w.downcast::<crate::app::Acme>()));
                    if let Some(h) = h {
                        let why = why.clone();
                        let _ = h.update(cx, |acme, window, cx| acme.offer_restart(&why, window, cx));
                    }
                }
                // as the page and the row's card say it: where, too
                let said = said_of(&asked, &why);
                match Self::waiting_on(cx, id) {
                    Some(h) => {
                        Self::set(cx, id, State::Down(said.clone()));
                        let _ = h.update(cx, |acme, _, cx| {
                            acme.wait_failed(&said);
                            cx.notify();
                        });
                    }
                    // the session is not there any more: its tab goes
                    // with it, there being nothing to come back to
                    None if why.starts_with("no session") => Self::let_go(cx, id),
                    None => Self::set(cx, id, State::Down(said)),
                }
            }
        }
    }

    /// The window sitting on this tab with nothing attached: the one a
    /// link that lands belongs to.
    fn waiting_on(cx: &App, id: TabId) -> Option<gpui::WindowHandle<crate::app::Acme>> {
        cx.windows()
            .into_iter()
            .filter_map(|w| w.downcast::<crate::app::Acme>())
            .find(|h| h.read(cx).is_ok_and(|a| a.tab == id && !a.connected))
    }

    /// Whether a tab's parked session is fenced: another client leads it,
    /// and nothing it is told there takes.
    pub fn fenced(cx: &App, id: TabId) -> bool {
        let Some(pool) = cx.try_global::<Pool>() else { return false };
        pool.parked.get(&id).is_some_and(|p| fenced(&p.log, &p.node))
    }

    /// The next link made for this tab means to lead: the user took the
    /// lead there (Take over; acting in a session that stepped aside).
    /// The only way a link of this app's takes the lead from another
    /// client.
    pub fn mean_to_lead(cx: &mut App, id: TabId) {
        if cx.try_global::<Pool>().is_some() {
            cx.global_mut::<Pool>().more.entry(id).or_default().take = true;
        }
    }

    /// How a tab's session stands, as its link has it now (the window's,
    /// or the parked one's): remembered for `stepped_aside`. A session
    /// that led and is fenced had the lead taken from it; one that leads
    /// again has it back.
    pub fn note_standing(cx: &mut App, id: TabId, fenced: bool, joined_watching: bool) {
        let Some(pool) = cx.try_global::<Pool>() else { return };
        let was = pool.more.get(&id).is_some_and(|m| m.displaced);
        let now = displaced(was, fenced, joined_watching);
        if now != was {
            cx.global_mut::<Pool>().more.entry(id).or_default().displaced = now;
        }
    }

    /// Whether a tab's session watches because it stepped aside (it was
    /// attached while another client led, and did not take the lead),
    /// not because the lead was taken from it: acting in it takes the
    /// lead, where the other is asked first (`standing`).
    pub fn stepped_aside(cx: &App, id: TabId) -> bool {
        cx.try_global::<Pool>().is_some_and(|p| !p.more.get(&id).is_some_and(|m| m.displaced))
    }

    /// When a tab with no link is next attached again by itself, said
    /// ("in 4 s"): none while nothing is set to try.
    pub fn retry_said(cx: &App, id: TabId) -> Option<String> {
        let r = Self::watch_of(cx, id).retry?;
        let left = r.at.saturating_duration_since(Instant::now()).as_secs_f32().ceil() as u64;
        Some(if left == 0 { "now".into() } else { format!("in {left} s") })
    }

    /// A link of this tab's is being let go with text on it that its
    /// daemon never said it had (`Link::unsent`): kept, for the next
    /// link made for the tab to put in the session's `+Recovered`
    /// (`landed`). Nothing typed is dropped in silence.
    pub fn keep_unsent(cx: &mut App, id: TabId, unsent: Vec<apex_server::remote::Unsent>) {
        if unsent.is_empty() || cx.try_global::<Pool>().is_none() {
            return;
        }
        if !unsent.iter().all(|u| cx.global::<Pool>().more.get(&id).is_some_and(|m| m.unsent.contains(u))) {
            crate::shell::log_line(&format!("{id}: the link goes with text the daemon has not confirmed, kept for +Recovered: {}", unsent.iter().map(|u| u.name.as_str()).collect::<Vec<_>>().join(", ")));
        }
        // (a window asked twice of one link says the same twice)
        let kept = &mut cx.global_mut::<Pool>().more.entry(id).or_default().unsent;
        for u in unsent {
            if !kept.contains(&u) {
                kept.push(u);
            }
        }
    }

    /// Tab `id` moved to stand just before tab `by`, or just `after` it:
    /// the user's order (`place`), kept for next time as the tabs are.
    pub fn move_tab(cx: &mut App, id: TabId, by: TabId, after: bool) {
        if cx.try_global::<Pool>().is_none() {
            return;
        }
        let pool = cx.global_mut::<Pool>();
        let at = |pool: &Pool, id: TabId| pool.tabs.iter().position(|t| t.id == id);
        let (Some(from), Some(to)) = (at(pool, id), at(pool, by)) else { return };
        if place(&mut pool.tabs, from, to, after) {
            pool.save_tabs();
        }
    }

    /// Let a tab go: its link closes, its place in the bar with it.
    pub fn let_go(cx: &mut App, id: TabId) {
        if cx.try_global::<Pool>().is_none() {
            return;
        }
        let pool = cx.global_mut::<Pool>();
        if let Some(mut p) = pool.parked.remove(&id) {
            p.link.close();
            crate::shell::log_line(&format!("{id} ({}) let go", p.url));
        }
        pool.tabs.retain(|t| t.id != id);
        pool.settled.retain(|s| *s != id);
        pool.more.remove(&id);
        pool.save_tabs();
    }

    /// The parked sessions whose replicas are how things stand: their
    /// links up. One whose daemon is not answering holds what it last
    /// heard, which nothing that looks across the tabs is shown as
    /// current -- its marks, what waits there, its notifications.
    fn current(&self) -> impl Iterator<Item = (TabId, &Parked)> {
        self.parked.iter().filter(|(id, _)| !self.more.get(id).is_some_and(|m| m.watch.stalled())).map(|(id, p)| (*id, p))
    }

    /// Whether a tab's parked session has notifications waiting.
    pub fn notified(cx: &App, id: TabId) -> bool {
        cx.try_global::<Pool>().is_some_and(|pool| pool.current().any(|(p, parked)| p == id && parked.node.notifications().next().is_some()))
    }

    /// Mark All Seen, in the sessions parked (not `shown`, the window's
    /// own to mark): the notification of every place done or failed and
    /// not seen is taken, on its daemon (`attention::unseen`). True when
    /// any was.
    pub fn mark_seen(cx: &App, shown: TabId) -> bool {
        let Some(pool) = cx.try_global::<Pool>() else { return false };
        let mut any = false;
        for (_, p) in pool.current().filter(|(id, _)| *id != shown) {
            for w in crate::attention::unseen(&p.node) {
                if p.node.window_notified(w) {
                    p.link.send(&apex_server::proto::ClientMsg::Unnotify { window: w });
                    any = true;
                }
            }
        }
        any
    }

    /// Each parked session's notifications, oldest first: the tab, the
    /// window each is about, and the entry that raised it.
    pub fn notifications(cx: &App) -> Vec<(TabId, Vec<(WindowId, Seq)>)> {
        cx.try_global::<Pool>()
            .map(|pool| pool.current().map(|(id, p)| (id, p.node.notifications().map(|n| (n.window, n.at)).collect())).collect())
            .unwrap_or_default()
    }

    /// Each parked session and its replica, in the tabs' order, for what
    /// looks across the tabs (⌘⇧O, the sidebar's marks, the cards): those
    /// whose links are up (`current`).
    pub fn parked_nodes(cx: &App) -> Vec<(TabId, SessionUrl, &Node)> {
        let Some(pool) = cx.try_global::<Pool>() else { return Vec::new() };
        let current: HashMap<TabId, &Parked> = pool.current().collect();
        pool.tabs.iter().filter_map(|t| current.get(&t.id).map(|p| (t.id, p.url.clone(), &p.node))).collect()
    }

    /// The theme changed: every parked link tells its daemon the colours
    /// too, so a session shown later is right from the start.
    pub fn send_config(cx: &mut App) {
        let Some(pool) = cx.try_global::<Pool>() else { return };
        let term = crate::theme::term_colors();
        for p in pool.parked.values() {
            p.link.send(&apex_server::proto::ClientMsg::ClientConfig { term });
        }
    }

    /// The tab the window shows (apex has one window, so this is one tab
    /// or none).
    pub fn shown_tabs(cx: &App) -> Vec<TabId> {
        cx.windows()
            .into_iter()
            .filter_map(|w| w.downcast::<crate::app::Acme>())
            .filter_map(|h| h.read(cx).ok().map(|a| a.tab))
            .collect()
    }

    /// Park a tab's session: its wake comes here from now on.
    pub fn park(cx: &mut App, id: TabId, p: Parked) {
        let Some(pool) = cx.try_global::<Pool>() else { return };
        // the window shows this tab already: a second attachment of ours
        // has taken the lead from it (of one client's attachments the
        // daemon lets the latest lead), leaving the window fenced; this
        // link is let go
        if Self::shown_tabs(cx).contains(&id) {
            crate::shell::log_line(&format!("{id} ({}): shown already; not parked", p.url));
            let mut p = p;
            p.link.close();
            return;
        }
        p.target.set(pool.wake.clone());
        let url = p.url.clone();
        let pool = cx.global_mut::<Pool>();
        // (a parked session's log is never held: nothing is typed there)
        let mut p = p;
        p.log.hold(false);
        // the same tab parked twice: the older link leaves
        if let Some(mut old) = pool.parked.insert(id, p) {
            old.link.close();
        }
        if let Some(t) = pool.tabs.iter_mut().find(|t| t.id == id) {
            t.state = State::Up;
        }
        while pool.parked.len() > CAP {
            let oldest = pool.parked.iter().min_by_key(|(_, p)| p.parked_at).map(|(k, _)| *k);
            match oldest {
                Some(k) => {
                    if let Some(mut p) = pool.parked.remove(&k) {
                        crate::shell::log_line(&format!("{k} ({}) let go: {CAP} is enough", p.url));
                        // the tab stays: it is the user's, not the link's.
                        // Shown again, it is attached again
                        if let Some(t) = pool.tabs.iter_mut().find(|t| t.id == k) {
                            t.state = State::Down(format!("let go: {CAP} sessions are as many as stay attached"));
                        }
                        p.link.close();
                    }
                }
                None => break,
            }
        }
        crate::shell::log_line(&format!("{id} ({url}) parked"));
    }

    /// The tab settled on (or parked) most recently: the one to switch
    /// back to.
    pub fn most_recent(cx: &App) -> Option<TabId> {
        Pool::by_recency(cx).into_iter().next()
    }

    /// A window has settled on a tab (shown it, and no ctrl-tab walk is
    /// passing through): the most recent of the settled.
    pub fn note_settled(cx: &mut App, id: TabId) {
        let Some(pool) = cx.try_global::<Pool>() else { return };
        if pool.settled.first() == Some(&id) {
            return;
        }
        let pool = cx.global_mut::<Pool>();
        pool.settled.retain(|s| *s != id);
        pool.settled.insert(0, id);
    }

    /// The tabs to go back to, the most recently settled on first: every
    /// one settled on, whether its link is up, still coming or down (a
    /// tab is where the user went, not only a link); and those parked or
    /// coming that were never settled on (attached again at launch, say)
    /// after them, the most recently parked first.
    pub fn by_recency(cx: &App) -> Vec<TabId> {
        let Some(pool) = cx.try_global::<Pool>() else { return Vec::new() };
        let mut v: Vec<(usize, std::cmp::Reverse<Option<Instant>>, TabId)> = pool
            .tabs
            .iter()
            .filter(|t| pool.parked.contains_key(&t.id) || matches!(t.state, State::Coming(_)) || pool.settled.contains(&t.id))
            .map(|t| (pool.settled.iter().position(|s| *s == t.id).unwrap_or(usize::MAX), std::cmp::Reverse(pool.parked.get(&t.id).map(|p| p.parked_at)), t.id))
            .collect();
        v.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
        v.into_iter().map(|(_, _, id)| id).collect()
    }

    /// Take a tab's parked session, to show it.
    pub fn take(cx: &mut App, id: TabId) -> Option<Parked> {
        cx.try_global::<Pool>()?;
        let p = cx.global_mut::<Pool>().parked.remove(&id);
        if let Some(p) = &p {
            crate::shell::log_line(&format!("{id} ({}) unparked", p.url));
        }
        p
    }

    /// The leader's duties for every parked session: what came in is
    /// applied (the link does that), tags refreshed, gotos opened, the
    /// rules' asks answered as far as a session nobody sees can, and what
    /// was appended shipped. A link that ended is let go, its tab down
    /// and saying so until the watch has it attached again.
    fn tend(cx: &mut App) {
        let Some(pool) = cx.try_global::<Pool>() else { return };
        if pool.parked.is_empty() {
            return;
        }
        let pool = cx.global_mut::<Pool>();
        let mut gone = Vec::new();
        for (id, p) in pool.parked.iter_mut() {
            if !p.link.poll(&mut p.node, &mut p.log) {
                gone.push(*id);
                continue;
            }
            let _ = p.node.take_shows();
            let _ = p.link.take_made();
            // one that watches does none of a leader's work: the daemon
            // sends it none (proposals go to the client that leads), and
            // nothing it sequenced would take
            let watching = fenced(&p.log, &p.node);
            let m = pool.more.entry(*id).or_default();
            m.displaced = displaced(m.displaced, watching, p.link.joined_watching);
            for loc in p.node.take_gotos() {
                if watching {
                    continue;
                }
                let Some(col) = p.node.state.layout.cols.first().map(|c| c.id) else { continue };
                if apex_core::is_url(&loc.name) {
                    perform(&mut p.node, &mut p.log, vec![Proposal::open_url(col, &loc.name)]);
                } else {
                    p.link.send(&ClientMsg::OpenFile { col, ctx: ExecCtx::Top, name: loc.name.clone() });
                }
            }
            let asks = std::mem::take(&mut p.link.client_asks);
            for (ask, verb, args) in asks {
                let result = match verb.as_str() {
                    _ if watching => Err(format!("{verb}: this client only watches the session")),
                    "open" => client_do("open", &args).map(|_| None),
                    other => Err(format!("{other}: the session is parked, nobody sees it")),
                };
                p.link.send(&ClientMsg::Applied { id: ask, result });
            }
            p.link.io.clear(); // a parked session's previews are over
            p.link.flush(&p.log);
            let _ = p.node.catch_up(&p.log);
        }
        // a parked session's label as its metalog has it now: renamed
        // from anywhere, the tab says the name it goes by
        let named: Vec<(TabId, String)> = pool.parked.iter().map(|(id, p)| (*id, p.node.state.meta.label.clone())).filter(|(_, l)| !l.is_empty()).collect();
        for (id, label) in named {
            if let Some(t) = pool.tabs.iter_mut().find(|t| t.id == id) {
                if t.url.session != label {
                    t.url.session = label;
                }
            }
        }
        for id in gone {
            if let Some(p) = pool.parked.remove(&id) {
                // what it had sequenced and the daemon never confirmed
                // (a tool's text it applied, in the moment before): kept
                // for +Recovered
                let unsent = p.link.unsent(&p.log, &p.node);
                if !unsent.is_empty() {
                    pool.more.entry(id).or_default().unsent.extend(unsent);
                }
                // what the bridge said as it went, when it said anything
                // (ssh's "Connection to box closed by remote host.")
                let why = ended(p.link.last_words());
                crate::shell::log_line(&format!("{id} ({}): {why}", p.url));
                // the tab keeps its place: shown again, it attaches again
                if let Some(t) = pool.tabs.iter_mut().find(|t| t.id == id) {
                    t.state = State::Down(why);
                }
            }
        }
    }

    /// The app is quitting: every parked link ends, so the daemons see
    /// the attachments leave.
    pub fn close_all(cx: &mut App) {
        if let Some(pool) = cx.try_global::<Pool>() {
            if pool.parked.is_empty() {
                return;
            }
        } else {
            return;
        }
        let pool = cx.global_mut::<Pool>();
        for (_, mut p) in pool.parked.drain() {
            p.link.close();
        }
    }
}

/// A link to the session at `url`, for a UI: this machine's daemon on
/// its socket (started if it must be), or a destination through its
/// provider. On a thread: a host can take a while to answer. `existing`
/// attaches only to a session that is there (a tab of last time); else
/// one of that label is made when it is gone. Every link this app holds
/// is made here: armed with the client's rules, its wake behind a target
/// that can move (to a window now, to the pool when it is parked).
///
/// A destination has our apex put on it (`deploy_once`) on the first
/// contact in this run of the app and not before each attach: three
/// commands there, saved on every tab after the first and every try
/// after a link drops. An attach that fails in a way that puts the
/// install in doubt (another protocol, our command not there) has the
/// next one look again.
///
/// `lead`: the link means to lead, the user having taken the lead there.
/// Any other leads only where no other client does, and else watches.
pub fn connect(url: &SessionUrl, wake: Wake, existing: bool, lead: bool) -> std::io::Result<(Link, Log, Node, WakeTarget)> {
    let target = WakeTarget::new(wake);
    let name = crate::app::ui_name();
    let how = Attach { session: url.session_ref(), create: (!existing).then_some(url.session.as_str()), name: &name, kind: AttachmentKind::Ui, wake: Some(target.forwarding()), lead, client: client_id() };
    let (mut link, log, node) = match url.dest() {
        None => {
            let socket = apex_server::daemon::default_socket();
            crate::shell::ensure_daemon(&socket)?;
            Link::attach_socket(&socket, how)?
        }
        Some(dest) => {
            apex_server::providers::deploy_once(&dest)?;
            let cmd = apex_server::providers::attach_command(&dest, url.session_ref())?;
            Link::attach_via(&cmd, how).inspect_err(|e| {
                if apex_server::providers::doubts_install(e) {
                    apex_server::providers::redeploy(&dest);
                }
            })?
        }
    };
    crate::app::Acme::arm(&mut link);
    Ok((link, log, node, target))
}

/// This app's own name for itself in its hellos (`ClientMsg::Hello`):
/// made once and kept beside the client's other state, so it is the same
/// on every link and from launch to launch. A daemon knows by it that
/// the UI leading a session is this app's own attachment, left on a link
/// that dropped, and not another client to step aside for.
pub fn client_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        let p = crate::shell::state_file().with_file_name("client-id");
        if let Some(id) = std::fs::read_to_string(&p).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            return id;
        }
        let id = apex_core::log::new_session_id();
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(&p, format!("{id}\n"));
        id
    })
}

/// Whether a replica is fenced: another attachment holds the layout's
/// lease, or it was let go.
fn fenced(log: &Log, node: &Node) -> bool {
    log.lease(Shard::Layout).is_some_and(|l| l.holder != node.attachment || l.released.is_some())
}

/// Whether the lead was taken from a session (`More::displaced`), given
/// what it was and how its link stands: leading, it was not, whatever
/// went before; fenced on a link that led, it was; fenced on a link that
/// never led (it joined watching), it is what it was -- a link made
/// again by itself after the lead was taken does not forget that.
fn displaced(was: bool, fenced: bool, joined_watching: bool) -> bool {
    match (fenced, joined_watching) {
        (false, _) => false,
        (true, false) => true,
        (true, true) => was,
    }
}

/// Why a link that ended is down: that it ended, and what the bridge
/// under it said as it went, when it said anything.
fn ended(last_words: Option<String>) -> String {
    match last_words {
        Some(words) => format!("the link ended: {words}"),
        None => "the link ended".into(),
    }
}

/// An attach's failure as the tab's page says it: for a session on
/// another host, with the host it was, since the reason alone ("closed
/// before welcome: Permission denied (publickey).") does not say where.
fn said_of(url: &SessionUrl, why: &str) -> String {
    if url.is_local() || why.contains(&url.arg) {
        why.to_string()
    } else {
        format!("{}: {why}", url.arg)
    }
}

/// The item at `from` taken out and put just before the one at `to`,
/// or just `after` it, the rest in their order. Whether anything moved
/// (onto itself, or to where it already is, nothing does).
pub fn place<T>(items: &mut Vec<T>, from: usize, to: usize, after: bool) -> bool {
    if from >= items.len() || to >= items.len() || from == to {
        return false;
    }
    // where it lands, counted once it is out
    let dest = if from < to { to - 1 } else { to } + after as usize;
    if dest == from {
        return false;
    }
    let item = items.remove(from);
    items.insert(dest, item);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_is_put_before_another_or_after_it_and_the_rest_keep_their_order() {
        let go = |from, to, after| {
            let mut v = vec!['a', 'b', 'c', 'd'];
            let moved = place(&mut v, from, to, after);
            (v.into_iter().collect::<String>(), moved)
        };
        assert_eq!(go(0, 2, true), ("bcad".to_string(), true));
        assert_eq!(go(0, 2, false), ("bacd".to_string(), true));
        assert_eq!(go(3, 0, false), ("dabc".to_string(), true));
        assert_eq!(go(3, 1, true), ("abdc".to_string(), true));
        // where it is already, and onto itself: nothing moves
        assert_eq!(go(1, 2, false), ("abcd".to_string(), false));
        assert_eq!(go(2, 1, true), ("abcd".to_string(), false));
        assert_eq!(go(2, 2, true), ("abcd".to_string(), false));
        assert_eq!(go(9, 0, true), ("abcd".to_string(), false));
    }

    #[test]
    fn a_session_whose_lead_was_taken_is_not_one_that_stepped_aside() {
        // attached while another led: it stepped aside
        assert!(!displaced(false, true, true));
        // it led, and is fenced: the lead was taken
        assert!(displaced(false, true, false));
        // its link dropped and was made again by itself, watching: the
        // lead was still taken, and is not taken back by a keystroke
        assert!(displaced(true, true, true));
        // it leads again (Take over): forgotten
        assert!(!displaced(true, false, false));
        assert!(!displaced(true, false, true));
    }

    #[test]
    fn a_failure_keeps_its_reason_and_says_where() {
        // what ssh said rides the error to the tab (`Link::attach_via`);
        // the page names the host when the reason does not
        let ssh = SessionUrl::parse("ssh://me@box/notes").unwrap();
        assert_eq!(said_of(&ssh, "closed before welcome: Permission denied (publickey)."), "me@box: closed before welcome: Permission denied (publickey).");
        assert_eq!(said_of(&ssh, "closed before welcome: me@box: Permission denied (publickey)."), "closed before welcome: me@box: Permission denied (publickey).");
        assert_eq!(said_of(&SessionUrl::local("notes"), "the daemon did not start"), "the daemon did not start");
        // a link that ended says what its bridge said as it went
        assert_eq!(ended(Some("Connection to box closed by remote host.".into())), "the link ended: Connection to box closed by remote host.");
        assert_eq!(ended(None), "the link ended");
        // and neither is a reason to stop trying
        assert!(!crate::standing::hopeless(&ended(None)));
    }

    fn url(label: &str, id: &str) -> SessionUrl {
        SessionUrl::local(label).with_id(id)
    }

    #[test]
    fn what_makes_a_url_the_tab_the_app_already_has() {
        // a host and a label name a session: the identity under it can
        // change (one that was gone is made again with the same label),
        // and it is the same tab
        assert!(one_session(&url("work", "old"), &url("work", "new")));
        // and a label can change under an identity (a rename one side
        // has not heard about yet)
        let mut renamed = url("work", "same");
        renamed.session = "toil".into();
        assert!(one_session(&url("work", "same"), &renamed));
        // but two names and two identities are two sessions
        assert!(!one_session(&url("work", "a"), &url("play", "b")));
        // and a host of its own is a session of its own
        let mut elsewhere = url("work", "a");
        elsewhere.provider = "ssh".into();
        elsewhere.arg = "box".into();
        assert!(!one_session(&url("work", "b"), &elsewhere));
    }
}
