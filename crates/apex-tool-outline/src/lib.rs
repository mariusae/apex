//! `apex tool outline`: Outline, in a window's tools menu (shift-B1) or
//! written in its tag, makes the outline of what the window shows a text
//! lens on it -- a face of the window, called `outline` (DESIGN.md
//! "Lenses") -- and Outline (or ⌘↩, View) in that face takes it away. The outline is whatever the window's scrollbar shows: a file's
//! symbols (as lsp gave them), a terminal's commands with when they ran
//! and how they went, a page's headings or the entries its maker marked
//! (an agent's turns).
//!
//! The lens is a document (DESIGN.md "Documents"), its text one list
//! (`:::list`): an entry a line, indented by its depth, what else there
//! is to say of it (a command's when and how) after a tab. B1 on a
//! line, or B3, goes there -- what was under the lens shown at the
//! entry, the lens gone. Its input strip filters it: what is typed there
//! keeps the entries whose titles have its letters in order, the first
//! selected, and ↩ (or ⌘↩, Send) goes to the selected one. It is kept as
//! the outline changes (a command run, a turn taken, a symbol added).
//! Its lines are its own outline too, each standing for the entry it
//! shows (`OutlineItem::of`): a command's line has its dot at its end,
//! as by its prompt, its buttons the command's. Taken away without an
//! entry gone to, it leaves the body under it scrolled where it was.
//!
//! A tool like any other, using only the tool API (`apex_tool`): it
//! reads the outline (`Tool::outline`), shows it, and goes to an entry
//! (`Tool::reveal`). A tool composing outlines of its own -- several
//! windows', or one's filtered -- does it the same way. Started by the
//! session's rule when Outline is first used; gone when no lens has been
//! open a while.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

use apex_tool::{Event, FaceRef, OutlineEntry, OutlineItem, Plumb, Rule, RuleId, Tool};

/// How long the tool stays with no lens open.
const IDLE: Duration = Duration::from_secs(60);
/// How often the outlines are looked at again.
const TICK: Duration = Duration::from_millis(250);

/// An outline lens: over `base`, the body of its window it outlines (the
/// window's own, or the face that was showing: a conversation's),
/// showing `shown` (indices into `entries`) as `text`, the line of
/// `selected` dot.
struct Lens {
    base: FaceRef,
    entries: Vec<OutlineEntry>,
    shown: Vec<usize>,
    selected: Option<usize>,
    /// The filter the lines were made for.
    query: String,
    /// The text as last written, and dot as last set: dot anywhere else,
    /// the text the same, is the user's click.
    text: String,
    dot: (usize, usize),
    rules: Vec<RuleId>,
    /// Where the body under it was scrolled to when the lens was made
    /// (a text's): put back there when the lens goes with nowhere gone to.
    was: Option<usize>,
}

/// The fences of the list the lens's text is (`:::list`): its entries'
/// lines are those between them.
const OPEN: &str = ":::list\n";
const SHUT: &str = ":::\n";

pub fn run(socket: &Path, session: &str) -> Result<(), String> {
    let mut t = Tool::attach_to(socket, session, "outline").map_err(|e| e.to_string())?;
    let mut lenses: BTreeMap<FaceRef, Lens> = BTreeMap::new();
    let mut idle_since = Some(Instant::now());
    loop {
        match t.next_event(Some(TICK)) {
            Ok(Some(Event::Plumb(p))) => plumbed(&mut t, &mut lenses, &p),
            // (its window closed is each of its faces gone)
            Ok(Some(Event::Unfaced { face })) => {
                if let Some(l) = lenses.remove(&face) {
                    for r in l.rules {
                        t.withdraw(r);
                    }
                }
            }
            Err(e) if e.is_closed() => return Ok(()),
            _ => {}
        }
        let ws: Vec<FaceRef> = lenses.keys().copied().collect();
        for w in ws {
            if let Err(e) = keep(&mut t, &mut lenses, w) {
                eprintln!("outline: {e}");
            }
        }
        // gone when no lens is open for a while: the session's rule starts
        // it again (ARCHITECTURE.md §5)
        match (lenses.is_empty(), idle_since) {
            (true, None) => idle_since = Some(Instant::now()),
            (true, Some(at)) if at.elapsed() >= IDLE => return Ok(()),
            (true, Some(_)) => {}
            (false, _) => idle_since = None,
        }
    }
}

