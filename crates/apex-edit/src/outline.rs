//! Sections: the third unit a text is addressed in, beside lines and
//! runes, written `@` (apex's own; acme's Edit has none). They are the
//! text's outline -- a document's headings, a shell's commands, a
//! conversation's turns -- which is not the text's to know: whoever
//! runs a program hands it in ([`Edit::run_over`](crate::Edit::run_over)),
//! and a text with none is handed an empty one.

/// One section: an outline's entry and the text that is its.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    /// What `@ID` finds it by, which its provider keeps the same while
    /// the text changes: a command's number, a heading's slug. With
    /// none from the provider, its place in the outline, from 1.
    pub id: String,
    /// How deep: 1 the top.
    pub level: u8,
    pub title: String,
    /// Where it is, in runes: to the end its provider said (a symbol's
    /// range), or from its heading to the next entry at its level or a
    /// shallower one, so that its subsections are in it; a command's
    /// from its prompt through its output.
    pub start: usize,
    pub end: usize,
}

/// A mark: a range of the text that has a name (`'NAME`), sam's mark
/// with a name to it. Whoever keeps the text keeps its marks and moves
/// them as the text is edited; here one is where it is now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    /// What `'NAME` finds it by: an id as a section's is ([`is_id`]),
    /// or empty, the one mark sam has (`'` alone, set by `k` alone).
    pub name: String,
    pub q0: usize,
    pub q1: usize,
}

/// Can `s` be written after `@` as a section's id, or after `'` as a
/// mark's name: a letter, a digit or `_`, and after it those and `.`
/// and `-`?
pub fn is_id(s: &str) -> bool {
    let mut cs = s.chars();
    cs.next().is_some_and(|c| c.is_alphanumeric() || c == '_') && cs.all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// The number of a mark apex named for itself (`m3`: 3), which a
/// reference made of a selection is given: `m` and digits. None for any
/// other name.
pub fn minted(name: &str) -> Option<u64> {
    let n = name.strip_prefix('m')?;
    (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then(|| n.parse().ok()).flatten()
}

/// What an evaluation is handed beside the text: its sections, in the
/// order of the text, its marks, and what the text is called where a
/// reference to it is written (`=@`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outline {
    /// The text's name as a reference writes it (`%12`, a path, either
    /// with a face); `=@` prints it. None: the name `=` prints.
    pub name: Option<String>,
    pub sections: Vec<Section>,
    /// The text's marks (`'NAME`), in the order they were set.
    pub marks: Vec<Mark>,
}

impl Outline {
    /// No sections: a text nobody has outlined.
    pub fn none() -> Outline {
        Outline::default()
    }

    /// An outline from its entries as a provider lists them -- each an
    /// id if it has one, its level, its title, where it starts, and
    /// where it ends if the provider says -- in a text of `len` runes.
    /// An end that is said is the entry's (a function's body's, which
    /// stops short of the next symbol); with none, its extent runs to
    /// the next entry at its level or a shallower one, or to the text's
    /// end. One with no id has its place in the list, from 1.
    pub fn from_starts(entries: impl IntoIterator<Item = (Option<String>, u8, String, usize, Option<usize>)>, len: usize) -> Outline {
        let entries: Vec<(Option<String>, u8, String, usize, Option<usize>)> = entries.into_iter().collect();
        let sections = entries
            .iter()
            .enumerate()
            .map(|(i, (id, level, title, start, end))| {
                let start = (*start).min(len);
                let reckoned = || entries[i + 1..].iter().find(|e| e.1 <= *level).map_or(len, |e| e.3.min(len));
                let end = end.map_or_else(reckoned, |e| e.min(len)).max(start);
                Section { id: id.clone().unwrap_or_else(|| (i + 1).to_string()), level: *level, title: title.clone(), start, end }
            })
            .collect();
        Outline { name: None, sections, marks: Vec::new() }
    }

    /// The outline, its text called `name` in a reference.
    pub fn named(mut self, name: impl Into<String>) -> Outline {
        self.name = Some(name.into());
        self
    }

    /// The outline, its text marked with `marks`.
    pub fn marked(mut self, marks: impl IntoIterator<Item = Mark>) -> Outline {
        self.marks = marks.into_iter().collect();
        self
    }

    pub fn is_empty(&self) -> bool {
        self.sections.is_empty()
    }

    /// The section of that id.
    pub fn by_id(&self, id: &str) -> Option<&Section> {
        self.sections.iter().find(|s| s.id == id)
    }

    /// The innermost section `q0..q1` is in, in a text of `len` runes:
    /// the one starting last of those that hold it. A caret at a
    /// section's end is in the next, which starts there -- but at the
    /// text's end it is in the last, there being no next.
    pub fn containing(&self, q0: usize, q1: usize, len: usize) -> Option<usize> {
        let holds = |s: &Section| s.start <= q0 && if q0 == q1 { q0 < s.end || (s.end == len && q0 == len) } else { q1 <= s.end };
        // (the last of those starting latest: of two at one place, the deeper)
        self.sections.iter().enumerate().filter(|(_, s)| holds(s)).max_by_key(|(i, s)| (s.start, *i)).map(|(i, _)| i)
    }

    /// The section whose extent is exactly `q0..q1`: the innermost of
    /// them, if several are.
    pub fn exactly(&self, q0: usize, q1: usize) -> Option<usize> {
        self.sections.iter().rposition(|s| s.start == q0 && s.end == q1 && q1 > q0)
    }
}
