//! Plumbing rules: what they match, and how their templates expand.
//! The table itself lives in the metalog (`Meta::rules`); the server
//! walks it in priority order for a plumb or a verb, and the leader reads
//! it for the verbs a window's tag shows.

use crate::ids::FaceRef;
use std::collections::BTreeMap;

use crate::entry::{PlumbRule, WinKind};
use crate::ids::{AttachmentId, RuleId};
use crate::state::Rule;

/// What a rule's templates can name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bindings {
    /// `$0`..`$9`: the text match and its groups.
    pub groups: Vec<String>,
    pub file: String,
    pub dir: String,
    pub win: String,
    pub line: String,
    pub sel: String,
}

/// Expand `$0`..`$9`, `$file`, `$dir`, `$win`, `$line`, `$sel`; `$$` is
/// a dollar. Anything else after `$` is left as it is.
pub fn expand(template: &str, b: &Bindings) -> String {
    let mut out = String::with_capacity(template.len());
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '$' {
            out.push(c);
            continue;
        }
        match chars.peek().copied() {
            Some('$') => {
                chars.next();
                out.push('$');
            }
            Some(d) if d.is_ascii_digit() => {
                chars.next();
                let i = d as usize - '0' as usize;
                out.push_str(b.groups.get(i).map(String::as_str).unwrap_or(""));
            }
            Some(a) if a.is_ascii_alphabetic() => {
                let mut name = String::new();
                while let Some(&n) = chars.peek() {
                    if n.is_ascii_alphanumeric() || n == '_' {
                        name.push(n);
                        chars.next();
                    } else {
                        break;
                    }
                }
                match name.as_str() {
                    "file" => out.push_str(&b.file),
                    "dir" => out.push_str(&b.dir),
                    "win" => out.push_str(&b.win),
                    "line" => out.push_str(&b.line),
                    "sel" => out.push_str(&b.sel),
                    _ => {
                        out.push('$');
                        out.push_str(&name);
                    }
                }
            }
            _ => out.push('$'),
        }
    }
    out
}

/// A compiled regexp, anchored to the whole text as plan 9's `matches`
/// is; a bad pattern matches nothing.
fn whole(re: &str) -> Option<regex::Regex> {
    regex::Regex::new(&format!("^(?:{re})$")).ok()
}

/// What a window says of itself (`Pane::meta`), as a rule asks it;
/// nothing, of no window or one that says nothing.
#[derive(Clone, Copy, Default)]
pub struct Said<'a>(pub Option<&'a std::collections::BTreeMap<String, String>>);

impl<'a> Said<'a> {
    pub fn none() -> Said<'static> {
        Said(None)
    }
    pub fn get(&self, key: &str) -> Option<&'a str> {
        self.0?.get(key).map(String::as_str)
    }
}

impl PlumbRule {
    /// Does this rule apply to a window of this name and kind (the parts
    /// of the predicate that do not need the text)?
    /// Whether the rule is about this window: its id, its kind, its
    /// name, and the tool that owns it (`Node::window_owner`, `None`
    /// when no tool does).
    pub fn applies_to(&self, name: &str, kind: WinKind, w: Option<FaceRef>, said: Said) -> bool {
        let owner = said.get(crate::meta::TOOL);
        // a rule for one window is for one body of it: the window's own,
        // or a face (a word in a conversation is not one in the terminal
        // under it)
        if let Some(id) = self.win {
            if w != Some(id) {
                return false;
            }
        }
        if let Some(o) = &self.owner {
            // a window no tool owns is owned by nobody, and its name is
            // the empty one: `-owner=''` is what says a rule is about
            // real files and not a tool's windows
            match whole(o) {
                Some(re) if re.is_match(owner.unwrap_or("")) => {}
                _ => return false,
            }
        }
        for (key, re) in &self.says {
            let value = if key == crate::meta::TYPE { crate::meta::kind_of(said.get(key), name) } else { said.get(key).map(String::from) };
            match whole(re) {
                Some(re) if re.is_match(value.as_deref().unwrap_or("")) => {}
                _ => return false,
            }
        }
        if let Some(k) = self.kind {
            if k != kind {
                return false;
            }
        }
        if let Some(f) = &self.file {
            match regex::Regex::new(f) {
                Ok(re) => {
                    if !re.is_match(name) {
                        return false;
                    }
                }
                Err(_) => return false,
            }
        }
        true
    }

