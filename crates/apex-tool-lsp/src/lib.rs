//! `apex tool lsp`: language servers as an apex tool. It is not privileged: it
//! attaches like any tool, keeps a replica, reads buffer edits off the
//! entry stream to feed servers incrementally, proposes what they answer,
//! and installs plumbing rules that name it. Servers come from settings
//! (`lsp.go gopls`), with defaults for the usual languages; one runs per
//! workspace root. `lsp.root` or `lsp.LANG.root` can name a marker that
//! overrides the built-in workspace-root discovery. Any other language is
//! its files' extensions and its server: `lsp.ocaml.ext 'ml mli'` and
//! `lsp.ocaml ocamllsp` (an `.ext` of a known language's replaces its
//! own).
//!
//! What it offers, through rules owned by its attachment: the verbs
//! `Def Refs Type Hov Sig Fmt Rn` in the tools menu of source windows
//! (cmd-B3 on an identifier is `Def` at the pointer; B3 itself stays
//! acme's look). `Back` and `Fwd`, which return from where `Def` went,
//! are apex's own words, the tool running or not. Diagnostics go to
//! `root/+lsp`. Each file a server serves has its symbols for an
//! outline (`textDocument/documentSymbol`, `outline_of`), asked for as
//! it opens and again once its edits settle: each symbol an entry
//! under its qualified name, its extent the symbol's range. The client
//! shows it down the window's scrollbar, and the Edit language
//! addresses the file by it: `src/lane.rs:@paint_lane` is that
//! function, `120@` the one line 120 is in. Lean has more (`lean.rs`):
//! `Goal`, a window that is the goal where the caret is.

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use apex_core::text::Text;
use apex_core::*;
use apex_server::proto::{ClientMsg, ServerMsg};
use apex_server::remote::{Remote, ToolPlumb};
use apex_server::Proposal;

pub mod lean;
pub mod pos;

const TIMEOUT: Duration = Duration::from_secs(10);
/// How long a server's diagnostics are left to settle before they are
/// written to its window: a line being typed has errors that go with the
/// next key, and would be a toast each.
const SETTLE: Duration = Duration::from_millis(1500);
/// The most of a server's messages its window keeps.
const MESSAGES: usize = 20;
/// The verbs offered in source windows.
pub const VERBS: [&str; 7] = ["Def", "Refs", "Type", "Hov", "Sig", "Fmt", "Rn"];

/// A language the tool knows: how to recognise its files, what to run,
/// and what marks a workspace root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Language {
    pub id: String,
    pub exts: Vec<String>,
    pub default_server: String,
    pub roots: Vec<String>,
}

/// The languages known without settings: id, extensions, server, roots.
const BUILTIN: &[(&str, &[&str], &str, &[&str])] = &[
    ("go", &["go"], "gopls", &["go.work", "go.mod"]),
    ("rust", &["rs"], "rust-analyzer", &["Cargo.toml"]),
    ("python", &["py", "pyi"], "pyright-langserver --stdio", &["pyproject.toml", "setup.py", "requirements.txt"]),
    ("typescript", &["ts", "tsx", "js", "jsx"], "typescript-language-server --stdio", &["package.json"]),
    ("lean", &["lean"], "lake serve --", &["lean-toolchain", "lakefile.toml", "lakefile.lean"]),
    ("dafny", &["dfy"], "dafny server", &["dfyconfig.toml"]),
    ("c", &["c", "h", "cc", "cpp", "cxx", "hh", "hpp", "hxx"], "clangd", &["compile_commands.json", "Makefile"]),
];

/// The languages there are, by the settings (`setting` one's value,
/// `keys` all their names): the built-in ones, and any other an
/// `lsp.ID.ext` names the files of (`lsp.ocaml.ext 'ml mli'`), whose
/// server `lsp.ID` is -- one without a server is none. An `.ext` of a
/// built-in one's replaces its extensions.
pub fn languages(setting: impl Fn(&str) -> Option<String>, keys: impl IntoIterator<Item = String>) -> Vec<Language> {
    let mut out: Vec<Language> = BUILTIN
        .iter()
        .map(|(id, exts, server, roots)| Language { id: id.to_string(), exts: exts.iter().map(|e| e.to_string()).collect(), default_server: server.to_string(), roots: roots.iter().map(|r| r.to_string()).collect() })
        .collect();
    let mut ids: Vec<String> = keys.into_iter().filter_map(|k| k.strip_prefix("lsp.").and_then(|k| k.strip_suffix(".ext")).filter(|id| !id.is_empty() && !id.contains('.')).map(String::from)).collect();
    ids.sort();
    ids.dedup();
    for id in ids {
        let exts: Vec<String> = setting(&format!("lsp.{id}.ext")).unwrap_or_default().split(|c: char| c.is_whitespace() || c == ',').map(|e| e.trim_start_matches('.').to_string()).filter(|e| !e.is_empty()).collect();
        if exts.is_empty() {
            continue;
        }
        match out.iter_mut().find(|l| l.id == id) {
            Some(l) => l.exts = exts,
            None => {
                let Some(server) = setting(&format!("lsp.{id}")).filter(|s| !s.trim().is_empty()) else { continue };
                out.push(Language { id, exts, default_server: server, roots: Vec::new() });
            }
        }
    }
    out
}

/// The language of the file at `path`, among `langs`, by its extension.
pub fn language_of<'a>(path: &str, langs: &'a [Language]) -> Option<&'a Language> {
    let ext = Path::new(path).extension()?.to_str()?;
    langs.iter().find(|l| l.exts.iter().any(|e| e == ext))
}

/// The workspace root of `path` for `lang`: the nearest directory up
/// from it with one of the language's markers, else `.git`, else the
/// file's directory.
pub fn root_of(path: &Path, lang: &Language) -> PathBuf {
    root_of_with_marker(path, lang, None)
}

/// As [`root_of`], except that a configured marker takes precedence over
/// language markers. This is useful for monorepos whose language servers need
/// the repository root even when nested packages have their own manifests.
fn root_of_with_marker(path: &Path, lang: &Language, marker: Option<&str>) -> PathBuf {
    let dir = path.parent().unwrap_or(path);
    if let Some(marker) = marker.filter(|m| !m.is_empty()) {
        let mut d = dir;
        loop {
            if d.join(marker).exists() {
                return d.to_path_buf();
            }
            match d.parent() {
                Some(p) => d = p,
                None => break,
            }
        }
    }
    let mut d = dir;
    let mut nearest: Option<PathBuf> = None;
    loop {
        if lang.roots.iter().any(|m| d.join(m).exists()) {
            // a Cargo workspace (or Go workspace) above a crate is the root
            let outer = lang.id == "rust" && std::fs::read_to_string(d.join("Cargo.toml")).is_ok_and(|s| s.contains("[workspace]"));
            if outer || lang.id != "rust" {
                return d.to_path_buf();
            }
            nearest.get_or_insert_with(|| d.to_path_buf());
        }
        match d.parent() {
            Some(p) => d = p,
            None => break,
        }
    }
    if let Some(n) = nearest {
        return n;
    }
    let mut d = dir;
    loop {
        if d.join(".git").exists() {
            return d.to_path_buf();
        }
        match d.parent() {
            Some(p) => d = p,
            None => return dir.to_path_buf(),
        }
    }
}

