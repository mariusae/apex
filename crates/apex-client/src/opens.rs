//! What the Mac hands the app to open. Apex is registered (mac/Info.plist)
//! for the `apex` scheme, and as one of the apps that can open text,
//! source and folders -- an alternate, never a file's default by its own
//! doing -- so an address pasted in a note or a chat comes back here, and
//! `open -a Apex path`, the Finder's Open With, a file dropped on the Dock
//! icon and a tool that runs `/usr/bin/open -a Apex path` all reach the
//! window. They come as URLs to the app's delegate (gpui's
//! `on_open_urls`: AppKit's `application:openURLs:`, files as `file://`),
//! at any time, the launch that they caused included:
//!
//! - an `apex://SESSION/…` address goes where B3 on it goes
//!   (INTERFACE.md §3): a jump here, or the switch to its session,
//!   attached first when it is known and not open;
//! - a file opens in the session shown, as B3 on its path would, and a
//!   folder as its directory window. A path is this Mac's: when the
//!   session shown is on another host, it is opened in the session on this
//!   Mac used most recently, which the window turns to; with none open,
//!   +Errors says why not.
//!
//! What arrives before the window has a session up waits (`Waiting`), and
//! is opened once it has.

use std::sync::Mutex;

use apex_core::{Loc, Pos};

/// What one URL handed to the app is.
#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// An address of apex's: the place it names.
    Address(Loc),
    /// A file on this Mac, by its path.
    File(String),
    /// A folder on this Mac: its path, ending in a slash, as a
    /// directory window is named.
    Dir(String),
    /// Nothing apex opens, and why.
    Not(String),
}

/// What `url` is; `is_dir` says whether a path on this Mac is a folder.
/// A URL comes percent-encoded, as the Finder and a browser write one.
pub fn what(url: &str, is_dir: impl Fn(&str) -> bool) -> What {
    if url.starts_with(apex_server::ADDRESS) {
        return match apex_server::address(&address_decoded(url)) {
            Some(loc) => What::Address(loc),
            None => What::Not(format!("{url}: not an address of a place in a session")),
        };
    }
    let plain = crate::web::percent_decode(url);
    let Some(rest) = plain.strip_prefix("file://") else { return What::Not(format!("{url}: not a file, a folder or an apex address")) };
    // file:///path and file://localhost/path: this Mac's; another host's
    // is not a path here
    let path = match rest.strip_prefix("localhost") {
        Some(p) if p.starts_with('/') => p,
        _ if rest.starts_with('/') => rest,
        _ => return What::Not(format!("{url}: a file on another machine")),
    };
    let bare = if path.len() > 1 { path.trim_end_matches('/') } else { path };
    if path.ends_with('/') || is_dir(bare) {
        What::Dir(format!("{}/", bare.trim_end_matches('/')))
    } else {
        What::File(bare.to_string())
    }
}

