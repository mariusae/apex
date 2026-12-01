//! Restarting an apex daemon -- this machine's, or a host's -- as
//! Manifold offers to: when an attach finds the daemon here is from
//! another version (which this apex cannot talk to), once a launch,
//! saying which of the two is the newer; and whenever asked (Apex ▸
//! Restart Daemon). The daemon holds the sessions, so it goes only when
//! the user says so, told what goes with it (`KEPT`): a daemon that
//! keeps its sessions (`persist`) has them back, the programs in their
//! terminals aside; one from before that ends them. The tabs are the
//! app's and stay; each attaches to its session again, or to a fresh
//! one of its name. It is called the daemon everywhere it is named: the
//! menu, the questions, the buttons.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use gpui::{Context, MenuItem, PromptLevel, Window};

use crate::app::Acme;
use crate::pool::{Pool, Why};

static OFFERED: AtomicBool = AtomicBool::new(false);

/// What a restart does to the sessions, said before it is asked for.
/// Which kind the daemon is cannot be told from here, so both are said.
const KEPT: &str = "A daemon that keeps its sessions writes them down as it stops and has them back when it starts: their windows, and the changes not saved in them. The programs running in their terminals end; each terminal comes back with a new shell. A daemon from before Apex kept its sessions ends them, and their changes not saved are lost.";

/// The one name for restarting a daemon: the menu, and every button.
pub const RESTART: &str = "Restart Daemon";

/// What becomes of the tabs.
const TABS: &str = "Your tabs are kept; each attaches to its session again, or to a fresh one of its name.";

