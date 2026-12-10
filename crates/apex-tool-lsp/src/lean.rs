//! Lean, beyond what every language server gives: the goal at the caret.
//!
//! `Goal`, a verb in a Lean file's window, makes a window at the
//! project's root labelled `Goal` (one a project, as a server's own
//! window is), and from then on that window is what Lean says of where
//! the caret is, in whichever of the project's files it last moved:
//! the place, the tactic state there (`$/lean/plainGoal`), the type
//! expected there when that says more (`$/lean/plainTermGoal`), and
//! the messages of that line -- an `#eval`'s answer, an error whole.
//! It is asked again as the caret moves and as the text changes, once
//! either has been still a moment; Lean answers when it has elaborated
//! that far. The window is plain text: B3 on its first line is the
//! place, and a name in a goal is looked for like any other. `Del`
//! ends it, and nothing is asked until `Goal` is said again.

use super::*;

/// The language's id, as the table of languages has it.
pub const LANG: &str = "lean";
/// The verbs Lean's windows have beside every language's.
pub const VERBS: [&str; 1] = ["Goal"];
/// What the goal window is labelled; its path is the project's root.
pub const LABEL: &str = "Goal";
/// How long the caret and the text are still before Lean is asked.
const STILL: Duration = Duration::from_millis(120);

/// A Lean server's goal window, and what is being followed into it.
#[derive(Default)]
pub struct Goals {
    /// The window, while there is one: nothing is asked without it.
    pub window: Option<WindowId>,
    /// The selections of the project's windows as last seen, by which
    /// the one whose caret moved is told.
    seen: HashMap<WindowId, (usize, usize)>,
    /// The window whose caret is followed: the last that moved.
    followed: Option<WindowId>,
    /// What is wanted: the buffer, its version and the caret there.
    want: Option<(BufferId, Version, usize)>,
    /// Since when it has been wanted and not asked for.
    due: Option<Instant>,
    /// Which asking the answers awaited are of: an older one's are dropped.
    asking: u64,
    /// How many of its answers are still to come.
    pending: u8,
    /// Where was asked about: the place as the window says it, the
    /// document, and the line (from 0).
    place: String,
    uri: String,
    line: u64,
    /// What Lean answered: the tactic state and the expected type.
    tactic: Value,
    term: Value,
    /// Every document's diagnostics, whole, as last published.
    pub diagnostics: HashMap<String, Vec<Value>>,
}

/// The goal window's text: the place, the goals there, the type
/// expected there unless a goal already says it, and the messages of
/// `line`.
pub fn render(place: &str, tactic: &Value, term: &Value, diagnostics: &[Value], line: u64) -> String {
    let mut parts: Vec<String> = Vec::new();
    let goals: Option<Vec<&str>> = tactic["goals"].as_array().map(|a| a.iter().filter_map(|g| g.as_str()).collect());
    if let Some(goals) = &goals {
        parts.push(if goals.is_empty() { "No goals".to_string() } else { goals.join("\n\n") });
    }
    if let Some(t) = term["goal"].as_str() {
        if !goals.as_ref().is_some_and(|g| g.contains(&t)) {
            parts.push(format!("Expected type\n{t}"));
        }
    }
    let messages: Vec<String> = diagnostics
        .iter()
        .filter(|d| {
            // the whole of what it is about, where Lean says it (`range`
            // is cut to its first line)
            let r = if d["fullRange"].is_object() { &d["fullRange"] } else { &d["range"] };
            let (l0, l1) = (r["start"]["line"].as_u64().unwrap_or(0), r["end"]["line"].as_u64().unwrap_or(0));
            // a range ending at a line's start does not reach that line
            let l1 = if l1 > l0 && r["end"]["character"].as_u64() == Some(0) { l1 - 1 } else { l1 };
            (l0..=l1).contains(&line)
        })
        .map(|d| {
            let sev = match d["severity"].as_u64() {
                Some(1) => "error",
                Some(2) => "warning",
                Some(3) => "info",
                _ => "hint",
            };
            format!("{sev}: {}", d["message"].as_str().unwrap_or("").trim_end())
        })
        .collect();
    if !messages.is_empty() {
        parts.push(format!("Messages\n{}", messages.join("\n")));
    }
    let mut text = format!("{place}\n");
    for p in parts {
        text.push('\n');
        text.push_str(&p);
        text.push('\n');
    }
    text
}

impl Tool {
    /// A Lean server is ready: a goal window left by an earlier run of
    /// the tool is its again.
    pub(crate) fn lean_ready(&mut self, key: &(String, PathBuf)) {
        let found = self.goal_window(key);
        if let Some(s) = self.servers.get_mut(key) {
            s.goals.window = found;
        }
    }

