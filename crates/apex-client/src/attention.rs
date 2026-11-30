//! The notifications the app is carrying, across every session it has
//! open -- shown in a window or parked in a tab -- and what the Dock
//! says about them: its icon bounces when one comes while no window of
//! the app's is in front, and carries the latest, as the sidebar
//! button's badge does another session's: the symbol of the status that
//! asks for the user (done, blocked, failed), or a blue dot. A
//! notification is what has not been seen (`activity`): a failure looked
//! at is no longer carried, here or on the Dock.
//!
//! A session's own notifications are in the order they were raised, but
//! the entry that raised each (`Notification::at`) is a sequence in that
//! session's metalog and means nothing beside another session's. So the
//! order across sessions is the order the app first saw them, kept here
//! as a queue: what ⌘G walks.

use std::collections::HashSet;

use gpui::{App, Global};
use objc::runtime::Object;
use objc::{class, msg_send, sel, sel_impl};

use apex_core::{Seq, WindowId};

use crate::app::Acme;
use crate::pool::{Pool, TabId};

/// A notification the app is carrying: the tab it is in, the window it
/// is about, and the entry that raised it.
pub type Note = (TabId, WindowId, Seq);

/// The notifications seen so far, oldest first.
#[derive(Default)]
struct Queue(Vec<Note>);

impl Global for Queue {}

/// Every tick: what each session has now, against what it had. One that
/// has come since, with no window of the app's in front, bounces the
/// Dock icon once; and the icon carries how many are waiting. A session
/// seen for the first time brings no bounce for what it already had.
pub fn tick(cx: &mut App) {
    let mut active = false;
    let mut now = Pool::notifications(cx);
    for h in cx.windows().into_iter().filter_map(|w| w.downcast::<Acme>()) {
        if let Ok(a) = h.read(cx) {
            active |= a.app_active();
            now.push((a.tab, a.node.notifications().map(|n| (n.window, n.at)).collect()));
        }
    }
    let looked: HashSet<TabId> = cx.default_global::<Looked>().0.clone();
    cx.default_global::<Looked>().0 = now.iter().map(|(id, _)| *id).collect();
    let queue = cx.default_global::<Queue>();
    let came = advance(&mut queue.0, &looked, &now);
    let latest = queue.0.last().copied();
    let mark = latest.map(|n| mark_of(cx, n));
    if cx.default_global::<Shown>().0 != Some(mark) {
        cx.default_global::<Shown>().0 = Some(mark);
        badge(mark);
    }
    if came && !active {
        bounce();
    }
}

/// What a notification shows: the state and kind of its window's status,
/// when that is what asks for the user; none, a notification saying no
/// more.
pub type Mark = Option<(apex_core::status::State, Option<apex_core::status::Kind>)>;

/// Notification `n`'s mark, from its session as it is now: shown in a
/// window, or parked.
pub fn mark_of(cx: &App, (tab, w, _): Note) -> Mark {
    let asks = |node: &apex_core::Node| node.window_status(w).filter(|s| crate::activity::asks(s.state)).map(|s| (s.state, s.kind));
    for h in cx.windows().into_iter().filter_map(|w| w.downcast::<Acme>()) {
        if let Ok(a) = h.read(cx) {
            if a.tab == tab {
                return asks(&a.node);
            }
        }
    }
    Pool::parked_nodes(cx).into_iter().find(|(id, _, _)| *id == tab).and_then(|(_, _, node)| asks(node))
}

/// The Dock icon's mark as last drawn: none before the first.
#[derive(Default)]
struct Shown(Option<Option<Mark>>);

impl Global for Shown {}

