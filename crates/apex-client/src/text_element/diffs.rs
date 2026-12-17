//! A body drawn as the diff its text is (DESIGN.md "Diffs";
//! `apex_diff::view` reads it). As a document is, it is the same lines
//! laid out by the same frame (`lay_doc`) and painted by the same loop:
//! a diff's line is a `LineInfo` whose display string leaves its marker
//! out, set in from a gutter with its number, on its tint. The layout
//! and the look are after Pierre's diffs (diffs.com): a header a file,
//! one column of numbers stacked or the old beside the new, a bar in the
//! gutter and a tint for what changed, the part of a line that changed
//! on a deeper tint, and a pill between hunks saying what is not shown.
//!
//! Side by side, a row is two of the text's lines: the removed one and
//! the added one beside it, which is elsewhere in the text (a diff says
//! a run of removals and then the additions). The row is the removed
//! line's `LineInfo`, with the added line's whole `LineInfo` in it
//! (`DiffDeco::beside`); the added line's own place in the frame is a
//! line of no height. A line that did not change is drawn twice, the
//! second its own again. What paints a line paints the one beside it
//! too, and what asks where an offset is, or which offset is at a
//! point, looks beside as well.

use super::*;
use apex_diff::view::{File, Kind as FileKind, View, What};

/// What a diff's body is drawn from besides its text.
pub struct DiffSrc {
    /// The diff, as read for this version of its buffer.
    pub view: std::rc::Rc<View>,
    /// Its files that are shut: drawn as their headers alone.
    pub shut: Vec<usize>,
    /// The commits' messages in it, each read as markdown (`Message`).
    pub messages: std::rc::Rc<Vec<Message>>,
}

/// A commit's message in a diff: the lines before a file that a log
/// sets in by four spaces (git's, Sapling's, Mercurial's), read as the
/// markdown such messages are written in and drawn as a document is
/// (DESIGN.md "Diffs") -- paragraphs flowed in the text face, code,
/// lists, links. The lines about it (the commit, its author, its date)
/// are not in it, and stay as they are written.
///
/// The document is read from the message without its indent, which is
/// another text than the diff's; the text is still the diff's, so every
/// place in what is drawn is taken back to the diff's runes (`out`),
/// and what is swept there taken into the message's (`into`).
pub struct Message {
    /// The diff's lines it is: the first, and how many.
    pub first: usize,
    pub count: usize,
    text: Text,
    src: DocSrc,
    /// A line each: where it starts in the diff, how many runes of
    /// indent were taken from it, and where it starts in the message.
    lines: Vec<(usize, usize, usize)>,
}

impl Message {
    /// The messages in `text`, a diff read as `view`.
    pub fn read(text: &str, view: &View) -> Vec<Message> {
        let runes: Vec<char> = text.chars().collect();
        // a line of a message: its indent, or that it is blank
        let indent = |l: &apex_diff::view::Line| -> Option<(usize, bool)> {
            if !matches!(l.what, What::Prose) {
                return None;
            }
            let line = runes.get(l.start..l.end)?;
            if line.iter().all(|c| c.is_whitespace()) {
                Some((line.len(), true))
            } else if line.first() == Some(&'\t') {
                Some((1, false))
            } else if line.len() > 4 && line[..4].iter().all(|c| *c == ' ') {
                Some((4, false))
            } else {
                None
            }
        };
        let mut out = Vec::new();
        let mut n = 0;
        while n < view.lines.len() {
            if !matches!(indent(&view.lines[n]), Some((_, false))) {
                n += 1;
                continue;
            }
            // to its last line that says something
            let (first, mut last, mut m) = (n, n, n + 1);
            while let Some((_, blank)) = view.lines.get(m).and_then(indent) {
                if !blank {
                    last = m;
                }
                m += 1;
            }
            let (mut said, mut lines) = (String::new(), Vec::new());
            let mut at = 0;
            for l in &view.lines[first..=last] {
                let cut = indent(l).map_or(0, |i| i.0);
                lines.push((l.start, cut, at));
                let line: String = runes[l.start + cut..l.end].iter().collect();
                at += line.chars().count() + 1;
                said.push_str(&line);
                said.push('\n');
            }
            said.pop();
            let doc = crate::doc::Doc::parse(&said);
            let open = (0..doc.folds.len()).collect();
            let src = DocSrc { doc: std::rc::Rc::new(crate::doc::Cached::new(doc)), open, foot: None, under: 0., pictures: Vec::new(), measure: crate::doc::MEASURE_PAGE };
            out.push(Message { first, count: last - first + 1, text: Text::new(&said), src, lines });
            n = last + 1;
        }
        out
    }

    /// A place in the message, in the diff.
    fn out(&self, r: usize) -> usize {
        let k = self.lines.partition_point(|l| l.2 <= r).saturating_sub(1);
        let (start, cut, at) = self.lines[k];
        start + cut + (r - at)
    }

    /// A place in the diff, in the message: one before it its start,
    /// one in a line's indent the line's start, one after it its end.
    fn into(&self, q: usize) -> usize {
        let k = self.lines.partition_point(|l| l.0 <= q);
        if k == 0 {
            return 0;
        }
        let (start, cut, at) = self.lines[k - 1];
        let end = self.lines.get(k).map_or(self.text.len(), |next| next.2 - 1);
        (at + (q - start).saturating_sub(cut)).min(end)
    }
}

/// How many columns of code each side must have for the old to be set
/// beside the new; a window narrower than that has them stacked.
const SPLIT_COLS: f32 = 60.;
/// Between the two sides.
const SPLIT_GAP: f32 = 2.;
/// The bar in the gutter of a line that changed.
const BAR: f32 = 4.;
/// The pill between hunks: its inset from the sides, its corners, the
/// room over and under it, and how wide each of its arrows' places is.
const PILL_IN: f32 = 8.;
const PILL_RADIUS: f32 = 6.;
const PILL_AIR: f32 = 6.;
const PILL_ARROW: f32 = 26.;
/// How many lines an arrow of the pill brings; a gap no longer than
/// this has no arrows, and a click brings all of it.
pub const EXPAND_STEP: usize = 20;

/// What a diff's line has besides its glyphs (`Deco::diff`). Every x is
/// from the text's left.
pub struct DiffDeco {
    /// Tints across the row, each from here to there: a changed line's
    /// gutter and its text's.
    bands: Vec<(Pixels, Pixels, Hsla)>,
    /// The bar at the gutter's left: where, its ink, and whether it is
    /// striped (a removal's).
    bar: Option<(Pixels, Hsla, bool)>,
    /// The side with no line in it, hatched: from here to there.
    hatch: Option<(Pixels, Pixels)>,
    /// The parts of the line that changed (display bytes), on this.
    emph: Vec<(usize, usize)>,
    emph_ink: Hsla,
    /// The pill between hunks.
    pill: Option<Pill>,
    /// What a file's header says at its right: how much was added and
    /// removed, each where it is drawn; and the dot before its name.
    counts: Vec<(gpui::ShapedLine, Pixels)>,
    dot: Option<(Pixels, Hsla, bool)>,
    /// Where this side starts, and the line set beside this one.
    x0: Pixels,
    beside: Option<Box<LineInfo>>,
    /// How high the row is, the taller of its two sides.
    high: Pixels,
}

