//! The Mac's notifications for what comes to want the user out of sight
//! -- Manifold's policy (its DESIGN.md §3.7, `Notifier`), taken as it
//! stands. A place of the one set (`attention::wanting`) is said to the
//! Mac as it comes to want the user:
//!
//! - what **needs the user** (blocked), always -- unless its window is
//!   in sight: apex's window in front, its session the one shown, and
//!   the window in the tiling (not stashed, nor hidden behind one grown
//!   over it);
//! - what is **done**, or **failed**, only while apex is not the app in
//!   front: in front, its rows and dots say it;
//! - work merely going on, never; nor a tool's bare notification.
//!
//! Once for each change: a place is said again only when its status is
//! another (its tone, or since when), not while it stands. What was
//! said is taken back -- out of Notification Center -- when its place is
//! attended to or stops wanting. What a session already held when the
//! app first saw it is no news, and a session another client leads (one
//! this app only watches) is that client's to say.
//!
//! Its title is the window's name, as its row has it; its subtitle the
//! session, and the host when that is not this Mac; its body what the
//! status says, as the row's second line does. Clicked, apex comes
//! forward and goes to the window as ⌘J does (`Acme::go_to_waiting`).
//!
//! Whether to say a thing is `step`, which knows nothing of the Mac and
//! is tested as that; saying it is `mac`, which asks leave the first
//! time there is something to say, and stands down quietly -- nothing
//! posted, nothing asked -- when leave is refused, when the switch in
//! Settings is off, or when there is no bundle to speak as (a bare
//! `cargo run`: the notification centre is the bundle's, and has none).

use std::collections::{HashMap, HashSet};

use gpui::{App, Global};

use apex_core::{Node, WindowId};

use crate::activity::Tone;
use crate::app::Acme;
use crate::attention::Want;
use crate::pool::{Pool, TabId};

/// A place: its tab, and its window there.
pub type Key = (TabId, WindowId);

/// A place that wants the user, as the notifier sees it: why, since
/// when, whether its notification still stands (it has not been
/// attended to), and whether its window is in sight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub key: Key,
    pub tone: Tone,
    pub since: u64,
    pub unseen: bool,
    pub in_sight: bool,
}

/// What has been seen and said so far.
#[derive(Default)]
pub struct Said {
    /// The sessions looked at before: what one holds when first seen is
    /// no news.
    tabs: HashSet<TabId>,
    /// Each wanting place's status as last seen: its tone, and since when.
    seen: HashMap<Key, (Tone, u64)>,
    /// The places whose notification is on the Mac, and whether each has
    /// been seen with its own notification standing since.
    posted: HashMap<Key, bool>,
}

/// What to do on the Mac.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Say {
    Post(Key),
    Withdraw(Key),
}

/// What is to be said, the places that want the user being `now`: those
/// of the sessions the app holds a replica of this moment (`held`), of
/// the tabs it has (`open`). `frontmost`: apex is the app in front;
/// `on`: the switch in Settings.
pub fn step(said: &mut Said, open: &[TabId], held: &[TabId], now: &[Place], frontmost: bool, on: bool) -> Vec<Say> {
    let mut out = Vec::new();
    let at = |k: &Key| now.iter().find(|p| p.key == *k);
    // taken back: its place wants nothing any more, or has been attended
    // to (its notification stood, and is taken), or the switch is off,
    // or its tab is closed. A session not held this moment (it is on its
    // way between a tab and the window) is left as it was.
    let mut back: Vec<Key> = said
        .posted
        .iter()
        .filter(|(k, stood)| match at(k) {
            _ if !on || !open.contains(&k.0) => true,
            None => held.contains(&k.0),
            Some(p) => **stood && !p.unseen,
        })
        .map(|(k, _)| *k)
        .collect();
    back.sort();
    for k in back {
        said.posted.remove(&k);
        out.push(Say::Withdraw(k));
    }
    for p in now {
        if let Some(stood) = said.posted.get_mut(&p.key) {
            *stood |= p.unseen;
        }
        if said.seen.insert(p.key, (p.tone, p.since)) == Some((p.tone, p.since)) {
            continue;
        }
        // a change: said if it is news, and out of sight as its tone asks
        let away = match p.tone {
            Tone::Needs => !p.in_sight,
            Tone::Done | Tone::Failed => !frontmost,
        };
        if on && away && said.tabs.contains(&p.key.0) {
            // (over the one before, if one stands: the same place)
            said.posted.insert(p.key, p.unseen);
            out.push(Say::Post(p.key));
        } else if said.posted.remove(&p.key).is_some() {
            out.push(Say::Withdraw(p.key));
        }
    }
    said.seen.retain(|k, _| if held.contains(&k.0) { at(k).is_some() } else { open.contains(&k.0) });
    said.tabs.retain(|t| open.contains(t));
    said.tabs.extend(held.iter().copied());
    out
}

