//! The tools menu on B4: libdraw's `menuhit` (plan9port
//! `src/libdraw/menuhit.c`), as acme in mariusae/plan9port pops it up on
//! a window -- in menuhit's ways: up while the button is held, the item
//! under the pointer highlighted and none outside, run when the button
//! comes up over it; the last one chosen remembered, and the menu opened
//! so that it sits under the pointer, which is landed on it, so a click
//! alone repeats it; past 25 items, a part of them and a lane to scroll
//! them by. What it looks like is the app's other menus': a panel, its
//! rows in the interface's face, each centred; the item under the
//! pointer in B2's colours -- a faint wash, its text, a bar at the row's
//! left -- as choosing one is running it, as B2 is. It fades in where it
//! opens, and when an item is chosen the item blinks and the menu fades
//! out (the command runs at once; that is only how the menu goes).
//!
//! The current hit list's items, under a hairline, are places to go to,
//! as B3 goes: the one under the pointer is in B3's blue, and let go it
//! does not blink -- nothing B3 takes does -- but goes with the menu, at
//! once and quickly, the pointer being at the place already.

use apex_core::tiling::Rect;
use apex_core::WindowId;

/// A row's height.
pub const ROW_H: i32 = crate::shell::POPOVER_ROW_H as i32;
#[cfg(test)]
pub const IH: i32 = ROW_H;
/// Above the first row and below the last.
pub const PAD_Y: i32 = crate::shell::POPOVER_PAD as i32;
/// The rows, in from the menu's sides.
pub const INSET: i32 = crate::shell::POPOVER_PAD as i32;
/// From the menu's edge to the widest item's text: the row's inset and
/// its room each side of the words.
pub const MARGIN: i32 = INSET + 14;
/// No narrower than this.
pub const MIN_W: i32 = 120;
pub const MAXUNSCROLL: i32 = 25; // maximum #entries before scrolling turns on
pub const NSCROLL: i32 = 20; // number entries in scrolling part
/// The scrolling lane, down the right while there is one.
pub const SCROLLWID: i32 = 12;

/// The room between the window's verbs and the hit list's, a hairline
/// down its middle.
pub const GAP: i32 = 9;

/// Before a hit list's item: its chevron, and the room after it.
pub const CHEVRON_W: i32 = 12;
pub const CHEVRON_GAP: i32 = 6;

/// A row: the word it runs, what it reads, what is said beside that, and
/// whether there is nothing for it to do now.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Item {
    pub word: String,
    /// What it reads, where that is not its word: the place it goes to.
    pub says: Option<String>,
    pub note: Option<String>,
    pub dim: bool,
    /// The hit list's: gone to, as by B3, not run. Set from the left,
    /// after its chevron, or the room of one.
    pub go: bool,
    pub icon: Option<&'static str>,
}

impl Item {
    pub fn label(&self) -> &str {
        self.says.as_deref().unwrap_or(&self.word)
    }

    /// The row as it is measured: what it reads, and what is beside it.
    pub fn text(&self) -> String {
        match &self.note {
            Some(n) => format!("{}  {n}", self.label()),
            None => self.label().into(),
        }
    }

    /// What is before its words.
    pub fn lead(&self) -> i32 {
        if self.go { CHEVRON_W + CHEVRON_GAP } else { 0 }
    }
}

/// `place` in about `room` runes, as a path is cut anywhere: no column,
/// and its leading folders behind `⋯/`, the fewest that make it fit --
/// then its name's start. The line is always whole.
pub fn contracted(place: &str, room: usize) -> String {
    let mut parts = place.rsplitn(3, ':');
    let (last, mid, rest) = (parts.next().unwrap_or(""), parts.next(), parts.next());
    let number = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    let (path, line) = match (rest, mid) {
        (Some(p), Some(l)) if number(l) && number(last) => (p, l),
        _ => place.rsplit_once(':').unwrap_or((place, "")),
    };
    let line = if line.is_empty() { String::new() } else { format!(":{line}") };
    let room = room.saturating_sub(line.chars().count());
    let len = |s: &str| s.chars().count();
    if len(path) <= room {
        return format!("{path}{line}");
    }
    let (mut tail, mut cut) = (path, false);
    while let Some((_, t)) = tail.split_once('/').filter(|(_, t)| !t.is_empty()) {
        (tail, cut) = (t, true);
        if len(tail) + 2 <= room {
            return format!("⋯/{tail}{line}");
        }
    }
    // a name too long by itself
    let lead = if cut { "⋯/" } else { "" };
    let keep = room.saturating_sub(lead.chars().count() + 1).max(1);
    let end: String = tail.chars().skip(len(tail).saturating_sub(keep)).collect();
    format!("{lead}…{end}{line}")
}

impl From<String> for Item {
    fn from(word: String) -> Item {
        Item { word, says: None, note: None, dim: false, go: false, icon: None }
    }
}