/// A pill between hunks: where it is, which hunk it is before, and
/// where its arrows are.
pub struct Pill {
    x0: Pixels,
    x1: Pixels,
    file: usize,
    hunk: usize,
    up: Option<(Pixels, Pixels)>,
    down: Option<(Pixels, Pixels)>,
}

/// What a press on a pill asks for: more of the lines not shown before
/// hunk `hunk` of file `file`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Expand {
    pub file: usize,
    pub hunk: usize,
    pub how: apex_diff::view::Expand,
}

impl LineInfo {
    fn diff(&self) -> Option<&DiffDeco> {
        self.deco.as_ref()?.diff.as_deref()
    }
    /// The line set beside this one, in a diff drawn side by side.
    pub(super) fn beside(&self) -> Option<&LineInfo> {
        self.diff()?.beside.as_deref()
    }
    pub(super) fn beside_mut(&mut self) -> Option<&mut LineInfo> {
        self.deco.as_mut()?.diff.as_mut()?.beside.as_deref_mut()
    }
    /// This line, or the one beside it when `x` (from the text's left)
    /// is on that side.
    pub(super) fn side_at(&self, x: Pixels) -> &LineInfo {
        match self.beside() {
            Some(b) if b.diff().is_some_and(|d| x >= d.x0) => b,
            // (a table's row whose cells wrap: the cell whose column it is)
            _ => self.cells().iter().rev().find(|c| x >= c.indent - px(6.)).unwrap_or(self),
        }
    }
}

/// The inks a diff is drawn in. What was added is blue and what was
/// removed orange -- Pierre's pair for an eye that does not tell red
/// from green -- on the theme's own tints for them.
struct Inks {
    add: u32,
    del: u32,
    add_bg: u32,
    del_bg: u32,
    paper: u32,
    dim: u32,
    dark: bool,
}

impl Inks {
    fn new() -> Inks {
        let th = crate::theme::theme();
        let dark = crate::theme::is_dark();
        let (add, del) = if dark { (0x97C4FF, 0xFE8C2C) } else { (0x216CAB, 0xAC6023) };
        Inks { add, del, add_bg: th.diff_add, del_bg: th.diff_del, paper: th.body_bg, dim: th.text_dim, dark }
    }
    /// A changed line's gutter: its tint, a little nearer the paper.
    fn gutter(&self, tint: u32) -> u32 {
        mix(tint, self.paper, 0.28)
    }
    /// The part of a line that changed: its tint, toward its ink.
    fn emph(&self, tint: u32, ink: u32) -> u32 {
        mix(tint, ink, if self.dark { 0.26 } else { 0.2 })
    }
    /// The side with no line: a step off the paper.
    fn hatch(&self) -> u32 {
        mix(self.paper, if self.dark { 0xFFFFFF } else { 0x000000 }, 0.09)
    }
}

/// Which side of a change a line is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Same,
    Del,
    Add,
}

/// What a diff's lines are set by: its text and what was read of it,
/// the faces, the room.
pub(super) struct DiffSet<'a> {
    text: &'a Text,
    text_len: usize,
    view: &'a View,
    plain: &'a FontSpec,
    mono: FontSpec,
    sans: FontSpec,
    cell: Pixels,
    room: Pixels,
    /// A side's gutter: its bar, its number, and the room about it.
    gutter: Pixels,
    /// There is the room for the old beside the new.
    wide: bool,
    /// The files drawn as their headers alone.
    shut: &'a [usize],
    /// The commits' messages, each with the document it is drawn as.
    messages: Vec<(&'a Message, DocSet<'a>)>,
    inks: Inks,
}

/// The file a line is of.
fn file_of(what: &What) -> Option<usize> {
    match what {
        What::Prose => None,
        What::Head(f) | What::Meta(f) => Some(*f),
        What::Hunk { file, .. } | What::Same { file, .. } | What::Del { file, .. } | What::Add { file, .. } | What::NoNewline { file, .. } => Some(*file),
    }
}