/// What a notification says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Words {
    pub title: String,
    pub subtitle: String,
    pub body: String,
}

/// The words for window `w` of `node`, a session called `session` on
/// `host` (none: this Mac): the window's name as its row has it, with
/// more room; the session, and its host; what its status says, on a line.
pub fn words(node: &Node, w: WindowId, session: &str, host: Option<&str>) -> Words {
    const TITLE: usize = 60;
    const BODY: usize = 240;
    Words {
        title: crate::sidebar::title(node, w, None, TITLE),
        subtitle: match host {
            Some(h) => format!("{session} on {h}"),
            None => session.to_string(),
        },
        body: node.place_status(w).and_then(|s| s.text()).map(|t| crate::card::one_line(&t, BODY)).unwrap_or_default(),
    }
}

/// Is window `w` in the tiling where it can be seen: in a column on
/// screen, and not behind one grown over its column? (A stashed window
/// is in none.)
pub fn in_tiling(node: &Node, w: WindowId) -> bool {
    let l = &node.state.layout;
    l.cols.iter().enumerate().any(|(ci, c)| l.shows(ci) && !c.hides(w) && c.wins.iter().any(|s| s.window == w))
}

#[derive(Default)]
struct Notifier(Said);

impl Global for Notifier {}

/// At launch: the notification centre told who hears of a click, and
/// what an earlier run left in Notification Center taken away -- its
/// places are not this run's.
pub fn install() {
    mac::install();
}

/// Every tick, with what wants the user now (`attention::wanted`): what
/// has come to is said to the Mac, what no longer does is taken back,
/// and a notification clicked is gone to.
pub fn tick(cx: &mut App, set: &[Want]) {
    for (tab, w) in mac::clicked() {
        go_to(cx, TabId(tab), WindowId(w));
    }
    if !mac::available() {
        return;
    }
    let frontmost = mac::frontmost();
    let on = crate::theme::notifications();
    let (open, held, now) = {
        let shown: Vec<&Acme> = cx.windows().into_iter().filter_map(|w| w.downcast::<Acme>()).filter_map(|h| h.read(cx).ok()).collect();
        let parked = Pool::parked_nodes(cx);
        let mut open: Vec<TabId> = Pool::tabs(cx).into_iter().map(|t| t.id).collect();
        open.extend(shown.iter().map(|a| a.tab));
        // (the window's session while it is attached; a parked one's)
        let live = |a: &&&Acme| a.connected && a.waiting.is_none();
        let mut held: Vec<TabId> = shown.iter().filter(live).map(|a| a.tab).collect();
        held.extend(parked.iter().map(|(id, _, _)| *id).filter(|id| !shown.iter().any(|a| a.tab == *id)));
        let place = |w: &Want| -> Option<Place> {
            let tone = w.look?.tone()?;
            // its replica, whether its window is in front and showing a
            // stashed window of it, and whether another client leads it
            let (node, front, peek, fenced) = match shown.iter().find(|a| a.tab == w.tab) {
                Some(a) => (&a.node, a.app_active(), a.shelf.peeking(), a.fenced()),
                None => (parked.iter().find(|(id, _, _)| *id == w.tab)?.2, false, None, Pool::fenced(cx, w.tab)),
            };
            if fenced {
                return None;
            }
            let unseen = node.state.layout.chain(w.window).iter().any(|x| node.window_notified(*x));
            Some(Place { key: (w.tab, w.window), tone, since: w.since, unseen, in_sight: front && (in_tiling(node, w.window) || peek == Some(w.window)) })
        };
        (open, held, set.iter().filter_map(place).collect::<Vec<Place>>())
    };
    for say in step(&mut cx.default_global::<Notifier>().0, &open, &held, &now, frontmost, on) {
        match say {
            Say::Withdraw((tab, w)) => mac::withdraw(tab.0, w.0),
            Say::Post((tab, w)) => {
                if let Some(words) = words_of(cx, tab, w) {
                    mac::post(tab.0, w.0, words);
                }
            }
        }
    }
    mac::flush();
}

