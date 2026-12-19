//! The font sets (Settings ▸ Fonts), one choice for what text windows
//! and tags are set in, what mono windows and terminals are, what the
//! sidebar, sheets and menus are, and what pages from buffers
//! (previews, apex diff) are -- their prose, what a preview or an agent's
//! conversation reads in, a font of its own (`prose`): Apex Serif in
//! Apex, Lucida Bright in Humanist (Apex Serif where that is not
//! installed), the text's in System.
//!
//! - Apex: Apex Sans and Apex Serif, faces of apex's own -- Go's sans
//!   given open widths, and Go Mono's slab letters made a text face of
//!   the same heights and stems -- and Apex Mono, Go Mono without its
//!   serifs (all `exp/type`), bundled.
//! - System: SF Pro, with its high legibility set and tabular figures,
//!   and SF Mono -- Terminal's own copy, which is the whole family, at
//!   its Medium weight, since the Regular draws thin at 12.
//! - Humanist: Lucida Grande and Menlo, what Apex was before it had a
//!   face of its own.
//! - Holm: Holm Sans, Holm Serif and Holm Mono, a second family made from
//!   the Go fonts (`exp/holm`; `mac/build-app.sh` builds it), bundled: Go's
//!   letters with strokes after Ideal Sans -- less contrast, flared ends,
//!   drawn points and brackets -- a mono without slabs, and a slab serif
//!   with a cursive italic for the prose.
//!
//! Apex Mono's italics are plain, the roman leaning but for a few
//! letters. They have a second way, a hand's, with a pen's turns on their
//! stems and cursive letters (the face's stylistic set 2); Apex Serif's
//! italics have the same cursive letters as their second set. Settings ▸
//! Fonts has the one switch for both (`cursive`), off at first.
//!
//! A set keeps the word it is saved by when what is in it changes: who
//! chose Apex has Apex.
//!
//! The bundled faces go to gpui at launch (`install`) and to pages by
//! `@font-face` from `apexfile://localhost/.apex-font/FILE`, which the
//! page's own scheme handler answers from these bytes (`serve`), so a
//! page, whose web view is another process, has them too.

use std::sync::atomic::{AtomicBool, AtomicI8, AtomicU8, Ordering};

use gpui::{px, App, FontWeight, Pixels};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Set {
    /// Apex's own (`classic`, its word as it was).
    Apex,
    System,
    /// Lucida Grande and Menlo (`lucida`, its word as it was).
    Humanist,
    /// Holm Sans, Serif and Mono (`exp/holm`).
    Holm,
}

pub const ALL: [Set; 4] = [Set::Apex, Set::System, Set::Humanist, Set::Holm];

/// The font set until one is chosen: Apex's (its place in `ALL`), and
/// what one chosen before, and gone since, comes back as.
const DEFAULT_SET: u8 = 0;

impl Set {
    pub fn title(self) -> &'static str {
        match self {
            Set::Apex => "Apex",
            Set::System => "System",
            Set::Humanist => "Humanist",
            Set::Holm => "Holm",
        }
    }
    fn word(self) -> &'static str {
        match self {
            Set::Apex => "classic",
            Set::System => "system",
            Set::Humanist => "lucida",
            Set::Holm => "holm",
        }
    }
}

static SET: AtomicU8 = AtomicU8::new(DEFAULT_SET);

pub fn current() -> Set {
    ALL[SET.load(Ordering::Relaxed) as usize % ALL.len()]
}

/// Chosen: kept in the `fonts` state file, beside the theme's.
pub fn set(s: Set) {
    SET.store(ALL.iter().position(|x| *x == s).map_or(DEFAULT_SET, |i| i as u8), Ordering::Relaxed);
    let p = crate::shell::state_file().with_file_name("fonts");
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(p, format!("{}\n", s.word()));
}

/// Settings ▸ Fonts: Apex Mono's italics with their cursive letters (off
/// at first: the plain ones are the face's own). Kept in the `cursive`
/// state file.
static CURSIVE: AtomicBool = AtomicBool::new(false);

pub fn cursive() -> bool {
    CURSIVE.load(Ordering::Relaxed)
}

pub fn set_cursive(on: bool) {
    CURSIVE.store(on, Ordering::Relaxed);
    let p = crate::shell::state_file().with_file_name("cursive");
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(p, if on { "on\n" } else { "off\n" });
}

