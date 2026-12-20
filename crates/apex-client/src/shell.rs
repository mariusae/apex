//! The application shell around the acme window: what the app does on
//! launch (which sessions to open, starting the daemon), the menu bar and
//! its actions, the title bar with the session button, and the session
//! selector that drops down from it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};


use gpui::{
    actions, deferred, div, point, prelude::*, px, rgb, size, App, Bounds, Context, KeyBinding, Menu, MenuItem, MouseButton, Pixels, WindowBounds,
    Window,
};

use apex_server::providers::SessionUrl;
use apex_server::proto::SessionInfo;
use apex_server::remote::{list_sessions, new_session};

use crate::app::Acme;
use crate::list::{List, Move, Which, ROWS};

// What a menu's item or a key does that is no word of apex's. (One
// that runs a word is `keys::Run`, of that word.)
actions!(
    apex,
    [
        Quit, HideApp, About, InstallCli, Settings, Profile, OpenPath, NewSession, RenameSession, CloseSession, EndSession, Reconnect, GotoAll, Windows, WholeOutline, FocusTag, Commands, NextNotification, FindNext, FindPrevious,
        SelectAll, ToggleSidebar, ShowOverview, FontBigger, FontSmaller, FontActual, ToggleFullScreen, ToggleMacFullScreen, Minimize, Zoom, Guide, Keys, Logs, Note
    ]
);

/// View ▸ Theme ▸ a palette chosen: kept, and everything in its colours
/// again, as a change of appearance does.
pub fn set_palette(p: crate::theme::Palette, cx: &mut App) {
    crate::theme::set_palette(p);
    apply_theme(cx);
}

/// View ▸ Font ▸ a set chosen: kept, and everything set in it again --
/// the menus remade with the mark, pages restyled, windows redrawn (and
/// laid out again, their lines being another height), as a change of
/// theme does.
pub fn set_fonts(s: crate::fonts::Set, cx: &mut App) {
    crate::fonts::set(s);
    apply_theme(cx);
}

/// Settings ▸ Fonts ▸ the mono's and the serif's cursive italics, toggled: kept, and
/// everything set again, as a change of fonts is.
pub fn toggle_cursive(cx: &mut App) {
    crate::fonts::set_cursive(!crate::fonts::cursive());
    apply_theme(cx);
}

/// Settings ▸ Fonts ▸ `'` as a curved apostrophe, toggled: kept, every
/// window drawn again (nothing is laid out anew: the glyphs are
/// swapped as they are painted).
pub fn toggle_curly_apostrophe(cx: &mut App) {
    crate::fonts::set_curly_apostrophe(!crate::fonts::curly_quotes().0);
    cx.refresh_windows();
}

/// And `` ` `` as a curved opening quote.
pub fn toggle_curly_grave(cx: &mut App) {
    crate::fonts::set_curly_grave(!crate::fonts::curly_quotes().1);
    cx.refresh_windows();
}

/// ⌘+, ⌘− and ⌘0: the text a step bigger or smaller, or its own size
/// again; every window laid out anew.
pub fn resize_fonts(by: i8, cx: &mut App) {
    if crate::fonts::resize(by) {
        apply_theme(cx);
    }
}

/// ⌘+ ⌘− ⌘0 as they are pressed: over a page at an address they are
/// that page's (`Acme::zoom_page`), anywhere else the text's. (Deferred:
/// the action comes while the window is mid-update, where it cannot be
/// asked where the pointer is.)
pub fn zoom_or_resize(by: i8, cx: &mut App) {
    cx.defer(move |cx| {
        let page = cx.active_window().and_then(|w| w.downcast::<crate::app::Acme>()).and_then(|h| h.update(cx, |acme, window, cx| acme.zoom_page(by, window, cx)).ok());
        if page != Some(true) {
            resize_fonts(by, cx);
        }
    });
}

/// View ▸ Show Sidebar toggled: kept, the menus remade with the mark,
/// every window laid out again.
pub fn toggle_sidebar(cx: &mut App) {
    crate::theme::set_sidebar(!crate::theme::sidebar());
    cx.set_menus(menus());
    cx.refresh_windows();
}

/// View ▸ Correct Terminal Contrast toggled: kept, the menus remade
/// with the mark, every terminal painted again.
pub fn toggle_contrast(cx: &mut App) {
    crate::theme::set_contrast(!crate::theme::contrast());
    cx.set_menus(menus());
    cx.refresh_windows();
}

/// Settings ▸ Blink the cursor toggled: kept, the menus remade with the mark,
/// every window drawn again.
pub fn toggle_blink(cx: &mut App) {
    crate::theme::set_blink(!crate::theme::blink());
    cx.set_menus(menus());
    cx.refresh_windows();
}

/// Settings ▸ Notifications toggled: kept, and the Settings window drawn
/// again. Off, what was said to the Mac is taken back at the next tick
/// (`notify::step`).
pub fn toggle_notifications(cx: &mut App) {
    crate::theme::set_notifications(!crate::theme::notifications());
    cx.refresh_windows();
}

/// Settings ▸ Behaviour ▸ full screen while in front, toggled: kept.
/// (It takes hold when apex next comes to the front, or leaves it.)
pub fn toggle_full_in_front(cx: &mut App) {
    crate::theme::set_full_in_front(!crate::theme::full_in_front());
    cx.refresh_windows();
}

/// Settings ▸ a window's icon in place of its handle, toggled: kept,
/// every window drawn again.
pub fn toggle_tag_icons(cx: &mut App) {
    crate::theme::set_tag_icons(!crate::theme::tag_icons());
    cx.refresh_windows();
}

/// Settings ▸ quiet inactive windows, toggled: kept, every window
/// drawn again.
pub fn toggle_quiet_windows(cx: &mut App) {
    crate::theme::set_quiet_windows(!crate::theme::quiet_windows());
    cx.refresh_windows();
}

/// Settings ▸ a window's name glowing, toggled: kept, every window
/// drawn again.
pub fn toggle_name_glow(cx: &mut App) {
    crate::theme::set_name_glow(!crate::theme::name_glow());
    cx.refresh_windows();
}

/// Settings ▸ the stash as one pill, toggled: kept, every window drawn
/// again.
pub fn toggle_flat_stash(cx: &mut App) {
    crate::theme::set_flat_stash(!crate::theme::flat_stash());
    cx.refresh_windows();
}

/// View ▸ Layout Animations toggled: kept, the menus remade with the mark.
pub fn toggle_layout_animations(cx: &mut App) {
    crate::theme::set_animate_layout(!crate::theme::animate_layout());
    cx.set_menus(menus());
    cx.refresh_windows();
}

/// View ▸ Smooth Cursor toggled: kept, the menus remade with the mark.
pub fn toggle_smooth_caret(cx: &mut App) {
    crate::theme::set_smooth_caret(!crate::theme::smooth_caret());
    cx.set_menus(menus());
    cx.refresh_windows();
}

/// The theme chosen in the View menu: kept, the menus remade with the
/// choice marked, every window redrawn.
pub fn set_theme(m: crate::theme::Mode, cx: &mut App) {
    crate::theme::set_mode(m);
    apply_theme(cx);
}

/// The theme in effect changed (chosen, or the system's appearance
/// under System): the menus remade with the mark, every link told the
/// colours (a link made before the system's appearance was known was
/// told light's), pages restyled, every window redrawn.
pub fn apply_theme(cx: &mut App) {
    cx.set_menus(menus());
    // the daemons hear the new colours, for the programs that ask: after
    // this update, since a menu's action arrives while the focused window
    // is mid-update and cannot be reached (its link, the one the shown
    // session's terminals answer from, was left on the old colours)
    cx.defer(|cx| {
        for w in cx.windows() {
            if let Some(h) = w.downcast::<crate::app::Acme>() {
                let _ = h.update(cx, |acme, _, _| {
                    acme.send_config();
                    acme.webs.restyle(); // pages from buffers take the colours
                });
            }
        }
        crate::pool::Pool::send_config(cx);
        cx.refresh_windows();
    });
}

/// Set by the Quit action so closing windows on the way out does not
/// forget which sessions were open.
pub static QUITTING: AtomicBool = AtomicBool::new(false);


/// The sidebar's width, its card and the margin round it together.
pub const SIDEBAR_W: f32 = 236.;
/// The top row's background (acme's tag colour): what the selected tab is.
pub const BLINK: std::time::Duration = std::time::Duration::from_millis(500);

/// The menu bar, in the Mac's order. An item is a word of apex's with
/// the key bound to it beside (`keys::word_item`: the word, and the key
/// `keys::KEYS` gives it), or one of the app's own doings that is no
/// word (`keys::act_item`). What an item is called is the Mac's name
/// for it where the Mac has one (Copy, Close Window, Find); what it runs
/// is the word (`Snarf`, `Del`, `Look`), which the palette finds by
/// either.
///
/// "Close Window" is apex's window, the one ringed (`Del`, ⌘W); the
/// Mac's window is closed by Window ▸ Exit, the word, which has no key.
/// A session is a session here as everywhere, never a tab.
pub fn menus() -> Vec<Menu> {
    use crate::keys::{act_item as act, word_item as word, Act};
    let sep = MenuItem::separator;
    // an item that only says something: it does nothing, and is grey
    let note = |says: &str| MenuItem::Action { name: says.to_string().into(), action: Box::new(Note), os_action: None, checked: false, disabled: true };
    let side = if crate::theme::sidebar() { "Hide Sidebar" } else { "Show Sidebar" };
    vec![
        Menu {
            name: "Apex".into(),
            disabled: false,
            items: vec![
                MenuItem::action("About Apex", About),
                sep(),
                act("Settings…", Act::Settings),
                act("Profile…", Act::Profile),
                sep(),
                MenuItem::action("Install Command Line Tool…", InstallCli),
                MenuItem::submenu(Menu { name: crate::restart::RESTART.into(), disabled: false, items: crate::restart::menu_items() }),
                sep(),
                act("Hide Apex", Act::Hide),
                sep(),
                act("Quit Apex", Act::Quit),
            ],
        },
        Menu {
            name: "File".into(),
            disabled: false,
            items: vec![
                word("New", "New"),
                word("New Terminal", "Newterm"),
                word("New Win", "Win"),
                word("New Web Page", "Web"),
                act("Open…", Act::OpenPath),
                sep(),
                word("Put", "Put"),
                word("Putall", "Putall"),
                word("Get", "Get"),
                sep(),
                word("Reopen Closed Window", "Reopen"),
                word("Close Window", "Del"),
            ],
        },
        Menu {
            name: "Edit".into(),
            disabled: false,
            items: vec![
                word("Undo", "Undo"),
                word("Redo", "Redo"),
                sep(),
                word("Cut", "Cut"),
                word("Copy", "Snarf"),
                word("Paste", "Paste"),
                act("Select All", Act::SelectAll),
                word("Copy Reference", "Addr"),
                sep(),
                word("Find…", "Look"),
                act("Find Next", Act::FindNext),
                act("Find Previous", Act::FindPrevious),
                sep(),
                act("Run a Command…", Act::Commands),
            ],
        },
        Menu {
            name: "View".into(),
            disabled: false,
            // the appearance, the theme, the fonts and the switches are
            // Settings' (⌘,); the text's size stays at hand here
            items: vec![
                word("View Another Way", "View"),
                MenuItem::action("Send What Is Typed, or View", crate::keys::Run { word: "View", strip: Some("Send") }),
                word("Outline", "Outline"),
                sep(),
                act(side, Act::Sidebar),
                act("Show All Sessions", Act::Overview),
                sep(),
                act("Bigger Text", Act::Bigger),
                act("Smaller Text", Act::Smaller),
                act("Actual Size", Act::ActualSize),
                note("Over a web page, these zoom the page"),
                sep(),
                act("Enter Full Screen", Act::FullScreen),
                act("Enter Mac Full Screen", Act::MacFullScreen),
            ],
        },
        Menu {
            name: "Go".into(),
            disabled: false,
            items: vec![
                act("Windows…", Act::Windows),
                act("All Sessions' Windows…", Act::GotoAll),
                act("Outline…", Act::Outline),
                act("The Window's Tag", Act::Tag),
                sep(),
                word("Back", "Back"),
                word("Forward", "Fwd"),
                sep(),
                word("Next Hit", "Next"),
                word("Previous Hit", "Prev"),
                word("Hits", "Hits"),
                sep(),
                act("Next Notification", Act::NextNotification),
                word("Mark All Seen", "Seen"),
            ],
        },
        Menu {
            name: "Session".into(),
            disabled: false,
            items: vec![
                act("New Session…", Act::NewSession),
                MenuItem::action("Rename Session…", RenameSession),
                act("Reconnect", Act::Reconnect),
                sep(),
                // let go: the session's place in the sidebar goes, and the
                // session stays on its host, as the sidebar's × has it
                act("Close Session (It Stays on Its Host)", Act::CloseSession),
                // the word End, asked first here: it ends the session
                MenuItem::action("End Session…", EndSession),
            ],
        },
        Menu {
            // (the name is the Mac's: it lists the app's windows under
            // these, and its own items for arranging them)
            name: "Window".into(),
            disabled: false,
            items: vec![
                word("Stash Window", "Stash"),
                sep(),
                MenuItem::action("Minimize to Dock", Minimize),
                MenuItem::action("Zoom", Zoom),
                sep(),
                word("Exit", "Exit"),
            ],
        },
        Menu {
            name: "Help".into(),
            disabled: false,
            items: vec![MenuItem::action("Apex User's Guide", Guide), MenuItem::action("Keys", Keys), MenuItem::action("Show Logs", Logs)],
        },
    ]
}