impl<'a> DiffSet<'a> {
    pub(super) fn new(window: &Window, text: &'a Text, d: &'a DiffSrc, plain: &'a FontSpec, room: Pixels) -> DiffSet<'a> {
        let (mono, sans) = (font_for(true), font_for(false));
        let cell = tab_width(window, &mono) / mono.tabstop.max(1) as f32;
        let most = d.view.files.iter().flat_map(|f| &f.hunks).map(|h| (h.old_start + h.old_len).max(h.new_start + h.new_len)).max().unwrap_or(0);
        let digits = most.to_string().len().max(3);
        // two columns before the number and one after it, as Pierre's
        let gutter = cell * (digits + 3) as f32;
        let wide = room >= (gutter + cell * SPLIT_COLS) * 2. + px(SPLIT_GAP);
        let messages = d.messages.iter().map(|m| (m, DocSet::new(window, &m.text, &m.src, plain, (room - cell * 2.).max(cell * 8.)))).collect();
        DiffSet { text, text_len: text.len(), view: &d.view, plain, mono, sans, cell, room, gutter, wide, shut: &d.shut, messages, inks: Inks::new() }
    }

    /// The message line `n` is of, the document it is drawn as, and
    /// which of its lines it is.
    fn message(&self, n: usize) -> Option<(&Message, &DocSet<'a>, usize)> {
        let i = self.messages.partition_point(|(m, _)| m.first + m.count <= n);
        self.messages.get(i).filter(|(m, _)| m.first <= n).map(|(m, set)| (*m, set, n - m.first))
    }

    /// Is the line one of a shut file's that its header stands for.
    fn folded(&self, n: usize) -> bool {
        self.what(n).is_some_and(|w| !matches!(w, What::Head(_)) && file_of(w).is_some_and(|f| self.shut.contains(&f)))
    }

    fn what(&self, n: usize) -> Option<&What> {
        self.view.lines.get(n).map(|l| &l.what)
    }

    /// Is file `f` drawn with its old lines beside its new: where there
    /// is the room, and it has both (a file that is new, or gone, is one
    /// column).
    fn split(&self, f: usize) -> bool {
        self.wide && self.view.files.get(f).is_some_and(|f| matches!(f.kind, FileKind::Modified | FileKind::Renamed))
    }

    /// The removed line an added one is drawn beside.
    fn beside_of(&self, n: usize) -> Option<usize> {
        match self.what(n)? {
            What::Add { file, pair: Some(p), .. } if self.split(*file) && !self.shut.contains(file) => Some(*p),
            _ => None,
        }
    }

    /// Has the line no row of its own: what a diff says of a file
    /// before its hunks, which its header says; a hunk's `@@` with
    /// nothing hidden before it; an added line drawn beside another;
    /// any line of a shut file but its header.
    fn gone(&self, n: usize) -> bool {
        if self.folded(n) {
            return true;
        }
        match self.what(n) {
            Some(What::Meta(_)) => true,
            Some(What::Hunk { file, hunk }) => self.view.files.get(*file).and_then(|f| f.hunks.get(*hunk)).is_none_or(|h| h.before == 0),
            Some(What::Add { .. }) => self.beside_of(n).is_some(),
            _ => false,
        }
    }

    /// One side of a row: the line's text without its marker, set in
    /// from its gutter in the half that starts at `x0` and is `wide`,
    /// numbered `num`.
    #[allow(clippy::too_many_arguments)]
    fn side(&self, window: &Window, s: usize, from: usize, e: usize, nl: bool, side: Side, num: Option<usize>, emph: &[(usize, usize)], x0: Pixels, wide: Pixels, hl: Option<(usize, usize, HlKind)>, fade: f32) -> LineInfo {
        let th = crate::theme::theme();
        let from = from.clamp(s, e);
        let pad = self.cell;
        let wrap = (wide - self.gutter - pad * 2.).max(self.cell * 8.);
        let mut li = shape(window, &self.text.slice(from, e), from, e, nl, &self.mono, hl, fade, Some(wrap), px(0.), None, None);
        li.start = s;
        li.indent = x0 + self.gutter + pad;
        let (lift, stand) = (ink_lift(window, &self.mono), Stand::of(window, &self.mono));
        let (tint, base) = match side {
            Side::Same => (None, self.inks.dim),
            Side::Del => (Some(self.inks.del_bg), self.inks.del),
            Side::Add => (Some(self.inks.add_bg), self.inks.add),
        };
        let mut d = DiffDeco::at(x0);
        if let Some(t) = tint {
            d.bands = vec![(x0, x0 + self.gutter, rgb(self.inks.gutter(t))), (x0 + self.gutter, x0 + wide, rgb(t))];
            d.bar = Some((x0, rgb(base), side == Side::Del));
            d.emph = emph.iter().map(|&(a, b)| (li.to_disp(a), li.to_disp(b))).filter(|(a, b)| a < b).collect();
            d.emph_ink = rgb(self.inks.emph(t, base));
        }
        let mut deco = Deco::plain(lift, stand);
        // its number, at the gutter's right, in the ink of what it is
        if let Some(n) = num {
            let word = n.to_string();
            let w = self.cell * word.len() as f32;
            let run = TextRun { len: word.len(), font: self.mono.font.clone(), color: rgb(if tint.is_some() { base } else { th.text_dim }), background_color: None, underline: None, strikethrough: None };
            deco.mark = Some(Mark::Number(window.text_system().shape_line(SharedString::from(word), self.mono.size, &[run], None), x0 + self.gutter - self.cell - w));
        }
        d.high = li.lh * li.subs.len() as f32;
        deco.diff = Some(Box::new(d));
        li.deco = Some(Box::new(deco));
        li
    }

    /// A row: this line, and what is beside it where the old is set
    /// beside the new.
    fn row(&self, window: &Window, n: usize, s: usize, e: usize, nl: bool, hl: Option<(usize, usize, HlKind)>, fade: f32) -> LineInfo {
        let what = &self.view.lines[n].what;
        let from = self.view.lines[n].text;
        let (file, side, old, new, emph) = match what {
            What::Same { file, old, new, .. } => (*file, Side::Same, Some(*old), Some(*new), &[][..]),
            What::Del { file, old, emph, .. } => (*file, Side::Del, Some(*old), None, &emph[..]),
            What::Add { file, new, emph, .. } => (*file, Side::Add, None, Some(*new), &emph[..]),
            _ => unreachable!("a hunk's line"),
        };
        if !self.split(file) {
            // stacked: one column of numbers, the new file's but for a
            // removed line's
            return self.side(window, s, from, e, nl, side, new.or(old), emph, px(0.), self.room, hl, fade);
        }
        let half = (self.room - px(SPLIT_GAP)) / 2.;
        let right = half + px(SPLIT_GAP);
        // (a side's line is not swept on to the window's edge for its
        // newline: the other side is there)
        let (mut own, other) = match what {
            What::Same { .. } => (self.side(window, s, from, e, false, side, old, emph, px(0.), half, hl, fade), Some(self.side(window, s, from, e, false, side, new, emph, right, half, hl, fade))),
            What::Del { pair, .. } => {
                let other = pair.and_then(|p| {
                    let (ps, pe) = self.text.line_range(p)?;
                    let What::Add { new, emph, .. } = self.what(p)? else { return None };
                    Some(self.side(window, ps, self.view.lines[p].text, pe, false, Side::Add, Some(*new), emph, right, half, hl, fade))
                });
                (self.side(window, s, from, e, false, side, old, emph, px(0.), half, hl, fade), other)
            }
            // an added line with none removed for it: the right side's,
            // the left empty
            _ => (self.side(window, s, from, e, false, side, new, emph, right, half, hl, fade), None),
        };
        let rows = own.subs.len().max(other.as_ref().map_or(0, |o| o.subs.len()));
        let high = own.lh * rows as f32;
        own.below = high - own.lh * own.subs.len() as f32;
        if let Some(d) = own.deco.as_mut().and_then(|d| d.diff.as_mut()) {
            d.high = high;
            match other {
                Some(mut o) => {
                    if let Some(od) = o.deco.as_mut().and_then(|d| d.diff.as_mut()) {
                        od.high = high;
                    }
                    d.beside = Some(Box::new(o));
                }
                None if side == Side::Add => d.hatch = Some((px(0.), half)),
                None => d.hatch = Some((right, right + half)),
            }
        }
        own
    }

    /// A file's header: a chevron in the ink of what became of it (down
    /// while its lines show, to the right while it is shut), its name
    /// (what it was called, when that is another), what the diff notes
    /// of it, and at the right how much was removed and added. Its name
    /// is the text's own where the line has it, so that it is selected,
    /// looked for and opened as any name is.
    fn head(&self, window: &Window, f: &File, first: bool, s: usize, e: usize, nl: bool, hl: Option<(usize, usize, HlKind)>, fade: f32) -> LineInfo {
        let th = crate::theme::theme();
        let fs = FontSpec { font: Font { weight: crate::fonts::weight(gpui::FontWeight::SEMIBOLD), ..self.sans.font.clone() }, size: self.sans.size, line_height: self.sans.line_height, tabstop: self.sans.tabstop };
        let line = self.text.slice(s, e);
        let name = f.name();
        // the name as the line says it: its last saying of it
        let at = line.rfind(name).filter(|_| !name.is_empty() && name != "?");
        let x = self.cell * 3.;
        let counts_room = self.cell * 14.;
        let wrap = (self.room - x - counts_room).max(self.cell * 8.);
        let mut li = match at {
            Some(b) => {
                let r0 = s + line[..b].chars().count();
                let r1 = r0 + name.chars().count();
                shape(window, name, r0, r1, nl, &fs, hl, fade, Some(wrap), px(0.), None, None)
            }
            None => {
                let mut li = shape(window, name, s, s, nl, &fs, None, fade, Some(wrap), px(0.), None, None);
                li.map.iter_mut().for_each(|m| *m = s);
                li
            }
        };
        (li.start, li.end) = (s, e);
        li.indent = x;
        let (lift, stand) = (ink_lift(window, &fs), Stand::of(window, &fs));
        let mut d = DiffDeco::at(px(0.));
        let shut = self.view.lines.iter().find(|l| l.start == s).and_then(|l| file_of(&l.what)).is_some_and(|f| self.shut.contains(&f));
        d.dot = Some((self.cell * 1.5, rgb(match f.kind {
            FileKind::New => self.inks.add,
            FileKind::Deleted => self.inks.del,
            _ => th.text_dim,
        }), shut));
        // what else is said of it, quieter, and its counts, from the right
        let said = |word: String, ink: u32, face: &FontSpec| {
            let run = TextRun { len: word.len(), font: face.font.clone(), color: rgb(ink), background_color: None, underline: None, strikethrough: None };
            window.text_system().shape_line(SharedString::from(word), face.size, &[run], None)
        };
        let mut right = self.room - self.cell;
        let mut put = |d: &mut DiffDeco, l: gpui::ShapedLine| {
            right -= l.width;
            d.counts.push((l, right));
            right -= self.cell;
        };
        if f.adds > 0 || f.dels == 0 {
            put(&mut d, said(format!("+{}", f.adds), self.inks.add, &self.mono));
        }
        if f.dels > 0 || f.adds == 0 {
            put(&mut d, said(format!("\u{2212}{}", f.dels), self.inks.del, &self.mono));
        }
        let was = match (&f.old, &f.new, f.kind) {
            (Some(old), Some(_), FileKind::Renamed) => Some(format!("from {old}")),
            _ => None,
        };
        let name_w = li.layout.unwrapped_layout.width;
        let mut after = x + name_w + self.cell * 2.;
        for note in was.into_iter().chain(f.notes.iter().cloned()) {
            let l = said(note, th.text_dim, &self.sans);
            if li.subs.len() > 1 || after + l.width > right {
                break;
            }
            let w = l.width;
            d.counts.push((l, after));
            after += w + self.cell * 2.;
        }
        d.high = li.lh * li.subs.len() as f32;
        let mut deco = Deco::plain(lift, stand);
        deco.diff = Some(Box::new(d));
        li.deco = Some(Box::new(deco));
        // air about it, and more between one file and the next
        let air = px((f32::from(li.lh) * 0.35).round());
        li.above = if first { air } else { air + li.lh };
        li.below = air;
        li
    }

    /// The pill before a hunk: how many of the file's lines are not
    /// shown there, and what the hunk is in (its `@@` line's own words,
    /// which are the text's). Its arrows bring a step of them from
    /// either end; a press elsewhere on it, all.
    #[allow(clippy::too_many_arguments)]
    fn pill(&self, window: &Window, file: usize, hunk: usize, s: usize, e: usize, nl: bool, hl: Option<(usize, usize, HlKind)>, fade: f32) -> LineInfo {
        let th = crate::theme::theme();
        let h = &self.view.files[file].hunks[hunk];
        let fs = FontSpec { font: self.sans.font.clone(), size: self.sans.size - px(1.), line_height: self.sans.line_height, tabstop: self.sans.tabstop };
        let said = format!("{} unmodified line{}", h.before, if h.before == 1 { "" } else { "s" });
        // the hunk's section, where the line says one: the text's own
        let line = self.text.slice(s, e);
        let section = h.section.trim();
        let at = line.rfind(section).filter(|_| !section.is_empty());
        let lead = format!("{said}{}", if at.is_some() { "   " } else { "" });
        let words = format!("{lead}{section}");
        let (x0, x1) = (px(PILL_IN), self.room - px(PILL_IN));
        let stepped = h.before > EXPAND_STEP;
        let up = stepped.then_some((x0, x0 + px(PILL_ARROW)));
        let down = (stepped && hunk > 0).then_some((x0 + px(PILL_ARROW), x0 + px(PILL_ARROW * 2.)));
        let x = down.or(up).map_or(x0 + px(PILL_IN + 2.), |z| z.1 + px(2.));
        let mut li = shape(window, &words, s, s, nl, &fs, None, fade, None, px(0.), None, None);
        // (what says how many is no rune of the text: it is at the
        // section's start, or the line's)
        let r0 = at.map_or(s, |b| s + line[..b].chars().count());
        let n = lead.len();
        let mut map = vec![r0; words.len() + 1];
        let mut r = r0;
        for (i, c) in words[n..].char_indices() {
            map[n + i..n + i + c.len_utf8()].fill(r);
            r += 1;
        }
        map[words.len()] = r;
        li.map = map;
        let _ = hl;
        (li.start, li.end) = (s, e);
        li.indent = x;
        for c in &mut li.colors {
            c.2 = rgb(th.text_dim);
        }
        let (lift, stand) = (ink_lift(window, &fs), Stand::of(window, &fs));
        let mut d = DiffDeco::at(px(0.));
        d.pill = Some(Pill { x0, x1, file, hunk, up, down });
        d.high = li.lh;
        let mut deco = Deco::plain(lift, stand);
        deco.diff = Some(Box::new(d));
        li.deco = Some(Box::new(deco));
        li.above = px(PILL_AIR + 4.);
        li.below = px(PILL_AIR + 4.);
        li
    }

    pub(super) fn line(&self, window: &Window, n: usize, y: Pixels, hl: Option<(usize, usize, HlKind)>, fade: f32) -> Option<LineInfo> {
        let (s, e) = self.text.line_range(n)?;
        let nl = e < self.text_len;
        let Some(vl) = self.view.lines.get(n).filter(|l| (l.start, l.end) == (s, e)) else {
            // (the line after the last newline, which the diff has not)
            if s == e {
                return Some(LineInfo::gone(s, e, nl, y));
            }
            return Some(shape(window, &self.text.slice(s, e), s, e, nl, self.plain, hl, fade, Some(self.room), y, None, None));
        };
        // a line of a commit's message: its document's, in the diff's runes
        if let Some((m, set, k)) = self.message(n) {
            let mut li = Frame::line(set, window, k, y, hl.map(|(a, b, kind)| (m.into(a), m.into(b), kind)), fade)?;
            li.has_newline = true;
            let cell = self.cell;
            let out = |li: &mut LineInfo| {
                (li.start, li.end) = (m.out(li.start), m.out(li.end));
                for r in &mut li.map {
                    *r = m.out(*r);
                }
                li.indent += cell;
            };
            out(&mut li);
            if let Some(d) = li.deco.as_mut() {
                d.cells.iter_mut().for_each(out);
            }
            return Some(li);
        }
        if self.gone(n) {
            return Some(LineInfo::gone(s, e, nl, y));
        }
        let mut li = match &vl.what {
            What::Head(f) => self.head(window, &self.view.files[*f], self.view.lines[..n].iter().all(|l| !matches!(l.what, What::Head(_) | What::Prose)), s, e, nl, hl, fade),
            What::Hunk { file, hunk } => self.pill(window, *file, *hunk, s, e, nl, hl, fade),
            What::Same { .. } | What::Del { .. } | What::Add { .. } => self.row(window, n, s, e, nl, hl, fade),
            // what is said of the file's last line, and what a diff has
            // before its first file (a commit's message): as it is,
            // quieter, clear of the gutter
            What::NoNewline { .. } | What::Prose | What::Meta(_) => {
                let quiet = !matches!(vl.what, What::Prose);
                let x = if quiet { self.gutter + self.cell } else { self.cell };
                let from = if quiet { (s + 2).min(e) } else { s };
                let mut li = shape(window, &self.text.slice(from, e), from, e, nl, &self.mono, hl, fade, Some((self.room - x - self.cell).max(self.cell * 8.)), px(0.), None, None);
                li.start = s;
                li.indent = x;
                if quiet {
                    let dim = rgb(crate::theme::theme().text_dim);
                    let ink_ = rgb(crate::theme::theme().text);
                    for c in &mut li.colors {
                        if c.2 == ink_ {
                            c.2 = dim;
                        }
                    }
                }
                let (lift, stand) = (ink_lift(window, &self.mono), Stand::of(window, &self.mono));
                li.deco = Some(Box::new(Deco::plain(lift, stand)));
                li
            }
        };
        li.put(y + li.above);
        if let Some(b) = li.beside_mut() {
            b.y = y;
        }
        Some(li)
    }
}

impl Frame for DiffSet<'_> {
    fn text(&self) -> &Text {
        self.text
    }
    fn plain(&self) -> &FontSpec {
        self.plain
    }
    fn owner(&self, n: usize) -> usize {
        match self.message(n) {
            Some((m, set, k)) => m.first + Frame::owner(set, k),
            None => self.beside_of(n).unwrap_or(n),
        }
    }
    fn flowed(&self, n: usize) -> bool {
        self.message(n).is_some_and(|(_, set, k)| Frame::flowed(set, k))
    }
    fn skip(&self, n: usize) -> bool {
        match self.message(n) {
            Some((_, set, k)) => Frame::skip(set, k),
            None => self.gone(n),
        }
    }
    fn drawn(&self, top: usize) -> usize {
        let total = self.text.line_count();
        let n = self.text.line_of(top).min(total.saturating_sub(1));
        if let Some((m, set, _)) = self.message(n) {
            return m.out(Frame::drawn(set, m.into(top)));
        }
        if !self.gone(n) {
            return top;
        }
        // beside another: that one's row; else the next row there is
        let to = self.beside_of(n).or_else(|| (n + 1..total).find(|&m| !self.gone(m))).or_else(|| (0..n).rev().find(|&m| !self.gone(m)));
        to.and_then(|m| self.text.line_range(m)).map_or(top, |r| r.0.min(self.text_len))
    }
    fn line(&self, window: &Window, n: usize, y: Pixels, hl: Option<(usize, usize, HlKind)>, fade: f32) -> Option<LineInfo> {
        DiffSet::line(self, window, n, y, hl, fade)
    }
}

