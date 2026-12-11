//! `apex tool bridge NAME`: the session as a tool in any language sees
//! it. The bridge attaches as the tool named NAME and speaks JSON, one
//! object per line, on its standard input and output; a program that
//! starts it gets windows, rules and plumbs without the wire protocol
//! or the replicated state behind them. It is a client of `apex-tool`,
//! and its commands and events are that crate's methods and events one
//! for one.
//!
//! **Commands** come in on stdin as `{"id": N, "cmd": "...", ...}` and
//! are answered, in order, with `{"id": N, "ok": true, ...}` or
//! `{"id": N, "ok": false, "error": "..."}`:
//!
//! - `windows` → `windows: [{id, path, label, kind, scratch, live, dirty, stashed}]`;
//!   `window {window}` → `window: {...}`, the same for one. A window's path is where it
//!   is (a file's or directory's, the directory an errors window is for,
//!   the file a preview shows, a terminal's directory, a page's address),
//!   its label a name beside it (a terminal's title, a tool's window's)
//! - `new {path, scratch?, label?, diagnostic?}` → `window` (a new, empty
//!   window for the file at that path; `scratch`, one with no file behind
//!   it; `diagnostic`, a scratch one made stashed, as an +Errors window
//!   is, what is new in it said in a toast)
//! - `open {name, line?}` → `window` (a file, opened or shown, at a line)
//! - `read {window}` → `text`; `selection {window}` → `q0, q1`
//! - `write {window, q0, q1, text}` (a range replaced; `q0`/`q1` of -1
//!   mean the end, so `q0: -1, q1: -1` appends), `select {window, q0, q1}`
//! - `edits {window, edits: [{q0, q1, text}]}`: several ranges replaced
//!   at once, in order and apart, as one undo step, all or nothing
//! - `show {window, at}` or `show {window, line}`: the text there brought
//!   into view if it is off screen, dot and the mouse left alone (where
//!   `open` jumps the user there); `line {window, line}` → `q0, q1`
//! - `rename {window, path}`, `label {window, label?}`, `live {window, on}`,
//!   `working {window, on}`, `progress {window, at?}` (working and how
//!   far along, in percent; no `at`, done), `delete {window}`
//! - `notify {window}`: the user's attention asked for about a window (its
//!   handle shows it, and the session's handle and tab take the colour; a
//!   click on the session's handle goes there); `unnotify {window}`
//!   retracts it; `notified {window}` → `on`: whether it is still raised
//!   (false once the user has taken it or used the window)
//! - `tag {window}` → `text`, `settag {window, text}`: the window's tag,
//!   the user's words (apex's own, and the path and label, are no text
//!   in it)
//! - `page {path, html, label?}` → `window` (a window showing HTML as a
//!   page, about that path; `write` on it rewrites the page)
//! - `diff {text, dir?}` → `window`: a unified diff shown as a page, side
//!   by side, every line a link into its file (paths under `dir`, else
//!   the bridge's own directory), in `dir`'s page labelled Diff
//! - `exec {window?, text}` (B2 there), `errors {dir?, text}` (the
//!   directory's errors window)
//! - `snarf {text}`: the snarf buffer, and the UIs' clipboards, set
//! - `switch {session, window?}`: another session shown (by id, a prefix
//!   or label), at a window there
//! - `own {window, on?}`: the window is this tool's, so it is no file:
//!   no file menu in its tag, nothing for `Del` to ask about, and
//!   `owner` on a rule speaks to it
//! - `clean {window}`: what the window holds is what it should hold
//! - `rule {verb?, text?, file?, kind?, window?, owner?, priority?, unlisted?, tag?, lens?}` →
//!   `rule`: a rule answered by this tool (`plumb` events); `unrule
//!   {rule}`. `unlisted` keeps the verb out of the tools menu without
//!   taking it away: for one meant to be clicked where the tool wrote
//!   it, or to be given an argument. `tag` draws it in the tag of the
//!   windows the rule applies to, where the user cannot erase it. A verb
//!   apex knows (`Put`, `Get`, `Del`, ...) may be taken by a rule that
//!   says which windows it is about (`window`, `file` or `kind`): `ack`
//!   with `ok` means the word meant what the tool says, `ok: false` hands
//!   it back to apex's own meaning of it.
//! - `ack {plumb, ok}`: the answer to a `plumb` event, within a second
//!   for B3 text and ten for a verb; silence is a failure, not an answer,
//!   and a word apex knows does not fall through after one
//! - `watch {window}` / `unwatch {window}`: `edit` events for its body
//! - `set {key, value}` / `setting {key}` → `value`
//! - `lens {base, face?, path, html, label?}` and `lens_text {base,
//!   face?, path, text}` → `window, face`: a lens on window `base`
//!   (DESIGN.md "Lenses"), a face of it shown in its place -- a page of
//!   HTML, or text in a scratch buffer at `path` -- called `face` after
//!   it (`%12%conversation`; `lens` with none). It is no window: what
//!   comes back is the window it is on and the face's number there.
//!
//! **A face is said beside its window.** Wherever a command takes
//! `window`, `"face"` beside it means that face of the window and not
//! the window's own body: its number, as `lens` answered and events
//! say it, or its name (`"face": "conversation"`, the topmost of that
//! name). `delete {window, face}` takes the face away, and what was
//! under it shows; `delete {window}` closes the window, all of it.
//! `windows` lists a window once, with `faces: [{face, name}]`, the
//! last the one showing; what else it says is of the window's own body.
//!
//! **Events** go out as `{"event": "...", ...}`: `hello {attachment,
//! session}` first; `plumb {plumb, rule, verb, text, dir, window?,
//! groups, at?, sel?}` when a rule of ours matched (`rule` says which;
//! `at` and `sel` are `{q0, q1}` in the window's body); `edit {window,
//! q0, nd, text}` for a watched window, edits by others only; `renamed
//! {window, path}`, `relabeled {window, label}` and `deleted {window}`
//! for windows we made, opened or watched; `unfaced {window, face}` for
//! a face of ours gone (taken away, or its window closed). A `plumb`,
//! an `edit`, a `navigate` or a `page` event in a face has `face`
//! beside its `window`. `bye` when the session or the link ends, after
//! which the bridge exits. Offsets count characters, as apex does throughout.