/// A rule of ours used: Outline in a window, or View, Send or B3 in a
/// lens of ours. Where it was is the body the word was run in: the
/// window's own, or the face showing.
fn plumbed(t: &mut Tool, lenses: &mut BTreeMap<FaceRef, Lens>, p: &Plumb) {
    let Some(w) = p.body() else {
        let _ = t.answer(p, false);
        return;
    };
    let _ = t.answer(p, true);
    let r = match (p.verb.as_str(), lenses.contains_key(&w)) {
        // on the lens: taken away, the window as it was
        ("Outline" | "View", true) => close(t, lenses, w),
        ("Outline", false) => open(t, lenses, w),
        ("Send", true) => go_selected(t, lenses, w),
        // B3 on a line: that entry
        ("plumb", true) => match p.at.or(p.sel) {
            Some(r) => go_line(t, lenses, w, r.q0),
            None => Ok(()),
        },
        _ => Ok(()),
    };
    if let Err(e) = r {
        let _ = t.errors(Some(&p.dir), &format!("{}: {e}\n", if p.verb == "plumb" { "Outline" } else { &p.verb }));
    }
}

/// Body `base`'s outline, a lens on its window, over it.
fn open(t: &mut Tool, lenses: &mut BTreeMap<FaceRef, Lens>, base: FaceRef) -> Result<(), String> {
    let entries = t.outline(base).ok_or("this window has no outline")?;
    let path = t.window(base).map(|i| i.path).unwrap_or_default();
    let current = t.outline_current(base, &entries);
    let was = t.origin(base);
    let mut l = Lens { base, entries, shown: Vec::new(), selected: None, query: String::new(), text: String::new(), dot: (0, 0), rules: Vec::new(), was };
    l.filter(current);
    let w = t.lens_text(base.window, "outline", &format!("{path}+Outline"), &l.text).map_err(|e| e.to_string())?;
    // drawn as the list it is, not as its text
    let _ = t.set_doc(w, true);
    for rule in [Rule::verb("View").window(w).unlisted(), Rule::verb("Send").window(w).unlisted(), Rule::plumb().window(w)] {
        if let Ok(id) = t.offer(rule) {
            l.rules.push(id);
        }
    }
    // the filter, where typing goes (a query, nothing to be sent: what
    // is typed there is not the user's unsent work)
    let _ = t.set_meta(w, apex_tool::meta::INPUT, Some(apex_tool::meta::INPUT_FILTER));
    let _ = t.set_input(w, Some(""));
    let _ = t.set_clean(w);
    mirror(t, w, &l);
    l.select(t, w);
    lenses.insert(w, l);
    Ok(())
}

/// Lens `w` taken away with no entry gone to: what was under it as it
/// was, scrolled where it was.
fn close(t: &mut Tool, lenses: &mut BTreeMap<FaceRef, Lens>, w: FaceRef) -> Result<(), String> {
    let back = lenses.get(&w).and_then(|l| l.was.map(|at| (l.base, at)));
    shut(t, lenses, w)?;
    if let Some((base, at)) = back {
        let _ = t.set_origin(base, at);
    }
    Ok(())
}

/// Lens `w` gone, and its rules.
fn shut(t: &mut Tool, lenses: &mut BTreeMap<FaceRef, Lens>, w: FaceRef) -> Result<(), String> {
    if let Some(l) = lenses.remove(&w) {
        for r in l.rules {
            t.withdraw(r);
        }
    }
    t.delete(w).map_err(|e| e.to_string())
}

/// To entry `i` of lens `w`'s: the lens gone, what it outlined shown there.
fn go(t: &mut Tool, lenses: &mut BTreeMap<FaceRef, Lens>, w: FaceRef, i: usize) -> Result<(), String> {
    let Some(l) = lenses.get(&w) else { return Ok(()) };
    let (base, at) = (l.base, l.entries[i].at);
    shut(t, lenses, w)?;
    t.reveal(base, at).map_err(|e| e.to_string())
}

