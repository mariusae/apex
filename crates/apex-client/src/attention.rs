//! What wants the user, across every session the app has open -- shown
//! in a window or parked in a tab -- and what the Dock says about it.
//!
//! It is one set (`wanting`): the places `activity` says want the user
//! -- blocked, or done or failed and not yet seen -- in every session
//! the app holds a replica of, the most pressing first: what needs the
//! user, then what failed, then what is done, the oldest first of each.
//! ⌘J walks it, the Dock's mark and the sidebar button's badge are its
//! first, and a session's rows and disc in the sidebar say the same of
//! the same places, asking the same rule. After them, a tool's bare
//! notification, on a window whose status asks nothing: a blue dot.
//!
//! A notification is the daemon's, raised as a status comes to ask, and
//! is what has not been seen: a failure looked at is no longer carried,
//! here or on the Dock. What is blocked is carried until its program
//! goes on, its notification taken or not. The Dock's icon bounces when
//! a notification comes while no window of the app's is in front; and
//! what comes to want the user out of sight is said to the Mac
//! (`notify`).
//!
//! A session's own notifications are in the order they were raised, but
//! the entry that raised each (`Notification::at`) is a sequence in that
//! session's metalog and means nothing beside another session's. So the
//! order of the bare ones across sessions is the order the app first saw
//! them, kept here as a queue; the places' is their statuses' own, which
//! say since when by the clock.

use std::collections::HashSet;

use gpui::{App, Global};
use objc::runtime::Object;
use objc::{class, msg_send, sel, sel_impl};

use apex_core::{Node, Seq, WindowId};

use crate::activity::Look;
use crate::app::Acme;
use crate::pool::{Pool, TabId};

/// A notification the app is carrying: the tab it is in, the window it
/// is about, and the entry that raised it.
pub type Note = (TabId, WindowId, Seq);

/// The notifications seen so far, oldest first.
#[derive(Default)]
struct Queue(Vec<Note>);

impl Global for Queue {}

/// A place that wants the user: the tab it is in, its window, how its
/// work stands (whichever of its bodies says so) -- none for a tool's
/// bare notification -- and since when, in seconds since the epoch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Want {
    pub tab: TabId,
    pub window: WindowId,
    pub look: Option<Look>,
    pub since: u64,
}

/// The places that want the user in `sessions`, each a tab and its
/// replica: every place whose look wants (`activity`), the most pressing
/// first and the oldest first of those alike; then the notifications of
/// `queue` that are on no such place, in the queue's order.
pub fn wanting(sessions: &[(TabId, &Node)], queue: &[Note]) -> Vec<Want> {
    let mut set: Vec<Want> = Vec::new();
    for (tab, node) in sessions {
        for w in crate::activity::places(node) {
            if let Some(look) = crate::activity::look(node, w).filter(|l| l.wants()) {
                set.push(Want { tab: *tab, window: w, look: Some(look), since: node.window_status(w).map_or(0, |s| s.since) });
            }
        }
    }
    // (stable: of those alike in both, the sessions' order and the tiling's)
    set.sort_by_key(|w| (w.look.map_or(u8::MAX, Look::urgency), w.since));
    for (tab, w, _) in queue {
        let Some((_, node)) = sessions.iter().find(|(id, _)| id == tab) else { continue };
        if node.state.window(*w).is_err() {
            continue;
        }
        if !set.iter().any(|x| x.tab == *tab && x.window == *w) {
            set.push(Want { tab: *tab, window: *w, look: None, since: 0 });
        }
    }
    set
}

/// The places of a session that Mark All Seen marks: those done, or
/// failed, and not yet seen. Not what is blocked, which wants the user
/// until its program goes on; nor a tool's bare notification.
pub fn unseen(node: &Node) -> Vec<WindowId> {
    crate::activity::places(node).filter(|w| matches!(crate::activity::look(node, *w), Some(Look::Done { read: false } | Look::Failed { read: false }))).collect()
}

/// Where ⌘J goes: the place after `here` -- the one with the keys --
/// when that is one of the set, round to the first after the last; the
/// first, the keys being in none of them. None when nothing wants the
/// user.
pub fn next_after(set: &[Want], here: Option<(TabId, WindowId)>) -> Option<Want> {
    let at = here.and_then(|(tab, w)| set.iter().position(|x| x.tab == tab && x.window == w));
    set.get(at.map_or(0, |i| (i + 1) % set.len().max(1))).copied()
}