/// The queue against what the sessions hold now: what has gone is
/// dropped, what has come is put at the end -- each session's in its own
/// order, since only the app can say how two sessions' compare. True if
/// any of what came is news, which a session the app is seeing for the
/// first time (not in `looked`) never is: it brought its own along.
fn advance(queue: &mut Vec<Note>, looked: &HashSet<TabId>, now: &[(TabId, Vec<(WindowId, Seq)>)]) -> bool {
    let here: HashSet<(TabId, Seq)> = now.iter().flat_map(|(id, ns)| ns.iter().map(|(_, at)| (*id, *at))).collect();
    let known: HashSet<(TabId, Seq)> = queue.iter().map(|(id, _, at)| (*id, *at)).collect();
    queue.retain(|(id, _, at)| here.contains(&(*id, *at)));
    let mut came = false;
    for (id, ns) in now {
        for (w, at) in ns {
            if !known.contains(&(*id, *at)) {
                queue.push((*id, *w, *at));
                came |= looked.contains(id);
            }
        }
    }
    came
}

/// A place that wants the user (`activity::look`: blocked; done or
/// failed and not yet seen), or a window a tool raised a notification on
/// that says no more -- the place's (a chain of lenses is one, named by
/// its top, with the most pressing of what its windows say).
#[derive(Clone, PartialEq, Debug)]
pub struct Wait {
    pub tab: TabId,
    /// The window to go to: the one that says it.
    pub window: WindowId,
    /// The place's name, and its session's.
    pub name: String,
    pub session: String,
    /// Its status's state and kind; none, a notification saying no more.
    pub state: Option<apex_core::status::State>,
    pub kind: Option<apex_core::status::Kind>,
    pub says: String,
    /// Since when (seconds), where a status says.
    pub since: Option<u64>,
    /// Worked in since it said this (`visit`), and waiting still.
    pub visited: bool,
}

/// A status as it stood when its window was worked in: the window, how
/// pressing, and since when -- said again, it is another, not visited.
type Stood = (TabId, WindowId, u8, u64);

/// What has been worked in while it waited (`visit`). The app's own: a
/// window that is blocked stays in the list, looked at or not, until its
/// program is unblocked, and this is only how loudly it is listed.
static VISITED: std::sync::Mutex<Option<HashSet<Stood>>> = std::sync::Mutex::new(None);

/// Window `w` of tab `tab` worked in (a click, a key): blocked, which
/// looking at clears nothing of, it is visited. (Done and failed are
/// over once seen: `activity`.)
pub fn visit(tab: TabId, node: &apex_core::Node, w: WindowId) {
    if let Some(s) = node.window_status(w).filter(|s| s.state == apex_core::status::State::Blocked) {
        VISITED.lock().unwrap().get_or_insert_with(HashSet::new).insert((tab, w, s.state.rank(), s.since));
    }
}

/// What waits in one session (`node`, tab `tab`'s, called `session`),
/// in no order: a row a place. A place that wants the user is listed by
/// the status that says so, at the window that says it; one with only a
/// notification on it -- a tool's, saying no more, or one left on a
/// status that asks nothing -- as wanting the user and no more. What has
/// been seen (a failure looked at, a turn done and read) is not listed.
pub fn waits(tab: TabId, session: &str, node: &apex_core::Node) -> Vec<Wait> {
    let visited = VISITED.lock().unwrap();
    let l = &node.state.layout;
    let mut tops: Vec<WindowId> = node.state.windows.keys().map(|w| l.top_of(*w)).collect();
    tops.sort();
    tops.dedup();
    let mut out: Vec<Wait> = Vec::new();
    for top in tops {
        let chain = l.chain(top);
        let wants = crate::activity::look(node, top).is_some_and(|k| k.wants());
        let noted = chain.iter().copied().find(|w| node.window_notified(*w));
        if !wants && noted.is_none() {
            continue;
        }
        // the window that says it: the most pressing of the chain's, the
        // top's of those alike (as `Node::place_status` has it)
        let said = if wants { chain.iter().rev().filter_map(|&w| Some((w, node.window_status(w)?))).max_by_key(|(_, s)| s.state.rank()) } else { None };
        let (window, said) = match said {
            Some((w, s)) => (w, Some(s)),
            None => (noted.unwrap_or(top), None),
        };
        out.push(Wait {
            tab,
            window,
            name: crate::sidebar::names(node, top).0,
            session: session.to_string(),
            state: said.as_ref().map(|s| s.state),
            kind: said.as_ref().and_then(|s| s.kind),
            says: said.as_ref().and_then(|s| s.text()).unwrap_or_else(|| "Wants you".to_string()),
            since: said.as_ref().map(|s| s.since).filter(|s| *s > 0),
            visited: said.as_ref().is_some_and(|s| visited.as_ref().is_some_and(|v| v.contains(&(tab, window, s.state.rank(), s.since)))),
        });
    }
    out
}

