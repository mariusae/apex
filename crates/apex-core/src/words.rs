//! apex's own words, in one table: what each is called, what it does,
//! the other names people look for it by, whether it destroys something,
//! who performs it, where it applies, and the icon it draws as in a tag.
//! (MODEL.md, "Words that say what they are, once".)
//!
//! Everything that lists the words is this table read some way:
//! `plumb::BUILTINS` (the words the session performs), the command
//! palette's rows and what each says, the B4 menu of a window no tool
//! offers a verb in, the icons of a tag, the menu bar's items and the
//! keys beside them (the client's `shell::KEYS` names words, and each is
//! a row here).
//!
//! And everything that performs a word matches on the performer's own
//! list of them -- `LeaderWord` in `Node::builtin`, `ServerWord` in the
//! server's `perform`, `ClientWord` in the client's `execute_from` -- so
//! the compiler holds each match to its list (an arm for every word, and
//! no arm for anything else), and the tests here hold the lists to the
//! table: a word is a performer's if and only if its row says so.
//!
//! A tool's verbs are not here: they join through the rules that offer
//! them (`plumb::verbs_for`), and a rule says what it does
//! (`plumb::says`). The few verbs of the bundled tools that stand in
//! apex's own tags and menus have rows, so that they say more than a
//! rule can; they are `By::Tool`'s, and no list of apex's own has them.

/// Who performs a word.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum By {
    /// The node that leads the window, at once (`Node::builtin`).
    Leader,
    /// The server, which has the files and the processes
    /// (`Server::perform`).
    Server,
    /// The client, which has the Mac: its clipboard, its windows, its
    /// pages (`Acme::execute_from`).
    Client,
    /// A tool that claims the word where it applies, through a rule.
    Tool,
}

/// A kind of window, for a word that is for some and not for others.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Text: a file's, or a scratch window's.
    Text,
    /// A directory's listing.
    Dir,
    /// A terminal.
    Term,
    /// A page at an address.
    Web,
    /// A page drawn from a buffer: a preview, a diff.
    Page,
    /// A file shown as itself: a PDF, an image (`Buffer::bytes`).
    Media,
}

/// Where a word applies.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum On {
    /// Anywhere: in a window, a column's tag or the top row. It needs no
    /// window.
    Anywhere,
    /// In a window, of any kind.
    Window,
    /// In a window of one of these kinds.
    Kinds(&'static [Kind]),
}

/// One of apex's words.
#[derive(Clone, Copy, Debug)]
pub struct Word {
    pub name: &'static str,
    /// What it does, in a line.
    pub says: &'static str,
    /// The other names people look for it by.
    pub also: &'static [&'static str],
    /// What it destroys, if it destroys something: what is closed, ended
    /// or written over. Said after what it does wherever the word is
    /// offered, and a list never runs such a word by default.
    pub destroys: Option<&'static str>,
    /// Who has a hand in performing it; the first, where nothing else is
    /// said.
    pub by: &'static [By],
    pub on: On,
    /// The icon it draws as in a window's tag, by its name in the
    /// client's `icons::ICONS`.
    pub icon: Option<&'static str>,
    /// For a word that means different things by where it is run: each
    /// place, and what it does there.
    pub cases: &'static [(&'static str, &'static str)],
}

const fn word(name: &'static str, says: &'static str, also: &'static [&'static str], by: &'static [By], on: On) -> Word {
    Word { name, says, also, destroys: None, by, on, icon: None, cases: &[] }
}

impl Word {
    const fn destroys(mut self, what: &'static str) -> Word {
        self.destroys = Some(what);
        self
    }
    const fn icon(mut self) -> Word {
        self.icon = Some(self.name);
        self
    }
    const fn cases(mut self, cases: &'static [(&'static str, &'static str)]) -> Word {
        self.cases = cases;
        self
    }

    /// Whether `who` has a hand in it.
    pub const fn is_by(&self, who: By) -> bool {
        let mut i = 0;
        while i < self.by.len() {
            if self.by[i] as u8 == who as u8 {
                return true;
            }
            i += 1;
        }
        false
    }

    /// Whether the session performs it (the leader or the server): what
    /// `plumb::BUILTINS` lists.
    pub const fn sessions(&self) -> bool {
        self.is_by(By::Leader) || self.is_by(By::Server)
    }

    /// Whether it is apex's own, and not a tool's that is only described
    /// here.
    pub const fn own(&self) -> bool {
        self.sessions() || self.is_by(By::Client)
    }

    /// Whether it applies in a window of `kind`, or with no window
    /// (`None`).
    pub fn applies(&self, kind: Option<Kind>) -> bool {
        match (self.on, kind) {
            (On::Anywhere, _) | (On::Window, Some(_)) => true,
            (On::Kinds(ks), Some(k)) => ks.contains(&k),
            (_, None) => false,
        }
    }
}