impl DiffDeco {
    fn at(x0: Pixels) -> DiffDeco {
        DiffDeco { bands: Vec::new(), bar: None, hatch: None, emph: Vec::new(), emph_ink: gpui::transparent_black(), pill: None, counts: Vec::new(), dot: None, x0, beside: None, high: px(0.) }
    }
}

/// What a diff's line has under its glyphs. `origin` is the text's.
pub(super) fn paint_diff(window: &mut Window, d: &DiffDeco, lift: Pixels, line: &LineInfo, origin: Point<Pixels>, cx: &mut App) {
    let th = crate::theme::theme();
    let top = origin.y + line.y;
    let high = d.high.max(line.lh);
    for &(x0, x1, ink_) in &d.bands {
        window.paint_quad(fill(Bounds::from_corners(point(origin.x + x0, top), point(origin.x + x1, top + high)), ink_));
    }
    if let Some((x, ink_, striped)) = d.bar {
        let b = Bounds::from_corners(point(origin.x + x, top), point(origin.x + x + px(BAR), top + high));
        if striped {
            // a removal's: in stripes, two points on and two off
            let mut y = b.top();
            while y < b.bottom() {
                window.paint_quad(fill(Bounds::from_corners(point(b.left(), y), point(b.right(), (y + px(2.)).min(b.bottom()))), ink_));
                y += px(4.);
            }
        } else {
            window.paint_quad(fill(b, ink_));
        }
    }
    if let Some((x0, x1)) = d.hatch {
        let b = Bounds::from_corners(point(origin.x + x0, top), point(origin.x + x1, top + high));
        hatch(window, b, rgb(Inks::new().hatch()));
    }
    let x = |i: usize| line.layout.unwrapped_layout.x_for_index(i);
    for &(a, z) in &d.emph {
        for (i, &(ds, de)) in line.subs.iter().enumerate() {
            let (s, e) = (a.max(ds), z.min(de));
            if s < e {
                let sy = top + line.lh * i as f32;
                let r = Bounds::from_corners(point(origin.x + line.indent + x(s) - x(ds), sy + px(1.)), point(origin.x + line.indent + x(e) - x(ds), sy + line.lh - px(1.)));
                window.paint_quad(fill(r, d.emph_ink).corner_radii(px(3.)));
            }
        }
    }
    if let Some(p) = &d.pill {
        let b = Bounds::from_corners(point(origin.x + p.x0, top - px(PILL_AIR)), point(origin.x + p.x1, top + high + px(PILL_AIR)));
        window.paint_quad(fill(b, doc_wash()).corner_radii(px(PILL_RADIUS)));
        let ink_ = rgb(th.text_dim);
        let mid = b.center().y;
        let arrow = |window: &mut Window, at: (Pixels, Pixels), up: bool| {
            let c = point(origin.x + (at.0 + at.1) / 2., mid);
            let k = if up { px(-1.) } else { px(1.) };
            let mut path = gpui::PathBuilder::stroke(px(1.25));
            path.move_to(point(c.x - px(3.5), c.y - k * 1.75));
            path.line_to(point(c.x, c.y + k * 1.75));
            path.line_to(point(c.x + px(3.5), c.y - k * 1.75));
            if let Ok(path) = path.build() {
                window.paint_path(path, ink_);
            }
        };
        // the arrow that points up brings the lines over the hunk under
        // the pill; the one that points down, those under the hunk over it
        if let Some(at) = p.up {
            arrow(window, at, false);
        }
        if let Some(at) = p.down {
            arrow(window, at, true);
        }
    }
    if let Some((at, ink_, shut)) = d.dot {
        // a chevron: down over its lines, to the right when they are shut
        let c = point(origin.x + at, top + line.lh / 2.);
        let (a, b) = (px(4.), px(2.));
        let pts = if shut { [point(c.x - b, c.y - a), point(c.x + b, c.y), point(c.x - b, c.y + a)] } else { [point(c.x - a, c.y - b), point(c.x, c.y + b), point(c.x + a, c.y - b)] };
        let mut path = gpui::PathBuilder::stroke(px(1.5));
        path.move_to(pts[0]);
        path.line_to(pts[1]);
        path.line_to(pts[2]);
        if let Ok(path) = path.build() {
            window.paint_path(path, ink_);
        }
    }
    for (word, at) in &d.counts {
        let _ = word.paint(point(origin.x + *at, top - lift), line.lh, gpui::TextAlign::Left, None, window, cx);
    }
}

