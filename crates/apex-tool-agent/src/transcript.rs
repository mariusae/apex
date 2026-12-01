//! The transcript: what an agent's own record of the session says,
//! read as it is written, and put into words the way apex-acp's
//! transcript window puts them -- `~` where a prompt begins, `•` where
//! the agent speaks, a line a tool call with its status ticked off in
//! place, the files it touched as `path:line` for B3, an edit as its
//! diff, a result cut to a dozen lines. Claude Code keeps a JSONL of
//! its own shape, Codex another, Muse a third, pi a fourth and
//! Antigravity a fifth; each is read into the same items, and one
//! writer renders them.

use std::collections::HashMap;
use std::path::Path;

use serde_json::Value;

/// One thing the transcript says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    /// A prompt: what the user sent.
    User(String),
    /// A message of the agent's.
    Agent(String),
    /// Its thinking, when shown.
    Thought(String),
    /// A tool call: its id (what the result names), its title in one
    /// line, what more there is to say of it, a line each, and what it
    /// was, for a document to set under its title.
    Call { id: String, title: String, detail: Vec<String>, show: Show },
    /// Where in its file a call's edit landed: the line, once the agent
    /// has said (Claude Code does, with the edit's result).
    At { id: String, line: usize },
    /// The tool's answer.
    Result { id: String, ok: bool, text: String },
    /// Apex's own remark.
    Note(String),
}

/// What a call was, said as what it is and not in lines for a window of
/// text: a conversation's document sets it under the call's title
/// (`page::told`), a command as code to be copied or run again, an edit
/// as its diff.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Show {
    /// Its title says all there is.
    #[default]
    Nothing,
    /// The command it ran, whole: the title of one may be the agent's
    /// description of it and not the command.
    Command(String),
    /// An edit: what went and what came (`hunk`), or a patch's own
    /// lines, and how many lines more there were.
    Diff { lines: Vec<String>, more: usize },
    /// The agent's plan as this call set it: its steps, in order.
    Plan(Vec<(Step, String)>),
}

/// How a step of a plan stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Todo,
    Doing,
    Done,
}

// ---- words for a tool call ---------------------------------------------------

/// A path as shown: relative to the session's directory when under it.
pub fn shown(path: &str, cwd: &str) -> String {
    let cwd = cwd.trim_end_matches('/');
    if !cwd.is_empty() {
        if let Some(rest) = path.strip_prefix(cwd) {
            if let Some(rest) = rest.strip_prefix('/') {
                return rest.to_string();
            }
        }
    }
    path.to_string()
}

/// What a call is called, in one line and a short one: the agent's own
/// words for it when it gave some (Claude's `description`), else the
/// thing itself -- the command, the file, the pattern. The pane shows
/// this; the transcript shows it and the detail under it.
pub fn call_title(tool: &str, input: &Value, cwd: &str) -> String {
    let s = |k: &str| input.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    let path = |k: &str| s(k).map(|p| shown(p, cwd));
    let words = match tool {
        "Bash" | "bash" => s("description").map(String::from).or_else(|| s("command").map(String::from)),
        "run_command" => s("toolSummary").map(String::from).or_else(|| s("CommandLine").map(String::from)),
        "Edit" | "Write" | "Read" | "NotebookEdit" | "MultiEdit" | "edit_file" | "write_file" | "read_file" | "edit" | "write" | "read" | "ls" | "view_file" | "view_file_outline" | "view_code_item" | "write_to_file" | "replace_file_content" | "multi_replace_file_content" | "list_dir" => {
            path("file_path").or_else(|| path("notebook_path")).or_else(|| path("path")).or_else(|| path("Path")).or_else(|| path("TargetFile")).or_else(|| path("AbsolutePath")).or_else(|| path("DirectoryPath"))
        }
        "Glob" | "find" | "find_by_name" => s("pattern").or_else(|| s("Pattern")).map(|p| match path("path").or_else(|| path("SearchDirectory")) {
            Some(d) => format!("{p} in {d}"),
            None => p.to_string(),
        }),
        "Grep" | "search" | "grep" | "grep_search" => s("pattern").or_else(|| s("Query")).map(|p| match path("path").or_else(|| path("SearchPath")).or_else(|| paths_of(input)) {
            Some(d) => format!("{p} in {d}"),
            None => p.to_string(),
        }),
        "Agent" | "Task" => s("description").map(String::from).or_else(|| s("subagent_type").map(String::from)),
        "subagent_spawn" => s("task_name").map(String::from).or_else(|| s("role").map(String::from)).or_else(|| s("objective").map(String::from)),
        "invoke_subagent" => s("Role").map(String::from).or_else(|| s("TypeName").map(String::from)),
        "run_workflow" => s("Description").map(String::from).or_else(|| path("ScriptPath")),
        "submit_result" => s("text").map(String::from),
        "WebFetch" | "read_url_content" => s("url").or_else(|| s("Url")).map(String::from),
        "WebSearch" | "search_web" => s("query").or_else(|| s("Query")).map(String::from),
        "Skill" => s("skill").map(String::from),
        // what it asks the user: the first of its questions
        "AskUserQuestion" => input.get("questions").and_then(|q| q.get(0)).and_then(|q| q.get("question")).and_then(Value::as_str).map(String::from).or_else(|| s("question").map(String::from)),
        "TodoWrite" | "update_plan" | "write_todos" => Some("plan".to_string()),
        "shell" | "shell_command" | "exec_command" | "local_shell" | "container.exec" => command_of(input),
        "apply_patch" => s("patch").or_else(|| s("input")).map(patched_files),
        _ => ["description", "Description", "toolSummary", "command", "CommandLine", "cmd", "file_path", "path", "Path", "TargetFile", "pattern", "Pattern", "query", "Query", "prompt", "Prompt", "url", "Url", "name", "Name", "Role"].iter().find_map(|k| s(k)).map(String::from).or_else(|| command_of(input)),
    };
    let words = words.unwrap_or_default();
    let line = words.lines().next().unwrap_or("").trim();
    if line.is_empty() {
        tool.to_string()
    } else {
        format!("{tool}: {line}")
    }
}

/// The directories a search is over, as Muse gives them: a list.
fn paths_of(input: &Value) -> Option<String> {
    let paths: Vec<&str> = input.get("paths")?.as_array()?.iter().filter_map(Value::as_str).collect();
    if paths.is_empty() {
        None
    } else {
        Some(paths.join(", "))
    }
}