    /// The project's goal window, if there is one: at its root, labelled
    /// `Goal`, and no server's diagnostic window.
    fn goal_window(&self, key: &(String, PathBuf)) -> Option<WindowId> {
        let name = format!("{}/", key.1.display().to_string().trim_end_matches('/'));
        let node = &self.remote.node;
        node.state.windows.keys().copied().find(|w| node.window_path(*w) == name && node.window_label(*w).as_deref() == Some(LABEL) && !node.window_diagnostic(*w))
    }

    /// The project's windows on documents the server has, with each
    /// one's buffer and selection.
    fn lean_windows(&self, key: &(String, PathBuf)) -> Vec<(WindowId, BufferId, (usize, usize))> {
        let node = &self.remote.node;
        let mut out: Vec<(WindowId, BufferId, (usize, usize))> = node
            .state
            .windows
            .iter()
            .filter_map(|(w, x)| {
                let b = x.body_buffer()?;
                (self.docs.get(&b)?.0 == *key).then_some(())?;
                Some((*w, b, node.selection(ViewId::Body(*w)).ok()?))
            })
            .collect();
        out.sort_by_key(|(w, ..)| *w);
        out
    }

    /// `Goal` in a Lean window: the project's goal window made, if it
    /// is not there, and that window's caret followed into it.
    pub(crate) fn lean_verb(&mut self, p: ToolPlumb, key: (String, PathBuf)) {
        self.remote.plumb_ack(p.id, true);
        let window = match self.goal_window(&key) {
            Some(w) => Some(w),
            None => {
                let name = format!("{}/", key.1.display().to_string().trim_end_matches('/'));
                let col = self.remote.node.state.layout.cols.last().map(|c| c.id);
                let made = col.and_then(|col| self.propose(Proposal::NewWindow { col, name, label: Some(LABEL.into()), scratch: true, diagnostic: false }, TIMEOUT).ok().flatten());
                if let Some(w) = made {
                    // its entries may still be on their way
                    let deadline = Instant::now() + TIMEOUT;
                    while self.remote.node.state.window(w).is_err() && Instant::now() < deadline {
                        let _ = self.step(Duration::from_millis(20));
                    }
                }
                made
            }
        };
        let seen: HashMap<WindowId, (usize, usize)> = self.lean_windows(&key).into_iter().map(|(w, _, sel)| (w, sel)).collect();
        let from = match p.ctx {
            ExecCtx::Window(w) | ExecCtx::Face(w, _) => Some(w),
            _ => None,
        };
        let Some(s) = self.servers.get_mut(&key) else { return };
        let g = &mut s.goals;
        g.window = window;
        g.followed = from.filter(|w| seen.contains_key(w)).or(g.followed);
        g.seen = seen;
        // asked anew, whatever was last asked
        g.want = None;
    }

    /// Each Lean project with a goal window: the caret followed, and
    /// Lean asked once it is still. Whether anything was done.
    pub(crate) fn follow_goals(&mut self) -> bool {
        let keys: Vec<(String, PathBuf)> = self.servers.iter().filter(|(k, s)| k.0 == LANG && s.goals.window.is_some()).map(|(k, _)| k.clone()).collect();
        let mut busy = false;
        for key in keys {
            busy |= self.follow_goal(&key);
        }
        busy
    }

    fn follow_goal(&mut self, key: &(String, PathBuf)) -> bool {
        let windows = self.lean_windows(key);
        let gone = self.servers.get(key).and_then(|s| s.goals.window).is_some_and(|w| self.remote.node.state.window(w).is_err());
        let Some(s) = self.servers.get_mut(key) else { return false };
        let g = &mut s.goals;
        if gone {
            // deleted: nothing is followed until Goal is said again
            *g = Goals { diagnostics: std::mem::take(&mut g.diagnostics), ..Goals::default() };
            return true;
        }
        for (w, _, sel) in &windows {
            if g.seen.get(w) != Some(sel) {
                g.seen.insert(*w, *sel);
                g.followed = Some(*w);
            }
        }
        g.seen.retain(|w, _| windows.iter().any(|(x, ..)| x == w));
        let Some((_, buffer, (q0, _))) = windows.iter().find(|(w, ..)| Some(*w) == g.followed).copied() else { return false };
        let Ok(buf) = self.remote.node.state.buffer(buffer) else { return false };
        let want = (buffer, buf.version, q0);
        if g.want != Some(want) {
            g.want = Some(want);
            g.due = Some(Instant::now());
            return false;
        }
        if !s.initialized || !g.due.is_some_and(|t| t.elapsed() >= STILL) {
            return false;
        }
        g.due = None;
        let Some((_, uri)) = self.docs.get(&buffer).cloned() else { return false };
        let at = pos::position(&buf.text, q0);
        // the place, as B3 reads it from the window's directory: the root
        let path = PathBuf::from(&buf.name);
        let rel = path.strip_prefix(&key.1).map(|p| p.display().to_string()).unwrap_or_else(|_| buf.name.clone());
        let line = buf.text.line_of(q0.min(buf.text.len()));
        let col = q0.min(buf.text.len()) - buf.text.line_start(line);
        g.asking += 1;
        g.pending = 2;
        g.place = format!("{rel}:{}:{}", line + 1, col + 1);
        g.uri = uri.clone();
        g.line = line as u64;
        let asking = g.asking;
        let params = json!({ "textDocument": { "uri": uri }, "position": at });
        for (method, term) in [("$/lean/plainGoal", false), ("$/lean/plainTermGoal", true)] {
            let id = s.request(method, params.clone());
            self.waiting.insert((key.clone(), id), Waiting::Goal { asking, term });
        }
        true
    }

