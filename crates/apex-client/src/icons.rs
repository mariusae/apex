//! The client's icons: every one it draws, in one table, under apex's
//! own names for them (a tag's verb, a window's kind, a status's state,
//! a chevron). The drawings are Pierre Computer's (`assets/icons`, and
//! its README: Apache-2.0), and where it has none for what apex means,
//! apex's own after it (`assets/icons/apex`).
//!
//! Each icon is two drawings, not one scaled: one made for 12 points and
//! one for 16, the smaller with less in it and a thinner line (1 against
//! 1.25). `icon` gives the one for a size -- the 16 from `BIG` points up,
//! the 12 under that -- and what draws an icon gives it a box of its
//! drawing's own size wherever its place allows (`fit`), on whole points,
//! so that a line of the drawing is a line of the screen's.
//!
//! They are one ink: a drawing says where there is ink and gpui tints it
//! (`Window::paint_svg` takes the drawing's alpha alone), so no icon is
//! told from another by its colour. And they are outlines, with no state
//! of their own -- but the one mark that is solid, the session's
//! directory at the head of a path (`HERE`).

use gpui::{px, Bounds, IntoElement, Pixels, Point, SharedString, Styled, Window};

/// One drawing of an icon: the SVG, and its name in gpui's atlas, which
/// keeps what it has rasterised by name and size -- one name a drawing,
/// so the 12 and the 16 of an icon are never taken for one another.
#[derive(Clone, Copy)]
pub struct Drawing {
    pub key: &'static str,
    pub svg: &'static [u8],
}

/// An icon: apex's name for it, its drawing for 12 points and for 16.
pub struct Icon {
    pub name: &'static str,
    pub small: Drawing,
    pub big: Drawing,
}

/// The size an icon is its 16 drawing from; under it, its 12.
pub const BIG: f32 = 14.;

macro_rules! drawn {
    ($name:expr, $file:literal, $style:literal) => {
        Icon {
            name: $name,
            small: Drawing { key: concat!("apex-icon/", $file, "/", $style, "-12.svg"), svg: include_bytes!(concat!("../assets/icons/", $file, "/", $style, "-12px.svg")) },
            big: Drawing { key: concat!("apex-icon/", $file, "/", $style, "-16.svg"), svg: include_bytes!(concat!("../assets/icons/", $file, "/", $style, "-16px.svg")) },
        }
    };
    ($name:expr, $file:literal) => {
        drawn!($name, $file, "outline")
    };
}

/// The session's directory at the head of a path: a small folder in
/// outline, apex's own drawing.
pub const HERE: &str = "here";
/// The web at the head of an address, as `HERE` is at a path's: a small
/// globe in outline, apex's own drawing.
pub const WEB: &str = "web";
/// The tick of a copy handle that has copied.
pub const COPIED: &str = "doc:copied";
/// A page's Open, in its header (the command is `Open`, in a page): out
/// to the Mac's browser.
pub const OPEN_OUT: &str = "page:open";
/// Del on a lens (a face, `state::Face`): back to what is under it, a terminal or
/// a page of text, its icon saying which; the command still Del
/// (`verb_command`).
pub const DEL_TO_TERM: &str = "Del/to-term";
pub const DEL_TO_PAGE: &str = "Del/to-page";
/// A PDF's own words in its tag (`Acme::add_rules`), which are no words
/// of apex's table: drawn as its verbs are.
pub const HIGHLIGHT: &str = "Highlight";
pub const NOTE: &str = "Note";
/// A session put away: let go of here, and left running.
pub const PUT_AWAY: &str = "put-away";
/// A chevron pointing right: what comes next is in what came before, and
/// a row's way in.
pub const CHEVRON: &str = "chevron";
/// One pointing left: back, as CHEVRON is on.
pub const CHEVRON_LEFT: &str = "chevron:left";
/// One pointing down: a list drops from here.
pub const CHEVRON_DOWN: &str = "chevron:down";

