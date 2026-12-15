//! The keys apex binds, in one list (`KEYS`): each key, and what it
//! does. Most run a word: ⌘S is `Put` in the subject's window, as B2 on
//! the word there would be, and the list says so as data -- the key and
//! the word, which is a row of the table of apex's words
//! (`apex_core::words`). The rest are the app's own doings that are no
//! words (a picker, the sidebar, the text's size), and a few are not
//! bindings at all but heard where keys are typed (ctrl-tab, ⌃⌥), and
//! are here so that every key is in one place.
//!
//! From the list come gpui's bindings (`bindings`), the keys the menu
//! bar shows beside its items (an item and a key that do the same thing
//! are the same action, and gpui finds the key by it), and Help ▸ Keys'
//! window (`text`). The user's guide's table of keys is written by hand
//! from it, and a test holds the two together. A settings file that
//! rebinds keys would be this list read from a file; there is none yet.

use gpui::{Action, KeyBinding, MenuItem};

/// A word of apex's run by a key or a menu's item, in the subject's
/// window (`Acme::run_word`). `strip`: the word it is instead where an
/// input strip has the keys and something is typed in it (⌘↩: `View`,
/// or `Send`).
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = apex, no_json)]
pub struct Run {
    pub word: &'static str,
    pub strip: Option<&'static str>,
}

impl Run {
    pub fn word(word: &'static str) -> Run {
        Run { word, strip: None }
    }
}

/// Something a key does that is no word.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    OpenPath,
    SelectAll,
    FindNext,
    FindPrevious,
    Sidebar,
    Overview,
    Bigger,
    Smaller,
    ActualSize,
    FullScreen,
    MacFullScreen,
    Windows,
    GotoAll,
    Outline,
    Tag,
    Commands,
    NextNotification,
    NewSession,
    CloseSession,
    Reconnect,
    Settings,
    Profile,
    Hide,
    Quit,
}

impl Act {
    /// What it does, for the list of keys.
    pub fn says(self) -> &'static str {
        match self {
            Act::OpenPath => "Open a file or a folder of the session's directory, by name",
            Act::SelectAll => "Select all of what the keys are in",
            Act::FindNext => "Find the next of what was looked for",
            Act::FindPrevious => "Find the one before",
            Act::Sidebar => "Show or hide the sidebar",
            Act::Overview => "Show all the sessions",
            Act::Bigger => "The text bigger; over a page at an address, that page",
            Act::Smaller => "The text smaller; over a page at an address, that page",
            Act::ActualSize => "The text its own size again",
            Act::FullScreen => "Into apex's full screen, where the window is, or out of it",
            Act::MacFullScreen => "Into the Mac's full screen, a Space of its own (the green button), or out of it",
            Act::Windows => "The windows' menu: this session's windows, those closed lately, the other sessions",
            Act::GotoAll => "Go to a window of any session, by name",
            Act::Outline => "The window's outline, by its scrollbar, to filter and go to; again, away with it",
            Act::Tag => "The keys in the window's tag, at its end, and the pointer there",
            Act::Commands => "Run a command in the window, by name",
            Act::NextNotification => "Go to the next window that wants you",
            Act::NewSession => "Open a session, or make one",
            Act::CloseSession => "Close this session here; it stays on its host",
            Act::Reconnect => "Attach to the session again",
            Act::Settings => "Settings",
            Act::Profile => "The host's profile, the session's setup",
            Act::Hide => "Hide apex",
            Act::Quit => "Quit apex; the sessions stay on their hosts",
        }
    }

    /// The action it is.
    pub fn action(self) -> Box<dyn Action> {
        use crate::shell as s;
        match self {
            Act::OpenPath => Box::new(s::OpenPath),
            Act::SelectAll => Box::new(s::SelectAll),
            Act::FindNext => Box::new(s::FindNext),
            Act::FindPrevious => Box::new(s::FindPrevious),
            Act::Sidebar => Box::new(s::ToggleSidebar),
            Act::Overview => Box::new(s::ShowOverview),
            Act::Bigger => Box::new(s::FontBigger),
            Act::Smaller => Box::new(s::FontSmaller),
            Act::ActualSize => Box::new(s::FontActual),
            Act::FullScreen => Box::new(s::ToggleFullScreen),
            Act::MacFullScreen => Box::new(s::ToggleMacFullScreen),
            Act::Windows => Box::new(s::Windows),
            Act::GotoAll => Box::new(s::GotoAll),
            Act::Outline => Box::new(s::WholeOutline),
            Act::Tag => Box::new(s::FocusTag),
            Act::Commands => Box::new(s::Commands),
            Act::NextNotification => Box::new(s::NextNotification),
            Act::NewSession => Box::new(s::NewSession),
            Act::CloseSession => Box::new(s::CloseSession),
            Act::Reconnect => Box::new(s::Reconnect),
            Act::Settings => Box::new(s::Settings),
            Act::Profile => Box::new(s::Profile),
            Act::Hide => Box::new(s::HideApp),
            Act::Quit => Box::new(s::Quit),
        }
    }
}