/// The words for window `w` of tab `tab`, from its session as it is now:
/// shown in the window, or parked.
fn words_of(cx: &App, tab: TabId, w: WindowId) -> Option<Words> {
    for h in cx.windows().into_iter().filter_map(|w| w.downcast::<Acme>()) {
        if let Ok(a) = h.read(cx) {
            if a.tab == tab {
                return Some(words(&a.node, w, &a.session_label(), (!a.url.is_local()).then_some(a.url.arg.as_str())));
            }
        }
    }
    let (_, url, node) = Pool::parked_nodes(cx).into_iter().find(|(id, _, _)| *id == tab)?;
    Some(words(node, w, &url.session, (!url.is_local()).then_some(url.arg.as_str())))
}

/// A notification clicked: apex forward, and window `w` of tab `tab`
/// gone to as ⌘J goes to it -- while the app still has the tab.
fn go_to(cx: &mut App, tab: TabId, w: WindowId) {
    cx.activate(true);
    let Some(h) = cx.windows().into_iter().find_map(|x| x.downcast::<Acme>()) else { return };
    let _ = h.update(cx, |acme, window, cx| {
        window.activate_window();
        if acme.tab == tab || Pool::tab(cx, tab).is_some() {
            acme.go_to_waiting(tab, w, window, cx);
        }
    });
}