/// Settings ▸ Fonts: `'` drawn as a curved apostrophe, ’, and `` ` ``
/// as a curved opening quote, ‘ -- each for the asking, and off at
/// first. Acme draws both so: Plan 9's fonts had the two as an opening
/// and a closing quote, and plan9port's font server gives a Mac's
/// fonts the same (`mapUnicode`). The apostrophe is the one wanted in
/// most text; the grave's is for text written ``so''. Only drawn so:
/// the text has the characters it had (`text_element::quotes_for`).
/// Kept in the `curlyapostrophe` and `curlygrave` state files.
static CURLY_APOSTROPHE: AtomicBool = AtomicBool::new(false);
static CURLY_GRAVE: AtomicBool = AtomicBool::new(false);

/// Are `'` and `` ` `` drawn curved, in that order.
pub fn curly_quotes() -> (bool, bool) {
    (CURLY_APOSTROPHE.load(Ordering::Relaxed), CURLY_GRAVE.load(Ordering::Relaxed))
}

pub fn set_curly_apostrophe(on: bool) {
    CURLY_APOSTROPHE.store(on, Ordering::Relaxed);
    keep("curlyapostrophe", on);
}

pub fn set_curly_grave(on: bool) {
    CURLY_GRAVE.store(on, Ordering::Relaxed);
    keep("curlygrave", on);
}

fn keep(name: &str, on: bool) {
    let p = crate::shell::state_file().with_file_name(name);
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(p, if on { "on\n" } else { "off\n" });
}

/// What every Apex face is asked for: its `calt`, which is the colon
/// between two figures raised to the middle of their height (a time's,
/// `19:03:47`; `exp/type/build.py`'s `raised`), and the x of `0x1F`
/// with it, and the dashes and brackets among capitals raised to the
/// middle of theirs (`UTF-8`, `(HOME)`, and an at sign beside one,
/// `USER@HOST`; its `capped`). A glyph for a glyph, so
/// nothing is joined, and where each character is is still known (what
/// `text_element`'s `unjoined` turns `calt` off for).
const FIGURED: &[(&str, u32)] = &[("calt", 1)];
/// And with the cursive letters, a face's `ss02`.
const FIGURED_CURSIVE: &[(&str, u32)] = &[("calt", 1), ("ss02", 1)];

/// The mono's features in set `s`: Apex Mono's own (`FIGURED`), and its
/// cursive letters, its `ss02`, where they are asked for
/// (`exp/type/script.py`). Holm Mono has Apex's `calt`, made of its own
/// glyphs, and no cursive letters; no other mono has either.
pub fn mono_features(s: Set, cursive: bool) -> &'static [(&'static str, u32)] {
    match (s, cursive) {
        (Set::Apex, true) => FIGURED_CURSIVE,
        (Set::Apex, false) | (Set::Holm, _) => FIGURED,
        _ => &[],
    }
}

/// The prose's features in set `s`: Apex Serif's own where the prose is
/// Apex Serif, and its cursive letters where they are asked for -- the
/// mono's switch is its too.
pub fn prose_features(s: Set, cursive: bool) -> &'static [(&'static str, u32)] {
    match (prose(s), cursive) {
        (p, true) if p == SERIF => FIGURED_CURSIVE,
        // (Holm Serif has the `calt`, and no cursive letters to switch)
        (p, _) if p == SERIF || p == HOLM_SERIF => FIGURED,
        _ => &[],
    }
}

/// Features as a page's `font-feature-settings` has them.
fn features_css(features: &[(&str, u32)]) -> String {
    if features.is_empty() {
        return "normal".into();
    }
    features.iter().map(|(tag, v)| format!("\"{tag}\" {v}")).collect::<Vec<_>>().join(", ")
}