use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

use serde_json::{json, Value};

use apex_tool::{Event, FaceId, FaceRef, Plumb, Rule, RuleId, Tool, WinKind, WindowId, END};

/// Run the bridge for the session at `socket`, as the tool `name`,
/// until stdin closes or the link ends.
pub fn run(socket: &Path, session: &str, name: &str) -> Result<(), String> {
    let tool = Tool::attach_to(socket, session, name).map_err(|e| e.to_string())?;
    let mut b = Bridge { tool, out: std::io::stdout(), requests: std::collections::HashMap::new() };
    b.emit(json!({ "event": "hello", "session": session, "tool": name }));
    // stdin on a thread: a line at a time, ended by EOF
    let (tx, rx) = channel::<Option<String>>();
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        for line in stdin.lock().lines() {
            match line {
                Ok(l) => {
                    if tx.send(Some(l)).is_err() {
                        return;
                    }
                }
                Err(_) => break,
            }
        }
        let _ = tx.send(None);
    });
    let r = b.main_loop(&rx);
    b.emit(json!({ "event": "bye" }));
    r
}

struct Bridge {
    tool: Tool,
    out: std::io::Stdout,
    /// Requests for what the tool serves, awaiting its `respond`.
    requests: std::collections::HashMap<u32, apex_tool::Served>,
}

impl Bridge {
    fn emit(&mut self, v: Value) {
        let mut o = self.out.lock();
        let _ = writeln!(o, "{v}");
        let _ = o.flush();
    }

    fn main_loop(&mut self, rx: &Receiver<Option<String>>) -> Result<(), String> {
        loop {
            // what happened, without waiting
            loop {
                match self.tool.next_event(Some(Duration::ZERO)) {
                    Ok(Some(ev)) => self.event(ev),
                    Ok(None) => break,
                    Err(e) => return Err(e.to_string()),
                }
            }
            // a command, or a moment
            match rx.recv_timeout(Duration::from_millis(20)) {
                Ok(Some(line)) => {
                    if line.trim().is_empty() {
                        continue;
                    }
                    let reply = match serde_json::from_str::<Value>(&line) {
                        Ok(v) => self.command(&v),
                        Err(e) => json!({ "ok": false, "error": format!("not JSON: {e}") }),
                    };
                    self.emit(reply);
                }
                Ok(None) => return Ok(()), // stdin closed: the tool is done
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return Ok(()),
            }
        }
    }