/// What a key does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Does {
    /// It runs this word of apex's in the subject's window.
    Word(&'static str),
    /// It runs the first word; where an input strip has the keys and
    /// something is typed in it, the second.
    WordOr(&'static str, &'static str),
    /// Something of the app's that is no word.
    Act(Act),
    /// No binding: heard where keys are typed (`Acme::key_down`, the
    /// modifiers' own handler), and said here in words.
    Heard(&'static str),
}

/// A key: the keystrokes that are it, as gpui writes them (the first is
/// the one shown), and what it does.
pub struct Key {
    pub keys: &'static [&'static str],
    pub does: Does,
}

const fn key(keys: &'static [&'static str], does: Does) -> Key {
    Key { keys, does }
}

use Does::{Heard, Word, WordOr};

/// Every key, in the order the menu bar has them.
pub const KEYS: &[Key] = &[
    // the file's
    key(&["cmd-n"], Word("New")),
    key(&["cmd-alt-n"], Word("Newterm")),
    key(&["cmd-shift-n"], Word("Win")),
    key(&["cmd-o"], Does::Act(Act::OpenPath)),
    key(&["cmd-s"], Word("Put")),
    key(&["cmd-r"], Word("Get")),
    key(&["cmd-shift-t"], Word("Reopen")),
    key(&["cmd-w"], Word("Del")),
    // the text's
    key(&["cmd-z"], Word("Undo")),
    key(&["cmd-shift-z"], Word("Redo")),
    key(&["cmd-x"], Word("Cut")),
    key(&["cmd-c"], Word("Snarf")),
    key(&["cmd-shift-c"], Word("Addr")),
    key(&["cmd-v"], Word("Paste")),
    key(&["cmd-a"], Does::Act(Act::SelectAll)),
    key(&["cmd-f"], Word("Look")),
    key(&["cmd-g"], Does::Act(Act::FindNext)),
    key(&["cmd-shift-g"], Does::Act(Act::FindPrevious)),
    key(&["escape"], Heard("In a Look: done looking, the caret where it found; again, what was looked for emptied")),
    // how it is seen
    key(&["cmd-e"], Word("View")),
    key(&["cmd-enter"], WordOr("View", "Send")),
    key(&["ctrl-cmd-s"], Does::Act(Act::Sidebar)),
    key(&["cmd-shift-\\", "cmd-|", "cmd-'"], Does::Act(Act::Overview)),
    key(&["cmd-=", "cmd-+"], Does::Act(Act::Bigger)),
    key(&["cmd--"], Does::Act(Act::Smaller)),
    key(&["cmd-0"], Does::Act(Act::ActualSize)),
    // (apex's own under one key, close by: it is the one used; the
    // Mac's key is the Mac's)
    key(&["cmd-;"], Does::Act(Act::FullScreen)),
    key(&["cmd-ctrl-f"], Does::Act(Act::MacFullScreen)),
    // going
    key(&["cmd-shift-a"], Does::Act(Act::Windows)),
    key(&["cmd-shift-o"], Does::Act(Act::GotoAll)),
    key(&["cmd-k"], Does::Act(Act::Outline)),
    // (a browser's key for where an address is typed: a window's tag is
    // where its name is, and where a word is typed to be run)
    key(&["cmd-l"], Does::Act(Act::Tag)),
    key(&["cmd-p"], Does::Act(Act::Commands)),
    key(&["cmd-["], Word("Back")),
    key(&["cmd-]"], Word("Fwd")),
    key(&["ctrl--"], Heard("Back, as ⌘[: not in a terminal, whose shell has the key")),
    key(&["ctrl-shift--"], Heard("Forward, as ⌘]: not in a terminal")),
    key(&["cmd-alt-]"], Word("Next")),
    key(&["cmd-alt-["], Word("Prev")),
    key(&["cmd-alt-\\"], Word("Hits")),
    key(&["cmd-j"], Does::Act(Act::NextNotification)),
    // the session's
    key(&["cmd-t"], Does::Act(Act::NewSession)),
    key(&["cmd-shift-w"], Does::Act(Act::CloseSession)),
    key(&["cmd-shift-r"], Does::Act(Act::Reconnect)),
    key(&["ctrl-tab"], Heard("The session shown before this one; held, each before that in turn")),
    key(&["ctrl-shift-tab"], Heard("The same walk, the other way")),
    // the window's
    key(&["cmd-m"], Word("Stash")),
    key(&["ctrl-alt"], Heard("Held on a lens: what is under it, while it is held")),
    // in a text, in a terminal
    key(&["ctrl-f"], Heard("Complete the name of the file before the caret")),
    key(&["cmd-up"], Heard("In a terminal: the prompt before")),
    key(&["cmd-down"], Heard("In a terminal: the prompt after")),
    key(&["cmd-alt-c"], Heard("In a terminal: copy the last command's output")),
    // the app's (shifted, macOS hands over the <)
    key(&["cmd-,"], Does::Act(Act::Settings)),
    key(&["cmd-<", "cmd-shift-,"], Does::Act(Act::Profile)),
    key(&["cmd-h"], Does::Act(Act::Hide)),
    key(&["cmd-q"], Does::Act(Act::Quit)),
];