/// The choice of last time, and the size.
pub fn load() {
    let word = std::fs::read_to_string(crate::shell::state_file().with_file_name("fonts")).unwrap_or_default();
    if let Some(i) = ALL.iter().position(|s| s.word() == word.trim()) {
        SET.store(i as u8, Ordering::Relaxed);
    }
    let cursive = std::fs::read_to_string(crate::shell::state_file().with_file_name("cursive")).map(|s| s.trim() == "on").unwrap_or(false);
    CURSIVE.store(cursive, Ordering::Relaxed);
    let on = |name: &str| std::fs::read_to_string(crate::shell::state_file().with_file_name(name)).map(|s| s.trim() == "on").unwrap_or(false);
    CURLY_APOSTROPHE.store(on("curlyapostrophe"), Ordering::Relaxed);
    CURLY_GRAVE.store(on("curlygrave"), Ordering::Relaxed);
    let step = std::fs::read_to_string(crate::shell::state_file().with_file_name("fontsize")).unwrap_or_default();
    STEP.store(step.trim().parse::<i8>().unwrap_or(0).clamp(MIN_STEP, MAX_STEP), Ordering::Relaxed);
}

/// `--fontsize N`: the step for this launch, clamped like any other;
/// not written back to the state file, so the flag is not sticky.
pub fn set_step(step: i8) {
    STEP.store(step.clamp(MIN_STEP, MAX_STEP), Ordering::Relaxed);
}

/// ⌘+ and ⌘−: the text a pixel bigger or smaller a step, the mono faces
/// in proportion; ⌘0 back to the set's own. Kept in the `fontsize`
/// state file.
static STEP: AtomicI8 = AtomicI8::new(0);
const MIN_STEP: i8 = -5;
const MAX_STEP: i8 = 14;

/// A step bigger (1), smaller (-1), or back to the set's size (0).
/// Whether that changed anything.
pub fn resize(by: i8) -> bool {
    let was = STEP.load(Ordering::Relaxed);
    let now = if by == 0 { 0 } else { (was + by).clamp(MIN_STEP, MAX_STEP) };
    if now == was {
        return false;
    }
    STEP.store(now, Ordering::Relaxed);
    let _ = std::fs::write(crate::shell::state_file().with_file_name("fontsize"), format!("{now}\n"));
    true
}

/// A face's size and line height scaled as the text's is: the text's
/// size up or down by the step, the rest by the same ratio; line
/// heights whole pixels (acme's tiling counts in them), sizes to the
/// half pixel.
fn sized(mut s: Spec, text_size: f32) -> Spec {
    let step = STEP.load(Ordering::Relaxed);
    if step == 0 {
        return s;
    }
    let k = (text_size + step as f32).max(6.) / text_size;
    s.size = px((f32::from(s.size) * k * 2.).round() / 2.);
    s.line_height = px((f32::from(s.line_height) * k).round());
    s
}

/// A face as the text is set in it: the family, its size and line
/// height (whole pixels: acme's tiling counts in them), its weight, and
/// the OpenType features it takes beyond apex's own (no letters joined,
/// a slashed zero).
pub struct Spec {
    pub family: &'static str,
    pub size: Pixels,
    pub line_height: Pixels,
    pub weight: FontWeight,
    pub features: &'static [(&'static str, u32)],
}

/// SF Pro as an editor sets it for code: high legibility (an I with
/// bars, an l with a tail, a 1 with a flag) and tabular figures.
const LEGIBLE: &[(&str, u32)] = &[("ss06", 1), ("tnum", 1)];

/// Terminal's SF Mono was found and loaded (`install`).
static SF_MONO: AtomicBool = AtomicBool::new(false);
/// The system's own copy of it, `.SF NS Mono`, was, where Terminal's is not.
static SF_NS_MONO: AtomicBool = AtomicBool::new(false);
/// Lucida Bright is installed (`install` looks): Humanist's prose,
/// System's, Lucida Grande's serif -- its x-height and widths the same, so
/// at the same 13.
const LUCIDA_BRIGHT: &str = "Lucida Bright";
static BRIGHT: AtomicBool = AtomicBool::new(false);

/// Apex Sans, as it names itself: Lucida Grande's heights, weight and set
/// width (its authors' Go is what it is made from), so at the same 13/17.
const SANS: &str = "Apex Sans";

/// Apex Serif, what Apex's prose is in: Apex Sans's heights and stems, so
/// at its size, and its points and figures.
const SERIF: &str = "Apex Serif";

/// Apex Mono, what Apex's mono windows and terminals are in: Apex Sans's
/// heights and stems in a cell that at 13 is Menlo's at 12, so the mono is
/// as large as the text beside it and a line holds what it did.
const MONO: &str = "Apex Mono";