/// The list's order: by how pressing (blocked, failed, done, then a
/// notification saying no more); of those alike, the ones not yet
/// visited first; and then the longest waiting first.
pub fn order(waits: &mut [Wait]) {
    waits.sort_by_key(|w| (std::cmp::Reverse(w.state.map_or(0, |s| s.rank())), w.visited, w.since.unwrap_or(u64::MAX)));
}

/// The tabs the app has looked at: what one already had when it was
/// first seen is no news.
#[derive(Default)]
struct Looked(HashSet<TabId>);

impl Global for Looked {}

/// The notifications waiting, oldest first.
pub fn queue(cx: &App) -> Vec<Note> {
    cx.try_global::<Queue>().map(|q| q.0.clone()).unwrap_or_default()
}

/// The space bunny, the sticker's own shape on nothing (`mac/space-bunny-1024.png`).
const ICON: &[u8] = include_bytes!("../../../mac/space-bunny-1024.png");

/// The Dock's icon, set as the app runs: the sticker's own outline, with
/// no square round it. (The bundle's icon, shown while it does not run,
/// is the sticker on a navy square, `mac/apex.icon`: since macOS 26 a
/// bundle's icon is a rounded square whatever it is drawn as.)
pub fn dock_icon() {
    // SAFETY: AppKit on the main thread, at launch; the data is copied.
    unsafe {
        let data: *mut Object = msg_send![class!(NSData), dataWithBytes: ICON.as_ptr() length: ICON.len()];
        let image: *mut Object = msg_send![class!(NSImage), alloc];
        let image: *mut Object = msg_send![image, initWithData: data];
        if image.is_null() {
            return;
        }
        let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, setApplicationIconImage: image];
    }
}

/// `-[NSApplication requestUserAttention:]`, informational: one bounce.
fn bounce() {
    const NS_INFORMATIONAL_REQUEST: isize = 10;
    unsafe {
        let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
        let _: isize = msg_send![app, requestUserAttention: NS_INFORMATIONAL_REQUEST];
    }
}

/// The SF Symbol a status's mark is drawn with on the Dock icon, on its
/// disc: as the app's own icons say it in a tag (`status_icon`).
fn symbol(state: apex_core::status::State, kind: Option<apex_core::status::Kind>) -> &'static str {
    use apex_core::status::{Kind, State};
    match (state, kind) {
        (State::Done, _) => "checkmark",
        (State::Blocked, Some(Kind::Question)) => "questionmark",
        (State::Blocked, Some(Kind::Auth)) => "lock.fill",
        (State::Error, _) => "exclamationmark",
        _ => "hand.raised.fill",
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Rect {
    origin: Point,
    size: Point,
}

/// The latest notification on the Dock icon (`None`: none waiting, the
/// icon as it is): over the bunny's top right, on a disc ringed in white,
/// a blue dot -- or, its status asking for the user, its symbol, white
/// on the stale gold.
fn badge(mark: Option<Mark>) {
    let Some(mark) = mark else {
        dock_icon();
        return;
    };
    let t = crate::theme::theme();
    let img = marked(mark, t.accent, t.stale);
    if img.is_null() {
        return;
    }
    // SAFETY: AppKit on the main thread; the image is ours to release
    unsafe {
        let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, setApplicationIconImage: img];
        let _: () = msg_send![img, release];
        // and no count over it, as there was
        let tile: *mut Object = msg_send![app, dockTile];
        if !tile.is_null() {
            let nil: *mut Object = std::ptr::null_mut();
            let _: () = msg_send![tile, setBadgeLabel: nil];
        }
    }
}