/// Every icon. The first are apex's verbs in a window's tag
/// (`Node::window_verbs`), under the names their words' rows give them
/// (`apex_core::words`: a word's icon is called what the word is).
pub const ICONS: &[Icon] = &[
    drawn!("Del", "IconX"),
    drawn!("Snarf", "IconCopy"),
    // Pierre has no arrow that turns back: apex's own, a short arrow with
    // its head and its tail turned under it
    drawn!("Undo", "apex/Undo"),
    drawn!("Redo", "apex/Redo"),
    // into the tray: written down
    drawn!("Put", "IconArrowTrayDown"),
    // again, from where it came: one arc round to its own head. Pierre's
    // two arrows have straight runs and read as a swap; apex's own
    drawn!("Get", "apex/Get"),
    drawn!("Send", "IconArrowUp"),
    drawn!("Back", "IconArrowLeft"),
    drawn!("Fwd", "IconArrowRight"),
    // Del on a lens takes the lens away only: an arrow back, in the
    // terminal's squircle or on the page that is under it
    drawn!(DEL_TO_TERM, "apex/DelToTerm"),
    drawn!(DEL_TO_PAGE, "apex/DelToPage"),
    // apex's own: a folder drawn for where it stands, at the head of a
    // path among letters -- a plain outline of one line, its weight the
    // handle's ring's and the icons' beside it, with nothing inside it
    // to blur at 10 points (Pierre's solid folder, with its stripe, was
    // the heaviest thing in a tag)
    drawn!(HERE, "apex/Here"),
    // and its fellow at the head of an address: a globe as plain -- its
    // round, one meridian and the equator, a line each -- for the same
    // 10 points (Pierre's, with its parallels, is a window's kind's)
    drawn!(WEB, "apex/Web"),
    // not verbs: a window's status's state (`status_icon`) -- the dots of
    // one at work, the tick in its circle of one done, the shield of one
    // that asks leave, the question, the lock, the warning
    drawn!("status:working", "apex/Ellipsis"),
    drawn!("status:done", "IconCircleCheck"),
    drawn!("status:hand", "IconShield"),
    drawn!("status:question", "IconCircleQuestion"),
    drawn!("status:lock", "IconLock"),
    drawn!("status:error", "IconTriangleBang"),
    // what kind of window a row, a tile or a card is of (`card::Kind`)
    drawn!("kind:term", "IconSquircleTerminal"),
    drawn!("kind:text", "IconFileText"),
    drawn!("kind:dir", "IconFolder"),
    drawn!("kind:errors", "IconTriangleBang"),
    drawn!("kind:page", "IconGlobeLines"),
    drawn!("kind:agent", "IconComment"),
    // a file shown as itself, a PDF or an image: the page alone, no
    // lines of text on it
    drawn!("kind:media", "IconFile"),
    // apex's own: a directory's Output, what commands run there said --
    // the terminal's squircle with lines of text in it and no prompt,
    // the first the shortest as a command is over what it printed
    drawn!("kind:output", "apex/Transcript"),
    // the same, solid: a window with changes not written, in the
    // sidebar's rows alone (`card::Kind::icon_modified`; Pierre has no
    // solid globe, and a page has nothing to write)
    drawn!("kind:term/fill", "IconSquircleTerminal", "fill"),
    drawn!("kind:text/fill", "IconFileText", "fill"),
    drawn!("kind:dir/fill", "IconFolder", "fill"),
    drawn!("kind:errors/fill", "IconTriangleBang", "fill"),
    drawn!("kind:agent/fill", "IconComment", "fill"),
    drawn!("kind:media/fill", "IconFile", "fill"),
    drawn!("kind:output/fill", "apex/Transcript", "fill"),
    drawn!(OPEN_OUT, "IconArrowUpRight"),
    drawn!(COPIED, "IconCheck"),
    // and the rest of what the client draws
    drawn!(CHEVRON, "apex/ChevronRight"),
    drawn!(CHEVRON_LEFT, "apex/ChevronLeft"),
    drawn!(CHEVRON_DOWN, "IconChevron"),
    drawn!("plus", "IconPlus"),
    drawn!("minus", "IconMinus"),
    drawn!("check", "IconCheck"),
    drawn!("search", "IconMagnifyingGlass"),
    drawn!("sidebar", "IconSidebarLeft"),
    drawn!("eye", "IconEye"),
    // a lens a window has (`of_lens`): off in outline, on filled, as a
    // window's own icon is hollow and filled -- apex's own for a
    // preview, an eye plain enough to be told open from shut-in at a
    // dozen points
    drawn!("lens:preview", "apex/LensPreview"),
    drawn!("lens:preview/fill", "apex/LensPreview", "fill"),
    // ... and for a conversation, a speech bubble: on, filled with two
    // lines of it left clear, as the eye's pupil is -- a bubble filled
    // whole was the one black thing in its tag
    drawn!("lens:conversation", "apex/LensConversation"),
    drawn!("lens:conversation/fill", "apex/LensConversation", "fill"),
    // a PDF's marks, apex's own drawings: a marker over the line it
    // drew for Highlight, a sheet with its corner turned up for Note --
    // and for the lens on what is written on it, `notes`, the same sheet
    drawn!(HIGHLIGHT, "apex/Highlight"),
    drawn!(NOTE, "apex/Note"),
    drawn!("lens:notes", "apex/Note"),
    drawn!("lens:notes/fill", "apex/Note", "fill"),
    // a session put away -- let go of here, left running on its host:
    // the mark a player has for a disc let out, which is not thrown away
    drawn!(PUT_AWAY, "apex/PutAway"),
    drawn!("up", "IconArrowUp"),
    drawn!("down", "IconArrowDown"),
    drawn!("go", "IconArrowRight"),
    drawn!("return", "IconArrowDownLeft"),
    drawn!("gear", "IconGear"),
    drawn!("recent", "IconClockArrow"),
    drawn!("bolt", "IconBolt"),
    drawn!("file", "IconFile"),
];