#[derive(Clone)]
pub struct Menu {
    pub window: WindowId,
    pub items: Vec<Item>,
    /// The first item under the hairline: the current hit list's
    /// (`Acme::hit_items`). None: there is none, or nothing over it.
    pub split: Option<i32>,
    /// The whole menu (row coordinates).
    pub menur: Rect,
    /// The rows: the highlight's width, the rows' height.
    pub textr: Rect,
    pub scrollr: Rect,
    pub scrolling: bool,
    pub nitemdrawn: i32,
    /// The first item drawn (scrolling).
    pub off: i32,
    /// The highlighted item, relative to `off`; -1 for none.
    pub lasti: i32,
    pub ih: i32,
}

/// The face the items are set (and measured) in: the interface's, as
/// the app's other menus have it.
pub fn face() -> crate::text_element::FontSpec {
    let mut fs = crate::text_element::font_for(false);
    fs.font = gpui::font(crate::fonts::ui());
    fs.font.weight = crate::fonts::weight(gpui::FontWeight::NORMAL);
    fs.size = gpui::px(crate::shell::POPOVER_TEXT);
    fs
}

impl Menu {
    /// The menu for `items` (the widest `maxwid` across), its rows `ih`
    /// high, a hairline over the one at `split`, `checked` the one
    /// chosen last, opened at `(mx, my)` in
    /// `screen`: that item under the pointer, the menu centred across it
    /// and kept on the screen.
    pub fn place(window: WindowId, items: Vec<Item>, split: Option<usize>, checked: Option<usize>, maxwid: i32, ih: i32, (mx, my): (i32, i32), screen: Rect) -> Menu {
        let ih = ih.max(1);
        let nitem = items.len() as i32;
        let lasthit = checked.unwrap_or(0) as i32;
        let split = split.map(|s| s as i32).filter(|s| *s > 0 && *s < nitem);
        let gap = if split.is_some() { GAP } else { 0 };
        let screenitem = ((screen.dy() - 2 * PAD_Y - 10 - gap) / ih).max(1);
        let (scrolling, nitemdrawn, off) = if nitem > MAXUNSCROLL || nitem > screenitem {
            let n = NSCROLL.min(screenitem).max(1);
            (true, n, (lasthit - n / 2).clamp(0, (nitem - n).max(0)))
        } else {
            (false, nitem, 0)
        };
        let lasti = lasthit - off;
        let w = (MARGIN + maxwid + MARGIN).max(MIN_W) + if scrolling { SCROLLWID } else { 0 };
        let h = 2 * PAD_Y + nitemdrawn * ih + gap;
        let x0 = (mx - w / 2).min(screen.x1 - w).max(screen.x0);
        let over = if split.is_some_and(|s| lasthit >= s) { gap } else { 0 };
        let y0 = (my - (PAD_Y + lasti * ih + over + ih / 2)).min(screen.y1 - h).max(screen.y0);
        let menur = Rect::new(x0, y0, x0 + w, y0 + h);
        // the lane and the gap right of it
        let lane = if scrolling { SCROLLWID + 2 } else { 0 };
        let textr = Rect::new(menur.x0 + INSET, menur.y0 + PAD_Y, menur.x1 - INSET - lane, menur.y0 + PAD_Y + nitemdrawn * ih + gap);
        let scrollr = if scrolling { Rect::new(menur.x1 - SCROLLWID - 2, menur.y0 + PAD_Y, menur.x1 - 2, menur.y1 - PAD_Y) } else { Rect::new(0, 0, 0, 0) };
        Menu { window, items, split, menur, textr, scrollr, scrolling, nitemdrawn, off, lasti, ih }
    }

    /// The rectangle of drawn row `i`: what its highlight fills.
    pub fn item_rect(&self, i: i32) -> Rect {
        if i < 0 {
            return Rect::new(0, 0, 0, 0);
        }
        let gap = if self.split.is_some_and(|s| i + self.off >= s) { GAP } else { 0 };
        let y0 = self.textr.y0 + self.ih * i + gap;
        Rect::new(self.textr.x0, y0, self.textr.x1, y0 + self.ih)
    }

    /// Where the hairline is, while it is among the rows drawn.
    pub fn rule(&self) -> Option<i32> {
        let i = self.split? - self.off;
        (i > 0 && i < self.nitemdrawn).then(|| self.textr.y0 + self.ih * i + GAP / 2)
    }

    /// The item the menu was let go on (or has under the pointer).
    pub fn chosen(&self) -> Option<&Item> {
        (self.lasti >= 0).then(|| self.items.get((self.lasti + self.off) as usize)).flatten()
    }

    /// menusel: the drawn row containing (x, y), -1 outside the rows.
    pub fn sel(&self, x: i32, y: i32) -> i32 {
        if !self.textr.contains(x, y) {
            return -1;
        }
        (0..self.nitemdrawn).find(|i| self.item_rect(*i).contains(x, y)).unwrap_or(-1)
    }