/// The Dock icon with `mark` over it (`badge`), in the theme's `accent`
/// and `stale`: an image of the caller's to release, or nil.
fn marked(mark: Mark, accent: u32, stale: u32) -> *mut Object {
    let color = |rgb: u32| -> *mut Object {
        let c = |s: u32| f64::from((rgb >> s) & 0xff) / 255.;
        // SAFETY: a plain AppKit class method; the colour is autoreleased
        unsafe { msg_send![class!(NSColor), colorWithSRGBRed: c(16) green: c(8) blue: c(0) alpha: 1.0f64] }
    };
    const SIDE: f64 = 1024.;
    // SAFETY: AppKit on the main thread, drawing into an image of our
    // own; everything made here is autoreleased or released.
    unsafe {
        let data: *mut Object = msg_send![class!(NSData), dataWithBytes: ICON.as_ptr() length: ICON.len()];
        let base: *mut Object = msg_send![class!(NSImage), alloc];
        let base: *mut Object = msg_send![base, initWithData: data];
        if base.is_null() {
            return std::ptr::null_mut();
        }
        let img: *mut Object = msg_send![class!(NSImage), alloc];
        let img: *mut Object = msg_send![img, initWithSize: Point { x: SIDE, y: SIDE }];
        let _: () = msg_send![img, lockFocus];
        let whole = Rect { origin: Point { x: 0., y: 0. }, size: Point { x: SIDE, y: SIDE } };
        let zero = Rect { origin: Point { x: 0., y: 0. }, size: Point { x: 0., y: 0. } };
        // NSCompositingOperationSourceOver
        let _: () = msg_send![base, drawInRect: whole fromRect: zero operation: 2usize fraction: 1.0f64];
        let disc = |d: f64, inset: f64, ink: *mut Object| {
            let r = Rect { origin: Point { x: SIDE - d - inset, y: SIDE - d - inset }, size: Point { x: d, y: d } };
            let path: *mut Object = msg_send![class!(NSBezierPath), bezierPathWithOvalInRect: r];
            let _: () = msg_send![ink, set];
            let _: () = msg_send![path, fill];
            r
        };
        let white = color(0xFFFFFF);
        match mark {
            None => {
                disc(300., 40., white);
                disc(252., 64., color(accent));
            }
            Some((state, kind)) => {
                disc(400., 16., white);
                let r = disc(352., 40., color(stale));
                let name = std::ffi::CString::new(symbol(state, kind)).unwrap();
                let name: *mut Object = msg_send![class!(NSString), stringWithUTF8String: name.as_ptr()];
                let nil: *mut Object = std::ptr::null_mut();
                let sym: *mut Object = msg_send![class!(NSImage), imageWithSystemSymbolName: name accessibilityDescription: nil];
                if !sym.is_null() {
                    // NSFontWeightBold, in white
                    let size: *mut Object = msg_send![class!(NSImageSymbolConfiguration), configurationWithPointSize: 190.0f64 weight: 0.4f64];
                    let colors: *mut Object = msg_send![class!(NSArray), arrayWithObject: white];
                    let paint: *mut Object = msg_send![class!(NSImageSymbolConfiguration), configurationWithPaletteColors: colors];
                    let conf: *mut Object = msg_send![size, configurationByApplyingConfiguration: paint];
                    let sym: *mut Object = msg_send![sym, imageWithSymbolConfiguration: conf];
                    if !sym.is_null() {
                        let s: Point = msg_send![sym, size];
                        let at = Rect { origin: Point { x: r.origin.x + (r.size.x - s.x) / 2., y: r.origin.y + (r.size.y - s.y) / 2. }, size: s };
                        let _: () = msg_send![sym, drawInRect: at fromRect: zero operation: 2usize fraction: 1.0f64];
                    }
                }
            }
        }
        let _: () = msg_send![img, unlockFocus];
        let _: () = msg_send![base, release];
        img
    }
}