use By::*;
use Kind::*;
use On::*;

/// Windows that hold text of the user's.
const TEXTS: On = Kinds(&[Text, Dir]);

/// The table. Its order is the order the words are listed in where
/// nothing ranks them: the file's, the text's, the windows', the
/// session's.
pub const WORDS: &[Word] = &[
    word("Put", "Save this window's file", &["save", "write"], &[Server], Kinds(&[Text])).icon(),
    word("Putall", "Save every changed file", &["save all", "write all"], &[Server], Anywhere),
    word("Get", "Read the file, or the folder, again from disk", &["reload", "revert", "refresh"], &[Server, Client], Kinds(&[Text, Dir, Web, Media]))
        .destroys("what was changed here and not saved")
        .icon()
        .cases(&[("in a page at an address", "Load the page again"), ("in a PDF or an image", "Read the file again")]),
    word("Undo", "Undo the last change", &[], &[Leader], Window).icon(),
    word("Redo", "Do again what was undone", &[], &[Leader], Window).icon(),
    word("Cut", "Cut the selection", &[], &[Leader, Client], Window),
    word("Snarf", "Copy the selection", &["copy"], &[Leader, Client], Window).icon().cases(&[("in a terminal", "Copy what is swept on its screen")]),
    word("Paste", "Paste over the selection", &[], &[Leader, Client], Window),
    word("Look", "Find the selection, or the word given", &["find", "search"], &[Leader], Window),
    word("Edit", "Run an Edit command", &["sam", "replace", "substitute"], &[Leader, Server], TEXTS),
    word("Send", "Send text on; what, and where to, is by where it is run", &["submit"], &[Leader, Server, Client, Tool], Window).icon().cases(&[
        ("in an input strip", "Send what is typed there to the window's tool"),
        ("in a window of text", "Append the selection, or else what was copied last, to the end of the text"),
        ("in a terminal", "Type the selection, or else what was copied last, to the program there"),
    ]),
    word("New", "A new window", &["create", "new file"], &[Leader, Server], Anywhere).cases(&[("with a name", "Open the file of that name, or a new window for it")]),
    word("Newcol", "A new column", &["split", "column"], &[Leader], Anywhere),
    word("Newterm", "A new terminal", &["shell", "terminal"], &[Server], Anywhere),
    word("Win", "A shell in a window of text, as acme's win", &["text shell"], &[Server], Anywhere),
    word("Zerox", "Another window on this text", &["duplicate", "clone"], &[Leader], Window),
    word("View", "Show this window another way, where a tool offers one", &["lens", "other view"], &[Leader, Tool], Window),
    word("Stash", "Put this window in the stash, out of the tiling", &["hide", "put away", "shelve"], &[Leader], Window),
    word("Del", "Close this window", &["close"], &[Leader], Window).destroys("the window (⌘⇧T opens it again)").icon().cases(&[("in a lens", "Take the lens away; the window stays, showing what was under it")]),
    word("Delete", "Close this window, changed or not", &["force close"], &[Leader], Window).destroys("the window, and what was not saved in it"),
    word("Delcol", "Close this column and its windows", &["close column"], &[Leader], Anywhere).destroys("the column's windows"),
    word("Sort", "Sort the column's windows by name", &[], &[Leader], Anywhere),
    word("Back", "Go back to where the last jump left from", &["previous", "return"], &[Leader, Client], Anywhere).icon().cases(&[("in a page at an address", "Back in the page's own history")]),
    word("Fwd", "Go forward again after going back", &["forward"], &[Leader, Client], Anywhere).icon().cases(&[("in a page at an address", "Forward in the page's own history")]),
    word("Next", "Go to the next hit of the current list: grep's lines, a compiler's errors, a language server's references", &["next result", "next match", "next error", "next reference"], &[Client], Anywhere)
        .cases(&[("in a diff", "To the next change")]),
    word("Prev", "Go to the hit before, in the current list", &["previous result", "previous match", "previous error", "last result"], &[Client], Anywhere)
        .cases(&[("in a diff", "To the change before")]),
    word("Hits", "Go to the current list of hits, at the one last gone to", &["hit list", "results", "matches", "references", "quickfix"], &[Client], Anywhere),
    word("Addr", "Copy a reference to what is selected here, as Edit =@ prints it", &["address", "reference", "link", "copy link", "copy as pathname", "point at"], &[Client], Window),
    word("Wide", "Set this document's text as wide as its window, or to its measure again", &["full width", "narrow", "measure", "line length", "reading width"], &[Client], Kinds(&[Text])),
    word("Reopen", "Open again the window closed last", &["undo close", "restore", "recently closed"], &[Client], Anywhere),
    word("Open", "Open this page in the Mac's browser", &["browser", "safari", "open in browser", "external", "open with"], &[Client], Kinds(&[Web, Media]))
        .cases(&[("in a PDF, an image or another file shown as itself", "Open the file in the app the Mac opens it with")]),
    word("Inspect", "Open the Web Inspector on this page", &["devtools", "developer tools", "web inspector", "console", "debug"], &[Client], Kinds(&[Web, Page])),
    word("Font", "Switch between the proportional and fixed faces", &["monospace"], &[Leader], TEXTS),
    word("Indent", "Autoindent on or off", &["autoindent"], &[Leader], TEXTS),
    word("Tab", "The tab's width", &["tab width"], &[Leader], TEXTS),
    word("ID", "Say this window's number", &["window id"], &[Leader], Window),
    word("Kill", "Stop a running command, by its name", &["stop", "cancel"], &[Server], Anywhere).destroys("the command running"),
    word("Seen", "Mark all seen: what is done or failed, in every session", &["mark all seen", "mark all read", "read", "dismiss"], &[Client], Anywhere),
    word("Dump", "Write the session's layout to a file", &[], &[Server], Anywhere),
    word("Load", "Read a session's layout from a file, into a session of its own", &[], &[Server], Anywhere),
    word("Exit", "Close apex's window; the session stays on its host", &["quit"], &[Leader], Anywhere).destroys("the window apex is in"),
    word("End", "End this session on its host: its windows close, its commands stop", &["end session", "terminate"], &[Client], Anywhere).destroys("the session"),
    // the bundled tools' verbs that stand in apex's own tags and menus:
    // offered by their rules, described here
    word("Web", "A page at the address given, or selected", &["browse", "url"], &[Tool], Anywhere),
    word("Outline", "This window's outline, beside it", &["contents", "symbols"], &[Tool], Window),
    word("Preview", "This file drawn as a page", &["render", "markdown"], &[Tool], Kinds(&[Text])),
    word("Newweb", "A page at the address given, in a window of its own", &["new page"], &[Tool], Anywhere),
    word("Clear", "Drop the terminal's scrollback; the screen stays", &["clear scrollback"], &[Tool], Kinds(&[Term])),
    word("Snarfout", "Copy the last command's output", &["copy output"], &[Tool], Kinds(&[Term, Text])),
    word("Snarfcmd", "Copy the command the pointer is in, and its output", &["copy command"], &[Tool], Kinds(&[Term, Text])),
];