impl Key {
    /// The action the key is bound to, if it is a binding.
    pub fn action(&self) -> Option<Box<dyn Action>> {
        match self.does {
            Word(word) => Some(Box::new(Run::word(word))),
            WordOr(word, strip) => Some(Box::new(Run { word, strip: Some(strip) })),
            Does::Act(act) => Some(act.action()),
            Heard(_) => None,
        }
    }

    /// What it does, in a line: the word and what the word says, or what
    /// the doing says.
    pub fn says(&self) -> String {
        let said = |word: &str| apex_core::words::word_of(word).map(|w| w.says).unwrap_or_default();
        match self.does {
            Word(word) => format!("{word}: {}", said(word)),
            WordOr(word, strip) => format!("{word}: {}; in an input strip with something typed, {strip}", said(word)),
            Does::Act(act) => act.says().to_string(),
            Heard(says) => says.to_string(),
        }
    }
}

/// gpui's bindings: every key of the list that is one.
pub fn bindings(cx: &gpui::App) -> Vec<KeyBinding> {
    let mut out = Vec::new();
    for k in KEYS {
        for keys in k.keys {
            if let Some(action) = k.action() {
                out.push(KeyBinding::load(keys, action, None, false, None, cx).expect("a key of the list is a keystroke"));
            }
        }
    }
    out
}

/// A menu's item that runs a word: the key beside it is the one the
/// list binds to that word.
pub fn word_item(label: &str, word: &'static str) -> MenuItem {
    MenuItem::action(label.to_string(), Run::word(word))
}

/// A menu's item for something that is no word.
pub fn act_item(label: &str, act: Act) -> MenuItem {
    MenuItem::Action { name: label.to_string().into(), action: act.action(), os_action: None, checked: false, disabled: false }
}

/// A keystroke as apex's documents write it: `cmd-shift-p` is ⌘⇧P.
pub fn keycap(keys: &str) -> String {
    let mut parts: Vec<&str> = keys.split('-').collect();
    // (a key that is itself a minus: `cmd--`)
    let name = match parts.pop() {
        Some("") => {
            parts.pop();
            "-"
        }
        Some(name) => name,
        None => "",
    };
    let has = |m: &str| parts.contains(&m);
    let mut out = String::new();
    for (m, sign) in [("ctrl", "⌃"), ("alt", "⌥"), ("cmd", "⌘"), ("shift", "⇧")] {
        if has(m) || name == m {
            out.push_str(sign);
        }
    }
    out.push_str(&match name {
        "ctrl" | "alt" | "shift" | "cmd" => String::new(),
        "enter" => "↩".into(),
        "escape" => "esc".into(),
        "tab" => "Tab".into(),
        "up" => "↑".into(),
        "down" => "↓".into(),
        one => one.to_uppercase(),
    });
    out
}