/// Every tick: what each session has now, against what it had. A
/// notification that has come since, with no window of the app's in
/// front, bounces the Dock icon once; and the icon carries the mark of
/// what wants the user most. A session seen for the first time brings no
/// bounce for what it already had.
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
    let came = advance(&mut cx.default_global::<Queue>().0, &looked, &now);
    let set = wanted(cx);
    let mark = set.first().map(|w| w.look);
    if cx.default_global::<Shown>().0 != Some(mark) {
        cx.default_global::<Shown>().0 = Some(mark);
        badge(mark);
    }
    // and what has come to want the user out of sight, said to the Mac
    crate::notify::tick(cx, &set);
    if came && !active {
        bounce();
    }
}

/// What wants the user now (`wanting`), asked of every session the app
/// holds: the shown one's replica and the parked ones'. Not to be asked
/// from inside the window (it is not to be read while it is told
/// something: `Acme::wants` there).
pub fn wanted(cx: &App) -> Vec<Want> {
    let shown: Vec<&Acme> = cx.windows().into_iter().filter_map(|w| w.downcast::<Acme>()).filter_map(|h| h.read(cx).ok()).collect();
    let mut sessions: Vec<(TabId, &Node)> = shown.iter().map(|a| (a.tab, &a.node)).collect();
    for (id, _, node) in Pool::parked_nodes(cx) {
        if !sessions.iter().any(|(s, _)| *s == id) {
            sessions.push((id, node));
        }
    }
    wanting(&sessions, &queue(cx))
}

/// What the Dock's icon shows: the look of the place that wants the user
/// most; none, a notification saying no more.
pub type Mark = Option<Look>;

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

/// The tabs the app has looked at: what one already had when it was
/// first seen is no news.
#[derive(Default)]
struct Looked(HashSet<TabId>);

impl Global for Looked {}

/// The notifications the app is carrying, in the order it saw them.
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