/// A command as Codex gives one: a list of words, or a string.
fn command_of(input: &Value) -> Option<String> {
    match input.get("command").or_else(|| input.get("cmd")) {
        Some(Value::Array(a)) => Some(a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")),
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    }
}

/// The files an `apply_patch` patch touches.
fn patched_files(patch: &str) -> String {
    let files: Vec<&str> = patch
        .lines()
        .filter_map(|l| ["*** Update File: ", "*** Add File: ", "*** Delete File: "].iter().find_map(|h| l.strip_prefix(h)))
        .map(str::trim)
        .collect();
    files.join(", ")
}

/// What more the transcript says of a call, under its title: the whole
/// command where the title was the description of it, an edit as its
/// diff, a write as its size, a plan as its steps.
pub fn call_detail(tool: &str, input: &Value, cwd: &str) -> Vec<String> {
    let s = |k: &str| input.get(k).and_then(Value::as_str);
    let mut out = Vec::new();
    match tool {
        "Bash" | "bash" => {
            if let (Some(_), Some(cmd)) = (s("description"), s("command")) {
                out.extend(cmd.lines().map(String::from));
            } else if let Some(cmd) = s("command") {
                out.extend(cmd.lines().skip(1).map(String::from));
            }
        }
        "run_command" => {
            if let (Some(_), Some(cmd)) = (s("toolSummary"), s("CommandLine")) {
                out.extend(cmd.lines().map(String::from));
            } else if let Some(cmd) = s("CommandLine") {
                out.extend(cmd.lines().skip(1).map(String::from));
            }
        }
        "Edit" | "edit_file" | "replace_file_content" => {
            let (lines, cut) = hunk(
                s("old_string").or_else(|| s("find")).or_else(|| s("Target")).or_else(|| s("TargetContent")).unwrap_or(""),
                s("new_string").or_else(|| s("replace")).or_else(|| s("Replacement")).or_else(|| s("ReplacementContent")).unwrap_or(""),
            );
            let (minus, plus) = (lines.iter().filter(|l| l.starts_with('-')).count(), lines.iter().filter(|l| l.starts_with('+')).count());
            out.push(format!("+{plus} -{minus}"));
            out.extend(lines);
            if cut > 0 {
                out.push(format!("… {cut} more lines"));
            }
        }
        // pi's: a list of them, one file
        "edit" => {
            let edits = input.get("edits").and_then(Value::as_array).cloned().unwrap_or_else(|| vec![input.clone()]);
            let (mut lines, mut cut) = (Vec::new(), 0);
            for e in &edits {
                let t = |k: &str| e.get(k).and_then(Value::as_str).unwrap_or("");
                let (l, c) = hunk(t("oldText"), t("newText"));
                lines.extend(l);
                cut += c;
            }
            let (minus, plus) = (lines.iter().filter(|l| l.starts_with('-')).count(), lines.iter().filter(|l| l.starts_with('+')).count());
            out.push(format!("+{plus} -{minus}"));
            out.extend(lines);
            if cut > 0 {
                out.push(format!("… {cut} more lines"));
            }
        }
        "Write" | "write_file" | "write" | "write_to_file" => {
            let n = s("content").or_else(|| s("Content")).or_else(|| s("CodeContent")).map(|c| c.lines().count()).unwrap_or(0);
            out.push(format!("+{n} lines"));
        }
        "TodoWrite" | "write_todos" => {
            if let Some(todos) = input.get("todos").and_then(Value::as_array) {
                for t in todos {
                    let box_ = match t.get("status").and_then(Value::as_str) {
                        Some("completed") => "[x]",
                        Some("in_progress") => "[~]",
                        _ => "[ ]",
                    };
                    let what = t.get("content").or_else(|| t.get("text")).and_then(Value::as_str).unwrap_or("");
                    out.push(format!("{box_} {what}"));
                }
            }
        }
        "update_plan" => {
            if let Some(plan) = input.get("plan").and_then(Value::as_array) {
                for t in plan {
                    let box_ = match t.get("status").and_then(Value::as_str) {
                        Some("completed") => "[x]",
                        Some("in_progress") => "[~]",
                        _ => "[ ]",
                    };
                    out.push(format!("{box_} {}", t.get("step").and_then(Value::as_str).unwrap_or("")));
                }
            }
        }
        "apply_patch" => {
            const KEEP: usize = 24;
            let patch = s("patch").or_else(|| s("input")).unwrap_or("");
            let lines: Vec<&str> = patch.lines().filter(|l| !l.starts_with("*** Begin Patch") && !l.starts_with("*** End Patch")).collect();
            let shown = lines.len().min(KEEP);
            out.extend(lines[..shown].iter().map(|l| l.to_string()));
            if lines.len() > shown {
                out.push(format!("… {} more lines", lines.len() - shown));
            }
        }
        "Agent" | "Task" | "subagent_spawn" | "invoke_subagent" => {
            if let Some(p) = s("prompt").or_else(|| s("objective")).or_else(|| s("Prompt")) {
                out.extend(p.lines().take(6).map(String::from));
            }
        }
        _ => {
            if let Some(cmd) = command_of(input) {
                let first = cmd.lines().next().unwrap_or("");
                if cmd.lines().nth(1).is_some() || first.chars().count() > 76 {
                    out.extend(cmd.lines().map(String::from));
                }
            }
        }
    }
    let _ = cwd;
    out
}

/// What a call was, for a document (`Show`).
pub fn call_show(tool: &str, input: &Value) -> Show {
    let s = |k: &str| input.get(k).and_then(Value::as_str);
    let diff = |(lines, more): (Vec<String>, usize)| if lines.is_empty() { Show::Nothing } else { Show::Diff { lines, more } };
    match tool {
        "Edit" | "edit_file" | "replace_file_content" => diff(hunk(
            s("old_string").or_else(|| s("find")).or_else(|| s("Target")).or_else(|| s("TargetContent")).unwrap_or(""),
            s("new_string").or_else(|| s("replace")).or_else(|| s("Replacement")).or_else(|| s("ReplacementContent")).unwrap_or(""),
        )),
        // pi's: a list of them, one file
        "edit" => {
            let edits = input.get("edits").and_then(Value::as_array).cloned().unwrap_or_else(|| vec![input.clone()]);
            let (mut lines, mut more) = (Vec::new(), 0);
            for e in &edits {
                let t = |k: &str| e.get(k).and_then(Value::as_str).unwrap_or("");
                let (l, c) = hunk(t("oldText"), t("newText"));
                lines.extend(l);
                more += c;
            }
            diff((lines, more))
        }
        "apply_patch" => {
            let patch = s("patch").or_else(|| s("input")).unwrap_or("");
            diff((patch.lines().filter(|l| !l.starts_with("*** Begin Patch") && !l.starts_with("*** End Patch")).map(String::from).collect(), 0))
        }
        // Claude's and Antigravity's to-do list, Codex's plan
        "TodoWrite" | "write_todos" | "update_plan" => {
            let (list, what) = if tool == "update_plan" { ("plan", ["step", "step"]) } else { ("todos", ["content", "text"]) };
            let steps: Vec<(Step, String)> = input
                .get(list)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|t| {
                    let step = match t.get("status").and_then(Value::as_str) {
                        Some("completed") => Step::Done,
                        Some("in_progress") => Step::Doing,
                        _ => Step::Todo,
                    };
                    (step, what.iter().find_map(|k| t.get(k).and_then(Value::as_str)).unwrap_or("").to_string())
                })
                .collect();
            if steps.is_empty() { Show::Nothing } else { Show::Plan(steps) }
        }
        "run_command" => s("CommandLine").map(|c| Show::Command(c.to_string())).unwrap_or_default(),
        "Bash" | "bash" | "shell" | "shell_command" | "exec_command" | "local_shell" | "container.exec" => command_of(input).map(Show::Command).unwrap_or_default(),
        _ => Show::Nothing,
    }
    // (a command of nothing is none)
    .keep()
}

impl Show {
    fn keep(self) -> Show {
        match self {
            Show::Command(c) if c.trim().is_empty() => Show::Nothing,
            s => s,
        }
    }
}

/// A change as lines: what went and what came, the unchanged head and
/// tail of each trimmed off, cut at a dozen lines a side.
pub fn hunk(old: &str, new: &str) -> (Vec<String>, usize) {
    const KEEP: usize = 12;
    let (o, n): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let mut a = 0;
    while a < o.len() && a < n.len() && o[a] == n[a] {
        a += 1;
    }
    let mut b = 0;
    while a + b < o.len() && a + b < n.len() && o[o.len() - 1 - b] == n[n.len() - 1 - b] {
        b += 1;
    }
    let (gone, come) = (&o[a..o.len() - b], &n[a..n.len() - b]);
    let mut lines = Vec::new();
    let mut cut = 0;
    for (mark, part) in [('-', gone), ('+', come)] {
        let shown = part.len().min(KEEP);
        for l in &part[..shown] {
            lines.push(format!("{mark}{l}"));
        }
        cut += part.len() - shown;
    }
    (lines, cut)
}

/// One line and a short one: the first line of `title`, cut at 76
/// characters with a `…` where the rest was.
pub fn brief(title: &str) -> String {
    const KEEP: usize = 76;
    let line = title.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    if line.chars().count() <= KEEP && title.trim().lines().nth(1).is_none() {
        return line.to_string();
    }
    let cut: String = line.chars().take(KEEP).collect();
    format!("{}…", cut.trim_end())
}

// ---- writing it --------------------------------------------------------------

/// A change to the window: text at the end of the transcript (before
/// any draft typed after it), or a glyph written over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Append { at: usize, text: String },
    Glyph { at: usize, glyph: &'static str },
}

/// The text of a transcript, and what it remembers of it: the length
/// in characters (what the window counts in), the offsets of the status
/// glyphs by call id, and whether it stands at the start of a line.
#[derive(Default)]
pub struct Writer {
    pub text: String,
    pub len: usize,
    col0: bool,
    blank: bool,
    anchors: HashMap<String, usize>,
    /// A glyph for a call not seen yet: hooks can speak of a call
    /// before its line is in the transcript.
    pending: HashMap<String, &'static str>,
}

/// Results are cut to this many lines.
const RESULT_LINES: usize = 12;

impl Writer {
    pub fn new() -> Writer {
        Writer { col0: true, blank: true, ..Writer::default() }
    }

    fn put(&mut self, s: &str, ops: &mut Vec<Op>) {
        if s.is_empty() {
            return;
        }
        let at = self.len;
        self.text.push_str(s);
        self.len += s.chars().count();
        self.blank = s.ends_with("\n\n") || (s == "\n" && self.col0);
        self.col0 = s.ends_with('\n');
        match ops.last_mut() {
            Some(Op::Append { text, .. }) => text.push_str(s),
            _ => ops.push(Op::Append { at, text: s.to_string() }),
        }
    }

    fn line_start(&mut self, ops: &mut Vec<Op>) {
        if !self.col0 {
            self.put("\n", ops);
        }
    }

    fn blank_line(&mut self, ops: &mut Vec<Op>) {
        self.line_start(ops);
        if !self.blank {
            self.put("\n", ops);
        }
    }

    /// Each line begun by `prefix`.
    fn prefixed(&mut self, prefix: &str, s: &str, ops: &mut Vec<Op>) {
        let mut buf = String::new();
        let mut col0 = self.col0;
        for c in s.chars() {
            if col0 {
                buf.push_str(prefix);
            }
            buf.push(c);
            col0 = c == '\n';
        }
        self.put(&buf, ops);
    }