/// Holm's faces, as they name themselves. Each has the advances, room and
/// line of Apex's face of its kind (`exp/holm/build.py`'s `fit_metrics`),
/// which are Lucida Grande's: so at Apex's sizes, and a line as long.
const HOLM_SANS: &str = "Holm Sans";
const HOLM_SERIF: &str = "Holm Serif";
const HOLM_MONO: &str = "Holm Mono";

/// What `family` is to draw a character from that it has not, before the
/// symbols font: Apex Mono has what Go Mono had and the boxes, Menlo a
/// good deal more (a check mark, a command key).
pub fn behind(family: &str) -> Option<&'static str> {
    (family == MONO || family == HOLM_MONO).then_some("Menlo")
}

/// What text windows and tags are set in.
pub fn text() -> Spec {
    let s = text_as_set();
    let size = f32::from(s.size);
    sized(s, size)
}

fn text_as_set() -> Spec {
    match current() {
        Set::System => Spec { family: ".SystemUIFont", size: px(14.), line_height: px(20.), weight: FontWeight::NORMAL, features: LEGIBLE },
        Set::Humanist => Spec { family: "Lucida Grande", size: px(13.), line_height: px(17.), weight: FontWeight::NORMAL, features: &[] },
        Set::Apex => Spec { family: SANS, size: px(13.), line_height: px(17.), weight: FontWeight::NORMAL, features: FIGURED },
        Set::Holm => Spec { family: HOLM_SANS, size: px(13.), line_height: px(17.), weight: FontWeight::NORMAL, features: FIGURED },
    }
}

/// The weight to ask for to get `w`: what it is (a set whose faces said
/// their weights otherwise, H&Co's, is gone).
pub fn weight(w: FontWeight) -> FontWeight {
    w
}

/// What mono windows and terminals are set in.
pub fn mono() -> Spec {
    sized(mono_as_set(), f32::from(text_as_set().size))
}

/// The mono before ⌘+ and ⌘−: what is drawn at one size (a toast).
pub fn mono_as_set() -> Spec {
    match current() {
        Set::System => {
            let family = if SF_MONO.load(Ordering::Relaxed) {
                "SF Mono"
            } else if SF_NS_MONO.load(Ordering::Relaxed) {
                ".SF NS Mono"
            } else {
                "Menlo"
            };
            Spec { family, size: px(12.), line_height: px(16.), weight: FontWeight::MEDIUM, features: &[] }
        }
        // (the text's size, where the others' is a pixel under)
        Set::Apex => Spec { family: MONO, size: px(13.), line_height: px(16.), weight: FontWeight::NORMAL, features: mono_features(Set::Apex, cursive()) },
        Set::Humanist => Spec { family: "Menlo", size: px(12.), line_height: px(16.), weight: FontWeight::NORMAL, features: &[] },
        // (Apex Mono's cell, so its size: the text's)
        Set::Holm => Spec { family: HOLM_MONO, size: px(13.), line_height: px(16.), weight: FontWeight::NORMAL, features: mono_features(Set::Holm, false) },
    }
}

/// Set `s`'s text and mono families, whichever is chosen: what Settings
/// names each set in.
pub fn families(s: Set) -> (String, String) {
    match s {
        Set::Apex => (SANS.into(), MONO.into()),
        Set::System => {
            let mono = if SF_MONO.load(Ordering::Relaxed) {
                "SF Mono"
            } else if SF_NS_MONO.load(Ordering::Relaxed) {
                ".SF NS Mono"
            } else {
                "Menlo"
            };
            (".SystemUIFont".into(), mono.into())
        }
        Set::Humanist => ("Lucida Grande".into(), "Menlo".into()),
        Set::Holm => (HOLM_SANS.into(), HOLM_MONO.into()),
    }
}

/// Set `s`'s prose: what a page's running text is set in (a preview's,
/// an agent's conversation): Apex Serif; in Humanist Lucida Bright, where
/// installed; in System the text's own.
pub fn prose(s: Set) -> String {
    match s {
        Set::Humanist if BRIGHT.load(Ordering::Relaxed) => LUCIDA_BRIGHT.into(),
        Set::Apex | Set::Humanist => SERIF.into(),
        Set::Holm => HOLM_SERIF.into(),
        _ => families(s).0,
    }
}

/// What the sidebar, sheets and menus are set in.
pub fn ui() -> &'static str {
    match current() {
        Set::System => ".AppleSystemUIFont",
        Set::Apex => SANS,
        Set::Humanist => "Lucida Grande",
        Set::Holm => HOLM_SANS,
    }
}