/// The keys, as gpui binds them: `keys::KEYS`'s.
pub fn bindings(cx: &App) -> Vec<KeyBinding> {
    crate::keys::bindings(cx)
}

/// The menu bar's items, flat: each menu's name, each item's name and
/// its action (a separator and a submenu aside).
#[cfg(test)]
fn menu_items() -> Vec<(String, String, Box<dyn gpui::Action>)> {
    let mut out = Vec::new();
    for menu in menus() {
        for item in menu.items {
            if let MenuItem::Action { name, action, .. } = item {
                out.push((menu.name.to_string(), name.to_string(), action));
            }
        }
    }
    out
}

#[cfg(test)]
mod menu_tests {
    use super::*;
    use crate::keys::{Does, Run, KEYS};

    #[test]
    fn the_menus_are_in_the_macs_order_and_none_says_tab() {
        let names: Vec<String> = menus().iter().map(|m| m.name.to_string()).collect();
        assert_eq!(names, ["Apex", "File", "Edit", "View", "Go", "Session", "Window", "Help"]);
        for (menu, item, _) in menu_items() {
            assert!(!item.contains("Tab") && !item.contains("tab"), "{menu} ▸ {item}");
        }
        // an item is in one menu, under one name
        let mut seen = std::collections::HashSet::new();
        for (menu, item, _) in menu_items() {
            assert!(seen.insert(item.clone()), "{menu} ▸ {item}: twice");
        }
    }

    #[test]
    fn an_item_that_runs_a_word_runs_a_row_of_the_table() {
        let mut words = Vec::new();
        for (menu, item, action) in menu_items() {
            if let Some(run) = action.as_any().downcast_ref::<Run>() {
                for w in std::iter::once(run.word).chain(run.strip) {
                    assert!(apex_core::words::word_of(w).is_some_and(|row| row.name == w), "{menu} ▸ {item}: {w}");
                }
                words.push((item, run.word));
            }
        }
        // the Mac's names for apex's words, and apex's own
        for want in [("Close Window", "Del"), ("Copy", "Snarf"), ("Find…", "Look"), ("Put", "Put"), ("Forward", "Fwd"), ("Stash Window", "Stash"), ("Exit", "Exit"), ("Mark All Seen", "Seen"), ("Copy Reference", "Addr")] {
            assert!(words.iter().any(|(item, word)| (item.as_str(), *word) == want), "{want:?}");
        }
        // End is asked first, from the menu: its item is no bare word
        assert!(!words.iter().any(|(_, word)| *word == "End"));
    }

    #[test]
    fn every_key_that_is_bound_is_beside_an_item_of_a_menu() {
        // gpui shows a key beside the item whose action is the key's
        let items = menu_items();
        for k in KEYS {
            let Some(action) = k.action() else { continue };
            assert!(items.iter().any(|(_, _, a)| a.partial_eq(action.as_ref())), "{:?} is in no menu", k.keys);
        }
        // those that are no bindings (a Look's escape; ⌃- and ⌃⇧-, which
        // a terminal keeps; ctrl-tab, ⌃⌥, ^F, a terminal's) have
        // no item to stand beside: Help ▸ Keys lists them
        let heard: Vec<&str> = KEYS.iter().filter(|k| matches!(k.does, Does::Heard(_))).map(|k| k.keys[0]).collect();
        assert_eq!(heard, ["escape", "ctrl--", "ctrl-shift--", "ctrl-tab", "ctrl-shift-tab", "ctrl-alt", "ctrl-f", "cmd-up", "cmd-down", "cmd-alt-c"]);
        let keys = crate::keys::text();
        for h in heard {
            assert!(keys.contains(&crate::keys::keycap(h)), "{h}");
        }
    }
}

// ---- the login shell's environment ------------------------------------------------------

/// An app launched from the Finder gets LaunchServices' environment, whose
/// PATH is `/usr/bin:/bin:/usr/sbin:/sbin`: no `~/.local/bin`, no
/// providers, and commands run by the daemon we start would miss them
/// too. Ask the user's login shell for its environment and adopt it, as
/// Zed does. Returns what changed.
pub fn adopt_login_shell_environment() -> Vec<String> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    let out = Command::new(&shell)
        .args(["-l", "-i", "-c", "env -0 2>/dev/null || env"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let Ok(out) = out else { return Vec::new() };
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let entries: Vec<&str> = if text.contains('\0') { text.split('\0').collect() } else { text.lines().collect() };
    let mut changed = Vec::new();
    for e in entries {
        let Some((k, v)) = e.split_once('=') else { continue };
        if k.is_empty() || matches!(k, "_" | "SHLVL" | "PWD" | "OLDPWD" | "TERM" | "TERM_PROGRAM" | "TERM_SESSION_ID") {
            continue;
        }
        if std::env::var(k).ok().as_deref() != Some(v) {
            std::env::set_var(k, v);
            changed.push(k.to_string());
        }
    }
    changed
}

// ---- which sessions to open ----------------------------------------------------------

pub(crate) fn state_file() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
    PathBuf::from(home).join("Library/Application Support/apex/last-sessions")
}

/// A window as remembered: its session, and where it was on screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Remembered {
    pub url: String,
    pub frame: Option<Bounds<Pixels>>,
    pub fullscreen: bool,
    /// In apex's own full screen (`fullscreen.rs`), `frame` the one it had
    /// before: opened there, and into it again.
    pub own_full: bool,
}