    /// Match the text: the groups it binds, or `None`. A rule with no
    /// text predicate matches any text and binds it as `$0`.
    pub fn match_text(&self, text: &str) -> Option<Vec<String>> {
        match &self.text {
            None => Some(vec![text.to_string()]),
            Some(re) => {
                let re = whole(re)?;
                let caps = re.captures(text)?;
                Some((0..caps.len().min(10)).map(|i| caps.get(i).map(|m| m.as_str().to_string()).unwrap_or_default()).collect())
            }
        }
    }

    /// The pattern is a valid regexp (checked when a rule is added).
    pub fn check(&self) -> Result<(), String> {
        for (what, re) in [("--text", &self.text), ("--file", &self.file)] {
            if let Some(re) = re {
                regex::Regex::new(re).map_err(|e| format!("{what} {re:?}: {e}"))?;
            }
        }
        if self.verb.is_empty() || self.verb.contains(char::is_whitespace) {
            return Err(format!("bad verb {:?}", self.verb));
        }
        // a rule for a word apex knows would never be reached unless it
        // says where it applies: refuse it rather than install a rule
        // that quietly never fires
        if is_builtin(&self.verb) && self.win.is_none() && self.file.is_none() && self.kind.is_none() {
            return Err(format!("{}: a rule for a word apex knows must say where it applies (-win, -file or -kind)", self.verb));
        }
        if self.start.is_some() && !matches!(self.action, crate::entry::RuleAction::Tool(_)) {
            return Err("-start is for a -tool rule: how to start that tool".into());
        }
        Ok(())
    }
}

