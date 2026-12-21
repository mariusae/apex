//! The themes, as a Mac app of now dresses (the modern-mac branch's
//! experiment; acme's tinted papers are on main): palettes to live
//! with and choose among (View ▸ Theme: Alabaster, Xcode, Classic, Acme,
//! GitHub, Nova, rsms), each a light and a dark (Acme the same in both), and the appearance choosing between those
//! (View: Light, Dark, System). Every palette lays out the same way: a
//! paper for bodies and a header for the tags over them, hairlines where
//! acme has black borders, one accent for what is going on. The choices
//! are kept beside the other state files.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use crate::contrast::ratio;
use crate::text_element::mix;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Light,
    Dark,
    System,
}

pub struct Theme {
    // acme's texts
    pub body_bg: u32,
    pub body_sel: u32,
    pub body_border: u32,
    pub tag_bg: u32,
    pub tag_sel: u32,
    pub tag_border: u32,
    /// The ink.
    pub text: u32,
    /// The secondary ink: a tag's commands after its name, the column
    /// tags and the top row, a sidebar row's second line.
    pub text_dim: u32,
    /// What is going on or chosen: live and working handles, a chosen
    /// row, the focus.
    pub accent: u32,
    /// The borders between columns and windows (acme's black).
    pub border: u32,
    /// A column where no window is (acme's white).
    pub column: u32,
    // the handles
    pub dirty: u32,
    pub stale: u32,
    pub fenced: u32,
    /// Why a status's dot wants the user (`activity::Tone`, `tone`): the
    /// gold of one that needs the user, the blue of one done, the red of
    /// one failed -- told apart by a reader who is red-green colour-blind
    /// by how light each is as well as by its hue, and each a mark (3 to
    /// 1) on every ground a dot is drawn on
    /// (`the_tones_are_three_to_a_deuteranope_on_every_ground`).
    pub tone_needs: u32,
    pub tone_done: u32,
    pub tone_failed: u32,
    pub exec_hl: u32,
    pub look_hl: u32,
    // the title bar
    pub strip: u32,
    // the overlays (picker, finder, switcher) and their fields
    pub panel_bg: u32,
    pub panel_border: u32,
    pub panel_text: u32,
    pub panel_dim: u32,
    pub panel_hover: u32,
    pub panel_chosen_bg: u32,
    pub panel_chosen_text: u32,
    pub panel_accent: u32,
    pub panel_danger_hover: u32,
    pub field_sel: u32,
    /// The sixteen ANSI colours a program in a terminal gets when it
    /// names one and has not set the palette itself.
    pub ansi: [u32; 16],
    /// apex diff's added and removed lines' tints (blue and orange, as
    /// the colour-blind themes have them).
    pub diff_add: u32,
    pub diff_del: u32,
    /// Acme's own, left as acme has it: where the others' derived inks
    /// were moved until they read (the helpers under `impl Theme`), acme
    /// keeps what it had.
    pub acme: bool,
}

/// GitHub Light Colorblind (Primer's `light_colorblind`, as the GitHub
/// VS Code theme draws it), lifted a little off pure white: the paper is
/// its canvas.subtle (#f6f8fa) and the headers and sidebar a step below
/// that, the ink its gray 8 (#32383f) rather than fg.default, so neither
/// end is at the extreme; sheets and menus stay white, lifted off the
/// paper as a Mac popover is. accent.fg (#0969da) as the accent and
/// caret and, at 20%, the selection; and where GitHub's other themes
/// have red and green, this one's orange (danger, attention) and blue
/// (success): B2's sweep orange, B3's blue, the terminal's ANSI red and
/// green the same orange and blue.
/// (No longer offered: the contrast's tests read against it, and its
/// dark, `DARK`.)
#[cfg_attr(not(test), allow(dead_code))]
pub const LIGHT: Theme = Theme {
    body_bg: 0xF6F8FA,
    body_sel: 0xC7DBF4,
    body_border: 0xD0D7DE,
    tag_bg: 0xEAEEF2,
    tag_sel: 0xBDD3ED,
    tag_border: 0xD0D7DE,
    text: 0x32383F,
    text_dim: 0x57606A,
    accent: 0x0969DA,
    border: 0xD0D7DE,
    column: 0xEFF2F5,
    dirty: 0x424A53,
    stale: 0x9A6700,
    fenced: 0xB35900,
    tone_needs: GH_L.0,
    tone_done: GH_L.1,
    tone_failed: GH_L.2,
    exec_hl: 0xB35900,
    look_hl: 0x0969DA,
    strip: 0xE6EAEF,
    panel_bg: 0xFFFFFF,
    panel_border: 0xD0D7DE,
    panel_text: 0x24292F,
    panel_dim: 0x6E7781,
    panel_hover: 0xF1F3F6,
    panel_chosen_bg: 0x0969DA,
    panel_chosen_text: 0xFFFFFF,
    panel_accent: 0x0969DA,
    panel_danger_hover: 0xFFF5E8,
    field_sel: 0xC7DBF4,
    // xterm's, as the server sent them before the theme
    ansi: [0x24292F, 0xB35900, 0x0550AE, 0x4D2D00, 0x0969DA, 0x8250DF, 0x1B7C83, 0x6E7781, 0x57606A, 0x8A4600, 0x0969DA, 0x633C01, 0x218BFF, 0xA475F9, 0x3192AA, 0x8C959F],
    diff_add: 0xE9F7FF,
    diff_del: 0xFFF5E7,
    acme: false,
};

/// GitHub Dark Dimmed (Primer's `dark_dimmed`), GitHub's own dark that
/// is not so dark: #22272e canvas, #2d333b for headers, the sidebar and
/// sheets, #adbac7 ink, accent.fg #539bf5 and accent.emphasis #316dca
/// for a chosen row -- with the colour-blind themes' orange for red and
/// blue for green kept, from Dimmed's own orange and blue scales, the
/// terminal's ANSI included.
#[cfg_attr(not(test), allow(dead_code))]
pub const DARK: Theme = Theme {
    body_bg: 0x22272E,
    body_sel: 0x2C3E56,
    body_border: 0x545D68,
    tag_bg: 0x2D333B,
    tag_sel: 0x354860,
    tag_border: 0x444C56,
    text: 0xADBAC7,
    text_dim: 0x768390,
    accent: 0x539BF5,
    border: 0x373E47,
    column: 0x1C2128,
    dirty: 0xADBAC7,
    stale: 0xC69026,
    fenced: 0xE0823D,
    tone_needs: GH_D.0,
    tone_done: GH_D.1,
    tone_failed: GH_D.2,
    exec_hl: 0xAE5622,
    look_hl: 0x316DCA,
    strip: 0x2D333B,
    panel_bg: 0x2D333B,
    panel_border: 0x444C56,
    panel_text: 0xADBAC7,
    panel_dim: 0x768390,
    panel_hover: 0x373E47,
    panel_chosen_bg: 0x316DCA,
    panel_chosen_text: 0xFFFFFF,
    panel_accent: 0x539BF5,
    panel_danger_hover: 0x4D2F22,
    field_sel: 0x2C3E56,
    // the same hues, lit for the dark paper: black a shade of it, white
    // the ink, the rest lighter and a little softer; the bright ones
    // brighter still
    ansi: [0x545D68, 0xF69D50, 0x539BF5, 0xC69026, 0x539BF5, 0xB083F0, 0x39C5CF, 0x909DAB, 0x636E7B, 0xFFBC6F, 0x6CB6FF, 0xDAAA3F, 0x6CB6FF, 0xDCBDFB, 0x56D4DD, 0xCDD9E5],
    diff_add: 0x243145,
    diff_del: 0x372E2C,
    acme: false,
};

/// The tones of a status's dot, each palette's, light and dark: (needs
/// the user, done, failed) -- a gold of the stale handle's family, a
/// blue, a dark red. Chosen under a simulation of deuteranopia and of
/// protanopia (Machado, Oliveira and Fernandes 2009, severity 1), since
/// the reader has lightness and blue against yellow to tell colours by
/// and no more: to such an eye the gold and the red are two yellows, so
/// they are far apart in lightness (25 and more in L*), and the blue,
/// the one hue left, is a step in lightness from each besides. On light
/// grounds the gold is the lightest that is still a mark there (the
/// palette's stale gold, where that is 3 to 1), the blue under it and
/// the red darkest; on dark ones the red is the darkest that is still a
/// mark, the blue over it and the gold lightest -- lighter than the
/// stale gold by night, which left the three no room. Every two are 30
/// or more apart in CIELAB to every eye and 8 or more in L*, and each
/// is 3 to 1 on every ground a dot is drawn on
/// (`the_tones_are_three_to_a_deuteranope_on_every_ground`).
const CLASSIC_L: (u32, u32, u32) = (0xA17C00, 0x134AC5, 0x76080F);
const CLASSIC_D: (u32, u32, u32) = (0xFDDD00, 0x84B2FD, 0xDB6F67);
/// Acme's: its own stale gold (#c79a00) is not 3 to 1 on its papers and
/// its blue is its modified handle's, so these are beside acme's
/// palette, which stays as acme has it.
const ACME_T: (u32, u32, u32) = (0xA68018, 0x3E60A7, 0x7C1021);
const TERRA_L: (u32, u32, u32) = (0xA37D00, 0x134AC5, 0x760909);
const TERRA_D: (u32, u32, u32) = (0xFBD509, 0x8CB2F1, 0xF14254);
const SPECTRUM_L: (u32, u32, u32) = (0xAC8400, 0x3E60A7, 0x7C111D);
/// (Spectrum's accent by night is a clay red: its failed red is as far
/// from that as a red that is a mark there can be.)
const SPECTRUM_D: (u32, u32, u32) = (0xFDDD00, 0x8CB2F1, 0xF93825);
const GH_L: (u32, u32, u32) = (0x9A6700, 0x2C488E, 0x650011);
const GH_D: (u32, u32, u32) = (0xFEDD4D, 0x83BDF5, 0xD86162);