/// The row of `command`'s first word (`Edit ,d` is `Edit`), if it is one
/// of the table's.
pub fn word_of(command: &str) -> Option<&'static Word> {
    let name = command.split_whitespace().next()?;
    WORDS.iter().find(|w| w.name == name)
}

/// What a word says it does, for a list or a hint: what it does, and
/// after it what it destroys.
pub fn says(w: &Word) -> String {
    match w.destroys {
        Some(what) => format!("{} · destroys {what}", w.says),
        None => w.says.to_string(),
    }
}

const fn count_sessions() -> usize {
    let (mut i, mut n) = (0, 0);
    while i < WORDS.len() {
        if WORDS[i].sessions() {
            n += 1;
        }
        i += 1;
    }
    n
}

const SESSIONS: [&str; count_sessions()] = {
    let mut out = [""; count_sessions()];
    let (mut i, mut n) = (0, 0);
    while i < WORDS.len() {
        if WORDS[i].sessions() {
            out[n] = WORDS[i].name;
            n += 1;
        }
        i += 1;
    }
    out
};

/// The words the session performs itself, the leader's and the
/// server's: the table's rows that are theirs (`plumb::BUILTINS`).
pub const BUILTINS: &[&str] = &SESSIONS;

/// A performer's words as a type, so that the `match` that performs them
/// is held to the list by the compiler.
macro_rules! performs {
    ($(#[$doc:meta])* $name:ident: $($word:ident)*) => {
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum $name {
            $($word),*
        }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$word),*];

            /// The word as it is written.
            pub fn name(self) -> &'static str {
                match self {
                    $($name::$word => stringify!($word)),*
                }
            }

            /// The word `word` is, if it is one of these.
            pub fn of(word: &str) -> Option<$name> {
                Self::ALL.iter().copied().find(|w| w.name() == word)
            }
        }
    };
}

performs! {
    /// The words the leader performs (`Node::builtin`).
    LeaderWord: Cut Paste Snarf Undo Redo Look Edit New Newcol Delcol Del Delete Zerox Stash Font Sort Exit Tab Indent ID Send View Back Fwd
}

performs! {
    /// The words the server performs (`Server::perform`). `Edit`, `New`
    /// and `Send` are the leader's too: an Edit with file or shell
    /// commands, a New with a name and a terminal's Send are the
    /// server's.
    ServerWord: Edit Put Putall Get New Newterm Win Kill Dump Load Send
}