    fn event(&mut self, ev: Event) {
        let v = match ev {
            Event::Plumb(p) => plumb_json(&p),
            Event::Edit(e) => faced(json!({ "event": "edit", "window": e.window.0, "q0": e.q0, "nd": e.nd, "text": e.text }), e.face),
            Event::Renamed { window, path } => json!({ "event": "renamed", "window": window.0, "path": path }),
            Event::Relabeled { window, label } => json!({ "event": "relabeled", "window": window.0, "label": label }),
            Event::Deleted { window } => json!({ "event": "deleted", "window": window.0 }),
            // a face of the tool's gone: taken away, or its window closed
            Event::Unfaced { face } => faced(json!({ "event": "unfaced", "window": face.window.0 }), face.face),
            Event::Navigate(n) => faced(json!({ "event": "navigate", "navigation": n.id, "window": n.window.window.0, "url": n.url }), n.window.face),
            // a request for what the tool serves: its body as text when it
            // is UTF-8, else as base64 ("body64")
            Event::Request(r) => {
                let mut v = json!({ "event": "request", "stream": r.stream, "method": r.method, "url": r.url, "path": r.path, "headers": r.headers });
                match String::from_utf8(r.body.clone()) {
                    Ok(text) => v["body"] = json!(text),
                    Err(_) => v["body64"] = json!(base64_encode(&r.body)),
                }
                self.requests.insert(r.stream, r);
                v
            }
            Event::Page { window, event } => {
                let mut v = match event {
                    apex_tool::PageEvent::Navigated { url } => json!({ "what": "navigated", "url": url }),
                    apex_tool::PageEvent::Loading { started } => json!({ "what": "loading", "started": started }),
                    apex_tool::PageEvent::Title { title } => json!({ "what": "title", "title": title }),
                    apex_tool::PageEvent::Message { json } => json!({ "what": "message", "message": serde_json::from_str::<Value>(&json).unwrap_or(Value::String(json)) }),
                    apex_tool::PageEvent::Scrolled { line, end } => json!({ "what": "scrolled", "line": line, "end": end }),
                };
                v["event"] = json!("page");
                v["window"] = json!(window.window.0);
                faced(v, window.face)
            }
        };
        self.emit(v);
    }

    fn command(&mut self, v: &Value) -> Value {
        let id = v["id"].clone();
        let cmd = v["cmd"].as_str().unwrap_or("").to_string();
        match self.run_command(&cmd, v) {
            Ok(mut result) => {
                if let Value::Object(m) = &mut result {
                    m.insert("id".into(), id);
                    m.insert("ok".into(), json!(true));
                }
                result
            }
            Err(e) => json!({ "id": id, "ok": false, "error": e }),
        }
    }

    /// The body a command is about: `"window"`, a window's id, is its
    /// own body; with `"face"` beside it, that face of it -- by its
    /// number (what `lens` answered, and what an event says) or by its
    /// name (`"conversation"`: the topmost of that name).
    fn body(&self, v: &Value) -> Result<FaceRef, String> {
        let window = v["window"].as_u64().map(WindowId).ok_or("window: a window id")?;
        let faces = || self.tool.window(window).map(|w| w.faces).unwrap_or_default();
        match &v["face"] {
            Value::Null => Ok(window.into()),
            Value::Number(n) => n.as_u64().map(|f| FaceRef::of(window, FaceId(f))).ok_or_else(|| "face: its number, or its name".into()),
            Value::String(name) => faces().into_iter().rev().find(|(_, n)| n == name).map(|(at, _)| at).ok_or_else(|| format!("window {} has no {name} face", window.0)),
            _ => Err("face: its number, or its name".into()),
        }
    }