/// A side with no line in it: thin strokes up to the right, eight
/// points apart, as Pierre's is.
fn hatch(window: &mut Window, b: Bounds<Pixels>, ink_: Hsla) {
    let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
    if w <= 0. || h <= 0. {
        return;
    }
    window.with_content_mask(Some(ContentMask { bounds: b }), |window| {
        let mut path = gpui::PathBuilder::stroke(px(1.));
        // each stroke from the row's foot up to its top, a row's height
        // to the right; begun where the window's own eights are, so that
        // one row's strokes go on into the next's
        let phase = (f32::from(b.left()) + f32::from(b.bottom())).rem_euclid(8.);
        let mut x = -h - phase;
        while x < w {
            path.move_to(point(b.left() + px(x), b.bottom()));
            path.line_to(point(b.left() + px(x + h), b.top()));
            x += 8.;
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, ink_);
        }
    });
}

/// The file's name that rune `at` of a diff's text is in, in the line
/// its header is drawn for (`DiffSet::head`): the name as the header
/// shows it, and where in the text that is. The line itself says more
/// about it than is drawn -- git's `b/src/a.rs`, whose `b/` is no part
/// of the name -- so a click there is not to be widened to the word
/// about it, as a click in text is: the name is the whole of it.
pub fn head_name(view: &View, line: impl Fn(usize, usize) -> String, at: usize) -> Option<(String, (usize, usize))> {
    let l = view.lines.iter().find(|l| l.start <= at && at <= l.end)?;
    let What::Head(f) = l.what else { return None };
    let name = view.files.get(f)?.name();
    let text = line(l.start, l.end);
    let b = text.rfind(name).filter(|_| !name.is_empty() && name != "?")?;
    let r0 = l.start + text[..b].chars().count();
    let r1 = r0 + name.chars().count();
    (r0 <= at && at <= r1).then(|| (name.to_string(), (r0, r1)))
}

