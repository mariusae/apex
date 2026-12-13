//! The font sets (Settings ▸ Fonts), one choice for what text windows
//! and tags are set in, what mono windows and terminals are, what the
//! sidebar, sheets and menus are, and what pages from buffers
//! (previews, apex diff) are -- their prose, what a preview or an agent's
//! conversation reads in, a font of its own (`prose`): Lucida Bright in
//! Apex and Humanist (Lucida Grande where it is not installed), the
//! text's in System.
//!
//! - Apex (what was Classic, and keeps its word): Lucida Grande and
//!   Menlo, apex's as it was.
//! - System: SF Pro, with its high legibility set and tabular figures,
//!   and SF Mono -- Terminal's own copy, which is the whole family, at
//!   its Medium weight, since the Regular draws thin at 12.
//! - Humanist (what was Lucida): Lucida Grande and Bigelow & Holmes's
//!   Lucida Grande Mono, its W1G cut -- offered only where that is
//!   installed; not to be bundled.
//! - Apex Sans: a face of apex's own, a first cut to live with -- the Go
//!   sans given open widths (`exp/type`), bundled -- and Menlo.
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
    Classic,
    System,
    /// Humanist (`lucida`, its word as it was).
    Lucida,
    /// Apex Sans, apex's own face.
    Sans,
}

pub const ALL: [Set; 4] = [Set::Classic, Set::System, Set::Lucida, Set::Sans];

/// The font set until one is chosen: Apex's (its place in `ALL`), and
/// what one chosen before, and gone since, comes back as.
const DEFAULT_SET: u8 = 0;

impl Set {
    pub fn title(self) -> &'static str {
        match self {
            Set::Classic => "Apex",
            Set::System => "System",
            Set::Lucida => "Humanist",
            Set::Sans => SANS,
        }
    }
    fn word(self) -> &'static str {
        match self {
            Set::Classic => "classic",
            Set::System => "system",
            Set::Lucida => "lucida",
            Set::Sans => "sans",
        }
    }
    /// Whether it can be had here: Humanist only with Lucida Grande
    /// Mono W1G installed (`install` looks).
    pub fn available(self) -> bool {
        match self {
            Set::Lucida => LUCIDA_MONO.get().is_some(),
            _ => true,
        }
    }
}

/// The sets offered here, in their order.
pub fn offered() -> Vec<Set> {
    ALL.into_iter().filter(|s| s.available()).collect()
}

static SET: AtomicU8 = AtomicU8::new(DEFAULT_SET);

pub fn current() -> Set {
    let s = ALL[SET.load(Ordering::Relaxed) as usize % ALL.len()];
    // Humanist chosen, and its mono not installed (since gone, or
    // another Mac): Apex's
    if INSTALLED.load(Ordering::Relaxed) && !s.available() {
        Set::Classic
    } else {
        s
    }
}

/// `install` has looked at what is installed.
static INSTALLED: AtomicBool = AtomicBool::new(false);

/// Chosen: kept in the `fonts` state file, beside the theme's.
pub fn set(s: Set) {
    SET.store(ALL.iter().position(|x| *x == s).map_or(DEFAULT_SET, |i| i as u8), Ordering::Relaxed);
    let p = crate::shell::state_file().with_file_name("fonts");
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(p, format!("{}\n", s.word()));
}