/// An address of apex's with its escapes taken off. `%` is its sigil
/// too -- `%12` is a window and `%editor` a face -- so not every `%`
/// and two hex digits is an escape here: a window's number where the
/// place starts is not one, and an escape is written in capitals
/// (`%20`, `%C3%A9`), as the Finder, a browser and every encoder write
/// them, which a face (`[a-z]...`) never is.
fn address_decoded(url: &str) -> String {
    let b = url.as_bytes();
    let place = url.strip_prefix(apex_server::ADDRESS).and_then(|r| r.find('/')).map_or(b.len(), |i| apex_server::ADDRESS.len() + i + 1);
    // the window the place starts with, `%N`, as far as its number goes
    let mut kept = place;
    if b.get(place) == Some(&b'%') {
        let digits = b[place + 1..].iter().take_while(|c| c.is_ascii_digit()).count();
        if digits > 0 && matches!(b.get(place + 1 + digits), None | Some(b'%') | Some(b':')) {
            kept = place + 1 + digits;
        }
    }
    let hex = |c: u8| (c.is_ascii_digit() || (b'A'..=b'F').contains(&c)).then(|| (c as char).to_digit(16).unwrap_or(0) as u8);
    let mut out = b[..kept].to_vec();
    let mut i = kept;
    while i < b.len() {
        match (b[i], b.get(i + 1).copied().and_then(hex), b.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(h), Some(l)) => {
                out.push(h << 4 | l);
                i += 3;
            }
            (c, _, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Where a thing to open goes.
#[derive(Clone, Debug, PartialEq)]
pub enum Route {
    /// To the place an address names, whichever session it is in.
    Address(Loc),
    /// Opened in the session shown.
    Here(Loc),
    /// A path, and the session shown is on another host: the window
    /// turns to the session on this Mac used last, and opens it there.
    Local(Loc),
    /// Not opened: said in +Errors.
    Refuse(String),
}

/// Where `what` goes: `local`, the session shown is on this Mac;
/// `other_local`, another session on this Mac is open in the app;
/// `host`, what the shown session's host is called.
pub fn route(what: What, local: bool, other_local: bool, host: &str) -> Route {
    let (path, said) = match what {
        What::Address(loc) => return Route::Address(loc),
        What::Not(why) => return Route::Refuse(format!("open {why}")),
        What::File(p) => (p.clone(), p),
        What::Dir(p) => (p.clone(), p),
    };
    let loc = Loc { session: None, name: path, pos: Pos::Keep };
    if local {
        Route::Here(loc)
    } else if other_local {
        Route::Local(loc)
    } else {
        Route::Refuse(format!("open {said}: a path on this Mac, and this session is on {host}; no session on this Mac is open to open it in"))
    }
}

/// What was handed over and has not been opened yet, in the order it
/// came: kept while the window has no session up.
#[derive(Default)]
pub struct Waiting(Vec<String>);

impl Waiting {
    pub fn push(&mut self, urls: impl IntoIterator<Item = String>) {
        self.0.extend(urls);
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// What is to be opened now: all of it once the session is `up`,
    /// nothing (and nothing lost) before.
    pub fn take(&mut self, up: bool) -> Vec<String> {
        if up {
            std::mem::take(&mut self.0)
        } else {
            Vec::new()
        }
    }
}

/// What the Mac has handed over that no window has taken yet: the
/// delegate is told with no window at hand, and at a launch before there
/// is one.
static ARRIVED: Mutex<Vec<String>> = Mutex::new(Vec::new());
static TELL: Mutex<Option<futures::channel::mpsc::UnboundedSender<()>>> = Mutex::new(None);

/// The Mac handed these over (the app's `on_open_urls`).
pub fn arrived(urls: Vec<String>) {
    crate::shell::log_line(&format!("asked to open {}", urls.join(" ")));
    ARRIVED.lock().unwrap().extend(urls);
    if let Some(tx) = TELL.lock().unwrap().as_ref() {
        let _ = tx.unbounded_send(());
    }
}

/// Told each time something arrives: the one listening has the window
/// drawn, which takes it (`taken`).
pub fn arrivals() -> futures::channel::mpsc::UnboundedReceiver<()> {
    let (tx, rx) = futures::channel::mpsc::unbounded();
    *TELL.lock().unwrap() = Some(tx);
    rx
}

/// What has arrived since the last call.
pub fn taken() -> Vec<String> {
    std::mem::take(&mut *ARRIVED.lock().unwrap())
}

impl crate::app::Acme {
    /// What the Mac handed over is opened, when this window has a
    /// session up; before that it waits. (Called as the window is drawn,
    /// which is where the window is at hand to switch sessions with.)
    pub fn open_arrived(&mut self, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        self.opens.push(taken());
        if self.opens.is_empty() {
            return;
        }
        let urls = self.opens.take(self.session_up());
        if urls.is_empty() {
            return;
        }
        let mut urls = urls.into_iter();
        while let Some(url) = urls.next() {
            let local = matches!(self.backend, crate::app::Backend::Local(_)) || self.url.is_local();
            // a session on this Mac to turn to: the one used last
            let other = crate::pool::Pool::by_recency(cx).into_iter().find(|id| *id != self.tab && crate::pool::Pool::url_of(cx, *id).is_some_and(|u| u.is_local()));
            match route(what(&url, |p| std::path::Path::new(p).is_dir()), local, other.is_some(), &self.url.arg) {
                Route::Address(loc) if self.node.elsewhere(&loc) => {
                    // another session: the window turns to it; the rest
                    // waits for it to be up, and is opened there
                    self.switch_for(loc, window, cx);
                    self.opens.push(urls);
                    break;
                }
                Route::Address(loc) => self.goto(Loc { session: None, ..loc }),
                Route::Here(loc) => self.goto(loc),
                Route::Local(loc) => {
                    let Some(id) = other else { continue };
                    self.switch_to(id, window, cx);
                    self.goto_once_up(loc);
                    self.opens.push(urls);
                    break;
                }
                Route::Refuse(why) => self.notice(&format!("{why}\n")),
            }
        }
        self.after();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(_: &str) -> bool {
        false
    }

    #[test]
    fn an_apex_address_is_the_place_it_names() {
        let s = |id: &str| Some(id.to_string());
        assert_eq!(what("apex://3f2a9c1e/src/main.rs:42", file), What::Address(Loc { session: s("3f2a9c1e"), name: "/src/main.rs".into(), pos: Pos::Line(42) }));
        assert_eq!(what("apex://3f2a9c1e/%7", file), What::Address(Loc { session: s("3f2a9c1e"), name: "%7".into(), pos: Pos::Keep }));
        // (a face's sigil is not an escape, and comes through as written)
        assert_eq!(what("apex://3f2a9c1e/%7%conversation:3,5", file), What::Address(Loc { session: s("3f2a9c1e"), name: "%7%conversation".into(), pos: Pos::Addr("3,5".into()) }));
        assert_eq!(what("apex://3f2a9c1e/%20%editor", file), What::Address(Loc { session: s("3f2a9c1e"), name: "%20%editor".into(), pos: Pos::Keep }));
        assert_eq!(what("apex://3f2a9c1e/a/my%20notes.md%preview:/caf%C3%A9%20au/", file), What::Address(Loc { session: s("3f2a9c1e"), name: "/a/my notes.md%preview".into(), pos: Pos::Addr("/café au/".into()) }));
        // the first form of a window's address
        assert_eq!(what("apex://3f2a9c1e/#7", file), What::Address(Loc { session: s("3f2a9c1e"), name: "%7".into(), pos: Pos::Keep }));
        // as a browser or a chat app hands it on, its spaces encoded
        assert_eq!(what("apex://3f2a9c1e/Users/me/my%20notes/a%20b.md:3", file), What::Address(Loc { session: s("3f2a9c1e"), name: "/Users/me/my notes/a b.md".into(), pos: Pos::Line(3) }));
        // one that names no place is said, not guessed at
        assert!(matches!(what("apex://3f2a9c1e", file), What::Not(_)));
        assert!(matches!(what("apex://", file), What::Not(_)));
    }

    #[test]
    fn a_file_url_is_a_path_on_this_mac() {
        assert_eq!(what("file:///Users/me/src/a.rs", file), What::File("/Users/me/src/a.rs".into()));
        assert_eq!(what("file://localhost/Users/me/src/a.rs", file), What::File("/Users/me/src/a.rs".into()));
        assert_eq!(what("file:///Users/me/my%20notes/caf%C3%A9.md", file), What::File("/Users/me/my notes/café.md".into()));
        // a folder: as the Finder writes one, with its slash, or as the
        // disk says it is; named as a directory window is
        assert_eq!(what("file:///Users/me/src/", file), What::Dir("/Users/me/src/".into()));
        assert_eq!(what("file:///Users/me/src", |p| p == "/Users/me/src"), What::Dir("/Users/me/src/".into()));
        assert_eq!(what("file:///", file), What::Dir("/".into()));
        // another machine's file, and what is neither
        assert!(matches!(what("file://fileserver/share/a.txt", file), What::Not(_)));
        assert!(matches!(what("https://example.com/", file), What::Not(_)));
    }

    #[test]
    fn a_path_opens_in_a_session_on_this_mac() {
        let loc = |name: &str| Loc { session: None, name: name.into(), pos: Pos::Keep };
        // the session shown is here: in it
        assert_eq!(route(What::File("/a/b.rs".into()), true, false, "local"), Route::Here(loc("/a/b.rs")));
        assert_eq!(route(What::Dir("/a/".into()), true, true, "local"), Route::Here(loc("/a/")));
        // it is on another host: in the one on this Mac used last
        assert_eq!(route(What::File("/a/b.rs".into()), false, true, "devvm"), Route::Local(loc("/a/b.rs")));
        // and with none open, said
        let Route::Refuse(why) = route(What::File("/a/b.rs".into()), false, false, "devvm") else { panic!() };
        assert!(why.starts_with("open /a/b.rs: ") && why.contains("on devvm"), "{why}");
    }

    #[test]
    fn an_address_goes_where_it_says_whatever_is_shown() {
        let loc = Loc { session: Some("3f2a9c1e".into()), name: "/a".into(), pos: Pos::Keep };
        for (local, other) in [(true, false), (false, false), (false, true)] {
            assert_eq!(route(What::Address(loc.clone()), local, other, "devvm"), Route::Address(loc.clone()));
        }
        assert_eq!(route(What::Not("x: no".into()), true, true, "local"), Route::Refuse("open x: no".into()));
    }

    #[test]
    fn what_arrives_before_a_session_is_up_waits_for_it() {
        let mut w = Waiting::default();
        w.push(["file:///a".to_string()]);
        w.push(["apex://3f2a9c1e/#7".to_string(), "file:///b".to_string()]);
        // not up: nothing taken, nothing lost
        assert!(w.take(false).is_empty());
        assert!(!w.is_empty());
        // up: all of it, in the order it came, once
        assert_eq!(w.take(true), vec!["file:///a", "apex://3f2a9c1e/#7", "file:///b"]);
        assert!(w.is_empty() && w.take(true).is_empty());
    }
}