/// The colours a palette chooses; the rest of a theme follows from them
/// (`make`), as GitHub's are laid out: popovers (sheets, menus) on
/// `popover`, a chosen row in `chosen` with white on it, B2 and B3's
/// sweeps a pale wash of `exec` and `look`, the text in that colour (`Theme::sweep`).
struct Keys {
    paper: u32,
    sel: u32,
    thumb: u32,
    header: u32,
    header_sel: u32,
    line: u32,
    ink: u32,
    dim: u32,
    faint: u32,
    accent: u32,
    chosen: u32,
    column: u32,
    sidebar: u32,
    dirty: u32,
    stale: u32,
    fenced: u32,
    /// The tones of a status's dot: needs the user, done, failed.
    tones: (u32, u32, u32),
    exec: u32,
    look: u32,
    popover: u32,
    hover: u32,
    danger_hover: u32,
    ansi: [u32; 16],
    diff_add: u32,
    diff_del: u32,
}

const fn make(k: Keys) -> Theme {
    Theme {
        body_bg: k.paper,
        body_sel: k.sel,
        body_border: k.thumb,
        tag_bg: k.header,
        tag_sel: k.header_sel,
        tag_border: k.line,
        text: k.ink,
        text_dim: k.dim,
        accent: k.accent,
        border: k.line,
        column: k.column,
        dirty: k.dirty,
        stale: k.stale,
        fenced: k.fenced,
        tone_needs: k.tones.0,
        tone_done: k.tones.1,
        tone_failed: k.tones.2,
        exec_hl: k.exec,
        look_hl: k.look,
        strip: k.sidebar,
        panel_bg: k.popover,
        panel_border: k.line,
        panel_text: k.ink,
        panel_dim: k.faint,
        panel_hover: k.hover,
        panel_chosen_bg: k.chosen,
        panel_chosen_text: 0xFFFFFF,
        panel_accent: k.accent,
        panel_danger_hover: k.danger_hover,
        field_sel: k.sel,
        ansi: k.ansi,
        diff_add: k.diff_add,
        diff_del: k.diff_del,
        acme: false,
    }
}

/// The terminal's sixteen on light and on dark paper for every palette
/// but GitHub's own: GitHub's colour-blind ones (orange for red, since
/// the reader is colour-blind whatever the paper), moved until every two
/// of the six hues stay two to a deuteranope and a protanope, who have
/// lightness and blue against yellow to tell them by and no more. Green
/// was GitHub's blue, to be far from red, and so was blue (`ls` and
/// `git status` in one colour): it is a teal now, greyer to them than
/// either, and cyan a step off it; magenta stands off blue in lightness
/// and in how blue it is. Each reads on its papers as it is, so the
/// contrast's correction leaves them where they were put
/// (`every_palette_keeps_its_sweeps_and_its_terminals_hues_apart`).
const ANSI_LIGHT: [u32; 16] = [0x24292F, 0xAA5500, 0x217E6B, 0x4D2D00, 0x0E6DCA, 0x8549ED, 0x197C86, 0x6E7781, 0x57606A, 0x8B4800, 0x00827B, 0x603E18, 0x1F6BF4, 0x885CCF, 0x007E9A, 0x8C959F];
const ANSI_DARK: [u32; 16] = [0x545D68, 0xF79E53, 0x4FBEA9, 0xC88E00, 0x4F96FC, 0xB688D9, 0x3FC5CD, 0x909DAB, 0x636E7B, 0xFFAF5D, 0x80DCC0, 0xDEA700, 0x6CAFFF, 0xD7C1FF, 0x70CCCF, 0xCDD9E5];
/// Acme's sixteen: GitHub's colour-blind light ones as they were, acme
/// being left as it is.
const ANSI_ACME: [u32; 16] = [0x24292F, 0xB35900, 0x0550AE, 0x4D2D00, 0x0969DA, 0x8250DF, 0x1B7C83, 0x6E7781, 0x57606A, 0x8A4600, 0x0969DA, 0x633C01, 0x218BFF, 0xA475F9, 0x3192AA, 0x8C959F];

/// Classic: acme's make -- cream paper, the tags a pale blue, a yellow
/// selection -- in the hues of go.dev's playground, toned down: its
/// #ffffdd paper warmed only a little off white, its ink (#202224) and
/// secondary (#6e7072), Go blue (#007d9c) for the accent. B2's sweep
/// burnt orange (#c85a00) and B3's a deeper blue (#2a5db0): Go's fuchsia
/// and teal were 46 apart under a deuteranopia simulation, these 114.
/// A modified window's dot acme's DMedblue (#000099), softened a little
/// toward slate (#1f2e86): a colour of the tags', where a near-black was
/// ink, and as far from the accent under the simulation (35) as that.
pub const CLASSIC_LIGHT: Theme = make(Keys {
    paper: 0xFCFCF2, sel: 0xF1E9A6, thumb: 0xD4D4C4, header: 0xEAF4F7, header_sel: 0xBCE3ED, line: 0xD6DCDD,
    ink: 0x202224, dim: 0x636567, faint: 0x6D6F71, accent: 0x007D9C, chosen: 0x007D9C, column: 0xF5F5EA, sidebar: 0xE8EFF1,
    dirty: 0x1F2E86, stale: 0xA17C00, fenced: 0xCE3262, tones: CLASSIC_L, exec: 0xC85A00, look: 0x2A5DB0,
    popover: 0xFFFFFF, hover: 0xF0F4F5, danger_hover: 0xFBE3EA, ansi: ANSI_LIGHT, diff_add: 0xE1F3F8, diff_del: 0xFFF0DA,
});

/// Classic's dark: the light's make by lamplight -- a warm grey paper
/// (cream's hue turned toward Terra's, short of olive), the tags a dark
/// slate teal as the light's are a pale one, a cream-tinted ink a little
/// under white, acme's dark yellow selection; the accent go.dev's dark
/// link blue (#50b7e0) softened toward the light's Go blue. The
/// terminal's sixteen the colour-blind ones, their black and greys
/// warmed to the paper. A modified window's dot the light's navy by
/// night (#6277c7, then #7e8fd1 when the tags were lightened), lifted until it is 3 to
/// 1 from the tag, 29 from the accent.
pub const CLASSIC_DARK: Theme = make(Keys {
    paper: 0x2A2722, sel: 0x554A1D, thumb: 0x504D46, header: 0x394244, header_sel: 0x38565E, line: 0x3E3B36,
    ink: 0xE1DED4, dim: 0xB0ADA4, faint: 0xB2AFA6, accent: 0x63B1C9, chosen: 0x007D9C, column: 0x23201C, sidebar: 0x273032,
    dirty: 0x7E8FD1, stale: 0xFDDD00, fenced: 0xE0547A, tones: CLASSIC_D, exec: 0xC85A00, look: 0x2A5DB0,
    popover: 0x34312B, hover: 0x3E3B35, danger_hover: 0x4A2230,
    ansi: [0x504C46, 0xF79E53, 0x4FBEA9, 0xC88E00, 0x4F96FC, 0xB688D9, 0x3FC5CD, 0xA8A49C, 0x6C6862, 0xFFAF5D, 0x80DCC0, 0xDEA700, 0x6CAFFF, 0xD7C1FF, 0x70CCCF, 0xEBE8DF],
    diff_add: 0x1E3540, diff_del: 0x3E2F1E,
});

/// Acme's own, as plan9port's acme.c (`iconinit`) and libdraw's
/// `menuhit` allocate them, for a reader who needs its contrast
/// (issue #5): the bodies DPaleyellow mixed with white (#ffffea),
/// selected in DDarkyellow (#eeee9e), their scrollbars DYellowgreen
/// (#99994c); the tags DPalebluegreen mixed with white (#eaffff),
/// selected in DPalegreygreen (#9eeeee), bordered DPurpleblue (#8888cc);
/// every text black, nothing faded; a modified window's box DMedblue
/// (#000099); B2's sweep #aa0000 and B3's #006600; the menus
/// DPalegreen mixed with white (#eaffea), chosen in DDarkgreen
/// (#448844), bordered DMedgreen (#88cc88); white between the columns,
/// and black lines where acme draws them, between windows and columns.
/// Acme has no dark: the same in either appearance.
pub const ACME: Theme = Theme {
    border: 0x000000,
    panel_border: 0x88CC88,
    acme: true,
    ..make(Keys {
        paper: 0xFFFFEA, sel: 0xEEEE9E, thumb: 0x99994C, header: 0xEAFFFF, header_sel: 0x9EEEEE, line: 0x8888CC,
        ink: 0x000000, dim: 0x000000, faint: 0x444444, accent: 0x000099, chosen: 0x448844, column: 0xFFFFFF, sidebar: 0xEAFFFF,
        dirty: 0x000099, stale: 0xC79A00, fenced: 0xAA0000, tones: ACME_T, exec: 0xAA0000, look: 0x006600,
        popover: 0xEAFFEA, hover: 0xD9F3D9, danger_hover: 0xFBE3EA, ansi: ANSI_ACME, diff_add: 0xE1F3F8, diff_del: 0xFFF0DA,
    })
};