/// Help ▸ Keys' window: every key and what it does, a line each, and
/// under them the words no key runs.
pub fn text() -> String {
    let mut out = String::from("The keys apex binds, and what each does. A key that runs a word runs it in the\nwindow the pointer is in, as B2 on the word there would.\n\n");
    for k in KEYS {
        let caps: Vec<String> = k.keys.iter().map(|keys| keycap(keys)).collect();
        out.push_str(&format!("{:<14}{}\n", caps.join(" "), k.says()));
    }
    out.push_str("\nThe words no key runs: typed and run with B2, or found with ⌘P.\n\n");
    let keyed = |name: &str| KEYS.iter().any(|k| matches!(k.does, Word(w) | WordOr(w, _) if w == name));
    for w in apex_core::words::WORDS.iter().filter(|w| w.own() && !keyed(w.name)) {
        out.push_str(&format!("{:<14}{}\n", w.name, apex_core::words::says(w)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_key_that_runs_a_word_names_a_row_of_the_table() {
        let mut words = 0;
        for k in KEYS {
            let named: Vec<&str> = match k.does {
                Word(w) => vec![w],
                WordOr(w, strip) => vec![w, strip],
                _ => vec![],
            };
            for w in &named {
                let row = apex_core::words::word_of(w).unwrap_or_else(|| panic!("{w}: no word of apex's"));
                assert!(row.own() && row.name == *w, "{w}");
            }
            words += usize::from(!named.is_empty());
            assert!(!k.says().is_empty() && !k.says().ends_with(": "), "{:?}", k.keys);
        }
        assert!(words >= 17, "{words}");
        // the keys the words are known by
        let of = |word: &'static str| KEYS.iter().find(|k| k.does == Word(word)).map(|k| keycap(k.keys[0])).unwrap_or_default();
        assert_eq!([of("Put"), of("Get"), of("Del"), of("Snarf"), of("Look"), of("Stash"), of("Reopen"), of("View"), of("Back")], ["⌘S", "⌘R", "⌘W", "⌘C", "⌘F", "⌘M", "⌘⇧T", "⌘E", "⌘["]);
        assert_eq!(of("Addr"), "⌘⇧C");
        // and those of two doings that are no words: the tag's, which
        // was full screen's, and full screen's now
        let by = |act: Act| KEYS.iter().find(|k| k.does == Does::Act(act)).map(|k| keycap(k.keys[0])).unwrap_or_default();
        assert_eq!([by(Act::Tag), by(Act::FullScreen), by(Act::MacFullScreen)], ["⌘L", "⌘;", "⌃⌘F"]);
    }

    #[test]
    fn a_keystroke_is_one_keys_and_every_binding_is_made() {
        let mut seen = HashSet::new();
        for k in KEYS {
            assert!(!k.keys.is_empty());
            for keys in k.keys {
                assert!(seen.insert(*keys), "{keys}: bound twice");
            }
        }
        // (a keystroke gpui cannot read fails here, not at launch: the
        // bindings themselves are made of the running app)
        let mut bound = 0;
        for k in KEYS.iter().filter(|k| k.action().is_some()) {
            for keys in k.keys {
                for stroke in keys.split_whitespace() {
                    assert!(gpui::Keystroke::parse(stroke).is_ok(), "{keys}: not a keystroke");
                }
                bound += 1;
            }
        }
        let heard: usize = KEYS.iter().filter(|k| matches!(k.does, Heard(_))).map(|k| k.keys.len()).sum();
        assert_eq!(bound, seen.len() - heard);
        // the keys that are gone stay gone
        for gone in ["cmd-shift-p", "cmd-shift-j", "cmd-1", "cmd-9", "cmd-shift-k", "cmd-shift-[", "cmd-shift-]"] {
            assert!(!seen.contains(gone), "{gone}");
        }
    }

    #[test]
    fn a_key_is_written_as_the_documents_write_it() {
        assert_eq!(["cmd-s", "cmd-shift-p", "cmd-alt-n", "ctrl-cmd-s", "cmd-enter", "cmd--", "cmd-shift-\\", "ctrl-tab", "ctrl-alt", "cmd-up", "cmd-<", "escape"].map(keycap), ["⌘S", "⌘⇧P", "⌥⌘N", "⌃⌘S", "⌘↩", "⌘-", "⌘⇧\\", "⌃Tab", "⌃⌥", "⌘↑", "⌘<", "esc"]);
    }

    #[test]
    fn the_list_of_keys_has_every_key_and_the_words_without_one() {
        let t = text();
        for k in KEYS {
            assert!(t.contains(&keycap(k.keys[0])), "{:?}", k.keys);
        }
        assert!(t.contains("⌘S            Put: Save this window's file"), "{t}");
        assert!(t.contains("⌘↩            View: ") && t.contains("with something typed, Send"));
        // a word with no key is under them, and one with a key is not there twice
        assert!(t.contains("\nEnd           End this session"));
        // (Addr has one: ⌘⇧C, copy with a shift)
        assert!(t.contains(&keycap("cmd-shift-c")) && t.contains("Addr: Copy a reference to what is selected here") && !t.contains("\nAddr          "), "{t}");
        assert!(!t.contains("\nPut           "));
    }

    #[test]
    fn the_users_guide_has_every_key_and_every_word() {
        // docs/userguide.html's tables of keys and of built-in commands
        // are written by hand from `KEYS` and from the table of apex's
        // words: this is what holds them to those
        let guide = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/userguide.html")).unwrap();
        let guide = guide.replace("&lt;", "<");
        for k in KEYS {
            for keys in k.keys.iter().take(1) {
                let cap = keycap(keys);
                assert!(guide.contains(&cap), "the guide has no {cap}");
            }
        }
        for w in apex_core::words::WORDS {
            assert!(guide.contains(&format!("<code>{}</code>", w.name)) || guide.contains(&format!("<td>{}", w.name)) || guide.contains(&format!(" {}</td>", w.name)) || guide.contains(&format!(" {} ", w.name)), "the guide has no {}", w.name);
        }
    }
}