/// The windows open when the app last ran: one line each, the session's
/// URL and (tab-separated) the frame's x, y, width, height.
pub fn remembered() -> Vec<Remembered> {
    std::fs::read_to_string(state_file())
        .map(|s| {
            s.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(|l| {
                    let mut f = l.split('\t');
                    let url = f.next().unwrap_or("").to_string();
                    let rest: Vec<&str> = f.collect();
                    let nums: Vec<f32> = rest.iter().take(4).filter_map(|x| x.parse().ok()).collect();
                    let frame = match nums.as_slice() {
                        [x, y, w, h] if *w > 0. && *h > 0. => Some(Bounds { origin: point(px(*x), px(*y)), size: size(px(*w), px(*h)) }),
                        _ => None,
                    };
                    let fullscreen = rest.get(4).is_some_and(|f| *f == "full");
                    let own_full = rest.get(4).is_some_and(|f| *f == "own");
                    Remembered { url, frame, fullscreen, own_full }
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn remember(windows: &[Remembered]) {
    let p = state_file();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let text: String = windows
        .iter()
        .map(|r| match r.frame {
            Some(b) => format!("{}\t{}\t{}\t{}\t{}{}\n", r.url, f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height), if r.fullscreen { "\tfull" } else if r.own_full { "\town" } else { "" }),
            None => format!("{}\n", r.url),
        })
        .collect();
    let _ = std::fs::write(p, text);
}

/// Record the window, its session and its frame, unless the app is
/// quitting (then what was recorded is what we want back next time).
/// apex has one window; the loop is over the one there is.
pub fn save_open(cx: &mut App) {
    if QUITTING.load(Ordering::Relaxed) {
        return;
    }
    let mut open = Vec::new();
    let debug = std::env::var_os("APEX_DEBUG").is_some();
    for w in cx.windows() {
        let Some(h) = w.downcast::<Acme>() else {
            if debug {
                eprintln!("apex-ui: save_open: a window that is not ours");
            }
            continue;
        };
        let Ok(a) = h.read(cx) else {
            if debug {
                eprintln!("apex-ui: save_open: cannot read a window");
            }
            continue;
        };
        if a.socket.is_none() || a.url.provider == "via" {
            if debug {
                eprintln!("apex-ui: save_open: skipping {} (socket {:?})", a.url, a.socket);
            }
            continue;
        }
        let url = a.url.to_string();
        // in apex's full screen, the frame it had before (the screen's is
        // no place to come back to), and that it was in it
        let (frame, fullscreen, own_full) = h
            .update(cx, |acme, window, _| match crate::fullscreen::restore(acme, window) {
                Some(b) => (b, false, true),
                None => (window.bounds(), window.is_fullscreen(), false),
            })
            .map(|(b, f, o)| (Some(b), f, o))
            .unwrap_or((None, false, false));
        open.push(Remembered { url, frame, fullscreen, own_full });
    }
    if debug {
        eprintln!("apex-ui: save_open: {} window(s): {:?}", open.len(), open.iter().map(|r| r.url.clone()).collect::<Vec<_>>());
    }
    log_line(&format!("saved {} of {} window(s): {:?}", open.len(), cx.windows().len(), open.iter().map(|r| r.url.clone()).collect::<Vec<_>>()));
    remember(&open);
}

/// A line in the log beside the state file, for when the app ran from
/// the Finder and stderr goes nowhere.
pub fn log_line(what: &str) {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let line = format!("{stamp} pid {} {what}\n", std::process::id());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(state_file().with_file_name("log")) {
        use std::io::Write;
        let _ = f.write_all(line.as_bytes());
    }
}

/// Whether this launch reopens nothing it had open, and why: macOS
/// said not to (the user chose not to reopen windows after a crash, which
/// AppKit says as `ApplePersistenceIgnoreState`, from the arguments or the
/// defaults), or the launch before this one ended before it settled
/// (`launching` was left behind: a window being reopened crashed it).
/// Then the window opens on nothing, with the picker up, and the tabs of
/// last time wait in the bar to be chosen.
pub fn reopen_refused() -> Option<String> {
    if persistence_ignored() {
        return Some("Not reopening what was open, as macOS asked. Choose a session to open.".into());
    }
    let marker = state_file().with_file_name("launching");
    let left = std::fs::metadata(&marker).is_ok();
    left.then(|| "Apex quit while reopening what was open last time, so nothing was reopened. Choose a session to open.".into())
}

/// `ApplePersistenceIgnoreState`, as AppKit reads it.
fn persistence_ignored() -> bool {
    use objc::runtime::{Object, BOOL, YES};
    use objc::{class, msg_send, sel, sel_impl};
    // SAFETY: plain Foundation calls on the main thread at launch.
    unsafe {
        let defaults: *mut Object = msg_send![class!(NSUserDefaults), standardUserDefaults];
        if defaults.is_null() {
            return false;
        }
        let key = std::ffi::CString::new("ApplePersistenceIgnoreState").unwrap();
        let key: *mut Object = msg_send![class!(NSString), stringWithUTF8String: key.as_ptr()];
        let on: BOOL = msg_send![defaults, boolForKey: key];
        on == YES
    }
}

/// A launch begun: the marker says so until it has settled.
pub fn launching() {
    let _ = std::fs::write(state_file().with_file_name("launching"), std::process::id().to_string());
}

/// The launch settled (up a while, or quitting): the marker goes.
pub fn settled() {
    let _ = std::fs::remove_file(state_file().with_file_name("launching"));
}

/// The window to open at launch: the one remembered, on the session it
/// showed and at the frame it had (a session that is gone, after `apex
/// stop` say, is made again, empty: attaching creates it); else the
/// first existing local session; else a new `default`. The sessions
/// beside it come back as its tabs, from what the pool remembers.
pub fn plan(socket: &Path) -> std::io::Result<(SessionUrl, Option<WindowBounds>)> {
    let again = remembered()
        .iter()
        .find_map(|r| SessionUrl::parse(&r.url).map(|u| (u, r.frame.map(|b| if r.fullscreen { WindowBounds::Fullscreen(b) } else { WindowBounds::Windowed(b) }))));
    let existing = match list_sessions(socket) {
        Ok(existing) => existing,
        // a daemon of another version: the window opens on what it would
        // have, says why it cannot attach, and offers to restart it
        Err(e) if e.kind() == std::io::ErrorKind::Unsupported => {
            return Ok(again.unwrap_or_else(|| (SessionUrl::local(apex_server::providers::DEFAULT_SESSION), None)));
        }
        Err(e) => return Err(e),
    };
    if let Some(one) = again {
        return Ok(one);
    }
    if let Some(first) = existing.first() {
        return Ok((SessionUrl::local(&first.label).with_id(&first.id), None));
    }
    new_session(socket, apex_server::providers::DEFAULT_SESSION, None)?;
    Ok((SessionUrl::local(apex_server::providers::DEFAULT_SESSION), None))
}

/// Make sure a daemon answers on `socket`: one that does is left as it
/// is; else one is started with the `apex` command next to this
/// executable (the app bundle), or failing that the one on the PATH.
/// There is no other resort: with neither, or with a daemon that does
/// not come up, the attach fails and the tab's page says why. (The
/// session a window runs in its own process is `--local`'s, asked for,
/// never fallen back to.)
pub fn ensure_daemon(socket: &Path) -> std::io::Result<()> {
    match list_sessions(socket) {
        Ok(_) => return Ok(()),
        // a daemon of another version is there, with its sessions: not
        // one to start another over (which would take its socket and
        // leave it running, unreachable), but one to restart when the
        // user says so
        Err(e) if e.kind() == std::io::ErrorKind::Unsupported => return Err(e),
        Err(_) => {}
    }
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        candidates.push(exe.with_file_name("apex"));
    }
    candidates.push(PathBuf::from("apex"));
    // of the tries that failed, the one to report is a daemon that was
    // started and did not come up (it names its log), not the command
    // that was not there to start
    let mut why: Option<std::io::Error> = None;
    for apex in candidates {
        match apex_server::daemon::spawn_server(&apex, socket, apex_server::providers::DEFAULT_SESSION) {
            Ok(()) => return Ok(()),
            Err(e) if why.as_ref().is_none_or(|w| w.kind() == std::io::ErrorKind::NotFound) => why = Some(e),
            Err(_) => {}
        }
    }
    Err(why.unwrap_or_else(|| std::io::Error::other("no apex command")))
}

// ---- the apex command ---------------------------------------------------------------

/// Where the `apex` command gets linked.
pub const CLI_LINK: &str = "/usr/local/bin/apex";

/// The `apex` command this app carries: the one beside the executable
/// (in the bundle, `Contents/MacOS/apex`; in a dev tree, `target/release/apex`).
pub fn bundled_cli() -> std::io::Result<PathBuf> {
    let p = std::env::current_exe()?.with_file_name("apex");
    if p.is_file() {
        Ok(p)
    } else {
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, format!("no apex command at {}", p.display())))
    }
}

/// Put a symlink at `link` pointing at `target`. A symlink, not a copy,
/// so rebuilding the app updates the command. Refuses to replace a real
/// file; replaces a symlink.
pub fn link_cli(target: &Path, link: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(link) {
        Ok(m) if m.file_type().is_symlink() => std::fs::remove_file(link)?,
        Ok(_) => {
            return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, format!("{} exists and is not a symlink", link.display())));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    if let Some(d) = link.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::os::unix::fs::symlink(target, link)
}

/// Install the command, asking for administrator rights through the
/// system dialog when `/usr/local/bin` is not ours to write.
pub fn install_cli() -> Result<String, String> {
    let target = bundled_cli().map_err(|e| e.to_string())?;
    let link = Path::new(CLI_LINK);
    match link_cli(&target, link) {
        Ok(()) => return Ok(format!("{} → {}", link.display(), target.display())),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {}
        Err(e) => return Err(format!("{}: {e}", link.display())),
    }
    let dir = link.parent().unwrap();
    let script = format!(
        "do shell script \"mkdir -p '{}' && ln -sfn '{}' '{}'\" with administrator privileges",
        dir.display(),
        target.display(),
        link.display()
    );
    let out = Command::new("osascript").arg("-e").arg(script).output().map_err(|e| format!("osascript: {e}"))?;
    if out.status.success() {
        Ok(format!("{} → {}", link.display(), target.display()))
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        if err.contains("-128") {
            Err("cancelled".into())
        } else {
            Err(format!("could not link {}: {}", link.display(), err.trim()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn a_page_passes_on_the_apps_shortcuts_only() {
        let k = |s: &str| gpui::Keystroke::parse(s).unwrap();
        for s in ["ctrl-w", "ctrl-shift-w", "ctrl-n", "ctrl-[", "ctrl-{", "ctrl-=", "ctrl-alt-s", "ctrl-1"] {
            assert!(app_shortcut(&k(s)), "{s}");
        }
        for s in ["ctrl-c", "ctrl-v", "ctrl-x", "ctrl-a", "ctrl-z", "ctrl-shift-z", "ctrl-left", "ctrl-backspace", "w", "ctrl-e"] {
            assert!(!app_shortcut(&k(s)), "{s}");
        }
    }

    #[test]
    fn a_daemon_of_another_version_is_not_started_over() {
        use apex_server::proto::{write_frame, ServerMsg, PROTOCOL};
        let dir = std::env::temp_dir().join(format!("apex-ensure-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("stale.sock");
        let _ = std::fs::remove_file(&path);
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        std::thread::spawn(move || {
            let mut held = Vec::new();
            for mut s in listener.incoming().flatten() {
                let _ = write_frame(&mut s, &ServerMsg::Build { protocol: PROTOCOL - 1, id: "old".into() });
                held.push(s);
            }
        });
        // it answers, of another version: said so, and no daemon started
        // over it (which would take its socket)
        let e = ensure_daemon(&path).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::Unsupported);
        assert_eq!(list_sessions(&path).unwrap_err().kind(), std::io::ErrorKind::Unsupported);
        // and the window opens on the session it would have had
        let (url, _) = plan(&path).unwrap();
        assert!(url.is_local());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_login_shells_path_is_adopted() {
        std::env::set_var("PATH", "/usr/bin:/bin");
        let changed = adopt_login_shell_environment();
        let path = std::env::var("PATH").unwrap();
        assert!(changed.iter().any(|k| k == "PATH"), "changed: {changed:?}");
        assert!(path.split(':').count() > 2, "{path}");
    }

    #[test]
    fn links_and_relinks_but_never_clobbers_a_file() {
        let dir = std::env::temp_dir().join(format!("apex-cli-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let target_a = dir.join("a/apex");
        let target_b = dir.join("b/apex");
        std::fs::create_dir_all(target_a.parent().unwrap()).unwrap();
        std::fs::create_dir_all(target_b.parent().unwrap()).unwrap();
        std::fs::write(&target_a, "a").unwrap();
        std::fs::write(&target_b, "b").unwrap();
        let link = dir.join("bin/apex");
        link_cli(&target_a, &link).unwrap();
        assert_eq!(std::fs::read_link(&link).unwrap(), target_a);
        // a rebuilt app: the link moves
        link_cli(&target_b, &link).unwrap();
        assert_eq!(std::fs::read_link(&link).unwrap(), target_b);
        // a real file in the way is left alone
        let file = dir.join("bin/real");
        std::fs::write(&file, "keep").unwrap();
        assert!(link_cli(&target_a, &file).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "keep");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ---- the session selector -----------------------------------------------------------

/// The dropdown under the session name, styled after Zed's project
/// picker: a search field, then sections — this window's session, recent
/// ones, this machine's, the destination's — and actions below a
/// divider. Every session is a URL: `local:///name`,
/// `ssh://user@host/name`, `sprite://box/name`.

/// Manifold's command palette, which ⌘T's picker and the finder are
/// drawn as: `panel` centred across the window, its top 30% of the way
/// down, over a light scrim (`veil`).
/// Faded in, scrim and all, as every overlay comes in (`fade_in`).
pub fn palette_place(panel: impl IntoElement) -> gpui::AnimationElement<gpui::Div> {
    fade_in("palette", div().absolute().top(px(0.)).left(px(0.)).size_full().bg(gpui::rgba(veil())).flex().flex_col().items_center().child(div().flex_none().h(gpui::relative(0.3))).child(panel))
}

/// How wide every picker is: the windows' menu's width.
pub const PICKER_W: f32 = 360.;

/// A picker's card: the windows' menu's -- a popover's chrome (its
/// ground, hairline, corners and shadow), `PICKER_W` wide (less on a
/// narrow window). The palettes were Manifold's once, 560 wide and
/// rounder, with taller rows; they are one kind of thing with the menu,
/// and are drawn as it is.
pub fn palette_panel() -> gpui::Div {
    popover().w(px(PICKER_W)).max_w(gpui::relative(0.92)).flex().flex_col().overflow_hidden()
}

/// Every overlay's hairline: the palette's and the popovers' alike.
pub const HAIRLINE: f32 = 0.5;

/// What is anchored to a thing -- the B4 menu, the session menu, the
/// pickers under a path, ^F's list, the outline by a scrollbar, the
/// cards -- is a popover: one height below the palette, one chrome.
pub const POPOVER_R: f32 = 9.;
/// Its padding round the rows.
pub const POPOVER_PAD: f32 = 4.;
/// A popover's row: as the B4 menu's, the text the palette rows' size.
pub const POPOVER_ROW_H: f32 = 26.;
pub const POPOVER_ROW_R: f32 = 6.;
/// How far in from a popover row's top and bottom its chosen bar is:
/// the bar as long as the palette's.
pub const BAR_INSET: f32 = 5.;
pub const POPOVER_TEXT: f32 = 13.5;
/// From a popover's edge to its rows' words: the hairline, the padding,
/// the row's inset (`popover_row`), for a list set under the text it
/// lists.
pub const POPOVER_TEXT_IN: f32 = HAIRLINE + POPOVER_PAD + 12.;
/// The quieter lines under the rows: "3 more", a foot of keys.
pub const NOTE_H: f32 = 18.;
pub const NOTE_TEXT: f32 = 11.;
/// A foot's height, its hairline over it.
pub const FOOT_H: f32 = 22.;

/// The popovers' shadow: nearer than the palette's, which floats over a
/// scrim.
pub fn popover_shadow() -> gpui::BoxShadow {
    gpui::BoxShadow { color: gpui::hsla(0., 0., 0., 0.18), offset: gpui::point(px(0.), px(6.)), blur_radius: px(18.), spread_radius: px(0.), inset: false }
}

/// A popover's chrome: the panel's ground and ink, the hairline, the
/// corners and the shadow, in the interface's face at the rows' size.
/// Its padding is the caller's (`POPOVER_PAD` for a list).
pub fn popover() -> gpui::Div {
    let t = crate::theme::theme();
    div()
        .bg(rgb(t.panel_bg))
        .border(px(HAIRLINE))
        .border_color(rgb(t.panel_border))
        .rounded(px(POPOVER_R))
        .shadow(vec![popover_shadow()])
        .font_family(crate::fonts::ui())
        .text_size(px(POPOVER_TEXT))
        .text_color(rgb(t.panel_text))
}

/// A popover's row, chosen or not (`chosen`): `POPOVER_ROW_H` high,
/// rounded, its words in from the bar.
pub fn popover_row<E: gpui::Styled + gpui::ParentElement + gpui::InteractiveElement + gpui::prelude::FluentBuilder>(row: E, picked: bool, act: Act) -> E {
    let row = row.relative().flex_none().h(px(POPOVER_ROW_H)).pl(px(12.)).pr(px(8.)).rounded(px(POPOVER_ROW_R)).flex().flex_row().items_center().cursor_default();
    chosen(row, picked, act, BAR_INSET)
}

/// A quiet line under a list's rows ("3 more", "Nothing matches").
pub fn note(text: impl Into<gpui::SharedString>) -> gpui::Div {
    let t = crate::theme::theme();
    div().flex_none().h(px(NOTE_H)).flex().items_center().px(px(12.)).font_family(crate::fonts::ui()).font_weight(crate::fonts::weight(gpui::FontWeight::NORMAL)).text_size(px(NOTE_TEXT)).text_color(rgb(t.panel_dim)).child(text.into())
}

/// What a list says when nothing is in it: a row's height, quiet.
pub fn empty(text: impl Into<gpui::SharedString>) -> gpui::Div {
    let t = crate::theme::theme();
    div().flex_none().h(px(POPOVER_ROW_H)).flex().items_center().px(px(12.)).text_color(rgb(t.panel_dim)).child(text.into())
}

/// One phrase for a list emptied by what is typed.
pub const NOTHING: &str = "Nothing matches";

/// A list's foot, the palette's and the popovers' alike: a hairline
/// over it, what it says at the left (a count, a warning) and its keys
/// at the right, in the order they are offered.
pub fn foot(left: Option<gpui::AnyElement>, keys: &str) -> gpui::Div {
    let t = crate::theme::theme();
    div()
        .flex_none()
        .h(px(FOOT_H))
        .px(px(12.))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .border_t(px(HAIRLINE))
        .border_color(rgb(t.panel_border))
        .font_family(crate::fonts::ui())
        .font_weight(crate::fonts::weight(gpui::FontWeight::NORMAL))
        .text_size(px(NOTE_TEXT))
        .text_color(rgb(t.panel_dim))
        .child(div().min_w_0().truncate().children(left))
        .child(div().flex_none().child(keys.to_string()))
}

/// A picker's foot's keys, the same words in each: what Return does to
/// the row chosen (`does`; nothing said when there is none to choose),
/// a key of the picker's own with what it does (`own`), and the way out.
pub fn foot_keys(does: Option<&str>, own: Option<&str>) -> String {
    does.map(|d| format!("↩ {d}")).into_iter().chain(own.map(String::from)).chain(["esc close".to_string()]).collect::<Vec<_>>().join("   ")
}

/// The wheel's turn over a picker's list, in rows (`List::wheel`): a
/// wheel that clicks says lines, a trackpad pixels, a palette row's
/// worth to the row.
pub fn wheel_rows(e: &gpui::ScrollEvent) -> f32 {
    match e.delta {
        gpui::ScrollDelta::Lines(p) => -f32::from(p.y),
        gpui::ScrollDelta::Pixels(p) => -f32::from(p.y) / 34.,
    }
}

/// Where a pointer's move was, as a list takes it (`List::pointer`).
pub fn pointer_at(e: &gpui::MouseMoveEvent) -> (f32, f32) {
    (f32::from(e.position.x), f32::from(e.position.y))
}

/// A line between a list's parts.
pub fn divider() -> gpui::Div {
    let t = crate::theme::theme();
    div().flex_none().h(px(HAIRLINE)).mx(px(8.)).my(px(4.)).bg(rgb(t.panel_border))
}

/// How long an overlay takes to come in: the B4 menu's.
pub const FADE_IN: std::time::Duration = std::time::Duration::from_millis(90);

/// An overlay faded in as it appears (each time it does: gpui keeps the
/// animation's clock only while the element is drawn), as the B4 menu is.
pub fn fade_in<E: gpui::Styled + IntoElement + 'static>(id: impl Into<gpui::ElementId>, el: E) -> gpui::AnimationElement<E> {
    use gpui::AnimationExt;
    el.with_animation(id, gpui::Animation::new(FADE_IN), |el, t| el.opacity(t))
}

/// The mark for the one a list is already at -- the session shown, the
/// heading being read, the tab the keys are in -- in the quiet ink of
/// the text about it: a tick.
pub fn here() -> impl IntoElement {
    crate::icons::glyph("check", 12.)
}

/// A picker's search row: a magnifying glass, then the field, at a
/// popover's size in a row 38 high.
pub fn palette_field(field: impl IntoElement) -> gpui::Div {
    let t = crate::theme::theme();
    div()
        .flex_none()
        .h(px(38.))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .px(px(12.))
        .text_size(px(POPOVER_TEXT))
        .child(crate::icons::element("search", 16., t.panel_dim))
        .child(div().flex_1().min_w_0().child(field))
}

/// What choosing a list's row does, said as the mouse's buttons say it:
/// B2's, running a command (the command palette, the B4 menu); or B3's,
/// going to a place or opening a thing (the finder, quick open, the
/// pickers). The row chosen wears that button's colours.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    Exec,
    Look,
}

/// A list's row as chosen or not. Chosen: `act`'s wash and ink, as its
/// button's sweep (`Theme::sweep`), and its bar at the row's left, in
/// from top and bottom by `inset` -- as the B4 menu has it. Not: the
/// panel's ink, washed while the pointer is on it.
pub fn chosen<E: gpui::Styled + gpui::ParentElement + gpui::InteractiveElement + gpui::prelude::FluentBuilder>(row: E, picked: bool, act: Act, inset: f32) -> E {
    let t = crate::theme::theme();
    let (wash, ink) = t.sweep(act == Act::Exec);
    let bar = if act == Act::Exec { t.exec_hl } else { t.look_hl };
    row.text_color(rgb(if picked { ink } else { t.panel_text }))
        .when(picked, |d| d.bg(rgb(wash)).child(div().absolute().left(px(3.)).top(px(inset)).bottom(px(inset)).w(px(2.5)).rounded(px(1.25)).bg(rgb(bar))))
        .when(!picked, |d| d.hover(|s| s.bg(rgb(t.panel_hover))))
}

/// A row chosen by the pointer alone (a list with no keys, the session
/// menu): `act`'s wash, ink and bar while
/// the pointer is on it, as `chosen` draws the chosen row of a list
/// with keys. `group` names the row for its bar to follow.
pub fn chosen_under_pointer<E: gpui::Styled + gpui::ParentElement + gpui::InteractiveElement>(row: E, act: Act, inset: f32, group: &'static str) -> E {
    let t = crate::theme::theme();
    let (wash, ink) = t.sweep(act == Act::Exec);
    let bar = if act == Act::Exec { t.exec_hl } else { t.look_hl };
    row.group(group)
        .text_color(rgb(t.panel_text))
        .hover(move |s| s.bg(rgb(wash)).text_color(rgb(ink)))
        .child(div().absolute().left(px(3.)).top(px(inset)).bottom(px(inset)).w(px(2.5)).rounded(px(1.25)).bg(rgb(bar)).opacity(0.).group_hover(group, |s| s.opacity(1.)))
}

/// A picker's row: a popover's (`popover_row`), its parts 8 apart; the
/// one chosen in `act`'s colours with its bar (`chosen`).
pub fn palette_row(picked: bool, act: Act) -> gpui::Div {
    popover_row(div(), picked, act).gap(px(8.))
}

/// A palette row's secondary words' ink: the secondary, or on the
/// chosen row `act`'s ink, a little faded.
pub fn palette_dim(picked: bool, act: Act) -> gpui::Hsla {
    let t = crate::theme::theme();
    if picked {
        crate::text_element::rgb(t.sweep_dim_in(act == Act::Exec, crate::theme::is_dark()))
    } else {
        crate::text_element::rgb(t.panel_dim)
    }
}

/// The colour the window goes behind a dialog (the picker), as RGBA:
/// gpui's veil and the one laid over each page (`Webs::set_veils`) are
/// this one colour, so a page goes as quiet as the text beside it.
pub fn veil() -> u32 {
    // Manifold's scrim: the light a white haze, the dark a shade
    if crate::theme::is_dark() {
        0x0000004D
    } else {
        0xE6E6E659
    }
}

/// What the picker is for: a new tab (the sessions not open here, the
/// hosts, a session to create, a host to add: ⌘T and the `+`), or the
/// tabs (the open ones and the recently closed, searched: ⌘⇧A and the
/// ▾ before the tabs, a browser's tab search).
pub struct Selector {
    /// The tabs open now, in the strip's order: the app's name for each
    /// and the session it holds.
    pub tabs: Vec<(crate::pool::TabId, SessionUrl)>,
    /// Tabs closed lately, the latest first (the tabs' second section).
    pub closed: Vec<SessionUrl>,
    pub filter: crate::field::LineEdit,
    /// The cursor, an index into `rows()`, and the rows in view (`List`:
    /// every picker's); only pickable rows are ever landed on.
    pub list: List,
    /// The user has moved the cursor or typed: it stays on its row as the
    /// hosts answer, rather than landing on this window's session.
    pub moved: bool,
    /// The hosts remembered, local first: what the picker is organised by.
    pub hosts: Vec<Host>,
    /// Each host's sessions, as they come in (asked for in the background:
    /// a host that is down must not hold the picker).
    pub sessions: HashMap<Host, Loading>,
    pub current: SessionUrl,
    /// The tab the window shows: left out of the list, being where we
    /// already are.
    pub here: crate::pool::TabId,
    /// Typing a new name for this session (a tab, right-clicked).
    pub renaming: Option<SessionUrl>,
    /// The new-host form: a provider, a host.
    pub connect: Option<Connect>,
    /// Which opening of the picker this is: answers for an older one are
    /// dropped.
    pub epoch: u64,
    /// When the caret last became visible: it blinks, and a keystroke
    /// makes it show at once.
    pub caret_since: std::time::Instant,
}

/// A place sessions live: this machine's daemon (`local`), or a
/// destination through a provider.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Host {
    pub provider: String,
    pub arg: String,
}

impl Host {
    pub fn local() -> Host {
        Host { provider: "local".into(), arg: String::new() }
    }

    pub fn of(u: &SessionUrl) -> Host {
        Host { provider: u.provider.clone(), arg: if u.is_local() { String::new() } else { u.arg.clone() } }
    }

    pub fn is_local(&self) -> bool {
        self.provider == "local"
    }

    /// The URL of one of this host's sessions, identity and all.
    pub fn url_of(&self, s: &SessionInfo) -> SessionUrl {
        self.url(&s.label).with_id(&s.id)
    }

    pub fn url(&self, session: &str) -> SessionUrl {
        SessionUrl { provider: self.provider.clone(), arg: self.arg.clone(), session: session.to_string(), id: None }
    }

    /// How the host reads: `local`, or the host with the provider in
    /// parentheses.
    pub fn parts(&self) -> (String, String) {
        if self.is_local() { ("local".into(), String::new()) } else { (self.arg.clone(), format!("({})", self.provider)) }
    }

    /// The destination `providers.rs` works with.
    pub fn dest(&self) -> String {
        self.url("default").dest().unwrap_or_default()
    }
}

/// A host's sessions: as last seen while the host is asked (they are
/// mostly the same), here, or not to be had (the last seen still shown).
#[derive(Clone, Debug, PartialEq)]
pub enum Loading {
    Seeded(Vec<SessionInfo>),
    Ready(Vec<SessionInfo>),
    Failed(Vec<SessionInfo>, String),
}

impl Loading {
    pub fn sessions(&self) -> &[SessionInfo] {
        match self {
            Loading::Seeded(n) | Loading::Ready(n) | Loading::Failed(n, _) => n,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// A tab this window has open: going there. By the app's own name
    /// for it, so what session it turns out to hold changes nothing.
    GoTo(crate::pool::TabId, SessionUrl),
    /// A session that is there but not open here: opening it.
    Open(SessionUrl),
    /// A session to make, named by what was typed, on this host.
    Create(SessionUrl, Host),
    /// "Add a host…": the form next.
    NewHost,
    /// Nothing to offer, or a host that could not be asked.
    Note(String),
    /// The new name typed for the session being renamed.
    Rename(String),
}

impl Row {
    /// What Return on it does, as the foot says it.
    pub fn does(&self) -> &'static str {
        match self {
            Row::GoTo(..) => "go to",
            Row::Open(_) => "open",
            Row::Create(..) => "create",
            Row::NewHost => "add a host",
            Row::Rename(_) => "rename",
            Row::Note(_) => "",
        }
    }

    /// The words at the right of the row: what picking it does.
    pub fn action(&self) -> String {
        match self {
            Row::GoTo(..) => "Go to session".into(),
            Row::Open(_) => "Open session".into(),
            Row::Create(_, h) => {
                let (name, prov) = h.parts();
                if prov.is_empty() {
                    format!("Create on {name}")
                } else {
                    format!("Create on {name} {prov}")
                }
            }
            Row::NewHost => "Add a host".into(),
            Row::Rename(_) => "Rename".into(),
            Row::Note(_) => String::new(),
        }
    }

    /// The icon at the left (its name in `icons::ICONS`): an arrow for
    /// somewhere to go, a plus for something to make, a tick for a name
    /// to take.
    pub fn glyph(&self) -> Option<&'static str> {
        match self {
            Row::GoTo(..) | Row::Open(_) => Some("go"),
            Row::Create(..) | Row::NewHost => Some("plus"),
            Row::Rename(_) => Some("check"),
            Row::Note(_) => None,
        }
    }

    /// What the row says: the session's name, or the text typed.
    pub fn title(&self) -> String {
        match self {
            Row::GoTo(_, u) | Row::Open(u) | Row::Create(u, _) => u.session.clone(),
            Row::NewHost => "Add a host…".into(),
            Row::Note(t) | Row::Rename(t) => t.clone(),
        }
    }

    /// The host under the name, dimmed, for a session that is elsewhere.
    pub fn where_(&self) -> Option<String> {
        match self {
            Row::GoTo(_, u) | Row::Open(u) | Row::Create(u, _) => (!u.is_local()).then(|| u.arg.clone()),
            _ => None,
        }
    }
}

/// The new-host form's fields.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Field {
    Provider,
    Host,
}

/// A new host: a provider chosen from what is available (`local`, `ssh`,
/// every `apex-remote-NAME` on the PATH), and the host it takes.
#[derive(Clone, Debug, PartialEq)]
pub struct Connect {
    pub providers: Vec<String>,
    pub provider: usize,
    pub host: crate::field::LineEdit,
    pub field: Field,
}

impl Connect {
    pub fn new() -> Connect {
        let providers: Vec<String> = apex_server::providers::available().into_iter().filter(|p| p != "local").collect();
        Connect { providers, provider: 0, host: crate::field::LineEdit::new(), field: Field::Provider }
    }

    pub fn provider(&self) -> &str {
        self.providers.get(self.provider).map(String::as_str).unwrap_or("ssh")
    }

    pub fn next_field(&mut self, delta: i32) {
        self.field = if delta < 0 { Field::Provider } else { Field::Host };
    }

    pub fn next_provider(&mut self, delta: i32) {
        let n = self.providers.len() as i32;
        if n > 0 {
            self.provider = ((self.provider as i32 + delta).rem_euclid(n)) as usize;
        }
    }

    /// The host the form names, once it names one.
    pub fn host(&self) -> Option<Host> {
        let host = self.host.trim();
        if host.is_empty() || host.contains('/') {
            return None;
        }
        Some(Host { provider: self.provider().to_string(), arg: host.to_string() })
    }
}

// ---- known hosts ---------------------------------------------------------------------

fn hosts_file() -> PathBuf {
    state_file().with_file_name("known-hosts")
}

/// The hosts the picker shows: local, then those connected to, latest
/// first (the file, then what the recent sessions carry).
pub fn known_hosts() -> Vec<Host> {
    let mut out = vec![Host::local()];
    let listed: Vec<Host> = std::fs::read_to_string(hosts_file())
        .map(|s| s.lines().filter_map(|l| l.split_once('\t').map(|(p, h)| Host { provider: p.to_string(), arg: h.to_string() })).collect())
        .unwrap_or_default();
    for h in listed.into_iter().chain(recent().iter().map(Host::of)) {
        if !h.is_local() && !out.contains(&h) {
            out.push(h);
        }
    }
    out
}

fn write_hosts(list: &[Host]) {
    let p = hosts_file();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let text: String = list.iter().filter(|h| !h.is_local()).take(50).map(|h| format!("{}\t{}\n", h.provider, h.arg)).collect();
    let _ = std::fs::write(p, text);
}

/// A host connected to: remembered first.
pub fn note_host(url: &SessionUrl) {
    let h = Host::of(url);
    if h.is_local() {
        return;
    }
    let mut list = known_hosts();
    list.retain(|x| *x != h);
    list.insert(1, h);
    write_hosts(&list);
}

fn sessions_file() -> PathBuf {
    state_file().with_file_name("known-sessions")
}

/// The sessions each host had when last asked (the file, a line per
/// session: provider, host, id, label), plus what the recent sessions
/// say: what the picker shows before a host answers.
pub fn known_sessions() -> HashMap<Host, Vec<SessionInfo>> {
    let mut out = answered_sessions();
    for u in recent() {
        let h = Host::of(&u);
        let e = out.entry(h.clone()).or_default();
        if !e.iter().any(|s| h.url_of(s) == u) {
            e.push(SessionInfo { id: u.id.clone().unwrap_or_default(), label: u.session.clone() });
        }
    }
    out
}

/// The file alone: what each host said it had when it last answered.
fn answered_sessions() -> HashMap<Host, Vec<SessionInfo>> {
    let mut out: HashMap<Host, Vec<SessionInfo>> = HashMap::new();
    if let Ok(text) = std::fs::read_to_string(sessions_file()) {
        for line in text.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            if let [p, h, id, label] = f.as_slice() {
                let host = Host { provider: p.to_string(), arg: h.to_string() };
                out.entry(host).or_default().push(SessionInfo { id: id.to_string(), label: label.to_string() });
            }
        }
    }
    out
}

/// A host answered: its sessions are what the picker shows for it next
/// time. (What the hosts said, and no more: a recent session written
/// here would be a session its host is taken to have, long after the
/// host ended it.)
pub fn note_sessions(h: &Host, sessions: &[SessionInfo]) {
    let mut all = answered_sessions();
    all.insert(h.clone(), sessions.to_vec());
    let p = sessions_file();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let mut lines: Vec<String> = all.iter().flat_map(|(h, v)| v.iter().map(move |s| format!("{}\t{}\t{}\t{}", h.provider, h.arg, s.id, s.label))).collect();
    lines.sort();
    let _ = std::fs::write(p, lines.join("\n") + "\n");
}

/// A host forgotten (the × on its section): its sessions leave the
/// recent list too, so it does not come back from there.
pub fn forget_host(h: &Host) {
    let list: Vec<Host> = known_hosts().into_iter().filter(|x| x != h).collect();
    write_hosts(&list);
    let keep: Vec<SessionUrl> = recent().into_iter().filter(|u| Host::of(u) != *h).collect();
    write_recent(&keep);
}

/// How a session reads in the picker: its label first, then the host,
/// then the provider in parentheses (the host and provider dimmed).
pub fn session_parts(u: &SessionUrl) -> (String, String, String) {
    (u.session.clone(), u.arg.clone(), format!("({})", u.provider))
}

impl Row {
    pub fn pickable(&self) -> bool {
        !matches!(self, Row::Note(_))
    }
}

impl Selector {
    pub fn caret_visible(&self) -> bool {
        (self.caret_since.elapsed().as_millis() / BLINK.as_millis()) % 2 == 0
    }

    pub fn rows(&self) -> Vec<Row> {
        let f = self.filter.trim();
        if self.connect.is_some() {
            return Vec::new(); // the form is the panel then
        }
        if self.renaming.is_some() {
            return match (f.is_empty(), apex_server::providers::valid_label(f)) {
                (true, _) => Vec::new(),
                (false, Ok(())) => vec![Row::Rename(f.to_string())],
                (false, Err(_)) => vec![Row::Note("a label: a letter first, then lowercase letters, digits and -".into())],
            };
        }
        // one list, whatever the way in was: the sessions this window has
        // open, then the ones that are there to open, then the making of
        // one by the name typed on each host, then a host to add. A name
        // typed narrows all of it at once, so `another` offers the tab
        // `anotherfoobaz`, the session `anotherfoobar`, and `another` on
        // every host. It is matched as every picker matches
        // (`apex_core::fuzzy`): against a session's name, or its name and
        // its host, as the windows' menu matches its sessions -- and what
        // matches is listed best first, a session open here before one
        // to open at equal scores, then the order they were in.
        let query = (!f.is_empty()).then(|| apex_core::fuzzy::Query::new(f));
        let mut scorer = apex_core::fuzzy::Scorer::default();
        let mut score = |u: &SessionUrl| -> Option<f64> {
            let Some(q) = &query else { return Some(0.) };
            let name = scorer.score(q, &u.session);
            if u.is_local() {
                return name;
            }
            [name, scorer.score(q, &format!("{} {}", u.session, u.arg))].into_iter().flatten().reduce(f64::max)
        };
        let mut found: Vec<(f64, Row)> = Vec::new();
        let mut seen: Vec<SessionUrl> = vec![self.current.clone()];
        for (id, u) in self.tabs.iter().filter(|(id, _)| *id != self.here) {
            if let Some(s) = score(u) {
                seen.push(u.clone());
                found.push((s, Row::GoTo(*id, u.clone())));
            }
        }
        // the sessions the hosts have, and the ones lately closed: there
        // to open, and not open here
        let mut elsewhere: Vec<SessionUrl> = Vec::new();
        for h in &self.hosts {
            for n in self.sessions.get(h).map(|l| l.sessions()).unwrap_or(&[]) {
                elsewhere.push(h.url_of(n));
            }
        }
        // (one closed lately that its host, having answered, no longer
        // has is not there to open: it was ended. Until the host
        // answers, or when it cannot, it is shown as remembered)
        let ended = |u: &SessionUrl| {
            let h = Host::of(u);
            matches!(self.sessions.get(&h), Some(Loading::Ready(l)) if !l.iter().any(|s| s.label == u.session || u.id.as_ref().is_some_and(|id| !id.is_empty() && *id == s.id)))
        };
        elsewhere.extend(self.closed.iter().filter(|u| !ended(u)).cloned());
        for u in elsewhere {
            if seen.contains(&u) {
                continue;
            }
            if let Some(s) = score(&u) {
                seen.push(u.clone());
                found.push((s, Row::Open(u)));
            }
        }
        // (stable: at equal scores, and with nothing typed, as gathered)
        found.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut rows: Vec<Row> = found.into_iter().map(|(_, r)| r).collect();
        // a name to make: on each host that has no session by that name
        if apex_server::providers::valid_label(f).is_ok() {
            for h in &self.hosts {
                let u = h.url(f);
                if !seen.iter().any(|s| s.provider == u.provider && s.arg == u.arg && s.session == u.session) {
                    rows.push(Row::Create(u, h.clone()));
                }
            }
        }
        // and a host, at the very bottom
        rows.push(Row::NewHost);
        if rows.len() == 1 && !f.is_empty() && apex_server::providers::valid_label(f).is_err() {
            rows.insert(0, Row::Note("a label: a letter first, then lowercase letters, digits and -".into()));
        }
        rows
    }

    /// Change the list and keep the cursor on the row it was on, wherever
    /// that row is now (a host answering fills its section in above).
    pub fn keeping(&mut self, change: impl FnOnce(&mut Selector)) {
        let under = self.rows().get(self.list.cursor).cloned();
        change(self);
        let rows = self.rows();
        match under.and_then(|u| rows.iter().position(|r| *r == u)) {
            Some(i) => self.list.to(i, rows.len(), |i| rows[i].pickable()),
            None => self.settle(),
        }
    }

    /// The cursor moved as `m` says (`List::go`): over a note, which is
    /// no row to pick, and no further than the ends.
    pub fn go(&mut self, m: Move) {
        self.moved = true;
        let rows = self.rows();
        self.list.go(m, rows.len(), |i| rows[i].pickable());
    }

    /// The wheel turned `rows` rows: the rows in view moved. Whether
    /// they did.
    pub fn wheel(&mut self, rows: f32) -> bool {
        self.list.wheel(rows, self.rows().len())
    }

    /// The pointer at `at` over row `i`: chosen, once it has moved, and
    /// the cursor is the user's from then on (`moved`).
    pub fn pointer(&mut self, at: (f32, f32), i: usize) -> bool {
        let chose = self.rows().get(i).is_some_and(|r| r.pickable()) && self.list.pointer(at, i);
        self.moved |= chose;
        chose
    }

    /// The cursor on a row that can be picked, the one it is on or the
    /// next, and in view.
    pub fn settle(&mut self) {
        let rows = self.rows();
        self.list.settle(rows.len(), |i| rows[i].pickable());
    }

    /// The list from its start: what is typed changed.
    pub fn start(&mut self) {
        self.list.start();
        self.settle();
    }

    /// The cursor on the first row worth landing on.
    pub fn land_on_current(&mut self) {
        self.settle();
    }
}

// ---- recent sessions ----------------------------------------------------------------

fn recent_file() -> PathBuf {
    state_file().with_file_name("recent-sessions")
}

/// The sessions attached to lately, latest first.
pub fn recent() -> Vec<SessionUrl> {
    std::fs::read_to_string(recent_file()).map(|s| s.lines().filter_map(SessionUrl::parse).collect()).unwrap_or_default()
}

pub(crate) fn write_recent(list: &[SessionUrl]) {
    let p = recent_file();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let text: String = list.iter().take(12).map(|u| format!("{u}\n")).collect();
    let _ = std::fs::write(p, text);
}

pub fn note_recent(url: &SessionUrl) {
    let mut list = recent();
    list.retain(|u| u != url);
    list.insert(0, url.clone());
    write_recent(&list);
}

pub fn renamed_recent(old: &SessionUrl, new: &SessionUrl) {
    let list: Vec<SessionUrl> = recent().into_iter().map(|u| if u == *old { new.clone() } else { u }).collect();
    write_recent(&list);
    let last: Vec<Remembered> = remembered().into_iter().map(|mut r| {
        if SessionUrl::parse(&r.url).is_some_and(|u| u == *old) {
            r.url = new.to_string();
        }
        r
    }).collect();
    remember(&last);
}

impl Acme {
    /// ⌘T, the `+`: the picker, which is every way into a session; or,
    /// when it is up, away with it, as every picker's key does.
    pub fn open_selector(&mut self, cx: &mut Context<Self>) {
        if self.again(Which::Sessions, cx) {
            return;
        }
        self.open_picker(cx);
    }

    /// A tab right-clicked: its session renamed (the picker's field, on
    /// that session).
    pub fn open_rename(&mut self, url: SessionUrl, cx: &mut Context<Self>) {
        // (whatever picker is up goes, this one too: it comes anew)
        self.again(Which::Sessions, cx);
        self.open_picker(cx);
        if let Some(sel) = self.selector.as_mut() {
            sel.renaming = Some(url);
            sel.filter.clear();
            sel.start();
        }
        cx.notify();
    }

    /// A session other than this window's renamed, on its host.
    pub fn rename_other(&mut self, url: &SessionUrl, to: &str, cx: &mut Context<Self>) {
        let (url, to) = (url.clone(), to.to_string());
        let socket = apex_server::daemon::default_socket();
        let renaming = cx.background_executor().spawn({
            let (url, to) = (url.clone(), to.clone());
            async move {
                if url.is_local() {
                    apex_server::remote::rename_session(&socket, url.session_ref(), &to).map_err(|e| e.to_string())
                } else {
                    let dest = url.dest().unwrap_or_default();
                    apex_server::providers::run(&dest, &format!("{} rename-session {} {}", apex_server::providers::REMOTE_BIN, url.session_ref(), to), None).map(|_| ()).map_err(|e| e.to_string())
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let r = renaming.await;
            let _ = cx.update(|cx| {
                let _ = this.update(cx, |acme, cx| {
                    match r {
                        Ok(()) => renamed_recent(&url, &url.with_session(&to)),
                        Err(e) => acme.notice(&format!("rename: {e}\n")),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    pub fn open_picker(&mut self, cx: &mut Context<Self>) {
        let Some(socket) = self.socket.clone() else { return };
        static EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let epoch = EPOCH.fetch_add(1, Ordering::Relaxed);
        let mut hosts = known_hosts();
        let here = Host::of(&self.url);
        if !hosts.contains(&here) {
            hosts.push(here);
        }
        let tabs: Vec<(crate::pool::TabId, SessionUrl)> = crate::pool::Pool::tabs(cx).into_iter().map(|t| (t.id, t.url)).collect();
        // recently closed: the recent sessions not open here, one per
        // place and label (a session made anew under an old label is
        // the same tab to the eye)
        let same = |a: &SessionUrl, b: &SessionUrl| a.provider == b.provider && a.arg == b.arg && a.session == b.session;
        let mut closed: Vec<SessionUrl> = Vec::new();
        for u in recent() {
            if !tabs.iter().any(|(_, t)| same(t, &u)) && !closed.iter().any(|c| same(c, &u)) {
                closed.push(u);
            }
        }
        let mut sel = Selector { tabs, closed, filter: crate::field::LineEdit::new(), list: List::new(ROWS), moved: false, hosts: hosts.clone(), sessions: HashMap::new(), current: self.url.clone(), here: self.tab, renaming: None, connect: None, epoch, caret_since: std::time::Instant::now() };
        // what each host had last time, shown at once; the answers update it
        let mut known = known_sessions();
        for h in &hosts {
            let mut names = known.remove(h).unwrap_or_default();
            if *h == Host::of(&self.url) && !names.iter().any(|s| h.url_of(s) == self.url) {
                names.push(SessionInfo { id: self.url.id.clone().unwrap_or_default(), label: self.url.session.clone() });
            }
            sel.sessions.insert(h.clone(), Loading::Seeded(names));
        }
        sel.land_on_current();
        self.selector = Some(sel);
        // every host's sessions, asked for in the background: a host that
        // is down, or slow, holds nothing up
        for h in hosts {
            self.ask_host(h, socket.clone(), epoch, cx);
        }
        // blink the caret while the selector is open
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(BLINK).await;
            let open = cx.update(|cx| this.update(cx, |acme, cx| {
                let open = acme.selector.is_some();
                if open {
                    cx.notify();
                }
                open
            }).unwrap_or(false));
            if !open {
                break;
            }
        })
        .detach();
        cx.notify();
    }

    /// Ask a host for its sessions, off the UI thread; the answer lands
    /// in the picker of the same opening.
    fn ask_host(&mut self, h: Host, socket: PathBuf, epoch: u64, cx: &mut Context<Self>) {
        let host = h.clone();
        let asking = cx.background_executor().spawn(async move {
            if host.is_local() {
                return list_sessions(&socket).map_err(|e| e.to_string());
            }
            // a host that has no apex yet (just added) gets ours first, as
            // attaching would, and is asked again
            let dest = host.dest();
            match apex_server::providers::list_sessions(&dest) {
                Ok(names) => Ok(names),
                Err(first) => match apex_server::providers::deploy(&dest) {
                    Ok(_) => apex_server::providers::list_sessions(&dest).map_err(|e| e.to_string()),
                    Err(_) => Err(first.to_string()),
                },
            }
        });
        cx.spawn(async move |this, cx| {
            let r = asking.await;
            let _ = cx.update(|cx| {
                let _ = this.update(cx, |acme, cx| {
                    if let Some(sel) = acme.selector.as_mut() {
                        if sel.epoch == epoch {
                            let before = sel.sessions.get(&h).map(|l| l.sessions().to_vec()).unwrap_or_default();
                            let loaded = match r {
                                Ok(names) => {
                                    note_sessions(&h, &names);
                                    Loading::Ready(names)
                                }
                                Err(e) => Loading::Failed(before, e),
                            };
                            // the cursor stays on its row; untouched, it
                            // lands on this window's session once listed
                            sel.keeping(|sel| {
                                sel.sessions.insert(h.clone(), loaded);
                            });
                            if !sel.moved {
                                sel.land_on_current();
                            }
                            cx.notify();
                        }
                    }
                });
            });
        })
        .detach();
    }

    /// The picker that is up, if one is.
    pub fn list_up(&self) -> Option<Which> {
        if self.selector.is_some() {
            Some(Which::Sessions)
        } else if self.commands.is_some() {
            Some(Which::Commands)
        } else if self.quick.is_some() {
            Some(Which::Files)
        } else {
            self.finder.as_ref().map(|f| if f.menu.is_some() { Which::Menu } else { Which::Finder })
        }
    }

    /// A picker's key (or its button) pressed: whatever picker is up is
    /// put away, there being one at a time -- and when that was the one
    /// asked for, that is all the key does (`list::closes`): true, and
    /// the caller opens nothing. Each of them opens through here, so the
    /// same key again closes every one.
    pub fn again(&mut self, which: Which, cx: &mut Context<Self>) -> bool {
        let closes = crate::list::closes(self.list_up(), which);
        // (a window's whole outline, pinned by its lane, goes too)
        if self.outline.whole {
            self.outline_close();
        }
        self.selector = None;
        self.commands = None;
        self.finder = None;
        // (⌘O's listing is stopped on its host)
        self.close_quick(cx);
        closes
    }

    /// Whether a one-line field has the keyboard (`key_down` gives it
    /// the keys): an overlay's, or one in place (a tag's path or label
    /// being renamed, the path's or the directory's picker's query, the
    /// session's name).
    pub fn has_field(&self) -> bool {
        self.selector.is_some() || self.finder.is_some() || self.url_edit.is_some() || self.commands.is_some() || self.quick.is_some() || self.tag_edit.is_some() || self.picker.is_some() || self.cwd_picker.is_some() || self.web_picker.is_some() || self.session_edit.is_some() || self.outline_keys()
    }

    /// The field that has the keyboard while an overlay is up: the
    /// new-host form's host, the picker's search, the finder's -- or a
    /// field in place: a tag's being renamed, a picker's query, the
    /// session's name.
    fn overlay_field(&mut self) -> Option<&mut crate::field::LineEdit> {
        if let Some(sel) = self.selector.as_mut() {
            sel.caret_since = std::time::Instant::now();
            return match sel.connect.as_mut() {
                Some(form) => (form.field == Field::Host).then_some(&mut form.host),
                None => Some(&mut sel.filter),
            };
        }
        if let Some(e) = self.url_edit.as_mut() {
            e.caret_since = std::time::Instant::now();
            return Some(&mut e.field);
        }
        if let Some(c) = self.commands.as_mut() {
            c.caret_since = std::time::Instant::now();
            return Some(&mut c.filter);
        }
        if let Some(f) = self.finder.as_mut() {
            f.caret_since = std::time::Instant::now();
            return Some(&mut f.filter);
        }
        if let Some(q) = self.quick.as_mut() {
            q.caret_since = std::time::Instant::now();
            return Some(&mut q.filter);
        }
        if let Some(e) = self.tag_edit.as_mut() {
            e.caret_since = std::time::Instant::now();
            return Some(&mut e.field);
        }
        if let Some(p) = self.picker.as_mut() {
            p.caret_since = std::time::Instant::now();
            return Some(&mut p.filter);
        }
        if let Some(p) = self.cwd_picker.as_mut() {
            p.caret_since = std::time::Instant::now();
            return Some(&mut p.filter);
        }
        if let Some(p) = self.web_picker.as_mut() {
            p.caret_since = std::time::Instant::now();
            return Some(&mut p.filter);
        }
        if let Some(e) = self.session_edit.as_mut() {
            e.caret_since = std::time::Instant::now();
            return Some(&mut e.field);
        }
        // the whole outline by a scrollbar, pinned: its search
        if self.outline.whole {
            self.outline.caret_since = Some(std::time::Instant::now());
            return Some(&mut self.outline.filter);
        }
        None
    }

    /// The overlay's field changed: the list is filtered anew from the top.
    fn overlay_changed(&mut self, cx: &mut Context<Self>) {
        if let Some(sel) = self.selector.as_mut() {
            if sel.connect.is_none() {
                sel.moved = true;
                sel.start();
            }
        } else if let Some(f) = self.finder.as_mut() {
            f.changed();
        } else if self.quick.is_some() {
            self.quick_changed();
        } else if let Some(p) = self.picker.as_mut() {
            p.cursor = 0;
            p.warned = false;
        } else if let Some(p) = self.cwd_picker.as_mut() {
            p.cursor = 0;
        } else if let Some(p) = self.web_picker.as_mut() {
            p.cursor = 0;
        } else if self.outline_keys() {
            self.outline_narrow(true);
        }
        cx.notify();
    }

    /// The Edit menu (its keys) with an overlay up: cut, copy, paste
    /// (the text's first line), select all and undo on its field.
    pub fn overlay_edit(&mut self, what: &str, cx: &mut Context<Self>) {
        let clip = cx.read_from_clipboard().and_then(|c| c.text());
        let Some(field) = self.overlay_field() else { return };
        let mut copied = None;
        let changed = match what {
            "paste" => match clip.as_deref().and_then(|t| t.lines().next()).map(str::trim).filter(|l| !l.is_empty()) {
                Some(line) => {
                    field.insert(line);
                    true
                }
                None => false,
            },
            "select-all" => {
                field.select_all();
                false
            }
            "copy" => {
                copied = field.selected();
                false
            }
            "cut" => {
                copied = field.cut();
                copied.is_some()
            }
            "undo" => field.undo(),
            _ => false,
        };
        if let Some(text) = copied {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        }
        if changed {
            self.overlay_changed(cx);
        } else {
            cx.notify();
        }
    }

    pub fn close_selector(&mut self, cx: &mut Context<Self>) {
        self.selector = None;
        cx.notify();
    }

    /// Keys while the selector is open. Returns true if it took the key.
    pub fn selector_key(&mut self, key: &str, ch: Option<&str>, mods: &gpui::Modifiers, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(sel) = self.selector.as_mut() else { return false };
        sel.caret_since = std::time::Instant::now();
        if let Some(form) = sel.connect.as_mut() {
            // the new-host form: ↑↓ between the two fields, ←→ (or a
            // letter) through the providers, enter adds the host, esc backs out
            match key {
                "escape" => {
                    sel.connect = None;
                    sel.settle();
                }
                "enter" => {
                    if let Some(h) = form.host() {
                        self.add_host(h, cx);
                        return true;
                    }
                }
                "up" => form.next_field(-1),
                "down" | "tab" => form.next_field(1),
                "left" if form.field == Field::Provider => form.next_provider(-1),
                "right" | "space" if form.field == Field::Provider => form.next_provider(1),
                _ => match form.field {
                    Field::Host => {
                        form.host.key(key, ch, mods);
                    }
                    Field::Provider => {
                        if let Some(c) = ch.filter(|c| !c.chars().any(char::is_control)) {
                            let lc = c.to_lowercase();
                            if let Some(i) = form.providers.iter().position(|p| p.to_lowercase().starts_with(&lc)) {
                                form.provider = i;
                            }
                        }
                    }
                },
            }
            cx.notify();
            return true;
        }
        match key {
            "escape" => {
                if sel.renaming.is_some() {
                    // back to the list
                    sel.renaming = None;
                    sel.filter.clear();
                    sel.land_on_current();
                    cx.notify();
                } else {
                    self.close_selector(cx);
                }
            }
            "enter" => {
                let rows = sel.rows();
                if let Some(row) = rows.get(sel.list.cursor).filter(|r| r.pickable()).cloned() {
                    self.choose(row, window, cx);
                }
            }
            // (a new name being typed has no list to go through: Home
            // and End are its field's)
            _ => match Move::of(key, mods.control, mods.platform, mods.shift).filter(|_| sel.renaming.is_none()) {
                Some(m) => {
                    sel.go(m);
                    cx.notify();
                }
                None => match sel.filter.key(key, ch, mods) {
                    crate::field::Edited::Changed => self.overlay_changed(cx),
                    crate::field::Edited::Moved => cx.notify(),
                    crate::field::Edited::No => {}
                },
            },
        }
        true
    }

    /// End a session from the picker: on this machine's daemon, or on the
    /// host through `apex end-session` there; off the UI thread, the
    /// host asked again after, a refusal shown in its section.
    fn end_session_from_picker(&mut self, url: SessionUrl, cx: &mut Context<Self>) {
        let Some(socket) = self.socket.clone() else { return };
        let Some(epoch) = self.selector.as_ref().map(|s| s.epoch) else { return };
        let host = Host::of(&url);
        let u = url.clone();
        let ending = cx.background_executor().spawn(async move {
            if u.is_local() {
                apex_server::remote::end_session(&socket, u.session_ref(), false).map_err(|e| e.to_string())
            } else {
                let dest = u.dest().unwrap_or_default();
                apex_server::providers::run(&dest, &format!("{} end-session {}", apex_server::providers::REMOTE_BIN, u.session_ref()), None).map(|_| ()).map_err(|e| e.to_string())
            }
        });
        let socket = self.socket.clone().unwrap_or_default();
        cx.spawn(async move |this, cx| {
            let r = ending.await;
            let _ = cx.update(|cx| {
                let _ = this.update(cx, |acme, cx| {
                    let Some(sel) = acme.selector.as_mut() else { return };
                    if sel.epoch != epoch {
                        return;
                    }
                    match r {
                        Ok(()) => {
                            // not a recent session any more: it would
                            // come back from there as one to open
                            let same = |a: &SessionUrl| a.provider == url.provider && a.arg == url.arg && a.session == url.session;
                            write_recent(&recent().into_iter().filter(|u| !same(u)).collect::<Vec<_>>());
                            // gone from what the host had; the host is asked again
                            sel.keeping(|sel| {
                                sel.closed.retain(|u| !same(u));
                                if let Some(l) = sel.sessions.get_mut(&host) {
                                    let names: Vec<SessionInfo> = l.sessions().iter().filter(|s| host.url_of(s) != url).cloned().collect();
                                    *l = Loading::Seeded(names);
                                }
                            });
                            acme.ask_host(host, socket, epoch, cx);
                        }
                        Err(e) => {
                            let names = sel.sessions.get(&host).map(|l| l.sessions().to_vec()).unwrap_or_default();
                            sel.keeping(|sel| {
                                sel.sessions.insert(host.clone(), Loading::Failed(names, e));
                            });
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    /// A host added from the form: remembered, listed, its sessions asked
    /// for, the cursor on it.
    fn add_host(&mut self, h: Host, cx: &mut Context<Self>) {
        let Some(socket) = self.socket.clone() else { return };
        note_host(&h.url("default"));
        let epoch = match self.selector.as_mut() {
            Some(sel) => {
                sel.connect = None;
                if !sel.hosts.contains(&h) {
                    sel.hosts.push(h.clone());
                }
                sel.sessions.insert(h.clone(), Loading::Seeded(Vec::new()));
                let rows = sel.rows();
                let at = rows.iter().position(|r| matches!(r, Row::Create(_, x) if *x == h)).unwrap_or(0);
                sel.list.to(at, rows.len(), |i| rows[i].pickable());
                sel.settle();
                sel.epoch
            }
            None => return,
        };
        self.ask_host(h, socket, epoch, cx);
        cx.notify();
    }

    pub fn choose(&mut self, row: Row, window: &mut Window, cx: &mut Context<Self>) {
        match row {
            Row::Note(_) => {}
            Row::NewHost => {
                if let Some(sel) = self.selector.as_mut() {
                    sel.connect = Some(Connect::new());
                    sel.filter.clear();
                }
                cx.notify();
            }
            Row::Rename(to) => {
                let target = self.selector.take().and_then(|s| s.renaming).unwrap_or_else(|| self.url.clone());
                if target == self.url {
                    self.rename_session(&to, window);
                } else {
                    self.rename_other(&target, &to, cx);
                }
                cx.defer(|cx| save_open(cx)); // after this window's update, so it is read too
                cx.notify();
            }
            Row::GoTo(id, url) => {
                self.selector = None;
                note_host(&url);
                if id != self.tab {
                    self.switch_to(id, window, cx);
                    cx.defer(|cx| save_open(cx)); // after this window's update, so it is read too
                }
                cx.notify();
            }
            Row::Open(url) | Row::Create(url, _) => {
                self.selector = None;
                note_host(&url);
                self.switch_to_url(&url, window, cx);
                cx.defer(|cx| save_open(cx)); // after this window's update, so it is read too
                cx.notify();
            }
        }
    }

    /// The new-host form: the providers as a row of pills (the chosen one
    /// marked), then the host field with the caret.
    fn connect_form(&self, form: &Connect, caret_on: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = crate::theme::theme();
        let row = |label: &str, active: bool| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(12.))
                .px(px(14.))
                .py(px(8.))
                .text_size(px(14.))
                .font_family(crate::fonts::ui())
                .when(active, |d| d.bg(rgb(t.tag_bg)))
                .child(div().w(px(80.)).text_color(rgb(t.panel_dim)).text_size(px(12.)).child(label.to_string()))
        };
        let field = |value: &crate::field::LineEdit, hint: &str, active: bool| crate::field::field_view(value, caret_on, hint, active);
        let mut pills = div().flex().flex_row().items_center().gap(px(6.));
        for (i, p) in form.providers.iter().enumerate() {
            let chosen = i == form.provider;
            pills = pills.child(
                div()
                    .id(("provider", i))
                    .px(px(8.))
                    .py(px(2.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgb(t.panel_border))
                    .when(chosen, |d| d.bg(rgb(t.panel_chosen_bg)).text_color(rgb(t.panel_chosen_text)).border_color(rgb(t.panel_chosen_bg)))
                    .when(!chosen, |d| d.text_color(rgb(t.panel_text)).hover(|s| s.bg(rgb(t.panel_hover))))
                    .cursor_default()
                    .child(p.clone())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            if let Some(f) = this.selector.as_mut().and_then(|s| s.connect.as_mut()) {
                                f.provider = i;
                                f.field = Field::Host;
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            );
        }
        let mut el = div().flex().flex_col().py(px(6.));
        el = el.child(div().px(px(14.)).pt(px(6.)).pb(px(2.)).text_size(px(12.)).font_family(crate::fonts::ui()).text_color(rgb(t.panel_dim)).child("New host"));
        el = el.child(row("Provider", form.field == Field::Provider).child(pills));
        el = el.child(row("Host", form.field == Field::Host).child(field(&form.host, "user@host, a box name…", form.field == Field::Host)));
        let ready = form.host().is_some();
        let hint = if ready { "enter adds it and asks for its sessions  ·  ←→ providers  ·  esc back" } else { "type the host  ·  ←→ providers  ·  esc back" };
        el = el.child(div().px(px(14.)).pt(px(6.)).pb(px(4.)).text_size(px(12.)).font_family(crate::fonts::ui()).text_color(rgb(t.panel_dim)).child(hint));
        el.into_any_element()
    }

    /// The picker, when open: the window dimmed behind it and the dialog
    /// in the middle -- a field, and under it the rows, each a thing to
    /// do with the words for it at the right.
    pub fn selector_panel(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let sel = self.selector.as_ref()?;
        let t = crate::theme::theme();
        let rows = sel.rows();
        let hint = if let Some(u) = &sel.renaming {
            format!("New name for {}…", u.session)
        } else {
            "Search a session, or type a name to make one…".to_string()
        };
        let caret_on = sel.caret_visible();
        // the field: a glass at the left, then what is typed
        let field = palette_field(crate::field::field_view(&sel.filter, caret_on, &hint, true));
        // the rows in view alone; the keys move the cursor through the
        // rest and the wheel the rows, as in every picker
        let mut list = div().id("picker-rows").flex().flex_col().px(px(POPOVER_PAD)).pb(px(POPOVER_PAD)).on_scroll(cx.listener(|this, e: &gpui::ScrollEvent, _, cx| {
            if this.selector.as_mut().is_some_and(|s| s.wheel(wheel_rows(e))) {
                cx.notify();
            }
            cx.stop_propagation();
        }));
        let view = sel.list.view(rows.len());
        for (i, row) in rows.iter().enumerate().skip(view.start).take(view.len()) {
            let picked = i == sel.list.cursor && row.pickable();
            let dim = palette_dim(picked, Act::Look);
            let r = row.clone();
            let mut el = palette_row(picked, Act::Look)
                .id(("picker-row", i))
                .child(div().flex_none().w(px(16.)).flex().justify_center().text_color(dim).children(row.glyph().map(|g| crate::icons::glyph(g, 12.))))
                .child(div().flex_none().overflow_hidden().text_ellipsis().whitespace_nowrap().child(row.title()))
                .when_some(row.where_(), |d, w| d.child(div().flex_none().text_size(px(12.)).text_color(dim).child(w)))
                // what picking it does, in the secondary words after the
                // name, as Manifold's "Action"
                .when(!row.title().starts_with(&row.action()), |d| d.child(div().flex_none().text_size(px(12.)).text_color(dim).child(row.action())))
                .child(div().flex_1())
                // a session open here: how its work stands, its one
                // mark, at the row's end (`activity::session_look`)
                .children(match row {
                    Row::GoTo(id, _) => crate::activity::mark(self.tab_look(*id, cx), crate::activity::LABEL, t.panel_text, &t),
                    _ => None,
                });
            if !row.pickable() {
                el = el.text_color(dim);
            }
            if row.pickable() {
                el = el
                    .cursor_default()
                    // the pointer on a row chooses it, once it has moved
                    .on_mouse_move(cx.listener(move |this, e: &gpui::MouseMoveEvent, _, cx| {
                        if this.selector.as_mut().is_some_and(|s| s.pointer(pointer_at(e), i)) {
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.choose(r.clone(), window, cx);
                            cx.stop_propagation();
                        }),
                    );
            }
            list = list.child(el);
        }
        if rows.is_empty() && sel.connect.is_none() {
            let what = if sel.renaming.is_some() { "Type a name" } else { NOTHING };
            list = list.child(empty(what));
        }
        let mut panel = palette_panel()
            .child(self.overlay_mark())
            .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.stop_propagation()));
        // the foot every picker has: what Return does to the row chosen,
        // and the way out (from a new name, back to the list)
        let does = rows.get(sel.list.cursor).map(|r| r.does()).filter(|d| !d.is_empty());
        let keys = foot_keys(does, None);
        let keys = if sel.renaming.is_some() { keys.replace("esc close", "esc back") } else { keys };
        panel = match &sel.connect {
            Some(form) => panel.child(self.connect_form(form, caret_on, cx)),
            None => panel.child(field).child(list).child(foot(None, &keys)),
        };
        // Manifold's palette: centred across the window, a light scrim
        // behind it
        Some(deferred(palette_place(panel)).with_priority(2))
    }
}

#[cfg(test)]
impl Selector {
    /// The picker with `n` rows: this machine's sessions to open, and
    /// the host to add; no host asked.
    pub(crate) fn with(n: usize) -> Selector {
        let local = Host::local();
        let names = (1..n).map(|i| SessionInfo { id: format!("id-{i}"), label: format!("s{i}") }).collect();
        Selector {
            tabs: Vec::new(),
            closed: Vec::new(),
            filter: crate::field::LineEdit::new(),
            list: List::new(ROWS),
            moved: false,
            sessions: HashMap::from([(local.clone(), Loading::Ready(names))]),
            hosts: vec![local],
            current: SessionUrl::local("here"),
            here: crate::pool::TabId(1),
            renaming: None,
            connect: None,
            epoch: 1,
            caret_since: std::time::Instant::now(),
        }
    }
}

#[cfg(test)]
mod picker_tests {
    use super::*;

    fn picker() -> Selector {
        let local = Host::local();
        let box_ = Host { provider: "sprite".into(), arg: "devvm".into() };
        let si = |l: &str| SessionInfo { id: format!("id-{l}"), label: l.to_string() };
        let mut sessions = HashMap::new();
        sessions.insert(local.clone(), Loading::Ready(vec![si("default"), si("notes"), si("anotherfoobaz")]));
        sessions.insert(box_.clone(), Loading::Seeded(vec![si("work")]));
        Selector {
            tabs: Vec::new(),
            closed: Vec::new(),
            filter: crate::field::LineEdit::new(),
            list: List::new(ROWS),
            moved: false,
            hosts: vec![local, box_],
            sessions,
            current: SessionUrl::local("notes"),
            here: crate::pool::TabId(2),
            renaming: None,
            connect: None,
            epoch: 1,
            caret_since: std::time::Instant::now(),
        }
    }

    /// What the rows say, as the eye reads them: the name and what
    /// picking it does.
    fn shape(sel: &Selector) -> Vec<String> {
        sel.rows().iter().map(|r| format!("{} {}", r.title(), r.action())).collect()
    }

    #[test]
    fn the_picker_offers_every_way_into_a_session() {
        // nothing typed: the tabs to go to, the sessions to open, a host
        // to add at the bottom; this window's own session is not offered
        let mut sel = picker();
        sel.tabs = vec![(crate::pool::TabId(1), SessionUrl::local("default")), (crate::pool::TabId(2), SessionUrl::local("notes"))];
        assert_eq!(
            shape(&sel),
            vec![
                "default Go to session",
                "anotherfoobaz Open session",
                "work Open session",
                "Add a host… Add a host",
            ]
        );
        // a name typed: what it matches, then the making of it on every
        // host that has no session by that name, then the host row
        sel.filter = "another".into();
        assert_eq!(
            shape(&sel),
            vec![
                "anotherfoobaz Open session",
                "another Create on local",
                "another Create on devvm (sprite)",
                "Add a host… Add a host",
            ]
        );
        // a name a session already has on one host: only the other hosts
        // offer to make it
        sel.filter = "work".into();
        assert_eq!(shape(&sel), vec!["work Open session", "work Create on local", "Add a host… Add a host"]);
        // one closed lately is there to open, and is not offered twice
        let mut sel = picker();
        sel.closed = vec![SessionUrl::local("default"), SessionUrl::local("gone")];
        assert_eq!(shape(&sel).iter().filter(|r| r.starts_with("default ")).count(), 1);
        // one its host no longer has, the host having answered, was
        // ended: not there to open (only to make, with its name typed)
        assert!(!shape(&sel).contains(&"gone Open session".to_string()));
        // until the host answers, or when it cannot, it is as remembered
        let was = sel.sessions.get(&Host::local()).unwrap().sessions().to_vec();
        sel.sessions.insert(Host::local(), Loading::Seeded(was.clone()));
        assert!(shape(&sel).contains(&"gone Open session".to_string()));
        sel.sessions.insert(Host::local(), Loading::Failed(was, "no".into()));
        assert!(shape(&sel).contains(&"gone Open session".to_string()));
        // a name that is no label: said, and nothing is offered to make
        let mut sel = picker();
        sel.filter = "Not A Label".into();
        let rows = sel.rows();
        assert!(matches!(rows[0], Row::Note(_)), "{rows:?}");
        assert!(!rows.iter().any(|r| matches!(r, Row::Create(..))));
        // the cursor lands on the first row worth landing on, and a host
        // answering leaves it on the row it was on
        let mut sel = picker();
        sel.land_on_current();
        assert!(sel.rows()[sel.list.cursor].pickable());
        sel.list.cursor = sel.rows().iter().position(|r| matches!(r, Row::Open(u) if u.session == "work")).unwrap();
        sel.moved = true;
        let devvm = Host { provider: "sprite".into(), arg: "devvm".into() };
        sel.keeping(|s| {
            let si = |l: &str| SessionInfo { id: format!("id-{l}"), label: l.to_string() };
            s.sessions.insert(devvm, Loading::Ready(vec![si("a"), si("b"), si("work")]));
        });
        assert!(matches!(sel.rows()[sel.list.cursor], Row::Open(ref u) if u.session == "work"), "{:?}", sel.rows()[sel.list.cursor]);
        // renaming: the field is the new name, and the only row is it
        let mut sel = picker();
        sel.renaming = Some(SessionUrl::local("notes"));
        sel.filter = "scratch".into();
        assert_eq!(sel.rows(), vec![Row::Rename("scratch".into())]);
    }

    #[test]
    fn a_name_typed_is_matched_as_every_picker_matches_by_name_or_by_name_and_host_best_first() {
        let devvm = Host { provider: "sprite".into(), arg: "devvm".into() };
        let si = |l: &str| SessionInfo { id: format!("id-{l}"), label: l.to_string() };
        let found = |sel: &Selector| sel.rows().iter().filter(|r| matches!(r, Row::GoTo(..) | Row::Open(_))).map(|r| format!("{} {}{}", r.does(), r.title(), r.where_().map(|w| format!(" @{w}")).unwrap_or_default())).collect::<Vec<_>>();
        let mut sel = picker();
        // letters in order, not a run of them: `afb` is anotherfoobaz
        sel.filter = "afb".into();
        assert_eq!(found(&sel), ["open anotherfoobaz"]);
        // a session elsewhere by its host, or by some of each
        sel.filter = "devvm".into();
        assert_eq!(found(&sel), ["open work @devvm"]);
        sel.filter = "wk dev".into();
        assert_eq!(found(&sel), ["open work @devvm"]);
        // (one on this machine has no host to be found by)
        sel.filter = "local".into();
        assert_eq!(found(&sel), Vec::<String>::new());
        // best first, whatever it is: the whole of a name before a part
        // of one, though the part is a tab's and tabs are listed first
        let mut sel = picker();
        sel.tabs = vec![(crate::pool::TabId(1), SessionUrl::local("main-old")), (crate::pool::TabId(3), SessionUrl::local("api"))];
        sel.sessions.insert(Host::local(), Loading::Ready(vec![si("domain"), si("main"), si("main-old"), si("api")]));
        sel.sessions.insert(devvm, Loading::Ready(vec![si("api")]));
        sel.filter = "main".into();
        assert_eq!(found(&sel), ["open main", "go to main-old", "open domain"]);
        // at equal scores, one open here before one to open
        sel.filter = "api".into();
        assert_eq!(found(&sel), ["go to api", "open api @devvm"]);
        // and the making of one by the name typed is after what matches
        assert!(matches!(sel.rows().as_slice(), [Row::GoTo(..), Row::Open(_), Row::NewHost]), "{:?}", sel.rows());
        sel.filter = "mai".into();
        assert!(matches!(sel.rows().as_slice(), [Row::Open(_), Row::GoTo(..), Row::Open(_), Row::Create(..), Row::Create(..), Row::NewHost]), "{:?}", sel.rows());
        // nothing typed: as gathered -- the tabs, then what is there to open
        sel.filter = "".into();
        assert_eq!(found(&sel), ["go to main-old", "go to api", "open domain", "open main", "open api @devvm"]);
    }

    #[test]
    fn the_cursor_is_never_on_a_note_and_a_host_answering_keeps_its_row_in_view() {
        // a name that is no label: the note, then the host to add, which
        // is where the cursor is and stays
        let mut sel = picker();
        sel.filter = "Not A Label".into();
        sel.start();
        assert!(matches!(sel.rows().as_slice(), [Row::Note(_), Row::NewHost]));
        assert_eq!(sel.list.cursor, 1);
        sel.go(Move::Up);
        sel.go(Move::First);
        assert_eq!(sel.list.cursor, 1);
        // the cursor on the last session of many; the host answers with
        // more before it: the same row, still in view
        let mut sel = Selector::with(30);
        sel.go(Move::Last);
        sel.go(Move::Up);
        assert!(matches!(&sel.rows()[sel.list.cursor], Row::Open(u) if u.session == "s29") && sel.moved);
        sel.keeping(|s| {
            let more = (1..60).map(|i| SessionInfo { id: format!("id-{i}"), label: format!("s{i}") }).collect();
            s.sessions.insert(Host::local(), Loading::Ready(more));
        });
        assert!(matches!(&sel.rows()[sel.list.cursor], Row::Open(u) if u.session == "s29"));
        assert!(sel.list.view(60).contains(&sel.list.cursor), "{:?}", sel.list);
    }

    #[test]
    fn the_new_host_form_reads_its_fields() {
        // the new-host form
        let mut f = Connect { providers: vec!["ssh".into(), "sprite".into()], provider: 0, host: crate::field::LineEdit::new(), field: Field::Provider };
        assert!(f.host().is_none());
        f.host = "me@box".into();
        assert_eq!(f.host().unwrap(), Host { provider: "ssh".into(), arg: "me@box".into() });
        f.next_provider(1);
        assert_eq!(f.host().unwrap().provider, "sprite");
        assert_eq!(Host::of(&SessionUrl::parse("sprite://devvm/x").unwrap()).parts(), ("devvm".to_string(), "(sprite)".to_string()));
        assert_eq!(Host::local().parts(), ("local".to_string(), String::new()));
    }
}