/// Manifold's Terra (~/src/manifold, `Palette.terra`), grown from this
/// palette's Classic: earthy, of natural materials -- linen and oat
/// paper, walnut ink, a sage accent, a straw selection; B2's sweep its
/// burnt sienna and B3's its indigo (68 apart under a deuteranopia
/// simulation), its terminal's sixteen its own, which keep orange for
/// red and a blue-green verdigris for green (56 apart), its blue and
/// plum a step further from each other than Manifold has them.
pub const TERRA_LIGHT: Theme = make(Keys {
    paper: 0xFAF7F0, sel: 0xEFE3B8, thumb: 0xD6CDBE, header: 0xF0EBE1, header_sel: 0xE6DCC0, line: 0xDDD5C8,
    ink: 0x2A2520, dim: 0x696058, faint: 0x706860, accent: 0x55703A, chosen: 0x55703A, column: 0xEFEAE0, sidebar: 0xF3EFE6,
    dirty: 0x2A2520, stale: 0xA37D00, fenced: 0x9B2C4A, tones: TERRA_L, exec: 0xA4501F, look: 0x3B5B7A,
    popover: 0xFDFBF6, hover: 0xEFEAE0, danger_hover: 0xF6E3E6,
    ansi: [0x2A2520, 0xAC4600, 0x007164, 0x836336, 0x2A5798, 0x71366C, 0x007799, 0x6B625A, 0x5A524A, 0xA85200, 0x477B6B, 0x7E6E3A, 0x456DC7, 0x84549C, 0x407985, 0x8A8075],
    diff_add: 0xE0E9F4, diff_del: 0xFBE6D8,
});

/// Terra by night, the one warm dark: warm charcoal on dark stone and
/// smoked oak, bone-coloured ink, a muted sage; its sienna and indigo
/// for B2 and B3 (83 apart; the indigo lit, #4a6e96 as it was washing
/// too near the paper for a look's marks to show), its terminal's
/// sixteen (54).
pub const TERRA_DARK: Theme = make(Keys {
    paper: 0x221E1B, sel: 0x4A4128, thumb: 0x524B44, header: 0x3C3833, header_sel: 0x524B3E, line: 0x433D37,
    ink: 0xEBE4DA, dim: 0xABA297, faint: 0xAAA196, accent: 0x94A982, chosen: 0x55703A, column: 0x1C1916, sidebar: 0x282420,
    dirty: 0xEBE4DA, stale: 0xD9B25A, fenced: 0xEE8EA2, tones: TERRA_D, exec: 0xB8602E, look: 0x5A8DC6,
    popover: 0x2D2924, hover: 0x37322D, danger_hover: 0x4A2A30,
    ansi: [0x4A423A, 0xE57B34, 0x7AAF9A, 0xD5B465, 0x8FA7E3, 0xBC8FB7, 0xA3D3D2, 0xB5ACA1, 0x877D72, 0xFF944F, 0x99C4B1, 0xE6C881, 0x9EBFFA, 0xCDAACF, 0xB9EBE9, 0xF2ECE3],
    diff_add: 0x1E2B3A, diff_del: 0x3F2A1C,
});

/// Manifold's Spectrum (`Palette.spectrum`), from Claude's desktop app:
/// white pages on a #fafafa sidebar, #0b0b0b ink, black at 60% for what
/// is secondary, clay (#c6613f) for the accent and B2's sweep, Claude
/// Code's blue (#0073e6) for B3's and its blue selection (112 apart) --
/// the selection deeper than the app's (#bfdcf9), so that B3's wash, a
/// look's marks and it, all the one blue, are three.
/// Its terminal's own red and green were 26 apart under a deuteranopia
/// simulation: the colour-blind sixteen here, as most palettes have.
pub const SPECTRUM_LIGHT: Theme = make(Keys {
    paper: 0xFFFFFF, sel: 0x92C3F5, thumb: 0xD0D0D0, header: 0xF6F5F8, header_sel: 0xDCE9F7, line: 0xE3E3E3,
    ink: 0x0B0B0B, dim: 0x666666, faint: 0x6E6E6E, accent: 0xC6613F, chosen: 0xC6613F, column: 0xFAFAFA, sidebar: 0xFAFAFA,
    dirty: 0x0B0B0B, stale: 0xAC8400, fenced: 0xA4273E, tones: SPECTRUM_L, exec: 0xC6613F, look: 0x0073E6,
    popover: 0xFFFFFF, hover: 0xF2F2F2, danger_hover: 0xFBE4E8, ansi: ANSI_LIGHT, diff_add: 0xEBF4FD, diff_del: 0xFAEBE6,
});

/// Spectrum by night: #1b1a1d pages, #312f34 popovers, #efefef ink, the
/// clay lifted (#d97757) for the accent, B3's blue deepened for its
/// wash (97 apart), the selection brighter than that wash (which it
/// was, to the eye, the same as).
pub const SPECTRUM_DARK: Theme = make(Keys {
    paper: 0x1B1A1D, sel: 0x0D5382, thumb: 0x4A4A4E, header: 0x39373C, header_sel: 0x334F67, line: 0x3A383D,
    ink: 0xEFEFEF, dim: 0xA4A4A4, faint: 0xA2A2A2, accent: 0xD97757, chosen: 0xC6613F, column: 0x141316, sidebar: 0x1F1F1F,
    dirty: 0xEFEFEF, stale: 0xE6B422, fenced: 0xFF93A1, tones: SPECTRUM_D, exec: 0xC6613F, look: 0x0A6FC4,
    popover: 0x312F34, hover: 0x3A383D, danger_hover: 0x4A2230, ansi: ANSI_DARK, diff_add: 0x162B39, diff_del: 0x3F2C25,
});

/// View ▸ Theme: which palette, each with its light and dark (which of
/// those is the appearance's to say: Light, Dark, System).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Palette {
    /// What was Classic (and keeps its word, `classic`): apex's own.
    Classic,
    Acme,
    Terra,
    Spectrum,
}

pub const PALETTES: [Palette; 4] = [Palette::Classic, Palette::Acme, Palette::Terra, Palette::Spectrum];

/// The palette until one is chosen: Apex's own (its place in `PALETTES`),
/// and what one chosen before, and gone since, comes back as.
const DEFAULT_PALETTE: u8 = 0;

impl Palette {
    pub fn title(self) -> &'static str {
        match self {
            Palette::Classic => "Apex",
            Palette::Acme => "Acme",
            Palette::Terra => "Terra",
            Palette::Spectrum => "Spectrum",
        }
    }
    fn word(self) -> &'static str {
        match self {
            Palette::Classic => "classic",
            Palette::Acme => "acme",
            Palette::Terra => "terra",
            Palette::Spectrum => "spectrum",
        }
    }
}

static PALETTE: AtomicU8 = AtomicU8::new(DEFAULT_PALETTE);

pub fn palette() -> Palette {
    PALETTES[PALETTE.load(Ordering::Relaxed) as usize % PALETTES.len()]
}

/// Chosen: kept in the `palette` state file.
pub fn set_palette(p: Palette) {
    PALETTE.store(PALETTES.iter().position(|x| *x == p).map_or(DEFAULT_PALETTE, |i| i as u8), Ordering::Relaxed);
    let f = crate::shell::state_file().with_file_name("palette");
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(f, format!("{}\n", p.word()));
}

/// The appearance until one is chosen: the system's (2).
static MODE: AtomicU8 = AtomicU8::new(2);
static SYSTEM_DARK: AtomicBool = AtomicBool::new(false);

pub fn mode() -> Mode {
    match MODE.load(Ordering::Relaxed) {
        1 => Mode::Dark,
        2 => Mode::System,
        _ => Mode::Light,
    }
}

pub fn set_mode(m: Mode) {
    MODE.store(match m { Mode::Light => 0, Mode::Dark => 1, Mode::System => 2 }, Ordering::Relaxed);
    save(m);
}

/// What the system's appearance is, as the window reports it (System
/// follows it).
pub fn set_system_dark(dark: bool) {
    SYSTEM_DARK.store(dark, Ordering::Relaxed);
}

/// A step away from `base`: toward the ink on light paper, toward the
/// light on dark, so one rule gives the bar its tabs on either -- the
/// bar itself, what lies on it, and what lies in front, each a step or
/// two further off (ghostty's way with its tabs).
pub fn step(base: u32, n: u32) -> u32 {
    step_in(base, n, is_dark())
}