/// The file header whose chevron `pos` is on: where its line starts.
pub(super) fn chevron_under(lines: &[LineInfo], origin: Point<Pixels>, pos: Point<Pixels>) -> Option<usize> {
    let x = pos.x - origin.x;
    lines.iter().filter(|l| !l.gone).find_map(|l| {
        l.diff()?.dot?;
        let top = origin.y + l.y;
        (pos.y >= top && pos.y < top + l.lh && x >= px(0.) && x < l.indent).then_some(l.start)
    })
}

/// The pill at `pos`, and what a press there asks of it. `lines` and
/// `origin` are the frame's.
pub(super) fn pill_under(lines: &[LineInfo], origin: Point<Pixels>, pos: Point<Pixels>) -> Option<Expand> {
    use apex_diff::view::Expand as How;
    let x = pos.x - origin.x;
    lines.iter().find_map(|l| {
        let p = l.diff()?.pill.as_ref()?;
        let top = origin.y + l.y;
        if pos.y < top - px(PILL_AIR) || pos.y >= top + l.lh + px(PILL_AIR) || x < p.x0 || x >= p.x1 {
            return None;
        }
        let on = |at: Option<(Pixels, Pixels)>| at.is_some_and(|(a, z)| x >= a && x < z);
        let how = if on(p.up) {
            How::Up(EXPAND_STEP)
        } else if on(p.down) {
            How::Down(EXPAND_STEP)
        } else {
            How::All
        };
        Some(Expand { file: p.file, hunk: p.hunk, how })
    })
}

/// The line whose number, in its gutter, `pos` is on: where it starts.
pub(super) fn number_under(lines: &[LineInfo], origin: Point<Pixels>, pos: Point<Pixels>) -> Option<usize> {
    let x = pos.x - origin.x;
    let row = lines.iter().filter(|l| !l.gone).find(|l| l.diff().is_some_and(|d| pos.y >= origin.y + l.y && pos.y < origin.y + l.y + d.high.max(l.lh)))?;
    let side = row.side_at(x);
    let d = side.diff()?;
    let numbered = matches!(side.deco.as_ref()?.mark, Some(Mark::Number(..)));
    (numbered && x >= d.x0 && x < side.indent).then_some(side.start)
}