/// A drawing that stands where a window's handle does: one of the
/// client's own, or one the session was given (a tool's icon set,
/// `apex_core::meta::ICON`) -- its SVG, and a name for gpui's atlas
/// that is its alone.
#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    Own(usize),
    Given { key: SharedString, svg: std::sync::Arc<[u8]> },
}

/// A window's icon as its tag draws it in place of its handle: the
/// drawing -- in outline, or filled for a window holding something
/// not yet saved or sent -- and, where its set has no filled drawing
/// to say that, a dot at its corner that does.
#[derive(Clone, Debug, PartialEq)]
pub struct HandleIcon {
    pub mark: Mark,
    pub filled: bool,
    pub pip: bool,
}

/// How far across an icon in a handle's place is: a drawing's own 12
/// points, which is all the lane before a tag's text has room for.
pub const HANDLE_SIDE: f32 = 12.;

/// A drawing the session was given, to be painted: none for one that
/// is no SVG the client can draw (found out once for each, and kept:
/// what a window names is asked every frame).
pub fn given(svg: &str) -> Option<Mark> {
    use std::hash::{Hash, Hasher};
    thread_local! {
        static SEEN: std::cell::RefCell<std::collections::HashMap<u64, Option<Mark>>> = std::cell::RefCell::new(std::collections::HashMap::new());
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    svg.hash(&mut h);
    let id = h.finish();
    SEEN.with(|s| {
        s.borrow_mut()
            .entry(id)
            .or_insert_with(|| {
                let draws = svg.len() <= apex_core::meta::ICON_MOST && gpui::SvgRenderer::new(std::sync::Arc::new(())).render_single_frame(svg.as_bytes(), 1.).is_ok();
                draws.then(|| Mark::Given { key: format!("apex-icon/given/{id:016x}.svg").into(), svg: svg.as_bytes().into() })
            })
            .clone()
    })
}

/// The icon of a lens called `name`, on or off: the set a tool gave
/// the session for it (`meta::lens_icon`) -- its outline off, its
/// filled drawing on -- else apex's own for the lenses it knows, a
/// preview an eye, a conversation a speech bubble. Whether the drawing
/// itself says which it is (a filled one, of a lens that is on): a set
/// with none has its outline both ways, and the tag says on another
/// way. None for any other lens, which is written by its name.
pub fn of_lens(node: &apex_core::Node, name: &str, on: bool) -> Option<(Mark, bool)> {
    let set = apex_core::meta::lens_icon(name);
    let drawing = |filled: bool| node.state.meta.settings.get(&apex_core::SERVER).and_then(|m| m.get(&apex_core::meta::icon_key(&set, filled))).filter(|s| !s.is_empty()).and_then(|svg| given(svg));
    if let Some(outline) = drawing(false) {
        return Some(match drawing(true).filter(|_| on) {
            Some(filled) => (filled, true),
            None => (outline, false),
        });
    }
    let own = match name {
        "preview" => "lens:preview",
        "notes" => "lens:notes",
        "conversation" => "lens:conversation",
        _ => return None,
    };
    Some((Mark::Own(if on { index(&format!("{own}/fill")) } else { index(own) }), on))
}

/// The icon window `w` has in place of its handle, holding something
/// uncommitted or not (`dirty`): the set it names, as a tool gave it;
/// else apex's own for its own kinds: a directory, a terminal, errors
/// and diagnostics, a directory's Output, a page on the web. None for any other window, which
/// keeps its handle -- and for one whose set cannot be drawn.
pub fn of_window(node: &apex_core::Node, w: apex_core::WindowId, dirty: bool) -> Option<HandleIcon> {
    if let Some((_, outline, filled)) = node.window_icon(w) {
        let fill = filled.filter(|_| dirty);
        if let Some(mark) = given(fill.unwrap_or(outline)) {
            return Some(HandleIcon { mark, filled: fill.is_some(), pip: dirty && fill.is_none() });
        }
    }
    // apex's own windows: a directory a folder, a terminal (Newterm's)
    // a terminal
    // a triangle, what went wrong (errors, and a tool's diagnostics);
    // a page at an address on the web a globe -- a tool's page, of its
    // own text, is the tool's to say
    let body = node.pane(node.shown(w)).map(|p| p.body);
    let own = if node.kind_of(node.named_by(w)) == apex_core::WinKind::Dir {
        "kind:dir"
    } else if node.kind_of(node.named_by(w)) == apex_core::WinKind::Errors || node.window_diagnostic(w) {
        "kind:errors"
    } else if matches!(body, Some(apex_core::Body::Term(_))) {
        "kind:term"
    } else if node.kind_of(node.named_by(w)) == apex_core::WinKind::Output {
        // what was run there and what it said: a transcript
        "kind:output"
    } else if body == Some(apex_core::Body::Page(apex_core::Source::Url)) {
        // (no filled drawing: a page holds nothing of the user's)
        return Some(HandleIcon { mark: Mark::Own(index("kind:page")), filled: false, pip: dirty });
    } else {
        return None;
    };
    Some(HandleIcon { mark: Mark::Own(index(&if dirty { format!("{own}/fill") } else { own.to_string() })), filled: dirty, pip: false })
}

/// `mark` painted in `bounds`, in `ink`.
pub fn paint_mark(window: &mut Window, mark: &Mark, bounds: Bounds<Pixels>, ink: gpui::Hsla, cx: &gpui::App) {
    match mark {
        Mark::Own(i) => paint(window, *i, bounds, ink, cx),
        Mark::Given { key, svg } => {
            let _ = window.paint_svg(bounds, key.clone(), Some(svg), gpui::TransformationMatrix::unit(), ink, cx);
        }
    }
}

/// `mark` as an element, `side` across, in `ink`.
pub fn mark_element(mark: Mark, side: f32, ink: u32) -> gpui::Canvas<()> {
    let ink = crate::text_element::rgb(ink);
    gpui::canvas(|_, _, _| {}, move |b, _, window, cx| paint_mark(window, &mark, b, ink.into(), cx)).flex_none().size(px(side))
}

/// Where an icon is in `ICONS`.
pub fn index(name: &str) -> usize {
    ICONS.iter().position(|i| i.name == name).unwrap_or(0)
}

/// A tag's verb's icon, for a word that has one: the icon its row in
/// the table of apex's words names (`apex_core::words`; the drawings
/// are here) -- the words `Node::window_verbs` gives a window -- and
/// Del's two on a lens, which are drawings and no words.
pub fn verb(word: &str) -> Option<usize> {
    match word {
        DEL_TO_TERM | DEL_TO_PAGE | HIGHLIGHT | NOTE => Some(index(word)),
        _ => apex_core::words::WORDS.iter().find(|w| w.name == word).and_then(|w| w.icon).map(index),
    }
}

/// The command an icon in the tag runs: its name, but for a variant's.
pub fn verb_command(i: usize) -> &'static str {
    match ICONS[i].name {
        DEL_TO_TERM | DEL_TO_PAGE => "Del",
        v => v,
    }
}