pub fn step_in(base: u32, n: u32, dark: bool) -> u32 {
    let toward = if dark { 0xFF_FFFF } else { 0x00_0000 };
    mix(base, toward, 0.045 * n as f32)
}

pub fn is_dark() -> bool {
    match mode() {
        Mode::Light => false,
        Mode::Dark => true,
        Mode::System => SYSTEM_DARK.load(Ordering::Relaxed),
    }
}

impl Theme {
    /// A caret's ink where the keys do not go: between the paper and the
    /// ink, as near the paper as is still a mark (3 to 1) on it and on a
    /// tag. Quieter than the keys' caret, whichever of its inks that has:
    /// in the full ink it was the louder of the two, the accent being
    /// between them itself.
    pub fn caret_idle(&self) -> u32 {
        let seen = |c: u32| [self.body_bg, self.tag_bg].iter().all(|&under| crate::contrast::ratio(c, under) >= 3.);
        (40..100).map(|i| mix(self.body_bg, self.text, i as f32 * 0.01)).find(|&c| seen(c)).unwrap_or(self.text)
    }

    /// A B2 (`exec`) or B3 sweep, and the pill under what a click would
    /// take, as a chat app draws a link: a pale wash of the button's
    /// colour on the paper, the text in that colour -- the action's for
    /// B2, the blue for B3 -- deepened (or, on dark, lightened) to read on
    /// it. (background, ink)
    pub fn sweep(&self, exec: bool) -> (u32, u32) {
        self.sweep_in(exec, is_dark())
    }

    pub fn sweep_in(&self, exec: bool, dark: bool) -> (u32, u32) {
        let c = if exec { self.exec_hl } else { self.look_hl };
        if dark {
            // on dark, a wash that stands off the paper (1.3 to 1.6 from
            // it) and its text lighter (6 to 7.5 on it) -- a pale wash
            // reads on white as a dim one does not on black; a little
            // more of it than acme's has, so a look's marks fit under it
            (mix(self.body_bg, c, if self.acme { 0.36 } else { 0.42 }), mix(c, 0xFFFFFF, 0.62))
        } else {
            (mix(self.body_bg, c, 0.12), mix(c, 0x000000, 0.2))
        }
    }

    /// The secondary words on a row chosen in a sweep's colours (a
    /// palette's): the sweep's ink faded toward the popover, as far as
    /// still reads on the wash -- which, the ink being chosen to only
    /// just read there, is not far.
    // (shell.rs's `palette_dim` is to draw in this)
    pub fn sweep_dim_in(&self, exec: bool, dark: bool) -> u32 {
        let (wash, ink) = self.sweep_in(exec, dark);
        if self.acme {
            return mix(ink, self.panel_bg, 0.3);
        }
        [0.3, 0.2, 0.1].into_iter().map(|f| mix(ink, self.panel_bg, f)).find(|&c| ratio(c, wash) >= TEXT).unwrap_or(ink)
    }

    /// The wash on every place a window's Look word is while a look
    /// goes on there: B3's blue. A mark has only its wash to be seen by
    /// (a sweep has its ink too), so it is no faint one: 15 or more from
    /// the paper to every eye, and 10 from the selection and from B3's
    /// own wash -- over it on light paper, under it on dark.
    pub fn look_mark(&self) -> u32 {
        self.look_mark_in(is_dark())
    }

    pub fn look_mark_in(&self, dark: bool) -> u32 {
        let by = match (self.acme, dark) {
            (true, false) => 0.07,
            (true, true) => 0.17,
            (false, false) => 0.30,
            (false, true) => 0.24,
        };
        mix(self.body_bg, self.look_hl, by)
    }

    /// The place a window's Look word is, as a tick in its scrollbar
    /// (`lane`): B3's ink, the one its sweep's words are written in --
    /// the blue deepened on light paper and lightened on dark until it
    /// reads there. The wash the places have in the body is too pale
    /// for a line a point and a half tall; this is a mark (3 to 1) on
    /// the paper and on a page's ground.
    pub fn look_tick(&self) -> u32 {
        self.look_tick_in(is_dark())
    }

    pub fn look_tick_in(&self, dark: bool) -> u32 {
        // (acme's paper is the same by night: its ink for day)
        self.sweep_in(false, dark && !self.acme).1
    }

    /// A scrollbar's inks on its lane's `ground` (`lane`): its track,
    /// the secondary ink a quarter of the way out of the ground -- a
    /// hairline that is seen and no more; its bar at rest, four fifths
    /// of the way (the track's too, while the pointer is in the lane);
    /// and its bar in use, the secondary ink itself.
    pub fn lane_inks(&self, ground: u32) -> (u32, u32, u32) {
        (mix(ground, self.text_dim, 0.25), mix(ground, self.text_dim, 0.8), self.text_dim)
    }

    /// The ground the windows stand on (`text_element::ground`), on
    /// light or dark.
    pub fn ground_in(&self, dark: bool) -> u32 {
        if dark { mix(self.body_bg, 0x000000, 0.28) } else { mix(self.tag_bg, self.text, 0.07) }
    }

    /// A tag's commands on `under`, quiet until the pointer comes:
    /// (its verbs' icons, the words of a column's tag and the top row).
    /// The words are read and clicked, so they rest in the secondary ink
    /// and come up to the ink; the icons, marks, rest a step under that
    /// (3:1) and come up with them.
    pub fn tag_inks(&self, under: u32, hovered: bool) -> (u32, u32) {
        if self.acme {
            let c = mix(self.text_dim, under, if hovered { 0.2 } else { 0.5 });
            return (c, c);
        }
        if hovered { (self.text, self.text) } else { (mix(self.text_dim, under, 0.2), self.text_dim) }
    }

    /// The secondary ink where it was faded `by` toward what it lies on
    /// (the host's crumb, a pill's ×): faded, it did not read, so only
    /// acme's black still is.
    pub fn quiet(&self, under: u32, by: f32) -> u32 {
        if self.acme { mix(self.text_dim, under, by) } else { self.text_dim }
    }

    /// The ink of words on a chip (a label's, a process's pill): the
    /// chip is a tint of the secondary ink, which takes some of that
    /// ink's contrast away, so the words are a step nearer the ink.
    /// (On dark, where the tags are lighter and their chips with them,
    /// nearer still.)
    pub fn chip_ink(&self) -> u32 {
        let night = !self.acme && ratio(self.text, 0x000000) > ratio(self.body_bg, 0x000000);
        mix(self.text_dim, self.text, if night { 0.42 } else { 0.25 })
    }

    /// How many a pill stands for, after its name.
    pub fn pill_count(&self, under: u32) -> u32 {
        if self.acme { mix(self.text_dim, under, 0.35) } else { self.chip_ink() }
    }

    /// The second ground of a window's tag, a step from its own
    /// (`tag_bg`) toward the paper -- lighter on light paper, darker on
    /// dark, short of the paper either way -- so the two differ in
    /// lightness and not in hue: what the user's own words are typed
    /// on, as paper is, the head -- its label, its path, its verbs --
    /// on the tag's own. Toward the paper, so that what is selected
    /// there stands off it the way it does in a body: on dark, lighter
    /// than its ground (a lighter second ground had the selection
    /// darker than it, or in Classic the same as it). The dark tags
    /// are light enough for the step to be neither tag nor paper. It is there only while what is typed would
    /// go to those words (the keys' view is the tag), which is when
    /// where to write is asked: at rest the bar is one tone, its own.
    /// None in Acme's colours, whose tag is one colour always.
    pub fn tag_head(&self) -> Option<u32> {
        let lighter = self.written_on(self.tag_bg)?;
        let (r, g, b) = ((self.tag_bg >> 16) & 0xFF, (self.tag_bg >> 8) & 0xFF, self.tag_bg & 0xFF);
        let dark = (r * 299 + g * 587 + b * 114) / 1000 < 128;
        Some(if dark { mix(self.tag_bg, 0x000000, 0.22) } else { lighter })
    }

    /// The same for words written on ground `under` -- a column's tag,
    /// the session's row, which are on the columns' ground and no card:
    /// the ground under what the keys would go to, lighter than `under`.
    pub fn written_on(&self, under: u32) -> Option<u32> {
        // (by the ground's own lightness, so a palette drawn as a
        // preview in the other appearance is right too)
        let (r, g, b) = ((under >> 16) & 0xFF, (under >> 8) & 0xFF, under & 0xFF);
        let dark = (r * 299 + g * 587 + b * 114) / 1000 < 128;
        (!self.acme).then(|| mix(under, 0xFF_FFFF, if dark { 0.12 } else { 0.55 }))
    }

    /// A chip under words in a tag or the title bar: a tint of the
    /// secondary ink, `of` its ground left.
    pub fn chip(&self, under: u32, of: f32) -> u32 {
        mix(self.text_dim, under, of)
    }

    /// A status's pill on `under`, as far as its work has got, and the
    /// ring about all of it: the accent, far enough from the empty pill
    /// (`chip`) to be told from it by how light it is, and still a
    /// ground its words are read on (the full ink, not the quiet one).
    pub fn pill_fill(&self, under: u32) -> u32 {
        mix(self.accent, under, 0.6)
    }