/// A name as part of a section's id, which holds letters, digits, `_`,
/// `-` and `.`: those are kept, and every run of anything else between
/// them is one `_` -- but none before a `.` or a `-`, and none at the
/// name's ends. So `impl Trait for Foo` is `impl_Trait_for_Foo`,
/// `Vec<T>` is `Vec_T`, `(*T).Close` is `T.Close`, and `operator==`
/// is `operator`. An id begins with a letter, a digit or `_`: a `.` or
/// `-` a name begins with is dropped.
pub fn id_part(name: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in name.chars() {
        let word = c.is_alphanumeric() || c == '_';
        if word || ((c == '.' || c == '-') && !out.is_empty()) {
            if gap && word && !out.is_empty() {
                out.push('_');
            }
            gap = false;
            out.push(c);
        } else {
            gap = true;
        }
    }
    out
}

/// A document's symbols (`textDocument/documentSymbol`'s result) as the
/// outline of its text `t`: one entry a symbol, in the order they come
/// in the text.
///
/// - Its *extent* is the symbol's whole range -- a function's is its
///   body, its attributes and comment where the server counts them --
///   and not "to the next symbol": `at` its start and `end` its end,
///   each taken out to the line's where the symbol has its lines to
///   itself (only blanks before it on its first, after it on its last),
///   so that a section is whole lines and line N is in the symbol it is
///   in.
/// - Its *level* is how deep it is nested, to four (`DocumentSymbol`'s
///   children; `SymbolInformation` is flat, and all are 1).
/// - Its *id* is its qualified name: its containers' names and its
///   own, each cleaned (`id_part`), joined with `.` -- `Foo.bar`,
///   `impl_Trait_for_Foo.method`. A name had already has `-1` after it,
///   the next `-2`, in the outline's order (`names::distinct`). A
///   symbol whose name has nothing an id can hold has its place in the
///   outline, as any entry with no id.
pub fn outline_of(t: &apex_core::text::Text, result: &Value) -> Vec<apex_core::OutlineItem> {
    // (an entry, and the id it would have before any repeats are told apart)
    fn walk(t: &apex_core::text::Text, syms: &[Value], level: u8, within: &str, out: &mut Vec<(apex_core::OutlineItem, String)>) {
        for s in syms {
            let range = s.get("range").or_else(|| s.get("location").map(|l| &l["range"])).or_else(|| s.get("selectionRange"));
            let Some(range) = range.filter(|r| r.get("start").is_some()) else { continue };
            let title = s["name"].as_str().unwrap_or("").to_string();
            // a flat symbol says its container by name
            let within = match s["containerName"].as_str().map(id_part).filter(|c| !c.is_empty()) {
                Some(c) if within.is_empty() => c,
                _ => within.to_string(),
            };
            let part = id_part(&title);
            let id = match (within.is_empty(), part.is_empty()) {
                (_, true) => String::new(),
                (true, false) => part,
                (false, false) => format!("{within}.{part}"),
            };
            if !title.is_empty() {
                let (at, end) = lines(t, pos::offset(t, &range["start"]), range.get("end").map(|e| pos::offset(t, e)));
                out.push((apex_core::OutlineItem { level, title, at, end, ..Default::default() }, id.clone()));
            }
            if let Some(kids) = s["children"].as_array() {
                walk(t, kids, (level + 1).min(4), if id.is_empty() { &within } else { &id }, out);
            }
        }
    }
    let mut found = Vec::new();
    walk(t, result.as_array().map(Vec::as_slice).unwrap_or(&[]), 1, "", &mut found);
    // in the text's order (one that starts where another does stays
    // after it: a parent before its first child)
    found.sort_by_key(|(it, _)| it.at);
    let ids = apex_core::names::distinct(found.iter().map(|(_, id)| id.clone()));
    found.into_iter().zip(ids).map(|((it, id), distinct)| apex_core::OutlineItem { id: Some(distinct).filter(|_| !id.is_empty()), ..it }).collect()
}

/// A symbol's range `q0..q1` taken out to whole lines where it has
/// them to itself: its start to its line's, when only blanks come
/// before it there; its end past its line's newline, when only blanks
/// come after.
fn lines(t: &apex_core::text::Text, q0: usize, q1: Option<usize>) -> (usize, Option<usize>) {
    let blank = |a: usize, b: usize| (a..b).all(|q| matches!(t.char_at(q), ' ' | '\t' | '\r'));
    let start = t.line_start(t.line_of(q0));
    let at = if blank(start, q0) { start } else { q0 };
    let end = q1.map(|q1| {
        let q1 = q1.clamp(q0, t.len());
        let eol = (q1..t.len()).find(|&q| t.char_at(q) == '\n').unwrap_or(t.len());
        if blank(q1, eol) { (eol + 1).min(t.len()) } else { q1 }
    });
    (at, end)
}

#[cfg(test)]
mod root_tests {
    use super::*;