    fn run_command(&mut self, cmd: &str, v: &Value) -> Result<Value, String> {
        let e = |e: apex_tool::Error| e.to_string();
        match cmd {
            "windows" => {
                let list: Vec<Value> = self.tool.windows().into_iter().map(|w| window_json(&w)).collect();
                Ok(json!({ "windows": list }))
            }
            "window" => {
                // under its own key: the reply's id is the command's
                let w = self.tool.window(self.body(v)?).ok_or("no such window")?;
                Ok(json!({ "window": window_json(&w) }))
            }
            "new" => {
                let path = v["path"].as_str().ok_or("path")?;
                let w = if v["diagnostic"].as_bool().unwrap_or(false) {
                    self.tool.new_diagnostic(path, v["label"].as_str())
                } else if v["scratch"].as_bool().unwrap_or(false) {
                    self.tool.new_scratch(path, v["label"].as_str())
                } else {
                    self.tool.new_window(path)
                };
                Ok(json!({ "window": w.map_err(e)?.0 }))
            }
            "page" => {
                let path = v["path"].as_str().ok_or("path")?;
                let html = v["html"].as_str().unwrap_or("");
                Ok(json!({ "window": self.tool.new_page(path, v["label"].as_str(), html).map_err(e)?.0 }))
            }
            "lens" => {
                // a page that is a lens on window `base`: a face of it,
                // called "face" after it (`%12%face`; `lens` when it says
                // none). What comes back is the face: the window it is
                // on, and its number there, which later commands about it
                // say beside the window ("window": N, "face": F)
                let base = v["base"].as_u64().map(WindowId).ok_or("base: a window id")?;
                let path = v["path"].as_str().ok_or("path")?;
                let html = v["html"].as_str().unwrap_or("");
                let at = self.tool.lens_page(base, v["face"].as_str().unwrap_or(""), path, v["label"].as_str(), html).map_err(e)?;
                Ok(faced(json!({ "window": at.window.0 }), at.face))
            }
            "lens_text" => {
                // a scratch text, at "path", that is a lens on window `base`
                let base = v["base"].as_u64().map(WindowId).ok_or("base: a window id")?;
                let path = v["path"].as_str().ok_or("path")?;
                let at = self.tool.lens_text(base, v["face"].as_str().unwrap_or(""), path, v["text"].as_str().unwrap_or("")).map_err(e)?;
                Ok(faced(json!({ "window": at.window.0 }), at.face))
            }
            "outline_of" => {
                // the window's outline, whatever its body: {entries, current}
                let w = self.body(v)?;
                let Some(entries) = self.tool.outline(w) else { return Ok(json!({ "entries": null })) };
                let current = self.tool.outline_current(w, &entries);
                let entries: Vec<Value> = entries.iter().map(|x| json!({ "level": x.level, "title": x.title, "detail": x.detail, "failed": x.failed, "at": at_json(x.at), "id": x.id, "crop": crop_name(x.crop) })).collect();
                let show = self.tool.outline_show(w);
                Ok(json!({ "entries": entries, "current": current, "show": { "lead": show.lead, "wide": show.wide } }))
            }
            "reveal" => {
                // the window shown at an outline entry's "at"
                let at = &v["at"];
                let at = if let Some(n) = at["text"].as_u64() {
                    apex_tool::OutlineAt::Text(n as usize)
                } else if let Some(n) = at["term"].as_u64() {
                    apex_tool::OutlineAt::Term(n)
                } else if let Some(n) = at["page"].as_u64() {
                    apex_tool::OutlineAt::Page(n as u32)
                } else if let Some(n) = at["sheet"].as_u64() {
                    apex_tool::OutlineAt::Sheet(n as u32)
                } else {
                    return Err("at: {text|term|page|sheet: n}".into());
                };
                self.tool.reveal(self.body(v)?, at).map_err(e)?;
                Ok(json!({}))
            }
            "input" => {
                // the strip made with "text" in it, or taken away (null)
                self.tool.set_input(self.body(v)?, v["text"].as_str()).map_err(e)?;
                Ok(json!({}))
            }
            "outline" => {
                // [{level, title, at, id?, end?, crop?}], or null for none,
                // and "show": {lead?, wide?}, how the list is shown: a
                // lead the titles share, listed once and left off each,
                // and whether the list is made wide enough for them;
                // "crop" is where a title too long for its row is cut,
                // "start", "middle" or "end" (the default); "id"
                // is what the entry is addressed by as a section (`@ID`),
                // its place in the list when it gives none; "end" where
                // its extent ends, when the tool knows (else it runs to
                // the next entry at its level or a shallower one)
                let items = match &v["items"] {
                    Value::Null => None,
                    Value::Array(a) => Some(a.iter().map(|x| apex_tool::OutlineItem { level: x["level"].as_u64().unwrap_or(1) as u8, title: x["title"].as_str().unwrap_or("").to_string(), at: x["at"].as_u64().unwrap_or(0) as usize, id: x["id"].as_str().map(str::to_string).or_else(|| x["id"].as_u64().map(|n| n.to_string())), end: x["end"].as_u64().map(|n| n as usize), crop: x["crop"].as_str().and_then(apex_tool::Crop::named).unwrap_or_default(), ..Default::default() }).collect()),
                    _ => return Err("items: a list".into()),
                };
                let show = apex_tool::OutlineShow { lead: v["show"]["lead"].as_str().filter(|s| !s.is_empty()).map(str::to_string), wide: v["show"]["wide"].as_bool().unwrap_or(false) };
                self.tool.set_outline_shown(self.body(v)?, items, show).map_err(e)?;
                Ok(json!({}))
            }
            "take_input" => Ok(json!({ "text": self.tool.take_input(self.body(v)?).map_err(e)? })),
            "term_send" => {
                self.tool.term_send(self.body(v)?.window, v["text"].as_str().ok_or("text")?).map_err(e)?;
                Ok(json!({}))
            }
            "term_key" => {
                self.tool.term_key(self.body(v)?.window, v["key"].as_str().ok_or("key")?, v["text"].as_str()).map_err(e)?;
                Ok(json!({}))
            }
            "diff" => {
                let text = v["text"].as_str().ok_or("text")?;
                let dir = v["dir"].as_str().unwrap_or("");
                Ok(json!({ "window": self.tool.diff(text, dir).map_err(e)?.0 }))
            }
            "open" => {
                let name = v["name"].as_str().ok_or("name")?;
                let line = v["line"].as_u64().map(|l| l as usize);
                Ok(json!({ "window": self.tool.open(name, line).map_err(e)?.0 }))
            }
            "read" => Ok(json!({ "text": self.tool.read(self.body(v)?).map_err(e)? })),
            "selection" => {
                let r = self.tool.selection(self.body(v)?).map_err(e)?;
                Ok(json!({ "q0": r.q0, "q1": r.q1 }))
            }
            "write" => {
                let at = |x: &Value| -> usize {
                    match x.as_i64() {
                        Some(n) if n >= 0 => n as usize,
                        _ => END,
                    }
                };
                self.tool.replace(self.body(v)?, at(&v["q0"]), at(&v["q1"]), v["text"].as_str().unwrap_or("")).map_err(e)?;
                Ok(json!({}))
            }
            "edits" => {
                let at = |x: &Value| -> usize {
                    match x.as_i64() {
                        Some(n) if n >= 0 => n as usize,
                        _ => END,
                    }
                };
                let edits: Vec<(usize, usize, String)> = v["edits"].as_array().ok_or("edits")?.iter().map(|x| (at(&x["q0"]), at(&x["q1"]), x["text"].as_str().unwrap_or("").to_string())).collect();
                self.tool.edit(self.body(v)?, &edits).map_err(e)?;
                Ok(json!({}))
            }
            "select" => {
                let (q0, q1) = (v["q0"].as_u64().ok_or("q0")? as usize, v["q1"].as_u64().ok_or("q1")? as usize);
                self.tool.select(self.body(v)?, q0, q1).map_err(e)?;
                Ok(json!({}))
            }
            "show" => {
                let w = self.body(v)?;
                match (v["at"].as_u64(), v["line"].as_u64()) {
                    (Some(at), _) => self.tool.show(w, at as usize).map_err(e)?,
                    (None, Some(n)) => self.tool.show_line(w, n as usize).map_err(e)?,
                    _ => return Err("at or line".into()),
                }
                Ok(json!({}))
            }
            "line" => {
                let r = self.tool.line(self.body(v)?, v["line"].as_u64().ok_or("line")? as usize).map_err(e)?;
                Ok(json!({ "q0": r.q0, "q1": r.q1 }))
            }
            "rename" => {
                self.tool.rename(self.body(v)?, v["path"].as_str().ok_or("path")?).map_err(e)?;
                Ok(json!({}))
            }
            "label" => {
                self.tool.set_label(self.body(v)?, v["label"].as_str()).map_err(e)?;
                Ok(json!({}))
            }
            // said of the window under a key; no value takes it back
            // (of a window: with none named, it is a setting, below)
            "set" if !v["window"].is_null() => {
                self.tool.set_meta(self.body(v)?, v["key"].as_str().ok_or("key")?, v["value"].as_str()).map_err(e)?;
                Ok(json!({}))
            }
            // an icon set given to the session: its name, its drawing in
            // outline and (when it has one) filled, each an SVG
            "icon" => {
                self.tool.offer_icon(v["name"].as_str().ok_or("name")?, v["outline"].as_str().ok_or("outline")?, v["filled"].as_str()).map_err(e)?;
                Ok(json!({}))
            }
            "status" => {
                // a record's keys, as OSC 7501 has them; no state, none
                let status = match v["state"].as_str() {
                    None => None,
                    Some(s) => {
                        let state = apex_tool::State::from_name(s).ok_or_else(|| format!("{s}: not a state"))?;
                        let kind = v["kind"].as_str().map(|k| apex_tool::Kind::from_name(k).ok_or_else(|| format!("{k}: not a kind"))).transpose()?;
                        let progress = v["progress"].as_u64().map(|p| p.min(100) as u8);
                        Some(apex_tool::Status { state, kind, progress, msg: v["msg"].as_str().map(str::to_string) })
                    }
                };
                self.tool.set_status(self.body(v)?, status).map_err(e)?;
                Ok(json!({}))
            }
            "tag" => Ok(json!({ "text": self.tool.tag(self.body(v)?).map_err(e)? })),
            "settag" => {
                self.tool.set_tag(self.body(v)?, v["text"].as_str().ok_or("text")?).map_err(e)?;
                Ok(json!({}))
            }
            "notify" => {
                self.tool.notify(self.body(v)?).map_err(e)?;
                Ok(json!({}))
            }
            "unnotify" => {
                self.tool.unnotify(self.body(v)?).map_err(e)?;
                Ok(json!({}))
            }
            "notified" => Ok(json!({ "on": self.tool.notified(self.body(v)?) })),
            "live" => {
                self.tool.set_live(self.body(v)?, v["on"].as_bool().unwrap_or(true)).map_err(e)?;
                Ok(json!({}))
            }
            "delete" => {
                self.tool.delete(self.body(v)?).map_err(e)?;
                Ok(json!({}))
            }
            "exec" => {
                let text = v["text"].as_str().ok_or("text")?;
                let w = if v["window"].is_null() { None } else { Some(self.body(v)?) };
                self.tool.exec_at(w, text).map_err(e)?;
                Ok(json!({}))
            }
            "snarf" => {
                self.tool.snarf(v["text"].as_str().ok_or("text")?).map_err(e)?;
                Ok(json!({}))
            }
            "errors" => {
                self.tool.errors(v["dir"].as_str(), v["text"].as_str().ok_or("text")?).map_err(e)?;
                Ok(json!({}))
            }
            "output" => {
                self.tool.output(v["dir"].as_str(), v["title"].as_str().ok_or("title")?, v["text"].as_str().ok_or("text")?).map_err(e)?;
                Ok(json!({}))
            }
            "switch" => {
                let session = v["session"].as_str().ok_or("session")?;
                let w = v["window"].as_u64().map(WindowId);
                self.tool.switch(session, w).map_err(e)?;
                Ok(json!({}))
            }
            "rule" => {
                let mut r = match v["verb"].as_str() {
                    Some(verb) => Rule::verb(verb),
                    None => Rule::plumb(),
                };
                if let Some(t) = v["text"].as_str() {
                    r = r.text(t);
                }
                if let Some(f) = v["file"].as_str() {
                    r = r.file(f);
                }
                if let Some(o) = v["owner"].as_str() {
                    r = r.owner(o);
                }
                if let Some(k) = v["kind"].as_str() {
                    r = r.kind(WinKind::parse(k).ok_or_else(|| format!("kind {k}: file, dir, term, errors or page"))?);
                }
                if v["window"].as_u64().is_some() {
                    r = r.window(self.body(v)?);
                }
                if let Some(p) = v["priority"].as_i64() {
                    r = r.priority(p as i32);
                }
                if v["unlisted"].as_bool().unwrap_or(false) {
                    r = r.unlisted();
                }
                if v["tag"].as_bool().unwrap_or(false) {
                    r = r.in_tag();
                }
                if let Some(l) = v["lens"].as_str().filter(|l| !l.is_empty()) {
                    r = r.lens(l);
                }
                if let Some(s) = v["start"].as_str() {
                    r = r.start(s);
                }
                let id = if v["lasting"].as_bool().unwrap_or(false) { self.tool.offer_lasting(r) } else { self.tool.offer(r) };
                Ok(json!({ "rule": id.map_err(e)?.0 }))
            }
            "unrule" => {
                self.tool.withdraw(RuleId(v["rule"].as_u64().ok_or("rule")?));
                Ok(json!({}))
            }
            "ack" => {
                // the plumb by id alone: enough to answer it
                let id = v["plumb"].as_u64().ok_or("plumb")?;
                let p = Plumb { id, rule: RuleId(0), verb: String::new(), text: String::new(), dir: String::new(), window: None, face: None, groups: Vec::new(), at: None, sel: None, swept: false, word: None };
                self.tool.answer(&p, v["ok"].as_bool().unwrap_or(true)).map_err(e)?;
                Ok(json!({}))
            }
            "own" => {
                self.tool.set_owner(self.body(v)?, v["on"].as_bool().unwrap_or(true)).map_err(e)?;
                Ok(json!({}))
            }
            "clean" => {
                self.tool.set_clean(self.body(v)?).map_err(e)?;
                Ok(json!({}))
            }
            "watch" => {
                self.tool.watch(self.body(v)?).map_err(e)?;
                Ok(json!({}))
            }
            "unwatch" => {
                self.tool.unwatch(self.body(v)?);
                Ok(json!({}))
            }
            "set" => {
                self.tool.set(v["key"].as_str().ok_or("key")?, v["value"].as_str().unwrap_or(""));
                Ok(json!({}))
            }
            "setting" => Ok(json!({ "value": self.tool.setting(v["key"].as_str().ok_or("key")?) })),
            // a request's answer: its status, headers ([[name, value]...])
            // and body, as text ("body") or base64 ("body64")
            "respond" => {
                let stream = v["stream"].as_u64().ok_or("stream: the request's")? as u32;
                let r = self.requests.remove(&stream).ok_or("no such request")?;
                let headers: Vec<(String, String)> = v["headers"].as_array().map(|a| a.iter().filter_map(|h| Some((h[0].as_str()?.to_string(), h[1].as_str()?.to_string()))).collect()).unwrap_or_default();
                let headers: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
                let body = match (v["body"].as_str(), v["body64"].as_str()) {
                    (Some(text), _) => text.as_bytes().to_vec(),
                    (None, Some(b64)) => base64_decode(b64).ok_or("body64: not base64")?,
                    (None, None) => Vec::new(),
                };
                self.tool.respond(&r, v["status"].as_u64().unwrap_or(200) as u16, &headers, &body).map_err(e)?;
                Ok(json!({}))
            }
            // a message for the script of a page the tool owns ("message":
            // any JSON), handed to its apex.onmessage
            "post" => {
                let json = serde_json::to_string(&v["message"]).map_err(|e| e.to_string())?;
                self.tool.post_to_page(self.body(v)?, &json).map_err(e)?;
                Ok(json!({}))
            }
            // the pages the tool owns: their links and events come to it
            "pages" => {
                self.tool.handle_pages();
                Ok(json!({}))
            }
            // a followed link's answer: "allow", "redirect" (with "url"),
            // "handled", or "default"
            "navigation" => {
                let n = apex_tool::Navigation { id: v["navigation"].as_u64().ok_or("navigation: its id")?, window: v["window"].as_u64().map(WindowId).unwrap_or(WindowId(0)).into(), url: String::new() };
                let answer = match v["answer"].as_str().unwrap_or("default") {
                    "allow" => apex_tool::NavAnswer::Allow,
                    "redirect" => apex_tool::NavAnswer::Redirect(v["url"].as_str().ok_or("url")?.to_string()),
                    "handled" => apex_tool::NavAnswer::Handled,
                    _ => apex_tool::NavAnswer::Default,
                };
                self.tool.answer_navigation(&n, answer).map_err(e)?;
                Ok(json!({}))
            }
            "" => Err("cmd: which command".into()),
            other => Err(format!("{other}: no such command")),
        }
    }
}