/// The Mac's side: UNUserNotificationCenter, asked through objc as the
/// client asks AppKit.
#[cfg(target_os = "macos")]
mod mac {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicU8, Ordering};
    use std::sync::{Mutex, OnceLock};

    use objc::declare::ClassDecl;
    use objc::runtime::{Class, Object, Sel, BOOL, NO};
    use objc::{class, msg_send, sel, sel_impl};

    use super::Words;

    #[link(name = "UserNotifications", kind = "framework")]
    extern "C" {}

    /// Leave to post: not asked yet, asked and not answered, given,
    /// refused. Answered on a queue of the system's.
    static LEAVE: AtomicU8 = AtomicU8::new(NOT_ASKED);
    const NOT_ASKED: u8 = 0;
    const ASKED: u8 = 1;
    const GIVEN: u8 = 2;
    const REFUSED: u8 = 3;

    /// The notifications clicked and not yet gone to: a tab, a window.
    /// Heard on whatever thread the centre calls its delegate on, taken
    /// by the tick.
    static CLICKED: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());

    thread_local! {
        /// What is to be posted once leave is given: a tab, a window, the words.
        static WAITING: RefCell<Vec<(u64, u64, Words)>> = const { RefCell::new(Vec::new()) };
    }

    /// This run of the app: a notification an earlier run left behind,
    /// clicked, names tabs that are not this run's.
    fn run() -> u64 {
        static RUN: OnceLock<u64> = OnceLock::new();
        *RUN.get_or_init(|| {
            let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            (secs << 22) | u64::from(std::process::id() & 0x3f_ffff)
        })
    }

    /// The notification centre, when there is one to speak through: the
    /// app is a bundle with an identifier (asking for the centre of a
    /// bare binary raises an exception), the framework is here, and
    /// nothing says to keep quiet (`APEX_NO_NOTIFY`: an instance run for
    /// a test shares the app's identity). Asked once.
    fn centre() -> Option<*mut Object> {
        static CENTRE: OnceLock<Option<usize>> = OnceLock::new();
        CENTRE
            .get_or_init(|| {
                if std::env::var_os("APEX_NO_NOTIFY").is_some() {
                    return None;
                }
                // SAFETY: plain class methods of Foundation's and the
                // framework's; the centre is the process's own, and lives
                // as long as it does
                unsafe {
                    let bundle: *mut Object = msg_send![class!(NSBundle), mainBundle];
                    let id: *mut Object = if bundle.is_null() { bundle } else { msg_send![bundle, bundleIdentifier] };
                    if id.is_null() {
                        return None;
                    }
                    let c: *mut Object = msg_send![Class::get("UNUserNotificationCenter")?, currentNotificationCenter];
                    (!c.is_null()).then_some(c as usize)
                }
            })
            .map(|c| c as *mut Object)
    }

    pub fn available() -> bool {
        centre().is_some()
    }

    /// Is apex the app in front (`-[NSApplication isActive]`)?
    pub fn frontmost() -> bool {
        // SAFETY: AppKit on the main thread
        unsafe {
            let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
            let active: BOOL = msg_send![app, isActive];
            active != NO
        }
    }

    /// An NSString of `s`, autoreleased.
    unsafe fn ns(s: &str) -> *mut Object {
        const UTF8: usize = 4;
        let str: *mut Object = msg_send![class!(NSString), alloc];
        let str: *mut Object = msg_send![str, initWithBytes: s.as_ptr() length: s.len() encoding: UTF8];
        msg_send![str, autorelease]
    }

    /// The name a place's notification goes by on the Mac: one for each
    /// place, so a later one is over the one before.
    fn name(tab: u64, window: u64) -> String {
        format!("apex-{}-{tab}-{window}", run())
    }

    /// `-userNotificationCenter:willPresentNotification:withCompletionHandler:`
    /// -- with apex in front, what is said (a window out of sight that
    /// needs the user) shows as a banner all the same, and is listed.
    extern "C" fn will_present(_this: &Object, _sel: Sel, _centre: *mut Object, _note: *mut Object, done: *mut c_void) {
        // UNNotificationPresentationOptions: banner, list, sound
        const SHOW: usize = (1 << 4) | (1 << 3) | (1 << 1);
        if !done.is_null() {
            // SAFETY: the handler the centre passed, a block of one
            // argument, ours to call once
            unsafe { (*(done as *const block2::Block<dyn Fn(usize)>)).call((SHOW,)) };
        }
    }

    /// `-userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:`
    /// -- a notification clicked: its place is kept for the tick, if it
    /// is this run's.
    extern "C" fn did_receive(_this: &Object, _sel: Sel, _centre: *mut Object, response: *mut Object, done: *mut c_void) {
        // SAFETY: the response is the centre's, alive for the call; its
        // parts are read, nothing kept
        unsafe {
            let note: *mut Object = msg_send![response, notification];
            let request: *mut Object = msg_send![note, request];
            let content: *mut Object = msg_send![request, content];
            let info: *mut Object = msg_send![content, userInfo];
            let number = |key: &str| -> Option<u64> {
                let v: *mut Object = msg_send![info, objectForKey: ns(key)];
                let is: BOOL = if v.is_null() { NO } else { msg_send![v, isKindOfClass: class!(NSNumber)] };
                (is != NO).then(|| msg_send![v, unsignedLongLongValue])
            };
            if let (Some(of), Some(tab), Some(window)) = (number("run"), number("tab"), number("window")) {
                if of == run() {
                    if let Ok(mut clicked) = CLICKED.lock() {
                        clicked.push((tab, window));
                    }
                }
            }
            if !done.is_null() {
                (*(done as *const block2::Block<dyn Fn()>)).call(());
            }
        }
    }

    pub fn install() {
        let Some(c) = centre() else { return };
        // SAFETY: a class of our own, declared once (at launch), its two
        // methods the delegate's; the delegate is kept for the life of
        // the app, the centre holding it weakly
        unsafe {
            let Some(mut decl) = ClassDecl::new("ApexNotifications", class!(NSObject)) else { return };
            decl.add_method(sel!(userNotificationCenter:willPresentNotification:withCompletionHandler:), will_present as extern "C" fn(&Object, Sel, *mut Object, *mut Object, *mut c_void));
            decl.add_method(sel!(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:), did_receive as extern "C" fn(&Object, Sel, *mut Object, *mut Object, *mut c_void));
            let delegate: *mut Object = msg_send![decl.register(), new];
            let _: () = msg_send![c, setDelegate: delegate];
            let _: () = msg_send![c, removeAllDeliveredNotifications];
        }
    }

    /// The notifications clicked since the last call.
    pub fn clicked() -> Vec<(u64, u64)> {
        CLICKED.lock().map(|mut c| std::mem::take(&mut *c)).unwrap_or_default()
    }

    /// Window `window` of tab `tab` said to the Mac -- once leave is
    /// given, which is asked the first time there is anything to say.
    pub fn post(tab: u64, window: u64, words: Words) {
        let Some(c) = centre() else { return };
        match LEAVE.load(Ordering::Relaxed) {
            REFUSED => return,
            GIVEN => return send(c, tab, window, &words),
            NOT_ASKED => {
                LEAVE.store(ASKED, Ordering::Relaxed);
                let answered = block2::RcBlock::new(|granted: u8, _error: *mut c_void| LEAVE.store(if granted != 0 { GIVEN } else { REFUSED }, Ordering::Relaxed));
                // UNAuthorizationOptions: sound, alert
                const OPTIONS: usize = (1 << 1) | (1 << 2);
                // SAFETY: the centre copies the block it is handed
                unsafe {
                    let handler = &*answered as *const _ as *const c_void;
                    let _: () = msg_send![c, requestAuthorizationWithOptions: OPTIONS completionHandler: handler];
                }
            }
            _ => {}
        }
        WAITING.with(|q| {
            let mut q = q.borrow_mut();
            q.retain(|(t, w, _)| (*t, *w) != (tab, window));
            q.push((tab, window, words));
        });
    }

    /// Each tick: what waited for leave is posted when it is given, and
    /// dropped when it is refused.
    pub fn flush() {
        let leave = LEAVE.load(Ordering::Relaxed);
        if leave != GIVEN && leave != REFUSED {
            return;
        }
        let waiting = WAITING.with(|q| std::mem::take(&mut *q.borrow_mut()));
        if let (GIVEN, Some(c)) = (leave, centre()) {
            for (tab, window, words) in waiting {
                send(c, tab, window, &words);
            }
        }
    }

    fn send(c: *mut Object, tab: u64, window: u64, words: &Words) {
        let (Some(content), Some(request), Some(sound)) = (Class::get("UNMutableNotificationContent"), Class::get("UNNotificationRequest"), Class::get("UNNotificationSound")) else { return };
        // SAFETY: the framework's own classes on the main thread; the
        // content is ours to release, the rest autoreleased
        unsafe {
            let content: *mut Object = msg_send![content, new];
            let _: () = msg_send![content, setTitle: ns(&words.title)];
            if !words.subtitle.is_empty() {
                let _: () = msg_send![content, setSubtitle: ns(&words.subtitle)];
            }
            let _: () = msg_send![content, setBody: ns(&words.body)];
            let sound: *mut Object = msg_send![sound, defaultSound];
            let _: () = msg_send![content, setSound: sound];
            // a session's are one thread in Notification Center
            let _: () = msg_send![content, setThreadIdentifier: ns(&format!("apex-{tab}"))];
            let info: *mut Object = msg_send![class!(NSMutableDictionary), dictionary];
            for (key, n) in [("run", run()), ("tab", tab), ("window", window)] {
                let n: *mut Object = msg_send![class!(NSNumber), numberWithUnsignedLongLong: n];
                let _: () = msg_send![info, setObject: n forKey: ns(key)];
            }
            let _: () = msg_send![content, setUserInfo: info];
            let nil: *mut Object = std::ptr::null_mut();
            let request: *mut Object = msg_send![request, requestWithIdentifier: ns(&name(tab, window)) content: content trigger: nil];
            let _: () = msg_send![c, addNotificationRequest: request withCompletionHandler: nil];
            let _: () = msg_send![content, release];
        }
    }

    /// The notification of window `window` of tab `tab` taken back: out
    /// of Notification Center, and from what waits to be posted.
    pub fn withdraw(tab: u64, window: u64) {
        WAITING.with(|q| q.borrow_mut().retain(|(t, w, _)| (*t, *w) != (tab, window)));
        let Some(c) = centre() else { return };
        // SAFETY: the centre, and an array of one string
        unsafe {
            let names: *mut Object = msg_send![class!(NSArray), arrayWithObject: ns(&name(tab, window))];
            let _: () = msg_send![c, removeDeliveredNotificationsWithIdentifiers: names];
            let _: () = msg_send![c, removePendingNotificationRequestsWithIdentifiers: names];
        }
    }
    #[cfg(test)]
    mod tests {
        use super::*;

        /// Nothing can be posted from a test, which is no bundle; but the
        /// framework is linked, and each thing asked of it here is a
        /// thing it answers.
        #[test]
        fn the_framework_answers_what_is_asked_of_it_and_a_bare_binary_stands_down() {
            assert!(!available(), "a test is no bundle: no centre");
            post(1, 2, Words { title: "t".into(), subtitle: "s".into(), body: "b".into() });
            withdraw(1, 2);
            flush();
            install();
            assert_eq!(clicked(), []);
            let class_answers = |class: &str, sel: Sel| -> bool {
                let c = Class::get(class).unwrap_or_else(|| panic!("no {class}: the framework is not linked"));
                // SAFETY: a class asked what it answers
                let yes: BOOL = unsafe { msg_send![c, respondsToSelector: sel] };
                yes != NO
            };
            let answers = |class: &str, sel: Sel| -> bool {
                let c = Class::get(class).unwrap_or_else(|| panic!("no {class}: the framework is not linked"));
                // SAFETY: a class asked what its instances answer
                let yes: BOOL = unsafe { msg_send![c, instancesRespondToSelector: sel] };
                yes != NO
            };
            assert!(class_answers("UNUserNotificationCenter", sel!(currentNotificationCenter)));
            assert!(class_answers("UNNotificationRequest", sel!(requestWithIdentifier:content:trigger:)));
            assert!(class_answers("UNNotificationSound", sel!(defaultSound)));
            for sel in [sel!(setDelegate:), sel!(removeAllDeliveredNotifications), sel!(requestAuthorizationWithOptions:completionHandler:), sel!(addNotificationRequest:withCompletionHandler:), sel!(removeDeliveredNotificationsWithIdentifiers:), sel!(removePendingNotificationRequestsWithIdentifiers:)] {
                assert!(answers("UNUserNotificationCenter", sel), "{}", sel.name());
            }
            for sel in [sel!(setTitle:), sel!(setSubtitle:), sel!(setBody:), sel!(setSound:), sel!(setThreadIdentifier:), sel!(setUserInfo:), sel!(userInfo)] {
                assert!(answers("UNMutableNotificationContent", sel), "{}", sel.name());
            }
            assert!(answers("UNNotificationResponse", sel!(notification)) && answers("UNNotification", sel!(request)) && answers("UNNotificationRequest", sel!(content)));
            // the name a place goes by is its own, and this run's
            assert_eq!(name(1, 2), name(1, 2));
            assert_ne!(name(1, 2), name(2, 1));
        }
    }
}