    /// Lean's answer about the goal: written once both are here, unless
    /// something newer has been asked since.
    pub(crate) fn on_goal(&mut self, key: &(String, PathBuf), asking: u64, term: bool, v: &Value) {
        let Some(s) = self.servers.get_mut(key) else { return };
        let g = &mut s.goals;
        if g.asking != asking {
            return;
        }
        *(if term { &mut g.term } else { &mut g.tactic }) = v["result"].clone();
        g.pending = g.pending.saturating_sub(1);
        if g.pending == 0 {
            self.write_goal(key);
        }
    }

    /// A Lean document's diagnostics, kept whole; the goal window
    /// written again when they are of the document it is about.
    pub(crate) fn lean_diagnostics(&mut self, key: &(String, PathBuf), uri: &str, diagnostics: Vec<Value>) {
        let Some(s) = self.servers.get_mut(key) else { return };
        let g = &mut s.goals;
        g.diagnostics.insert(uri.to_string(), diagnostics);
        if g.window.is_some() && g.uri == uri && g.pending == 0 {
            self.write_goal(key);
        }
    }

    fn write_goal(&mut self, key: &(String, PathBuf)) {
        let Some(s) = self.servers.get(key) else { return };
        let g = &s.goals;
        let Some(w) = g.window else { return };
        if g.place.is_empty() {
            return; // nothing asked yet
        }
        let text = render(&g.place, &g.tactic, &g.term, g.diagnostics.get(&g.uri).map(|d| d.as_slice()).unwrap_or(&[]), g.line);
        let Some(buffer) = self.remote.node.state.window(w).ok().and_then(|x| x.body_buffer()) else { return };
        if self.remote.node.state.buffer(buffer).is_ok_and(|b| b.text.to_string() == text) {
            return;
        }
        let _ = self.propose(Proposal::Reread { buffer, version: None, read: apex_server::proposal::Read::text(text.as_str()) }, TIMEOUT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_goal_window_says_the_place_the_goals_and_the_lines_messages() {
        let tactic = json!({ "goals": ["case left\nhp : p\n⊢ p", "case right\n⊢ q"] });
        // an expected type a goal already says is not said twice
        assert_eq!(render("T.lean:3:5", &tactic, &json!({ "goal": "case right\n⊢ q" }), &[], 2), "T.lean:3:5\n\ncase left\nhp : p\n⊢ p\n\ncase right\n⊢ q\n");
        assert_eq!(render("T.lean:3:5", &json!({ "goals": [] }), &Value::Null, &[], 2), "T.lean:3:5\n\nNo goals\n");
        // outside a proof: the expected type, and the line's messages whole
        let d = [
            json!({ "range": { "start": { "line": 5, "character": 0 }, "end": { "line": 5, "character": 5 } }, "severity": 3, "message": "2" }),
            json!({ "range": { "start": { "line": 6, "character": 0 }, "end": { "line": 6, "character": 1 } }, "fullRange": { "start": { "line": 6, "character": 0 }, "end": { "line": 8, "character": 0 } }, "severity": 1, "message": "no\nreally\n" }),
        ];
        assert_eq!(render("T.lean:6:1", &Value::Null, &json!({ "goal": "⊢ Nat" }), &d, 5), "T.lean:6:1\n\nExpected type\n⊢ Nat\n\nMessages\ninfo: 2\n");
        // a message is of every line it is about, not of the line its range ends before
        assert_eq!(render("T.lean:8:1", &Value::Null, &Value::Null, &d, 7), "T.lean:8:1\n\nMessages\nerror: no\nreally\n");
        assert_eq!(render("T.lean:9:1", &Value::Null, &Value::Null, &d, 8), "T.lean:9:1\n");
    }
}