    #[test]
    fn configured_marker_overrides_nested_language_marker() {
        let root = std::env::temp_dir().join(format!("apex-lsp-marker-{}", std::process::id()));
        let package = root.join("nested/package");
        std::fs::create_dir_all(root.join(".hg")).unwrap();
        std::fs::create_dir_all(package.join("src")).unwrap();
        std::fs::write(package.join("Cargo.toml"), "[package]\nname = \"nested\"\n").unwrap();
        let file = package.join("src/lib.rs");

        let all = languages(|_| None, Vec::new());
        let rust = all.iter().find(|lang| lang.id == "rust").unwrap();
        assert_eq!(root_of(&file, rust), package);
        assert_eq!(root_of_with_marker(&file, rust, Some(".hg")), root);

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn recognizes_fblsp_file_extensions() {
        let all = languages(|_| None, Vec::new());
        for (file, want) in [("types.pyi", "python"), ("impl.cxx", "c"), ("api.hh", "c"), ("more.hxx", "c")] {
            assert_eq!(language_of(file, &all).map(|lang| lang.id.as_str()), Some(want), "{file}");
        }
    }

    #[test]
    fn any_language_is_its_extensions_and_its_server() {
        let set: std::collections::HashMap<&str, &str> = [("lsp.ocaml.ext", "ml, .mli"), ("lsp.ocaml", "ocamllsp"), ("lsp.haskell.ext", "hs"), ("lsp.c.ext", "c h"), ("lsp.go", "gopls -remote=auto")].into_iter().collect();
        let all = languages(|k| set.get(k).map(|v| v.to_string()), set.keys().map(|k| k.to_string()));
        let ocaml = language_of("/src/main.mli", &all).expect("ocaml's");
        assert_eq!((ocaml.id.as_str(), ocaml.default_server.as_str(), ocaml.exts.clone()), ("ocaml", "ocamllsp", vec!["ml".to_string(), "mli".to_string()]));
        assert_eq!(language_of("/src/Main.hs", &all), None, "no server for it: none");
        assert_eq!(language_of("/src/x.cpp", &all), None, "a known language's .ext replaces its own");
        assert_eq!(language_of("/src/x.c", &all).map(|l| l.id.as_str()), Some("c"));
    }
}

// ---- JSON-RPC over stdio ---------------------------------------------------

/// One language server process.
struct Server {
    child: Child,
    stdin: Arc<Mutex<Box<dyn Write + Send>>>,
    next_id: u64,
    initialized: bool,
    /// Whether it gives a document's symbols (`documentSymbolProvider`).
    symbols: bool,
    /// Notifications to send once initialized.
    queued: Vec<(String, Value)>,
    /// Buffers open in this server, by uri: our version counter.
    open: HashMap<String, i64>,
    /// Diagnostics per file, as last published; and as last written to
    /// the window, once they had settled (`SETTLE`).
    diagnostics: BTreeMap<String, Vec<String>>,
    settled: BTreeMap<String, Vec<String>>,
    /// When the last diagnostics came, until they are written.
    unsettled: Option<Instant>,
    /// What it is called in the session: its command's name (the label
    /// of its diagnostic window, which a restarted tool finds again).
    name: String,
    /// Its diagnostic window, once made or found.
    window: Option<WindowId>,
    /// What the server said for the user (`window/showMessage`), and of
    /// itself (exited), the latest last: below its diagnostics.
    messages: Vec<String>,
    /// Its work going on (`$/progress`), by token: how far, if it says.
    progress: HashMap<String, Option<u8>>,
    /// The progress last said on its window: (working, how far).
    said: Option<(bool, Option<u8>)>,
    /// A Lean server's goal window and what it follows (`lean.rs`).
    goals: lean::Goals,
}

impl Server {
    fn spawn(key: (String, PathBuf), cmd: &str, tx: Sender<Event>) -> Result<Server, String> {
        let mut words = cmd.split_whitespace();
        let prog = words.next().ok_or("empty server command")?;
        let mut child = Command::new(prog)
            .args(words)
            .current_dir(&key.1)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(if debug() { Stdio::inherit() } else { Stdio::null() })
            .spawn()
            .map_err(|e| format!("{cmd}: {e}"))?;
        let stdin: Box<dyn Write + Send> = Box::new(child.stdin.take().expect("piped"));
        let stdout = child.stdout.take().expect("piped");
        let k = key.clone();
        std::thread::spawn(move || {
            let mut r = std::io::BufReader::new(stdout);
            while let Some(v) = read_message(&mut r) {
                if debug() {
                    eprintln!("apex lsp < {v}");
                }
                if tx.send(Event::Lsp(k.clone(), v)).is_err() {
                    break;
                }
            }
            let _ = tx.send(Event::LspGone(k));
        });
        let name = server_name(cmd);
        Ok(Server {
            child,
            stdin: Arc::new(Mutex::new(stdin)),
            next_id: 1,
            initialized: false,
            symbols: false,
            queued: Vec::new(),
            open: HashMap::new(),
            diagnostics: BTreeMap::new(),
            settled: BTreeMap::new(),
            unsettled: None,
            name,
            window: None,
            messages: Vec::new(),
            progress: HashMap::new(),
            said: None,
            goals: lean::Goals::default(),
        })
    }

    fn send(&self, v: &Value) {
        let body = v.to_string();
        if debug() {
            eprintln!("apex lsp > {body}");
        }
        let mut w = self.stdin.lock().unwrap();
        let _ = write!(w, "Content-Length: {}\r\n\r\n{}", body.len(), body);
        let _ = w.flush();
    }

    fn request(&mut self, method: &str, params: Value) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        id
    }

    fn notify(&mut self, method: &str, params: Value) {
        if !self.initialized && method != "initialized" {
            self.queued.push((method.to_string(), params));
            return;
        }
        self.send(&json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }
}

/// What a server is called in the session (its diagnostic window's
/// label): its command's name -- the script's, when an interpreter runs
/// one (`python3 x/fake-lsp.py` is fake-lsp.py).
fn server_name(cmd: &str) -> String {
    const RUNNERS: [&str; 10] = ["python", "python3", "node", "ruby", "perl", "sh", "bash", "env", "npx", "uvx"];
    let base = |w: &str| Path::new(w).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| w.to_string());
    let mut words = cmd.split_whitespace();
    let first = words.next().unwrap_or("");
    if RUNNERS.contains(&base(first).as_str()) {
        if let Some(script) = words.find(|w| !w.starts_with('-') && !w.contains('=')) {
            return base(script);
        }
    }
    base(first)
}

#[test]
fn a_server_is_called_by_its_command_or_its_script() {
    assert_eq!(server_name("rust-analyzer"), "rust-analyzer");
    assert_eq!(server_name("/usr/local/bin/gopls -remote=auto"), "gopls");
    assert_eq!(server_name("pyright-langserver --stdio"), "pyright-langserver");
    assert_eq!(server_name("python3 /x/tests/fake-lsp.py --delay-initialize"), "fake-lsp.py");
    assert_eq!(server_name("env FOO=1 clangd"), "clangd");
}

fn read_message<R: BufRead>(r: &mut R) -> Option<Value> {
    let mut len: Option<usize> = None;
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some(v) = line.strip_prefix("Content-Length:") {
            len = v.trim().parse().ok();
        }
    }
    let len = len?;
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

/// `APEX_LSP_DEBUG` set: the JSON-RPC traffic on stderr.
fn debug() -> bool {
    std::env::var_os("APEX_LSP_DEBUG").is_some()
}

fn uri_of(path: &Path) -> String {
    let mut s = String::from("file://");
    for c in path.to_string_lossy().chars() {
        if c.is_ascii_alphanumeric() || "/-_.~".contains(c) {
            s.push(c);
        } else {
            for b in c.to_string().as_bytes() {
                s.push_str(&format!("%{b:02X}"));
            }
        }
    }
    s
}