fn plumb_json(p: &Plumb) -> Value {
    let range = |r: Option<apex_tool::Range>| r.map(|r| json!({ "q0": r.q0, "q1": r.q1 }));
    let v = json!({
        "event": "plumb", "plumb": p.id, "rule": p.rule.0, "verb": p.verb, "text": p.text, "dir": p.dir,
        "window": p.window.map(|w| w.0), "groups": p.groups, "at": range(p.at), "sel": range(p.sel), "swept": p.swept, "word": range(p.word),
    });
    faced(v, p.face)
}

/// A window as the bridge speaks of it: its id, path, label, kind, and
/// whether it is scratch and live.
fn window_json(w: &apex_tool::WindowInfo) -> Value {
    // its faces as they were put on, the last the one showing: each its
    // number on the window and its name
    let faces: Vec<Value> = w.faces.iter().map(|(at, name)| json!({ "face": at.face.map(|f| f.0), "name": name })).collect();
    json!({ "id": w.id.0, "path": w.path, "label": w.label, "status": w.status.as_ref().map(|s| json!({ "state": s.state.name(), "kind": s.kind.map(|k| k.name()), "progress": s.progress, "msg": s.msg })), "kind": w.kind.name(), "scratch": w.scratch, "live": w.live, "dirty": w.dirty, "stashed": w.stashed, "meta": w.meta, "type": w.text_type, "faces": faces })
}

