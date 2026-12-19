//! Paints a terminal window from the term shard's grid in the core state.

use gpui::{
    fill, outline, point, px, relative, size, App, BorderStyle, Bounds, ContentMask, Element, ElementId, Entity,
    GlobalElementId, Hsla, InspectorElementId, IntoElement, LayoutId, Pixels, Point, SharedString, Style, TextRun,
    Window,
};

use apex_core::{Cell, TermId, ViewId, WindowId};
use apex_server::term::{FLAG_BOLD, FLAG_ITALIC, FLAG_UNDERLINE, FLAG_WRAP};

use crate::app::Acme;
use crate::text_element::{caret_frame, caret_lean, font_for, glide_caret, paint_caret, rgb, CaretKey, FontSpec, Stand, LANE, MARGIN};

pub struct TermLayout {
    pub bounds: Bounds<Pixels>,
    pub text_origin: Point<Pixels>,
    pub cell_w: Pixels,
    pub line_height: Pixels,
    pub rows: Vec<String>,
    /// Which rows the terminal soft-wrapped: their line goes on in the
    /// next row (`FLAG_WRAP`).
    pub wrapped: Vec<bool>,
    pub cols: u16,
    pub scrollbar: Bounds<Pixels>,
}

impl TermLayout {
    pub fn cell_at(&self, pos: Point<Pixels>) -> (usize, usize) {
        let x = ((pos.x - self.text_origin.x) / self.cell_w).max(0.) as usize;
        let y = ((pos.y - self.text_origin.y) / self.line_height).max(0.) as usize;
        (x.min(self.cols.saturating_sub(1) as usize), y.min(self.rows.len().saturating_sub(1)))
    }

    /// The column of the boundary between cells nearest `pos` on its
    /// row, from 0 (before the first cell) to `cols` (after the last):
    /// where a click falls between characters, as `TextLayout::offset_at`
    /// has it in a text window, rather than the cell it lands on.
    pub fn boundary_at(&self, pos: Point<Pixels>) -> usize {
        let x = ((pos.x - self.text_origin.x) / self.cell_w + 0.5).max(0.) as usize;
        x.min(self.cols as usize)
    }
}

/// A cell's colour as the theme has it (entry.rs on the packing).
pub(crate) fn color_rgb(packed: u32, th: &crate::theme::Theme) -> u32 {
    match packed >> 24 {
        0xfe => th.ansi[(packed & 0xf) as usize],
        0xfd => if packed & 1 == 0 { th.text } else { th.body_bg },
        _ => packed & 0x00ff_ffff,
    }
}

struct RowDraw {
    text: SharedString,
    runs: Vec<TextRun>,
    bgs: Vec<(u16, u16, Hsla)>,
    /// The column each byte of `text` belongs to: a grid is drawn cell
    /// by cell, so every glyph is put where its cell is and no glyph's
    /// own width can move the ones after it.
    cols: Vec<u16>,
    /// The ink of each column.
    inks: Vec<Hsla>,
    /// The underlined stretches: first column, how many, in what ink.
    uls: Vec<(u16, u16, Hsla)>,
}

pub struct Prepaint {
    fontspec: FontSpec,
    cell_w: Pixels,
    rows: Vec<RowDraw>,
    row_text: Vec<String>,
    wrapped: Vec<bool>,
    cols: u16,
    cursor: Option<(u16, u16)>,
    /// The keys go here: the cursor is the accent's caret, and whether it
    /// shows just now (it blinks with the text caret). None when they go
    /// elsewhere, and it is a quiet one.
    keys: Option<bool>,
    exited: bool,
    /// What the scrollbar shows: the viewport's first row and how many
    /// rows it holds, out of the whole screen's.
    view: (u64, u64, u64),
    /// Whether the scrollbar is in use, and when it is to be drawn
    /// again, if it is (`Acme::scroller`).
    scroller: (bool, Option<std::time::Instant>),
    /// The pointer in the scrollbar's lane, or its outline out.
    lane: bool,
    /// The commands down the scrollbar (`Acme::lane_marks`), and the one
    /// chosen while their lists are out.
    chosen: Option<usize>,
    /// What a Look last found here, while it is still the selection: how
    /// far down the whole screen its row is, for its tick. (Where the
    /// rest are only the host knows.)
    here: Option<f32>,
    /// What B2 just ran is going: drawn again until it has gone.
    ran: bool,
    /// What was just copied here, in order, and how far the band of
    /// light is across it (`shimmer`).
    copied: Option<(((usize, u64), (usize, u64)), f32)>,
}