    /// The colour of a status's dot that wants the user, by why
    /// (`activity::Tone`).
    pub fn tone(&self, tone: crate::activity::Tone) -> u32 {
        match tone {
            crate::activity::Tone::Needs => self.tone_needs,
            crate::activity::Tone::Done => self.tone_done,
            crate::activity::Tone::Failed => self.tone_failed,
        }
    }

    /// An initial on a disc of colour `disc` (a session's avatar): white
    /// where white reads, else the darker of the ink and the paper --
    /// the accents by night are light ones, and so is the idle grey by
    /// day.
    pub fn initial_ink(&self, disc: u32) -> u32 {
        if self.acme || ratio(0xFFFFFF, disc) >= TEXT {
            return 0xFFFFFF;
        }
        if ratio(self.text, disc) >= ratio(self.body_bg, disc) { self.text } else { self.body_bg }
    }

    /// A notification's halo round a handle: how much of the accent its
    /// disc is, and its rim. The disc alone is 1.3 to 2 from the tag, a
    /// tint; the rim is what is seen of it at 3:1, and the disc stays
    /// pale inside, a halo still.
    pub fn halo(&self, dark: bool) -> (f32, f32) {
        (if dark { 0.30 } else { 0.22 }, if self.acme { 0. } else { HALO_RIM })
    }
}

/// WCAG AA: text 4.5 to 1, what is not text 3 to 1.
pub const TEXT: f32 = 4.5;
#[cfg_attr(not(test), allow(dead_code))]
pub const MARK: f32 = 3.;
const HALO_RIM: f32 = 0.9;
pub fn theme() -> &'static Theme {
    of(palette(), is_dark())
}

/// Palette `p`'s light or dark (a preview of it draws in these).
pub fn of(p: Palette, dark: bool) -> &'static Theme {
    match (p, dark) {
        (Palette::Classic, false) => &CLASSIC_LIGHT,
        (Palette::Classic, true) => &CLASSIC_DARK,
        // acme has no dark
        (Palette::Acme, _) => &ACME,
        (Palette::Terra, false) => &TERRA_LIGHT,
        (Palette::Terra, true) => &TERRA_DARK,
        (Palette::Spectrum, false) => &SPECTRUM_LIGHT,
        (Palette::Spectrum, true) => &SPECTRUM_DARK,
    }
}

/// The terminal's colours as the daemon should answer programs that
/// ask for them: the theme's ink, paper and sixteen.
pub fn term_colors() -> apex_server::proto::TermColors {
    let t = theme();
    apex_server::proto::TermColors { fg: t.text, bg: t.body_bg, ansi: t.ansi }
}

fn file() -> std::path::PathBuf {
    crate::shell::state_file().with_file_name("theme")
}

/// View ▸ Show Sidebar (off by default): the sessions down the left, as
/// vertical tabs, the one shown with its windows under it. Kept in the
/// `sidebar` state file.
static SIDEBAR: AtomicBool = AtomicBool::new(false);

pub fn sidebar() -> bool {
    SIDEBAR.load(Ordering::Relaxed)
}

pub fn set_sidebar(on: bool) {
    SIDEBAR.store(on, Ordering::Relaxed);
    let p = crate::shell::state_file().with_file_name("sidebar");
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(p, if on { "shown\n" } else { "hidden\n" });
}

/// Settings ▸ Behaviour, a terminal's colours lifted (on by default): a terminal's ink
/// that does not read on its paper is moved until it does
/// (`contrast.rs`). Kept in the `contrast` state file.
static CONTRAST: AtomicBool = AtomicBool::new(true);
/// Settings ▸ Behaviour, the cursor blinking (on by default): the keys' caret (and a terminal's
/// cursor) blinks, or stays on -- the key window's ring says where the
/// keys go too. Off, the keys' caret is found by its light: a thin
/// line with the accent's glow about it, behind the letters
/// (`text_element::paint_caret_glow`); the others, which nothing is
/// looking for, are plain lines.
static BLINK: AtomicBool = AtomicBool::new(true);

pub fn blink() -> bool {
    BLINK.load(Ordering::Relaxed)
}

pub fn set_blink(on: bool) {
    BLINK.store(on, Ordering::Relaxed);
    let p = crate::shell::state_file().with_file_name("blink");
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(p, if on { "on\n" } else { "off\n" });
}

/// Settings ▸ Notifications (on by default): what comes to want the
/// user out of sight is said to the Mac (`notify`). Kept in the
/// `notifications` state file.
static NOTIFICATIONS: AtomicBool = AtomicBool::new(true);

pub fn notifications() -> bool {
    NOTIFICATIONS.load(Ordering::Relaxed)
}

pub fn set_notifications(on: bool) {
    NOTIFICATIONS.store(on, Ordering::Relaxed);
    let p = crate::shell::state_file().with_file_name("notifications");
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(p, if on { "on\n" } else { "off\n" });
}

/// Settings ▸ Behaviour, the cursor moving smoothly: the keys' caret (and a terminal's cursor, where
/// the keys go) glides to where it moves, over a few frames, rather than
/// jumping there -- as Neovide's and Ghostty's cursor shaders do. Off
/// until chosen; kept in the `smoothcaret` state file.
static SMOOTH_CARET: AtomicBool = AtomicBool::new(false);

pub fn smooth_caret() -> bool {
    SMOOTH_CARET.load(Ordering::Relaxed)
}

/// Settings ▸ Behaviour, a window's icon in place of its handle: a
/// window that has an icon -- a tool's, for what its window is, and a
/// folder for a directory -- has it drawn where its handle's circle
/// is, in outline and filled as the circle is hollow and filled. Any
/// other window keeps its handle. An experiment: off until chosen;
/// kept in the `tagicons` state file.
static TAG_ICONS: AtomicBool = AtomicBool::new(false);

pub fn tag_icons() -> bool {
    TAG_ICONS.load(Ordering::Relaxed)
}

pub fn set_tag_icons(on: bool) {
    TAG_ICONS.store(on, Ordering::Relaxed);
    let p = crate::shell::state_file().with_file_name("tagicons");
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(p, if on { "on\n" } else { "off\n" });
}

/// Settings ▸ Behaviour, quiet inactive windows: a window the user is
/// not in (`Acme::quiet`) draws what it is and how it stands, and none
/// of what is only of use in it.
///
/// Its tag: what is to be run or typed there -- the icons of apex's
/// verbs (its ×, its copy, undo and save), the tools' words, and the
/// tag's own text -- is drawn in the window that has the keys and in a
/// tag the pointer is on, and nowhere else; its room is kept, so
/// nothing in a tag moves as it comes and goes. (The verbs alone gone
/// left a gap before a `Look` that stood there for no reason.) What
/// says what the window is and how it stands (its handle, its name,
/// its lenses, its status's pill) is drawn as ever.
///
/// Its scrollbar: the bar, and nothing on it -- no ticks where a Look's
/// word is, and no mark for a command that failed, which without this
/// is drawn in every window; they come with the pointer into the lane,
/// as the outline's other marks do.
///
/// A text nobody has named, in a window folded to its tag, is called
/// by how it starts, and not `untitled` and its directory, which a row
/// of such windows all say alike (`Source::alias`). And a folded window's tag is a step nearer
/// the ground its card is on (`text_element`'s `FOLDED_BACK`). Both
/// until the pointer is on the tag, as the rest.
///
/// An experiment: off until chosen; kept in the `quietwindows` state
/// file (`quiettags`, when it was the tag alone: still read).
static QUIET_WINDOWS: AtomicBool = AtomicBool::new(false);

pub fn quiet_windows() -> bool {
    QUIET_WINDOWS.load(Ordering::Relaxed)
}

pub fn set_quiet_windows(on: bool) {
    QUIET_WINDOWS.store(on, Ordering::Relaxed);
    keep("quietwindows", on);
    // (the name it had: not left to turn it on again)
    let _ = std::fs::remove_file(crate::shell::state_file().with_file_name("quiettags"));
}

/// Settings ▸ Behaviour, a window's name glowing: what a tag sets in
/// its stronger face -- the window's name, or its label -- has a soft
/// light about its letters, the accent on a dark tag and white on a
/// light one (`text_element`'s `paint_glyphs`), in the window with the
/// keys and no other (`Source::keyed`): light is where the user is, as
/// the caret's is. An experiment: off until chosen; kept in the
/// `nameglow` state file.
static NAME_GLOW: AtomicBool = AtomicBool::new(false);

pub fn name_glow() -> bool {
    NAME_GLOW.load(Ordering::Relaxed)
}

pub fn set_name_glow(on: bool) {
    NAME_GLOW.store(on, Ordering::Relaxed);
    keep("nameglow", on);
}

/// Settings ▸ Behaviour, the stash as one pill: the windows put away
/// are, bunched, the latest one's card alone -- flat, on a pill as a
/// process's is, with how many more are under it -- where they were a
/// hand of cards with a shadow. Fanned out they are as ever, without
/// the shadows. An experiment: off until chosen; kept in the
/// `flatstash` state file.
static FLAT_STASH: AtomicBool = AtomicBool::new(false);