/// Elsewhere there is no notification centre: nothing is said.
#[cfg(not(target_os = "macos"))]
mod mac {
    use super::Words;

    pub fn install() {}
    pub fn available() -> bool {
        false
    }
    pub fn frontmost() -> bool {
        true
    }
    pub fn clicked() -> Vec<(u64, u64)> {
        Vec::new()
    }
    pub fn post(_tab: u64, _window: u64, _words: Words) {}
    pub fn flush() {}
    pub fn withdraw(_tab: u64, _window: u64) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_core::state::WindowStatus;
    use apex_core::status::{Kind, State};
    use apex_core::{AttachmentKind, Log, Rect, SERVER};

    const A: TabId = TabId(1);
    const B: TabId = TabId(2);

    fn place(tab: TabId, w: u64, tone: Tone, since: u64) -> Place {
        Place { key: (tab, WindowId(w)), tone, since, unseen: true, in_sight: false }
    }

    /// A notifier that has looked at both sessions, nothing wanting.
    fn looked() -> Said {
        let mut said = Said::default();
        assert_eq!(step(&mut said, &[A, B], &[A, B], &[], true, true), []);
        said
    }

    fn key(tab: TabId, w: u64) -> Key {
        (tab, WindowId(w))
    }

    #[test]
    fn what_needs_the_user_is_said_unless_its_window_is_in_sight() {
        let mut said = looked();
        let all = [A, B];
        // apex in front, the window in sight: nothing
        let seen = Place { in_sight: true, ..place(A, 1, Tone::Needs, 10) };
        assert_eq!(step(&mut said, &all, &all, &[seen], true, true), []);
        // nor later, when it is out of sight and still the same asking
        let hidden = Place { in_sight: false, ..seen };
        assert_eq!(step(&mut said, &all, &all, &[hidden], false, true), []);
        // apex in front, the window not in sight (stashed, or in a
        // session not shown): said
        assert_eq!(step(&mut said, &all, &all, &[hidden, place(B, 5, Tone::Needs, 11)], true, true), [Say::Post(key(B, 5))]);
        // apex not in front: said, whatever is showing behind
        assert_eq!(step(&mut said, &all, &all, &[hidden, place(B, 5, Tone::Needs, 11), place(A, 2, Tone::Needs, 12)], false, true), [Say::Post(key(A, 2))]);
    }