/// Icon `i`'s drawing for a box `side` points across: the one made for
/// 16 from `BIG` up, the one made for 12 under it.
pub fn drawing(i: usize, side: f32) -> Drawing {
    let icon = &ICONS[i];
    if side >= BIG {
        icon.big
    } else {
        icon.small
    }
}

/// The drawing of the icon called `name` for `side` points, as an SVG.
#[allow(dead_code)]
pub fn icon(name: &str, side: f32) -> &'static [u8] {
    drawing(index(name), side).svg
}

/// The box of an icon that stands beside text `text` points high, on
/// whole points: its drawing's own size where that is near -- 12 beside
/// text of 12 and 13, 16 beside 14 to 17 -- so the drawing is not scaled
/// at the sizes text mostly is; the text's size beyond those.
pub fn fit(text: f32) -> f32 {
    let whole = text.round();
    if (12. ..BIG).contains(&whole) {
        12.
    } else if (BIG..18.).contains(&whole) {
        16.
    } else {
        whole.max(1.)
    }
}

/// Icon `i` painted in `bounds`, in `ink`: its drawing for that size.
/// Nothing is made for the paint: the drawing and its name are the
/// binary's.
pub fn paint(window: &mut Window, i: usize, bounds: Bounds<Pixels>, ink: gpui::Hsla, cx: &gpui::App) {
    let d = drawing(i, f32::from(bounds.size.width));
    let _ = window.paint_svg(bounds, SharedString::new_static(d.key), Some(d.svg), gpui::TransformationMatrix::unit(), ink, cx);
}

