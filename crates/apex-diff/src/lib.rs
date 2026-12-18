//! Unified diffs as a page. What `diff -u` or `git diff` writes, laid
//! out side by side the way rsc's review lays out a change -- the old
//! file on the left and the new on the right, each with its line
//! numbers -- and kept plain, as acme is: the paper, the text, a dim
//! line where a hunk starts, and one pale tint for a removed line and
//! one for an added line, nothing more. Every file name and line number
//! is a link to its place in the file on disk:
//! `apexfile://localhost/path?line=N`, which a page in apex opens in a
//! text window at that line.
//!
//! The colours are the page's theme (`--apex-*`, which apex gives every
//! page and rewrites when the theme changes), with acme's light ones for
//! a page seen anywhere else. Added is a pale green and removed a pale
//! orange rather than Gerrit's red: red runs into green for a reader
//! with deuteranopia where orange does not.
//!
//! Nothing here touches the filesystem: paths in the diff are resolved
//! against the base directory given, as they are written.

use std::fmt::Write;
use std::path::Path;

pub mod view;

/// The label of a window a diff is shown in, as it is made
/// (`apex_tool::Tool::diff`, which finds its window again by it). A
/// window that still has it has not been called anything by its user.
pub const LABEL: &str = "Diff";

/// One file's part of a diff.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct File {
    /// The path before, as the diff names it (`a/` taken off a git diff's);
    /// none for a file the diff makes.
    pub old: Option<String>,
    /// The path after; none for a file the diff deletes.
    pub new: Option<String>,
    /// What the diff says about the file besides its lines: a mode, a
    /// rename, "Binary files … differ".
    pub notes: Vec<String>,
    pub hunks: Vec<Hunk>,
}

impl File {
    /// The name to show: the new path, else the old.
    pub fn name(&self) -> &str {
        self.new.as_deref().or(self.old.as_deref()).unwrap_or("?")
    }