/// The protocol a mismatch error names the daemon as speaking.
fn their_protocol(why: &str) -> Option<u32> {
    let rest = why.split("speaks apex protocol ").nth(1)?;
    rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

/// Apex ▸ Restart Daemon ▸ a host: this machine's daemon (`dest`
/// `None`), or the daemon on the host at `dest`, named `name`.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = apex, no_json)]
pub struct RestartHost {
    pub dest: Option<String>,
    pub name: String,
}

/// What a host's daemon last said of itself when attached to.
#[derive(Clone, Debug, PartialEq)]
pub enum Said {
    /// Nothing yet this launch.
    Unknown,
    /// Its protocol and build id.
    Build(u32, String),
    /// The last try could not reach it.
    Down,
}

/// The hosts attached to (or tried) this launch, this machine's first,
/// and what each daemon last said: Apex ▸ Restart Daemon's items.
static HOSTS: Mutex<Vec<(Option<String>, String, Said)>> = Mutex::new(Vec::new());

/// What the daemon at `dest` (named `name`) said: whether that changes
/// the menu.
pub fn note(dest: Option<String>, name: &str, said: Said) -> bool {
    let mut hosts = HOSTS.lock().unwrap();
    match hosts.iter_mut().find(|h| h.0 == dest) {
        Some(h) if h.2 == said => false,
        Some(h) => {
            h.2 = said;
            true
        }
        None => {
            hosts.push((dest, name.to_string(), said));
            true
        }
    }
}

/// What an attach's outcome says of the daemon: the protocol and build
/// it gave (`check_build`'s error names them when they are not ours),
/// or that it could not be reached. A daemon that answered with an error
/// of its own (no such session, too many attached) said nothing of its
/// build: `None`.
pub fn said_by(r: &std::io::Result<Option<(u32, String)>>) -> Option<Said> {
    match r {
        Ok(Some((p, id))) => Some(Said::Build(*p, id.clone())),
        Ok(None) => None,
        Err(e) if e.kind() == std::io::ErrorKind::Unsupported => {
            let why = e.to_string();
            let p = their_protocol(&why)?;
            let id = why.split("(build ").nth(1)?.split(')').next()?.to_string();
            Some(Said::Build(p, id))
        }
        Err(e) if e.kind() == std::io::ErrorKind::Other => None,
        Err(_) => Some(Said::Down),
    }
}

/// A host's name in the menu: this machine's, or the host's.
pub fn host_name(url: &apex_server::providers::SessionUrl) -> String {
    if url.is_local() { "This Mac".into() } else { url.arg.clone() }
}

/// What the daemon at `dest` (this machine's: `None`) last said of
/// itself this launch.
pub fn said_of(dest: Option<&str>) -> Said {
    HOSTS.lock().unwrap().iter().find(|h| h.0.as_deref() == dest).map_or(Said::Unknown, |h| h.2.clone())
}

/// How a daemon stands against this app, for the menu.
pub fn standing(said: &Said) -> String {
    let (ours_p, ours_id) = (apex_server::proto::PROTOCOL, apex_server::BUILD_ID);
    match said {
        Said::Unknown => "not attached".into(),
        Said::Down => "not reachable".into(),
        Said::Build(p, id) if *p != ours_p => format!("another version: protocol {p}, build {id} (this is {ours_p})"),
        Said::Build(p, id) if id != ours_id => format!("another build: {id}, protocol {p}"),
        Said::Build(p, id) => format!("this app's build: {id}, protocol {p}"),
    }
}

/// Apex ▸ Restart Daemon's items: this machine's daemon, then each other
/// host's, each saying what it is.
pub fn menu_items() -> Vec<MenuItem> {
    let hosts = HOSTS.lock().unwrap().clone();
    let here = hosts.iter().find(|h| h.0.is_none()).map_or(Said::Unknown, |h| h.2.clone());
    let mut items = vec![MenuItem::action(format!("This Mac — {}…", standing(&here)), RestartHost { dest: None, name: "This Mac".into() })];
    let mut others: Vec<_> = hosts.into_iter().filter(|h| h.0.is_some()).collect();
    others.sort_by(|a, b| a.1.cmp(&b.1));
    if !others.is_empty() {
        items.push(MenuItem::separator());
    }
    for (dest, name, said) in others {
        items.push(MenuItem::action(format!("{name} — {}…", standing(&said)), RestartHost { dest, name }));
    }
    items
}

/// What the offer says when this machine's daemon speaks protocol
/// `theirs` and this app `ours`: the question, and under it which of the
/// two is the newer -- protocols only ever go up -- and so what
/// restarting does. An app left open across an update is the older one,
/// and restarting the daemon for it puts the older daemon back.
fn offer(theirs: Option<u32>, ours: u32) -> (String, String) {
    match theirs {
        Some(p) if p > ours => (
            "This Apex is older than the daemon on this Mac".into(),
            format!("The daemon on this Mac is from a newer Apex (protocol {p}; this app is protocol {ours}), so it is this app that is out of date: quit it and open the newer one, and nothing need be restarted. Restarting the daemon instead runs this older app's, and the newer Apex and its apex command will not attach to that one."),
        ),
        Some(p) => (
            "The daemon on this Mac is older than this Apex".into(),
            format!("Apex was updated, but the daemon on this Mac is still the old one (protocol {p}; this app is protocol {ours}), and this Apex cannot attach to its sessions until it is restarted."),
        ),
        None => (
            "The daemon on this Mac is from another version".into(),
            format!("It speaks another protocol than this app's ({ours}), and this Apex cannot attach to its sessions until it is restarted."),
        ),
    }
}

impl Acme {
    /// Apex ▸ Restart Daemon ▸ a host: asked first.
    pub fn restart_host_asked(&mut self, h: &RestartHost, window: &mut Window, cx: &mut Context<Self>) {
        match &h.dest {
            None => self.restart_server_asked(window, cx),
            Some(dest) => self.ask_restart_daemon(dest.clone(), h.name.clone(), window, cx),
        }
    }

    /// An attach here met a daemon of another version: offer, once a
    /// launch, to restart it, saying which of the two is the newer.
    pub fn offer_restart(&mut self, why: &str, window: &mut Window, cx: &mut Context<Self>) {
        if OFFERED.swap(true, Ordering::Relaxed) {
            return;
        }
        let (message, said) = offer(their_protocol(why), apex_server::proto::PROTOCOL);
        self.ask_restart(&message, &format!("{said}\n\n{KEPT} {TABS}"), "Not Now", window, cx);
    }

    /// Apex ▸ Restart Daemon ▸ This Mac: asked first, saying what goes.
    pub fn restart_server_asked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let unsaved = self.local_unsaved(cx);
        let lost = match unsaved {
            0 => String::new(),
            1 => " One window has changes not saved.".to_string(),
            n => format!(" {n} windows have changes not saved."),
        };
        let detail = format!("{KEPT}{lost} {TABS}");
        self.ask_restart("Restart the daemon on this Mac?", &detail, "Cancel", window, cx);
    }

    fn ask_restart(&mut self, message: &str, detail: &str, no: &str, window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(PromptLevel::Warning, message, Some(detail), &[RESTART, no], cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.ok() == Some(0) {
                let _ = this.update_in(cx, |acme, window, cx| acme.restart_server(window, cx));
            }
        })
        .detach();
    }

    /// Windows with changes not saved in the sessions on this machine's
    /// daemon: this window's and the parked ones'.
    fn local_unsaved(&self, cx: &Context<Self>) -> usize {
        let count = |n: &apex_core::Node| n.state.windows.keys().filter(|w| n.window_unsaved(**w)).count();
        let mut total = if self.url.is_local() && self.connected { count(&self.node) } else { 0 };
        for (_, url, node) in Pool::parked_nodes(cx) {
            if url.is_local() {
                total += count(node);
            }
        }
        total
    }

    /// Restart Daemon on the page of a session that cannot be attached:
    /// asked first, as the menu's is, since every session
    /// on that daemon goes with it -- this machine's, or the host's.
    pub fn restart_daemon_asked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.url.dest() {
            None => self.restart_server_asked(window, cx),
            Some(dest) => self.ask_restart_daemon(dest, self.url.arg.clone(), window, cx),
        }
    }

    fn ask_restart_daemon(&mut self, dest: String, host: String, window: &mut Window, cx: &mut Context<Self>) {
        let detail = format!("This is every session on {host}. {KEPT} {TABS}");
        let answer = window.prompt(PromptLevel::Warning, &format!("Restart the daemon on {host}?"), Some(&detail), &[RESTART, "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.ok() == Some(0) {
                let _ = this.update_in(cx, |acme, window, cx| acme.restart_daemon(dest, host, window, cx));
            }
        })
        .detach();
    }

    /// Restart the daemon on the host at `dest` (named `host`): our apex
    /// put there (`deploy`) and its `apex stop` run there, which stops a
    /// daemon of any build; off the UI thread, this window's page saying
    /// so meanwhile when its session is there. Then every tab on that
    /// host is attached again, starting a fresh daemon there.
    pub fn restart_daemon(&mut self, dest: String, host: String, window: &mut Window, cx: &mut Context<Self>) {
        crate::shell::log_line(&format!("restarting the daemon on {host}"));
        let here = self.url.dest().as_deref() == Some(dest.as_str());
        if here {
            self.restarting = true;
            self.retry = None;
            self.wait(&format!("Restarting the daemon on {host}…"));
        }
        let d = dest.clone();
        let stopping = cx.background_executor().spawn(async move {
            apex_server::providers::deploy(&d)?;
            apex_server::providers::run(&d, &format!("{} stop", apex_server::providers::REMOTE_BIN), None)
        });
        cx.spawn_in(window, async move |this, cx| {
            let r = stopping.await;
            let _ = this.update_in(cx, |acme: &mut Acme, window, cx| {
                if here {
                    acme.restarting = false;
                }
                match r {
                    Err(e) if here => acme.wait_failed(&format!("restarting the daemon on {host}: {e}")),
                    Err(e) => acme.notice(&format!("Restarting the daemon on {host}: {e}")),
                    Ok(_) => {
                        crate::shell::log_line(&format!("the daemon on {host} stopped; attaching again"));
                        acme.reattach_on(Some(&dest), window, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Every tab on the daemon at `dest` (`None`: this machine's) attached
    /// again: this window's, the parked ones, and other windows'.
    fn reattach_on(&mut self, dest: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let on = |url: &apex_server::providers::SessionUrl| url.dest().as_deref() == dest;
        if on(&self.url) {
            self.reconnect(window, cx);
        }
        let shown = Pool::shown_tabs(cx);
        for t in Pool::tabs(cx) {
            if on(&t.url) && t.id != self.tab && !shown.contains(&t.id) {
                Pool::start(cx, t.id, Why::Attaching, false, Vec::new());
            }
        }
        let me = window.window_handle().window_id();
        for h in cx.windows().into_iter().filter_map(|w| w.downcast::<Acme>()) {
            if h.window_id() == me {
                continue;
            }
            let _ = h.update(cx, |acme, window, cx| {
                if on(&acme.url) {
                    acme.reconnect(window, cx);
                }
            });
        }
    }

    /// Stop this machine's daemon, then attach every tab on it again: a
    /// fresh one comes up for the first (`ensure_daemon`).
    pub fn restart_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let socket = apex_server::daemon::default_socket();
        crate::shell::log_line(&format!("restarting the daemon at {}", socket.display()));
        if let Err(e) = apex_server::remote::stop_any(&socket) {
            crate::shell::log_line(&format!("stopping the daemon: {e}"));
        }
        // this window's tab, and the others on this machine
        self.reattach_on(None, window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn protocol_from_the_error() {
        assert_eq!(super::their_protocol("the daemon speaks apex protocol 31 (build x), this is protocol 32"), Some(31));
        assert_eq!(super::their_protocol("no"), None);
    }

    #[test]
    fn the_offer_says_which_of_the_two_is_the_newer() {
        let (q, said) = super::offer(Some(73), 74);
        assert!(q.contains("daemon on this Mac is older") && said.contains("Apex was updated") && said.contains("protocol 73"), "{q}: {said}");
        // an app left open across an update: it is the old one, and is
        // not told that it was updated
        let (q, said) = super::offer(Some(75), 74);
        assert!(q.contains("This Apex is older") && !said.contains("was updated") && said.contains("quit it and open the newer one"), "{q}: {said}");
        assert!(super::offer(None, 74).0.contains("another version"));
    }

    #[test]
    fn what_an_attach_says_of_the_daemon() {
        use super::{said_by, Said};
        use std::io::{Error, ErrorKind};
        assert_eq!(said_by(&Ok(Some((71, "abc".into())))), Some(Said::Build(71, "abc".into())));
        let old = apex_server::remote::check_build(apex_server::proto::PROTOCOL - 1, "0123456789ab").unwrap_err();
        assert_eq!(said_by(&Err(old)), Some(Said::Build(apex_server::proto::PROTOCOL - 1, "0123456789ab".into())));
        // the daemon answered, but not of its build
        assert_eq!(said_by(&Err(Error::other("no session x"))), None);
        // not reached
        assert_eq!(said_by(&Err(Error::new(ErrorKind::ConnectionAborted, "closed before welcome"))), Some(Said::Down));
    }

    #[test]
    fn a_daemon_stands_against_this_app() {
        use super::{standing, Said};
        let (p, id) = (apex_server::proto::PROTOCOL, apex_server::BUILD_ID.to_string());
        assert!(standing(&Said::Build(p, id.clone())).starts_with("this app's build"));
        assert!(standing(&Said::Build(p, "other".into())).starts_with("another build: other"));
        assert!(standing(&Said::Build(p - 1, id)).starts_with("another version"));
        assert_eq!(standing(&Said::Down), "not reachable");
    }

    #[test]
    fn a_host_noted_changes_the_menu_only_when_it_says_something_new() {
        use super::{note, Said};
        let d = Some("ssh:restart-test-host".to_string());
        assert!(note(d.clone(), "restart-test-host", Said::Build(1, "a".into())));
        assert!(!note(d.clone(), "restart-test-host", Said::Build(1, "a".into())));
        assert!(note(d, "restart-test-host", Said::Down));
    }
}