/// A bundled face: the file a page asks for, its bytes, and how a page
/// names it (`@font-face`).
pub struct Face {
    pub file: &'static str,
    pub bytes: &'static [u8],
    pub family: &'static str,
    pub weight: u16,
    pub italic: bool,
}

macro_rules! face {
    ($file:literal, $family:expr, $weight:literal, $italic:literal) => {
        Face { file: $file, bytes: include_bytes!(concat!("../assets/fonts/apex/", $file)), family: $family, weight: $weight, italic: $italic }
    };
}

pub const FACES: &[Face] = &[
    face!("ApexSans-Regular.ttf", SANS, 400, false),
    face!("ApexSans-Bold.ttf", SANS, 700, false),
    face!("ApexSans-Italic.ttf", SANS, 400, true),
    face!("ApexSans-BoldItalic.ttf", SANS, 700, true),
    face!("ApexSerif-Regular.ttf", SERIF, 400, false),
    face!("ApexSerif-Bold.ttf", SERIF, 700, false),
    face!("ApexSerif-Italic.ttf", SERIF, 400, true),
    face!("ApexSerif-BoldItalic.ttf", SERIF, 700, true),
    face!("ApexMono-Regular.ttf", MONO, 400, false),
    face!("ApexMono-Bold.ttf", MONO, 700, false),
    face!("ApexMono-Italic.ttf", MONO, 400, true),
    face!("ApexMono-BoldItalic.ttf", MONO, 700, true),
];

macro_rules! holm {
    ($file:literal, $family:expr, $weight:literal, $italic:literal) => {
        Face { file: $file, bytes: include_bytes!(concat!("../assets/fonts/holm/", $file)), family: $family, weight: $weight, italic: $italic }
    };
}

/// Holm's faces (`exp/holm/build.py`), bundled as Apex's are.
pub const HOLM_FACES: &[Face] = &[
    holm!("HolmSans-Regular.ttf", HOLM_SANS, 400, false),
    holm!("HolmSans-Bold.ttf", HOLM_SANS, 700, false),
    holm!("HolmSans-Italic.ttf", HOLM_SANS, 400, true),
    holm!("HolmSans-BoldItalic.ttf", HOLM_SANS, 700, true),
    holm!("HolmSans-Medium.ttf", HOLM_SANS, 500, false),
    holm!("HolmSans-MediumItalic.ttf", HOLM_SANS, 500, true),
    holm!("HolmSerif-Regular.ttf", HOLM_SERIF, 400, false),
    holm!("HolmSerif-Bold.ttf", HOLM_SERIF, 700, false),
    holm!("HolmSerif-Italic.ttf", HOLM_SERIF, 400, true),
    holm!("HolmSerif-BoldItalic.ttf", HOLM_SERIF, 700, true),
    holm!("HolmMono-Regular.ttf", HOLM_MONO, 400, false),
    holm!("HolmMono-Bold.ttf", HOLM_MONO, 700, false),
    holm!("HolmMono-Italic.ttf", HOLM_MONO, 400, true),
    holm!("HolmMono-BoldItalic.ttf", HOLM_MONO, 700, true),
];

/// Every bundled face: Apex's, then Holm's.
fn bundled() -> impl Iterator<Item = &'static Face> {
    FACES.iter().chain(HOLM_FACES)
}

/// The bundled faces to gpui, and SF Mono: Terminal's copy, the whole
/// family (not a font the system lets be named, nor one to bundle),
/// else the system's `.SF NS Mono`.
pub fn install(cx: &mut App) {
    let bundled: Vec<_> = bundled().map(|f| std::borrow::Cow::Borrowed(f.bytes)).collect();
    if !bundled.is_empty() {
        if let Err(e) = cx.text_system().add_fonts(bundled) {
            eprintln!("apex-ui: the bundled fonts: {e}");
        }
    }
    let dir = std::path::Path::new("/System/Applications/Utilities/Terminal.app/Contents/Resources/Fonts");
    let terminal: Vec<std::borrow::Cow<'static, [u8]>> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("SF-Mono-"))
        .filter_map(|e| std::fs::read(e.path()).ok())
        .map(std::borrow::Cow::Owned)
        .collect();
    if cx.text_system().all_font_names().iter().any(|n| n.as_str() == LUCIDA_BRIGHT) {
        BRIGHT.store(true, Ordering::Relaxed);
    }
    if !terminal.is_empty() && cx.text_system().add_fonts(terminal).is_ok() {
        SF_MONO.store(true, Ordering::Relaxed);
    } else if let Ok(bytes) = std::fs::read("/System/Library/Fonts/SFNSMono.ttf") {
        if cx.text_system().add_fonts(vec![std::borrow::Cow::Owned(bytes)]).is_ok() {
            SF_NS_MONO.store(true, Ordering::Relaxed);
        }
    }
}