/// The beep a Mac makes when there is nowhere to go (`NSBeep`).
pub fn beep() {
    // SAFETY: a plain AppKit function of no arguments.
    unsafe { NSBeep() }
}

#[link(name = "AppKit", kind = "framework")]
extern "C" {
    fn NSBeep();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(n: u64) -> TabId {
        TabId(n)
    }

    /// The Dock icon with each mark, written as PNGs to $APEX_DOCK_OUT,
    /// to be looked at.
    #[test]
    #[ignore]
    fn the_dock_icons_marks_drawn() {
        use apex_core::status::{Kind, State};
        let Ok(out) = std::env::var("APEX_DOCK_OUT") else { return };
        let marks: [(&str, Mark); 6] = [("dot", None), ("done", Some((State::Done, None))), ("hand", Some((State::Blocked, Some(Kind::Permission)))), ("question", Some((State::Blocked, Some(Kind::Question)))), ("lock", Some((State::Blocked, Some(Kind::Auth)))), ("error", Some((State::Error, None)))];
        for (name, m) in marks {
            let img = marked(m, 0x007D9C, 0xC79A00);
            assert!(!img.is_null());
            // SAFETY: AppKit, our image
            unsafe {
                let tiff: *mut Object = msg_send![img, TIFFRepresentation];
                let rep: *mut Object = msg_send![class!(NSBitmapImageRep), imageRepWithData: tiff];
                let props: *mut Object = msg_send![class!(NSDictionary), dictionary];
                // NSBitmapImageFileTypePNG
                let png: *mut Object = msg_send![rep, representationUsingType: 4usize properties: props];
                let len: usize = msg_send![png, length];
                let bytes: *const u8 = msg_send![png, bytes];
                std::fs::write(format!("{out}/{name}.png"), std::slice::from_raw_parts(bytes, len)).unwrap();
            }
        }
    }

    #[test]
    fn what_waits_is_listed_most_pressing_first() {
        use apex_core::status::State;
        let wait = |n: u64, state: Option<State>, since: Option<u64>, visited: bool| Wait { tab: tab(1), window: WindowId(n), name: String::new(), session: String::new(), state, kind: None, says: String::new(), since, visited };
        let mut v = vec![
            wait(1, None, None, false),
            wait(2, Some(State::Done), Some(50), false),
            wait(3, Some(State::Error), Some(10), false),
            wait(4, Some(State::Blocked), Some(30), true),
            wait(5, Some(State::Blocked), Some(40), false),
            wait(6, Some(State::Blocked), Some(20), false),
        ];
        order(&mut v);
        // blocked before failed before done before a bare notification;
        // of the blocked, those not yet looked at first, the longest
        // waiting of them first
        assert_eq!(v.iter().map(|w| w.window.0).collect::<Vec<_>>(), vec![6, 5, 4, 3, 2, 1]);
    }

    #[test]
    fn a_failure_seen_is_no_longer_listed_and_one_blocked_stays() {
        use apex_core::state::WindowStatus;
        use apex_core::status::State;
        use apex_core::{AttachmentKind, Log, Node, Rect, SERVER};
        let mut log = Log::new();
        let (a, _) = log.attach(AttachmentKind::Ui, "ui");
        let mut node = Node::new(a);
        node.catch_up(&log).unwrap();
        let col = node.init_session(&mut log).unwrap();
        node.resize_layout(&mut log, Rect::new(0, 0, 1000, 600)).unwrap();
        let status = |state, msg: &str| WindowStatus { state, kind: None, progress: None, msg: Some(msg.to_string()), by: SERVER, since: 5 };
        let build = node.new_window(&mut log, col, "/tmp/proj/build", "").unwrap();
        let agent = node.new_window(&mut log, col, "/tmp/proj/agent", "").unwrap();
        let tool = node.new_window(&mut log, col, "/tmp/proj/tool", "").unwrap();
        let busy = node.new_window(&mut log, col, "/tmp/proj/busy", "").unwrap();
        // (the daemon's part: a notification as a status comes to ask)
        let note = |log: &mut Log, node: &mut Node, w: WindowId, on: bool| {
            if on { log.notify(SERVER, w) } else { log.unnotify(w) };
            node.catch_up(log).unwrap();
        };
        node.set_window_status(&mut log, build, Some(status(State::Error, "make failed"))).unwrap();
        note(&mut log, &mut node, build, true);
        node.set_window_status(&mut log, agent, Some(status(State::Blocked, "Wants to run make"))).unwrap();
        note(&mut log, &mut node, agent, true);
        // a tool's notification, saying no more; and one merely at work
        note(&mut log, &mut node, tool, true);
        node.set_window_status(&mut log, busy, Some(status(State::Working, "Indexing"))).unwrap();
        let listed = |node: &Node| {
            let mut v = waits(tab(7), "main", node);
            order(&mut v);
            v.iter().map(|w| (w.window, w.state, w.says.clone())).collect::<Vec<_>>()
        };
        assert_eq!(listed(&node), [(agent, Some(State::Blocked), "Wants to run make".to_string()), (build, Some(State::Error), "make failed".to_string()), (tool, None, "Wants you".to_string())]);
        // all three looked at (their notifications taken): the failure
        // is seen and goes, its status standing still; the tool's goes
        // with its notification; the blocked one stays until its program
        // goes on
        for w in [build, agent, tool] {
            note(&mut log, &mut node, w, false);
        }
        assert_eq!(node.window_status(build).map(|s| s.state), Some(State::Error));
        assert_eq!(listed(&node), [(agent, Some(State::Blocked), "Wants to run make".to_string())]);
        // done: listed while not yet seen, and no longer
        node.set_window_status(&mut log, agent, Some(status(State::Done, "Built"))).unwrap();
        assert_eq!(listed(&node), []);
        note(&mut log, &mut node, agent, true);
        assert_eq!(listed(&node), [(agent, Some(State::Done), "Built".to_string())]);
        note(&mut log, &mut node, agent, false);
        assert_eq!(listed(&node), []);
    }

    #[test]
    fn the_queue_keeps_them_in_the_order_they_came() {
        let (a, b) = (tab(1), tab(2));
        let mut q: Vec<Note> = Vec::new();
        let mut looked: HashSet<TabId> = HashSet::new();
        // the first look at a session: what it has is queued, and is no news
        let came = advance(&mut q, &looked, &[(a, vec![(WindowId(1), 7)])]);
        assert!(!came, "a session first seen brings no news");
        assert_eq!(q, vec![(a, WindowId(1), 7)]);
        looked.insert(a);
        // another in the same session, and one in a session also new
        let came = advance(&mut q, &looked, &[(a, vec![(WindowId(1), 7), (WindowId(2), 9)]), (b, vec![(WindowId(5), 2)])]);
        assert!(came, "the one in the session we had is news");
        assert_eq!(q, vec![(a, WindowId(1), 7), (a, WindowId(2), 9), (b, WindowId(5), 2)]);
        looked.insert(b);
        // the oldest is taken: it goes, the rest keep their order
        let came = advance(&mut q, &looked, &[(a, vec![(WindowId(2), 9)]), (b, vec![(WindowId(5), 2)])]);
        assert!(!came);
        assert_eq!(q, vec![(a, WindowId(2), 9), (b, WindowId(5), 2)]);
        // one raised again after being lowered is another notification,
        // and goes to the end
        let came = advance(&mut q, &looked, &[(a, vec![(WindowId(2), 9), (WindowId(1), 11)]), (b, vec![(WindowId(5), 2)])]);
        assert!(came);
        assert_eq!(q, vec![(a, WindowId(2), 9), (b, WindowId(5), 2), (a, WindowId(1), 11)]);
        // and with none left, nothing is queued
        let came = advance(&mut q, &looked, &[(a, vec![]), (b, vec![])]);
        assert!(!came);
        assert!(q.is_empty());
    }
}