fn go_selected(t: &mut Tool, lenses: &mut BTreeMap<FaceRef, Lens>, w: FaceRef) -> Result<(), String> {
    match lenses.get(&w).and_then(|l| l.selected) {
        Some(i) => go(t, lenses, w, i),
        None => Err("nothing matches".into()),
    }
}

/// To the entry on the line at `q` in lens `w`.
fn go_line(t: &mut Tool, lenses: &mut BTreeMap<FaceRef, Lens>, w: FaceRef, q: usize) -> Result<(), String> {
    let Some(l) = lenses.get(&w) else { return Ok(()) };
    let text = t.read(w).map_err(|e| e.to_string())?;
    // (the list's opening fence is the text's first line)
    let line = text.chars().take(q).filter(|&c| c == '\n').count();
    match line.checked_sub(1).and_then(|k| l.shown.get(k)).copied() {
        Some(i) => go(t, lenses, w, i),
        None => Ok(()),
    }
}

/// Lens `w` kept: written again when the outline or the filter changed;
/// gone to where the user clicked, or the entry ↩ was typed for.
fn keep(t: &mut Tool, lenses: &mut BTreeMap<FaceRef, Lens>, w: FaceRef) -> Result<(), String> {
    let Some(l) = lenses.get_mut(&w) else { return Ok(()) };
    if t.window(w).is_none() {
        lenses.remove(&w);
        return Ok(());
    }
    // ↩ in the filter: the selected entry
    let input = t.input(w).unwrap_or_default();
    if input.contains('\n') {
        let _ = t.take_input(w);
        return go_selected(t, lenses, w);
    }
    // a click on a line, the text as we wrote it: that entry
    if let (Ok(text), Ok(dot)) = (t.read(w), t.selection(w)) {
        if text == l.text && dot.q0 == dot.q1 && (dot.q0, dot.q1) != l.dot {
            return go_line(t, lenses, w, dot.q0);
        }
    }
    let entries = t.outline(l.base).unwrap_or_default();
    if entries == l.entries && input == l.query {
        return Ok(());
    }
    let keep_at = l.selected.and_then(|i| l.entries.get(i)).map(|e| e.at);
    let query_changed = input != l.query;
    l.entries = entries;
    l.query = input;
    let current = match keep_at {
        // the same entry selected, if it is still there
        Some(at) if !query_changed => l.entries.iter().position(|e| e.at == at),
        _ if l.query.is_empty() => t.outline_current(l.base, &l.entries),
        _ => None,
    };
    l.filter(current);
    let len = t.read(w).map(|s| s.chars().count()).unwrap_or(0);
    t.replace(w, 0, len, &l.text).map_err(|e| e.to_string())?;
    let _ = t.set_clean(w);
    mirror(t, w, l);
    l.select(t, w);
    Ok(())
}

/// Lens `w`'s lines as its own outline, each standing for the entry it
/// shows (`OutlineItem::of`): what the UI does to a line's entry -- a
/// command's dot at its end, its buttons -- it does to the entry, in the
/// body under the lens. Written with the lines, which a rewrite moves.
fn mirror(t: &mut Tool, w: FaceRef, l: &Lens) {
    let mut at = 0;
    let mut items = Vec::new();
    for (k, line) in l.text.split_inclusive('\n').enumerate() {
        if let Some(&i) = k.checked_sub(1).and_then(|k| l.shown.get(k)) {
            items.push(OutlineItem { level: l.entries[i].level, title: l.entries[i].title.clone(), at, of: Some(i), ..Default::default() });
        }
        at += line.chars().count();
    }
    let _ = t.set_outline(w, Some(items));
}