/// The path a page asks for a bundled face at, under its own scheme.
pub const PAGE_PATH: &str = "/.apex-font/";

/// A bundled face by the file a page asks for.
pub fn serve(path: &str) -> Option<(&'static [u8], &'static str)> {
    let file = path.strip_prefix(PAGE_PATH)?;
    let f = bundled().find(|f| f.file == file)?;
    Some((f.bytes, if file.ends_with(".otf") { "font/otf" } else { "font/ttf" }))
}

/// For pages: the bundled faces as `@font-face`s (a page loads only
/// those it uses), and the set's families and features as variables --
/// `--apex-font`, `--apex-mono`, `--apex-font-features`,
/// `--apex-mono-features` -- which a page's stylesheet sets itself in,
/// and the mono's size, `--apex-mono-size`;
/// and its prose's, for a page's running text (apex's Markdown):
/// `--apex-prose`, `--apex-prose-features`.
pub fn page_css() -> String {
    let mut css = String::new();
    for f in bundled() {
        css.push_str(&format!(
            "@font-face{{font-family:\"{}\";src:url(\"apexfile://localhost{}{}\");font-weight:{};font-style:{}}}",
            f.family,
            PAGE_PATH,
            f.file,
            f.weight,
            if f.italic { "italic" } else { "normal" }
        ));
    }
    let (sans, mono, sans_features, mono_features) = match current() {
        Set::System => ("-apple-system, BlinkMacSystemFont, sans-serif", "ui-monospace, \"SF Mono\", Menlo, monospace", "\"ss06\", \"tnum\"", "\"zero\""),
        Set::Humanist => ("\"Lucida Grande\", \"Lucida Sans Unicode\", sans-serif", "Menlo, monospace", "normal", "normal"),
        // (said, not left to a page's own: one that turns ligatures off
        // turns `calt` off with them)
        Set::Apex => ("\"Apex Sans\", \"Lucida Grande\", sans-serif", "\"Apex Mono\", Menlo, monospace", "\"calt\" 1", "\"calt\" 1"),
        Set::Holm => ("\"Holm Sans\", \"Lucida Grande\", sans-serif", "\"Holm Mono\", Menlo, monospace", "\"calt\" 1", "\"calt\" 1"),
    };
    // the prose: a serif of the text's heights
    let (prose, prose_features) = match current() {
        Set::Humanist => ("\"Lucida Bright\", \"Apex Serif\", serif", "normal"),
        Set::Apex => ("\"Apex Serif\", serif", "normal"),
        Set::Holm => ("\"Holm Serif\", serif", "normal"),
        Set::System => (sans, sans_features),
    };
    // (the Apex faces' own, and the cursive letters, the mono's and the
    // serif's, where the set has them and they are on)
    let asked = self::mono_features(current(), cursive());
    let mono_features = if asked.is_empty() { mono_features.to_string() } else { features_css(asked) };
    let asked = self::prose_features(current(), cursive());
    let prose_features = if asked.is_empty() { prose_features.to_string() } else { features_css(asked) };
    let mono_size = f32::from(mono_as_set().size);
    css.push_str(&format!(":root{{--apex-font:{sans};--apex-mono:{mono};--apex-font-features:{sans_features};--apex-mono-features:{mono_features};--apex-mono-size:{mono_size}px;--apex-prose:{prose};--apex-prose-features:{prose_features}}}"));
    css
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_set_is_apex() {
        assert_eq!(ALL[DEFAULT_SET as usize], Set::Apex);
        assert_eq!(Set::Apex.title(), "Apex");
        assert_eq!(current(), Set::Apex, "until one is chosen");
    }

    #[test]
    fn a_set_keeps_the_word_it_is_saved_by() {
        let words: Vec<_> = ALL.iter().map(|s| (s.title(), s.word())).collect();
        assert_eq!(words, [("Apex", "classic"), ("System", "system"), ("Humanist", "lucida"), ("Holm", "holm")]);
    }

    #[test]
    fn every_face_a_page_asks_for_is_served_and_named() {
        for f in bundled() {
            let (bytes, mime) = serve(&format!("{PAGE_PATH}{}", f.file)).expect(f.file);
            assert!(bytes.len() > 10_000, "{}", f.file);
            assert!(mime.starts_with("font/"));
        }
        assert!(serve("/.apex-font/nothing.ttf").is_none());
        assert!(serve("/etc/passwd").is_none(), "only the bundled faces, nothing else by that path");
        let css = page_css();
        assert!(css.contains("--apex-mono:"));
    }

    #[test]
    fn apexs_faces_come_with_apex() {
        assert_eq!(families(Set::Apex).0, SANS);
        assert_eq!(families(Set::Apex).1, MONO);
        assert_eq!(prose(Set::Apex), SERIF);
        for family in [SANS, SERIF, MONO] {
            let faces: Vec<_> = FACES.iter().filter(|f| f.family == family).map(|f| (f.weight, f.italic)).collect();
            assert_eq!(faces, [(400, false), (700, false), (400, true), (700, true)], "{family}");
        }
        // their square dots, which `build.py` keeps as a stylistic set
        assert!(FACES.iter().all(|f| f.bytes.windows(4).any(|w| w == b"ss01")));
        // and the cursive letters of the mono's italics and the serif's,
        // the second
        for f in FACES {
            assert_eq!(f.bytes.windows(4).any(|w| w == b"ss02"), f.family != SANS && f.italic, "{}", f.file);
        }
        let css = page_css();
        assert!(css.contains("@font-face{font-family:\"Apex Sans\";src:url(\"apexfile://localhost/.apex-font/ApexSans-Regular.ttf\")"), "{css}");
    }

    #[test]
    fn apexs_mono_is_the_texts_size_in_menlos_cell() {
        let (text, mono) = (text_as_set(), mono_as_set());
        assert_eq!((text.family, mono.family), (SANS, MONO));
        assert_eq!(text.size, mono.size);
        // a face's advance, of its `hmtx`'s first, in pixels at `size`
        let advance = |bytes: &[u8], size: f32| {
            let at = |i: usize| u32::from_be_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
            let tables = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
            let hmtx = (0..tables).map(|t| 12 + t * 16).find(|t| &bytes[*t..*t + 4] == b"hmtx").map(|t| at(t + 8)).unwrap();
            u16::from_be_bytes([bytes[hmtx], bytes[hmtx + 1]]) as f32 / 2048. * size
        };
        for f in FACES.iter().filter(|f| f.family == MONO) {
            let cell = advance(f.bytes, mono.size.into());
            assert!((cell - 1233. / 2048. * 12.).abs() < 0.005, "{}: {cell}", f.file);
        }
        assert!(page_css().contains("--apex-mono-size:13px"));
    }

    #[test]
    fn the_cursive_letters_are_apex_monos_second_set() {
        assert!(!cursive(), "off until asked for");
        assert_eq!(mono_as_set().features, [("calt", 1)]);
        assert!(page_css().contains("--apex-mono-features:\"calt\" 1;"));
        assert_eq!(mono_features(Set::Apex, true), [("calt", 1), ("ss02", 1)]);
        assert_eq!(features_css(mono_features(Set::Apex, true)), "\"calt\" 1, \"ss02\" 1");
        // no other mono has them
        for s in [Set::System, Set::Humanist] {
            assert!(mono_features(s, true).is_empty());
        }
        // (Holm's has the signs and not the letters)
        assert_eq!(mono_features(Set::Holm, true), [("calt", 1)]);
        assert_eq!(features_css(&[]), "normal");
        // the serif's are asked for with them, where it is the prose
        assert_eq!(prose_features(Set::Apex, false), [("calt", 1)]);
        assert_eq!(prose_features(Set::Apex, true), [("calt", 1), ("ss02", 1)]);
        assert!(prose_features(Set::System, true).is_empty());
        assert!(page_css().contains("--apex-prose-features:\"calt\" 1}"));
    }

    #[test]
    fn a_colon_between_figures_is_raised_in_every_apex_face() {
        // each face has the rule (its `calt`) and the glyph it puts there,
        // and each is asked for it: the text, the mono, the prose, a page
        for f in FACES {
            assert!(f.bytes.windows(4).any(|w| w == b"calt"), "{}", f.file);
            // (and the capitals' dashes and brackets, which are `case` too)
            assert!(f.bytes.windows(4).any(|w| w == b"case"), "{}", f.file);
        }
        assert_eq!(text_as_set().features, [("calt", 1)]);
        assert!(page_css().contains("--apex-font-features:\"calt\" 1;"));
        // no other set's faces are ours to say it of
        for s in [Set::System, Set::Humanist] {
            assert!(mono_features(s, false).is_empty());
        }
    }

    #[test]
    fn holms_faces_come_with_holm() {
        assert_eq!(families(Set::Holm), (HOLM_SANS.to_string(), HOLM_MONO.to_string()));
        assert_eq!(prose(Set::Holm), HOLM_SERIF);
        // Apex's contextual signs, of Holm's glyphs, in every face and asked
        // for; Apex Serif's cursive letters are not Holm Serif's
        assert_eq!(prose_features(Set::Holm, true), [("calt", 1)]);
        for f in HOLM_FACES {
            assert!(f.bytes.windows(4).any(|w| w == b"calt") && f.bytes.windows(4).any(|w| w == b"case"), "{}", f.file);
        }
        for family in [HOLM_SANS, HOLM_SERIF, HOLM_MONO] {
            let faces: Vec<_> = HOLM_FACES.iter().filter(|f| f.family == family && f.weight != 500).map(|f| (f.weight, f.italic)).collect();
            assert_eq!(faces, [(400, false), (700, false), (400, true), (700, true)], "{family}");
        }
        // the sans has a Medium as well (Go has one only for its sans)
        let medium: Vec<_> = HOLM_FACES.iter().filter(|f| f.weight == 500).map(|f| (f.family, f.italic)).collect();
        assert_eq!(medium, [(HOLM_SANS, false), (HOLM_SANS, true)]);
        // each file is the face it is listed as: it names its family, and
        // the sans and the serif are kerned (`kern.py`), the mono is not
        for f in HOLM_FACES {
            let name: Vec<u8> = f.family.encode_utf16().flat_map(|c| c.to_be_bytes()).collect();
            assert!(f.bytes.windows(name.len()).any(|w| w == name), "{}", f.file);
            assert_eq!(f.bytes.windows(4).any(|w| w == b"GPOS"), f.family != HOLM_MONO, "{}", f.file);
        }
        // and it is as wide as Apex's face of its kind, glyph for glyph: here
        // the first glyphs' advances, and the line's ascent
        let at = |bytes: &[u8], table: &[u8], i: usize| {
            let off = |i: usize| u32::from_be_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
            let tables = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
            let t = (0..tables).map(|t| 12 + t * 16).find(|t| &bytes[*t..*t + 4] == table).map(|t| off(t + 8)).unwrap();
            u16::from_be_bytes([bytes[t + i], bytes[t + i + 1]])
        };
        for (holm, apex) in HOLM_FACES.iter().filter(|f| f.weight != 500).zip(FACES) {
            assert_eq!((holm.weight, holm.italic), (apex.weight, apex.italic));
            // (a mono's table has the one advance, the cell)
            for glyph in 0..if holm.family == HOLM_MONO { 1 } else { 40 } {
                assert_eq!(at(holm.bytes, b"hmtx", glyph * 4), at(apex.bytes, b"hmtx", glyph * 4), "{} glyph {glyph}", holm.file);
            }
            assert_eq!(at(holm.bytes, b"hhea", 4), at(apex.bytes, b"hhea", 4), "{}", holm.file);
        }
        assert!(page_css().contains("@font-face{font-family:\"Holm Serif\";src:url(\"apexfile://localhost/.apex-font/HolmSerif-Italic.ttf\");font-weight:400;font-style:italic}"));
    }

    #[test]
    fn prose_is_a_serif_but_in_system() {
        // Lucida Bright not looked for (no `install` here)
        assert_eq!(prose(Set::Humanist), SERIF);
        assert_eq!(prose(Set::System), families(Set::System).0);
        let css = page_css();
        assert!(css.contains("--apex-prose:\"Apex Serif\", serif"), "{css}");
    }
}