    /// Say one item: the ops that put it in the window.
    pub fn item(&mut self, it: &Item) -> Vec<Op> {
        let mut ops = Vec::new();
        match it {
            Item::User(t) => {
                // a turn ends where the next prompt begins: set off on
                // both sides, as the session's window has it
                self.blank_line(&mut ops);
                self.put("~\n\n", &mut ops);
                self.put(t.trim_end(), &mut ops);
                self.put("\n\n", &mut ops);
            }
            Item::Agent(t) => {
                self.line_start(&mut ops);
                self.put("• ", &mut ops);
                self.put(t.trim(), &mut ops);
                self.put("\n", &mut ops);
            }
            Item::Thought(t) => {
                self.line_start(&mut ops);
                self.prefixed("  · ", t.trim(), &mut ops);
                self.put("\n", &mut ops);
            }
            Item::Call { id, title, detail, .. } => {
                self.line_start(&mut ops);
                let glyph = self.pending.remove(id).unwrap_or("⋯");
                self.anchors.insert(id.clone(), self.len);
                self.put(&format!("{glyph} {title}\n"), &mut ops);
                for l in detail {
                    self.put(&format!("    {l}\n"), &mut ops);
                }
            }
            Item::Result { id, ok, text } => {
                if let Some(op) = self.glyph(id, if *ok { "✓" } else { "✗" }) {
                    ops.push(op);
                }
                let lines: Vec<&str> = text.lines().collect();
                let shown = lines.len().min(RESULT_LINES);
                if shown > 0 {
                    self.line_start(&mut ops);
                }
                for l in &lines[..shown] {
                    self.put(&format!("    {l}\n"), &mut ops);
                }
                if lines.len() > shown {
                    self.put(&format!("    … {} more lines\n", lines.len() - shown), &mut ops);
                }
            }
            Item::Note(t) => {
                self.line_start(&mut ops);
                self.put(&format!("– {t}\n"), &mut ops);
            }
            // (a document's: this window says an edit by its diff alone)
            Item::At { .. } => {}
        }
        ops
    }

    /// A call's status glyph, written over in place; kept for the call
    /// when its line has not been written yet.
    pub fn glyph(&mut self, id: &str, glyph: &'static str) -> Option<Op> {
        match self.anchors.get(id) {
            Some(&at) => {
                let b = byte_at(&self.text, at);
                let old = self.text[b..].chars().next().map(char::len_utf8).unwrap_or(0);
                self.text.replace_range(b..b + old, glyph);
                Some(Op::Glyph { at, glyph })
            }
            None => {
                self.pending.insert(id.to_string(), glyph);
                None
            }
        }
    }

    /// Someone else replaced `nd` characters at `q0` with `ni`: what we
    /// remember moves along. An edit at or past the end is a draft
    /// being typed, which is theirs: the transcript ends where it did,
    /// and what is written next goes in before the draft.
    pub fn shift(&mut self, q0: usize, nd: usize, ni: usize) {
        let q1 = q0 + nd;
        if q0 >= self.len {
            return;
        }
        self.len = if q1 <= self.len { self.len + ni - nd } else { q0 + ni };
        self.anchors.retain(|_, p| {
            if *p < q0 {
                true
            } else if *p >= q1 {
                *p = *p + ni - nd;
                true
            } else {
                false
            }
        });
    }
}

fn byte_at(s: &str, ch: usize) -> usize {
    s.char_indices().nth(ch).map(|(i, _)| i).unwrap_or(s.len())
}

// ---- reading it --------------------------------------------------------------

/// A reader of one agent's transcript format.
pub trait Parser: Send {
    /// The items one line of the file says.
    fn line(&mut self, line: &str) -> Vec<Item>;
}

pub fn parser(kind: &str, cwd: &str, thoughts: bool) -> Box<dyn Parser> {
    match kind {
        "codex" => Box::new(Codex { cwd: cwd.to_string(), thoughts }),
        "muse" => Box::new(Muse { cwd: cwd.to_string(), thoughts }),
        "pi" => Box::new(Pi { cwd: cwd.to_string(), thoughts }),
        "agy" | "antigravity" => Box::new(Agy::new(cwd, thoughts)),
        _ => Box::new(Claude { cwd: cwd.to_string(), thoughts }),
    }
}

/// Claude Code's `~/.claude/projects/PROJ/SESSION.jsonl`: a line an
/// entry, `type` `user`, `assistant` or `system` with a `message` whose
/// content is a string or blocks (`text`, `thinking`, `tool_use`,
/// `tool_result`), and a good many entries of other types that are its
/// own bookkeeping. Subagents' entries (`isSidechain`) are theirs.
pub struct Claude {
    cwd: String,
    thoughts: bool,
}

