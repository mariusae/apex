//! A diff's text read for a view that draws from the text itself, not
//! from a page made of it: every line of the source is here, with where
//! it is in the source and what it is -- a file's header, a hunk's
//! start, a line removed or added, and which added line a removed one is
//! shown beside. Where a thing is, it is in runes (`chars()`), never
//! bytes.
//!
//! It is `parse`'s reading: the same files, hunks and lines, of the same
//! text. The text is taken as it is, so one in a terminal's colours is
//! `uncoloured` first by whoever has it; taking the colours out here
//! would leave every place said a place in some other text.

use super::{clean, hunk_header, split_git_names};

/// A diff's text, line by line, and the files it is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    /// Every line of the source, in order.
    pub lines: Vec<Line>,
    pub files: Vec<File>,
}

/// One source line. [start, end) in runes of the source; the newline is
/// not in it (nor the carriage return before one).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub start: usize,
    pub end: usize,
    /// Where a hunk line's text starts, after its marker: `start + 1`,
    /// but `end` for a blank context line whose space an editor took, and
    /// after a marker for each parent in a merge's combined diff. `start`
    /// for a line that is not a hunk's.
    pub text: usize,
    pub what: What,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    /// Not part of any file: text before the first file (a commit's
    /// message), or junk between. Drawn as it is.
    Prose,
    /// The first line a diff says of file `0` (its `diff --git` or
    /// `diff --cc` line, or its `---` line when there is nothing before
    /// it): where the file's header is drawn.
    Head(usize),
    /// The other lines said of a file before its hunks (index, mode,
    /// rename, `---`, `+++`, Binary files...): not drawn, the header says
    /// them. And a line of a combined diff that a parent other than the
    /// first alone had, which is on neither side.
    Meta(usize),
    /// A hunk's `@@` line.
    Hunk { file: usize, hunk: usize },
    /// Lines of a hunk. Their text starts one rune after `start`, after
    /// the marker ' ', '-' or '+' (`Line::text` says where exactly).
    /// `old` and `new` are 1-based line numbers in the old and new file.
    Same { file: usize, hunk: usize, old: usize, new: usize },
    /// `pair`: the index in `View::lines` of the Add line shown beside it
    /// side by side, if any: paired as `rows` pairs them, a run of
    /// removed lines against the run of added lines that follows it, row
    /// by row.
    /// `emph`: the parts of this line that changed against its pair, as
    /// [start, end) rune ranges in the source (inside this line's text),
    /// in order and apart; empty when unpaired or nothing is emphasised.
    Del { file: usize, hunk: usize, old: usize, pair: Option<usize>, emph: Vec<(usize, usize)> },
    /// As `Del`, its `pair` the Del line it is beside.
    Add { file: usize, hunk: usize, new: usize, pair: Option<usize>, emph: Vec<(usize, usize)> },
    /// `\ No newline at end of file`
    NoNewline { file: usize, hunk: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Modified,
    /// Nothing before: the old name is none (`/dev/null`).
    New,
    /// Nothing after.
    Deleted,
    /// Both names, and they differ.
    Renamed,
}

/// One file's part of the diff.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    /// The names, as `crate::File` has them.
    pub old: Option<String>,
    pub new: Option<String>,
    pub kind: Kind,
    /// As `crate::File::notes`.
    pub notes: Vec<String>,
    /// Lines added and removed.
    pub adds: usize,
    pub dels: usize,
    /// The index in `View::lines` of its Head line.
    pub head: usize,
    pub hunks: Vec<Hunk>,
}