pub fn flat_stash() -> bool {
    FLAT_STASH.load(Ordering::Relaxed)
}

pub fn set_flat_stash(on: bool) {
    FLAT_STASH.store(on, Ordering::Relaxed);
    keep("flatstash", on);
}

/// A choice that is on or off, kept in state file `name`.
fn keep(name: &str, on: bool) {
    let p = crate::shell::state_file().with_file_name(name);
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(p, if on { "on\n" } else { "off\n" });
}

pub fn set_smooth_caret(on: bool) {
    SMOOTH_CARET.store(on, Ordering::Relaxed);
    let p = crate::shell::state_file().with_file_name("smoothcaret");
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(p, if on { "on\n" } else { "off\n" });
}

/// View ▸ Layout Animations: windows and columns glide to their places,
/// a window opening down from its top, the pointer riding along with the
/// window it goes to (`glide.rs`) -- the layout's own moves, the most
/// common in a session. Off, they are there at once. Off until chosen;
/// kept in the `layoutanim` state file.
static ANIMATE_LAYOUT: AtomicBool = AtomicBool::new(false);

pub fn animate_layout() -> bool {
    ANIMATE_LAYOUT.load(Ordering::Relaxed)
}

pub fn set_animate_layout(on: bool) {
    ANIMATE_LAYOUT.store(on, Ordering::Relaxed);
    let p = crate::shell::state_file().with_file_name("layoutanim");
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(p, if on { "on\n" } else { "off\n" });
}

/// Settings ▸ Behaviour: what apex's full screen (⌘;) is. On, a
/// window in it leaves full screen when another app comes in front,
/// for its own frame, and stays there when apex returns: a one-way
/// door, the user's to go through again (`Acme::window_activated`). Off until chosen; kept in the `fullfront` state
/// file.
static FULL_IN_FRONT: AtomicBool = AtomicBool::new(false);

pub fn full_in_front() -> bool {
    FULL_IN_FRONT.load(Ordering::Relaxed)
}

pub fn set_full_in_front(on: bool) {
    FULL_IN_FRONT.store(on, Ordering::Relaxed);
    let p = crate::shell::state_file().with_file_name("fullfront");
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(p, if on { "on\n" } else { "off\n" });
}

pub fn contrast() -> bool {
    CONTRAST.load(Ordering::Relaxed)
}

pub fn set_contrast(on: bool) {
    CONTRAST.store(on, Ordering::Relaxed);
    let p = crate::shell::state_file().with_file_name("contrast");
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(p, if on { "on\n" } else { "off\n" });
}

/// The choice of last time, applied.
pub fn load() {
    let side = std::fs::read_to_string(crate::shell::state_file().with_file_name("sidebar")).map(|s| s.trim() == "shown").unwrap_or(false);
    SIDEBAR.store(side, Ordering::Relaxed);
    let contrast = std::fs::read_to_string(crate::shell::state_file().with_file_name("contrast")).map(|s| s.trim() != "off").unwrap_or(true);
    CONTRAST.store(contrast, Ordering::Relaxed);
    let blink = std::fs::read_to_string(crate::shell::state_file().with_file_name("blink")).map(|s| s.trim() != "off").unwrap_or(true);
    BLINK.store(blink, Ordering::Relaxed);
    let notifications = std::fs::read_to_string(crate::shell::state_file().with_file_name("notifications")).map(|s| s.trim() != "off").unwrap_or(true);
    NOTIFICATIONS.store(notifications, Ordering::Relaxed);
    let smooth = std::fs::read_to_string(crate::shell::state_file().with_file_name("smoothcaret")).map(|s| s.trim() == "on").unwrap_or(false);
    SMOOTH_CARET.store(smooth, Ordering::Relaxed);
    let icons = std::fs::read_to_string(crate::shell::state_file().with_file_name("tagicons")).map(|s| s.trim() == "on").unwrap_or(false);
    TAG_ICONS.store(icons, Ordering::Relaxed);
    let on = |name: &str| std::fs::read_to_string(crate::shell::state_file().with_file_name(name)).map(|s| s.trim() == "on").unwrap_or(false);
    let quiet = std::fs::read_to_string(crate::shell::state_file().with_file_name("quietwindows")).map(|s| s.trim() == "on").unwrap_or_else(|_| on("quiettags"));
    QUIET_WINDOWS.store(quiet, Ordering::Relaxed);
    FLAT_STASH.store(on("flatstash"), Ordering::Relaxed);
    NAME_GLOW.store(on("nameglow"), Ordering::Relaxed);
    let layout = std::fs::read_to_string(crate::shell::state_file().with_file_name("layoutanim")).map(|s| s.trim() == "on").unwrap_or(false);
    ANIMATE_LAYOUT.store(layout, Ordering::Relaxed);
    let front = std::fs::read_to_string(crate::shell::state_file().with_file_name("fullfront")).map(|s| s.trim() == "on").unwrap_or(false);
    FULL_IN_FRONT.store(front, Ordering::Relaxed);
    let pal = std::fs::read_to_string(crate::shell::state_file().with_file_name("palette")).unwrap_or_default();
    // one no longer offered (Alabaster, Xcode, GitHub, Nova, rsms): Apex's
    let pal = pal.trim();
    if let Some(i) = PALETTES.iter().position(|p| p.word() == pal) {
        PALETTE.store(i as u8, Ordering::Relaxed);
    }
    let m = match std::fs::read_to_string(file()).map(|s| s.trim().to_string()).as_deref() {
        Ok("dark") => Mode::Dark,
        Ok("light") => Mode::Light,
        _ => Mode::System,
    };
    MODE.store(match m { Mode::Light => 0, Mode::Dark => 1, Mode::System => 2 }, Ordering::Relaxed);
}

fn save(m: Mode) {
    let p = file();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(p, match m { Mode::Light => "light\n", Mode::Dark => "dark\n", Mode::System => "system\n" });
}

#[cfg(test)]
mod default_tests {
    use super::*;

    #[test]
    fn a_tags_head_is_a_step_toward_the_paper_from_its_bar_and_acmes_is_not() {
        let light = |c: u32| ((c >> 16) & 0xFF) * 299 + ((c >> 8) & 0xFF) * 587 + (c & 0xFF) * 114;
        for p in PALETTES {
            for dark in [false, true] {
                let t = of(p, dark);
                let Some(head) = t.tag_head() else {
                    assert!(t.acme, "{}", p.title());
                    continue;
                };
                let said = format!("{} {dark}: {head:06X} on {:06X}, paper {:06X}, selected {:06X}", p.title(), t.tag_bg, t.body_bg, t.tag_sel);
                assert!(!t.acme, "{said}");
                if dark {
                    // darker than the bar, and not the paper: as far
                    // from each as can be told
                    assert!(light(head) < light(t.tag_bg) && light(head) > light(t.body_bg), "{said}");
                    assert!(ratio(head, t.tag_bg) >= 1.15 && ratio(head, t.body_bg) >= 1.15, "{said}");
                    // what is selected there lighter than it, as in a
                    // body, and seen
                    assert!(light(t.tag_sel) > light(head) && ratio(t.tag_sel, head) >= 1.5, "{said}");
                } else {
                    // lighter, and not by so much that the bar is lost
                    assert!(light(head) > light(t.tag_bg) && head != 0xFF_FFFF, "{said}");
                    assert!(light(t.tag_sel) < light(head), "{said}");
                }
            }
        }
    }

    #[test]
    fn the_defaults_are_classic_and_the_systems() {
        assert_eq!(PALETTES[DEFAULT_PALETTE as usize], Palette::Classic);
        assert_eq!(Palette::Classic.title(), "Apex");
        assert_eq!(MODE.load(Ordering::Relaxed), 2, "the system's appearance");
    }

    /// `c` as a deuteranope (or, `prot`, a protanope) sees it (Machado,
    /// Oliveira and Fernandes's matrices, severity 1) or as it is, in
    /// CIELAB.
    #[derive(Clone, Copy, Debug)]
    enum Eye {
        Whole,
        Deut,
        Prot,
    }
    const EYES: [Eye; 3] = [Eye::Whole, Eye::Deut, Eye::Prot];