impl Parser for Claude {
    fn line(&mut self, line: &str) -> Vec<Item> {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return Vec::new() };
        if v.get("isSidechain").and_then(Value::as_bool) == Some(true) {
            return Vec::new();
        }
        let mut out = Vec::new();
        match v.get("type").and_then(Value::as_str) {
            Some("user") => {
                if v.get("isMeta").and_then(Value::as_bool) == Some(true) {
                    return out;
                }
                match v.get("message").and_then(|m| m.get("content")) {
                    Some(Value::String(s)) => {
                        if let Some(t) = user_text(s) {
                            out.push(Item::User(t));
                        }
                    }
                    Some(Value::Array(blocks)) => {
                        for b in blocks {
                            match b.get("type").and_then(Value::as_str) {
                                Some("text") => {
                                    if let Some(t) = b.get("text").and_then(Value::as_str).and_then(user_text) {
                                        out.push(Item::User(t));
                                    }
                                }
                                Some("tool_result") => {
                                    let id = b.get("tool_use_id").and_then(Value::as_str).unwrap_or("").to_string();
                                    let ok = b.get("is_error").and_then(Value::as_bool) != Some(true);
                                    // an edit's result says where it landed: the
                                    // first line of its patch that is not context
                                    if let Some(h) = v.get("toolUseResult").and_then(|r| r.get("structuredPatch")).and_then(|p| p.get(0)) {
                                        let lead = h.get("lines").and_then(Value::as_array).map_or(0, |l| l.iter().take_while(|x| x.as_str().is_some_and(|x| x.starts_with(' '))).count());
                                        if let Some(start) = h.get("newStart").and_then(Value::as_u64) {
                                            out.push(Item::At { id: id.clone(), line: start as usize + lead });
                                        }
                                    }
                                    out.push(Item::Result { id, ok, text: blocks_text(b.get("content")) });
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            Some("assistant") => {
                let Some(blocks) = v.get("message").and_then(|m| m.get("content")).and_then(Value::as_array) else { return out };
                for b in blocks {
                    match b.get("type").and_then(Value::as_str) {
                        Some("text") => {
                            if let Some(t) = b.get("text").and_then(Value::as_str).filter(|t| !t.trim().is_empty()) {
                                out.push(Item::Agent(t.to_string()));
                            }
                        }
                        Some("thinking") if self.thoughts => {
                            if let Some(t) = b.get("thinking").and_then(Value::as_str).filter(|t| !t.trim().is_empty()) {
                                out.push(Item::Thought(t.to_string()));
                            }
                        }
                        Some("tool_use") => {
                            let name = b.get("name").and_then(Value::as_str).unwrap_or("tool");
                            let input = b.get("input").cloned().unwrap_or(Value::Null);
                            out.push(Item::Call { id: b.get("id").and_then(Value::as_str).unwrap_or("").to_string(), title: call_title(name, &input, &self.cwd), detail: call_detail(name, &input, &self.cwd), show: call_show(name, &input) });
                        }
                        _ => {}
                    }
                }
            }
            // what is typed while it works (steering, a prompt queued) is an
            // attachment, delivered into the turn going: the user's words as
            // any prompt's; a background task's word that it finished, said
            // in a line; another agent's message, not the user's, left out
            Some("attachment") => {
                let a = v.get("attachment");
                if a.and_then(|a| a.get("type")).and_then(Value::as_str) != Some("queued_command") {
                    return out;
                }
                let a = a.unwrap();
                let origin = a.get("origin").and_then(|o| o.get("kind")).and_then(Value::as_str);
                let mode = a.get("commandMode").and_then(Value::as_str);
                let text = match a.get("prompt") {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Array(blocks)) => blocks.iter().filter_map(|b| b.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n"),
                    _ => String::new(),
                };
                if origin == Some("human") && mode == Some("prompt") {
                    if let Some(t) = user_text(&text) {
                        out.push(Item::User(t));
                    }
                } else if mode == Some("task-notification") {
                    let tag = |name: &str| {
                        let a = text.find(&format!("<{name}>"))? + name.len() + 2;
                        let b = text[a..].find(&format!("</{name}>"))? + a;
                        Some(text[a..b].trim().to_string()).filter(|s| !s.is_empty())
                    };
                    let note = tag("summary").unwrap_or_else(|| format!("a background task {}", tag("status").unwrap_or_else(|| "finished".into())));
                    out.push(Item::Note(note));
                }
            }
            Some("system") if v.get("subtype").and_then(Value::as_str) == Some("api_error") => {
                let e = v.get("error");
                let what = e.and_then(|e| e.get("formatted").or_else(|| e.get("message"))).and_then(Value::as_str).unwrap_or("API error");
                out.push(Item::Note(format!("error: {what}")));
            }
            _ => {}
        }
        out
    }
}

/// The user's words with the machinery Claude Code wraps around them
/// taken off: the reminders it appends, the caveats it prepends, the
/// commands and images it stands in for. None when nothing is left.
fn user_text(s: &str) -> Option<String> {
    let t = s.trim();
    for skip in ["<local-command-stdout>", "<local-command-caveat>", "<command-name>", "<command-message>", "[Image", "<bash-input>", "<bash-stdout>", "<bash-stderr>", "<task-notification>", "<ci-monitor-event>"] {
        if t.starts_with(skip) {
            return None;
        }
    }
    let mut out = String::new();
    let mut rest = t;
    while let Some(i) = rest.find("<system-reminder>") {
        out.push_str(&rest[..i]);
        match rest[i..].find("</system-reminder>") {
            Some(j) => rest = &rest[i + j + "</system-reminder>".len()..],
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    let out = out.trim();
    if out.is_empty() {
        None
    } else {
        Some(out.to_string())
    }
}

/// The text of a result: a string, or blocks of text.
fn blocks_text(c: Option<&Value>) -> String {
    match c {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a.iter().filter_map(|b| b.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

/// Codex's `~/.codex/sessions/.../rollout-*.jsonl`: a line an entry
/// with a `type` and a `payload`. The `response_item`s are the
/// conversation as the model saw it -- messages, reasoning, function
/// calls and their outputs -- and the rest (`event_msg`,
/// `turn_context`, `session_meta`) says the same things again or
/// nothing the transcript wants.
pub struct Codex {
    cwd: String,
    thoughts: bool,
}

impl Parser for Codex {
    fn line(&mut self, line: &str) -> Vec<Item> {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return Vec::new() };
        let mut out = Vec::new();
        if v.get("type").and_then(Value::as_str) != Some("response_item") {
            return out;
        }
        let Some(p) = v.get("payload") else { return out };
        let s = |k: &str| p.get(k).and_then(Value::as_str);
        match s("type") {
            Some("message") => {
                let texts: Vec<&str> = p.get("content").and_then(Value::as_array).map(|a| a.iter().filter_map(|b| b.get("text").and_then(Value::as_str)).collect()).unwrap_or_default();
                let text = texts.join("\n");
                match s("role") {
                    Some("user") => {
                        if let Some(t) = codex_user_text(&text) {
                            out.push(Item::User(t));
                        }
                    }
                    Some("assistant") if !text.trim().is_empty() => out.push(Item::Agent(text)),
                    _ => {}
                }
            }
            Some("reasoning") if self.thoughts => {
                let texts: Vec<&str> = p.get("summary").and_then(Value::as_array).map(|a| a.iter().filter_map(|b| b.get("text").and_then(Value::as_str)).collect()).unwrap_or_default();
                let text = texts.join("\n");
                if !text.trim().is_empty() {
                    out.push(Item::Thought(text));
                }
            }
            Some("function_call") => {
                let name = s("name").unwrap_or("tool");
                let args: Value = s("arguments").and_then(|a| serde_json::from_str(a).ok()).unwrap_or(Value::Null);
                out.push(Item::Call { id: s("call_id").unwrap_or("").to_string(), title: call_title(name, &args, &self.cwd), detail: call_detail(name, &args, &self.cwd), show: call_show(name, &args) });
            }
            Some("custom_tool_call") => {
                let name = s("name").unwrap_or("tool");
                let args = serde_json::json!({ "input": s("input").unwrap_or("") });
                out.push(Item::Call { id: s("call_id").unwrap_or("").to_string(), title: call_title(name, &args, &self.cwd), detail: call_detail(name, &args, &self.cwd), show: call_show(name, &args) });
            }
            Some("local_shell_call") => {
                let args = p.get("action").cloned().unwrap_or(Value::Null);
                let id = s("call_id").or_else(|| s("id")).unwrap_or("").to_string();
                out.push(Item::Call { id, title: call_title("shell", &args, &self.cwd), detail: call_detail("shell", &args, &self.cwd), show: call_show("shell", &args) });
            }
            Some("function_call_output") | Some("custom_tool_call_output") => {
                let raw = s("output").unwrap_or("");
                // a shell's output comes wrapped, with how it ended
                let (ok, text) = match serde_json::from_str::<Value>(raw) {
                    Ok(o) if o.is_object() => {
                        let code = o.get("metadata").and_then(|m| m.get("exit_code")).and_then(Value::as_i64);
                        (code.map_or(true, |c| c == 0), o.get("output").and_then(Value::as_str).unwrap_or(raw).to_string())
                    }
                    _ => (true, raw.to_string()),
                };
                out.push(Item::Result { id: s("call_id").unwrap_or("").to_string(), ok, text });
            }
            _ => {}
        }
        out
    }
}

/// Codex puts its own instructions and the environment before the
/// user in messages of the user's role.
fn codex_user_text(s: &str) -> Option<String> {
    let t = s.trim();
    for skip in ["<environment_context>", "<user_instructions>", "<permissions instructions>", "# AGENTS.md", "<turn_aborted>", "<INSTRUCTIONS>", "<system_message>"] {
        if t.starts_with(skip) {
            return None;
        }
    }
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

/// Muse's `sessions/YYYY/MM/DD/ID/session.jsonl`: a line an
/// event-log envelope, `payload_type` saying what of, and for
/// `runtime.session` an `event.kind` saying which of those. The
/// conversation is the run's: a prompt `started`, messages and tool
/// calls committed, and their results in batches. The rest is the
/// runtime's own bookkeeping -- tasks beginning and ending, hooks
/// running, reminders proposed -- and the transcript wants none of it.
pub struct Muse {
    cwd: String,
    thoughts: bool,
}

impl Parser for Muse {
    fn line(&mut self, line: &str) -> Vec<Item> {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return Vec::new() };
        if v.get("payload_type").and_then(Value::as_str) != Some("runtime.session") {
            return Vec::new();
        }
        let payload = v.get("payload");
        let ev = payload.and_then(|p| p.get("event"));
        let kind = ev.and_then(|e| e.get("kind")).and_then(Value::as_str);
        let mut out = Vec::new();
        match kind {
            Some("started") => {
                // a run's start is a prompt; a task's has none to give
                if payload.and_then(|p| p.get("kind")).and_then(Value::as_str) == Some("run") {
                    if let Some(t) = ev.and_then(|e| e.get("prompt")).and_then(Value::as_str).filter(|t| !t.trim().is_empty()) {
                        out.push(Item::User(t.to_string()));
                    }
                }
            }
            Some("inbox_item_queued") => {
                // a prompt typed while a run was going; only the user's
                // own steering is the user's words
                let steer = ev.and_then(|e| e.get("source")).and_then(|s| s.get("source")).and_then(Value::as_str) == Some("user_steer");
                if steer {
                    let t = ev
                        .and_then(|e| e.get("payload")).and_then(|p| p.get("prompt")).and_then(Value::as_str)
                        .or_else(|| ev.and_then(|e| e.get("body")).and_then(Value::as_str));
                    if let Some(t) = t.filter(|t| !t.trim().is_empty()) {
                        out.push(Item::User(t.to_string()));
                    }
                }
            }
            Some("assistant_message_committed") => {
                if let Some(t) = ev.and_then(|e| e.get("text")).and_then(Value::as_str).filter(|t| !t.trim().is_empty()) {
                    out.push(Item::Agent(t.to_string()));
                }
            }
            Some("reasoning_committed") if self.thoughts => {
                if let Some(t) = ev.and_then(|e| e.get("text")).and_then(Value::as_str).filter(|t| !t.trim().is_empty()) {
                    out.push(Item::Thought(t.to_string()));
                }
            }
            Some("assistant_tool_calls_committed") => {
                for tc in ev.and_then(|e| e.get("tool_calls")).and_then(Value::as_array).into_iter().flatten() {
                    let name = tc.get("name").and_then(Value::as_str).unwrap_or("tool");
                    let args = match tc.get("args") {
                        Some(Value::String(a)) => serde_json::from_str(a).unwrap_or(Value::Null),
                        Some(a) => a.clone(),
                        None => Value::Null,
                    };
                    out.push(Item::Call { id: tc.get("call_id").and_then(Value::as_str).unwrap_or("").to_string(), title: call_title(name, &args, &self.cwd), detail: call_detail(name, &args, &self.cwd), show: call_show(name, &args) });
                }
            }
            Some("tool_result_batch_committed") => {
                for r in ev.and_then(|e| e.get("results")).and_then(Value::as_array).into_iter().flatten() {
                    let text = match r.get("text") {
                        Some(Value::String(s)) => s.clone(),
                        Some(t) => t.to_string(),
                        None => String::new(),
                    };
                    out.push(Item::Result { id: r.get("tool_call_id").and_then(Value::as_str).unwrap_or("").to_string(), ok: result_ok(&text), text: result_text(&text) });
                }
            }
            _ => {}
        }
        out
    }
}

/// pi's `~/.pi/agent/sessions/--DIR--/TIME_ID.jsonl`: a line an entry,
/// the first the session's header. The conversation is the `message`
/// entries, each an `AgentMessage`: the user's, the assistant's (text,
/// thinking, tool calls), a tool's result, or a command the user ran
/// with `!`. The rest -- a model changed, a label, an extension's own
/// state -- is pi's bookkeeping. The entries are a tree, and a branch
/// taken with `/tree` is read as it was written, after what it left.
pub struct Pi {
    cwd: String,
    thoughts: bool,
}

impl Parser for Pi {
    fn line(&mut self, line: &str) -> Vec<Item> {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return Vec::new() };
        let mut out = Vec::new();
        if v.get("type").and_then(Value::as_str) != Some("message") {
            return out;
        }
        let Some(m) = v.get("message") else { return out };
        let s = |k: &str| m.get(k).and_then(Value::as_str);
        match s("role") {
            Some("user") => {
                let t = blocks_text(m.get("content"));
                if !t.trim().is_empty() {
                    out.push(Item::User(t.trim().to_string()));
                }
            }
            Some("assistant") => {
                for b in m.get("content").and_then(Value::as_array).into_iter().flatten() {
                    let bs = |k: &str| b.get(k).and_then(Value::as_str);
                    match bs("type") {
                        Some("text") => {
                            if let Some(t) = bs("text").filter(|t| !t.trim().is_empty()) {
                                out.push(Item::Agent(t.to_string()));
                            }
                        }
                        Some("thinking") if self.thoughts => {
                            if let Some(t) = bs("thinking").filter(|t| !t.trim().is_empty()) {
                                out.push(Item::Thought(t.to_string()));
                            }
                        }
                        Some("toolCall") => {
                            let name = bs("name").unwrap_or("tool");
                            let args = b.get("arguments").cloned().unwrap_or(Value::Null);
                            out.push(Item::Call { id: bs("id").unwrap_or("").to_string(), title: call_title(name, &args, &self.cwd), detail: call_detail(name, &args, &self.cwd), show: call_show(name, &args) });
                        }
                        _ => {}
                    }
                }
                if s("stopReason") == Some("error") {
                    out.push(Item::Note(format!("error: {}", s("errorMessage").unwrap_or("API error"))));
                }
            }
            Some("toolResult") => {
                let ok = m.get("isError").and_then(Value::as_bool) != Some(true);
                out.push(Item::Result { id: s("toolCallId").unwrap_or("").to_string(), ok, text: blocks_text(m.get("content")) });
            }
            // the user's own `!`: a call and its result, made by nobody
            Some("bashExecution") => {
                let id = v.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                let cmd = s("command").unwrap_or("");
                let args = serde_json::json!({ "command": cmd });
                out.push(Item::Call { id: id.clone(), title: format!("! {}", cmd.lines().next().unwrap_or("").trim()), detail: call_detail("bash", &args, &self.cwd), show: call_show("bash", &args) });
                let ok = m.get("exitCode").and_then(Value::as_i64).map_or(true, |c| c == 0) && m.get("cancelled").and_then(Value::as_bool) != Some(true);
                out.push(Item::Result { id, ok, text: s("output").unwrap_or("").to_string() });
            }
            _ => {}
        }
        out
    }
}

/// Antigravity's `~/.gemini/antigravity-cli/brain/ID/.system_generated/logs/transcript.jsonl`:
/// a line a step (`step_index`, `source`, `type`, `status`). `USER_INPUT`
/// carries the user's prompt (wrapped in `<USER_REQUEST>`),
/// `PLANNER_RESPONSE` carries the model's `thinking`, `content` (or
/// `response`) and `tool_calls` (whose string args are JSON-encoded),
/// and the tool results follow as `GENERIC` steps at `step_index + 1 + k`,
/// matching `stepIdx` in its hooks.
pub struct Agy {
    cwd: String,
    thoughts: bool,
}

impl Agy {
    pub fn new(cwd: &str, thoughts: bool) -> Agy {
        Agy { cwd: cwd.to_string(), thoughts }
    }
}

impl Parser for Agy {
    fn line(&mut self, line: &str) -> Vec<Item> {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return Vec::new() };
        let s = |k: &str| v.get(k).and_then(Value::as_str);
        let step = v.get("step_index").and_then(Value::as_u64);
        let mut out = Vec::new();
        match s("type") {
            Some("USER_INPUT") => {
                if let Some(t) = s("content").and_then(agy_user_text) {
                    out.push(Item::User(t));
                }
            }
            Some("PLANNER_RESPONSE") => {
                if self.thoughts {
                    if let Some(t) = s("thinking").filter(|t| !t.trim().is_empty()) {
                        out.push(Item::Thought(t.trim().to_string()));
                    }
                }
                if let Some(t) = s("content").or_else(|| s("response")).filter(|t| !t.trim().is_empty()) {
                    out.push(Item::Agent(t.trim().to_string()));
                }
                for (k, tc) in v.get("tool_calls").and_then(Value::as_array).into_iter().flatten().enumerate() {
                    let name = tc.get("name").and_then(Value::as_str).unwrap_or("tool");
                    let args = unwrap_agy_args(tc.get("args"));
                    let id = match step {
                        Some(idx) => format!("step-{}", idx + 1 + k as u64),
                        None => tc.get("id").and_then(Value::as_str).unwrap_or("").to_string(),
                    };
                    out.push(Item::Call { id, title: call_title(name, &args, &self.cwd), detail: call_detail(name, &args, &self.cwd), show: call_show(name, &args) });
                }
                if s("status") == Some("ERROR") || s("error").is_some_and(|e| !e.trim().is_empty()) {
                    let what = s("error").filter(|e| !e.trim().is_empty()).unwrap_or("error");
                    out.push(Item::Note(format!("error: {}", what.trim())));
                }
            }
            Some("ERROR_MESSAGE") => {
                let what = s("error").or_else(|| s("content")).filter(|e| !e.trim().is_empty()).unwrap_or("error");
                out.push(Item::Note(format!("error: {}", what.trim())));
            }
            Some("SYSTEM_MESSAGE") | None => {}
            Some(_) if s("source") == Some("MODEL") => {
                let id = step.map(|idx| format!("step-{idx}")).unwrap_or_default();
                let err = s("error").filter(|e| !e.trim().is_empty());
                let body = strip_agy_timestamps(s("content").unwrap_or(""));
                let ok = s("status") != Some("ERROR") && err.is_none() && !exited_nonzero(&body);
                let text = if !body.is_empty() { body } else { err.unwrap_or("").to_string() };
                out.push(Item::Result { id, ok, text });
            }
            Some(_) => {}
        }
        out
    }
}

/// The user's prompt out of an Antigravity `USER_INPUT` step or
/// `lastUserInput`: the text inside `<USER_REQUEST>...</USER_REQUEST>`
/// when wrapped, else the text with metadata blocks stripped.
pub(crate) fn agy_user_text(s: &str) -> Option<String> {
    if let Some(a) = s.find("<USER_REQUEST>") {
        let rest = &s[a + "<USER_REQUEST>".len()..];
        let body = match rest.find("</USER_REQUEST>") {
            Some(b) => &rest[..b],
            None => rest,
        };
        let t = body.trim();
        return if t.is_empty() { None } else { Some(t.to_string()) };
    }
    let mut text = s.to_string();
    for tag in ["ADDITIONAL_METADATA", "USER_SETTINGS_CHANGE", "SYSTEM_MESSAGE"] {
        let open = format!("<{tag}>");
        let close = format!("</{tag}>");
        while let Some(i) = text.find(&open) {
            match text[i..].find(&close) {
                Some(j) => text.replace_range(i..i + j + close.len(), ""),
                None => {
                    text.truncate(i);
                    break;
                }
            }
        }
    }
    let t = text.trim();
    if t.is_empty() { None } else { Some(t.to_string()) }
}

/// Antigravity serializes each value in `tool_calls[].args` as a JSON
/// string (`"\"/etc/hosts\""`): unwrap JSON-encoded values back to JSON.
fn unwrap_agy_args(v: Option<&Value>) -> Value {
    let Some(Value::Object(map)) = v else {
        return v.cloned().unwrap_or(Value::Null);
    };
    let mut out = serde_json::Map::with_capacity(map.len());
    for (k, val) in map {
        let decoded = match val {
            Value::String(s) if s.starts_with('"') || s.starts_with('[') || s.starts_with('{') => serde_json::from_str::<Value>(s).unwrap_or_else(|_| val.clone()),
            _ => val.clone(),
        };
        out.insert(k.clone(), decoded);
    }
    Value::Object(out)
}

/// Drop the repeated `Created At:` / `Completed At:` headers Antigravity
/// prepends to tool results.
fn strip_agy_timestamps(s: &str) -> String {
    let mut rest = s;
    loop {
        let trimmed = rest.trim_start_matches(['\r', '\n']);
        if trimmed.starts_with("Created At: ") || trimmed.starts_with("Completed At: ") {
            rest = match trimmed.find('\n') {
                Some(i) => &trimmed[i + 1..],
                None => "",
            };
        } else {
            return trimmed.to_string();
        }
    }
}

fn exited_nonzero(s: &str) -> bool {
    s.lines().take(5).any(|l| {
        l.trim()
            .strip_prefix("Command exited with code ")
            .and_then(|r| r.trim_end_matches('.').parse::<i64>().ok())
            .is_some_and(|c| c != 0)
    })
}

/// A result as shown: a tool's envelope -- a shell's, with the output
/// in it -- is unwrapped to what it said.
fn result_text(text: &str) -> String {
    if let Ok(Value::Object(o)) = serde_json::from_str::<Value>(text) {
        if let Some(Value::String(out)) = o.get("output") {
            return out.clone();
        }
    }
    text.to_string()
}

/// Whether a result went well: a shell says its exit code, and the
/// rest are taken as they come.
fn result_ok(text: &str) -> bool {
    if let Ok(Value::Object(o)) = serde_json::from_str::<Value>(text) {
        if let Some(code) = o.get("exit_code").and_then(Value::as_i64) {
            return code == 0;
        }
    }
    true
}

/// Where the transcript of an agent's session is: what its hooks said,
/// as a path.
pub fn transcript_path(p: Option<&str>) -> Option<&Path> {
    p.filter(|p| !p.is_empty()).map(Path::new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_call_was_is_its_command_whole_or_its_diff() {
        use serde_json::json;
        // the command, whatever the title says of it
        assert_eq!(call_show("Bash", &json!({"command": "ls\npwd", "description": "List"})), Show::Command("ls\npwd".into()));
        assert_eq!(call_show("shell", &json!({"command": ["bash", "-lc", "cargo test"]})), Show::Command("bash -lc cargo test".into()));
        assert_eq!(call_show("run_command", &json!({"CommandLine": "make", "toolSummary": "Build"})), Show::Command("make".into()));
        assert_eq!(call_show("Bash", &json!({"command": " "})), Show::Nothing);
        // an edit, what went and what came; a patch, its lines
        assert_eq!(call_show("Edit", &json!({"old_string": "a\nb\nc", "new_string": "a\nB\nc"})), Show::Diff { lines: vec!["-b".into(), "+B".into()], more: 0 });
        assert_eq!(call_show("edit", &json!({"edits": [{"oldText": "x", "newText": "y"}, {"oldText": "p", "newText": "q"}]})), Show::Diff { lines: vec!["-x".into(), "+y".into(), "-p".into(), "+q".into()], more: 0 });
        assert_eq!(call_show("apply_patch", &json!({"patch": "*** Begin Patch\n*** Update File: a.rs\n-x\n+y\n*** End Patch"})), Show::Diff { lines: vec!["*** Update File: a.rs".into(), "-x".into(), "+y".into()], more: 0 });
        let old: String = (0..20).map(|i| format!("o{i}\n")).collect();
        assert!(matches!(call_show("Edit", &json!({"old_string": old, "new_string": "n"})), Show::Diff { lines, more: 8 } if lines.len() == 13));
        // a plan, its steps as they stand
        assert_eq!(call_show("TodoWrite", &json!({"todos": [{"content": "read", "status": "completed"}, {"content": "fix", "status": "in_progress"}, {"text": "test", "status": "pending"}]})), Show::Plan(vec![(Step::Done, "read".into()), (Step::Doing, "fix".into()), (Step::Todo, "test".into())]));
        assert_eq!(call_show("update_plan", &json!({"plan": [{"step": "read", "status": "completed"}, {"step": "fix"}]})), Show::Plan(vec![(Step::Done, "read".into()), (Step::Todo, "fix".into())]));
        assert_eq!(call_show("TodoWrite", &json!({"todos": []})), Show::Nothing);
        // the rest is said by its title
        assert_eq!(call_show("Read", &json!({"file_path": "/etc/hosts"})), Show::Nothing);
        assert_eq!(call_show("Write", &json!({"file_path": "a", "content": "x"})), Show::Nothing);
    }

    #[test]
    fn claudes_edit_says_where_it_landed_with_its_result() {
        let mut p = Claude { cwd: "/p".into(), thoughts: false };
        let call = p.line(r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Edit","input":{"file_path":"/p/a.rs","old_string":"x","new_string":"y"}}]}}"#);
        assert_eq!(call, vec![Item::Call { id: "t1".into(), title: "Edit: a.rs".into(), detail: vec!["+1 -1".into(), "-x".into(), "+y".into()], show: Show::Diff { lines: vec!["-x".into(), "+y".into()], more: 0 } }]);
        // the first line of its patch that is not context
        let done = p.line(r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]},"toolUseResult":{"filePath":"/p/a.rs","structuredPatch":[{"oldStart":40,"oldLines":7,"newStart":40,"newLines":7,"lines":[" a"," b"," c","-x","+y"," d"]}]}}"#);
        assert_eq!(done, vec![Item::At { id: "t1".into(), line: 43 }, Item::Result { id: "t1".into(), ok: true, text: "ok".into() }]);
        // a result that is no edit's says none
        let read = p.line(r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t2","content":"ok"}]},"toolUseResult":{"file":{}}}"#);
        assert_eq!(read, vec![Item::Result { id: "t2".into(), ok: true, text: "ok".into() }]);
    }

    #[test]
    fn a_call_is_titled_in_the_agents_words_or_by_the_thing_itself() {
        let cwd = "/home/me/proj";
        assert_eq!(call_title("Bash", &serde_json::json!({"command": "ls\npwd", "description": "List"}), cwd), "Bash: List");
        assert_eq!(call_title("Bash", &serde_json::json!({"command": "ls -la\npwd"}), cwd), "Bash: ls -la");
        assert_eq!(call_title("Edit", &serde_json::json!({"file_path": "/home/me/proj/src/a.rs"}), cwd), "Edit: src/a.rs");
        assert_eq!(call_title("Read", &serde_json::json!({"file_path": "/etc/hosts"}), cwd), "Read: /etc/hosts");
        assert_eq!(call_title("Grep", &serde_json::json!({"pattern": "fn main", "path": "/home/me/proj/src"}), cwd), "Grep: fn main in src");
        assert_eq!(call_title("shell", &serde_json::json!({"command": ["bash", "-lc", "cargo test"]}), cwd), "shell: bash -lc cargo test");
        assert_eq!(call_title("apply_patch", &serde_json::json!({"patch": "*** Begin Patch\n*** Update File: a.rs\n-x\n+y\n*** Add File: b.rs\n+z\n*** End Patch"}), cwd), "apply_patch: a.rs, b.rs");
        assert_eq!(call_title("mcp__x__y", &serde_json::json!({"query": "q"}), cwd), "mcp__x__y: q");
        assert_eq!(call_title("Weird", &serde_json::json!({}), cwd), "Weird");
        let d = call_detail("Edit", &serde_json::json!({"old_string": "a\nb\nc", "new_string": "a\nB\nc"}), cwd);
        assert_eq!(d, vec!["+1 -1", "-b", "+B"]);
        let d = call_detail("Bash", &serde_json::json!({"command": "ls\npwd", "description": "List"}), cwd);
        assert_eq!(d, vec!["ls", "pwd"]);
        assert_eq!(call_detail("Bash", &serde_json::json!({"command": "ls"}), cwd), Vec::<String>::new());
        // and Muse's, in its own words
        assert_eq!(call_title("bash", &serde_json::json!({"command": "cargo test", "description": "Test"}), cwd), "bash: Test");
        assert_eq!(call_title("bash", &serde_json::json!({"command": "ls"}), cwd), "bash: ls");
        assert_eq!(call_title("read_file", &serde_json::json!({"path": "/home/me/proj/src/a.rs"}), cwd), "read_file: src/a.rs");
        assert_eq!(call_title("write_file", &serde_json::json!({"path": "notes.txt", "content": "hi\n"}), cwd), "write_file: notes.txt");
        assert_eq!(call_title("search", &serde_json::json!({"pattern": "fn main", "paths": ["src", "tests"]}), cwd), "search: fn main in src, tests");
        assert_eq!(call_title("search", &serde_json::json!({"pattern": "fn main"}), cwd), "search: fn main");
        assert_eq!(call_title("subagent_spawn", &serde_json::json!({"task_name": "shell-probe", "objective": "run it"}), cwd), "subagent_spawn: shell-probe");
        assert_eq!(call_title("submit_result", &serde_json::json!({"text": "sub-agent-works"}), cwd), "submit_result: sub-agent-works");
        assert_eq!(call_title("write_todos", &serde_json::json!({"todos": []}), cwd), "write_todos: plan");
        let d = call_detail("edit_file", &serde_json::json!({"path": "a.rs", "find": "a\nb", "replace": "a\nB"}), cwd);
        assert_eq!(d, vec!["+1 -1", "-b", "+B"]);
        let d = call_detail("write_file", &serde_json::json!({"path": "n", "content": "a\nb\n"}), cwd);
        assert_eq!(d, vec!["+2 lines"]);
        let d = call_detail("write_todos", &serde_json::json!({"todos": [{"text": "a", "status": "completed"}, {"text": "b", "status": "in_progress"}]}), cwd);
        assert_eq!(d, vec!["[x] a", "[~] b"]);
        let d = call_detail("subagent_spawn", &serde_json::json!({"objective": "one\ntwo"}), cwd);
        assert_eq!(d, vec!["one", "two"]);
        // a result in an envelope is unwrapped, and a shell says how it ended
        assert_eq!(result_text("{\"output\":\"hi\\n\",\"exit_code\":0}"), "hi\n");
        assert_eq!(result_text("wrote 22 bytes"), "wrote 22 bytes");
        assert!(result_ok("{\"output\":\"hi\",\"exit_code\":0}"));
        assert!(!result_ok("{\"output\":\"000\",\"exit_code\":6}"));
        assert!(result_ok("wrote 22 bytes"));
    }

    #[test]
    fn a_title_is_one_line_and_a_short_one() {
        assert_eq!(brief("hello"), "hello");
        assert_eq!(brief("one\ntwo"), "one…");
        assert_eq!(brief("\n\nfirst real line\nmore"), "first real line…");
        let long = "x".repeat(100);
        assert_eq!(brief(&long).chars().count(), 77);
    }

    #[test]
    fn a_claude_transcript_reads_as_the_conversation() {
        let mut p = Claude { cwd: "/home/me/proj".into(), thoughts: false };
        let mut w = Writer::new();
        let lines = [
            r#"{"type":"user","message":{"role":"user","content":"what is in hosts?\n\n<system-reminder>\nsecret\n</system-reminder>"},"uuid":"u1"}"#,
            r#"{"type":"attachment","attachment":{"type":"environment"}}"#,
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"thinking","thinking":"hmm"}]}}"#,
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"I'll take a look."}]}}"#,
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":"/etc/hosts"}}]}}"#,
            r#"{"type":"user","isSidechain":true,"message":{"role":"user","content":"a subagent's"}}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"127.0.0.1 localhost\n::1 localhost","is_error":false}]}}"#,
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"It names localhost.\n"}]}}"#,
            r#"{"type":"user","isMeta":true,"message":{"role":"user","content":"Continue from where you left off."}}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"thanks"}]}}"#,
        ];
        let mut ops = Vec::new();
        for l in lines {
            for it in p.line(l) {
                ops.extend(w.item(&it));
            }
        }
        assert_eq!(w.text, "~\n\nwhat is in hosts?\n\n• I'll take a look.\n✓ Read: /etc/hosts\n    127.0.0.1 localhost\n    ::1 localhost\n• It names localhost.\n\n~\n\nthanks\n\n");
        assert_eq!(w.len, w.text.chars().count());
        // the glyph was written over in place, once the result came
        assert!(ops.iter().any(|o| matches!(o, Op::Glyph { glyph: "✓", .. })), "{ops:?}");
        // the appended text, put together, is the text
        let appended: String = ops.iter().filter_map(|o| match o {
            Op::Append { text, .. } => Some(text.replace('✓', "⋯")),
            _ => None,
        }).collect();
        assert_eq!(appended, w.text.replace('✓', "⋯"));
    }

    #[test]
    fn a_glyph_for_a_call_not_yet_written_waits_for_it() {
        let mut w = Writer::new();
        assert_eq!(w.glyph("t1", "▶"), None);
        let ops = w.item(&Item::Call { id: "t1".into(), title: "Bash: ls".into(), detail: vec![], show: Show::Nothing });
        assert_eq!(ops, vec![Op::Append { at: 0, text: "▶ Bash: ls\n".into() }]);
        assert_eq!(w.glyph("t1", "?"), Some(Op::Glyph { at: 0, glyph: "?" }));
        assert_eq!(w.text, "? Bash: ls\n");
        // an edit before it by someone else moves the anchor
        w.shift(0, 0, 3);
        assert_eq!(w.glyph("t1", "✗"), Some(Op::Glyph { at: 3, glyph: "✗" }));
        assert_eq!(w.len, 14);
        // a draft typed at the end is not the transcript's: it ends where it did
        w.shift(14, 0, 5);
        assert_eq!(w.len, 14);
        let ops = w.item(&Item::Agent("hi".into()));
        assert_eq!(ops, vec![Op::Append { at: 14, text: "• hi\n".into() }]);
    }

    #[test]
    fn a_codex_rollout_reads_as_the_conversation() {
        let mut p = Codex { cwd: "/home/me/proj".into(), thoughts: true };
        let mut w = Writer::new();
        let lines = [
            r#"{"timestamp":"t","type":"session_meta","payload":{"id":"x","cwd":"/home/me/proj"}}"#,
            r#"{"timestamp":"t","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>...</environment_context>"}]}}"#,
            r#"{"timestamp":"t","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"run the tests"}]}}"#,
            r#"{"timestamp":"t","type":"event_msg","payload":{"type":"user_message","message":"run the tests"}}"#,
            r#"{"timestamp":"t","type":"response_item","payload":{"type":"reasoning","summary":[{"type":"summary_text","text":"Running cargo test"}]}}"#,
            r#"{"timestamp":"t","type":"response_item","payload":{"type":"function_call","name":"shell","arguments":"{\"command\":[\"bash\",\"-lc\",\"cargo test\"]}","call_id":"c1"}}"#,
            r#"{"timestamp":"t","type":"response_item","payload":{"type":"function_call_output","call_id":"c1","output":"{\"output\":\"test result: ok\",\"metadata\":{\"exit_code\":0}}"}}"#,
            r#"{"timestamp":"t","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"All green."}]}}"#,
        ];
        for l in lines {
            for it in p.line(l) {
                w.item(&it);
            }
        }
        assert_eq!(w.text, "~\n\nrun the tests\n\n  · Running cargo test\n✓ shell: bash -lc cargo test\n    test result: ok\n• All green.\n");
    }

    #[test]
    fn a_muse_log_reads_as_the_conversation() {
        let mut p = Muse { cwd: "/home/me/proj".into(), thoughts: true };
        let mut w = Writer::new();
        let lines = [
            r#"{"payload_type":"runtime.session.metadata","payload":{"record":{"workspace_root":"/home/me/proj"}}}"#,
            r#"{"payload_type":"runtime.session","payload":{"kind":"task","event":{"kind":"started","task_id":"t0"}}}"#,
            r#"{"payload_type":"runtime.session","payload":{"kind":"run","run_id":"r1","event":{"kind":"started","prompt":"run the tests"}}}"#,
            r#"{"payload_type":"runtime.session","payload":{"kind":"run","run_id":"r1","event":{"kind":"hook_run_started"}}}"#,
            r#"{"payload_type":"runtime.session","payload":{"kind":"run","run_id":"r1","event":{"kind":"reasoning_committed","text":"Running cargo test"}}}"#,
            r#"{"payload_type":"runtime.session","payload":{"kind":"run","run_id":"r1","event":{"kind":"assistant_tool_calls_committed","tool_calls":[{"name":"bash","args":"{\"command\":\"cargo test\",\"description\":\"Test\"}","call_id":"c1"}]}}}"#,
            r#"{"payload_type":"runtime.session","payload":{"kind":"task","event":{"kind":"output","chunk":"x"}}}"#,
            r#"{"payload_type":"runtime.session","payload":{"kind":"run","run_id":"r1","event":{"kind":"tool_result_batch_committed","results":[{"tool_call_id":"c1","text":"{\"output\":\"test result: ok\",\"exit_code\":0}"}]}}}"#,
            r#"{"payload_type":"runtime.session","payload":{"kind":"run","run_id":"r1","event":{"kind":"assistant_tool_calls_committed","tool_calls":[{"name":"read_file","args":{"path":"src/a.rs"},"call_id":"c2"}]}}}"#,
            r#"{"payload_type":"runtime.session","payload":{"kind":"run","run_id":"r1","event":{"kind":"tool_result_batch_committed","results":[{"tool_call_id":"c2","text":"fn main() {}"}]}}}"#,
            r#"{"payload_type":"runtime.session","payload":{"kind":"run","run_id":"r1","event":{"kind":"assistant_message_committed","text":"All green."}}}"#,
            r#"{"payload_type":"runtime.session","payload":{"kind":"run","run_id":"r1","event":{"kind":"terminal","terminal":"completed"}}}"#,
            r#"{"payload_type":"session.end","payload":{"record":{"exit_reason":"clean"}}}"#,
        ];
        for l in lines {
            for it in p.line(l) {
                w.item(&it);
            }
        }
        assert_eq!(w.text, "~\n\nrun the tests\n\n  · Running cargo test\n✓ bash: Test\n    cargo test\n    test result: ok\n✓ read_file: src/a.rs\n    fn main() {}\n• All green.\n");
        // a steered prompt is the user's; anything else queued is not
        let mut p = Muse { cwd: "/x".into(), thoughts: false };
        let items = p.line(r#"{"payload_type":"runtime.session","payload":{"event":{"kind":"inbox_item_queued","source":{"source":"user_steer"},"payload":{"prompt":"wait, first this"}}}}"#);
        assert_eq!(items, vec![Item::User("wait, first this".into())]);
        let items = p.line(r#"{"payload_type":"runtime.session","payload":{"event":{"kind":"inbox_item_queued","source":{"source":"cron"},"body":"scheduled"}}}"#);
        assert!(items.is_empty());
        // without thoughts the thinking is not shown
        let items = p.line(r#"{"payload_type":"runtime.session","payload":{"event":{"kind":"reasoning_committed","text":"hmm"}}}"#);
        assert!(items.is_empty());
    }

    #[test]
    fn a_pi_session_reads_as_the_conversation() {
        let mut p = Pi { cwd: "/home/me/proj".into(), thoughts: true };
        let mut w = Writer::new();
        let lines = [
            r#"{"type":"session","version":3,"id":"7f3e9a10-1111","timestamp":"2026-10-24T10:00:00.000Z","cwd":"/home/me/proj"}"#,
            r#"{"type":"model_change","id":"a0","parentId":null,"timestamp":"2026-10-24T10:00:00.000Z","provider":"anthropic","modelId":"claude-opus-5-5"}"#,
            r#"{"type":"message","id":"a1","parentId":"a0","timestamp":"2026-10-24T10:00:01.000Z","message":{"role":"user","content":[{"type":"text","text":"fix the typo"}],"timestamp":1}}"#,
            r#"{"type":"message","id":"a2","parentId":"a1","timestamp":"2026-10-24T10:00:02.000Z","message":{"role":"assistant","content":[{"type":"thinking","thinking":"Find it first"},{"type":"toolCall","id":"call_1","name":"read","arguments":{"path":"/home/me/proj/README.md"}}],"stopReason":"toolUse","timestamp":2}}"#,
            r#"{"type":"message","id":"a3","parentId":"a2","timestamp":"2026-10-24T10:00:03.000Z","message":{"role":"toolResult","toolCallId":"call_1","toolName":"read","content":[{"type":"text","text":"teh end"}],"isError":false,"timestamp":3}}"#,
            r#"{"type":"message","id":"a4","parentId":"a3","timestamp":"2026-10-24T10:00:04.000Z","message":{"role":"assistant","content":[{"type":"toolCall","id":"call_2","name":"edit","arguments":{"path":"README.md","edits":[{"oldText":"teh end","newText":"the end"}]}}],"stopReason":"toolUse","timestamp":4}}"#,
            r#"{"type":"message","id":"a5","parentId":"a4","timestamp":"2026-10-24T10:00:05.000Z","message":{"role":"toolResult","toolCallId":"call_2","toolName":"edit","content":[{"type":"text","text":"no match"}],"isError":true,"timestamp":5}}"#,
            r#"{"type":"message","id":"a6","parentId":"a5","timestamp":"2026-10-24T10:00:06.000Z","message":{"role":"assistant","content":[{"type":"text","text":"Fixed."}],"stopReason":"stop","timestamp":6}}"#,
            r#"{"type":"message","id":"a7","parentId":"a6","timestamp":"2026-10-24T10:00:07.000Z","message":{"role":"bashExecution","command":"git diff --stat","output":"1 file changed","exitCode":0,"cancelled":false,"truncated":false,"timestamp":7}}"#,
            r#"{"type":"message","id":"a8","parentId":"a7","timestamp":"2026-10-24T10:00:08.000Z","message":{"role":"user","content":"and again"}}"#,
            r#"{"type":"message","id":"a9","parentId":"a8","timestamp":"2026-10-24T10:00:09.000Z","message":{"role":"assistant","content":[],"stopReason":"error","errorMessage":"overloaded","timestamp":9}}"#,
        ];
        for l in lines {
            for it in p.line(l) {
                w.item(&it);
            }
        }
        assert_eq!(
            w.text,
            "~\n\nfix the typo\n\n  · Find it first\n✓ read: README.md\n    teh end\n✗ edit: README.md\n    +1 -1\n    -teh end\n    +the end\n    no match\n• Fixed.\n✓ ! git diff --stat\n    1 file changed\n\n~\n\nand again\n\n– error: overloaded\n"
        );
        // without thoughts the thinking is not shown
        let mut p = Pi { cwd: "/x".into(), thoughts: false };
        assert!(p.line(r#"{"type":"message","message":{"role":"assistant","content":[{"type":"thinking","thinking":"hmm"}],"stopReason":"stop"}}"#).is_empty());
        assert_eq!(call_title("grep", &serde_json::json!({"pattern": "fn main", "path": "/x/src"}), "/x"), "grep: fn main in src");
        assert_eq!(call_title("find", &serde_json::json!({"pattern": "*.rs"}), "/x"), "find: *.rs");
        assert_eq!(call_title("ls", &serde_json::json!({"path": "/x/src"}), "/x"), "ls: src");
        assert_eq!(call_detail("write", &serde_json::json!({"path": "n", "content": "a\nb\n"}), "/x"), vec!["+2 lines"]);
    }

    #[test]
    fn a_hunk_shows_what_changed_and_no_more() {
        let (lines, cut) = hunk("a\nb\nc\nd", "a\nB\nc\nd");
        assert_eq!((lines, cut), (vec!["-b".to_string(), "+B".to_string()], 0));
        let big: Vec<String> = (0..30).map(|i| format!("l{i}")).collect();
        let (lines, cut) = hunk("", &big.join("\n"));
        assert_eq!((lines.len(), cut), (12, 18));
    }

    #[test]
    fn an_agy_transcript_reads_as_the_conversation() {
        let mut p = Agy::new("/home/me/proj", true);
        let mut w = Writer::new();
        let lines = [
            r#"{"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","status":"DONE","content":"<USER_REQUEST>\nfix the typo\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nnow\n</ADDITIONAL_METADATA>"}"#,
            r#"{"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE","thinking":"Find it first","tool_calls":[{"name":"read_file","args":{"Path":"\"/home/me/proj/README.md\""}},{"name":"run_command","args":{"CommandLine":"\"git status\"","toolSummary":"\"Check git status\""}}]}"#,
            r#"{"step_index":2,"source":"MODEL","type":"GENERIC","status":"DONE","content":"Created At: 2026-11-25T13:17:01-05:00\nCompleted At: 2026-11-25T13:17:02-05:00\nteh end"}"#,
            r#"{"step_index":3,"source":"MODEL","type":"GENERIC","status":"DONE","content":"Created At: 2026-11-25T13:17:01-05:00\nCommand exited with code 1.\n\nCommand output:\nfatal: not a git repo"}"#,
            r#"{"step_index":4,"source":"SYSTEM","type":"SYSTEM_MESSAGE","status":"DONE","content":"internal reminder"}"#,
            r#"{"step_index":5,"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE","tool_calls":[{"name":"edit_file","args":{"Path":"\"/home/me/proj/README.md\"","Target":"\"teh end\"","Replacement":"\"the end\""}}]}"#,
            r#"{"step_index":6,"source":"MODEL","type":"GENERIC","status":"ERROR","error":"permission denied","content":"Created At: 2026-11-25T13:17:03-05:00\npermission denied"}"#,
            r#"{"step_index":7,"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE","content":"Could not edit README.md."}"#,
        ];
        for l in lines {
            for it in p.line(l) {
                w.item(&it);
            }
        }
        assert_eq!(
            w.text,
            "~\n\nfix the typo\n\n  · Find it first\n✓ read_file: README.md\n✗ run_command: Check git status\n    git status\n    teh end\n    Command exited with code 1.\n    \n    Command output:\n    fatal: not a git repo\n✗ edit_file: README.md\n    +1 -1\n    -teh end\n    +the end\n    permission denied\n• Could not edit README.md.\n"
        );
        // without thoughts, thinking is omitted
        let mut p = Agy::new("/x", false);
        assert!(p.line(r#"{"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE","thinking":"hmm"}"#).is_empty());
        assert_eq!(call_title("search_web", &serde_json::json!({"query": "rust hooks"}), "/x"), "search_web: rust hooks");
        assert_eq!(call_title("invoke_subagent", &serde_json::json!({"Role": "Codebase Researcher", "TypeName": "research"}), "/x"), "invoke_subagent: Codebase Researcher");
        assert_eq!(call_detail("write_file", &serde_json::json!({"Path": "/x/a.rs", "Content": "a\nb\n"}), "/x"), vec!["+2 lines"]);
    }
}
