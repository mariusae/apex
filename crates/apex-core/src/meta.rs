//! What is said of a window's body by a key: its `Pane::meta`.
//!
//! A body has a few things said of it that are not its text or its
//! place -- what it is called, what kind of text it holds, whose it is
//! and what that tool wants kept with it. They were a field each. They
//! are one table, a value under a key, which anyone may write
//! (`WindowOp::Set`, `apex win set`) and read, which a rule may ask
//! about, and which is kept in a dump whole.
//!
//! The keys here are the ones apex reads. Any other is its writer's:
//! a tool's own are best written under its name (`pseudo.range`).

/// A name beside the path, drawn as a pill: a terminal's title, a
/// tool's window's, a conversation's.
pub const LABEL: &str = "label";
/// What kind of text the body holds, as a file's suffix says a file's
/// (`md`, `html`, `diff`): what a rule that asks for a kind of file
/// goes by where the name has no suffix to say it (`kind_of`).
pub const TYPE: &str = "type";
/// The tool that owns the body, by name (`WindowOp::Own`): kept when
/// its attachment goes, so the window waits for a tool of that name.
pub const TOOL: &str = "tool";
/// The owning tool's note on the window: what it needs to take the
/// window back, in its own words. Apex reads nothing in it.
pub const NOTE: &str = "note";
/// How the owning tool is started to serve the window again: a
/// command, as a rule's `start` is. A session made again from a dump
/// runs it for a window that waits, once each.
pub const START: &str = "start";
/// A diagnostic window, as an +Errors window is: made stashed, its
/// news said in toasts. Anything under it says so.
pub const DIAGNOSTIC: &str = "diagnostic";

/// What the body's input strip is for, when it is not a thing to be
/// sent: `filter` says its text is a query that narrows what the body
/// shows, typed and thrown away. Text in any other strip is the
/// user's, not yet sent (`Node::unsent_of`).
pub const INPUT: &str = "input";
/// `INPUT`'s value for a strip whose text is never sent.
pub const INPUT_FILTER: &str = "filter";

/// Is `key` one to be written: a word of letters, digits, `.`, `-` and
/// `_`, starting with a letter, no longer than 64.
pub fn valid_key(key: &str) -> bool {
    key.len() <= 64 && key.starts_with(|c: char| c.is_ascii_alphabetic()) && key.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// What kind of text is at `path` in a body that says `said` of its
/// type: what it says, else the path's suffix, in lower case; nothing
/// for a name with none.
pub fn kind_of(said: Option<&str>, path: &str) -> Option<String> {
    if let Some(t) = said.filter(|t| !t.is_empty()) {
        return Some(t.to_ascii_lowercase());
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').filter(|(stem, ext)| !stem.is_empty() && !ext.is_empty()).map(|(_, ext)| ext.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bodys_kind_is_what_it_says_and_else_its_names_suffix() {
        assert_eq!(kind_of(None, "/src/notes.md").as_deref(), Some("md"));
        assert_eq!(kind_of(Some("MD"), "/src/").as_deref(), Some("md"));
        assert_eq!(kind_of(Some("html"), "/src/notes.md").as_deref(), Some("html"));
        assert_eq!(kind_of(None, "/src/Makefile"), None);
        assert_eq!(kind_of(None, "/src/.profile"), None);
        assert_eq!(kind_of(None, "/a.b/"), None);
    }

    #[test]
    fn a_key_is_a_plain_word() {
        assert!(valid_key("type") && valid_key("pseudo.range") && valid_key("a-b_c9"));
        assert!(!valid_key("") && !valid_key("9a") && !valid_key("a b") && !valid_key("a=b") && !valid_key(&"k".repeat(65)));
    }
}