    #[test]
    fn what_is_done_or_failed_is_said_only_while_apex_is_not_in_front() {
        let all = [A, B];
        for tone in [Tone::Done, Tone::Failed] {
            // in front: its rows and dots say it, in sight or not
            let mut said = looked();
            assert_eq!(step(&mut said, &all, &all, &[place(A, 1, tone, 10), Place { in_sight: true, ..place(A, 2, tone, 10) }, place(B, 3, tone, 10)], true, true), []);
            // and it is not said after, apex having gone to the back
            assert_eq!(step(&mut said, &all, &all, &[place(A, 1, tone, 10), place(A, 2, tone, 10), place(B, 3, tone, 10)], false, true), []);
            // away: said
            let mut said = looked();
            assert_eq!(step(&mut said, &all, &all, &[place(A, 1, tone, 10), place(B, 3, tone, 10)], false, true), [Say::Post(key(A, 1)), Say::Post(key(B, 3))]);
        }
    }

    #[test]
    fn a_place_is_said_once_for_each_change_and_not_while_it_stands() {
        let mut said = looked();
        let all = [A, B];
        let asks = place(A, 1, Tone::Needs, 10);
        assert_eq!(step(&mut said, &all, &all, &[asks], false, true), [Say::Post(asks.key)]);
        // standing, tick after tick, apex coming forward and going back:
        // not again
        for frontmost in [false, true, false] {
            assert_eq!(step(&mut said, &all, &all, &[asks], frontmost, true), []);
        }
        // it asks something else (the same tone, since later): again,
        // over the one before
        let again = place(A, 1, Tone::Needs, 20);
        assert_eq!(step(&mut said, &all, &all, &[again], false, true), [Say::Post(asks.key)]);
        // answered, at work (it wants nothing), then done: the one that
        // stood taken back, and the end said
        assert_eq!(step(&mut said, &all, &all, &[], false, true), [Say::Withdraw(asks.key)]);
        assert_eq!(step(&mut said, &all, &all, &[place(A, 1, Tone::Done, 30)], false, true), [Say::Post(asks.key)]);
        // done, then failed between two ticks, apex in front by then: the
        // one that stood is not left saying "done"
        assert_eq!(step(&mut said, &all, &all, &[place(A, 1, Tone::Failed, 40)], true, true), [Say::Withdraw(asks.key)]);
        assert_eq!(step(&mut said, &all, &all, &[place(A, 1, Tone::Failed, 40)], false, true), []);
    }