/// The choice of last time, and the size.
pub fn load() {
    let word = std::fs::read_to_string(crate::shell::state_file().with_file_name("fonts")).unwrap_or_default();
    if let Some(i) = ALL.iter().position(|s| s.word() == word.trim()) {
        SET.store(i as u8, Ordering::Relaxed);
    }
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
/// Lucida Grande Mono as it is installed, by the family name it gives
/// (`install` looks: its W1G cut, or another): the Lucida set's mono,
/// else Menlo.
static LUCIDA_MONO: std::sync::OnceLock<String> = std::sync::OnceLock::new();
/// Lucida Bright is installed (`install` looks): every set's prose but
/// System's, Lucida Grande's serif -- its x-height and widths the same, so
/// at the same 13.
const LUCIDA_BRIGHT: &str = "Lucida Bright";
static BRIGHT: AtomicBool = AtomicBool::new(false);

/// Apex Sans, as it names itself: Lucida Grande's heights and weight (its
/// authors' Go is what it is made from), so at the same 13/17.
const SANS: &str = "Apex Sans";

/// The characters Apex Sans draws for the mono as well, the chevrons
/// prompts are made of: they are a cell of Menlo's wide.
const MARKS: [char; 4] = ['❮', '❯', '❰', '❱'];

/// `runs` of `text` with `MARKS` in Apex Sans, whatever they are in, where
/// that is the set: a font is asked for what it has before any fallback
/// is, and Menlo has chevrons of its own.
pub fn marks(text: &str, runs: &mut Vec<gpui::TextRun>) {
    if current() == Set::Sans && text.contains(MARKS) {
        *runs = marked(text, std::mem::take(runs));
    }
}

fn marked(text: &str, runs: Vec<gpui::TextRun>) -> Vec<gpui::TextRun> {
    let mut out = Vec::with_capacity(runs.len() + 2);
    let mut at = 0;
    for run in runs {
        let end = at + run.len;
        let mut from = at;
        for (i, c) in text[at..end].match_indices(MARKS) {
            let (a, b) = (at + i, at + i + c.len());
            if a > from {
                out.push(gpui::TextRun { len: a - from, ..run.clone() });
            }
            out.push(gpui::TextRun { len: b - a, font: gpui::Font { family: SANS.into(), ..run.font.clone() }, ..run.clone() });
            from = b;
        }
        if end > from || run.len == 0 {
            out.push(gpui::TextRun { len: end - from, ..run });
        }
        at = end;
    }
    out
}

/// Humanist's mono as it is here: Lucida Grande Mono, else Menlo.
fn humanist_mono() -> &'static str {
    LUCIDA_MONO.get().map(String::as_str).unwrap_or("Menlo")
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
        Set::Classic | Set::Lucida => Spec { family: "Lucida Grande", size: px(13.), line_height: px(17.), weight: FontWeight::NORMAL, features: &[] },
        Set::Sans => Spec { family: SANS, size: px(13.), line_height: px(17.), weight: FontWeight::NORMAL, features: &[] },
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

fn mono_as_set() -> Spec {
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
        Set::Classic | Set::Sans => Spec { family: "Menlo", size: px(12.), line_height: px(16.), weight: FontWeight::NORMAL, features: &[] },
        Set::Lucida => Spec { family: humanist_mono(), size: px(12.), line_height: px(16.), weight: FontWeight::NORMAL, features: &[] },
    }
}

/// Set `s`'s text and mono families, whichever is chosen: what Settings
/// names each set in.
pub fn families(s: Set) -> (String, String) {
    match s {
        Set::Classic => ("Lucida Grande".into(), "Menlo".into()),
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
        Set::Lucida => ("Lucida Grande".into(), humanist_mono().into()),
        Set::Sans => (SANS.into(), "Menlo".into()),
    }
}

/// Set `s`'s prose: what a page's running text is set in (a preview's,
/// an agent's conversation). Lucida Bright, but in System, where
/// installed; else the text's own.
pub fn prose(s: Set) -> String {
    match s {
        Set::Classic | Set::Lucida | Set::Sans if BRIGHT.load(Ordering::Relaxed) => LUCIDA_BRIGHT.into(),
        _ => families(s).0,
    }
}

/// What the sidebar, sheets and menus are set in.
pub fn ui() -> &'static str {
    match current() {
        Set::System => ".AppleSystemUIFont",
        Set::Classic | Set::Lucida => "Lucida Grande",
        Set::Sans => SANS,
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
    ($file:literal, $weight:literal, $italic:literal) => {
        Face { file: $file, bytes: include_bytes!(concat!("../assets/fonts/apex/", $file)), family: SANS, weight: $weight, italic: $italic }
    };
}

pub const FACES: &[Face] = &[
    face!("ApexSans-Regular.ttf", 400, false),
    face!("ApexSans-Bold.ttf", 700, false),
    face!("ApexSans-Italic.ttf", 400, true),
    face!("ApexSans-BoldItalic.ttf", 700, true),
];

/// The bundled faces to gpui, and SF Mono: Terminal's copy, the whole
/// family (not a font the system lets be named, nor one to bundle),
/// else the system's `.SF NS Mono`.
pub fn install(cx: &mut App) {
    let bundled: Vec<_> = FACES.iter().map(|f| std::borrow::Cow::Borrowed(f.bytes)).collect();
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
    // Lucida Grande Mono W1G: Humanist's mono, and whether Humanist is
    // offered at all
    let names = cx.text_system().all_font_names();
    if let Some(name) = names.iter().find(|n| n.as_str() == "Lucida Grande Mono W1G") {
        let _ = LUCIDA_MONO.set(name.clone());
    }
    if names.iter().any(|n| n.as_str() == LUCIDA_BRIGHT) {
        BRIGHT.store(true, Ordering::Relaxed);
    }
    INSTALLED.store(true, Ordering::Relaxed);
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
    let f = FACES.iter().find(|f| f.file == file)?;
    Some((f.bytes, if file.ends_with(".otf") { "font/otf" } else { "font/ttf" }))
}