/// A shell word: quoted when it needs to be.
fn word(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:=+@%".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

impl PlumbRule {
    /// The rule as the `apex plumb rule add` flags that make it.
    pub fn to_flags(&self) -> String {
        let mut out = Vec::new();
        if self.verb != "plumb" {
            out.push(format!("-verb={}", word(&self.verb)));
        }
        if let Some(o) = &self.owner {
            out.push(format!("-owner={}", word(o)));
        }
        for (k, re) in &self.says {
            out.push(format!("-says={}", word(&format!("{k}={re}"))));
        }
        if self.unlisted {
            out.push("-unlisted".to_string());
        }
        if let Some(t) = &self.text {
            out.push(format!("-text={}", word(t)));
        }
        if let Some(f) = &self.file {
            out.push(format!("-file={}", word(f)));
        }
        if let Some(k) = self.kind {
            out.push(format!("-kind={}", k.name()));
        }
        if let Some(w) = self.win {
            out.push(format!("-win={}", w.window.0));
            if let Some(f) = w.face {
                out.push(format!("-face={}", f.0));
            }
        }
        if let Some(t) = &self.isfile {
            out.push(format!("-isfile={}", word(t)));
        }
        if let Some(t) = &self.isdir {
            out.push(format!("-isdir={}", word(t)));
        }
        match &self.action {
            crate::entry::RuleAction::Edit(t) => out.push(format!("-edit={}", word(t))),
            crate::entry::RuleAction::Run(t) => out.push(format!("-run={}", word(t))),
            crate::entry::RuleAction::Client { verb, args } => out.push(format!("-client={} -args={}", word(verb), word(args))),
            crate::entry::RuleAction::Tool(t) => out.push(format!("-tool={}", word(t))),
        }
        if let Some(s) = &self.start {
            out.push(format!("-start={}", word(s)));
        }
        if let Some(to) = self.to {
            out.push(format!("-to={}", match to {
                crate::entry::RunTo::Errors => "errors",
                crate::entry::RunTo::Window => "window",
            }));
        }
        out.join(" ")
    }
}

/// The rules in the order the server tries them: priority high to low,
/// then by id (the order they were installed).
pub fn ordered(rules: &BTreeMap<RuleId, Rule>) -> Vec<(RuleId, &Rule)> {
    let mut v: Vec<(RuleId, &Rule)> = rules.iter().map(|(id, r)| (*id, r)).collect();
    v.sort_by(|a, b| b.1.priority.cmp(&a.1.priority).then(a.0.cmp(&b.0)));
    v
}

/// B3's verb: the walk asks who wants a piece of text, rather than who
/// runs a word.
pub const PLUMB: &str = "plumb";

/// The verb that takes every B2 command in a window that nothing else
/// took (no builtin, no verb rule): win's, so that B2 on an old command
/// line types it to the shell. Never a word in the menu.
pub const EXEC: &str = "exec";

/// The words the session performs itself: the leader's built-ins and the
/// server's, which are the rows of the table of apex's words that are
/// theirs (`words::WORDS`). A rule bound to a window may take one of
/// these for that window (§6.2); everything else about them is apex's.
pub use crate::words::BUILTINS;

/// Does apex have a meaning of its own for this word?
pub fn is_builtin(word: &str) -> bool {
    BUILTINS.contains(&word)
}

/// Whether a rule claims `verb` in this window. A claim must say which
/// windows it is about -- a window of its own (`-win`), a name (`-file`)
/// or a kind -- because a claim on a word apex has its own meaning for
/// is a claim to be that meaning, and a rule that says nothing about
/// where it applies would be making it everywhere.
pub fn claims_verb(rules: &BTreeMap<RuleId, Rule>, verb: &str, name: &str, kind: WinKind, w: FaceRef, said: Said) -> bool {
    rules.values().any(|r| {
        let scoped = r.rule.win.is_some() || r.rule.file.is_some() || r.rule.kind.is_some() || r.rule.owner.is_some() || !r.rule.says.is_empty();
        r.rule.verb == verb && scoped && r.rule.applies_to(name, kind, Some(w), said)
    })
}

pub fn offers_verb(rules: &BTreeMap<RuleId, Rule>, verb: &str, name: &str, kind: WinKind, w: Option<FaceRef>, said: Said) -> bool {
    rules
        .values()
        .any(|r| r.rule.verb == verb && r.rule.applies_to(name, kind, w, said))
}

/// The verbs a window shows in its tools menu: every rule that applies
/// to it and answers something other than `plumb`, once each, in order.
/// An `unlisted` rule is left out, and so is `exec`, which is every
/// word and so no word.
pub fn verbs_for(rules: &BTreeMap<RuleId, Rule>, name: &str, kind: WinKind, w: Option<FaceRef>, said: Said) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (_, r) in ordered(rules) {
        if r.rule.verb != "plumb" && r.rule.verb != EXEC && !r.rule.unlisted && r.rule.applies_to(name, kind, w, said) && !out.contains(&r.rule.verb) {
            out.push(r.rule.verb.clone());
        }
    }
    out
}

/// What a rule's verb does, as far as its rule says: who answers it, or
/// what it runs. A tool's verb has no line of its own to say what it is
/// for (the table of apex's words has one for the bundled tools' few:
/// `words::WORDS`), so a list that offers it says this.
pub fn says(rule: &PlumbRule) -> String {
    match &rule.action {
        crate::entry::RuleAction::Tool(tool) => format!("the {tool} tool's"),
        crate::entry::RuleAction::Run(command) => format!("runs {command}"),
        crate::entry::RuleAction::Edit(path) => format!("opens {path}"),
        crate::entry::RuleAction::Client { verb, .. } => format!("apex's own: {verb}"),
    }
}

