//! Rune-indexed text on a rope, with the `apex_edit::Text` view.
//!
//! A text is a run of leaves, each a rope (DESIGN.md "Bytes", "A large
//! text over its chunks"). A leaf may stand for a chunk of the text --
//! its hash, its bytes, runes and line breaks -- as a large text read
//! from a file is held where it was read and sent elsewhere as its
//! chunks: the leaf is had from the process's `Source` when something
//! reads it, and kept. So a text's length, its lines' count and where a
//! line is in the leaves are known with none of it here; its runes are
//! fetched as they are read. Drawing never waits (`unwaited`): a leaf
//! not here yet reads as blanks of its runes and breaks, and is fetched
//! meanwhile.
//!
//! A text's version (`content_hash`) is its manifest's id, its bytes
//! cut as any file's are (`apex_blob::chunk::line_cut`): the same as its
//! file's when they are the same, and known, for a text as it was read,
//! from its leaves alone.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

use apex_blob::chunk::line_cut;
use apex_blob::{Hash, Manifest};
use ropey::Rope;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A text at least this long, made where it is held whole and chunks
/// are kept (`set_chunking`), is made of its chunks.
pub const BIG: usize = 1 << 20;

/// A chunk a leaf stands for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chunk {
    pub hash: Hash,
    pub bytes: u32,
    pub runes: u32,
    /// Line breaks in it, as the rope counts them.
    pub breaks: u32,
    pub cut: Cut,
}

/// Why a chunk ends where it does: what says whether it is cut there
/// still, with other text after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cut {
    /// Its bytes alone say so: whatever follows.
    Own,
    /// The text ended: only while nothing follows.
    End,
    /// A line longer than a chunk, cut where the next rune starts.
    Long,
}

/// Where the chunks of a text not held here are had from: a store, the
/// host's.
pub trait Source: Send + Sync {
    /// The chunk's bytes, waited for if need be; None when they cannot
    /// be had.
    fn get(&self, h: &Hash) -> Option<Vec<u8>>;
    /// The chunk's bytes if they are here now; else None, and they are
    /// fetched meanwhile.
    fn now(&self, h: &Hash) -> Option<Vec<u8>>;
    /// A chunk held here, said to another side by its hash: what it will
    /// be asked for.
    fn keep(&self, _h: &Hash, _bytes: &[u8]) {}
}

static SOURCE: RwLock<Option<Arc<dyn Source>>> = RwLock::new(None);
/// Every chunk read as it is received (the daemon: it holds its texts).
static EAGER: AtomicBool = AtomicBool::new(false);
/// A large text made here is made of its chunks.
static CHUNKING: AtomicBool = AtomicBool::new(false);

thread_local! {
    static UNWAITED: Cell<bool> = const { Cell::new(false) };
}

/// Where this process has chunks from.
pub fn set_source(s: Arc<dyn Source>) {
    *SOURCE.write().unwrap_or_else(|e| e.into_inner()) = Some(s);
}