/// For pages: the bundled faces as `@font-face`s (a page loads only
/// those it uses), and the set's families and features as variables --
/// `--apex-font`, `--apex-mono`, `--apex-font-features`,
/// `--apex-mono-features` -- which a page's stylesheet sets itself in;
/// and its prose's, for a page's running text (apex's Markdown):
/// `--apex-prose`, `--apex-prose-features`.
pub fn page_css() -> String {
    let mut css = String::new();
    for f in FACES {
        css.push_str(&format!(
            "@font-face{{font-family:\"{}\";src:url(\"apexfile://localhost{}{}\");font-weight:{};font-style:{}}}",
            f.family,
            PAGE_PATH,
            f.file,
            f.weight,
            if f.italic { "italic" } else { "normal" }
        ));
    }
    // Apex Sans as a page's mono has it: for `MARKS` alone, before Menlo
    for f in FACES.iter().filter(|f| f.family == SANS) {
        css.push_str(&format!(
            "@font-face{{font-family:\"Apex Marks\";src:url(\"apexfile://localhost{}{}\");font-weight:{};font-style:{};unicode-range:U+276E-2771}}",
            PAGE_PATH,
            f.file,
            f.weight,
            if f.italic { "italic" } else { "normal" }
        ));
    }
    let (sans, mono, sans_features, mono_features) = match current() {
        Set::System => ("-apple-system, BlinkMacSystemFont, sans-serif", "ui-monospace, \"SF Mono\", Menlo, monospace", "\"ss06\", \"tnum\"", "\"zero\""),
        Set::Classic => ("\"Lucida Grande\", \"Lucida Sans Unicode\", sans-serif", "Menlo, monospace", "normal", "normal"),
        Set::Lucida => ("\"Lucida Grande\", \"Lucida Sans Unicode\", sans-serif", "\"Lucida Grande Mono W1G\", Menlo, monospace", "normal", "normal"),
        Set::Sans => ("\"Apex Sans\", \"Lucida Grande\", sans-serif", "\"Apex Marks\", Menlo, monospace", "normal", "normal"),
    };
    // the prose: Lucida Bright (Lucida Grande where it is not; the same
    // x-height and widths), else the text's
    let (prose, prose_features) = match current() {
        Set::Classic | Set::Lucida => ("\"Lucida Bright\", \"Lucida Grande\", \"Lucida Sans Unicode\", serif", "normal"),
        Set::Sans => ("\"Lucida Bright\", \"Apex Sans\", serif", "normal"),
        Set::System => (sans, sans_features),
    };
    css.push_str(&format!(":root{{--apex-font:{sans};--apex-mono:{mono};--apex-font-features:{sans_features};--apex-mono-features:{mono_features};--apex-prose:{prose};--apex-prose-features:{prose_features}}}"));
    css
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_set_is_apex() {
        assert_eq!(ALL[DEFAULT_SET as usize], Set::Classic);
        assert_eq!(Set::Classic.title(), "Apex");
        assert_eq!(current(), Set::Classic, "until one is chosen");
    }

    #[test]
    fn every_face_a_page_asks_for_is_served_and_named() {
        for f in FACES {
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
    fn apex_sans_comes_with_apex() {
        assert_eq!(families(Set::Sans).0, SANS);
        assert!(Set::Sans.available());
        let faces: Vec<_> = FACES.iter().filter(|f| f.family == SANS).map(|f| (f.weight, f.italic)).collect();
        assert_eq!(faces, [(400, false), (700, false), (400, true), (700, true)]);
        // its square dots, which `build.py` keeps as a stylistic set
        assert!(FACES.iter().filter(|f| f.family == SANS).all(|f| f.bytes.windows(4).any(|w| w == b"ss01")));
        let css = page_css();
        assert!(css.contains("@font-face{font-family:\"Apex Sans\";src:url(\"apexfile://localhost/.apex-font/ApexSans-Regular.ttf\")"), "{css}");
    }

    #[test]
    fn a_prompts_chevron_is_apex_sans_in_a_line_of_the_mono() {
        let run = |len| gpui::TextRun { len, font: gpui::font("Menlo"), color: gpui::black(), background_color: None, underline: None, strikethrough: None };
        let text = "s/apex ❯ ls ❯❯";
        let runs = marked(text, vec![run(2), run(text.len() - 2)]);
        let mut at = 0;
        let got: Vec<_> = runs
            .iter()
            .map(|r| {
                at += r.len;
                (&text[at - r.len..at], r.font.family.as_ref())
            })
            .collect();
        assert_eq!(got, [("s/", "Menlo"), ("apex ", "Menlo"), ("❯", SANS), (" ls ", "Menlo"), ("❯", SANS), ("❯", SANS)]);
        // the line with nothing in it keeps its run
        assert_eq!(marked("", vec![run(0)]).len(), 1);
    }

    #[test]
    fn prose_is_lucida_bright_or_the_texts() {
        // Lucida Bright not looked for (no `install` here): Lucida Grande
        for s in ALL {
            assert_eq!(prose(s), families(s).0, "{}", s.title());
        }
        // a page's: Lucida Bright first, Lucida Grande where it is not
        let css = page_css();
        assert!(css.contains("--apex-prose:\"Lucida Bright\", \"Lucida Grande\""), "{css}");
    }
}