pub struct TermElement {
    /// Drawn only to be looked at, in another window's place (under its
    /// lens, `Acme::peeked`): the terminal keeps the size it has, whatever
    /// room it is drawn in.
    pub peek: bool,
    pub acme: Entity<Acme>,
    pub window: WindowId,
    pub term: TermId,
}

impl Element for TermElement {
    type RequestLayoutState = ();
    type PrepaintState = Option<Prepaint>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        // acme's tiling decides the rectangle; fill it
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Prepaint> {
        let fontspec = font_for(true);
        let font = fontspec.font.clone();
        let bold_weight = crate::fonts::weight(gpui::FontWeight::BOLD);
        let run = move |len: usize, color: Hsla| TextRun { len, font: font.clone(), color, background_color: None, underline: None, strikethrough: None };
        let cell_w = window.text_system().shape_line("M".into(), fontspec.size, &[run(1, gpui::black())], None).width;
        let lh = fontspec.line_height;
        let cols = (((bounds.size.width - px(MARGIN) - px(4.)) / cell_w).floor() as u16).max(2);
        let rows_n = ((bounds.size.height / lh).floor() as u16).max(1);
        let term = self.term;
        let win = self.window;
        self.acme.update(cx, |acme, _| {
            if !self.peek {
                acme.term_resize(term, cols, rows_n);
            }
            let at = acme.node.state.terms.get(&term).map(|t| t.top)?;
            let scroller = acme.scroller(ViewId::Body(win), at);
            // (a terminal is its window's own body)
            let body = apex_core::FaceRef::body(win);
            let lane = acme.lane_open(ViewId::Body(win)) || acme.outline.open == Some(body);
            let chosen = acme.lane_chosen(body);
            let t = acme.node.state.terms.get(&term)?;
            let here = acme.term_hit.filter(|h| h.0 == win && acme.term_sel == Some(*h) && !acme.hushed(body)).map(|h| h.1 .1 as f32 / t.total.max(1) as f32);
            let th = crate::theme::theme();
            let correct = crate::theme::contrast();
            let cursor = if t.cursor_visible { Some(t.cursor) } else { None };
            let keys = (acme.caret_term == Some(term)).then_some(acme.caret_on);
            // the selection, if it is in this terminal: acme's yellow
            let order = |a: (usize, u64), b: (usize, u64)| if (a.1, a.0) <= (b.1, b.0) { (a, b) } else { (b, a) };
            let sel = acme.term_sel.filter(|(sw, _, _)| *sw == self.window).map(|(_, a, b)| order(a, b));
            // a B2/B3 sweep shows in the button's colour, over the selection
            let hl = acme.term_hl.filter(|(sw, ..)| *sw == self.window).map(|(_, b, p0, p1)| (b, order(p0, p1)));
            // ⌘ or ⌥ held over what a click would take: drawn as that
            // click's sweep would be, before it is made
            let hl = hl.or_else(|| acme.term_hint.as_ref().filter(|h| h.window == self.window).map(|h| (if h.kind == crate::app::HlKind::Exec { gpui::MouseButton::Middle } else { gpui::MouseButton::Right }, (h.from, h.to))));
            // what B2 just ran here, going as the B4 menu's choice goes
            // (`app::ran_fade`): its cells taken that far to the sweep's
            let ran = acme.term_ran.filter(|(sw, ..)| *sw == self.window).and_then(|(_, p0, p1, at)| crate::app::ran_fade(at.elapsed()).map(|f| (order(p0, p1), f)));
            let copied = acme.copied.and_then(|c| match c.at {
                crate::shimmer::Where::Term(sw, p0, p1) if sw == self.window => crate::shimmer::phase(c.since.elapsed()).map(|f| (order(p0, p1), f)),
                _ => None,
            });
            let top = t.top;
            let total = t.total.max(t.rows as u64).max(1);
            let within = |x: usize, y: usize, (p0, p1): ((usize, u64), (usize, u64))| {
                let line = top + y as u64;
                (line, x) >= (p0.1, p0.0) && (line, x) < (p1.1, p1.0)
            };
            let highlight = |x: usize, y: usize| -> Option<(Hsla, Hsla)> {
                if let Some((b, r)) = hl {
                    if within(x, y, r) {
                        let (bg, ink) = th.sweep(b == gpui::MouseButton::Middle);
                        return Some((rgb(bg), rgb(ink)));
                    }
                }
                if sel.is_some_and(|r| within(x, y, r)) {
                    return Some((rgb(th.body_sel), rgb(th.text)));
                }
                None
            };
            let mut rows = Vec::with_capacity(t.grid.len());
            let mut row_text = Vec::with_capacity(t.grid.len());
            for (y, row) in t.grid.iter().enumerate() {
                let mut line = String::with_capacity(row.len());
                let mut runs: Vec<TextRun> = Vec::new();
                let mut bgs: Vec<(u16, u16, Hsla)> = Vec::new();
                let mut cols: Vec<u16> = Vec::with_capacity(row.len());
                let mut inks: Vec<Hsla> = Vec::with_capacity(row.len());
                let mut uls: Vec<(u16, u16, Hsla)> = Vec::new();
                for (x, cell) in row.iter().enumerate() {
                    let Cell { ch, fg, bg, flags, link } = *cell;
                    let fg_rgb = if fg == 0 { th.text } else { color_rgb(fg, th) };
                    let bg_rgb = if bg == 0 { None } else { Some(color_rgb(bg, th)) };
                    // the ink as it reads on its paper (contrast.rs):
                    // the theme's own on the theme's own needs no asking
                    let fg_rgb = if correct && (fg != 0 || bg != 0) { crate::contrast::correct(fg_rgb, bg_rgb.unwrap_or(th.body_bg), th) } else { fg_rgb };
                    let mut fgc = rgb(fg_rgb);
                    let mut bgc = bg_rgb.map(rgb);
                    if let Some((b, f)) = highlight(x, y) {
                        bgc = Some(b);
                        fgc = f;
                    } else if let Some((_, f)) = ran.filter(|&(r, f)| hl.is_none() && f > 0. && within(x, y, r)) {
                        let (sb, si) = th.sweep(true);
                        bgc = Some(crate::text_element::blend(bgc.unwrap_or(rgb(th.body_bg)), rgb(sb), f));
                        fgc = crate::text_element::blend(fgc, rgb(si), f);
                    }
                    if let Some(b) = bgc {
                        match bgs.last_mut() {
                            Some((sx, n, c)) if *c == b && (*sx + *n) as usize == x => *n += 1,
                            _ => bgs.push((x as u16, 1, b)),
                        }
                    }
                    let start = line.len();
                    line.push(if ch == '\0' { ' ' } else { ch });
                    let len = line.len() - start;
                    cols.resize(line.len(), x as u16);
                    inks.push(fgc);
                    let (bold, italic) = (flags & FLAG_BOLD != 0, flags & FLAG_ITALIC != 0);
                    // underlined text, and OSC 8 links (B3 on one plumbs it)
                    let ul = flags & FLAG_UNDERLINE != 0 || link != 0;
                    if ul {
                        match uls.last_mut() {
                            Some((sx, n, c)) if *c == fgc && (*sx + *n) as usize == x => *n += 1,
                            _ => uls.push((x as u16, 1, fgc)),
                        }
                    }
                    match runs.last_mut() {
                        Some(r) if r.color == fgc && (r.font.weight == bold_weight) == bold && (r.font.style == gpui::FontStyle::Italic) == italic => r.len += len,
                        _ => {
                            let mut r = run(len, fgc);
                            r.font = face(r.font, flags);
                            runs.push(r);
                        }
                    }
                }
                row_text.push(line.clone());
                rows.push(RowDraw { text: line.into(), runs, bgs, cols, inks, uls });
            }
            let wrapped = t.grid.iter().map(|row| row.last().is_some_and(|c| c.flags & FLAG_WRAP != 0)).collect();
            Some(Prepaint { fontspec, cell_w, rows, row_text, wrapped, cols: t.cols, cursor, keys, exited: t.exit.is_some(), view: (top, t.rows as u64, total), scroller, lane, chosen, here, ran: ran.is_some(), copied })
        })
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepaint: &mut Option<Prepaint>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(pp) = prepaint.take() else { return };
        let lh = pp.fontspec.line_height;
        let origin = point(bounds.left() + px(MARGIN), bounds.top());
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            let th = crate::theme::theme();
            window.paint_quad(fill(bounds, rgb(th.body_bg)));
            // acme's scrollbar, as a text window draws one (`lane`): the
            // bar the part the viewport takes of the whole screen (the
            // history and the viewport together), down its left under
            // the handle, as a text's
            let sb = Bounds::new(bounds.origin, size(px(LANE), bounds.size.height));
            let (top, shown, total) = pp.view;
            let total = total.max(1);
            // in the full ink while the view moves or the pointer is in
            // the lane
            let (used, again) = pp.scroller;
            if let Some(at) = again {
                crate::text_element::draw_again_at(window, at);
            }
            if pp.ran || pp.copied.is_some() {
                window.request_animation_frame();
            }
            // the rows in one layer (`paint_layer`): their papers, glyphs
            // and underlines all of one order, each kind drawn in a batch,
            // instead of every glyph placed among all that is drawn so far
            // -- which, a cell at a time, was most of a frame's work
            // (and where the cursor is to be drawn, its row's baseline
            // known: found there, before the row's glyphs, so that the
            // glow of a caret that glows goes under them --
            // `paint_caret_glow`)
            let stand = Stand::of(window, &pp.fontspec);
            let acme = self.acme.clone();
            let term = self.window;
            let caret = |base: Option<Pixels>, window: &mut Window, cx: &mut App| {
                let (cx_, cy) = pp.cursor.filter(|_| !pp.exited)?;
                let x = origin.x + pp.cell_w * cx_ as f32;
                let y = origin.y + lh * cy as f32;
                let base = base.unwrap_or_else(|| stand.baseline(&Default::default(), y, lh, px(0.)));
                let (top, tall) = stand.span(base, lh, None, window.scale_factor());
                // (on the first row, kept in sight)
                let (top, tall) = crate::text_element::caret_in_sight(top, tall, bounds.top());
                // (a cell is a character of the row's text)
                let cell = |x: usize| pp.row_text.get(cy as usize).and_then(|r| r.chars().nth(x));
                let before = (cx_ as usize).checked_sub(1).and_then(cell);
                let mut at = point(x + caret_lean(before, cell(cx_ as usize)), top);
                if pp.keys == Some(true) {
                    // gliding there, with Smooth Cursor on
                    let frame = caret_frame(bounds, pp.view.0, px(0.));
                    at = glide_caret(&acme, CaretKey::Term(term), frame, at, window, cx);
                    crate::text_element::paint_caret_glow(window, at, tall);
                }
                Some((at, tall))
            };
            let mut tick = None;
            window.paint_layer(|window| {
                for (i, row) in pp.rows.iter().enumerate() {
                    let y = origin.y + lh * i as f32;
                    for &(x, n, c) in &row.bgs {
                        window.paint_quad(fill(Bounds::new(point(origin.x + pp.cell_w * x as f32, y), size(pp.cell_w * n as f32, lh)), c));
                    }
                    if !row.runs.is_empty() {
                        // shaped as a line, so a font's own choices still hold
                        // (and the symbols font can stand in where the mono
                        // one has nothing), but painted cell by cell: a glyph
                        // wider than a cell -- an icon from a Nerd Font is a
                        // whole em wide, a CJK ideograph two cells -- would
                        // otherwise push the rest of the row along with it
                        let line = window.text_system().shape_line(row.text.clone(), pp.fontspec.size, &row.runs, None);
                        let base = y + (lh - line.ascent - line.descent) / 2. + line.ascent;
                        if pp.cursor.is_some_and(|c| c.1 as usize == i) {
                            tick = caret(Some(base), window, cx);
                        }
                        for run in &line.runs {
                            // (`'` and `` ` `` as curved quotes, where
                            // that is asked for: as a text's are)
                            let quotes = crate::text_element::quotes_for(window, run.font_id);
                            for g in &run.glyphs {
                                let col = row.cols.get(g.index).copied().unwrap_or_default();
                                let at = point(origin.x + pp.cell_w * col as f32, base);
                                let _ = if g.is_emoji {
                                    window.paint_emoji(at, run.font_id, g.id, pp.fontspec.size)
                                } else {
                                    let ink = row.inks.get(col as usize).copied().unwrap_or(rgb(th.text));
                                    let (id, at) = match quotes.and_then(|q| q.swap(g.id, pp.fontspec.size)) {
                                        Some((to, dx)) => (to, point(at.x + dx, at.y)),
                                        None => (g.id, at),
                                    };
                                    window.paint_glyph(at, run.font_id, id, pp.fontspec.size, ink)
                                };
                            }
                        }
                        // and the underlines under their own cells, so a link
                        // is underlined as far as it reaches and no further
                        for &(x0, n, ink) in &row.uls {
                            let at = point(origin.x + pp.cell_w * x0 as f32, base + line.descent * 0.618);
                            window.paint_underline(at, pp.cell_w * n as f32, &gpui::UnderlineStyle { thickness: px(1.), color: Some(ink), wavy: false });
                        }
                    }
                }
            });
            // the cursor as a text window's caret: where the keys go, the
            // accent's, a little wider, blinking with the text caret; where
            // they do not, a quiet one (`paint_caret`). A program that has ended
            // leaves a hollow box where its cursor was
            if let Some((cx_, cy)) = pp.cursor {
                let x = origin.x + pp.cell_w * cx_ as f32;
                let y = origin.y + lh * cy as f32;
                if pp.exited {
                    window.paint_quad(outline(Bounds::new(point(x, y), size(pp.cell_w, lh)), rgb(th.text), BorderStyle::Solid));
                } else if let Some((at, tall)) = tick.or_else(|| caret(None, window, cx)) {
                    // (a row with nothing in it: found here)
                    if pp.keys != Some(false) {
                        paint_caret(window, at, tall, pp.keys.is_some(), false);
                    }
                }
            }
            // what was just copied: the band of light across its cells
            if let Some(((p0, p1), t)) = pp.copied {
                let rows: Vec<Bounds<Pixels>> = (0..shown)
                    .filter_map(|y| {
                        let line = top + y;
                        let x0 = if line == p0.1 { p0.0 } else { 0 };
                        let x1 = if line == p1.1 { p1.0 } else { pp.cols as usize };
                        (line >= p0.1 && line <= p1.1 && x0 < x1).then(|| Bounds::new(point(origin.x + pp.cell_w * x0 as f32, origin.y + lh * y as f32), size(pp.cell_w * (x1 - x0) as f32, lh)))
                    })
                    .collect();
                crate::shimmer::paint(window, &rows, t);
            }
            // the scrollbar
            let (s0, s1) = (top.min(total) as f32 / total as f32, (top + shown).min(total) as f32 / total as f32);
            let layout = TermLayout {
                bounds,
                text_origin: origin,
                cell_w: pp.cell_w,
                line_height: lh,
                rows: pp.row_text,
                wrapped: pp.wrapped,
                cols: pp.cols,
                scrollbar: sb,
            };
            let w = self.window;
            // (the outline's marks beside their rows are placed by the rows
            // as they are laid out, which are known only now: the layouts
            // are forgotten at each frame's start)
            let high = f32::from(bounds.size.height);
            let stops = self.acme.update(cx, |acme, _| {
                acme.term_layouts.insert(w, layout);
                acme.lane_marks(apex_core::FaceRef::body(w), high)
            });
            crate::lane::paint_lane(window, bounds, crate::lane::Lane { ground: th.body_bg, s0, s1, used: used || pp.lane, aimed: pp.lane, ticks: &[], here: pp.here, marks: stops.as_deref(), chosen: pp.chosen });
        });
    }
}

/// A cell's face: the mono's, in its bold and its italic as the cell's
/// flags say (SGR 1 and 3), either or both.
fn face(mut font: gpui::Font, flags: u8) -> gpui::Font {
    if flags & FLAG_BOLD != 0 {
        font.weight = crate::fonts::weight(gpui::FontWeight::BOLD);
    }
    if flags & FLAG_ITALIC != 0 {
        font.style = gpui::FontStyle::Italic;
    }
    font
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cells_flags_are_its_face() {
        let mono = gpui::font("Apex Mono");
        let plain = face(mono.clone(), FLAG_UNDERLINE | FLAG_WRAP);
        assert_eq!(plain, mono, "an underline is drawn, not a face");
        let italic = face(mono.clone(), FLAG_ITALIC);
        assert_eq!((italic.style, italic.weight), (gpui::FontStyle::Italic, mono.weight));
        let both = face(mono.clone(), FLAG_BOLD | FLAG_ITALIC);
        assert_eq!((both.style, both.weight), (gpui::FontStyle::Italic, gpui::FontWeight::BOLD));
        // (its features go with it: the cursive letters are the italic's)
        assert_eq!(both.features, mono.features);
    }
}