/// `paint`, in a box `side` across about `centre`.
pub fn paint_at(window: &mut Window, i: usize, centre: Point<Pixels>, side: Pixels, ink: gpui::Hsla, cx: &gpui::App) {
    paint(window, i, Bounds::new(gpui::point(centre.x - side / 2., centre.y - side / 2.), gpui::size(side, side)), ink, cx);
}

/// Icon `i` as an element, `side` across, in `ink`.
pub fn element_of(i: usize, side: f32, ink: u32) -> gpui::Canvas<()> {
    let ink = crate::text_element::rgb(ink);
    gpui::canvas(|_, _, _| {}, move |b, _, window, cx| paint(window, i, b, ink, cx)).flex_none().size(px(side))
}

/// The icon called `name` as an element, `side` across, in `ink`.
pub fn element(name: &str, side: f32, ink: u32) -> impl IntoElement {
    element_of(index(name), side, ink)
}

/// The icon called `name` where a letter once stood for it (a ×, a ›, a
/// +), `side` across: in the ink of the text about it, as the letter
/// was, so a row's ink is its icon's, and its hover's too.
pub fn glyph(name: &str, side: f32) -> gpui::Canvas<()> {
    let i = index(name);
    gpui::canvas(
        |_, _, _| {},
        move |b, _, window, cx| {
            let ink = window.text_style().color;
            paint(window, i, b, ink, cx)
        },
    )
    .flex_none()
    .size(px(side))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// The agent tool's icons are drawings this client can draw, each
    /// with ink in it, and more of it filled than in outline where it
    /// has a filled one.
    #[test]
    fn the_agents_icons_are_drawn_and_their_filled_ones_are_heavier() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../apex-tool-agent/src/icons");
        let ink = |svg: &str| {
            assert!(given(svg).is_some(), "drawn: {svg}");
            let at = inked(svg.as_bytes(), 2.);
            (0..24).flat_map(|y| (0..24).map(move |x| (x, y))).map(|(x, y)| u32::from(at(x as f32 / 2. + 0.25, y as f32 / 2. + 0.25))).sum::<u32>()
        };
        let mut n = 0;
        for name in ["claude", "codex", "muse", "pi", "agy", "agent"] {
            let read = |f: String| std::fs::read_to_string(dir.join(&f)).unwrap_or_else(|e| panic!("{f}: {e}"));
            let outline = ink(&read(format!("{name}.svg")));
            assert!(outline > 0, "{name}: no ink");
            // (a maker's mark is solid, and has no filled drawing)
            if dir.join(format!("{name}-fill.svg")).exists() {
                let filled = ink(&read(format!("{name}-fill.svg")));
                assert!(filled > outline, "{name}: {outline} in outline, {filled} filled");
            }
            n += 1;
        }
        assert_eq!(n, 6);
    }

    #[test]
    fn a_window_has_its_tools_icon_or_a_folder_in_its_handles_place_and_else_its_handle() {
        use apex_core::{AttachmentKind, Log, Node, SERVER};
        let mut log = Log::new();
        let (a, _) = log.attach(AttachmentKind::Ui, "ui");
        let mut node = Node::new(a);
        node.catch_up(&log).unwrap();
        let col = node.init_session(&mut log).unwrap();
        let file = node.new_window(&mut log, col, "/tmp/proj/a.rs", "").unwrap();
        let dir = node.new_window_as(&mut log, col, "/tmp/proj/", "a.rs\n", &apex_core::node::Spec { kind: apex_core::WinKind::Dir, ..Default::default() }).unwrap();
        // a file has its handle; a directory, a folder -- solid with
        // something typed under it and not sent
        assert_eq!(of_window(&node, file, false), None);
        assert_eq!(of_window(&node, dir, false), Some(HandleIcon { mark: Mark::Own(index("kind:dir")), filled: false, pip: false }));
        assert_eq!(of_window(&node, dir, true).map(|i| (i.mark, i.filled)), Some((Mark::Own(index("kind:dir/fill")), true)));
        // an icon set given to the session, and the window naming it:
        // in outline, and filled when it holds something
        let set = |log: &mut Log, node: &mut Node, key: &str, value: &str| {
            log.set(SERVER, key, value);
            node.catch_up(log).unwrap();
        };
        let (outline, filled) = (r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="6" fill="none" stroke="black"/></svg>"#, r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="6"/></svg>"#);
        set(&mut log, &mut node, "icon.ring", outline);
        node.set_meta(&mut log, file, apex_core::meta::ICON, Some("ring".into())).unwrap();
        let svg_of = |i: Option<HandleIcon>| match i.map(|i| (i.mark, i.filled, i.pip)) {
            Some((Mark::Given { svg, .. }, filled, pip)) => Some((String::from_utf8(svg.to_vec()).unwrap(), filled, pip)),
            _ => None,
        };
        assert_eq!(svg_of(of_window(&node, file, false)), Some((outline.to_string(), false, false)));
        // no filled drawing: the outline, a dot at its corner
        assert_eq!(svg_of(of_window(&node, file, true)), Some((outline.to_string(), false, true)));
        set(&mut log, &mut node, "icon.ring.fill", filled);
        assert_eq!(svg_of(of_window(&node, file, true)), Some((filled.to_string(), true, false)));
        assert_eq!(svg_of(of_window(&node, file, false)), Some((outline.to_string(), false, false)));
        // two drawings, two names in the atlas; one drawing, one
        let key = |svg: &str| match given(svg) {
            Some(Mark::Given { key, .. }) => key,
            _ => panic!("drawn"),
        };
        assert!(key(outline) != key(filled) && key(outline) == key(outline));
        // what is no drawing is no icon: the window keeps its handle
        // (and a directory its folder)
        set(&mut log, &mut node, "icon.bad", "not an svg at all");
        node.set_meta(&mut log, file, apex_core::meta::ICON, Some("bad".into())).unwrap();
        node.set_meta(&mut log, dir, apex_core::meta::ICON, Some("nobody-drew-this".into())).unwrap();
        assert_eq!(of_window(&node, file, false), None);
        assert_eq!(of_window(&node, dir, false).map(|i| i.mark), Some(Mark::Own(index("kind:dir"))));
    }

    /// A drawing as the client's rasteriser makes it (gpui's, resvg under
    /// it), `scale` pixels a point: how much ink is at point `(x, y)`.
    fn inked(svg: &[u8], scale: f32) -> impl Fn(f32, f32) -> u8 {
        let r = gpui::SvgRenderer::new(std::sync::Arc::new(()));
        // (rendered twice over, as gpui does to smooth it)
        let image = r.render_single_frame(svg, scale / gpui::SMOOTH_SVG_SCALE_FACTOR).expect("the drawing is read");
        let (w, bytes) = (image.size(0).width.0 as usize, image.as_bytes(0).expect("one frame").to_vec());
        move |x, y| bytes[((y * scale) as usize * w + (x * scale) as usize) * 4 + 3]
    }

    #[test]
    fn every_icon_has_a_drawing_for_12_points_and_one_for_16_and_both_are_one_ink() {
        for icon in ICONS {
            for (d, side) in [(icon.small, 12), (icon.big, 16)] {
                let text = std::str::from_utf8(d.svg).unwrap();
                assert!(text.contains(&format!("viewBox=\"0 0 {side} {side}\"")), "{}: drawn on {side} units", d.key);
                // no colour of its own: its ink is whatever it is given
                for own in ["fill=\"#", "stroke=\"#", "rgb("] {
                    assert!(!text.contains(own), "{}: {own}", d.key);
                }
                assert!(text.contains("currentColor"), "{}", d.key);
                // and the client's rasteriser draws it: ink somewhere, and
                // not all over (its box's first corner bare)
                let at = inked(d.svg, 2.);
                let any = (0..side * 2).any(|y| (0..side * 2).any(|x| at(x as f32 / 2., y as f32 / 2.) > 200));
                assert!(any, "{}: nothing drawn", d.key);
                assert_eq!(at(0., 0.), 0, "{}: its box's corner", d.key);
            }
        }
    }

    #[test]
    fn an_icon_is_its_16_drawing_from_14_points_and_its_12_under_that() {
        for icon in ICONS {
            assert_eq!(super::icon(icon.name, 16.), drawing(index(icon.name), 16.).svg);
            for (side, want) in [(9., icon.small), (12., icon.small), (13., icon.small), (13.9, icon.small), (14., icon.big), (15., icon.big), (16., icon.big), (24., icon.big)] {
                assert_eq!(drawing(index(icon.name), side).key, want.key, "{} at {side}", icon.name);
            }
        }
        assert_eq!(BIG, 14.);
        // beside text: the drawing's own size where that is near, whole
        // points always
        assert_eq!([11., 12., 13., 13.4, 13.6, 14., 15., 17., 18., 20.5].map(fit), [11., 12., 12., 12., 16., 16., 16., 16., 18., 21.]);
        // (a tag's text is 13: its icons are the 12 drawing in 12 points)
        assert_eq!(drawing(index("Del"), fit(13.)).key, ICONS[index("Del")].small.key);
    }

    #[test]
    fn a_drawing_has_a_name_of_its_own_in_the_atlas() {
        // one name, one drawing: gpui keeps what it has rasterised by name
        // and size, and two drawings under a name would be drawn as one
        let mut seen: HashMap<&str, &[u8]> = HashMap::new();
        for icon in ICONS {
            assert_ne!(icon.small.key, icon.big.key, "{}", icon.name);
            for d in [icon.small, icon.big] {
                assert_eq!(*seen.entry(d.key).or_insert(d.svg), d.svg, "{}", d.key);
            }
        }
        let names: std::collections::HashSet<&str> = ICONS.iter().map(|i| i.name).collect();
        assert_eq!(names.len(), ICONS.len(), "an icon has one name");
        // the icons the table of apex's words names are in this one,
        // where the tag's atoms index them, and so are Del's two
        let named: Vec<&str> = apex_core::words::WORDS.iter().filter_map(|w| w.icon).collect();
        assert_eq!(named, ["Put", "Get", "Undo", "Redo", "Snarf", "Send", "Del", "Back", "Fwd"]);
        for v in named.into_iter().chain([DEL_TO_TERM, DEL_TO_PAGE]) {
            assert_eq!(ICONS[verb(v).unwrap()].name, v);
        }
        assert_eq!(verb("status:done"), None, "not every icon is a verb");
        assert_eq!(verb("Look"), None);
        assert_eq!((verb_command(index(DEL_TO_TERM)), verb_command(index(DEL_TO_PAGE)), verb_command(index("Put"))), ("Del", "Del", "Put"));
    }

    #[test]
    fn every_icon_a_surface_asks_for_by_name_is_in_the_table() {
        // (`index` gives the first icon for a name it does not know: a
        // name mistyped would be drawn as a ×)
        let has = |name: &str| ICONS.iter().any(|i| i.name == name);
        // the names in the sources, where one is given to these as written
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut asked = 0;
        for file in std::fs::read_dir(dir).unwrap() {
            // (a module's own directory is not a source)
            let path = file.unwrap().path();
            if path.is_dir() {
                continue;
            }
            let text = std::fs::read_to_string(path).unwrap();
            for call in ["icons::glyph(\"", "icons::element(\"", "icon_index(\"", "icons::index(\"", "icons::icon(\""] {
                for (at, _) in text.match_indices(call) {
                    let name = text[at + call.len()..].split('"').next().unwrap();
                    assert!(has(name), "{name}");
                    asked += 1;
                }
            }
        }
        assert!(asked > 20, "{asked}");
        // and those that come by way of a table of their own: a window's
        // kind, a status's state, a picker's row, a command's origin
        use crate::card::Kind;
        for k in [Kind::Text, Kind::Dir, Kind::Term, Kind::Errors, Kind::Page, Kind::Agent, Kind::Media, Kind::Output] {
            assert!(has(k.icon()) && has(k.icon_modified()), "{}", k.icon());
        }
        for name in ["go", "plus", "check", "return", "gear", "recent", "bolt", "file", "status:working", "status:done", "status:hand", "status:question", "status:lock", "status:error", CHEVRON, CHEVRON_LEFT, CHEVRON_DOWN, HERE, COPIED, OPEN_OUT] {
            assert!(has(name), "{name}");
        }
    }

    #[test]
    fn an_outline_is_hollow_and_a_filled_icon_is_solid() {
        // Pierre's outlines are filled paths with their insides cut out
        // (some by winding, some by even-odd): the rasteriser must leave
        // them bare, or every icon is a blot
        for (name, x, y) in [("kind:dir", 8., 10.), ("kind:text", 4., 12.), ("kind:term", 11., 5.), ("kind:output", 12., 5.), ("status:done", 4., 5.), ("file", 8., 10.), (DEL_TO_PAGE, 6., 12.), ("Snarf", 9., 6.)] {
            let at = inked(ICONS[index(name)].big.svg, 2.);
            assert_eq!(at(x, y), 0, "{name}: bare inside at 16");
        }
        for (name, x, y) in [("kind:dir", 6., 7.5), ("kind:text", 3., 9.), ("file", 6., 8.), ("status:lock", 6., 8.)] {
            let at = inked(ICONS[index(name)].small.svg, 2.);
            assert_eq!(at(x, y), 0, "{name}: bare inside at 12");
        }
        // the session's directory's mark: a folder in outline, bare
        // inside, its line on its left edge and along its foot
        let here = &ICONS[index(HERE)];
        assert_eq!((inked(here.big.svg, 2.)(8., 10.), inked(here.small.svg, 2.)(6., 7.5)), (0, 0));
        assert!(inked(here.small.svg, 2.)(0.6, 6.) > 200 && inked(here.small.svg, 2.)(6., 10.2) > 200);
        // a modified window's kind, in the sidebar: its outline's drawing
        // made solid -- inked where the outline is bare
        for (name, x, y) in [("kind:text", 4., 12.), ("kind:term", 11., 5.)] {
            let solid = &ICONS[index(&format!("{name}/fill"))];
            assert_eq!(inked(solid.big.svg, 2.)(x, y), 255, "{name}: solid at 16");
        }
        // and no other icon is filled
        assert!(ICONS.iter().filter(|i| i.small.key.contains("/fill-")).all(|i| i.name.ends_with("/fill")));
        // a line of the 12 is a point wide: a row of whole pixels at 1x,
        // the X's arms aside (the folder's top edge, from 1 to 2)
        let at = inked(ICONS[index("kind:dir")].small.svg, 1.);
        assert_eq!((at(8., 0.), at(8., 2.), at(8., 3.5)), (0, 255, 0));
    }

    #[test]
    fn apexs_own_drawings_are_turned_and_mirrored_as_they_say() {
        // the chevron points right: ink at its right middle, none at its left
        let at = inked(icon(CHEVRON, 12.), 2.);
        assert!(at(7.5, 6.) > 100 && at(4., 6.) == 0 && at(4.5, 3.) > 100);
        // and the other left
        let at = inked(icon(CHEVRON_LEFT, 12.), 2.);
        assert!(at(4.5, 6.) > 100 && at(8., 6.) == 0 && at(7.5, 3.) > 100);
        // Undo's head is at its left, Redo's at its right
        let (undo, redo) = (inked(icon("Undo", 16.), 2.), inked(icon("Redo", 16.), 2.));
        assert!(undo(3., 6.5) > 200 && undo(13., 6.5) == 0);
        assert!(redo(12.5, 6.5) > 200 && redo(3., 5.5) == 0);
        // three dots, apart
        let dots = inked(icon("status:working", 12.), 2.);
        assert!(dots(3.5, 6.) > 200 && dots(6., 6.) > 200 && dots(8.5, 6.) > 200 && dots(4.75, 6.) == 0);
    }
}