/// The SF Symbol a look that wants the user is drawn with on the Dock
/// icon, on its disc: as the app's own icons say it in a tag
/// (`status_icon`).
fn symbol(look: Look) -> &'static str {
    use apex_core::status::Kind;
    match look {
        Look::Done { .. } => "checkmark",
        Look::NeedsYou(Some(Kind::Question)) => "questionmark",
        Look::NeedsYou(Some(Kind::Auth)) => "lock.fill",
        Look::Failed { .. } => "exclamationmark",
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

/// What wants the user most, on the Dock icon (`None`: nothing does,
/// the icon as it is): over the bunny's top right, on a disc ringed in
/// white, its look's symbol, white on its tone (`Theme::tone`: the gold
/// it needs the user by, the blue of what is done, the red of what
/// failed -- the sidebar's dots' and the badge's) -- or, a bare
/// notification, a blue dot.
fn badge(mark: Option<Mark>) {
    let Some(mark) = mark else {
        dock_icon();
        return;
    };
    let t = crate::theme::theme();
    let img = marked(mark, t.accent, mark.and_then(Look::tone).map_or(t.stale, |tone| t.tone(tone)));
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

/// The Dock icon with `mark` over it (`badge`): a bare notification's
/// dot in the theme's `accent`, a look's symbol on a disc of `tone`. An
/// image of the caller's to release, or nil.
fn marked(mark: Mark, accent: u32, tone: u32) -> *mut Object {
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
            Some(look) => {
                disc(400., 16., white);
                let r = disc(352., 40., color(tone));
                let name = std::ffi::CString::new(symbol(look)).unwrap();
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
        use apex_core::status::Kind;
        let Ok(out) = std::env::var("APEX_DOCK_OUT") else { return };
        let marks: [(&str, Mark); 6] = [("dot", None), ("done", Some(Look::Done { read: false })), ("hand", Some(Look::NeedsYou(Some(Kind::Permission)))), ("question", Some(Look::NeedsYou(Some(Kind::Question)))), ("lock", Some(Look::NeedsYou(Some(Kind::Auth)))), ("error", Some(Look::Failed { read: false }))];
        for (name, m) in marks {
            let t = crate::theme::theme();
            let img = marked(m, t.accent, m.and_then(Look::tone).map_or(t.stale, |tone| t.tone(tone)));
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

    use apex_core::state::WindowStatus;
    use apex_core::status::{Kind, State};
    use apex_core::{AttachmentKind, Log, Rect, WinKind, SERVER};

    /// A session of `n` windows in one column.
    fn session(n: usize) -> (Log, Node, Vec<WindowId>) {
        let mut log = Log::new();
        let (a, _) = log.attach(AttachmentKind::Ui, "ui");
        let mut node = Node::new(a);
        node.catch_up(&log).unwrap();
        let col = node.init_session(&mut log).unwrap();
        node.resize_layout(&mut log, Rect::new(0, 0, 1000, 600)).unwrap();
        let ws = (0..n).map(|i| node.new_window(&mut log, col, &format!("/tmp/proj/{i}"), "").unwrap()).collect();
        (log, node, ws)
    }

    /// A status said of `w` at `since`, its notification raised as the
    /// daemon raises one for a status that asks.
    fn say(log: &mut Log, node: &mut Node, w: WindowId, state: State, since: u64) {
        node.set_window_status(log, w, Some(WindowStatus { state, kind: None, progress: None, msg: None, by: SERVER, since })).unwrap();
        if crate::activity::asks(state) {
            log.notify(SERVER, w);
        }
        node.catch_up(log).unwrap();
    }

    fn take(log: &mut Log, node: &mut Node, w: WindowId) {
        log.unnotify(w);
        node.catch_up(log).unwrap();
    }

    #[test]
    fn what_wants_the_user_is_one_set_the_most_pressing_first_and_the_oldest_of_those() {
        let (a, b) = (tab(1), tab(2));
        let (mut la, mut na, wa) = session(4);
        let (mut lb, mut nb, wb) = session(3);
        // here: one done, one at work, one failed; there: one blocked,
        // and one done before this session's was
        say(&mut la, &mut na, wa[0], State::Done, 50);
        say(&mut la, &mut na, wa[1], State::Working, 10);
        say(&mut la, &mut na, wa[2], State::Error, 60);
        say(&mut lb, &mut nb, wb[0], State::Blocked, 70);
        say(&mut lb, &mut nb, wb[1], State::Done, 40);
        let places = |na: &Node, nb: &Node, queue: &[Note]| wanting(&[(a, na), (b, nb)], queue).iter().map(|w| (w.tab, w.window)).collect::<Vec<_>>();
        // what needs the user, then what failed, then what is done, the
        // oldest first -- whichever session each is in; work going on
        // wants nobody
        assert_eq!(places(&na, &nb, &[]), [(b, wb[0]), (a, wa[2]), (b, wb[1]), (a, wa[0])]);
        assert_eq!(wanting(&[(a, &na), (b, &nb)], &[]).iter().map(|w| w.look).collect::<Vec<_>>(), [Some(Look::NeedsYou(None)), Some(Look::Failed { read: false }), Some(Look::Done { read: false }), Some(Look::Done { read: false })]);
        // a tool's bare notification, on a window that says nothing and
        // on the one at work: after them all, in the order the app saw
        // them
        la.notify(SERVER, wa[3]);
        la.notify(SERVER, wa[1]);
        na.catch_up(&la).unwrap();
        let queue: Vec<Note> = vec![(a, wa[1], 2), (a, wa[0], 1), (a, wa[3], 3)];
        assert_eq!(places(&na, &nb, &queue), [(b, wb[0]), (a, wa[2]), (b, wb[1]), (a, wa[0]), (a, wa[1]), (a, wa[3])]);
        assert_eq!(wanting(&[(a, &na), (b, &nb)], &queue)[4].look, None);
        // seen, the failure and what is done are gone from it; what is
        // blocked stays, looked at or not, until its program goes on
        take(&mut la, &mut na, wa[2]);
        take(&mut la, &mut na, wa[0]);
        take(&mut lb, &mut nb, wb[0]);
        assert_eq!(places(&na, &nb, &[]), [(b, wb[0]), (b, wb[1])]);
        say(&mut lb, &mut nb, wb[0], State::Working, 80);
        assert_eq!(places(&na, &nb, &[]), [(b, wb[1])]);
        // a session the app holds no replica of has no place in it
        assert_eq!(wanting(&[(a, &na)], &[(b, wb[1], 9)]), []);
    }

    #[test]
    fn mark_all_seen_is_of_what_is_done_or_failed_and_leaves_what_is_blocked() {
        let (mut log, mut node, ws) = session(5);
        say(&mut log, &mut node, ws[0], State::Done, 1);
        say(&mut log, &mut node, ws[1], State::Blocked, 2);
        say(&mut log, &mut node, ws[2], State::Error, 3);
        say(&mut log, &mut node, ws[3], State::Working, 4);
        // (a tool's bare notification)
        log.notify(SERVER, ws[4]);
        node.catch_up(&log).unwrap();
        assert_eq!(unseen(&node), [ws[0], ws[2]]);
        // marked -- their notifications taken -- they are seen, and what
        // is blocked wants the user still
        for w in unseen(&node) {
            take(&mut log, &mut node, w);
        }
        assert_eq!(unseen(&node), []);
        assert_eq!(wanting(&[(tab(1), &node)], &[]).iter().map(|w| (w.window, w.look)).collect::<Vec<_>>(), [(ws[1], Some(Look::NeedsYou(None)))]);
    }

    #[test]
    fn a_notification_of_a_window_showing_a_face_is_the_windows_and_is_there_once() {
        let a = tab(1);
        let (mut log, mut node, ws) = session(1);
        let by = node.attachment;
        let buf = node.create_buffer_as(&mut log, "/tmp/proj/+claude", "", None, WinKind::File, true).unwrap();
        let face = node.face_text(&mut log, ws[0], "conversation", buf, by).unwrap();
        // done under the face: the window wants the user, and its
        // notification is that one want, not a second
        say(&mut log, &mut node, ws[0], State::Done, 5);
        assert_eq!(wanting(&[(a, &node)], &[(a, ws[0], 1)]), [Want { tab: a, window: ws[0], look: Some(Look::Done { read: false }), since: 5 }]);
        assert_eq!(unseen(&node), [ws[0]]);
        // said by the face instead: the same window, the same want
        node.set_window_status(&mut log, ws[0], None).unwrap();
        node.set_window_status(&mut log, face, Some(WindowStatus { state: State::Done, kind: None, progress: None, msg: None, by: SERVER, since: 7 })).unwrap();
        assert_eq!(wanting(&[(a, &node)], &[(a, ws[0], 1)]), [Want { tab: a, window: ws[0], look: Some(Look::Done { read: false }), since: 7 }]);
        // a bare one, no body saying anything, is the window's too
        node.set_window_status(&mut log, face, None).unwrap();
        assert_eq!(wanting(&[(a, &node)], &[(a, ws[0], 1)]), [Want { tab: a, window: ws[0], look: None, since: 0 }]);
    }

    #[test]
    fn the_key_goes_round_what_wants_the_user_from_where_the_keys_are() {
        let (a, b) = (tab(1), tab(2));
        let want = |tab, w, look| Want { tab, window: WindowId(w), look: Some(look), since: 0 };
        let set = [want(b, 5, Look::NeedsYou(Some(Kind::Permission))), want(a, 1, Look::NeedsYou(None)), want(a, 2, Look::Done { read: false })];
        // the keys in none of them: the most pressing
        assert_eq!(next_after(&set, None), Some(set[0]));
        assert_eq!(next_after(&set, Some((a, WindowId(9)))), Some(set[0]));
        // a window of the same number in another session is another place
        assert_eq!(next_after(&set, Some((a, WindowId(5)))), Some(set[0]));
        // in one of them: the one after it, and round from the last
        assert_eq!(next_after(&set, Some((b, WindowId(5)))), Some(set[1]));
        assert_eq!(next_after(&set, Some((a, WindowId(1)))), Some(set[2]));
        assert_eq!(next_after(&set, Some((a, WindowId(2)))), Some(set[0]));
        // the only one, and the keys in it: it, again
        assert_eq!(next_after(&set[..1], Some((b, WindowId(5)))), Some(set[0]));
        // nothing wants the user: nowhere to go
        assert_eq!(next_after(&[], Some((a, WindowId(1)))), None);
        assert_eq!(next_after(&[], None), None);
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