/// What a press on the row at source line `n` of `view` opens: the file
/// it is a line of, and that line of it -- the new file's, or for a
/// removed line the nearest that is still there.
pub fn target(view: &View, n: usize) -> Option<(String, usize)> {
    let line = view.lines.get(n)?;
    let (file, at) = match &line.what {
        What::Same { file, new, .. } | What::Add { file, new, .. } => (*file, *new),
        What::Del { file, hunk, .. } => {
            // the first line after it that the new file has, else its hunk's start
            let after = view.lines[n + 1..].iter().take_while(|l| matches!(&l.what, What::Same { hunk: h, .. } | What::Del { hunk: h, .. } | What::Add { hunk: h, .. } | What::NoNewline { hunk: h, .. } if h == hunk)).find_map(|l| match &l.what {
                What::Same { new, .. } | What::Add { new, .. } => Some(*new),
                _ => None,
            });
            (*file, after.unwrap_or(view.files.get(*file)?.hunks.get(*hunk)?.new_start.max(1)))
        }
        What::Hunk { file, hunk } => (*file, view.files.get(*file)?.hunks.get(*hunk)?.new_start.max(1)),
        What::Head(file) => (*file, view.files.get(*file)?.hunks.first().map_or(1, |h| h.new_start.max(1))),
        _ => return None,
    };
    let f = view.files.get(file)?;
    Some((f.new.clone()?, at))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIFF: &str = "\
commit 1
diff --git a/src/a.rs b/src/a.rs
index 1..2 100644
--- a/src/a.rs
+++ b/src/a.rs
@@ -1,4 +1,5 @@
 one
-two
-three
+TWO
+THREE
+more
 four
@@ -40,2 +41,2 @@ fn far()
 x
-y
+z
diff --git a/new.rs b/new.rs
new file mode 100644
--- /dev/null
+++ b/new.rs
@@ -0,0 +1,2 @@
+a
+b
";

    /// A set over `text` with no window: for what it says of the lines,
    /// which asks nothing of the faces.
    fn with<R>(text: &str, wide: bool, f: impl FnOnce(&DiffSet, &Text) -> R) -> R {
        let view = apex_diff::view::view(text);
        let t = Text::new(text);
        let plain = font_for(true);
        let set = DiffSet { text: &t, text_len: t.len(), view: &view, plain: &plain, mono: font_for(true), sans: font_for(false), cell: px(8.), room: px(if wide { 1400. } else { 500. }), gutter: px(48.), wide, shut: &[], messages: Vec::new(), inks: Inks::new() };
        f(&set, &t)
    }

    fn line_of(text: &str, what: &str) -> usize {
        text.lines().position(|l| l == what).unwrap_or_else(|| panic!("no line {what:?}"))
    }

    #[test]
    fn what_a_diff_says_of_a_file_before_its_hunks_is_not_drawn_nor_a_hunk_line_with_nothing_hidden() {
        with(DIFF, false, |set, _| {
            let n = |w: &str| line_of(DIFF, w);
            assert!(!set.gone(n("commit 1")), "what is before the first file is drawn as it is");
            assert!(!set.gone(n("diff --git a/src/a.rs b/src/a.rs")), "a file's first line is its header");
            for meta in ["index 1..2 100644", "--- a/src/a.rs", "+++ b/src/a.rs", "new file mode 100644", "--- /dev/null"] {
                assert!(set.gone(n(meta)), "{meta}");
            }
            assert!(set.gone(n("@@ -1,4 +1,5 @@")), "a hunk at the file's first line hides nothing");
            assert!(!set.gone(n("@@ -40,2 +41,2 @@ fn far()")), "one further on has its pill");
            assert!(set.gone(n("@@ -0,0 +1,2 @@")));
        });
    }

    #[test]
    fn a_click_on_a_headers_name_is_the_name_and_not_the_word_the_line_has_there() {
        let src = "diff --git a/src/a.rs b/src/a.rs\nindex 1..2 100644\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-one\n+two\n";
        let view = apex_diff::view::view(src);
        let chars: Vec<char> = src.chars().collect();
        let line = |a: usize, b: usize| chars[a..b].iter().collect::<String>();
        // the name is the line's last saying of it, less git's b/
        let r0 = "diff --git a/src/a.rs b/".chars().count();
        for at in [r0, r0 + 3, r0 + 8] {
            assert_eq!(head_name(&view, line, at), Some(("src/a.rs".to_string(), (r0, r0 + 8))));
        }
        // elsewhere in that line, and in a line of the hunk, nothing
        assert_eq!(head_name(&view, line, 2), None);
        assert_eq!(head_name(&view, line, src.find("-one").unwrap() + 1), None);
    }

    #[test]
    fn a_shut_file_is_its_header_alone() {
        let view = apex_diff::view::view(DIFF);
        let t = Text::new(DIFF);
        let plain = font_for(true);
        let shut = [0usize];
        let set = DiffSet { text: &t, text_len: t.len(), view: &view, plain: &plain, mono: font_for(true), sans: font_for(false), cell: px(8.), room: px(1400.), gutter: px(48.), wide: true, shut: &shut, messages: Vec::new(), inks: Inks::new() };
        let n = |w: &str| line_of(DIFF, w);
        assert!(!set.gone(n("diff --git a/src/a.rs b/src/a.rs")));
        for l in [" one", "-two", "+TWO", "+more", "@@ -40,2 +41,2 @@ fn far()", "-y"] {
            assert!(set.gone(n(l)), "{l}");
        }
        assert_eq!(set.owner(n("+TWO")), n("+TWO"), "beside nothing that is drawn");
        // the next file is as it was
        assert!(!set.gone(n("diff --git a/new.rs b/new.rs")) && !set.gone(n("+a")));
        // a view that starts in it starts at the next row there is
        let start = |w: &str| t.line_range(n(w)).unwrap().0;
        assert_eq!(set.drawn(start("+TWO")), start("diff --git a/new.rs b/new.rs"));
    }

    #[test]
    fn a_commits_message_is_its_indented_lines_and_every_place_in_it_is_the_diffs() {
        let log = "commit 1a2b\nAuthor: A <a@b.c>\n\n    Fix `the` thing\n\n    A paragraph that\n    goes on.\n\n     file.rs | 2 +-\n\ndiff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n";
        let view = apex_diff::view::view(log);
        let ms = Message::read(log, &view);
        let [m] = ms.as_slice() else { panic!("one message: {}", ms.len()) };
        // from its first line set in to its last, the blank ones between
        // in it; what is about it (the commit, its author) is not
        assert_eq!((m.first, m.count), (3, 6));
        assert_eq!(m.text.to_string(), "Fix `the` thing\n\nA paragraph that\ngoes on.\n\n file.rs | 2 +-");
        // a place in the message is that rune of the diff
        let at = |s: &str| log.find(s).map(|b| log[..b].chars().count()).unwrap();
        let said = m.text.to_string();
        let within = |s: &str| said.find(s).unwrap();
        for word in ["Fix", "thing", "paragraph", "goes on.", "file.rs"] {
            assert_eq!(m.out(within(word)), at(word), "{word}");
            assert_eq!(m.into(at(word)), within(word), "{word}");
        }
        // the end of a line is the end of the diff's
        assert_eq!(m.out(within("thing") + 5), at("thing") + 5);
        // a place in a line's indent is the line's start; one before the
        // message its start, one after it its end
        assert_eq!(m.into(at("    A paragraph") + 2), within("A paragraph"));
        assert_eq!(m.into(0), 0);
        assert_eq!(m.into(at("diff --git")), said.chars().count());
        // a diff with nothing said of it has none
        assert!(Message::read(DIFF, &apex_diff::view::view(DIFF)).is_empty());
    }

    #[test]
    fn stacked_every_line_of_a_hunk_has_its_own_row() {
        with(DIFF, false, |set, _| {
            for l in [" one", "-two", "+TWO", "+more", " four", "+a"] {
                let n = line_of(DIFF, l);
                assert!(!set.gone(n), "{l}");
                assert_eq!(set.owner(n), n);
            }
        });
    }

    #[test]
    fn side_by_side_an_added_line_is_in_the_row_of_the_one_it_replaced() {
        with(DIFF, true, |set, t| {
            let n = |w: &str| line_of(DIFF, w);
            // a run of removals against the additions after it, row by row
            assert_eq!(set.owner(n("+TWO")), n("-two"));
            assert_eq!(set.owner(n("+THREE")), n("-three"));
            assert!(set.gone(n("+TWO")) && set.gone(n("+THREE")));
            assert!(set.skip(n("+TWO")));
            // one added with none removed for it has a row of its own
            assert_eq!(set.owner(n("+more")), n("+more"));
            assert!(!set.gone(n("+more")));
            assert!(!set.gone(n("-two")) && !set.gone(n(" one")));
            // a file that is new is one column, though there is the room
            assert!(!set.split(1));
            assert_eq!(set.owner(n("+a")), n("+a"));
            assert!(!set.gone(n("+a")));
            // the view never starts on a line with no row: an added
            // line's is the row it is in, any other's the next there is
            let start = |w: &str| t.line_range(n(w)).unwrap().0;
            assert_eq!(set.drawn(start("+TWO") + 2), start("-two"));
            assert_eq!(set.drawn(start("index 1..2 100644")), start(" one"), "past the header's lines and a hunk line that hides nothing");
            assert_eq!(set.drawn(start(" four") + 1), start(" four") + 1);
        });
    }

    #[test]
    fn a_lines_number_opens_its_file_at_that_line_and_a_removed_lines_where_it_was() {
        let view = apex_diff::view::view(DIFF);
        let at = |w: &str| target(&view, line_of(DIFF, w));
        assert_eq!(at(" one"), Some(("src/a.rs".into(), 1)));
        assert_eq!(at("+more"), Some(("src/a.rs".into(), 4)));
        assert_eq!(at("-two"), Some(("src/a.rs".into(), 2)), "the first line after it that the new file has");
        assert_eq!(at("-y"), Some(("src/a.rs".into(), 42)));
        assert_eq!(at("@@ -40,2 +41,2 @@ fn far()"), Some(("src/a.rs".into(), 41)));
        assert_eq!(at("diff --git a/new.rs b/new.rs"), Some(("new.rs".into(), 1)));
        assert_eq!(at("commit 1"), None);
        assert_eq!(at("index 1..2 100644"), None);
    }

    /// A row as the frame has one: its line at `y`, `high`, and a line
    /// beside it in the half that starts at `x0`.
    fn row(start: usize, y: f32, beside: Option<(usize, f32)>, pill: Option<Pill>) -> LineInfo {
        let side = |start: usize, x0: f32| {
            let mut li = LineInfo::gone(start, start + 5, false, px(y));
            (li.gone, li.lh, li.indent) = (false, px(20.), px(x0 + 60.));
            let mut d = DiffDeco::at(px(x0));
            d.high = px(20.);
            let mut deco = Deco::plain(px(0.), Stand::default());
            deco.mark = Some(Mark::Number(gpui::ShapedLine::default(), px(x0 + 20.)));
            deco.diff = Some(Box::new(d));
            li.deco = Some(Box::new(deco));
            li
        };
        let mut li = side(start, 0.);
        let d = li.deco.as_mut().unwrap().diff.as_mut().unwrap();
        d.beside = beside.map(|(s, x0)| Box::new(side(s, x0)));
        if pill.is_some() {
            li.deco.as_mut().unwrap().mark = None;
        }
        li.deco.as_mut().unwrap().diff.as_mut().unwrap().pill = pill;
        li
    }

    #[test]
    fn a_point_on_a_row_is_on_the_side_it_is_over() {
        let r = row(10, 0., Some((90, 400.)), None);
        assert_eq!(r.side_at(px(120.)).start, 10);
        assert_eq!(r.side_at(px(399.)).start, 10);
        assert_eq!(r.side_at(px(400.)).start, 90, "from the other side's gutter on");
        assert_eq!(r.side_at(px(700.)).start, 90);
        // a row with nothing beside it is itself wherever the point is
        assert_eq!(row(10, 0., None, None).side_at(px(700.)).start, 10);
    }

    #[test]
    fn a_number_is_pressed_in_its_gutter_and_not_on_its_lines_text() {
        let lines = vec![row(10, 0., Some((90, 400.)), None), row(20, 20., None, None)];
        let o = point(px(100.), px(50.));
        let at = |x: f32, y: f32| number_under(&lines, o, point(px(100. + x), px(50. + y)));
        assert_eq!(at(30., 5.), Some(10));
        assert_eq!(at(80., 5.), None, "on the text");
        assert_eq!(at(430., 5.), Some(90), "the other side's number is its own line's");
        assert_eq!(at(480., 5.), None);
        assert_eq!(at(30., 25.), Some(20));
        assert_eq!(at(430., 25.), None, "nothing beside the second row");
        assert_eq!(at(30., 45.), None, "under the rows");
    }

    #[test]
    fn a_files_chevron_is_pressed_before_its_name() {
        let mut head = row(30, 0., None, None);
        let d = head.deco.as_mut().unwrap();
        d.mark = None;
        d.diff.as_mut().unwrap().dot = Some((px(12.), gpui::black(), false));
        head.indent = px(24.);
        let lines = vec![head, row(40, 20., None, None)];
        let o = point(px(100.), px(50.));
        let at = |x: f32, y: f32| chevron_under(&lines, o, point(px(100. + x), px(50. + y)));
        assert_eq!(at(10., 10.), Some(30));
        assert_eq!(at(30., 10.), None, "on its name");
        assert_eq!(at(10., 30.), None, "a line of code has none");
    }

    #[test]
    fn a_press_on_a_pill_brings_all_it_hides_and_on_an_arrow_a_step() {
        use apex_diff::view::Expand as How;
        let pill = Pill { x0: px(8.), x1: px(600.), file: 2, hunk: 3, up: Some((px(8.), px(34.))), down: Some((px(34.), px(60.))) };
        let lines = vec![row(0, 0., None, None), row(10, 40., None, Some(pill))];
        let o = point(px(100.), px(50.));
        let at = |x: f32, y: f32| pill_under(&lines, o, point(px(100. + x), px(50. + y))).map(|e| (e.file, e.hunk, e.how));
        assert_eq!(at(20., 45.), Some((2, 3, How::Up(EXPAND_STEP))));
        assert_eq!(at(40., 45.), Some((2, 3, How::Down(EXPAND_STEP))));
        assert_eq!(at(300., 45.), Some((2, 3, How::All)));
        assert_eq!(at(300., 36.), Some((2, 3, How::All)), "in the room the pill has over its words");
        assert_eq!(at(4., 45.), None, "left of it");
        assert_eq!(at(620., 45.), None, "right of it");
        assert_eq!(at(300., 5.), None, "on the row over it");
        // a short gap's pill has no arrows: all of it, wherever
        let lines = vec![row(10, 40., None, Some(Pill { x0: px(8.), x1: px(600.), file: 0, hunk: 1, up: None, down: None }))];
        assert_eq!(pill_under(&lines, o, point(px(120.), px(95.))).map(|e| e.how), Some(How::All));
    }
}