/// The rule that offers `verb` in a window: the first that applies, in
/// the order the server tries them.
pub fn rule_of<'a>(rules: &'a BTreeMap<RuleId, Rule>, verb: &str, name: &str, kind: WinKind, w: Option<FaceRef>, said: Said) -> Option<&'a PlumbRule> {
    ordered(rules).into_iter().map(|(_, r)| &r.rule).find(|r| r.verb == verb && r.applies_to(name, kind, w, said))
}

/// The words a window's tag always has after apex's own: every `tag`
/// rule that applies to it, once each, in order.
pub fn tag_words(rules: &BTreeMap<RuleId, Rule>, name: &str, kind: WinKind, w: Option<FaceRef>, said: Said) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (_, r) in ordered(rules) {
        if r.rule.tag && r.rule.verb != "plumb" && r.rule.verb != EXEC && r.rule.applies_to(name, kind, w, said) && !out.contains(&r.rule.verb) {
            out.push(r.rule.verb.clone());
        }
    }
    out
}

/// The lenses a window has, on it or not: each rule with one
/// (`PlumbRule::lens`) that applies to it, once each, in order -- the
/// lens's name, and the verb that puts it on.
pub fn lenses_for(rules: &BTreeMap<RuleId, Rule>, name: &str, kind: WinKind, w: Option<FaceRef>, said: Said) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (_, r) in ordered(rules) {
        let Some(lens) = r.rule.lens.as_ref().filter(|l| !l.is_empty()) else { continue };
        if r.rule.verb != "plumb" && r.rule.verb != EXEC && r.rule.applies_to(name, kind, w, said) && !out.iter().any(|(l, _)| l == lens) {
            out.push((lens.clone(), r.rule.verb.clone()));
        }
    }
    out
}