/// `v` with `"face"`, the face's number on its window, when what it is
/// about is a face and not the window's own body.
fn faced(mut v: Value, face: Option<FaceId>) -> Value {
    if let Some(f) = face {
        v["face"] = json!(f.0);
    }
    v
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Bytes as base64 (standard, padded).
fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { B64[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

/// Base64 (standard, padded or not; white space ignored) as bytes.
fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=') {
        acc = acc << 6 | B64.iter().position(|b| *b == c)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// Where a title is cut, as the bridge says it.
fn crop_name(c: apex_tool::Crop) -> &'static str {
    match c {
        apex_tool::Crop::End => "end",
        apex_tool::Crop::Start => "start",
        apex_tool::Crop::Middle => "middle",
    }
}

/// Where an outline's entry is, as the bridge says it: `{"text": n}`,
/// `{"term": n}`, `{"page": n}` (a page's nth entry), `{"sheet": n}` (a
/// PDF's page n).
fn at_json(at: apex_tool::OutlineAt) -> Value {
    match at {
        apex_tool::OutlineAt::Text(n) => json!({ "text": n }),
        apex_tool::OutlineAt::Term(n) => json!({ "term": n }),
        apex_tool::OutlineAt::Page(n) => json!({ "page": n }),
        apex_tool::OutlineAt::Sheet(n) => json!({ "sheet": n }),
    }
}

#[cfg(test)]
mod base64_tests {
    use super::*;

    #[test]
    fn base64_goes_there_and_back() {
        for b in [&b""[..], b"f", b"fo", b"foo", b"foob", b"\x00\xff\x10 binary"] {
            assert_eq!(base64_decode(&base64_encode(b)).unwrap(), b);
        }
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
    }
}