impl File {
    /// The name to show: the new path, else the old.
    pub fn name(&self) -> &str {
        self.new.as_deref().or(self.old.as_deref()).unwrap_or("?")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    /// The index in `View::lines` of its `@@` line.
    pub line: usize,
    /// The starts as the `@@` line says them; the lengths counted from
    /// the lines that are there.
    pub old_start: usize,
    pub old_len: usize,
    pub new_start: usize,
    pub new_len: usize,
    /// The text after the second `@@`.
    pub section: String,
    /// How many lines of the new file are not shown before this hunk:
    /// since the end of the hunk before it, or since the file's first
    /// line.
    pub before: usize,
}

/// A line longer than this (in runes) is not looked into for what
/// changed in it.
const LONG: usize = 1000;

/// The lines of `text`, each with its [start, end) in runes: split at
/// newlines, as `str::lines` splits them.
fn source(text: &str) -> Vec<(&str, usize, usize)> {
    let mut out = Vec::new();
    let mut at = 0;
    for piece in text.split_inclusive('\n') {
        let line = bare(piece);
        out.push((line, at, at + line.chars().count()));
        at += piece.chars().count();
    }
    out
}

/// A line without its newline, and the carriage return before one.
fn bare(piece: &str) -> &str {
    match piece.strip_suffix('\n') {
        Some(l) => l.strip_suffix('\r').unwrap_or(l),
        None => piece,
    }
}

/// Where a side of a hunk starts, from what its `@@` line says: the
/// start said, but a side said to have no lines (`+4,0`) names the line
/// it comes after.
fn first(start: usize, said: usize) -> usize {
    if said == 0 { start + 1 } else { start }
}

/// The file and hunk a hunk's line is of.
fn of(what: &What) -> Option<(usize, usize)> {
    match what {
        What::Same { file, hunk, .. } | What::Del { file, hunk, .. } | What::Add { file, hunk, .. } | What::NoNewline { file, hunk } => Some((*file, *hunk)),
        _ => None,
    }
}

/// The diff `text` read line by line: what `parse` reads, each thing
/// with its place. The text has no terminal's colours in it
/// (`uncoloured` takes them out).
pub fn view(text: &str) -> View {
    let src = source(text);
    let mut lines: Vec<Line> = Vec::with_capacity(src.len());
    let mut files: Vec<File> = Vec::new();
    // each hunk's lines, as indices into `lines`, the hunks in order
    let mut bodies: Vec<Vec<usize>> = Vec::new();
    // as parse has them: this file's diff --git line said it was git's,
    // and that its names have git's prefixes
    let (mut git, mut prefixed) = (false, false);
    // this file said "GIT binary patch": what follows is its data
    let mut binary = false;
    // lines of the open hunk still to come, old side and new
    let (mut old_left, mut new_left) = (0usize, 0usize);
    let mut cols = 1;
    // the numbers of the open hunk's next lines
    let (mut o, mut n) = (0usize, 0usize);
    let blank = |old: Option<String>, new: Option<String>, head: usize| File { old, new, kind: Kind::Modified, notes: Vec::new(), adds: 0, dels: 0, head, hunks: Vec::new() };
    let mut i = 0;
    while i < src.len() {
        let (line, start, end) = src[i];
        let at = lines.len();
        i += 1;
        let mk = |what: What, text: usize| Line { start, end, text, what };
        let l = 'line: {
            if old_left > 0 || new_left > 0 {
                let Some(file) = files.len().checked_sub(1).filter(|f| !files[*f].hunks.is_empty()) else {
                    old_left = 0;
                    new_left = 0;
                    break 'line mk(What::Prose, start);
                };
                // the line's marker ('x' for a line on neither side), and
                // how many columns of markers it starts with
                let mut mark: Option<(char, usize)> = None;
                if cols > 1 && !line.starts_with('\\') {
                    let tags: Vec<char> = line.chars().take(cols).collect();
                    if tags.len() == cols && tags.iter().all(|c| matches!(c, ' ' | '-' | '+')) || line.is_empty() {
                        let c = match tags.first().copied().unwrap_or(' ') {
                            '-' => '-',
                            '+' => '+',
                            _ if tags.contains(&'-') => 'x',
                            _ => ' ',
                        };
                        mark = Some((c, cols));
                    } else {
                        old_left = 0;
                        new_left = 0;
                    }
                }
                if mark.is_none() {
                    match line.chars().next().unwrap_or(' ') {
                        c @ (' ' | '-' | '+' | '\\') => mark = Some((c, 1)),
                        // not a hunk's line: the hunk was shorter than it said
                        _ => {
                            old_left = 0;
                            new_left = 0;
                        }
                    }
                }
                if let Some((c, width)) = mark {
                    let f = &mut files[file];
                    let hunk = f.hunks.len() - 1;
                    let h = &mut f.hunks[hunk];
                    let text = (start + width).min(end);
                    let l = match c {
                        ' ' => {
                            old_left = old_left.saturating_sub(1);
                            new_left = new_left.saturating_sub(1);
                            h.old_len += 1;
                            h.new_len += 1;
                            o += 1;
                            n += 1;
                            mk(What::Same { file, hunk, old: o - 1, new: n - 1 }, text)
                        }
                        '-' => {
                            old_left = old_left.saturating_sub(1);
                            h.old_len += 1;
                            f.dels += 1;
                            o += 1;
                            mk(What::Del { file, hunk, old: o - 1, pair: None, emph: Vec::new() }, text)
                        }
                        '+' => {
                            new_left = new_left.saturating_sub(1);
                            h.new_len += 1;
                            f.adds += 1;
                            n += 1;
                            mk(What::Add { file, hunk, new: n - 1, pair: None, emph: Vec::new() }, text)
                        }
                        '\\' => mk(What::NoNewline { file, hunk }, start),
                        _ => break 'line mk(What::Meta(file), start),
                    };
                    if let Some(b) = bodies.last_mut() {
                        b.push(at);
                    }
                    break 'line l;
                }
            }
            if cols > 1 && old_left == 0 && new_left == 0 {
                cols = 1;
            }
            // said of the last line, which ended its hunk
            if line.starts_with("\\ ") {
                let Some(file) = files.len().checked_sub(1).filter(|f| !files[*f].hunks.is_empty()) else {
                    break 'line mk(What::Prose, start);
                };
                if let Some(b) = bodies.last_mut() {
                    b.push(at);
                }
                break 'line mk(What::NoNewline { file, hunk: files[file].hunks.len() - 1 }, start);
            }
            if let Some(rest) = line.strip_prefix("diff --git ") {
                git = true;
                binary = false;
                let (a, b, with) = split_git_names(rest);
                prefixed = with;
                files.push(blank(clean(&a, prefixed), clean(&b, prefixed), at));
                break 'line mk(What::Head(files.len() - 1), start);
            }
            if let Some(name) = line.strip_prefix("diff --cc ").or_else(|| line.strip_prefix("diff --combined ")) {
                (git, prefixed) = (true, true);
                binary = false;
                let name = clean(name, false);
                files.push(blank(name.clone(), name, at));
                break 'line mk(What::Head(files.len() - 1), start);
            }
            if line.starts_with("--- ") && src.get(i).is_some_and(|n| n.0.starts_with("+++ ")) {
                let (old, new) = (&line[4..], &src[i].0[4..]);
                // a git diff's file began at its diff --git line; any
                // other diff's begins here
                let continuing = git && files.last().is_some_and(|f| f.hunks.is_empty());
                if !continuing {
                    git = false;
                    binary = false;
                    files.push(blank(None, None, at));
                }
                let git_names = if git { prefixed } else { old.starts_with("a/") && new.starts_with("b/") };
                let file = files.len() - 1;
                files[file].old = clean(old, git_names);
                files[file].new = clean(new, git_names);
                lines.push(mk(if continuing { What::Meta(file) } else { What::Head(file) }, start));
                let (_, start, end) = src[i];
                i += 1;
                break 'line Line { start, end, text: start, what: What::Meta(file) };
            }
            if let Some(h) = hunk_header(line) {
                let Some(file) = files.len().checked_sub(1) else { break 'line mk(What::Prose, start) };
                old_left = h.1;
                new_left = h.3;
                cols = h.5;
                (o, n) = (h.0, h.2);
                let f = &mut files[file];
                f.hunks.push(Hunk { line: at, old_start: h.0, old_len: 0, new_start: h.2, new_len: 0, section: h.4, before: 0 });
                bodies.push(Vec::new());
                break 'line mk(What::Hunk { file, hunk: f.hunks.len() - 1 }, start);
            }
            // what a diff says about a file besides its lines
            if let Some(file) = files.len().checked_sub(1).filter(|f| files[*f].hunks.is_empty()) {
                let f = &mut files[file];
                let note = line.trim();
                let said = ["new file mode", "deleted file mode", "old mode", "new mode", "rename from", "rename to", "copy from", "copy to", "similarity index", "Binary files"];
                if said.iter().any(|s| note.starts_with(s)) {
                    if note.starts_with("new file mode") {
                        f.old = None;
                    }
                    if note.starts_with("deleted file mode") {
                        f.new = None;
                    }
                    if let Some(n) = note.strip_prefix("rename from ").or_else(|| note.strip_prefix("copy from ")) {
                        f.old = clean(n, false);
                    }
                    if let Some(n) = note.strip_prefix("rename to ").or_else(|| note.strip_prefix("copy to ")) {
                        f.new = clean(n, false);
                    }
                    f.notes.push(note.to_string());
                    break 'line mk(What::Meta(file), start);
                }
                // and what parse passes over, which is the file's all the
                // same: its index line, a combined diff's mode, a binary
                // patch and its data
                if note.starts_with("GIT binary patch") {
                    binary = true;
                }
                if binary || ["index ", "dissimilarity index ", "mode "].iter().any(|s| note.starts_with(s)) {
                    break 'line mk(What::Meta(file), start);
                }
            }
            mk(What::Prose, start)
        };
        lines.push(l);
    }

    // a removed run against the added run after it, row by row, as rows
    // pairs them, and what changed between the two of a pair
    let chars = |k: usize| -> String { src[k].0.chars().skip(lines[k].text - lines[k].start).collect() };
    let mut pairs: Vec<(usize, usize, String, String)> = Vec::new();
    for body in &bodies {
        let mut i = 0;
        while i < body.len() {
            if !matches!(lines[body[i]].what, What::Del { .. } | What::Add { .. }) {
                i += 1;
                continue;
            }
            let dels = body[i..].iter().take_while(|k| matches!(lines[**k].what, What::Del { .. })).count();
            let adds = body[i + dels..].iter().take_while(|k| matches!(lines[**k].what, What::Add { .. })).count();
            for k in 0..dels.min(adds) {
                let (d, a) = (body[i + k], body[i + dels + k]);
                pairs.push((d, a, chars(d), chars(a)));
            }
            i += dels + adds;
        }
    }
    for (d, a, old, new) in pairs {
        let (eo, en) = emphasis(&old, &new);
        for (k, other, e) in [(d, a, eo), (a, d, en)] {
            let at = lines[k].text;
            if let What::Del { pair, emph, .. } | What::Add { pair, emph, .. } = &mut lines[k].what {
                *pair = Some(other);
                *emph = e.into_iter().map(|(s, e)| (at + s, at + e)).collect();
            }
        }
    }

    for f in &mut files {
        f.kind = match (&f.old, &f.new) {
            (None, Some(_)) => Kind::New,
            (Some(_), None) => Kind::Deleted,
            (Some(a), Some(b)) if a != b => Kind::Renamed,
            _ => Kind::Modified,
        };
        // the next line of the new file not yet shown
        let mut shown = 1;
        for h in &mut f.hunks {
            let said = hunk_header(src[h.line].0).map_or(h.new_len, |x| x.3);
            let at = first(h.new_start, said);
            h.before = at.saturating_sub(shown);
            shown = at + h.new_len;
        }
    }
    View { lines, files }
}

/// A line's tokens, as [start, end) in its runes: a run of word
/// characters (letters, digits, the underscore), a run of whitespace,
/// and any other character by itself.
fn tokens(s: &[char]) -> Vec<(usize, usize)> {
    let class = |c: char| {
        if c.is_alphanumeric() || c == '_' {
            1
        } else if c.is_whitespace() {
            2
        } else {
            0
        }
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() {
        let k = class(s[i]);
        let mut j = i + 1;
        while k != 0 && j < s.len() && class(s[j]) == k {
            j += 1;
        }
        out.push((i, j));
        i = j;
    }
    out
}

/// Word-level change between two lines' texts (no markers): the changed
/// parts of each, as [start, end) rune ranges within that string. The
/// tokens one has and the other has not, by their longest common
/// subsequence; parts that touch are one, and so are two with a single
/// unchanged rune between them. None for lines that are equal, for a
/// line over 1000 runes, and for two lines with no word or mark in
/// common: there the whole line is the change, and marking all of it
/// says nothing.
pub fn emphasis(old: &str, new: &str) -> (Vec<(usize, usize)>, Vec<(usize, usize)>) {
    let none = (Vec::new(), Vec::new());
    if old == new {
        return none;
    }
    let (a, b): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    if a.len() > LONG || b.len() > LONG {
        return none;
    }
    let (ta, tb) = (tokens(&a), tokens(&b));
    let same = |i: usize, j: usize| a[ta[i].0..ta[i].1] == b[tb[j].0..tb[j].1];
    // the tokens both start with and both end with are no part of the search
    let mut pre = 0;
    while pre < ta.len() && pre < tb.len() && same(pre, pre) {
        pre += 1;
    }
    let mut suf = 0;
    while suf < ta.len() - pre && suf < tb.len() - pre && same(ta.len() - 1 - suf, tb.len() - 1 - suf) {
        suf += 1;
    }
    let (n, m) = (ta.len() - pre - suf, tb.len() - pre - suf);
    // lcs[i][j]: the longest common subsequence of a's tokens from i and
    // b's from j
    let w = m + 1;
    let mut lcs = vec![0u16; (n + 1) * w];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i * w + j] = if same(pre + i, pre + j) { lcs[(i + 1) * w + j + 1] + 1 } else { lcs[(i + 1) * w + j].max(lcs[i * w + j + 1]) };
        }
    }
    let solid = |t: &(usize, usize)| !a[t.0].is_whitespace();
    let mut common = ta[..pre].iter().chain(&ta[ta.len() - suf..]).any(solid);
    let mark = |out: &mut Vec<(usize, usize)>, t: (usize, usize)| match out.last_mut() {
        Some(l) if l.1 == t.0 => l.1 = t.1,
        _ => out.push(t),
    };
    let (mut da, mut db) = (Vec::new(), Vec::new());
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && same(pre + i, pre + j) {
            common |= solid(&ta[pre + i]);
            i += 1;
            j += 1;
        } else if j == m || i < n && lcs[(i + 1) * w + j] >= lcs[i * w + j + 1] {
            mark(&mut da, ta[pre + i]);
            i += 1;
        } else {
            mark(&mut db, tb[pre + j]);
            j += 1;
        }
    }
    if !common {
        return none;
    }
    // two parts with one unchanged rune between them read as one
    let joined = |parts: Vec<(usize, usize)>| {
        let mut out: Vec<(usize, usize)> = Vec::new();
        for p in parts {
            match out.last_mut() {
                Some(l) if p.0 <= l.1 + 1 => l.1 = p.1,
                _ => out.push(p),
            }
        }
        out
    };
    (joined(da), joined(db))
}