    /// The scroll lane's thumb (menuscrollpaint).
    pub fn thumb(&self) -> Rect {
        let nitem = self.items.len() as i32;
        let dy = self.scrollr.dy();
        let mut r = Rect::new(self.scrollr.x0, self.scrollr.y0 + (dy * self.off) / nitem.max(1), self.scrollr.x1, self.scrollr.y0 + (dy * (self.off + self.nitemdrawn)) / nitem.max(1));
        if r.y1 < r.y0 + 14 {
            r.y1 = r.y0 + 14;
        }
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(n: usize) -> Vec<Item> {
        (0..n).map(|i| format!("item{i}").into()).collect()
    }

    const SCREEN: Rect = Rect { x0: 0, y0: 0, x1: 1200, y1: 800 };

    #[test]
    fn the_remembered_item_opens_under_the_pointer() {
        let m = Menu::place(WindowId(1), items(6), None, Some(3), 60, IH, (500, 400), SCREEN);
        let r = m.item_rect(m.lasti);
        assert_eq!(m.lasti, 3);
        assert!(r.contains(500, 400), "{r:?}");
        assert_eq!(m.sel(500, 400), 3, "a click alone takes it again");
        // and the first when nothing is remembered
        let m = Menu::place(WindowId(1), items(6), None, None, 60, IH, (500, 400), SCREEN);
        assert_eq!(m.sel(500, 400), 0);
        // outside the rows, nothing
        assert_eq!(m.sel(m.menur.x0 + 1, m.menur.y0 + 1), -1);
    }

    #[test]
    fn a_menu_is_as_wide_as_its_widest_item_and_stays_on_the_screen() {
        let m = Menu::place(WindowId(1), items(3), None, None, 400, IH, (10, 790), SCREEN);
        assert_eq!(m.menur.dx(), MARGIN + 400 + MARGIN);
        assert!(m.menur.x0 >= 0 && m.menur.y1 <= 800, "{:?}", m.menur);
        // a narrow one is the least width
        assert_eq!(Menu::place(WindowId(1), items(3), None, None, 10, IH, (500, 400), SCREEN).menur.dx(), MIN_W);
    }

    #[test]
    fn past_twenty_five_items_a_part_shows_and_scrolls() {
        let m = Menu::place(WindowId(1), items(40), None, Some(30), 60, IH, (500, 400), SCREEN);
        assert!(m.scrolling);
        assert_eq!(m.nitemdrawn, NSCROLL);
        assert_eq!(m.off + m.lasti, 30, "the remembered one among those drawn");
        assert!(m.item_rect(m.lasti).contains(500, 400));
        assert!(m.scrollr.x0 > m.textr.x1 - 1, "the lane is right of the rows");
    }

    #[test]
    fn a_place_is_cut_by_its_folders_and_keeps_its_line() {
        let c = |p| contracted(p, 24);
        assert_eq!(c("src/lane.rs:12:7"), "src/lane.rs:12", "no column");
        assert_eq!(c("src/lane.rs:12"), "src/lane.rs:12");
        assert_eq!(c("crates/apex-client/src/lane.rs:120"), "⋯/src/lane.rs:120");
        assert_eq!(c("crates/apex/a/lane.rs:120:3"), "⋯/apex/a/lane.rs:120");
        assert_eq!(c("a/the_very_long_name_of_a_file_here.rs:8"), "⋯/…e_of_a_file_here.rs:8");
        assert!(c("a/the_very_long_name_of_a_file_here.rs:123456").chars().count() <= 24);
        assert_eq!(c("the_very_long_name_of_a_file_here.rs:8"), "…ame_of_a_file_here.rs:8");
    }

    #[test]
    fn the_hit_lists_items_are_under_a_hairline_and_open_under_the_pointer_too() {
        let m = Menu::place(WindowId(1), items(6), Some(3), Some(3), 60, IH, (500, 400), SCREEN);
        assert!(m.item_rect(3).contains(500, 400) && m.sel(500, 400) == 3, "{:?}", m.item_rect(3));
        let rule = m.rule().unwrap();
        assert!(m.item_rect(2).y1 <= rule && rule < m.item_rect(3).y0);
        assert_eq!(m.sel(500, rule), -1, "the hairline is no item");
        assert_eq!(m.item_rect(5).y1, m.textr.y1);
        assert_eq!(m.sel(500, m.item_rect(2).y1 - 1), 2);
        // over the hairline, as ever; and with nothing over it, none
        let m = Menu::place(WindowId(1), items(6), Some(3), Some(1), 60, IH, (500, 400), SCREEN);
        assert_eq!(m.sel(500, 400), 1);
        let m = Menu::place(WindowId(1), items(3), Some(0), None, 60, IH, (500, 400), SCREEN);
        assert!(m.rule().is_none() && m.item_rect(2).y1 == m.textr.y1);
        // a long one, scrolled to them
        let m = Menu::place(WindowId(1), items(43), Some(40), Some(41), 60, IH, (500, 600), SCREEN);
        assert!(m.scrolling && m.item_rect(m.lasti).contains(500, 600), "{:?}", m.item_rect(m.lasti));
        assert!(m.item_rect(m.nitemdrawn - 1).y1 <= m.textr.y1);
    }
}