    /// Lines added and removed.
    pub fn counts(&self) -> (usize, usize) {
        let mut add = 0;
        let mut del = 0;
        for h in &self.hunks {
            for l in &h.lines {
                match l {
                    Line::Add(_) => add += 1,
                    Line::Del(_) => del += 1,
                    _ => {}
                }
            }
        }
        (add, del)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    pub old_start: usize,
    pub new_start: usize,
    /// What follows the second `@@`: the function the hunk is in, as
    /// `diff -p` and git name it.
    pub section: String,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Same(String),
    Del(String),
    Add(String),
    /// `\ No newline at end of file`, after the line it is about.
    NoNewline,
}

/// The files of a unified diff, in order. Text before the first file
/// (a commit message, `git show`'s header) and lines no diff writes are
/// passed over; a hunk ends when it has as many lines as its header
/// says, so a `--- ` starting the next file is never taken for a removal.
/// git's diffs as git writes them for a terminal too: in colour, with
/// its other prefixes (`diff.mnemonicPrefix`'s `i/` and `w/`) or none,
/// and a merge's combined diff (`diff --cc`), which is read as the
/// merge's result against its first parent, ours.
pub fn parse(text: &str) -> Vec<File> {
    let text = uncoloured(text);
    let mut files: Vec<File> = Vec::new();
    // this file's diff --git line said it was git's
    let mut git = false;
    // and that its names have git's prefixes (a/ and b/, or others), to go
    let mut prefixed = false;
    // lines of the open hunk still to come, old side and new
    let (mut old_left, mut new_left) = (0usize, 0usize);
    // the columns a line of the open hunk starts with: one, or a combined
    // diff's one for each parent
    let mut cols = 1;
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        if old_left > 0 || new_left > 0 {
            let Some(h) = files.last_mut().and_then(|f| f.hunks.last_mut()) else {
                old_left = 0;
                new_left = 0;
                continue;
            };
            if cols > 1 && !line.starts_with('\\') {
                // ours is the first column; a line the others alone have
                // is neither ours nor the result's
                let tags: Vec<char> = line.chars().take(cols).collect();
                if tags.len() == cols && tags.iter().all(|c| matches!(c, ' ' | '-' | '+')) || line.is_empty() {
                    let rest: String = line.chars().skip(cols).collect();
                    match tags.first().copied().unwrap_or(' ') {
                        '-' => {
                            h.lines.push(Line::Del(rest));
                            old_left = old_left.saturating_sub(1);
                        }
                        '+' => {
                            h.lines.push(Line::Add(rest));
                            new_left = new_left.saturating_sub(1);
                        }
                        _ if tags.contains(&'-') => {}
                        _ => {
                            h.lines.push(Line::Same(rest));
                            old_left = old_left.saturating_sub(1);
                            new_left = new_left.saturating_sub(1);
                        }
                    }
                    continue;
                }
                old_left = 0;
                new_left = 0;
            }
            // a blank context line whose space an editor took is still one
            let (tag, rest) = match line.chars().next() {
                Some(c) => (c, &line[c.len_utf8()..]),
                None => (' ', ""),
            };
            match tag {
                ' ' => {
                    h.lines.push(Line::Same(rest.to_string()));
                    old_left = old_left.saturating_sub(1);
                    new_left = new_left.saturating_sub(1);
                    continue;
                }
                '-' => {
                    h.lines.push(Line::Del(rest.to_string()));
                    old_left = old_left.saturating_sub(1);
                    continue;
                }
                '+' => {
                    h.lines.push(Line::Add(rest.to_string()));
                    new_left = new_left.saturating_sub(1);
                    continue;
                }
                '\\' => {
                    h.lines.push(Line::NoNewline);
                    continue;
                }
                // not a hunk's line: the hunk was shorter than it said
                _ => {
                    old_left = 0;
                    new_left = 0;
                }
            }
        }
        if cols > 1 && old_left == 0 && new_left == 0 {
            cols = 1;
        }
        // said of the last line, which ended its hunk
        if line.starts_with("\\ ") {
            if let Some(h) = files.last_mut().and_then(|f| f.hunks.last_mut()) {
                h.lines.push(Line::NoNewline);
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("diff --git ") {
            git = true;
            let mut f = File::default();
            // the names, for a diff with no --- and +++ (a mode change,
            // a rename, a binary file): "a/x b/x", unquoted
            let (a, b, with) = split_git_names(rest);
            prefixed = with;
            f.old = clean(&a, prefixed);
            f.new = clean(&b, prefixed);
            files.push(f);
            continue;
        }
        if let Some(name) = line.strip_prefix("diff --cc ").or_else(|| line.strip_prefix("diff --combined ")) {
            // a merge's: the one name, and a/ and b/ on its --- and +++
            (git, prefixed) = (true, true);
            let name = clean(name, false);
            files.push(File { old: name.clone(), new: name, ..File::default() });
            continue;
        }
        if line.starts_with("--- ") && lines.get(i).is_some_and(|n| n.starts_with("+++ ")) {
            let (old, new) = (&line[4..], &lines[i][4..]);
            i += 1;
            // a git diff's file began at its diff --git line; any other
            // diff's begins here
            let continuing = git && files.last().is_some_and(|f| f.hunks.is_empty());
            if !continuing {
                git = false;
                files.push(File::default());
            }
            let git_names = if git { prefixed } else { old.starts_with("a/") && new.starts_with("b/") };
            let f = files.last_mut().unwrap();
            f.old = clean(old, git_names);
            f.new = clean(new, git_names);
            continue;
        }
        if let Some(h) = hunk_header(line) {
            if let Some(f) = files.last_mut() {
                old_left = h.1;
                new_left = h.3;
                cols = h.5;
                f.hunks.push(Hunk { old_start: h.0, new_start: h.2, section: h.4, lines: Vec::new() });
            }
            continue;
        }
        // what a diff says about a file besides its lines
        if let Some(f) = files.last_mut().filter(|f| f.hunks.is_empty()) {
            let note = line.trim();
            let said = ["new file mode", "deleted file mode", "old mode", "new mode", "rename from", "rename to", "copy from", "copy to", "similarity index", "Binary files"];
            if said.iter().any(|s| note.starts_with(s)) {
                if note.starts_with("new file mode") {
                    f.old = None;
                }
                if note.starts_with("deleted file mode") {
                    f.new = None;
                }
                // a rename's names as they are, whatever the prefixes
                if let Some(n) = note.strip_prefix("rename from ").or_else(|| note.strip_prefix("copy from ")) {
                    f.old = clean(n, false);
                }
                if let Some(n) = note.strip_prefix("rename to ").or_else(|| note.strip_prefix("copy to ")) {
                    f.new = clean(n, false);
                }
                f.notes.push(note.to_string());
            }
        }
    }
    files
}

/// `@@ -a,b +c,d @@ section`: the starts, the lengths (1 when a length
/// is not written), what follows, and the columns its lines start with.
/// A combined diff's, `@@@ -a,b -c,d +e,f @@@`, has a column and an old
/// range for each parent: the first parent's is the one given.
fn hunk_header(line: &str) -> Option<(usize, usize, usize, usize, String, usize)> {
    let ats = line.chars().take_while(|c| *c == '@').count();
    if ats < 2 {
        return None;
    }
    let mark = "@".repeat(ats);
    let rest = line.strip_prefix(&format!("{mark} -"))?;
    let (ranges, section) = rest.split_once(&format!(" {mark}")).unwrap_or((rest, ""));
    let (olds, new) = ranges.split_once(" +")?;
    let old = olds.split(" -").next()?;
    let range = |r: &str| -> Option<(usize, usize)> {
        match r.split_once(',') {
            Some((s, n)) => Some((s.parse().ok()?, n.parse().ok()?)),
            None => Some((r.parse().ok()?, 1)),
        }
    };
    let (a, b) = range(old)?;
    let (c, d) = range(new)?;
    Some((a, b, c, d, section.trim().to_string(), ats - 1))
}

/// git's prefixes for a name: `a/` and `b/`, `diff.mnemonicPrefix`'s
/// `c/`, `i/`, `w/` and `o/`, and `1/` and `2/` for two files outside a
/// tree.
fn git_prefix(name: &str) -> Option<&str> {
    let mut c = name.chars();
    match (c.next(), c.next()) {
        (Some('a' | 'b' | 'c' | 'i' | 'w' | 'o' | '1' | '2'), Some('/')) => Some(&name[2..]),
        _ => None,
    }
}

/// The two unquoted names a diff --git line writes, and whether they
/// have git's prefixes: split where the two are one name (with
/// prefixes, `a/x b/x`, or without, `x x`); else, the names differing (a
/// rename), where the second's prefix is.
fn split_git_names(s: &str) -> (String, String, bool) {
    let spaces = s.char_indices().filter(|(_, c)| *c == ' ').map(|(i, _)| i);
    for at in spaces.clone() {
        let (a, b) = (&s[..at], &s[at + 1..]);
        if a == b {
            return (a.to_string(), b.to_string(), false);
        }
        if git_prefix(a).is_some() && git_prefix(a) == git_prefix(b) {
            return (a.to_string(), b.to_string(), true);
        }
    }
    for at in spaces {
        let (a, b) = (&s[..at], &s[at + 1..]);
        if git_prefix(a).is_some() && git_prefix(b).is_some() {
            return (a.to_string(), b.to_string(), true);
        }
    }
    (s.to_string(), String::new(), false)
}

/// A name as a diff line gives it: the timestamp after a tab dropped,
/// git's quoting undone, git's prefix taken off a name that has one,
/// and `/dev/null` (a file made or deleted) as none.
fn clean(name: &str, prefixed: bool) -> Option<String> {
    let name = name.split('\t').next().unwrap_or("").trim_end();
    let name = unquote(name);
    if name == "/dev/null" || name.is_empty() {
        return None;
    }
    if prefixed {
        if let Some(rest) = git_prefix(&name) {
            return Some(rest.to_string());
        }
    }
    Some(name)
}

/// The text without a terminal's colours (`git diff --color`): each
/// escape `ESC [ ... m`, and any other CSI, taken out.
pub fn uncoloured(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains('\x1b') {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut c = text.chars().peekable();
    while let Some(ch) = c.next() {
        if ch == '\x1b' && c.peek() == Some(&'[') {
            c.next();
            // parameters and intermediates, to the final byte
            while let Some(x) = c.next() {
                if ('@'..='~').contains(&x) {
                    break;
                }
            }
            continue;
        }
        out.push(ch);
    }
    std::borrow::Cow::Owned(out)
}

/// git's C-style quoting of an odd name ("a/with\ttab"), undone.
fn unquote(s: &str) -> String {
    let Some(inner) = s.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else { return s.to_string() };
    let mut out = Vec::new();
    let mut b = inner.bytes();
    while let Some(c) = b.next() {
        if c != b'\\' {
            out.push(c);
            continue;
        }
        match b.next() {
            Some(b'n') => out.push(b'\n'),
            Some(b't') => out.push(b'\t'),
            Some(d @ b'0'..=b'7') => {
                // three octal digits: a byte of the name's UTF-8
                let mut v = (d - b'0') as u32;
                for _ in 0..2 {
                    if let Some(e @ b'0'..=b'7') = b.clone().next() {
                        b.next();
                        v = v * 8 + (e - b'0') as u32;
                    }
                }
                out.push(v as u8);
            }
            Some(o) => out.push(o),
            None => {}
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A row of the side-by-side table: the old file's line on the left, the
/// new file's on the right, either side absent where the other has a
/// line of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub left: Option<(usize, String)>,
    pub right: Option<(usize, String)>,
    pub kind: Kind,
    /// The line of the new file this row is at: what its numbers open. A
    /// removed line is at the line of the new file where it was.
    pub at: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The same on both sides.
    Same,
    /// A line removed and one added in its place.
    Changed,
    /// Removed, with nothing in its place.
    Removed,
    /// Added, with nothing it replaced.
    Added,
    /// `\ No newline at end of file`.
    NoNewline,
}

/// A hunk's rows: context on both sides; a run of removed lines and the
/// run of added lines after it paired off row by row, the longer run's
/// rest against nothing.
pub fn rows(h: &Hunk) -> Vec<Row> {
    let mut out = Vec::new();
    let (mut o, mut n) = (h.old_start, h.new_start);
    let mut i = 0;
    while i < h.lines.len() {
        match &h.lines[i] {
            Line::Same(t) => {
                out.push(Row { left: Some((o, t.clone())), right: Some((n, t.clone())), kind: Kind::Same, at: n.max(1) });
                o += 1;
                n += 1;
                i += 1;
            }
            Line::NoNewline => {
                out.push(Row { left: None, right: None, kind: Kind::NoNewline, at: n.saturating_sub(1).max(1) });
                i += 1;
            }
            Line::Del(_) | Line::Add(_) => {
                let mut dels = Vec::new();
                while let Some(Line::Del(t)) = h.lines.get(i) {
                    dels.push(t.clone());
                    i += 1;
                }
                let mut adds = Vec::new();
                while let Some(Line::Add(t)) = h.lines.get(i) {
                    adds.push(t.clone());
                    i += 1;
                }
                for k in 0..dels.len().max(adds.len()) {
                    let left = dels.get(k).map(|t| (o + k, t.clone()));
                    let right = adds.get(k).map(|t| (n + k, t.clone()));
                    let kind = match (&left, &right) {
                        (Some(_), Some(_)) => Kind::Changed,
                        (Some(_), None) => Kind::Removed,
                        _ => Kind::Added,
                    };
                    // a removed line is where the new file carries on
                    let at = if right.is_some() { n + k } else { n + adds.len() };
                    out.push(Row { left, right, kind, at: at.max(1) });
                }
                o += dels.len();
                n += adds.len();
            }
        }
    }
    out
}

/// A link to the file at `path` (under `base` unless absolute) at `line`:
/// what a page in apex opens in a text window there. Through apex's own
/// scheme, `apexfile://`, not `file://`: a page from a buffer has no
/// origin WebKit lets reach a `file:` URL, and it refuses the navigation
/// before apex could hear of it.
pub fn file_url(base: &Path, path: &str, line: usize) -> String {
    let p = if Path::new(path).is_absolute() { Path::new(path).to_path_buf() } else { base.join(path) };
    let mut out = String::from("apexfile://localhost");
    for c in p.to_string_lossy().bytes() {
        if c.is_ascii_alphanumeric() || b"/-._~".contains(&c) {
            out.push(c as char);
        } else {
            let _ = write!(out, "%{c:02X}");
        }
    }
    let _ = write!(out, "?line={line}");
    out
}

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

/// The directory `names` (paths) share, with its slash: what all of
/// them begin with, cut back to a whole component, and never the whole
/// of a name (its file is its own). Nothing shared, or no names: empty.
pub fn shared_dir<'a>(names: impl IntoIterator<Item = &'a str>) -> &'a str {
    let mut names = names.into_iter();
    let Some(first) = names.next() else { return "" };
    // (one name: its directory)
    let mut n = first.rfind('/').map_or(0, |i| i + 1);
    for name in names {
        let same = first.bytes().zip(name.bytes()).take(n).take_while(|(a, b)| a == b).count();
        n = first[..same].rfind('/').map_or(0, |i| i + 1);
    }
    &first[..n]
}

/// The page: a summary, then each file -- its name (a link to the file,
/// at its first hunk), how much it changed, what the diff said of it,
/// and its hunks side by side, each after a dim line saying where it
/// starts.
pub fn page(files: &[File], base: &Path) -> String {
    let mut out = String::new();
    let (adds, dels) = files.iter().map(File::counts).fold((0, 0), |a, c| (a.0 + c.0, a.1 + c.1));
    // the outline's list of its files (`data-apex-*`, which apex reads
    // off any page): the directory they share said once and left off
    // each, the list wide enough to read them, and a name too long
    // still cut at its start, its end being the file
    let lead = shared_dir(files.iter().map(File::name));
    let _ = write!(out, "<!doctype html><html data-apex-outline-wide data-apex-outline-lead=\"{}\"><head>", esc(lead));
    // Prev and Next are the page's own: B2 on them in its tag runs them
    // here (a page says the words it answers, and apex asks it)
    let _ = write!(out, "<meta charset=\"utf-8\"><meta name=\"apex-verbs\" content=\"Prev Next\"><title>Diff</title><style>{STYLE}</style></head><body>");
    let _ = write!(
        out,
        "<div class=\"summary\">{} file{} changed, <span class=\"plus\">+{adds}</span> <span class=\"minus\">\u{2212}{dels}</span></div>",
        files.len(),
        if files.len() == 1 { "" } else { "s" }
    );
    if files.is_empty() {
        out.push_str("<p class=\"empty\">No differences.</p>");
    }
    for f in files {
        // lines are links into the new file; a deleted file has none
        let link = |line: usize| f.new.as_deref().map(|p| file_url(base, p, line));
        let first = f.hunks.first().map(|h| h.new_start.max(1)).unwrap_or(1);
        let (a, d) = f.counts();
        out.push_str("<section class=\"file\"><h2 data-apex-crop=\"start\">");
        match link(first) {
            Some(u) => {
                let _ = write!(out, "<a class=\"name\" href=\"{}\">{}</a>", esc(&u), esc(f.name()));
            }
            None => {
                let _ = write!(out, "<span class=\"name\">{}</span>", esc(f.name()));
            }
        }
        if let (Some(o), Some(n)) = (&f.old, &f.new) {
            if o != n {
                let _ = write!(out, " <span class=\"from\">from {}</span>", esc(o));
            }
        }
        let _ = write!(out, " <span class=\"delta\"><span class=\"plus\">+{a}</span> <span class=\"minus\">\u{2212}{d}</span></span>");
        for n in &f.notes {
            let _ = write!(out, " <span class=\"note\">{}</span>", esc(n));
        }
        out.push_str("</h2>");
        if f.hunks.is_empty() {
            out.push_str("</section>");
            continue;
        }
        // both layouts, and the page's width chooses (STYLE): side by
        // side where each side has room for a line, one above the other
        // where it has not
        let mut split = String::from("<table class=\"diff split\"><colgroup><col class=\"numcol\"><col><col class=\"numcol\"><col></colgroup><tbody>");
        let mut inline = String::from("<table class=\"diff inline\"><colgroup><col class=\"numcol\"><col class=\"numcol\"><col></colgroup><tbody>");
        for h in &f.hunks {
            let band = format!("@@ \u{2212}{} +{} @@ {}", h.old_start, h.new_start, esc(&h.section));
            let _ = write!(split, "<tr class=\"hunk\"><td colspan=\"4\">{band}</td></tr>");
            let _ = write!(inline, "<tr class=\"hunk\"><td colspan=\"3\">{band}</td></tr>");
            let cells: Vec<Cells> = rows(h).iter().map(|r| cells(r, link(r.at))).collect();
            split_rows(&mut split, &cells);
            inline_rows(&mut inline, &cells);
        }
        split.push_str("</tbody></table>");
        inline.push_str("</tbody></table>");
        out.push_str(&split);
        out.push_str(&inline);
        out.push_str("</section>");
    }
    let _ = write!(out, "<script>{SCRIPT}</script></body></html>");
    out
}

/// A row's parts as both layouts draw them: each side's number (a link
/// when the file is there to open), text and tint -- removed on the
/// left, added on the right, whether or not the other side has a line --
/// or none where that side has no line.
struct Cells {
    kind: Kind,
    left: Option<(String, String, &'static str)>,
    right: Option<(String, String, &'static str)>,
}

fn cells(r: &Row, u: Option<String>) -> Cells {
    let num = |n: usize| match &u {
        Some(u) => format!("<a href=\"{}\">{n}</a>", esc(u)),
        None => n.to_string(),
    };
    let (lclass, rclass) = if r.kind == Kind::Same { ("", "") } else { ("del", "add") };
    Cells {
        kind: r.kind,
        left: r.left.as_ref().map(|(n, t)| (num(*n), esc(t), lclass)),
        right: r.right.as_ref().map(|(n, t)| (num(*n), esc(t), rclass)),
    }
}

/// Side by side: the old line and the new on one row, a side with no
/// line on it blank.
fn split_rows(out: &mut String, rows: &[Cells]) {
    for c in rows {
        if c.kind == Kind::NoNewline {
            out.push_str("<tr class=\"nonl\"><td></td><td colspan=\"3\">No newline at end of file</td></tr>");
            continue;
        }
        let side = |s: &Option<(String, String, &'static str)>| match s {
            Some((n, t, class)) => format!("<td class=\"num\">{n}</td><td class=\"code {class}\">{t}</td>"),
            None => "<td class=\"num\"></td><td class=\"code\"></td>".to_string(),
        };
        let chg = if c.kind == Kind::Same { "" } else { " class=\"chg\"" };
        let _ = write!(out, "<tr{chg}>{}{}</tr>", side(&c.left), side(&c.right));
    }
}

/// One above the other, as `diff -u` writes it: a line both sides share
/// once, with both its numbers; a changed run's removed lines, then its
/// added ones, each with the number of the side it is on.
fn inline_rows(out: &mut String, rows: &[Cells]) {
    let mut i = 0;
    while i < rows.len() {
        let c = &rows[i];
        match c.kind {
            Kind::NoNewline => {
                out.push_str("<tr class=\"nonl\"><td colspan=\"2\"></td><td>No newline at end of file</td></tr>");
                i += 1;
            }
            Kind::Same => {
                let (ln, lt, _) = c.left.as_ref().expect("a shared line has both sides");
                let (rn, _, _) = c.right.as_ref().expect("a shared line has both sides");
                let _ = write!(out, "<tr><td class=\"num\">{ln}</td><td class=\"num\">{rn}</td><td class=\"code\">{lt}</td></tr>");
                i += 1;
            }
            _ => {
                let run = rows[i..].iter().take_while(|c| matches!(c.kind, Kind::Changed | Kind::Removed | Kind::Added)).count();
                for c in &rows[i..i + run] {
                    if let Some((n, t, class)) = &c.left {
                        let _ = write!(out, "<tr class=\"chg\"><td class=\"num\">{n}</td><td class=\"num\"></td><td class=\"code {class}\">{t}</td></tr>");
                    }
                }
                for c in &rows[i..i + run] {
                    if let Some((n, t, class)) = &c.right {
                        let _ = write!(out, "<tr class=\"chg\"><td class=\"num\"></td><td class=\"num\">{n}</td><td class=\"code {class}\">{t}</td></tr>");
                    }
                }
                i += run;
            }
        }
    }
}

/// A diff's text as its page, its paths under `base`.
pub fn render(text: &str, base: &Path) -> String {
    page(&parse(text), base)
}

/// review's layout -- a fixed table of number, code, number, code, the
/// code wrapping where it must -- kept as plain as acme: no bands, boxes
/// or bold, the numbers and a hunk's start dim, a file's name a line of
/// text with a rule under it. Each colour is the page's theme variable,
/// with acme's light one for a page seen outside apex.
const STYLE: &str = r#"
:root {
  --bg: var(--apex-bg, #FFFFEA); --fg: var(--apex-fg, #000);
  --rule: var(--apex-rule, #C8C8B8); --dim: var(--apex-dim, #6F6F60);
  --add: var(--apex-add, #D8F0DC); --del: var(--apex-del, #FFECC8);
}
* { box-sizing: border-box; }
body { margin: 0; background: var(--bg); color: var(--fg); font: 13px var(--apex-font, "Lucida Grande", -apple-system, sans-serif); font-feature-settings: var(--apex-font-features, normal); }
a { color: inherit; text-decoration: none; }
a:hover { text-decoration: underline; }
.summary { padding: 8px 12px; color: var(--dim); }
.empty { padding: 0 12px; color: var(--dim); }
section.file { margin: 0 0 16px; }
/* a file's name stays at the top while its lines go by */
h2 { position: sticky; top: 0; z-index: 1; margin: 0; padding: 4px 12px; font: inherit; background: var(--bg); border-bottom: 1px solid var(--rule); }
h2 .from, h2 .delta, h2 .note { color: var(--dim); margin-left: 6px; }
table.diff { width: 100%; border-collapse: collapse; table-layout: fixed; font: var(--apex-mono-size, 12px)/16px var(--apex-mono, Menlo, monospace); font-feature-settings: var(--apex-mono-features, normal); tab-size: 4; }
col.numcol { width: 6ch; }
/* side by side while each side has room for a line of code, about 70
   columns of it beside its number; one above the other below that, as
   the page narrows with its column -- no render, the page decides */
table.inline { display: none; }
@media (max-width: 1100px) {
  table.split { display: none; }
  table.inline { display: table; }
}
td { padding: 0; vertical-align: top; }
td.num { text-align: right; padding-right: 8px; color: var(--dim); user-select: none; }
td.num a { display: block; cursor: pointer; }
/* review breaks a long line anywhere, which suits a browser's whole
   width; a page in apex is half a column, where that splits every other
   word, so a line breaks where it has room to (a space), and a token is
   split only when it will not fit on a line of its own */
td.code { white-space: pre-wrap; overflow-wrap: anywhere; padding: 0 6px 0 calc(6px + 2ch); text-indent: -2ch; }
td.code.add { background: var(--add); }
td.code.del { background: var(--del); }
/* a tint is all that told an added line from a removed one, and to a
   colour-blind reader the two tints are one: diff's own + and − before
   the line, in a gutter every line keeps (a wrapped line hangs clear of
   it). Generated, so a drag over the code neither selects nor copies it */
td.code::before { content: ""; display: inline-block; width: 2ch; text-indent: 0; color: var(--dim); user-select: none; -webkit-user-select: none; }
td.code.add::before { content: "+"; }
td.code.del::before { content: "\2212"; }
tr.hunk td { color: var(--dim); padding: 8px 8px 2px; }
tr.nonl td { color: var(--dim); }
/* the chunk Prev or Next landed on: a bar down the edge of its first
   row, as review's cursor has */
tr.cursor td:first-child { box-shadow: inset 2px 0 0 var(--dim); }
"#;

/// A line number opens its file there; nothing else on a line is a link,
/// so a click in the code places nothing and a drag selects.
///
/// Prev and Next (the page's verbs, `apexVerb`) move between chunks as
/// review's p and n do, Gerrit's sense of a chunk: a run of changed
/// lines, several of which a hunk may hold. Each goes from the chunk it
/// last landed on -- unless the page has been scrolled away from that
/// one, when it goes from what is in view -- to the start of the next
/// run in the layout showing, across files, and brings it up to a few
/// lines below the file's header, so the lines leading into it stay in
/// sight; a chunk already there is left where it is.
const SCRIPT: &str = r#"
(function () {  var cur = null;
  function rows() {
    return Array.prototype.filter.call(document.querySelectorAll('table.diff tr'), function (r) { return r.offsetParent !== null; });
  }
  function starts() {
    var all = rows(), out = [];
    for (var i = 0; i < all.length; i++) {
      if (all[i].classList.contains('chg') && !(i > 0 && all[i - 1].classList.contains('chg'))) out.push(all[i]);
    }
    return out;
  }
  function header(row) {
    var h = row.closest('section') && row.closest('section').querySelector('h2');
    return h ? h.getBoundingClientRect().height : 0;
  }
  // where a landed chunk sits: below the file's header, with some lines
  // above it in view (review's ten, or a third of a short window)
  function margin(row) {
    var lh = parseFloat(getComputedStyle(row).lineHeight) || 16;
    return header(row) + Math.min(10 * lh, window.innerHeight / 3);
  }
  function land(row) {
    if (cur) cur.classList.remove('cursor');
    cur = row;
    row.classList.add('cursor');
    var at = row.getBoundingClientRect().top, top = header(row), m = margin(row);
    if (at >= top && at <= m) return;
    var max = Math.max(document.documentElement.scrollHeight - window.innerHeight, 0);
    window.scrollTo(0, Math.min(Math.max(window.scrollY + at - m, 0), max));
  }
  window.apexVerb = function (w) {
    if (w !== 'Next' && w !== 'Prev') return false;
    var s = starts();
    if (!s.length) return true;
    var i = s.indexOf(cur), seen = false;
    if (i >= 0) {
      var t = cur.getBoundingClientRect();
      seen = t.bottom > 0 && t.top < window.innerHeight;
    }
    if (seen) {
      i += w === 'Next' ? 1 : -1;
    } else if (w === 'Next') {
      // the first at or below the top of what is in view: from the top of
      // the page, the first chunk, as review's n goes first to the first
      i = s.findIndex(function (r) { return r.getBoundingClientRect().top >= header(r) - 1; });
    } else {
      i = -1;
      for (var k = s.length - 1; k >= 0; k--) {
        if (s[k].getBoundingClientRect().top < header(s[k]) - 1) { i = k; break; }
      }
    }
    if (i >= 0 && i < s.length) land(s[i]);
    return true;
  };
})();
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_directory_paths_share_is_whole_components_and_never_a_file() {
        assert_eq!(shared_dir(["a/b/c.rs", "a/b/d/e.rs", "a/b/f.rs"]), "a/b/");
        assert_eq!(shared_dir(["a/bc/x.rs", "a/bd/y.rs"]), "a/", "not half a name");
        assert_eq!(shared_dir(["a/b/c.rs", "a/b/c.rs"]), "a/b/", "the file is its own");
        assert_eq!(shared_dir(["a/b/c.rs"]), "a/b/");
        assert_eq!(shared_dir(["a/b.rs", "c/d.rs"]), "");
        assert_eq!(shared_dir(["main.rs", "lib.rs"]), "");
        assert_eq!(shared_dir(std::iter::empty()), "");
    }

    #[test]
    fn the_page_says_how_its_outline_is_listed() {
        let html = render("diff --git a/src/a/x.rs b/src/a/x.rs\n--- a/src/a/x.rs\n+++ b/src/a/x.rs\n@@ -1 +1 @@\n-a\n+b\ndiff --git a/src/b/y.rs b/src/b/y.rs\n--- a/src/b/y.rs\n+++ b/src/b/y.rs\n@@ -1 +1 @@\n-a\n+b\n", Path::new("/r"));
        assert!(html.contains("<html data-apex-outline-wide data-apex-outline-lead=\"src/\">"), "{}", &html[..120]);
        assert_eq!(html.matches("<h2 data-apex-crop=\"start\">").count(), 2);
    }

    pub(crate) const GIT: &str = "\
commit 1234
Author: someone

    a message, with a line that starts
    --- like this, which is not a file

diff --git a/src/main.rs b/src/main.rs
index 1111111..2222222 100644
--- a/src/main.rs
+++ b/src/main.rs
@@ -1,4 +1,5 @@ fn main() {
 use std::io;
-let x = 1;
+let x = 2;
+let y = 3;
 fn f() {}
 fn g() {}
diff --git a/new.txt b/new.txt
new file mode 100644
index 0000000..3333333
--- /dev/null
+++ b/new.txt
@@ -0,0 +1,2 @@
+hello
+world
diff --git a/gone.txt b/gone.txt
deleted file mode 100644
--- a/gone.txt
+++ /dev/null
@@ -1 +0,0 @@
-bye
\\ No newline at end of file
";

    #[test]
    fn a_git_diff_is_its_files_with_their_names_as_the_tree_has_them() {
        let files = parse(GIT);
        assert_eq!(files.len(), 3, "the commit message is no file: {files:#?}");
        assert_eq!(files[0].old.as_deref(), Some("src/main.rs"));
        assert_eq!(files[0].new.as_deref(), Some("src/main.rs"), "a/ and b/ come off");
        assert_eq!(files[0].hunks.len(), 1);
        assert_eq!(files[0].hunks[0].section, "fn main() {");
        assert_eq!(files[0].counts(), (2, 1));
        assert_eq!(files[1].old, None, "a new file was nothing before");
        assert_eq!(files[1].new.as_deref(), Some("new.txt"));
        assert!(files[1].notes.iter().any(|n| n.starts_with("new file mode")));
        assert_eq!(files[2].new, None, "a deleted file is nothing after");
        assert_eq!(files[2].hunks[0].lines, vec![Line::Del("bye".into()), Line::NoNewline]);
    }

    #[test]
    fn git_diff_as_git_writes_it_otherwise_is_the_same_files() {
        // diff.mnemonicPrefix's names, git diff --no-prefix's, and a
        // rename under mnemonic prefixes, its names its own
        let mnemonic = "diff --git i/f.txt w/f.txt\nindex 4dc8328..f04eb26 100644\n--- i/f.txt\n+++ w/f.txt\n@@ -1,3 +1,3 @@\n one\n-TWO main\n+2\n three\n";
        let none = "diff --git f.txt f.txt\nindex 4dc8328..f04eb26 100644\n--- f.txt\n+++ f.txt\n@@ -1,3 +1,3 @@\n one\n-TWO main\n+2\n three\n";
        let unprefixed_dir = "diff --git b/c.txt b/c.txt\n--- b/c.txt\n+++ b/c.txt\n@@ -1 +1 @@\n-x\n+y\n";
        for text in [mnemonic, none] {
            let f = parse(text);
            assert_eq!((f.len(), f[0].old.as_deref(), f[0].new.as_deref(), f[0].counts()), (1, Some("f.txt"), Some("f.txt"), (1, 1)), "{text}");
        }
        assert_eq!(parse(unprefixed_dir)[0].name(), "b/c.txt", "with no prefixes, a directory b is the name's");
        let renamed = parse("diff --git c/old.txt i/new.txt\nsimilarity index 100%\nrename from old.txt\nrename to new.txt\n");
        assert_eq!((renamed[0].old.as_deref(), renamed[0].new.as_deref()), (Some("old.txt"), Some("new.txt")));
        // git diff --color: the same, its colours gone
        let coloured = "\x1b[1mdiff --git a/f.txt b/f.txt\x1b[m\n\x1b[1mindex 4dc8328..f04eb26 100644\x1b[m\n\x1b[1m--- a/f.txt\x1b[m\n\x1b[1m+++ b/f.txt\x1b[m\n\x1b[36m@@ -1,3 +1,3 @@\x1b[m\n one\x1b[m\n\x1b[31m-TWO main\x1b[m\n\x1b[32m+\x1b[m\x1b[32m2\x1b[m\n three\x1b[m\n";
        assert_eq!(parse(coloured), parse(&mnemonic.replace("i/", "a/").replace("w/", "b/")));
    }

    #[test]
    fn a_merges_combined_diff_is_its_result_against_ours() {
        // git diff with a conflict in the tree
        let cc = "diff --cc f.txt\nindex 4dc8328,2339517..0000000\n--- a/f.txt\n+++ b/f.txt\n@@@ -1,3 -1,3 +1,7 @@@\n  one\n++<<<<<<< HEAD\n +TWO main\n++=======\n+ TWO side\n++>>>>>>> side\n  three\n";
        let f = parse(cc);
        assert_eq!((f.len(), f[0].old.as_deref(), f[0].new.as_deref()), (1, Some("f.txt"), Some("f.txt")));
        let h = &f[0].hunks[0];
        assert_eq!((h.old_start, h.new_start), (1, 1));
        let add = |s: &str| Line::Add(s.into());
        let same = |s: &str| Line::Same(s.into());
        assert_eq!(h.lines, vec![same("one"), add("<<<<<<< HEAD"), same("TWO main"), add("======="), add("TWO side"), add(">>>>>>> side"), same("three")]);
        // a line theirs alone had is on neither side; ours alone, removed
        let theirs = parse("diff --cc g\n--- a/g\n+++ b/g\n@@@ -1,2 -1,2 +1,2 @@@\n  a\n -theirs alone\n- ours alone\n++new\n");
        assert_eq!(theirs[0].hunks[0].lines, vec![same("a"), Line::Del("ours alone".into()), add("new")]);
    }

    #[test]
    fn a_plain_diff_u_keeps_its_names_and_drops_their_timestamps() {
        let text = "--- old/a.c\t2026-01-01 10:00:00.000000000 +0000\n+++ new/a.c\t2026-01-02 10:00:00.000000000 +0000\n@@ -2 +2 @@\n-a\n+b\n";
        let files = parse(text);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].old.as_deref(), Some("old/a.c"), "no a/ prefix, so nothing comes off");
        assert_eq!(files[0].new.as_deref(), Some("new/a.c"));
        assert_eq!(files[0].hunks[0].old_start, 2, "a hunk length of one need not be written");
        // and a --- inside a hunk is a removed line, not the next file
        let text = "--- a\n+++ b\n@@ -1,2 +1 @@\n--- x\n same\n";
        let files = parse(text);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].hunks[0].lines, vec![Line::Del("-- x".into()), Line::Same("same".into())]);
    }

    #[test]
    fn removed_and_added_runs_pair_off_side_by_side() {
        let h = Hunk {
            old_start: 10,
            new_start: 20,
            section: String::new(),
            lines: vec![Line::Same("a".into()), Line::Del("b".into()), Line::Del("c".into()), Line::Add("B".into()), Line::Same("d".into()), Line::Add("e".into())],
        };
        let r = rows(&h);
        let shape: Vec<(Option<usize>, Option<usize>, Kind, usize)> = r.iter().map(|r| (r.left.as_ref().map(|l| l.0), r.right.as_ref().map(|l| l.0), r.kind, r.at)).collect();
        assert_eq!(
            shape,
            vec![
                (Some(10), Some(20), Kind::Same, 20),
                (Some(11), Some(21), Kind::Changed, 21),
                // removed with nothing in its place: where the new file carries on
                (Some(12), None, Kind::Removed, 22),
                (Some(13), Some(22), Kind::Same, 22),
                (None, Some(23), Kind::Added, 23),
            ]
        );
    }

    #[test]
    fn side_by_side_a_line_is_removed_changed_or_added_and_nothing_more() {
        let text = "--- a\n+++ b\n@@ -1,4 +1,4 @@\n-was\n+now\n same\n-gone\n also\n+new\n";
        let html = render(text, Path::new("/w"));
        let split = &html[html.find("<table class=\"diff split\">").unwrap()..html.find("<table class=\"diff inline\">").unwrap()];
        let row = |w: &str| {
            let at = split[..split.find(w).unwrap()].rfind("<tr").unwrap();
            split[at..at + split[at..].find("</tr>").unwrap()].to_string()
        };
        // removed: the left tinted, nothing on the right
        assert!(row("gone").contains("code del\">gone") && !row("gone").contains("code add"), "{}", row("gone"));
        // changed: removed on the left, added on the right, the line whole
        assert!(row("was").contains("code del\">was</td>") && row("was").contains("code add\">now</td>"), "{}", row("was"));
        // added: the right tinted, nothing on the left
        assert!(row("new").contains("code add\">new") && !row("new").contains("code del"), "{}", row("new"));
        assert!(!row("same").contains("add") && !row("same").contains("del"), "{}", row("same"));
    }

    #[test]
    fn an_added_line_and_a_removed_one_are_told_apart_without_their_tints() {
        let html = render("--- a\n+++ b\n@@ -1,3 +1,3 @@\n top\n-red\n+blue\n end\n", Path::new("/w"));
        // a + and a − before the line, generated: in the page's style, not its text
        assert!(html.contains("td.code.add::before { content: \"+\"; }"), "{html}");
        assert!(html.contains("td.code.del::before { content: \"\\2212\"; }"), "{html}");
        let marker = &html[html.find("td.code::before").expect("the gutter")..];
        assert!(marker[..marker.find('}').unwrap()].contains("user-select: none"), "not selected with the code");
        // on the cells both layouts tint, and no others
        let (s, i) = (html.find("<table class=\"diff split\">").unwrap(), html.find("<table class=\"diff inline\">").unwrap());
        for table in [&html[s..i], &html[i..html[i..].find("</table>").unwrap() + i]] {
            assert_eq!(table.matches("<td class=\"code del\">red</td>").count(), 1, "{table}");
            assert_eq!(table.matches("<td class=\"code add\">blue</td>").count(), 1, "{table}");
            assert!(table.contains("<td class=\"code\">top</td>") || table.contains("<td class=\"code \">top</td>"), "{table}");
            // and the lines themselves as they were: nothing to copy but the code
            assert!(!table.contains(">+blue") && !table.contains(">\u{2212}red"), "{table}");
        }
    }

    #[test]
    fn wide_it_is_side_by_side_and_narrow_one_above_the_other() {
        let text = "--- a\n+++ b\n@@ -1,4 +1,3 @@\n top\n-red\n-tan\n+blue\n end\n";
        let html = render(text, Path::new("/w"));
        let (s, i) = (html.find("<table class=\"diff split\">").expect("side by side"), html.find("<table class=\"diff inline\">").expect("inline"));
        let (split, inline) = (&html[s..i], &html[i..]);
        // side by side, red and blue share a row: the change pairs off
        let row = &split[split.find("red").unwrap()..];
        assert!(row.find("blue").unwrap() < row.find("</tr>").unwrap(), "{split}");
        // one above the other, as diff -u writes it: the removed run, then the added
        let at = |w: &str| inline.find(w).unwrap();
        assert!(at("top") < at("red") && at("red") < at("tan") && at("tan") < at("blue") && at("blue") < at("end"), "{inline}");
        // a shared line once, with both its numbers
        assert!(inline.contains("<td class=\"num\"><a href=\"apexfile://localhost/w/b?line=1\">1</a></td><td class=\"num\"><a href=\"apexfile://localhost/w/b?line=1\">1</a></td>"), "{inline}");
        // and the page's width chooses between them
        assert!(html.contains("@media (max-width: 1100px)"));
    }

    #[test]
    fn the_page_answers_prev_and_next_and_marks_what_they_move_between() {
        let html = render("--- a\n+++ b\n@@ -1,3 +1,3 @@\n top\n-red\n+blue\n end\n", Path::new("/w"));
        assert!(html.contains("<meta name=\"apex-verbs\" content=\"Prev Next\">"), "{html}");
        assert!(html.contains("window.apexVerb"));
        // the changed rows, in both layouts; the shared ones not
        assert_eq!(html.matches("<tr class=\"chg\"").count(), 3, "one side by side, two one above the other: {html}");
        let top = &html[html.find("top").unwrap() - 120..html.find("top").unwrap()];
        assert!(!top.contains("chg"), "{top}");
    }

    #[test]
    fn every_line_number_and_name_links_to_its_place_in_the_file() {
        let html = render(GIT, Path::new("/work/repo"));
        // the name, at its first hunk; each number, at its line of the new file
        assert!(html.contains("<a class=\"name\" href=\"apexfile://localhost/work/repo/src/main.rs?line=1\""), "{html}");
        assert!(html.contains("<td class=\"num\"><a href=\"apexfile://localhost/work/repo/src/main.rs?line=3\">3</a></td>"), "the added y");
        // and only those: a click on a line itself, or a hunk's start, goes nowhere
        assert!(!html.contains("data-href") && !html.contains("addEventListener('click'"), "{html}");
        // a deleted file has nowhere to go
        assert!(!html.contains("gone.txt?line"), "no links into a file that is gone");
        // what the diff holds is text, whatever it says
        let html = render("--- a\n+++ b\n@@ -1 +1 @@\n-<b>&\n+<i>&\n", Path::new("/w"));
        assert!(html.contains("&lt;b&gt;&amp;") && html.contains("&lt;i&gt;&amp;"), "{html}");
        // names with room in them are escaped for a URL
        assert_eq!(file_url(Path::new("/w"), "a b/c#d.rs", 3), "apexfile://localhost/w/a%20b/c%23d.rs?line=3");
        assert_eq!(file_url(Path::new("/w"), "/abs/x.rs", 1), "apexfile://localhost/abs/x.rs?line=1");
    }
}