impl Lens {
    /// The entries the filter keeps, as lines; `prefer` selected if it is
    /// among them, else the first.
    fn filter(&mut self, prefer: Option<usize>) {
        let q = self.query.trim().to_lowercase();
        self.shown = (0..self.entries.len()).filter(|&i| matches(&q, &self.entries[i].title)).collect();
        self.selected = prefer.filter(|i| self.shown.contains(i)).or(self.shown.first().copied());
        // indented by depth from the shallowest shown, so a flat list is
        // flush and a filtered one keeps its shape
        let top = self.shown.iter().map(|&i| self.entries[i].level).min().unwrap_or(1);
        // one list: a line an entry, as it is written (a title is not
        // markdown, and none of it is read as such), what else is said of
        // it after a tab
        let flat = |s: &str| s.replace(['\n', '\t', '\r'], " ");
        let mut text = String::from(OPEN);
        for &i in &self.shown {
            let e = &self.entries[i];
            text.push_str(&"    ".repeat(e.level.saturating_sub(top) as usize));
            if e.failed {
                text.push_str("✗ ");
            }
            text.push_str(&flat(&e.title));
            if let Some(d) = &e.detail {
                text.push('\t');
                text.push_str(&flat(d));
            }
            text.push('\n');
        }
        text.push_str(SHUT);
        self.text = text;
    }

    /// Dot on the selected entry's line, shown.
    fn select(&mut self, t: &mut Tool, w: FaceRef) {
        let Some(line) = self.selected.and_then(|i| self.shown.iter().position(|&s| s == i)) else {
            self.dot = (0, 0);
            let _ = t.select(w, 0, 0);
            return;
        };
        let mut q0 = 0;
        for (n, l) in self.text.split('\n').enumerate() {
            let len = l.chars().count();
            // (after the list's opening fence)
            if n == line + 1 {
                self.dot = (q0, q0 + len);
                let _ = t.select(w, q0, q0 + len);
                let _ = t.show(w, q0);
                return;
            }
            q0 += len + 1;
        }
    }
}

/// `title` has `q`'s letters in order (`q` lowercase), ignoring case.
fn matches(q: &str, title: &str) -> bool {
    let mut want = q.chars().filter(|c| !c.is_whitespace()).peekable();
    for c in title.chars().flat_map(char::to_lowercase) {
        if want.peek() == Some(&c) {
            want.next();
        }
    }
    want.peek().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_tool::OutlineAt;

    fn entry(level: u8, title: &str, detail: Option<&str>, failed: bool, at: usize) -> OutlineEntry {
        OutlineEntry { level, title: title.into(), detail: detail.map(String::from), failed, at: OutlineAt::Text(at), id: None, crop: Default::default() }
    }

    fn lens(entries: Vec<OutlineEntry>, query: &str) -> Lens {
        Lens { base: apex_tool::WindowId(1).into(), entries, shown: Vec::new(), selected: None, query: query.into(), text: String::new(), dot: (0, 0), rules: Vec::new(), was: None }
    }

    #[test]
    fn letters_in_order() {
        assert!(matches("", "anything"));
        assert!(matches("ft", "fn filter"));
        assert!(matches("fl t", "Filter"));
        assert!(!matches("tf", "fn filter"));
    }

    #[test]
    fn lines_indented_with_detail_and_failure() {
        let mut l = lens(vec![entry(1, "mod a", None, false, 0), entry(2, "fn b", None, false, 5), entry(1, "cargo test", Some("2m ago › failed after 3.0s (exit 101)"), true, 9)], "");
        l.filter(Some(1));
        assert_eq!(l.text, ":::list\nmod a\n    fn b\n✗ cargo test\t2m ago › failed after 3.0s (exit 101)\n:::\n");
        assert_eq!(l.selected, Some(1));
    }

    #[test]
    fn filtered_flush_from_the_shallowest_first_selected() {
        let mut l = lens(vec![entry(1, "mod a", None, false, 0), entry(2, "fn bar", None, false, 5), entry(3, "fn baz", None, false, 9)], "ba");
        l.filter(Some(0));
        assert_eq!(l.text, ":::list\nfn bar\n    fn baz\n:::\n");
        assert_eq!(l.shown, vec![1, 2]);
        assert_eq!(l.selected, Some(1));
    }
}