    #[test]
    fn what_was_said_is_taken_back_when_its_place_is_attended_to_or_stops_wanting() {
        let mut said = looked();
        let all = [A, B];
        let (asks, done) = (place(A, 1, Tone::Needs, 10), place(B, 2, Tone::Done, 11));
        assert_eq!(step(&mut said, &all, &all, &[asks, done], false, true), [Say::Post(asks.key), Say::Post(done.key)]);
        // what is done, seen: it wants nothing, and is taken back
        assert_eq!(step(&mut said, &all, &all, &[asks], true, true), [Say::Withdraw(done.key)]);
        // what is blocked, clicked in: it wants the user still, but its
        // notification is taken, and so is the Mac's -- and it is not
        // said again while it stands
        let attended = Place { unseen: false, ..asks };
        assert_eq!(step(&mut said, &all, &all, &[attended], true, true), [Say::Withdraw(asks.key)]);
        assert_eq!(step(&mut said, &all, &all, &[attended], false, true), []);
        // one said before its own notification was seen to stand is not
        // taken back for that: only once it stood and was taken
        let early = Place { unseen: false, ..place(A, 3, Tone::Needs, 12) };
        assert_eq!(step(&mut said, &all, &all, &[attended, early], false, true), [Say::Post(early.key)]);
        assert_eq!(step(&mut said, &all, &all, &[attended, early], false, true), []);
        assert_eq!(step(&mut said, &all, &all, &[attended, Place { unseen: true, ..early }], false, true), []);
        assert_eq!(step(&mut said, &all, &all, &[attended, early], false, true), [Say::Withdraw(early.key)]);
    }