performs! {
    /// The words the client has a hand in (`Acme::execute_from`): its
    /// own, a page's and a terminal's, and those that go by the Mac's
    /// clipboard.
    ClientWord: End Addr Wide Reopen Seen Send Open Inspect Back Fwd Get Snarf Cut Paste Next Prev Hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn rows_by(who: By) -> BTreeSet<&'static str> {
        WORDS.iter().filter(|w| w.is_by(who)).map(|w| w.name).collect()
    }

    #[test]
    fn a_word_is_a_performers_if_and_only_if_its_row_says_so() {
        // (each performer's `match` is over its list, and the compiler
        // holds it there: these hold the lists to the table)
        assert_eq!(LeaderWord::ALL.iter().map(|w| w.name()).collect::<BTreeSet<_>>(), rows_by(By::Leader));
        assert_eq!(ServerWord::ALL.iter().map(|w| w.name()).collect::<BTreeSet<_>>(), rows_by(By::Server));
        assert_eq!(ClientWord::ALL.iter().map(|w| w.name()).collect::<BTreeSet<_>>(), rows_by(By::Client));
        for w in LeaderWord::ALL {
            assert_eq!(LeaderWord::of(w.name()), Some(*w));
        }
        assert_eq!((LeaderWord::of("Put"), ServerWord::of("Put"), ClientWord::of("make")), (None, Some(ServerWord::Put), None));
        // someone performs every word
        for w in WORDS {
            assert!(!w.by.is_empty(), "{}", w.name);
        }
    }

    #[test]
    fn every_word_says_what_it_does_and_no_two_share_a_name() {
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for w in WORDS {
            assert!(w.says.len() > 8 && w.says.chars().next().is_some_and(char::is_uppercase), "{}: {:?}", w.name, w.says);
            assert!(!w.says.ends_with('.'), "{}", w.name);
            // a name or another name is one word's alone, case aside: what
            // is typed for one finds one
            for n in std::iter::once(&w.name).chain(w.also) {
                assert!(seen.insert(n.to_lowercase()), "{n}: twice (at {})", w.name);
            }
            for (at, says) in w.cases {
                assert!(!at.is_empty() && !says.is_empty(), "{}", w.name);
            }
            if let Some(what) = w.destroys {
                assert!(!what.is_empty(), "{}", w.name);
            }
        }
    }

    #[test]
    fn the_sessions_builtins_are_the_tables_rows_that_are_the_leaders_or_the_servers() {
        let own: Vec<&str> = WORDS.iter().filter(|w| w.sessions()).map(|w| w.name).collect();
        assert_eq!(BUILTINS, &own[..]);
        // the client's own are not the session's, nor a tool's verb
        for not in ["End", "Addr", "Wide", "Reopen", "Seen", "Open", "Inspect", "Web", "Snarfout"] {
            assert!(!BUILTINS.contains(&not), "{not}");
            assert!(word_of(not).is_some(), "{not}");
        }
        for is in ["Put", "Del", "Send", "Back", "Fwd", "New", "Edit", "View"] {
            assert!(BUILTINS.contains(&is), "{is}");
        }
        assert!(word_of("End").unwrap().own() && !word_of("Web").unwrap().own());
    }

    #[test]
    fn what_destroys_says_so_and_send_says_each_of_its_three() {
        let destroys: Vec<&str> = WORDS.iter().filter(|w| w.destroys.is_some()).map(|w| w.name).collect();
        assert_eq!(destroys, ["Get", "Del", "Delete", "Delcol", "Kill", "Exit", "End"]);
        assert!(says(word_of("Del").unwrap()).contains("destroys the window"));
        assert_eq!(says(word_of("Put").unwrap()), "Save this window's file");
        let send = word_of("Send").unwrap();
        assert_eq!(send.cases.iter().map(|c| c.0).collect::<Vec<_>>(), ["in an input strip", "in a window of text", "in a terminal"]);
        // by its first word
        assert_eq!(word_of("Edit ,d").map(|w| w.name), Some("Edit"));
        assert!(word_of("make test").is_none() && word_of("").is_none());
    }

    #[test]
    fn a_word_applies_where_its_row_says() {
        let on = |name: &str, k: Option<Kind>| word_of(name).unwrap().applies(k);
        assert!(on("New", None) && on("New", Some(Kind::Term)));
        assert!(on("Del", Some(Kind::Web)) && !on("Del", None));
        assert!(on("Put", Some(Kind::Text)) && !on("Put", Some(Kind::Term)) && !on("Put", None));
        assert!(on("Open", Some(Kind::Web)) && !on("Open", Some(Kind::Page)) && on("Inspect", Some(Kind::Page)));
    }
}