/// The rules an attachment installed (to remove when it goes).
pub fn owned_by(rules: &BTreeMap<RuleId, Rule>, a: AttachmentId) -> Vec<RuleId> {
    rules.iter().filter(|(_, r)| r.attachment == a).map(|(id, _)| *id).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::RuleAction;

    fn rule(text: Option<&str>, file: Option<&str>) -> PlumbRule {
        PlumbRule { start: None, lens: None, verb: "plumb".into(), owner: None, says: Vec::new(), unlisted: false, tag: false, text: text.map(String::from), file: file.map(String::from), kind: None, isfile: None, isdir: None, action: RuleAction::Edit("$0".into()), win: None, to: None }
    }

    #[test]
    fn a_window_has_the_lenses_its_rules_say_once_each_with_the_verb_that_puts_each_on() {
        let lens = |verb: &str, name: Option<&str>, file: &str| PlumbRule { verb: verb.into(), lens: name.map(String::from), action: RuleAction::Tool("t".into()), ..rule(None, Some(file)) };
        let rules: BTreeMap<RuleId, Rule> = [lens("View", Some("preview"), r"\.md$"), lens("Outline", Some("outline"), ""), lens("Again", Some("preview"), ""), lens("Shout", None, ""), lens("plumb", Some("never"), "")]
            .into_iter()
            .enumerate()
            .map(|(i, rule)| (RuleId(i as u64 + 1), Rule { attachment: crate::SERVER, priority: 0, rule }))
            .collect();
        let of = |name: &str| lenses_for(&rules, name, WinKind::File, None, Said::none());
        // every rule with a lens that applies, a lens once (the first
        // rule's verb), and no lens of B3's
        let md: std::collections::BTreeSet<_> = of("/a/notes.md").into_iter().collect();
        assert_eq!(md.len(), 2);
        assert!(md.iter().any(|(l, _)| l == "outline") && md.iter().any(|(l, v)| l == "preview" && (v == "View" || v == "Again")), "{md:?}");
        assert!(!of("/a/main.rs").iter().any(|(_, v)| v == "View"));
    }

    #[test]
    fn templates_expand() {
        let b = Bindings { groups: vec!["a.go:12".into(), "a.go".into(), "12".into()], file: "/x/y.md".into(), dir: "/x".into(), win: "3".into(), line: "".into(), sel: "s".into() };
        assert_eq!(expand("$1:$2 in $dir ($file) $$ $sel $win $nope", &b), "a.go:12 in /x (/x/y.md) $ s 3 $nope");
    }

    #[test]
    fn text_matches_whole_and_binds_groups() {
        let r = rule(Some(r"([^:\s]+):(\d+)"), None);
        assert_eq!(r.match_text("main.go:12").unwrap(), vec!["main.go:12", "main.go", "12"]);
        assert!(r.match_text("main.go:12 extra").is_none());
        assert_eq!(rule(None, None).match_text("anything").unwrap(), vec!["anything"]);
        assert!(rule(Some("("), None).match_text("x").is_none());
    }

    #[test]
    fn a_rule_says_who_answers_its_verb_or_what_it_runs() {
        let mut r = rule(None, None);
        r.verb = "Shout".into();
        r.action = RuleAction::Tool("agent".into());
        assert_eq!(says(&r), "the agent tool's");
        r.action = RuleAction::Run("make test".into());
        assert_eq!(says(&r), "runs make test");
        r.action = RuleAction::Client { verb: "snarfout".into(), args: "$win".into() };
        assert_eq!(says(&r), "apex's own: snarfout");
        assert_eq!(says(&rule(None, None)), "opens $0");
    }

    #[test]
    fn windows_are_matched_by_name_and_kind() {
        let mut r = rule(None, Some(r"\.md$"));
        assert!(r.applies_to("/a/notes.md", WinKind::File, None, Said::none()));
        assert!(!r.applies_to("/a/notes.txt", WinKind::File, None, Said::none()));
        r.kind = Some(WinKind::Dir);
        assert!(!r.applies_to("/a/notes.md", WinKind::File, None, Said::none()));
    }

    #[test]
    fn windows_are_matched_by_what_they_say_of_themselves() {
        let said = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<std::collections::BTreeMap<_, _>>();
        let mut r = rule(None, None);
        r.says = vec![("type".into(), "md|markdown".into())];
        // its type: what its name's suffix says, or what it says itself
        assert!(r.applies_to("/a/notes.md", WinKind::File, None, Said::none()));
        assert!(!r.applies_to("/a/notes.txt", WinKind::File, None, Said::none()));
        let md = said(&[("type", "md")]);
        assert!(r.applies_to("/a/", WinKind::File, None, Said(Some(&md))));
        assert!(!r.applies_to("/a/notes.md", WinKind::File, None, Said(Some(&said(&[("type", "html")])))), "what it says, over its name");
        // any other key: what is said under it, nothing being the empty word
        r.says = vec![("pseudo.of".into(), "monitor\\.rs".into())];
        assert!(r.applies_to("/a/", WinKind::File, None, Said(Some(&said(&[("pseudo.of", "monitor.rs")])))));
        assert!(!r.applies_to("/a/", WinKind::File, None, Said(Some(&md))));
        r.says = vec![("label".into(), "".into())];
        assert!(r.applies_to("/a/", WinKind::File, None, Said(Some(&md))) && !r.applies_to("/a/", WinKind::File, None, Said(Some(&said(&[("label", "x")])))));
        // the tool that owns it is said so too
        let mut r = rule(None, None);
        r.owner = Some("agent".into());
        assert!(r.applies_to("/a/", WinKind::File, None, Said(Some(&said(&[("tool", "agent")])))) && !r.applies_to("/a/", WinKind::File, None, Said::none()));
        assert_eq!(PlumbRule { says: vec![("type".into(), "md".into())], ..rule(None, None) }.to_flags().contains("-says=type=md"), true);
    }
}