fn path_of_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let mut out = Vec::new();
    let b = rest.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() + 1 && i + 2 <= b.len() - 1 {
            if let Ok(v) = u8::from_str_radix(&rest[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    Some(PathBuf::from(String::from_utf8_lossy(&out).to_string()))
}

// ---- the tool ----------------------------------------------------------------

enum Event {
    Lsp((String, PathBuf), Value),
    LspGone((String, PathBuf)),
}

/// What a request to a server is for, so its answer can be acted on.
enum Waiting {
    Initialize,
    /// A plumb (B3 or a verb): answer it with ACK/NACK.
    /// (`what`: the text it is of, the word at the caret -- what a
    /// list of its answers is headed by)
    Plumb { plumb: u64, verb: String, buffer: BufferId, ctx: ExecCtx, dir: String, what: String },
    /// A document's symbols, for its outline, as the text was at `version`.
    Symbols { buffer: BufferId, version: Version },
    /// Lean's goal at the caret (`lean.rs`): which asking it is of, and
    /// whether it is the expected type or the tactic state.
    Goal { asking: u64, term: bool },
}

pub struct Tool {
    remote: Remote,
    /// `-v`: every request, answer and progress report on stderr.
    verbose: bool,
    /// The verb rules installed per language, once a server of it is
    /// ready; gone with its last server.
    rules: HashMap<String, Vec<RuleId>>,
    servers: HashMap<(String, PathBuf), Server>,
    /// Open buffers this tool told a server about: buffer → (server key, uri).
    docs: HashMap<BufferId, ((String, PathBuf), String)>,
    waiting: HashMap<((String, PathBuf), u64), Waiting>,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    /// Languages whose servers could not start, so we stop trying.
    failed: Vec<(String, PathBuf)>,
    /// Documents whose outline is to be asked for again, since when: once
    /// their edits settle (`SETTLE`), their symbols.
    outline_due: HashMap<BufferId, Instant>,
}

/// Run the tool on the session at `socket`, until the link ends;
/// `verbose` says what goes on between it and the servers on stderr.
pub fn run(socket: &Path, session: &str, verbose: bool) -> Result<(), String> {
    let remote = Remote::connect_as(socket, session, "lsp", AttachmentKind::Tool).map_err(|e| format!("{}: {e}", socket.display()))?;
    // `apex tool lsp` is called lsp, not apex, in the top row and ps
    remote.announce("lsp");
    let (tx, rx) = channel();
    let mut t = Tool { remote, verbose: verbose || debug(), rules: HashMap::new(), servers: HashMap::new(), docs: HashMap::new(), waiting: HashMap::new(), tx, rx, failed: Vec::new(), outline_due: HashMap::new() };
    t.log(&format!("attached to session {session}; servers start as files of known languages open"));
    t.main_loop()
}

impl Tool {
    /// What matters on stderr: servers starting, indexing, ready, gone.
    fn log(&self, msg: &str) {
        eprintln!("apex lsp: {msg}");
    }

    /// With -v: requests, answers, progress, diagnostics.
    fn vlog(&self, msg: &str) {
        if self.verbose {
            eprintln!("apex lsp: {msg}");
        }
    }

    /// A server of `lang` is ready: its verbs are offered in that
    /// language's windows from now on (until its last server goes), so
    /// their appearing is the sign the server can be used.
    fn install_verbs(&mut self, lang: &str) -> Result<(), String> {
        if self.rules.contains_key(lang) {
            return Ok(());
        }
        let Some(l) = self.languages().into_iter().find(|l| l.id == lang) else { return Ok(()) };
        let file = format!(r"\.({})$", l.exts.join("|"));
        let mut ids = Vec::new();
        let more: &[&str] = if lang == lean::LANG { &lean::VERBS } else { &[] };
        for v in VERBS.iter().chain(more) {
            let rule = PlumbRule { says: Vec::new(), start: None, lens: None, verb: v.to_string(), owner: None, unlisted: false, tag: false, text: None, file: Some(file.clone()), kind: Some(WinKind::File), isfile: None, isdir: None, action: RuleAction::Tool("lsp".into()), win: None, to: None };
            ids.push(self.remote.rule_add(rule, 0, true, TIMEOUT)?);
        }
        self.rules.insert(lang.to_string(), ids);
        Ok(())
    }

    fn remove_verbs(&mut self, lang: &str) {
        if self.servers.keys().any(|(l, _)| l == lang) {
            return; // another server of the language is still up
        }
        if let Some(ids) = self.rules.remove(lang) {
            for id in ids {
                self.remote.send(&ClientMsg::RuleRm { id, session: false });
            }
        }
    }

    /// One message, through `before` first; false when the link ended.
    fn step(&mut self, timeout: Duration) -> bool {
        match self.remote.link.rx.recv_timeout(timeout) {
            Ok(m) => {
                self.before(&m);
                self.remote.handle(m)
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => true,
            Err(_) => false,
        }
    }

    /// Propose and wait for the answer, every message on the way seen
    /// by `before` (Remote::propose would apply them behind our back).
    fn propose(&mut self, p: Proposal, timeout: Duration) -> Result<Option<WindowId>, String> {
        let id = self.remote.link.propose(p);
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if let Some(r) = self.remote.link.applied.remove(&id) {
                return r;
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return Err("timed out waiting for the leader".into());
            }
            if !self.step(left.min(Duration::from_millis(50))) {
                return Err("connection closed".into());
            }
        }
    }
    fn setting(&self, key: &str) -> Option<String> {
        self.remote.node.state.meta.setting(self.remote.attachment(), key).map(String::from)
    }

    /// The languages there are, by the settings as they stand: the
    /// session's and this tool's own.
    fn languages(&self) -> Vec<Language> {
        let meta = &self.remote.node.state.meta;
        let keys: Vec<String> = [SERVER, self.remote.attachment()].iter().filter_map(|a| meta.settings.get(a)).flat_map(|m| m.keys().cloned()).collect();
        languages(|k| self.setting(k), keys)
    }

    fn main_loop(&mut self) -> Result<(), String> {
        loop {
            let mut busy = false;
            // the session: edits go to servers before they land in the replica
            loop {
                match self.remote.link.rx.try_recv() {
                    Ok(m) => {
                        busy = true;
                        self.before(&m);
                        if !self.remote.handle(m) {
                            return Ok(()); // the link ended
                        }
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    // the daemon is gone, its end of the link with it:
                    // so are we. (Taken for "nothing yet", this loop
                    // went round for ever, and the tool and its servers
                    // outlived every daemon that had started them.)
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => return Ok(()),
                }
            }
            let plumbs: Vec<ToolPlumb> = std::mem::take(&mut self.remote.link.plumbs);
            for p in plumbs {
                busy = true;
                self.on_plumb(p);
            }
            while let Ok(ev) = self.rx.try_recv() {
                busy = true;
                match ev {
                    Event::Lsp(key, v) => self.on_lsp(key, v),
                    Event::LspGone(key) => {
                        // it died: say so in its window, its verbs go, it
                        // is at work no longer, and it is not started again
                        self.log(&format!("the {} server for {} exited (APEX_LSP_DEBUG=1 shows its stderr)", key.0, key.1.display()));
                        if let Some(s) = self.servers.get_mut(&key) {
                            s.progress.clear();
                            s.initialized = true;
                            s.messages.push(format!("{} exited (APEX_LSP_DEBUG=1 shows why)", s.name));
                        }
                        self.say_progress(&key);
                        self.write_window(&key);
                        self.servers.remove(&key);
                        self.docs.retain(|_, (k, _)| *k != key);
                        self.failed.push(key.clone());
                        self.remove_verbs(&key.0);
                    }
                }
            }
            // diagnostics that have settled: written
            let settled: Vec<(String, PathBuf)> = self.servers.iter().filter(|(_, s)| s.unsettled.is_some_and(|t| t.elapsed() >= SETTLE)).map(|(k, _)| k.clone()).collect();
            for key in settled {
                busy = true;
                if let Some(s) = self.servers.get_mut(&key) {
                    s.unsettled = None;
                    s.settled = s.diagnostics.clone();
                }
                self.write_window(&key);
            }
            self.sync_docs();
            busy |= self.ask_symbols();
            busy |= self.follow_goals();
            if !busy {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }

    /// An entry stream message about to be applied: edits to documents
    /// a server knows become `didChange`, computed against the text as it
    /// still is.
    fn before(&mut self, m: &ServerMsg) {
        let ServerMsg::Entries { shard: Shard::Buffer(b), entries } = m else { return };
        let Some((key, uri)) = self.docs.get(b).cloned() else { return };
        let Ok(buf) = self.remote.node.state.buffer(*b) else { return };
        // several edits in one message: each against the text after the
        // previous, so keep a shadow
        let mut shadow = buf.text.clone();
        for e in entries {
            let Op::Buffer(BufferOp::Edit { q0, nd, text, .. }) = &e.op else { continue };
            let start = pos::position(&shadow, *q0);
            let end = pos::position(&shadow, q0 + nd);
            shadow.replace(*q0, *nd, text);
            self.outline_due.insert(*b, Instant::now());
            if let Some(s) = self.servers.get_mut(&key) {
                let v = s.open.entry(uri.clone()).or_insert(1);
                *v += 1;
                let version = *v;
                s.notify(
                    "textDocument/didChange",
                    json!({
                        "textDocument": { "uri": uri, "version": version },
                        "contentChanges": [{ "range": { "start": start, "end": end }, "text": text }]
                    }),
                );
            }
        }
    }

    /// Buffers of known languages get a server and a `didOpen`; buffers
    /// gone get `didClose`.
    fn sync_docs(&mut self) {
        let present: Vec<(BufferId, String)> = self.remote.node.state.buffers.values().filter(|b| b.name.starts_with('/')).map(|b| (b.id, b.name.clone())).collect();
        let langs = self.languages();
        for (b, name) in &present {
            if self.docs.contains_key(b) {
                continue;
            }
            let Some(lang) = language_of(name, &langs) else { continue };
            let path = PathBuf::from(name);
            let root_marker = self.setting(&format!("lsp.{}.root", lang.id)).or_else(|| self.setting("lsp.root"));
            let root = root_of_with_marker(&path, lang, root_marker.as_deref());
            let key = (lang.id.to_string(), root.clone());
            if self.failed.contains(&key) {
                continue;
            }
            if !self.servers.contains_key(&key) {
                let cmd = self.setting(&format!("lsp.{}", lang.id)).unwrap_or_else(|| lang.default_server.to_string());
                self.log(&format!("starting {cmd} for {} in {}", lang.id, root.display()));
                match Server::spawn(key.clone(), &cmd, self.tx.clone()) {
                    Ok(mut s) => {
                        let id = s.request(
                            "initialize",
                            json!({
                                "processId": std::process::id(),
                                "rootUri": uri_of(&root),
                                "capabilities": {
                                    "textDocument": {
                                        "synchronization": { "didSave": false },
                                        "hover": { "contentFormat": ["plaintext", "markdown"] },
                                        "documentSymbol": { "hierarchicalDocumentSymbolSupport": true },
                                        "publishDiagnostics": {}
                                    },
                                    "window": { "workDoneProgress": true }
                                },
                                "workspaceFolders": [{ "uri": uri_of(&root), "name": root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default() }]
                            }),
                        );
                        self.waiting.insert((key.clone(), id), Waiting::Initialize);
                        self.servers.insert(key.clone(), s);
                        // its window, stashed, working until it is ready
                        self.write_window(&key);
                        self.say_progress(&key);
                    }
                    Err(e) => {
                        self.log(&format!("start {cmd}: {e}"));
                        self.failed.push(key.clone());
                        self.errors(Some(&root.display().to_string()), &format!("lsp: {}: {e}\n", lang.id));
                        continue;
                    }
                }
            }
            let uri = uri_of(&path);
            let text = self.remote.node.state.buffer(*b).map(|x| x.text.to_string()).unwrap_or_default();
            let s = self.servers.get_mut(&key).unwrap();
            s.open.insert(uri.clone(), 1);
            s.notify("textDocument/didOpen", json!({ "textDocument": { "uri": uri, "languageId": lang.id, "version": 1, "text": text } }));
            self.docs.insert(*b, (key, uri));
            self.outline_due.insert(*b, Instant::now());
        }
        let gone: Vec<BufferId> = self.docs.keys().copied().filter(|b| !present.iter().any(|(p, _)| p == b)).collect();
        for b in gone {
            if let Some((key, uri)) = self.docs.remove(&b) {
                if let Some(s) = self.servers.get_mut(&key) {
                    s.open.remove(&uri);
                    s.notify("textDocument/didClose", json!({ "textDocument": { "uri": uri } }));
                }
            }
        }
    }

    /// Documents whose edits have settled: their symbols asked for, of
    /// servers ready and offering them. Whether any was.
    fn ask_symbols(&mut self) -> bool {
        let due: Vec<BufferId> = self.outline_due.iter().filter(|(_, t)| t.elapsed() >= SETTLE).map(|(b, _)| *b).collect();
        let mut asked = false;
        for b in due {
            let Some((key, uri)) = self.docs.get(&b).cloned() else {
                self.outline_due.remove(&b);
                continue;
            };
            let Some(s) = self.servers.get_mut(&key) else {
                self.outline_due.remove(&b);
                continue;
            };
            if !s.initialized {
                continue; // asked once it is
            }
            self.outline_due.remove(&b);
            if !s.symbols {
                continue;
            }
            let version = self.remote.node.state.buffer(b).map(|x| x.version).unwrap_or(0);
            let id = s.request("textDocument/documentSymbol", json!({ "textDocument": { "uri": uri } }));
            self.waiting.insert((key, id), Waiting::Symbols { buffer: b, version });
            asked = true;
        }
        asked
    }

    /// A document's symbols, its outline (`outline_of`). Not for a text
    /// that changed since it was asked: that one is asked for again.
    fn on_symbols(&mut self, buffer: BufferId, version: Version, result: &Value) {
        let Ok(buf) = self.remote.node.state.buffer(buffer) else { return };
        if buf.version != version {
            return;
        }
        let items = outline_of(&buf.text, result);
        let by = self.remote.attachment();
        let _ = self.propose(Proposal::Outline { buffer, by, items: Some(items), show: Default::default() }, TIMEOUT);
    }

    fn errors(&mut self, dir: Option<&str>, text: &str) {
        let _ = self.propose(Proposal::Errors { dir: dir.map(String::from), text: text.to_string() }, TIMEOUT);
    }

    /// A message from a server: an answer to something we asked, or a
    /// notification (diagnostics).
    fn on_lsp(&mut self, key: (String, PathBuf), v: Value) {
        if let Some(id) = v.get("id").and_then(|i| i.as_u64()) {
            if v.get("method").is_some() {
                // a request from the server: answer what we can, refuse the rest
                let method = v["method"].as_str().unwrap_or("");
                let result = match method {
                    "workspace/configuration" => json!(v["params"]["items"].as_array().map(|a| vec![Value::Null; a.len()]).unwrap_or_default()),
                    "client/registerCapability" | "workspace/workspaceFolders" => Value::Null,
                    _ => Value::Null,
                };
                if let Some(s) = self.servers.get(&key) {
                    s.send(&json!({ "jsonrpc": "2.0", "id": id, "result": result }));
                }
                return;
            }
            let Some(w) = self.waiting.remove(&(key.clone(), id)) else { return };
            match w {
                Waiting::Initialize => {
                    let mut queued = 0;
                    if let Some(s) = self.servers.get_mut(&key) {
                        s.initialized = true;
                        s.symbols = !matches!(v["result"]["capabilities"]["documentSymbolProvider"], Value::Null | Value::Bool(false));
                        s.notify("initialized", json!({}));
                        let q = std::mem::take(&mut s.queued);
                        queued = q.len();
                        for (m, p) in q {
                            s.notify(&m, p);
                        }
                    }
                    let name = v["result"]["serverInfo"]["name"].as_str().unwrap_or(&key.0).to_string();
                    let version = v["result"]["serverInfo"]["version"].as_str().map(|s| format!(" {s}")).unwrap_or_default();
                    self.log(&format!("{name}{version} ready for {} ({queued} queued notification{} sent); its verbs are offered now", key.1.display(), if queued == 1 { "" } else { "s" }));
                    if let Err(e) = self.install_verbs(&key.0.clone()) {
                        self.log(&format!("rules for {}: {e}", key.0));
                    }
                    self.say_progress(&key);
                    if key.0 == lean::LANG {
                        self.lean_ready(&key);
                    }
                }
                Waiting::Goal { asking, term } => self.on_goal(&key, asking, term, &v),
                Waiting::Symbols { buffer, version } => self.on_symbols(buffer, version, &v["result"]),
                Waiting::Plumb { plumb, verb, buffer, ctx, dir, what } => {
                    let ok = self.answer(&key, &verb, buffer, ctx, &dir, &what, &v);
                    self.vlog(&format!("{verb}: {}", if ok { "answered" } else { "nothing" }));
                    self.remote.plumb_ack(plumb, ok);
                }
            }
            return;
        }
        match v.get("method").and_then(|m| m.as_str()) {
            Some("$/progress") => {
                // indexing and the like: begin and end always, the
                // reports in between with -v
                let val = &v["params"]["value"];
                let title = val["title"].as_str().unwrap_or("").to_string();
                let message = val["message"].as_str().map(|m| format!(": {m}")).unwrap_or_default();
                let pct = val["percentage"].as_u64().map(|p| format!(" {p}%")).unwrap_or_default();
                match val["kind"].as_str() {
                    Some("begin") => self.log(&format!("{}: {title}{message}", key.0)),
                    Some("end") => self.log(&format!("{}: {title} done{message}", key.0)),
                    _ => self.vlog(&format!("{}: {title}{pct}{message}", key.0)),
                }
                // on its window: working while any of its work goes on,
                // as far along as the least far
                let token = match &v["params"]["token"] {
                    Value::String(s) => s.clone(),
                    t => t.to_string(),
                };
                let at = val["percentage"].as_u64().map(|p| p.min(100) as u8);
                if let Some(s) = self.servers.get_mut(&key) {
                    match val["kind"].as_str() {
                        Some("end") => {
                            s.progress.remove(&token);
                        }
                        Some("begin") => {
                            s.progress.insert(token, at);
                        }
                        _ => {
                            if let Some(p) = s.progress.get_mut(&token) {
                                *p = at.or(*p);
                            }
                        }
                    }
                }
                self.say_progress(&key);
            }
            Some("window/showMessage") => {
                // for the user: in its window, which says it in a toast
                let m = v["params"]["message"].as_str().unwrap_or("");
                self.log(&format!("{}: {m}", key.0));
                if let Some(s) = self.servers.get_mut(&key) {
                    let line = m.lines().next().unwrap_or("").to_string();
                    s.messages.push(format!("{}: {line}", s.name));
                    let n = s.messages.len();
                    s.messages.drain(..n.saturating_sub(MESSAGES));
                }
                self.write_window(&key);
            }
            Some("window/logMessage") => {
                let m = v["params"]["message"].as_str().unwrap_or("");
                self.vlog(&format!("{}: {m}", key.0));
            }
            Some("textDocument/publishDiagnostics") => {
                let uri = v["params"]["uri"].as_str().unwrap_or("").to_string();
                if key.0 == lean::LANG {
                    self.lean_diagnostics(&key, &uri, v["params"]["diagnostics"].as_array().cloned().unwrap_or_default());
                }
                let path = path_of_uri(&uri).map(|p| p.display().to_string()).unwrap_or(uri);
                let lines: Vec<String> = v["params"]["diagnostics"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|d| {
                                let (l, c) = (d["range"]["start"]["line"].as_u64().unwrap_or(0) + 1, d["range"]["start"]["character"].as_u64().unwrap_or(0) + 1);
                                let sev = match d["severity"].as_u64() {
                                    Some(1) => "error",
                                    Some(2) => "warning",
                                    Some(3) => "info",
                                    _ => "hint",
                                };
                                format!("{path}:{l}:{c}: {sev}: {}", d["message"].as_str().unwrap_or("").lines().next().unwrap_or(""))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                self.vlog(&format!("{}: {} diagnostic{} for {path}", key.0, lines.len(), if lines.len() == 1 { "" } else { "s" }));
                // written once they settle (`SETTLE`): a line being typed
                // has errors that go with the next key
                if let Some(s) = self.servers.get_mut(&key) {
                    if lines.is_empty() {
                        s.diagnostics.remove(&path);
                    } else {
                        s.diagnostics.insert(path, lines);
                    }
                    s.unsettled = Some(Instant::now());
                }
            }
            _ => {}
        }
    }

    /// The server's diagnostic window (at its root, labelled with its
    /// name, made stashed): found, or made.
    fn server_window(&mut self, key: &(String, PathBuf)) -> Option<WindowId> {
        let s = self.servers.get(key)?;
        if let Some(w) = s.window.filter(|w| self.remote.node.state.window(*w).is_ok()) {
            return Some(w);
        }
        let label = s.name.clone();
        let name = format!("{}/", key.1.display().to_string().trim_end_matches('/'));
        let node = &self.remote.node;
        let found = node.state.windows.keys().copied().find(|w| node.window_path(*w) == name && node.window_label(*w).as_deref() == Some(label.as_str()) && node.window_diagnostic(*w));
        let w = match found {
            Some(w) => w,
            None => {
                let col = node.state.layout.cols.last().map(|c| c.id)?;
                let w = self.propose(Proposal::NewWindow { col, name, label: Some(label), scratch: true, diagnostic: true }, TIMEOUT).ok().flatten()?;
                // its entries may still be on their way
                let deadline = Instant::now() + TIMEOUT;
                while self.remote.node.state.window(w).is_err() && Instant::now() < deadline {
                    let _ = self.step(Duration::from_millis(20));
                }
                w
            }
        };
        if let Some(s) = self.servers.get_mut(key) {
            s.window = Some(w);
        }
        Some(w)
    }

    /// The server's window written: its diagnostics as they last
    /// settled, one per line, and below them what it said for the user.
    /// The client says what is new in it in a toast.
    fn write_window(&mut self, key: &(String, PathBuf)) {
        let Some(w) = self.server_window(key) else { return };
        let Some(s) = self.servers.get(key) else { return };
        let mut text: String = s.settled.values().flat_map(|v| v.iter()).map(|l| format!("{l}\n")).collect();
        if !s.messages.is_empty() {
            if !text.is_empty() {
                text.push('\n');
            }
            text.extend(s.messages.iter().map(|m| format!("{m}\n")));
        }
        let Some(buffer) = self.remote.node.state.window(w).ok().and_then(|x| x.body_buffer()) else { return };
        if self.remote.node.state.buffer(buffer).is_ok_and(|b| b.text.to_string() == text) {
            return;
        }
        let _ = self.propose(Proposal::Reread { buffer, version: None, read: apex_server::proposal::Read::text(text.as_str()) }, TIMEOUT);
    }

    /// The server's work on its window, as its status: working from its
    /// start ("Starting") until it is ready, and while any of its
    /// `$/progress` goes on, as far along as the least far that says;
    /// else nothing to say.
    fn say_progress(&mut self, key: &(String, PathBuf)) {
        let Some(s) = self.servers.get(key) else { return };
        let working = !s.initialized || !s.progress.is_empty();
        let at = if working { s.progress.values().flatten().copied().min() } else { None };
        if s.said == Some((working, at)) {
            return;
        }
        let msg = (!s.initialized).then(|| "Starting".to_string());
        let Some(w) = self.server_window(key) else { return };
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let status = working.then(|| apex_core::WindowStatus { state: apex_core::status::State::Working, kind: None, progress: at, msg, by: self.remote.attachment(), since });
        if self.propose(Proposal::SetStatus { window: w.into(), status }, TIMEOUT).is_ok() {
            if let Some(s) = self.servers.get_mut(key) {
                s.said = Some((working, at));
            }
        }
    }

    /// A rule named us: a verb from the menu, or cmd-B3 (`Def`).
    fn on_plumb(&mut self, p: ToolPlumb) {
        let span = p.at.or(p.sel);
        let Some(span) = span else {
            self.remote.plumb_ack(p.id, false);
            return;
        };
        // A rule can become visible just before the main loop's first document
        // sync. Catch that small startup window rather than declining the verb.
        if !self.docs.contains_key(&span.buffer) {
            self.sync_docs();
        }
        let Some((key, uri)) = self.docs.get(&span.buffer).cloned() else {
            self.remote.plumb_ack(p.id, false);
            return;
        };
        if key.0 == lean::LANG && lean::VERBS.contains(&p.verb.as_str()) {
            self.lean_verb(p, key);
            return;
        }
        let Ok(buf) = self.remote.node.state.buffer(span.buffer) else {
            self.remote.plumb_ack(p.id, false);
            return;
        };
        let at = pos::position(&buf.text, span.q0);
        // (what is asked about, in words: what is selected, or the word
        // the caret is in)
        let what = {
            let (q0, q1) = if span.q1 > span.q0 { (span.q0, span.q1) } else { apex_core::node::double_click(&buf.text, span.q0) };
            buf.text.slice(q0, q1).lines().next().unwrap_or("").trim().to_string()
        };
        let td = json!({ "textDocument": { "uri": uri }, "position": at });
        let (method, params) = match p.verb.as_str() {
            "plumb" | "Def" => ("textDocument/definition", td),
            "Type" => ("textDocument/typeDefinition", td),
            "Refs" => ("textDocument/references", json!({ "textDocument": { "uri": uri }, "position": at, "context": { "includeDeclaration": true } })),
            "Hov" => ("textDocument/hover", td),
            "Sig" => ("textDocument/signatureHelp", td),
            "Fmt" => ("textDocument/formatting", json!({ "textDocument": { "uri": uri }, "options": { "tabSize": 8, "insertSpaces": false } })),
            "Rn" => {
                let new = p.text.trim();
                if new.is_empty() {
                    self.errors(Some(&p.dir), "Rn needs the new name: Rn name\n");
                    self.remote.plumb_ack(p.id, false);
                    return;
                }
                ("textDocument/rename", json!({ "textDocument": { "uri": uri }, "position": at, "newName": new }))
            }
            _ => {
                self.remote.plumb_ack(p.id, false);
                return;
            }
        };
        let Some(initialized) = self.servers.get(&key).map(|s| s.initialized) else {
            self.remote.plumb_ack(p.id, false);
            return;
        };
        if !initialized {
            self.remote.plumb_ack(p.id, true);
            self.errors(Some(&p.dir), &format!("{}: language server is still initializing\n", p.verb));
            return;
        }
        let s = self.servers.get_mut(&key).unwrap();
        let id = s.request(method, params);
        self.vlog(&format!("{}: {method} for {}", key.0, p.verb));
        self.waiting.insert((key, id), Waiting::Plumb { plumb: p.id, verb: p.verb, buffer: span.buffer, ctx: p.ctx, dir: p.dir, what });
    }

    /// Act on a server's answer to a plumb; true when it was taken.
    fn answer(&mut self, key: &(String, PathBuf), verb: &str, buffer: BufferId, _ctx: ExecCtx, dir: &str, what: &str, v: &Value) -> bool {
        let result = &v["result"];
        if result.is_null() {
            return false;
        }
        match verb {
            "plumb" | "Def" | "Type" => {
                let loc = match result {
                    Value::Array(a) => a.first().cloned(),
                    o => Some(o.clone()),
                };
                let Some(loc) = loc else { return false };
                let (uri, range) = if loc.get("targetUri").is_some() { (loc["targetUri"].clone(), loc["targetSelectionRange"].clone()) } else { (loc["uri"].clone(), loc["range"].clone()) };
                let Some(path) = uri.as_str().and_then(path_of_uri) else { return false };
                self.open_at(&path, &range)
            }
            "Refs" => {
                let Some(a) = result.as_array() else { return false };
                // a place a line, as grep writes one: the file (from the
                // directory the list is in, where it is under it), the
                // line and column, and the line's text as the file has
                // it -- enough to tell many of them by without going
                let mut files: HashMap<PathBuf, Option<String>> = HashMap::new();
                let text: String = a
                    .iter()
                    .filter_map(|l| {
                        let p = path_of_uri(l["uri"].as_str()?)?;
                        let (line, col) = (l["range"]["start"]["line"].as_u64()?, l["range"]["start"]["character"].as_u64()?);
                        let said = files.entry(p.clone()).or_insert_with(|| std::fs::read_to_string(&p).ok()).as_deref().and_then(|t| t.lines().nth(line as usize)).map(str::trim).unwrap_or("");
                        let name = p.strip_prefix(dir).unwrap_or(&p);
                        Some(format!("{}:{}:{}: {said}\n", name.display(), line + 1, col + 1).replace(": \n", ":\n"))
                    })
                    .collect();
                if text.is_empty() {
                    return false;
                }
                // (the list is what was asked for: on screen, and kept)
                let title = if what.is_empty() { "Refs".to_string() } else { format!("Refs {what}") };
                let _ = self.propose(Proposal::Output { dir: Some(dir.to_string()), title, text, exit: None }, TIMEOUT);
                true
            }
            "Hov" => {
                let c = &result["contents"];
                let text = match c {
                    Value::String(s) => s.clone(),
                    Value::Object(o) => o.get("value").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    Value::Array(a) => a.iter().map(|x| x.as_str().map(String::from).or_else(|| x.get("value").and_then(|v| v.as_str()).map(String::from)).unwrap_or_default()).collect::<Vec<_>>().join("\n"),
                    _ => String::new(),
                };
                if text.trim().is_empty() {
                    return false;
                }
                self.errors(Some(dir), &format!("{}\n", text.trim_end()));
                true
            }
            "Sig" => {
                let Some(sigs) = result["signatures"].as_array() else { return false };
                let text: String = sigs.iter().filter_map(|s| s["label"].as_str()).map(|l| format!("{l}\n")).collect();
                if text.is_empty() {
                    return false;
                }
                self.errors(Some(dir), &text);
                true
            }
            "Fmt" => {
                let Some(edits) = result.as_array() else { return false };
                let Ok(buf) = self.remote.node.state.buffer(buffer) else { return false };
                let new = pos::apply_edits(&buf.text, edits);
                if new == buf.text.to_string() {
                    return true;
                }
                let len = buf.text.len();
                let version = buf.version;
                self.propose(Proposal::ReplaceRange { select: false, dir: Some(dir.to_string()), buffer, version, q0: 0, q1: len, text: new }, TIMEOUT).is_ok()
            }
            "Rn" => {
                // the workspace edit: open buffers through the session, the
                // rest on disk
                let mut changes: Vec<(String, Vec<Value>)> = Vec::new();
                if let Some(o) = result["changes"].as_object() {
                    for (uri, edits) in o {
                        changes.push((uri.clone(), edits.as_array().cloned().unwrap_or_default()));
                    }
                }
                if let Some(a) = result["documentChanges"].as_array() {
                    for dc in a {
                        if let Some(uri) = dc["textDocument"]["uri"].as_str() {
                            changes.push((uri.to_string(), dc["edits"].as_array().cloned().unwrap_or_default()));
                        }
                    }
                }
                if changes.is_empty() {
                    return false;
                }
                let mut report = String::new();
                for (uri, edits) in changes {
                    let Some(path) = path_of_uri(&uri) else { continue };
                    let name = path.display().to_string();
                    let open = self.remote.node.state.buffers.values().find(|b| b.name == name).map(|b| (b.id, b.version, b.text.clone(), b.text.len()));
                    match open {
                        Some((b, version, text, len)) => {
                            let new = pos::apply_edits(&text, &edits);
                            let _ = self.propose(Proposal::ReplaceRange { select: false, dir: Some(dir.to_string()), buffer: b, version, q0: 0, q1: len, text: new }, TIMEOUT);
                        }
                        None => {
                            if let Ok(s) = std::fs::read_to_string(&path) {
                                let new = pos::apply_edits(&Text::new(&s), &edits);
                                let _ = std::fs::write(&path, new);
                            }
                        }
                    }
                    report.push_str(&format!("{name}: renamed\n"));
                }
                self.errors(Some(dir), &report);
                let _ = key;
                true
            }
            _ => false,
        }
    }

    /// Go to `path` at an LSP range: one jump (`Goto`), which records
    /// where the user left from; the leader opens the file if it must.
    /// The range is a selection when the buffer is here to count in, a
    /// line and column otherwise.
    fn open_at(&mut self, path: &Path, range: &Value) -> bool {
        let name = path.display().to_string();
        let open = self.remote.node.state.buffers.values().find(|b| b.name == name).map(|b| b.text.clone());
        let pos = match open {
            Some(text) => {
                let q0 = pos::offset(&text, &range["start"]);
                let q1 = pos::offset(&text, &range["end"]);
                Pos::Chars(q0, q1.max(q0))
            }
            None => Pos::LineCol(range["start"]["line"].as_u64().unwrap_or(0) as usize, range["start"]["character"].as_u64().unwrap_or(0) as usize),
        };
        self.propose(Proposal::Goto { loc: Loc { session: None, name, pos } }, TIMEOUT).is_ok()
    }
}

impl Drop for Tool {
    fn drop(&mut self) {
        for (_, mut s) in self.servers.drain() {
            let _ = s.child.kill();
        }
    }
}

#[cfg(test)]
mod symbol_tests {
    use super::*;

    /// What a symbol is called as a section: its qualified name, with
    /// what an id cannot hold made `_` or dropped.
    #[test]
    fn a_symbols_name_is_cleaned_to_what_an_id_holds() {
        for (name, id) in [("paint_lane", "paint_lane"), ("impl Trait for Foo", "impl_Trait_for_Foo"), ("Vec<T>", "Vec_T"), ("(*T).Close", "T.Close"), ("operator==", "operator"), ("__init__", "__init__"), ("-webkit-box", "webkit-box"), (".hidden", "hidden"), ("a  b", "a_b"), ("==", ""), ("größe", "größe")] {
            assert_eq!(id_part(name), id, "{name}");
            assert!(id.is_empty() || apex_core::names::is_section_id(id), "{id}");
        }
    }

    /// A server's symbols, nested (`DocumentSymbol`) and flat
    /// (`SymbolInformation`), as an outline: ids qualified by the
    /// containers and told apart where they repeat, levels from the
    /// nesting, each extent the symbol's range in whole lines.
    #[test]
    fn symbols_are_entries_with_qualified_ids_and_their_ranges() {
        let src = "use x;\n\nimpl Lane {\n    fn paint(&self) {\n    }\n\n    fn paint(&mut self) {}\n}\n\nstruct P { x: i32 }\nfn main() {}\n";
        let t = apex_core::text::Text::new(src);
        let at = |s: &str| src[..src.find(s).unwrap()].chars().count();
        let r = |l0: u64, c0: u64, l1: u64, c1: u64| json!({ "start": { "line": l0, "character": c0 }, "end": { "line": l1, "character": c1 } });
        let nested = json!([
            { "name": "impl Lane", "range": r(2, 0, 7, 1), "selectionRange": r(2, 5, 2, 9), "children": [
                { "name": "paint", "range": r(3, 4, 4, 5), "selectionRange": r(3, 7, 3, 12) },
                { "name": "paint", "range": r(6, 4, 6, 26), "selectionRange": r(6, 7, 6, 12) },
            ] },
            { "name": "P", "range": r(9, 0, 9, 19), "selectionRange": r(9, 7, 9, 8), "children": [
                { "name": "x", "range": r(9, 11, 9, 17), "selectionRange": r(9, 11, 9, 12) },
            ] },
            { "name": "main", "range": r(10, 0, 10, 12), "selectionRange": r(10, 3, 10, 7) },
        ]);
        let got: Vec<_> = outline_of(&t, &nested).into_iter().map(|i| (i.level, i.title, i.id.unwrap(), i.at, i.end.unwrap())).collect();
        let e = |level: u8, title: &str, id: &str, at: usize, end: usize| (level, title.to_string(), id.to_string(), at, end);
        assert_eq!(
            got,
            vec![
                e(1, "impl Lane", "impl_Lane", at("impl Lane"), at("\nstruct")),
                // its line's start, the blanks before it its own; through its line's end
                e(2, "paint", "impl_Lane.paint", at("    fn paint(&self)"), at("\n    fn paint(&mut")),
                e(2, "paint", "impl_Lane.paint-1", at("    fn paint(&mut"), at("}\n\nstruct")),
                e(1, "P", "P", at("struct P"), at("fn main")),
                // one that shares its line is its range and no more
                e(2, "x", "P.x", at("x: i32"), at(" }\nfn main")),
                e(1, "main", "main", at("fn main"), src.chars().count()),
            ]
        );
        // flat: the container by its name, every level 1
        let flat = json!([
            { "name": "Close", "containerName": "(*T)", "location": { "uri": "file:///x", "range": r(3, 4, 4, 5) } },
            { "name": "main", "location": { "uri": "file:///x", "range": r(10, 0, 10, 12) } },
            { "name": "==", "location": { "uri": "file:///x", "range": r(0, 0, 0, 6) } },
        ]);
        let got: Vec<_> = outline_of(&t, &flat).into_iter().map(|i| (i.level, i.id, i.at)).collect();
        // (a name with nothing an id holds has no id: its place in the outline)
        assert_eq!(got, vec![(1, None, 0), (1, Some("T.Close".to_string()), at("    fn paint(&self)")), (1, Some("main".to_string()), at("fn main"))]);
        assert!(outline_of(&t, &Value::Null).is_empty());
    }
}