fn source() -> Option<Arc<dyn Source>> {
    SOURCE.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// This process holds every text whole: a chunk is read as it comes, a
/// large text made here is made of its chunks, and those are kept
/// (`Source::keep`) for whoever is sent them.
pub fn set_holder(on: bool) {
    EAGER.store(on, Ordering::Relaxed);
    CHUNKING.store(on, Ordering::Relaxed);
}

/// `f` with no wait for a chunk not here: it reads as blanks, and is
/// fetched. For drawing; what it reads is not kept.
pub fn unwaited<R>(f: impl FnOnce() -> R) -> R {
    let was = UNWAITED.with(|u| u.replace(true));
    let r = f();
    UNWAITED.with(|u| u.set(was));
    r
}

/// A leaf: a rope, or a chunk that is one once it is had.
#[derive(Clone, Debug)]
struct Leaf {
    chunk: Option<Chunk>,
    rope: Arc<OnceLock<Rope>>,
}

impl Leaf {
    fn held(rope: Rope) -> Leaf {
        let cell = OnceLock::new();
        let _ = cell.set(rope);
        Leaf { chunk: None, rope: Arc::new(cell) }
    }

    fn runes(&self) -> usize {
        match &self.chunk {
            Some(c) => c.runes as usize,
            None => self.rope.get().map_or(0, |r| r.len_chars()),
        }
    }

    fn breaks(&self) -> usize {
        match &self.chunk {
            Some(c) => c.breaks as usize,
            None => self.rope.get().map_or(0, |r| r.len_lines() - 1),
        }
    }

    /// Its rope: had from the source if need be, kept once it is; when
    /// it cannot be had (or, `unwaited`, is not here yet), blanks of its
    /// runes and breaks, not kept.
    fn rope(&self) -> Rope {
        if let Some(r) = self.rope.get() {
            return r.clone();
        }
        let c = self.chunk.as_ref().expect("a leaf neither held nor a chunk");
        let src = source();
        let unwaited = UNWAITED.with(|u| u.get());
        let got = src.and_then(|s| if unwaited { s.now(&c.hash) } else { s.get(&c.hash) });
        match got.filter(|b| Hash::of(b) == c.hash).and_then(|b| String::from_utf8(b).ok()) {
            Some(s) => self.rope.get_or_init(|| Rope::from_str(&s)).clone(),
            None => {
                if !unwaited {
                    eprintln!("apex: a chunk of a text ({:?}) cannot be had: blanks in its place", c.hash);
                }
                Rope::from_str(&blanks(c.runes as usize, c.breaks as usize))
            }
        }
    }

    /// Whether its rope is here.
    fn here(&self) -> bool {
        self.rope.get().is_some()
    }
}

/// `runes` runes, `breaks` of them line ends, the rest spaces between.
fn blanks(runes: usize, breaks: usize) -> String {
    let fill = runes.saturating_sub(breaks);
    let per = fill / (breaks + 1);
    let mut s = String::with_capacity(runes);
    for _ in 0..breaks {
        s.extend(std::iter::repeat_n(' ', per));
        s.push('\n');
    }
    s.extend(std::iter::repeat_n(' ', fill - per * breaks));
    s
}

/// A text: its leaves, never none, and where each starts (runes, and
/// line breaks before it), with the whole's at the end.
#[derive(Clone, Debug)]
pub struct Text {
    leaves: Arc<Vec<Leaf>>,
    at: Arc<Vec<(usize, usize)>>,
}

impl Default for Text {
    fn default() -> Text {
        Text::from_leaves(vec![Leaf::held(Rope::new())])
    }
}

impl Text {
    pub fn new(s: &str) -> Text {
        if s.len() >= BIG && CHUNKING.load(Ordering::Relaxed) {
            let t = Text::chunked(s);
            if let Some(src) = source() {
                for (l, r) in t.leaves.iter().zip(apex_blob::chunk::line_cuts(s.as_bytes())) {
                    src.keep(&l.chunk.as_ref().unwrap().hash, &s.as_bytes()[r]);
                }
            }
            return t;
        }
        Text::from_leaves(vec![Leaf::held(Rope::from_str(s))])
    }

    /// `s` as its chunks, each held and known by its hash.
    pub fn chunked(s: &str) -> Text {
        let b = s.as_bytes();
        let cuts: Vec<_> = apex_blob::chunk::line_cuts(b).collect();
        if cuts.is_empty() {
            return Text::default();
        }
        let n = cuts.len();
        let leaves = cuts
            .into_iter()
            .enumerate()
            .map(|(i, r)| {
                let part = &b[r];
                let rope = Rope::from_str(std::str::from_utf8(part).expect("cut at a rune's start"));
                let cut = if line_cut(part, false) == Some(part.len()) {
                    Cut::Own
                } else if i + 1 == n {
                    Cut::End
                } else {
                    Cut::Long
                };
                let chunk = Chunk { hash: Hash::of(part), bytes: part.len() as u32, runes: rope.len_chars() as u32, breaks: (rope.len_lines() - 1) as u32, cut };
                let mut l = Leaf::held(rope);
                l.chunk = Some(chunk);
                l
            })
            .collect();
        Text::from_leaves(leaves)
    }

    fn from_leaves(leaves: Vec<Leaf>) -> Text {
        let mut t = Text { leaves: Arc::new(leaves), at: Arc::new(Vec::new()) };
        t.count_from(0);
        t
    }

    /// `at` again from leaf `i` on: the starts before it are as they were.
    fn count_from(&mut self, i: usize) {
        let at = Arc::make_mut(&mut self.at);
        let i = if i < at.len() { i } else { 0 };
        at.truncate(i + 1);
        if at.is_empty() {
            at.push((0, 0));
        }
        let (mut q, mut b) = at[i];
        for l in &self.leaves[i..] {
            q += l.runes();
            b += l.breaks();
            at.push((q, b));
        }
    }

    /// Length in runes.
    pub fn len(&self) -> usize {
        self.at.last().map_or(0, |a| a.0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether every leaf is here: nothing read waits.
    pub fn is_here(&self) -> bool {
        self.leaves.iter().all(Leaf::here)
    }

    /// The leaf rune `q` is in (the last, at the end).
    fn leaf_at(&self, q: usize) -> usize {
        let n = self.leaves.len();
        // (leaves that end at or before q come before it)
        self.at[1..n].partition_point(|a| a.0 <= q).min(n - 1)
    }

    pub fn char_at(&self, i: usize) -> char {
        let l = self.leaf_at(i);
        self.leaves[l].rope().char(i - self.at[l].0)
    }

    /// Runes `q0..q1` as a string.
    pub fn slice(&self, q0: usize, q1: usize) -> String {
        let q1 = q1.min(self.len());
        let q0 = q0.min(q1);
        let mut out = String::new();
        if q0 == q1 {
            return out;
        }
        let mut i = self.leaf_at(q0);
        while i < self.leaves.len() && self.at[i].0 < q1 {
            let (a, r) = (self.at[i].0, self.leaves[i].rope());
            let (s, e) = (q0.max(a) - a, q1.min(a + r.len_chars()) - a);
            for c in r.slice(s..e).chunks() {
                out.push_str(c);
            }
            i += 1;
        }
        out
    }

    pub fn to_string(&self) -> String {
        self.slice(0, self.len())
    }

    /// Replace runes `q0..q0+nd` with `s`; clamps to the text.
    pub fn replace(&mut self, q0: usize, nd: usize, s: &str) {
        let q0 = q0.min(self.len());
        let q1 = (q0 + nd).min(self.len());
        if q1 == q0 && s.is_empty() {
            return;
        }
        // the leaves the change is in, made one
        let (mut i, mut j) = (self.leaf_at(q0), if q1 > q0 { self.leaf_at(q1 - 1) } else { self.leaf_at(q0) });
        let mut rope = self.leaves[i].rope();
        for k in i + 1..=j {
            rope.append(self.leaves[k].rope());
        }
        let a = self.at[i].0;
        if q1 > q0 {
            rope.remove(q0 - a..q1 - a);
        }
        if !s.is_empty() {
            rope.insert(q0 - a, s);
        }
        // (a "\r\n" is one line break: never split between two leaves)
        let ends_cr = |r: &Rope| r.len_chars() > 0 && r.char(r.len_chars() - 1) == '\r';
        let starts_lf = |r: &Rope| r.len_chars() > 0 && r.char(0) == '\n';
        if j + 1 < self.leaves.len() && ends_cr(&rope) && starts_lf(&self.leaves[j + 1].rope()) {
            j += 1;
            rope.append(self.leaves[j].rope());
        }
        if i > 0 && starts_lf(&rope) && !self.leaves[i - 1].chunk.as_ref().is_some_and(|c| c.cut == Cut::Own) && ends_cr(&self.leaves[i - 1].rope()) {
            i -= 1;
            let mut r = self.leaves[i].rope();
            r.append(rope);
            rope = r;
        }
        let leaves = Arc::make_mut(&mut self.leaves);
        let new: Vec<Leaf> = if rope.len_chars() == 0 && leaves.len() > j - i + 1 { Vec::new() } else { vec![Leaf::held(rope)] };
        leaves.splice(i..=j, new);
        self.count_from(i);
    }

    /// Number of lines; a text ending in a newline has an empty last line.
    pub fn line_count(&self) -> usize {
        self.at.last().map_or(0, |a| a.1) + 1
    }

    /// `(start, end)` of line `n`, `end` excluding the newline; `None` past
    /// the last line. Mirrors acme's line addressing for rendering.
    pub fn line_range(&self, n: usize) -> Option<(usize, usize)> {
        let lines = self.line_count();
        if n >= lines {
            return None;
        }
        let start = self.line_start(n);
        let end = if n + 1 < lines { self.line_start(n + 1) - 1 } else { self.len() };
        Some((start, end))
    }

    /// The runes of line `n` without its newline.
    pub fn line(&self, n: usize) -> String {
        match self.line_range(n) {
            Some((a, b)) => self.slice(a, b),
            None => String::new(),
        }
    }

    /// Rune offset of the start of line `n` (0-based).
    pub fn line_start(&self, n: usize) -> usize {
        let n = n.min(self.line_count() - 1);
        if n == 0 {
            return 0;
        }
        // the leaf with the n-th break in it
        let k = self.leaves.len();
        let i = self.at[1..=k].partition_point(|a| a.1 < n).min(k - 1);
        let (q, b) = self.at[i];
        q + self.leaves[i].rope().line_to_char(n - b)
    }

    /// 0-based line containing rune `q`.
    pub fn line_of(&self, q: usize) -> usize {
        let q = q.min(self.len());
        let i = self.leaf_at(q);
        let (a, b) = self.at[i];
        if q == a {
            return b;
        }
        b + self.leaves[i].rope().char_to_line(q - a)
    }

    /// Feed the text's version to a hasher.
    pub fn hash_into(&self, h: &mut blake3::Hasher) {
        h.update(self.content_hash().as_bytes());
    }

    /// The text's version: its manifest's id, as its file's is
    /// (`apex_blob::Manifest`), written as a hash is.
    pub fn content_hash(&self) -> String {
        self.version().map(|h| h.hex()).unwrap_or_default()
    }

    /// The version, from the chunks known where they are cut as the
    /// whole would be, and the runes of the rest; None when, `unwaited`,
    /// some of those are not here.
    pub fn version(&self) -> Option<Hash> {
        let mut chunks = Vec::new();
        let mut pend: Vec<u8> = Vec::new();
        let last = self.leaves.len() - 1;
        let unwaited = UNWAITED.with(|u| u.get());
        for (i, l) in self.leaves.iter().enumerate() {
            if pend.is_empty() {
                if let Some(c) = &l.chunk {
                    if c.cut == Cut::Own || (c.cut == Cut::End && i == last) {
                        chunks.push((c.hash, c.bytes));
                        continue;
                    }
                }
            }
            if unwaited && !l.here() {
                // (had, for the next time)
                l.rope();
                if !l.here() {
                    return None;
                }
            }
            for c in l.rope().chunks() {
                pend.extend_from_slice(c.as_bytes());
            }
            let mut at = 0;
            while let Some(n) = line_cut(&pend[at..], i == last) {
                chunks.push((Hash::of(&pend[at..at + n]), n as u32));
                at += n;
            }
            pend.drain(..at);
        }
        Some(Manifest { chunks }.id())
    }

    /// Where this and `other` differ: the runes the same at the start
    /// and at the end, by the chunks the two have in common there, read
    /// no further.
    pub fn same_ends(&self, other: &Text) -> (usize, usize) {
        let same = |a: &Leaf, b: &Leaf| matches!((&a.chunk, &b.chunk), (Some(x), Some(y)) if x.hash == y.hash);
        let (a, b) = (&self.leaves, &other.leaves);
        let mut p = 0;
        while p < a.len() && p < b.len() && same(&a[p], &b[p]) {
            p += 1;
        }
        let mut s = 0;
        while s < a.len() - p && s < b.len() - p && same(&a[a.len() - 1 - s], &b[b.len() - 1 - s]) {
            s += 1;
        }
        (self.at[p].0, self.len() - self.at[a.len() - s].0)
    }
}

impl From<&str> for Text {
    fn from(s: &str) -> Text {
        Text::new(s)
    }
}

impl From<&String> for Text {
    fn from(s: &String) -> Text {
        Text::new(s)
    }
}

impl From<String> for Text {
    fn from(s: String) -> Text {
        Text::new(&s)
    }
}

impl PartialEq for Text {
    fn eq(&self, other: &Text) -> bool {
        if self.len() != other.len() || self.line_count() != other.line_count() {
            return false;
        }
        if self.is_here() && other.is_here() {
            return self.to_string() == other.to_string();
        }
        self.version() == other.version()
    }
}

impl apex_edit::Text for Text {
    fn len(&self) -> usize {
        Text::len(self)
    }
    fn char_at(&self, i: usize) -> char {
        Text::char_at(self, i)
    }
    fn read(&self, q0: usize, q1: usize) -> Vec<char> {
        self.slice(q0, q1).chars().collect()
    }
}

/// A text as it is sent: whole, or its leaves, those of a chunk by it.
#[derive(Serialize, Deserialize)]
enum Wire {
    Whole(String),
    Leaves(Vec<WireLeaf>),
}

#[derive(Serialize, Deserialize)]
enum WireLeaf {
    Runes(String),
    Chunk(Chunk),
}

impl Serialize for Text {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        // (written down, as a dump is, the text itself)
        if s.is_human_readable() {
            return s.serialize_str(&self.to_string());
        }
        if self.leaves.iter().all(|l| l.chunk.is_none()) {
            return Wire::Whole(self.to_string()).serialize(s);
        }
        let src = source();
        let leaves = self
            .leaves
            .iter()
            .map(|l| match &l.chunk {
                Some(c) => {
                    if let (Some(src), Some(r)) = (&src, l.rope.get()) {
                        src.keep(&c.hash, r.to_string().as_bytes());
                    }
                    WireLeaf::Chunk(c.clone())
                }
                None => WireLeaf::Runes(l.rope().to_string()),
            })
            .collect();
        Wire::Leaves(leaves).serialize(s)
    }
}

impl<'de> Deserialize<'de> for Text {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Text, D::Error> {
        if d.is_human_readable() {
            let s = String::deserialize(d)?;
            return Ok(Text::new(&s));
        }
        Ok(match Wire::deserialize(d)? {
            Wire::Whole(s) => Text::new(&s),
            Wire::Leaves(ls) if ls.is_empty() => Text::default(),
            Wire::Leaves(ls) => {
                let eager = EAGER.load(Ordering::Relaxed);
                let leaves = ls
                    .into_iter()
                    .map(|l| match l {
                        WireLeaf::Runes(s) => Leaf::held(Rope::from_str(&s)),
                        WireLeaf::Chunk(c) => {
                            let l = Leaf { chunk: Some(c), rope: Arc::new(OnceLock::new()) };
                            if eager {
                                l.rope();
                            }
                            l
                        }
                    })
                    .collect();
                Text::from_leaves(leaves)
            }
        })
    }
}

/// acme's `trimspaces` (plan9port 1617427, Put in autoindent mode): the
/// blanks -- spaces and tabs -- at the end of every line, and at the end
/// of the text, which autoindent is the leading cause of. Returns the
/// text without them and the runs removed, as character ranges
/// `[q0, q1)` from the end of the text backwards, so deleting them in
/// that order leaves every earlier offset where it was. Blanks before
/// anything but a newline or the end are left alone, and so is a `\r`:
/// only what really ends a line is trimmed.
pub fn trim_trailing_blanks(text: &str) -> (String, Vec<(usize, usize)>) {
    let chars: Vec<char> = text.chars().collect();
    let blank = |c: char| c == ' ' || c == '\t';
    let mut runs = Vec::new();
    // where a run of blanks being walked back over would end: the end of
    // the text to begin with, then each newline; None inside a line
    let mut end = Some(chars.len());
    let mut i = chars.len();
    loop {
        if i == 0 || !blank(chars[i - 1]) {
            if let Some(e) = end {
                if i < e {
                    runs.push((i, e));
                }
            }
            if i == 0 {
                break;
            }
            end = (chars[i - 1] == '\n').then_some(i - 1);
        }
        i -= 1;
    }
    if runs.is_empty() {
        return (text.to_string(), runs);
    }
    let mut keep = vec![true; chars.len()];
    for &(q0, q1) in &runs {
        keep[q0..q1].iter_mut().for_each(|k| *k = false);
    }
    let trimmed = chars.iter().zip(keep).filter(|(_, k)| *k).map(|(c, _)| *c).collect();
    (trimmed, runs)
}

/// `trim_trailing_blanks`, of the lines that are not `base`'s own:
/// the text as it was read, or last put. A line kept from there as it
/// was keeps its blanks -- they are the file's, not autoindent's, and
/// may mean something in it (Markdown ends a line with two for a
/// break); what was made or changed since is tidied as ever. A text
/// made from nothing is all new. Where the two are too unlike to say
/// which lines are whose (`merge::kept_lines`), nothing is trimmed.
pub fn trim_trailing_blanks_since(text: &str, base: &str) -> (String, Vec<(usize, usize)>) {
    let (all, runs) = trim_trailing_blanks(text);
    if runs.is_empty() || base.is_empty() {
        return (all, runs);
    }
    let Some(own) = crate::merge::kept_lines(base, text) else { return (text.to_string(), Vec::new()) };
    // the line each run is on: as many line ends as come before it
    let chars: Vec<char> = text.chars().collect();
    let ends: Vec<usize> = chars.iter().enumerate().filter(|(_, c)| **c == '\n').map(|(i, _)| i).collect();
    let runs: Vec<(usize, usize)> = runs.into_iter().filter(|&(q0, _)| !own.get(ends.partition_point(|&e| e < q0)).copied().unwrap_or(false)).collect();
    if runs.is_empty() {
        return (text.to_string(), runs);
    }
    let mut keep = vec![true; chars.len()];
    for &(q0, q1) in &runs {
        keep[q0..q1].iter_mut().for_each(|k| *k = false);
    }
    let trimmed = chars.iter().zip(keep).filter(|(_, k)| *k).map(|(c, _)| *c).collect();
    (trimmed, runs)
}

#[cfg(test)]
mod trim_tests {
    use super::{trim_trailing_blanks, trim_trailing_blanks_since};

    /// A line that is the file's own keeps its blanks; one made or
    /// changed since it was read loses them.
    #[test]
    fn only_lines_made_or_changed_since_the_file_was_read_are_trimmed() {
        let since = |text: &str, base: &str| trim_trailing_blanks_since(text, base).0;
        // Markdown's break, there when it was read: left as it was
        let base = "one  \ntwo\n\nfour  \n";
        assert_eq!(since(base, base), base);
        // a line typed under it, autoindent's blanks after: only that
        assert_eq!(since("one  \ntwo\n    \n\nfour  \n", base), "one  \ntwo\n\n\nfour  \n");
        // a line of the file's changed: it is the user's now
        assert_eq!(since("one  \ntwo!  \n\nfour  \n", base), "one  \ntwo!\n\nfour  \n");
        assert_eq!(since("ONE  \ntwo\n\nfour  \n", base), "ONE\ntwo\n\nfour  \n");
        // the end of the text, with no line end: a line as any other
        assert_eq!(since("a\nb  ", "a\nb  "), "a\nb  ");
        assert_eq!(since("a\nb  \nc  ", "a\nb  "), "a\nb\nc");
        // made from nothing: all of it is new
        assert_eq!(since("a  \nb\t\n", ""), "a\nb\n");
        // the runs are those of the lines trimmed, from the end back
        let (out, runs) = trim_trailing_blanks_since("x  \none  \ny \n", "one  \n");
        assert_eq!((out.as_str(), runs), ("x\none  \ny\n", vec![(11, 12), (1, 3)]));
    }

    fn trim(s: &str) -> String {
        trim_trailing_blanks(s).0
    }

    #[test]
    fn blanks_at_the_ends_of_lines_go_and_nothing_else_does() {
        assert_eq!(trim("a  \nb\t\n"), "a\nb\n");
        assert_eq!(trim("a \t \nb"), "a\nb");
        // interior blanks, and leading ones, are the line's own
        assert_eq!(trim("  a  b\n\tc\n"), "  a  b\n\tc\n");
        // a line of nothing but blanks, first, last and between
        assert_eq!(trim("   \nx\n \t\ny\n  "), "\nx\n\ny\n");
        // the end of the text is the end of a line too
        assert_eq!(trim("x   "), "x");
        assert_eq!(trim("   "), "");
        // a carriage return ends nothing: CRLF files keep their blanks
        assert_eq!(trim("a  \r\n"), "a  \r\n");
        // nothing to do
        assert_eq!(trim(""), "");
        assert_eq!(trim("a\nb\n"), "a\nb\n");
        // characters, not bytes
        assert_eq!(trim("é  \nñ\t"), "é\nñ");
    }

    #[test]
    fn the_runs_come_from_the_end_so_deleting_in_order_keeps_offsets() {
        let (out, runs) = trim_trailing_blanks("a  \nb\t\nc");
        assert_eq!(runs, vec![(5, 6), (1, 3)]);
        let mut chars: Vec<char> = "a  \nb\t\nc".chars().collect();
        for (q0, q1) in runs {
            chars.drain(q0..q1);
        }
        assert_eq!(chars.into_iter().collect::<String>(), out);
    }
}

/// Where `needle` next occurs in `text` (rune offsets): the first match
/// starting at or after `from`, wrapping round to the start; or, `reverse`,
/// the last starting before `from`, wrapping round from the end. Literal,
/// as acme's Look is.
pub fn find_match(text: &str, needle: &str, from: usize, reverse: bool) -> Option<usize> {
    let t: Vec<char> = text.chars().collect();
    let n: Vec<char> = needle.chars().collect();
    if n.is_empty() || n.len() > t.len() {
        return None;
    }
    let last = t.len() - n.len();
    let at = |i: usize| t[i..i + n.len()] == n[..];
    let from = from.min(t.len());
    if reverse {
        (0..from.min(last + 1)).rev().find(|&i| at(i)).or_else(|| (from.min(last + 1)..=last).rev().find(|&i| at(i)))
    } else {
        (from..=last).find(|&i| at(i)).or_else(|| (0..from.min(last + 1)).find(|&i| at(i)))
    }
}

/// Every place `needle` occurs in `text`, not overlapping (rune ranges).
pub fn find_all(text: &str, needle: &str) -> Vec<(usize, usize)> {
    let t: Vec<char> = text.chars().collect();
    let n: Vec<char> = needle.chars().collect();
    let mut out = Vec::new();
    if n.is_empty() || n.len() > t.len() {
        return out;
    }
    let mut i = 0;
    while i + n.len() <= t.len() {
        if t[i..i + n.len()] == n[..] {
            out.push((i, i + n.len()));
            i += n.len();
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod chunked {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// Every chunk any test kept, as a host's store would have it.
    struct Kept(Mutex<HashMap<Hash, Vec<u8>>>);

    impl Source for Kept {
        fn get(&self, h: &Hash) -> Option<Vec<u8>> {
            self.0.lock().unwrap().get(h).cloned()
        }
        fn now(&self, _: &Hash) -> Option<Vec<u8>> {
            None
        }
        fn keep(&self, h: &Hash, bytes: &[u8]) {
            self.0.lock().unwrap().insert(*h, bytes.to_vec());
        }
    }

    fn kept() {
        static K: OnceLock<Arc<Kept>> = OnceLock::new();
        set_source(K.get_or_init(|| Arc::new(Kept(Mutex::new(HashMap::new())))).clone());
    }

    /// Lines of words, some with `\r\n`, some long, and runes of more
    /// than a byte: about `n` bytes.
    fn text(n: usize, seed: u64) -> String {
        let mut x = seed;
        let mut s = String::new();
        while s.len() < n {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let k = (x >> 33) as usize;
            s.push_str(&format!("{} wörd {:x} ", k % 1000, x >> 40).repeat(k % 5));
            s.push_str(match k % 9 {
                0 => "\r\n",
                1 => "",
                _ => "\n",
            });
        }
        s
    }

    /// The same everywhere it is asked.
    fn agree(t: &Text, s: &str) {
        let r = Rope::from_str(s);
        assert_eq!(t.len(), r.len_chars());
        assert_eq!(t.line_count(), r.len_lines());
        assert_eq!(t.to_string(), s);
        let step = (r.len_lines() / 50).max(1);
        for n in (0..r.len_lines()).step_by(step) {
            assert_eq!(t.line_start(n), r.line_to_char(n), "line {n}");
        }
        let step = (r.len_chars() / 50).max(1);
        for q in (0..r.len_chars()).step_by(step) {
            assert_eq!(t.line_of(q), r.char_to_line(q), "rune {q}");
            assert_eq!(t.char_at(q), r.char(q));
        }
        assert_eq!(t.version(), Some(Manifest::of(s.as_bytes()).0.id()));
    }

    #[test]
    fn a_text_of_chunks_read_where_it_was_sent_is_the_text_through_its_edits() {
        kept();
        let mut s = text(3 << 20, 5);
        let held = Text::chunked(&s);
        assert!(held.leaves.len() > 10);
        agree(&held, &s);
        // sent as its chunks (kept as they go), read as they are wanted
        let sent = postcard::to_stdvec(&held).unwrap();
        assert!(sent.len() < 1 << 16, "{} bytes sent", sent.len());
        let mut there: Text = postcard::from_bytes(&sent).unwrap();
        assert!(!there.is_here());
        assert_eq!((there.len(), there.line_count()), (held.len(), held.line_count()));
        // its version known from its chunks alone, nothing fetched
        assert_eq!(there.version(), held.version());
        assert!(there.leaves.iter().all(|l| !l.here()));
        // drawn before it is here: blanks of its runes and lines, and
        // nothing kept
        let line = unwaited(|| there.line(3));
        assert!(line.trim().is_empty());
        assert!(!there.leaves[0].here());
        let mut x = 9u64;
        let mut held = held;
        for k in 0..200 {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let n = s.chars().count();
            let q0 = (x >> 20) as usize % (n + 1);
            let nd = ((x >> 8) as usize % 40).min(n - q0);
            let ins = ["", "x", "\n", "\r", "a line\n", "ü\r\nü"][(x >> 50) as usize % 6];
            let b0 = s.char_indices().nth(q0).map_or(s.len(), |(b, _)| b);
            let b1 = s.char_indices().nth(q0 + nd).map_or(s.len(), |(b, _)| b);
            s.replace_range(b0..b1, ins);
            held.replace(q0, nd, ins);
            there.replace(q0, nd, ins);
            if k % 40 == 0 {
                agree(&held, &s);
                agree(&there, &s);
            }
        }
        agree(&held, &s);
        agree(&there, &s);
        assert!(held == there);
        // (the edits were far apart: most of it was never fetched)
    }

    #[test]
    fn a_text_read_again_differs_where_its_chunks_do() {
        let a = text(2 << 20, 8);
        let mid = a.len() / 2;
        let mid = (mid..).find(|&i| a.is_char_boundary(i)).unwrap();
        let b = format!("{}changed here\n{}", &a[..mid], &a[mid..]);
        let (ta, tb) = (Text::chunked(&a), Text::chunked(&b));
        let (p, s) = ta.same_ends(&tb);
        let q = a[..mid].chars().count();
        assert!(p <= q && q <= ta.len() - s, "{p} {s} {q}");
        // all but a chunk or two in common
        assert!(ta.len() - p - s < 3 * (apex_blob::chunk::MAX), "{}", ta.len() - p - s);
    }
}