    fn seen_by(c: u32, eye: Eye) -> [f64; 3] {
        let m: [[f64; 3]; 3] = match eye {
            Eye::Whole => [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            Eye::Deut => [[0.367322, 0.860646, -0.227968], [0.280085, 0.672501, 0.047413], [-0.011820, 0.042940, 0.968881]],
            Eye::Prot => [[0.152286, 1.052583, -0.204868], [0.114503, 0.786281, 0.099216], [-0.003882, -0.048116, 1.051998]],
        };
        let lin = |v: u32| {
            let v = v as f64 / 255.;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        let rgb = [lin((c >> 16) & 255), lin((c >> 8) & 255), lin(c & 255)];
        let s: Vec<f64> = m.iter().map(|row| row.iter().zip(rgb).map(|(m, v)| m * v).sum::<f64>().clamp(0., 1.)).collect();
        let (x, y, z) = (0.4124 * s[0] + 0.3576 * s[1] + 0.1805 * s[2], 0.2126 * s[0] + 0.7152 * s[1] + 0.0722 * s[2], 0.0193 * s[0] + 0.1192 * s[1] + 0.9505 * s[2]);
        let f = |t: f64| if t > 0.008856 { t.cbrt() } else { 7.787 * t + 16. / 116. };
        let (fx, fy, fz) = (f(x / 0.95047), f(y), f(z / 1.08883));
        [116. * fy - 16., 500. * (fx - fy), 200. * (fy - fz)]
    }

    fn apart_to(a: u32, b: u32, eye: Eye) -> f64 {
        let (a, b) = (seen_by(a, eye), seen_by(b, eye));
        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
    }

    /// Apart to a deuteranope.
    fn apart(a: u32, b: u32) -> f64 {
        apart_to(a, b, Eye::Deut)
    }

    /// Apart to whoever sees the two nearest: whole, deuteranope, protanope.
    fn apart_to_all(a: u32, b: u32) -> f64 {
        EYES.iter().map(|&e| apart_to(a, b, e)).fold(f64::INFINITY, f64::min)
    }

    fn name(p: Palette, dark: bool) -> String {
        format!("{} {}", p.title(), if dark { "dark" } else { "light" })
    }

    /// Every palette but acme's, light and dark.
    fn ours() -> impl Iterator<Item = (Palette, bool, &'static Theme)> {
        PALETTES.into_iter().filter(|&p| p != Palette::Acme).flat_map(|p| [false, true].map(|dark| (p, dark, of(p, dark))))
    }

    /// The reader is colour-blind: in every palette offered, light and
    /// dark, B2's sweep and B3's stay apart under a deuteranopia
    /// simulation, and so do the terminal's red and green (orange and
    /// teal, as apex keeps them). Acme alone is acme's own red and green,
    /// kept as acme has them for a reader who needs its contrast. And in
    /// every palette but acme's the terminal's six hues, and the six
    /// bright ones, are each 15 or more from every other as they are
    /// drawn (after the contrast's correction on the palette's paper), to
    /// a deuteranope, a protanope and anyone: `ls` and `git status` tell
    /// their things apart by them.
    #[test]
    fn every_palette_keeps_its_sweeps_and_its_terminals_hues_apart() {
        const HUES: [&str; 6] = ["red", "green", "yellow", "blue", "magenta", "cyan"];
        for p in PALETTES {
            for dark in [false, true] {
                let t = of(p, dark);
                let sweeps = apart(t.exec_hl, t.look_hl);
                if p != Palette::Acme {
                    assert!(sweeps >= 60., "{}: B2 and B3 {sweeps:.0} apart", name(p, dark));
                }
                let ansi = apart(t.ansi[1], t.ansi[2]);
                assert!(ansi >= 40., "{}: red and green {ansi:.0} apart", name(p, dark));
                if p == Palette::Acme {
                    continue;
                }
                for (first, which) in [(1, ""), (9, "bright ")] {
                    let drawn: Vec<u32> = (0..6).map(|i| crate::contrast::correct(t.ansi[first + i], t.body_bg, t)).collect();
                    for i in 0..6 {
                        assert!(crate::contrast::legible(drawn[i], t.body_bg), "{}: {which}{} {:06x} on its paper", name(p, dark), HUES[i], drawn[i]);
                        for j in i + 1..6 {
                            let d = apart_to_all(drawn[i], drawn[j]);
                            assert!(d >= 15., "{}: {which}{} and {} {d:.1} apart", name(p, dark), HUES[i], HUES[j]);
                        }
                    }
                }
            }
        }
    }

    /// WCAG AA in every palette but acme's, light and dark, by the
    /// formulas the drawing code draws with: what is read 4.5 to 1 on
    /// what it lies on, what is a mark 3 to 1.
    #[test]
    fn everything_read_is_4_5_to_1_on_its_ground_and_every_mark_3_to_1() {
        for (p, dark, t) in ours() {
            let who = name(p, dark);
            let text = |what: &str, ink: u32, on: u32| assert!(ratio(ink, on) >= TEXT, "{who}: {what} {ink:06x} on {on:06x} is {:.2}", ratio(ink, on));
            let mark = |what: &str, ink: u32, on: u32| assert!(ratio(ink, on) >= MARK, "{who}: {what} {ink:06x} on {on:06x} is {:.2}", ratio(ink, on));
            let ground = t.ground_in(dark);
            let hover = step_in(t.strip, 1, dark);
            let chosen = crate::sidebar::chosen_row(dark);

            // a tag's commands: the words of a column's tag and the top
            // row on the ground, the verbs' icons there and in a window's
            // tag; at rest, and stronger under the pointer
            for under in [t.tag_bg, ground] {
                let (marks, words) = t.tag_inks(under, false);
                let (marks_on, words_on) = t.tag_inks(under, true);
                text("a tag's words at rest", words, under);
                mark("a tag's icons at rest", marks, under);
                assert!(ratio(words_on, under) >= ratio(words, under) * 1.5, "{who}: a tag's words come up under the pointer");
                assert!(ratio(marks_on, under) >= ratio(marks, under) * 1.5, "{who}: a tag's icons come up under the pointer");
            }

            // the secondary ink wherever it is written
            for (what, on) in [("paper", t.body_bg), ("tag", t.tag_bg), ("ground", ground), ("sidebar", t.strip), ("sidebar's hovered row", hover), ("sidebar's chosen row", chosen), ("empty column", t.column)] {
                text(&format!("the secondary ink on the {what}"), t.text_dim, on);
            }
            // a popover's secondary words, on it and on its hovered row,
            // and a chosen row's on its wash
            text("a popover's secondary words", t.panel_dim, t.panel_bg);
            text("a popover's secondary words on a hovered row", t.panel_dim, t.panel_hover);
            for exec in [true, false] {
                let (wash, ink) = t.sweep_in(exec, dark);
                text("a sweep's ink on its wash", ink, wash);
                text("a chosen row's secondary words", t.sweep_dim_in(exec, dark), wash);
            }

            // the title bar: the host, a process's pill, a label's chip
            text("the host's crumb", t.quiet(ground, 0.35), ground);
            for under in [t.tag_bg, ground] {
                let pill = t.chip(under, 0.9);
                text("a pill's name", t.chip_ink(), pill);
                text("a pill's count", t.pill_count(under), pill);
                mark("a pill's ×", t.quiet(under, 0.3), pill);
            }
            mark("the processes' chevron", t.quiet(ground, 0.4), ground);
            text("a label on its chip", t.chip_ink(), t.chip(t.tag_bg, crate::text_element::LABEL_CHIP));

            // a status's pill filled as its work goes on: its words on
            // both parts, and the parts told apart
            let under = t.tag_head().unwrap_or(t.tag_bg);
            let (full, empty) = (t.pill_fill(under), t.chip(under, 0.9));
            text("a status's words on its fill", t.text, full);
            text("a status's words before its fill", t.text, empty);
            let apart = apart_to_all(full, empty);
            assert!(apart >= 12., "{who}: a pill's fill is {apart:.1} from the rest of it");

            // a session's initial on its disc
            for disc in [t.accent, crate::sidebar::avatar_idle(dark)] {
                text("an avatar's initial", t.initial_ink(disc), disc);
            }

            // the carets on a text and a tag: where the keys go the
            // stronger, blinking or still (the accent)
            for under in [t.body_bg, t.tag_bg] {
                mark("a caret the keys do not go to", t.caret_idle(), under);
                mark("the keys' caret", t.accent, under);
                assert!(ratio(t.accent, under) > ratio(t.caret_idle(), under) * 1.1, "{who}: the keys' caret is the stronger on {under:06x}: {:.2} and {:.2}", ratio(t.accent, under), ratio(t.caret_idle(), under));
            }

            // the handles' dots on the tag and in the sidebar, and a
            // notification's halo by its rim
            let (disc, rim) = t.halo(dark);
            for under in [t.tag_bg, t.strip] {
                mark("a stale handle", t.stale, under);
                mark("a modified handle", t.dirty, under);
                mark("a live handle", t.accent, under);
                mark("a clean handle", t.text_dim, under);
                mark("a halo's rim", mix(under, t.accent, rim), under);
                assert!(ratio(mix(under, t.accent, disc), under) < 2.5, "{who}: a halo's disc is pale");
            }
        }
    }

    /// A look's marks are seen -- 15 from the paper to every eye, the
    /// ink reading on them -- and are not taken for the selection or for
    /// B3's sweep (10 from each), nor that sweep for the selection.
    #[test]
    fn a_looks_marks_stand_off_the_paper_the_selection_and_the_sweep() {
        for (p, dark, t) in ours() {
            let who = name(p, dark);
            let m = t.look_mark_in(dark);
            let (wash, _) = t.sweep_in(false, dark);
            assert!(apart_to_all(m, t.body_bg) >= 15., "{who}: marks {:.1} from the paper", apart_to_all(m, t.body_bg));
            assert!(apart_to_all(m, t.body_sel) >= 10., "{who}: marks {:.1} from the selection", apart_to_all(m, t.body_sel));
            assert!(apart_to_all(m, wash) >= 10., "{who}: marks {:.1} from B3's wash", apart_to_all(m, wash));
            assert!(apart_to_all(wash, t.body_sel) >= 10., "{who}: B3's wash {:.1} from the selection", apart_to_all(wash, t.body_sel));
            assert!(ratio(t.text, m) >= TEXT, "{who}: the ink on a mark");
            assert!(ratio(t.text, t.body_sel) >= TEXT, "{who}: the ink on the selection");
        }
    }

    /// A scrollbar in every palette, light and dark, on the paper and on
    /// a page's ground: its track a hairline that is seen and no more
    /// (1.3 to 2 from its ground -- 1.4 on light and 1.6 on dark, 1.8 in
    /// acme's black); its bar a mark at rest (3 to 1) and plainly
    /// darker in use; and a Look's tick a mark there too, 20 or more
    /// from the bar it may lie across to every eye, and 15 from an
    /// outline's stop -- which is a circle besides, where a tick is a
    /// line: the two are not told apart by their hue.
    #[test]
    fn a_scrollbars_track_is_quiet_its_bar_a_mark_and_a_looks_tick_reads_over_both() {
        for p in PALETTES {
            for dark in [false, true] {
                let t = of(p, dark);
                for (on, g) in [("the paper", t.body_bg), ("a page's ground", t.column)] {
                    let who = format!("{} on {on}", name(p, dark));
                    let (track, rest, full) = t.lane_inks(g);
                    let r = ratio(track, g);
                    assert!((1.3..=2.).contains(&r), "{who}: the track {track:06x} is {r:.2}");
                    assert!(ratio(rest, g) >= MARK, "{who}: the bar at rest {rest:06x} is {:.2}", ratio(rest, g));
                    assert!(ratio(full, g) >= ratio(rest, g) * 1.3, "{who}: the bar in use {:.2}, at rest {:.2}", ratio(full, g), ratio(rest, g));
                    let tick = t.look_tick_in(dark);
                    assert!(ratio(tick, g) >= MARK, "{who}: a tick {tick:06x} is {:.2}", ratio(tick, g));
                    for (what, ink) in [("the bar in use", full), ("the bar at rest", rest)] {
                        assert!(apart_to_all(tick, ink) >= 20., "{who}: a tick is {:.1} from {what}", apart_to_all(tick, ink));
                    }
                    // the wash the places have in the body would be no
                    // line to see
                    assert!(ratio(t.look_mark_in(dark), g) < 2., "{who}: the body's wash is pale");
                }
            }
        }
    }

    /// What failed is a mark in a lane in every palette, light and
    /// dark, on the paper and on a page's ground: a stop beside its
    /// line and a stack's sliver in the failed tone are 3 to 1 there.
    #[test]
    fn what_failed_reads_in_a_lane() {
        for p in PALETTES {
            for dark in [false, true] {
                let t = of(p, dark);
                for (on, g) in [("the paper", t.body_bg), ("a page's ground", t.column)] {
                    let who = format!("{} on {on}", name(p, dark));
                    assert!(ratio(t.tone_failed, g) >= MARK, "{who}: a failure is {:.2}", ratio(t.tone_failed, g));
                }
            }
        }
    }

    /// The reader is red-green colour-blind, and a status's dot says why
    /// it wants the user by its colour alone (`activity`): so in every
    /// palette, light and dark, the three tones -- needs you, done,
    /// failed -- are 30 or more apart in CIELAB, each from each, to a
    /// deuteranope, a protanope and anyone, and 8 or more apart in
    /// lightness (L*) to each of them, which is what tells the gold from
    /// the red when both are yellows. And each is a mark on every ground
    /// a dot is drawn on -- the sidebar, its row under the pointer and
    /// its chosen row, a tag, the paper, a popover: 3 to 1 there, and 20
    /// or more from it to every eye. (Acme by night is acme by day but
    /// for the chosen row, which no ink of acme's reads on: its tones
    /// are held to its own grounds.)
    #[test]
    fn the_tones_are_three_to_a_deuteranope_on_every_ground() {
        const APART: f64 = 30.;
        const LIGHTNESS: f64 = 8.;
        const OFF_THE_GROUND: f64 = 20.;
        for p in PALETTES {
            for dark in [false, true] {
                let t = of(p, dark);
                let who = name(p, dark);
                let tones = [("needs you", t.tone_needs), ("done", t.tone_done), ("failed", t.tone_failed)];
                assert_eq!(tones.map(|(_, c)| c), [crate::activity::Tone::Needs, crate::activity::Tone::Done, crate::activity::Tone::Failed].map(|x| t.tone(x)));
                for i in 0..3 {
                    for j in i + 1..3 {
                        let ((a, x), (b, y)) = (tones[i], tones[j]);
                        for eye in EYES {
                            let d = apart_to(x, y, eye);
                            assert!(d >= APART, "{who}: {a} {x:06x} and {b} {y:06x} are {d:.1} apart to {eye:?}");
                            let l = (seen_by(x, eye)[0] - seen_by(y, eye)[0]).abs();
                            assert!(l >= LIGHTNESS, "{who}: {a} {x:06x} and {b} {y:06x} are {l:.1} apart in lightness to {eye:?}");
                        }
                    }
                }
                let mut grounds = vec![("the sidebar", t.strip), ("the sidebar's hovered row", step_in(t.strip, 1, dark)), ("a tag", t.tag_bg), ("the paper", t.body_bg), ("a popover", t.panel_bg)];
                if p != Palette::Acme || !dark {
                    grounds.push(("the sidebar's chosen row", crate::sidebar::chosen_row(dark)));
                }
                for (what, c) in tones {
                    for &(on, g) in &grounds {
                        assert!(ratio(c, g) >= MARK, "{who}: {what} {c:06x} on {on} {g:06x} is {:.2}", ratio(c, g));
                        let d = apart_to_all(c, g);
                        assert!(d >= OFF_THE_GROUND, "{who}: {what} {c:06x} is {d:.1} from {on} {g:06x}");
                    }
                }
                // the gold the lightest of the three, the blue under it,
                // the red darkest: to every eye
                for eye in EYES {
                    let l = |c: u32| seen_by(c, eye)[0];
                    assert!(l(t.tone_needs) > l(t.tone_done) && l(t.tone_done) > l(t.tone_failed), "{who}: gold, blue, red from light to dark to {eye:?}");
                }
            }
        }
    }

    /// Acme is left as acme has it: its palette, and every ink the
    /// others' were moved from, to the colour.
    #[test]
    fn acme_draws_as_it_did() {
        let t = &ACME;
        assert!(t.acme);
        assert_eq!((t.text_dim, t.panel_dim, t.stale, t.dirty, t.body_sel, t.look_hl), (0x000000, 0x444444, 0xC79A00, 0x000099, 0xEEEE9E, 0x006600));
        assert_eq!(t.ansi, [0x24292F, 0xB35900, 0x0550AE, 0x4D2D00, 0x0969DA, 0x8250DF, 0x1B7C83, 0x6E7781, 0x57606A, 0x8A4600, 0x0969DA, 0x633C01, 0x218BFF, 0xA475F9, 0x3192AA, 0x8C959F]);
        // (ground, a tag's commands at rest and hovered on it, the crumb, a pill's × and count, the marks, B2's sweep, B3's, the halo)
        for (dark, ground, rest, hovered, crumb, x, mark, b2, b3, halo) in [
            (false, 0xDAEDED, 0x6D7777, 0x2C2F2F, 0x4C5353, 0x414747, 0xEDF4DA, (0xF5E0CE, 0x880000), (0xE0EDCE, 0x005200), (0.22, 0.)),
            (true, 0xB8B8A8, 0x5C5C54, 0x252522, 0x40403B, 0x373732, 0xD4E5C2, (0xE0A396, 0xDF9E9E), (0xA3C896, 0x9EC59E), (0.30, 0.)),
        ] {
            assert_eq!(t.ground_in(dark), ground);
            assert_eq!((t.tag_inks(ground, false), t.tag_inks(ground, true)), ((rest, rest), (hovered, hovered)));
            assert_eq!((t.tag_inks(t.tag_bg, false), t.tag_inks(t.tag_bg, true)), ((0x758080, 0x758080), (0x2F3333, 0x2F3333)));
            assert_eq!((t.quiet(ground, 0.35), t.quiet(ground, 0.3), t.pill_count(ground)), (crumb, x, crumb));
            assert_eq!((t.chip_ink(), t.chip(ground, 0.9), t.chip(t.tag_bg, crate::text_element::LABEL_CHIP)), (0x000000, if dark { 0xA6A697 } else { 0xC4D5D5 }, 0xC9DBDB));
            assert_eq!((t.look_mark_in(dark), t.sweep_in(true, dark), t.sweep_in(false, dark), t.halo(dark)), (mark, b2, b3, halo));
            assert_eq!((t.initial_ink(t.accent), t.initial_ink(crate::sidebar::avatar_idle(dark))), (0xFFFFFF, 0xFFFFFF));
            assert_eq!(t.sweep_dim_in(true, dark), mix(b2.1, t.panel_bg, 0.3));
        }
    }
}