/// More of the file around a hunk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expand {
    /// `n` more lines of context above this hunk (those nearest it).
    Up(usize),
    /// `n` more lines below the hunk before this one (an error for the
    /// file's first hunk).
    Down(usize),
    /// Every line hidden before this hunk.
    All,
}

/// What `expand` says of a file that has changed since the diff was made.
const STALE: &str = "the file is not as the diff has it";

/// A hunk's `@@` line for these starts and lengths. A side with no lines
/// names the line it comes after.
fn header(old: usize, old_len: usize, new: usize, new_len: usize, section: &str) -> String {
    let at = |start: usize, len: usize| if len == 0 { start.saturating_sub(1) } else { start };
    let mut out = format!("@@ -{},{} +{},{} @@", at(old, old_len), old_len, at(new, new_len), new_len);
    if !section.is_empty() {
        out.push(' ');
        out.push_str(section);
    }
    out.push('\n');
    out
}

/// The diff `text` with more context shown before hunk `hunk` of file
/// `file`, read from `new_file`, the text of the new file as it is now.
/// Returns the whole new diff text: the lines added as context, the `@@`
/// line of the hunk that has them rewritten (and, when every line
/// between two hunks is shown, the two made one), all else as it was.
/// Nothing to add is the text unchanged. An error when the file's lines
/// are not the lines the diff has for it.
pub fn expand(text: &str, file: usize, hunk: usize, how: Expand, new_file: &str) -> Result<String, String> {
    let v = view(text);
    let src: Vec<&str> = text.split_inclusive('\n').collect();
    let f = v.files.get(file).ok_or("no such file")?;
    let h = f.hunks.get(hunk).ok_or("no such hunk")?;
    let prev = hunk.checked_sub(1).map(|p| &f.hunks[p]);
    if prev.is_none() && matches!(how, Expand::Down(_)) {
        return Err("the file's first hunk has none before it".to_string());
    }
    if [Some(h), prev].iter().flatten().any(|h| src[h.line].starts_with("@@@")) {
        return Err("a merge's combined diff has no context to add".to_string());
    }
    let now: Vec<&str> = new_file.split_inclusive('\n').collect();

    // the hunk's lines of the new file are the file's (and those of the
    // hunk before, when it is the one added to)
    let checked = |hk: usize| hk == hunk || hk + 1 == hunk && !matches!(how, Expand::Up(_));
    for (k, l) in v.lines.iter().enumerate() {
        let (What::Same { file: fl, hunk: hk, new, .. } | What::Add { file: fl, hunk: hk, new, .. }) = &l.what else { continue };
        if *fl != file || !checked(*hk) {
            continue;
        }
        let line = bare(src[k]);
        let from = line.char_indices().nth(l.text - l.start).map_or(line.len(), |(b, _)| b);
        if new.checked_sub(1).and_then(|n| now.get(n)).map(|n| bare(n)) != Some(&line[from..]) {
            return Err(STALE.to_string());
        }
    }

    // where each side of a hunk starts, by what its `@@` line says
    let starts = |h: &Hunk| {
        let said = hunk_header(bare(src[h.line]));
        (first(h.old_start, said.as_ref().map_or(h.old_len, |x| x.1)), first(h.new_start, said.as_ref().map_or(h.new_len, |x| x.3)))
    };
    let (old_at, new_at) = starts(h);
    // the first line of the gap: after the hunk before, or the file's first
    let shown = prev.map_or(1, |p| starts(p).1 + p.new_len);
    let gap = new_at.saturating_sub(shown);
    if gap > 0 && new_at - 1 > now.len() {
        return Err(STALE.to_string());
    }
    let n = match how {
        Expand::Up(n) | Expand::Down(n) => n.min(gap),
        Expand::All => gap,
    };
    if n == 0 {
        return Ok(text.to_string());
    }
    // lines `from` to `to` of the file (1-based, `to` not among them) as
    // context
    let context = |out: &mut String, from: usize, to: usize| {
        for k in from..to {
            let line = now[k - 1];
            out.push(' ');
            out.push_str(line);
            if !line.ends_with('\n') {
                out.push_str("\n\\ No newline at end of file\n");
            }
        }
    };
    let mut out = String::with_capacity(text.len() + new_file.len().min(n * 80));
    let put = |out: &mut String, lines: &[&str]| lines.iter().for_each(|l| out.push_str(l));

    let Some(p) = prev.filter(|_| !matches!(how, Expand::Up(_))) else {
        // above the hunk: after its `@@` line, which starts earlier
        if old_at <= n {
            return Err(STALE.to_string());
        }
        put(&mut out, &src[..h.line]);
        out.push_str(&header(old_at - n, h.old_len + n, new_at - n, h.new_len + n, ""));
        context(&mut out, new_at - n, new_at);
        put(&mut out, &src[h.line + 1..]);
        return Ok(out);
    };
    // below the hunk before: after its last line, its start where it was
    let (pold_at, pnew_at) = starts(p);
    let last = v.lines.iter().rposition(|l| of(&l.what) == Some((file, hunk - 1))).unwrap_or(p.line);
    let merged = how == Expand::All;
    let (old_len, new_len) = if merged { (p.old_len + n + h.old_len, p.new_len + n + h.new_len) } else { (p.old_len + n, p.new_len + n) };
    put(&mut out, &src[..p.line]);
    out.push_str(&header(pold_at, old_len, pnew_at, new_len, &p.section));
    put(&mut out, &src[p.line + 1..=last]);
    context(&mut out, shown, shown + n);
    if merged {
        // the two are one hunk: the second's `@@` line goes
        put(&mut out, &src[last + 1..h.line]);
        put(&mut out, &src[h.line + 1..]);
    } else {
        put(&mut out, &src[last + 1..]);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::GIT;
    use crate::{parse, rows, uncoloured};

    const MNEMONIC: &str = "diff --git i/f.txt w/f.txt\nindex 4dc8328..f04eb26 100644\n--- i/f.txt\n+++ w/f.txt\n@@ -1,3 +1,3 @@\n one\n-TWO main\n+2\n three\n";
    const NO_PREFIX: &str = "diff --git f.txt f.txt\nindex 4dc8328..f04eb26 100644\n--- f.txt\n+++ f.txt\n@@ -1,3 +1,3 @@\n one\n-TWO main\n+2\n three\n";
    const DIR_B: &str = "diff --git b/c.txt b/c.txt\n--- b/c.txt\n+++ b/c.txt\n@@ -1 +1 @@\n-x\n+y\n";
    const RENAMED: &str = "diff --git c/old.txt i/new.txt\nsimilarity index 100%\nrename from old.txt\nrename to new.txt\n";
    const COLOURED: &str = "\x1b[1mdiff --git a/f.txt b/f.txt\x1b[m\n\x1b[1mindex 4dc8328..f04eb26 100644\x1b[m\n\x1b[1m--- a/f.txt\x1b[m\n\x1b[1m+++ b/f.txt\x1b[m\n\x1b[36m@@ -1,3 +1,3 @@\x1b[m\n one\x1b[m\n\x1b[31m-TWO main\x1b[m\n\x1b[32m+\x1b[m\x1b[32m2\x1b[m\n three\x1b[m\n";
    const CC: &str = "diff --cc f.txt\nindex 4dc8328,2339517..0000000\n--- a/f.txt\n+++ b/f.txt\n@@@ -1,3 -1,3 +1,7 @@@\n  one\n++<<<<<<< HEAD\n +TWO main\n++=======\n+ TWO side\n++>>>>>>> side\n  three\n";
    const THEIRS: &str = "diff --cc g\n--- a/g\n+++ b/g\n@@@ -1,2 -1,2 +1,2 @@@\n  a\n -theirs alone\n- ours alone\n++new\n";
    const PLAIN: &str = "--- old/a.c\t2026-01-01 10:00:00.000000000 +0000\n+++ new/a.c\t2026-01-02 10:00:00.000000000 +0000\n@@ -2 +2 @@\n-a\n+b\n";
    const DASHES: &str = "--- a\n+++ b\n@@ -1,2 +1 @@\n--- x\n same\n";
    const RUNS: &str = "--- a\n+++ b\n@@ -10,5 +20,5 @@\n a\n-b\n-c\n+B\n d\n+e\n";
    const MIXED: &str = "--- a\n+++ b\n@@ -1,4 +1,4 @@\n-was\n+now\n same\n-gone\n also\n+new\n";
    const NO_NEWLINE: &str = "--- a\n+++ b\n@@ -1,2 +1,2 @@\n one\n-two\n\\ No newline at end of file\n+2\n\\ No newline at end of file\n";
    const UNICODE: &str = "résumé of the change\ndiff --git a/src/naïve.rs b/src/naïve.rs\n--- a/src/naïve.rs\n+++ b/src/naïve.rs\n@@ -1,2 +1,2 @@\n-let π = 3; // ≈\n+let π = 4; // ≈\n ça va\n";

    /// The lib's test diffs, and some of this module's.
    fn samples() -> Vec<String> {
        let mut all: Vec<String> = [GIT, MNEMONIC, NO_PREFIX, DIR_B, RENAMED, CC, THEIRS, PLAIN, DASHES, RUNS, MIXED, NO_NEWLINE, UNICODE, TWO, ""].iter().map(|s| s.to_string()).collect();
        all.push(uncoloured(COLOURED).into_owned());
        // no newline at the end, and a blank context line an editor trimmed
        all.push("--- a\n+++ b\n@@ -1,3 +1,3 @@\n one\n\n-x\n+y".to_string());
        all.push("--- a\r\n+++ b\r\n@@ -1 +1 @@\r\n-x\r\n+y\r\n".to_string());
        all
    }

    fn runes(text: &str, start: usize, end: usize) -> String {
        text.chars().skip(start).take(end - start).collect()
    }

    /// Each line as a letter: Prose, Head, Meta, `@`, and a hunk line's
    /// own marker (`=` for context).
    fn shape(text: &str) -> String {
        view(text)
            .lines
            .iter()
            .map(|l| match l.what {
                What::Prose => 'P',
                What::Head(_) => 'H',
                What::Meta(_) => 'M',
                What::Hunk { .. } => '@',
                What::Same { .. } => '=',
                What::Del { .. } => '-',
                What::Add { .. } => '+',
                What::NoNewline { .. } => '\\',
            })
            .collect()
    }

    #[test]
    fn it_is_the_files_hunks_and_lines_parse_reads() {
        for text in samples() {
            let (p, v) = (parse(&text), view(&text));
            assert_eq!(p.len(), v.files.len(), "{text}");
            for (fi, (pf, vf)) in p.iter().zip(&v.files).enumerate() {
                assert_eq!((&pf.old, &pf.new, &pf.notes, pf.name()), (&vf.old, &vf.new, &vf.notes, vf.name()), "{text}");
                assert_eq!(pf.counts(), (vf.adds, vf.dels), "{text}");
                assert_eq!(pf.hunks.len(), vf.hunks.len(), "{text}");
                assert!(matches!(v.lines[vf.head].what, What::Head(f) if f == fi), "{text}");
                for (hi, (ph, vh)) in pf.hunks.iter().zip(&vf.hunks).enumerate() {
                    assert_eq!((ph.old_start, ph.new_start, &ph.section), (vh.old_start, vh.new_start, &vh.section), "{text}");
                    assert!(matches!(v.lines[vh.line].what, What::Hunk { file, hunk } if (file, hunk) == (fi, hi)), "{text}");
                    // the lines, by what they are and what they say
                    let body: Vec<crate::Line> = v
                        .lines
                        .iter()
                        .filter(|l| of(&l.what) == Some((fi, hi)))
                        .map(|l| {
                            let t = runes(&text, l.text, l.end);
                            match l.what {
                                What::Same { .. } => crate::Line::Same(t),
                                What::Del { .. } => crate::Line::Del(t),
                                What::Add { .. } => crate::Line::Add(t),
                                _ => crate::Line::NoNewline,
                            }
                        })
                        .collect();
                    assert_eq!(body, ph.lines, "{text}");
                    let count = |f: fn(&crate::Line) -> bool| ph.lines.iter().filter(|l| f(l)).count();
                    assert_eq!(vh.old_len, count(|l| matches!(l, crate::Line::Same(_) | crate::Line::Del(_))), "{text}");
                    assert_eq!(vh.new_len, count(|l| matches!(l, crate::Line::Same(_) | crate::Line::Add(_))), "{text}");
                }
            }
        }
    }

    #[test]
    fn every_source_line_is_a_line_in_order_and_none_holds_a_newline() {
        for text in samples() {
            let v = view(&text);
            let src: Vec<&str> = text.lines().collect();
            assert_eq!(v.lines.len(), src.len(), "{text}");
            let total = text.chars().count();
            let mut at = 0;
            for (l, s) in v.lines.iter().zip(&src) {
                assert!(l.start >= at && l.start <= l.text && l.text <= l.end && l.end <= total, "{l:?} in {text}");
                // nothing between one line and the next but what ends a line
                assert!(runes(&text, at, l.start).chars().all(|c| c == '\n' || c == '\r'), "{text}");
                let got = runes(&text, l.start, l.end);
                assert!(!got.contains('\n'));
                assert_eq!(&got, s, "{text}");
                at = l.end;
            }
            assert!(runes(&text, at, total).chars().all(|c| c == '\n' || c == '\r'), "{text}");
        }
    }

    #[test]
    fn where_a_thing_is_is_in_runes_not_bytes() {
        let v = view(UNICODE);
        assert_eq!(shape(UNICODE), "PHMM@-+=");
        assert_eq!(v.files[0].name(), "src/naïve.rs");
        assert_eq!(runes(UNICODE, v.lines[0].start, v.lines[0].end), "résumé of the change");
        // the second line starts after the first's 20 runes and its newline, not its 22 bytes
        assert_eq!((v.lines[0].end, v.lines[1].start), (20, 21));
        let (del, add, same) = (&v.lines[5], &v.lines[6], &v.lines[7]);
        assert_eq!(runes(UNICODE, del.text, del.end), "let π = 3; // ≈");
        assert_eq!(runes(UNICODE, same.text, same.end), "ça va");
        let What::Del { emph: de, pair, old: 1, .. } = &del.what else { panic!("{del:?}") };
        let What::Add { emph: ae, pair: back, new: 1, .. } = &add.what else { panic!("{add:?}") };
        assert_eq!((*pair, *back), (Some(6), Some(5)));
        assert_eq!((de.len(), ae.len()), (1, 1));
        assert_eq!(runes(UNICODE, de[0].0, de[0].1), "3");
        assert_eq!(runes(UNICODE, ae[0].0, ae[0].1), "4");
        assert_eq!(same.what, What::Same { file: 0, hunk: 0, old: 2, new: 2 });
    }

    #[test]
    fn a_files_first_line_is_its_head_and_the_rest_said_of_it_is_meta() {
        // git diff: prose, then each file from its diff --git line
        assert_eq!(shape(GIT), format!("{}{}{}{}{}{}{}", "PPPPPP", "HMMM", "@=-++==", "HMMMM", "@++", "HMMM", "@-\\"));
        let v = view(GIT);
        assert_eq!(v.files.iter().map(|f| f.kind).collect::<Vec<_>>(), vec![Kind::Modified, Kind::New, Kind::Deleted]);
        assert_eq!(v.files.iter().map(|f| f.head).collect::<Vec<_>>(), vec![6, 17, 25]);
        assert_eq!((v.files[0].adds, v.files[0].dels), (2, 1));
        // diff -u: nothing before its ---, which is the head
        assert_eq!(shape(PLAIN), "HM@-+");
        assert_eq!(view(PLAIN).files[0].head, 0);
        // two names that differ are a rename, whoever says them
        assert_eq!(view(PLAIN).files[0].kind, Kind::Renamed);
        // a rename with no hunks, and one with
        assert_eq!(shape(RENAMED), "HMMM");
        let v = view(RENAMED);
        assert_eq!((v.files[0].kind, v.files[0].hunks.len(), v.files[0].name()), (Kind::Renamed, 0, "new.txt"));
        let with = "diff --git a/old.txt b/new.txt\nsimilarity index 80%\nrename from old.txt\nrename to new.txt\nindex 1..2 100644\n--- a/old.txt\n+++ b/new.txt\n@@ -1 +1 @@\n-x\n+y\n";
        assert_eq!(shape(with), "HMMMMMM@-+");
        let v = view(with);
        assert_eq!((v.files[0].kind, v.files[0].old.as_deref(), v.files[0].new.as_deref()), (Kind::Renamed, Some("old.txt"), Some("new.txt")));
        // a binary file, as git says it either way, and what comes after it
        let binary = "diff --git a/i.png b/i.png\nindex 1..2 100644\nBinary files a/i.png and b/i.png differ\n\nOnly in x: y\n";
        assert_eq!(shape(binary), "HMMPP");
        assert_eq!(view(binary).files[0].notes, vec!["Binary files a/i.png and b/i.png differ"]);
        let patch = "diff --git a/i.png b/i.png\nindex 1..2 100644\nGIT binary patch\nliteral 5\nMcmZQz\n\ndiff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-x\n+y\njunk\n";
        assert_eq!(shape(patch), "HMMMMMHMM@-+P");
        // --no-prefix
        assert_eq!(shape(NO_PREFIX), "HMMM@=-+=");
        assert_eq!((view(NO_PREFIX).files[0].name(), view(NO_PREFIX).files[0].kind), ("f.txt", Kind::Modified));
        // a merge's: the line theirs alone had is on neither side
        assert_eq!(shape(THEIRS), "HMM@=M-+");
        let v = view(THEIRS);
        assert_eq!(runes(THEIRS, v.lines[6].text, v.lines[6].end), "ours alone", "after a marker for each parent");
    }

    #[test]
    fn text_before_the_first_file_is_prose() {
        let v = view(GIT);
        assert!(v.lines[..6].iter().all(|l| l.what == What::Prose && l.text == l.start));
        assert_eq!(runes(GIT, v.lines[4].start, v.lines[4].end), "    --- like this, which is not a file");
        // and a hunk's start with no file to be of
        assert_eq!(shape("hello\n@@ -1 +1 @@\n-a\n\\ No newline\n"), "PPPP");
        assert_eq!(view("").lines, vec![]);
    }

    #[test]
    fn a_hunk_says_how_much_of_the_file_is_hidden_before_it() {
        let v = view(TWO);
        let h = &v.files[0].hunks;
        assert_eq!((h[0].before, h[1].before), (3, 7));
        assert_eq!((h[0].old_start, h[0].old_len, h[0].new_start, h[0].new_len), (4, 3, 4, 3));
        assert_eq!((h[1].old_start, h[1].old_len, h[1].new_start, h[1].new_len), (14, 2, 14, 3));
        assert_eq!(v.files[1].hunks[0].before, 0);
        // a new file and a deleted one hide nothing
        let v = view(GIT);
        assert_eq!(v.files.iter().map(|f| f.hunks[0].before).collect::<Vec<_>>(), vec![0, 0, 0]);
        // a side with no lines names the line it comes after
        let v = view("--- a\n+++ b\n@@ -4 +3,0 @@\n-d\n@@ -9,0 +8,1 @@\n+x\n");
        assert_eq!(v.files[0].hunks.iter().map(|h| h.before).collect::<Vec<_>>(), vec![3, 4]);
    }

    #[test]
    fn lines_pair_off_as_rows_pairs_them() {
        for text in samples() {
            let (p, v) = (parse(&text), view(&text));
            for (fi, pf) in p.iter().enumerate() {
                for (hi, ph) in pf.hunks.iter().enumerate() {
                    let want: Vec<(Option<usize>, Option<usize>)> = rows(ph).iter().map(|r| (r.left.as_ref().map(|l| l.0), r.right.as_ref().map(|l| l.0))).collect();
                    let mut got = Vec::new();
                    for (k, l) in v.lines.iter().enumerate().filter(|(_, l)| of(&l.what) == Some((fi, hi))) {
                        match &l.what {
                            What::Same { old, new, .. } => got.push((Some(*old), Some(*new))),
                            What::Del { old, pair, .. } => {
                                let beside = pair.map(|a| match &v.lines[a].what {
                                    What::Add { new, pair, .. } => {
                                        assert_eq!(*pair, Some(k), "a pair is each other's");
                                        *new
                                    }
                                    w => panic!("beside a removed line, {w:?}"),
                                });
                                got.push((Some(*old), beside));
                            }
                            What::Add { new, pair: None, .. } => got.push((None, Some(*new))),
                            What::Add { .. } => {}
                            _ => got.push((None, None)),
                        }
                    }
                    assert_eq!(got, want, "{text}");
                }
            }
        }
        // and the one written out: b beside B, c beside nothing, e alone
        let v = view(RUNS);
        let pairs: Vec<Option<usize>> = v.lines[3..].iter().map(|l| match &l.what {
            What::Del { pair, .. } | What::Add { pair, .. } => *pair,
            _ => None,
        }).collect();
        assert_eq!(pairs, vec![None, Some(6), None, Some(4), None, None]);
        // a removed line said to have no newline is not beside the line after it
        assert!(view(NO_NEWLINE).lines.iter().all(|l| !matches!(&l.what, What::Del { pair: Some(_), .. } | What::Add { pair: Some(_), .. })));
    }

    #[test]
    fn emphasis_is_the_words_that_changed() {
        // one word
        assert_eq!(emphasis("let x = 1;", "let x = 2;"), (vec![(8, 9)], vec![(8, 9)]));
        assert_eq!(emphasis("call(foo_bar, 1)", "call(foo_baz, 1)"), (vec![(5, 12)], vec![(5, 12)]), "an underscore is a word's");
        assert_eq!(emphasis("a b", "a b c"), (vec![], vec![(3, 5)]));
        // a mark is a token by itself, and marks that touch are one part
        assert_eq!(emphasis("foo(a, b)", "foo(a; b)"), (vec![(5, 6)], vec![(5, 6)]));
        assert_eq!(emphasis("a.b", "a->b"), (vec![(1, 2)], vec![(1, 3)]));
        // equal lines have none
        assert_eq!(emphasis("same", "same"), (vec![], vec![]));
    }

    #[test]
    fn two_changed_parts_one_rune_apart_are_one() {
        assert_eq!(emphasis("a b c", "x y c"), (vec![(0, 3)], vec![(0, 3)]));
        // two runes apart they stay two
        assert_eq!(emphasis("a  b c", "x  y c"), (vec![(0, 1), (3, 4)], vec![(0, 1), (3, 4)]));
        assert_eq!(emphasis("f(a,b) end", "f(x,y) end"), (vec![(2, 5)], vec![(2, 5)]));
    }

    #[test]
    fn a_line_too_long_or_with_nothing_in_common_has_no_emphasis() {
        let long = "a ".repeat(501);
        assert_eq!(emphasis(&long, "a b"), (vec![], vec![]));
        assert_eq!(emphasis("a b", &long), (vec![], vec![]));
        let fits = "a ".repeat(500);
        assert_eq!(emphasis(&fits, &format!("{}b", &fits[..999])), (vec![(998, 1000)], vec![(998, 1000)]), "a thousand runes is not too long");
        // only the space between them shared: the whole line is the change
        assert_eq!(emphasis("foo bar", "baz qux"), (vec![], vec![]));
        assert_eq!(emphasis("    foo", "    bar"), (vec![], vec![]));
        assert_eq!(emphasis("", "new"), (vec![], vec![]));
    }

    #[test]
    fn whitespace_that_changed_is_emphasised() {
        assert_eq!(emphasis("a  b", "a b"), (vec![(1, 3)], vec![(1, 2)]));
        assert_eq!(emphasis("  x", "    x"), (vec![(0, 2)], vec![(0, 4)]));
        assert_eq!(emphasis("x", "x "), (vec![], vec![(1, 2)]));
    }

    #[test]
    fn a_pairs_emphasis_is_where_it_is_in_the_source() {
        let v = view(GIT);
        // -let x = 1; and +let x = 2;, the lines 12 and 13
        let (What::Del { emph: d, pair: Some(13), .. }, What::Add { emph: a, pair: Some(12), .. }) = (&v.lines[12].what, &v.lines[13].what) else { panic!("{:?}", &v.lines[12..14]) };
        assert_eq!((runes(GIT, d[0].0, d[0].1), runes(GIT, a[0].0, a[0].1)), ("1".to_string(), "2".to_string()));
        assert_eq!(d[0], (v.lines[12].text + 8, v.lines[12].text + 9));
        // the added line with none beside it has none
        assert!(matches!(&v.lines[14].what, What::Add { pair: None, emph, .. } if emph.is_empty()));
    }

    /// Two hunks of a file of twenty lines, `l1` to `l20`, between a
    /// note and another file.
    const TWO: &str = "\
a note before
diff --git a/f.txt b/f.txt
index 1111111..2222222 100644
--- a/f.txt
+++ b/f.txt
@@ -4,3 +4,3 @@ sec0
 l4
-old5
+l5
 l6
@@ -14,2 +14,3 @@ sec1
 l14
+l15
 l16
diff --git a/g.txt b/g.txt
--- a/g.txt
+++ b/g.txt
@@ -1 +1 @@
-x
+y
";

    fn twenty() -> String {
        (1..=20).map(|i| format!("l{i}\n")).collect()
    }

    /// Every line the diff shows of the new file `file` is that file's
    /// line of that number, and each hunk's lines are numbered on from
    /// its start.
    fn faithful(text: &str, file: usize, new_file: &str) {
        let v = view(text);
        let now: Vec<&str> = new_file.lines().collect();
        let mut next: Vec<usize> = v.files[file].hunks.iter().map(|h| h.new_start).collect();
        for l in &v.lines {
            if let What::Same { file: f, hunk, new, .. } | What::Add { file: f, hunk, new, .. } = &l.what {
                if *f == file {
                    assert_eq!(runes(text, l.text, l.end), now[*new - 1], "{text}");
                    assert_eq!(*new, next[*hunk], "{text}");
                    next[*hunk] += 1;
                }
            }
        }
        // and the page of it reads the same hunks
        assert_eq!(parse(text).len(), v.files.len());
    }

    #[test]
    fn up_adds_the_lines_nearest_above_a_hunk() {
        let got = expand(TWO, 0, 1, Expand::Up(2), &twenty()).unwrap();
        assert_eq!(got, TWO.replace("@@ -14,2 +14,3 @@ sec1\n", "@@ -12,4 +12,5 @@\n l12\n l13\n"), "all else as it was");
        faithful(&got, 0, &twenty());
        let v = view(&got);
        assert_eq!((v.files[0].hunks[0].before, v.files[0].hunks[1].before), (3, 5));
        assert_eq!(v.files[0].hunks[0].section, "sec0");
        assert_eq!(v.files[0].hunks[1].section, "", "it starts somewhere else now");
        // and again, from there
        let got = expand(&got, 0, 1, Expand::Up(1), &twenty()).unwrap();
        assert!(got.contains("@@ -11,5 +11,6 @@\n l11\n l12\n l13\n l14\n+l15\n"), "{got}");
        // the first hunk's
        let got = expand(TWO, 0, 0, Expand::Up(1), &twenty()).unwrap();
        assert_eq!(got, TWO.replace("@@ -4,3 +4,3 @@ sec0\n", "@@ -3,4 +3,4 @@\n l3\n"));
        assert_eq!(view(&got).files[0].hunks[0].before, 2);
    }

    #[test]
    fn down_adds_the_lines_after_the_hunk_before() {
        let got = expand(TWO, 0, 1, Expand::Down(2), &twenty()).unwrap();
        assert_eq!(got, TWO.replace("@@ -4,3 +4,3 @@ sec0", "@@ -4,5 +4,5 @@ sec0").replace(" l6\n", " l6\n l7\n l8\n"), "its start has not moved: its section stays");
        faithful(&got, 0, &twenty());
        let v = view(&got);
        assert_eq!((v.files[0].hunks[0].before, v.files[0].hunks[1].before), (3, 5));
        assert_eq!(v.files[0].hunks[1].section, "sec1");
        // the file's first hunk has none before it
        assert!(expand(TWO, 0, 0, Expand::Down(1), &twenty()).is_err());
    }

    #[test]
    fn all_between_two_hunks_makes_them_one() {
        let got = expand(TWO, 0, 1, Expand::All, &twenty()).unwrap();
        let want = TWO.replace("@@ -4,3 +4,3 @@ sec0", "@@ -4,12 +4,13 @@ sec0").replace(" l6\n@@ -14,2 +14,3 @@ sec1\n", " l6\n l7\n l8\n l9\n l10\n l11\n l12\n l13\n");
        assert_eq!(got, want);
        faithful(&got, 0, &twenty());
        let v = view(&got);
        assert_eq!(v.files[0].hunks.len(), 1);
        let h = &v.files[0].hunks[0];
        assert_eq!((h.old_start, h.old_len, h.new_start, h.new_len, h.before), (4, 12, 4, 13, 3));
        assert_eq!((v.files[0].adds, v.files[0].dels), (2, 1));
        // the other file is as it was
        assert_eq!(v.files[1], {
            let mut f = view(TWO).files[1].clone();
            // seven lines of context came and an `@@` line went
            f.head += 6;
            f.hunks[0].line += 6;
            f
        });
    }

    #[test]
    fn all_before_the_first_hunk_starts_it_at_the_files_first_line() {
        let got = expand(TWO, 0, 0, Expand::All, &twenty()).unwrap();
        assert_eq!(got, TWO.replace("@@ -4,3 +4,3 @@ sec0\n", "@@ -1,6 +1,6 @@\n l1\n l2\n l3\n"));
        faithful(&got, 0, &twenty());
        assert_eq!(view(&got).files[0].hunks.iter().map(|h| h.before).collect::<Vec<_>>(), vec![0, 7]);
    }

    #[test]
    fn more_than_there_is_is_all_there_is_and_nothing_to_add_changes_nothing() {
        assert_eq!(expand(TWO, 0, 0, Expand::Up(100), &twenty()), expand(TWO, 0, 0, Expand::All, &twenty()));
        // up to the hunk before, the two still two
        let got = expand(TWO, 0, 1, Expand::Up(100), &twenty()).unwrap();
        assert!(got.contains(" l6\n@@ -7,9 +7,10 @@\n l7\n"), "{got}");
        let v = view(&got);
        assert_eq!((v.files[0].hunks.len(), v.files[0].hunks[1].before), (2, 0));
        faithful(&got, 0, &twenty());
        let down = expand(TWO, 0, 1, Expand::Down(100), &twenty()).unwrap();
        assert!(down.contains("@@ -4,10 +4,10 @@ sec0\n") && down.contains(" l13\n@@ -14,2 +14,3 @@ sec1\n"), "{down}");
        // nothing hidden: the text as it was
        for how in [Expand::Up(1), Expand::Down(1), Expand::All] {
            assert_eq!(expand(&got, 0, 1, how, &twenty()).unwrap(), got);
        }
        assert_eq!(expand(TWO, 0, 1, Expand::Up(0), &twenty()).unwrap(), TWO);
        assert_eq!(expand(TWO, 1, 0, Expand::All, "y\n").unwrap(), TWO, "a hunk at the file's first line");
    }

    #[test]
    fn a_file_that_is_not_as_the_diff_has_it_is_an_error() {
        let stale = Err("the file is not as the diff has it".to_string());
        // a line of the hunk changed since
        assert_eq!(expand(TWO, 0, 1, Expand::Up(1), &twenty().replace("l15\n", "changed\n")), stale);
        // of the hunk before, when it is the one added to; above, it is not looked at
        let moved = twenty().replace("l5\n", "changed\n");
        assert_eq!(expand(TWO, 0, 1, Expand::Down(1), &moved), stale);
        assert_eq!(expand(TWO, 0, 1, Expand::All, &moved), stale);
        assert!(expand(TWO, 0, 1, Expand::Up(1), &moved).is_ok());
        // even with nothing to add
        assert_eq!(expand(TWO, 0, 1, Expand::Up(0), "l1\n"), stale);
        // the file shorter than the hunk is far down it
        assert_eq!(expand(TWO, 0, 0, Expand::All, "l1\nl2\nl3\n"), stale);
        assert_eq!(expand("--- a\n+++ b\n@@ -9 +8,0 @@\n-x\n", 0, 0, Expand::All, "l1\nl2\n"), stale, "the gap runs past its end");
        // no such file or hunk, and a merge's
        assert!(expand(TWO, 2, 0, Expand::All, "").is_err());
        assert!(expand(TWO, 0, 2, Expand::All, &twenty()).is_err());
        assert!(expand(CC, 0, 0, Expand::All, "").is_err());
        // a file with carriage returns is compared without them, and keeps them
        let crlf = twenty().replace('\n', "\r\n");
        let got = expand(TWO, 0, 0, Expand::Up(1), &crlf).unwrap();
        assert!(got.contains("@@ -3,4 +3,4 @@\n l3\r\n l4\n"), "{got:?}");
    }

    #[test]
    fn all_of_it_everywhere_is_the_file_down_to_its_last_hunk() {
        let mut text = TWO.to_string();
        for h in (0..2).rev() {
            text = expand(&text, 0, h, Expand::All, &twenty()).unwrap();
        }
        let v = view(&text);
        assert_eq!(v.files[0].hunks.len(), 1);
        let h = &v.files[0].hunks[0];
        assert_eq!((h.old_start, h.old_len, h.new_start, h.new_len, h.before, h.section.as_str()), (1, 15, 1, 16, 0, ""));
        let shown: String = v.lines.iter().filter(|l| matches!(l.what, What::Same { file: 0, .. } | What::Add { file: 0, .. })).map(|l| runes(&text, l.text, l.end) + "\n").collect();
        assert_eq!(shown, (1..=16).map(|i| format!("l{i}\n")).collect::<String>());
        faithful(&text, 0, &twenty());
        // the note before it and the file after it, byte for byte
        assert!(text.starts_with("a note before\ndiff --git a/f.txt b/f.txt\nindex 1111111..2222222 100644\n--- a/f.txt\n+++ b/f.txt\n@@ -1,15 +1,16 @@\n l1\n"));
        assert!(text.ends_with(" l16\ndiff --git a/g.txt b/g.txt\n--- a/g.txt\n+++ b/g.txt\n@@ -1 +1 @@\n-x\n+y\n"));
        assert_eq!(parse(&text)[0].counts(), (2, 1));
    }

    #[test]
    fn a_hunk_with_no_lines_on_a_side_expands_from_the_line_it_comes_after() {
        // git diff -U0: a line removed after line 3, two added after line 4
        let gone = "--- a\n+++ b\n@@ -4 +3,0 @@\n-d\n";
        assert_eq!(expand(gone, 0, 0, Expand::Up(1), "a\nb\nc\n").unwrap(), "--- a\n+++ b\n@@ -3,2 +3,1 @@\n c\n-d\n");
        assert_eq!(expand(gone, 0, 0, Expand::All, "a\nb\nc\n").unwrap(), "--- a\n+++ b\n@@ -1,4 +1,3 @@\n a\n b\n c\n-d\n");
        let came = "--- a\n+++ b\n@@ -4,0 +5,2 @@\n+x\n+y\n";
        let file = "1\n2\n3\n4\nx\ny\n7\n";
        let got = expand(came, 0, 0, Expand::Up(1), file).unwrap();
        assert_eq!(got, "--- a\n+++ b\n@@ -4,1 +4,3 @@\n 4\n+x\n+y\n");
        faithful(&got, 0, file);
        // the file's last line, with no newline after it, says so
        assert_eq!(expand(gone, 0, 0, Expand::Up(1), "a\nb\nc").unwrap(), "--- a\n+++ b\n@@ -3,2 +3,1 @@\n c\n\\ No newline at end of file\n-d\n");
    }
}