    #[test]
    fn what_a_session_held_when_first_seen_is_no_news_and_one_on_its_way_is_left_alone() {
        let mut said = Said::default();
        // the first look at A: what it has is not said
        assert_eq!(step(&mut said, &[A], &[A], &[place(A, 1, Tone::Needs, 10)], false, true), []);
        // B attaches with something waiting: not said either; what comes
        // to A after is
        let (old, new) = (place(B, 5, Tone::Failed, 3), place(A, 2, Tone::Done, 20));
        assert_eq!(step(&mut said, &[A, B], &[A, B], &[place(A, 1, Tone::Needs, 10), old, new], false, true), [Say::Post(new.key)]);
        // A between its tab and the window, no replica held this moment:
        // what was said of it stands, and is not said again when it is back
        assert_eq!(step(&mut said, &[A, B], &[B], &[old], false, true), []);
        assert_eq!(step(&mut said, &[A, B], &[A, B], &[place(A, 1, Tone::Needs, 10), old, new], false, true), []);
        // its tab closed: taken back
        assert_eq!(step(&mut said, &[B], &[B], &[old], false, true), [Say::Withdraw(new.key)]);
    }

    #[test]
    fn with_the_switch_off_nothing_is_said_and_what_was_is_taken_back() {
        let mut said = looked();
        let all = [A, B];
        let asks = place(A, 1, Tone::Needs, 10);
        assert_eq!(step(&mut said, &all, &all, &[asks], false, true), [Say::Post(asks.key)]);
        assert_eq!(step(&mut said, &all, &all, &[asks, place(B, 2, Tone::Failed, 11)], false, false), [Say::Withdraw(asks.key)]);
        // on again: what stood through it is not news
        assert_eq!(step(&mut said, &all, &all, &[asks, place(B, 2, Tone::Failed, 11)], false, true), []);
        assert_eq!(step(&mut said, &all, &all, &[asks, place(B, 2, Tone::Failed, 11), place(B, 3, Tone::Done, 12)], false, true), [Say::Post(key(B, 3))]);
    }

    #[test]
    fn a_notification_names_the_window_its_session_and_what_it_says() {
        let mut log = Log::new();
        let (a, _) = log.attach(AttachmentKind::Ui, "ui");
        let mut node = Node::new(a);
        node.catch_up(&log).unwrap();
        let col = node.init_session(&mut log).unwrap();
        node.resize_layout(&mut log, Rect::new(0, 0, 1000, 600)).unwrap();
        let w = node.new_window(&mut log, col, "/tmp/proj/build.rs", "").unwrap();
        let other = node.new_window(&mut log, col, "/tmp/proj/b", "").unwrap();
        node.set_window_status(&mut log, w, Some(WindowStatus { state: State::Blocked, kind: Some(Kind::Permission), progress: None, msg: Some("Allow Bash:\nrm -rf build".into()), by: SERVER, since: 5 })).unwrap();
        let said = words(&node, w, "work", None);
        assert_eq!(said.title, crate::sidebar::title(&node, w, None, 60));
        assert!(said.title.contains("build.rs"), "{}", said.title);
        assert_eq!((said.subtitle.as_str(), said.body.as_str()), ("work", "Allow Bash: rm -rf build"));
        // on another host: the session, and where
        assert_eq!(words(&node, w, "work", Some("devbox")).subtitle, "work on devbox");
        // a status with no message: its state's word, as its row says it
        node.set_window_status(&mut log, other, Some(WindowStatus { state: State::Error, kind: None, progress: None, msg: None, by: SERVER, since: 6 })).unwrap();
        assert_eq!(Some(words(&node, other, "work", None).body), node.place_status(other).and_then(|s| s.text()));
        // in sight: in the tiling, not stashed
        assert!(in_tiling(&node, w) && in_tiling(&node, other));
        node.stash_window(&mut log, w).unwrap();
        assert!(!in_tiling(&node, w) && in_tiling(&node, other));
    }
}
