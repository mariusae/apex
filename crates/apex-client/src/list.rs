//! The list under a picker's field: the one way a cursor moves through
//! rows, which the windows' menu (⌘⇧A), the finder (⌘⇧O), ⌘O, ⌘⇧P and
//! the session picker (⌘T) all have. Each of them had its own once, and
//! no two agreed: one went round at the ends and three stopped, two had
//! page keys, one could not reach its own thirteenth row. What a picker
//! lists, ranks and draws is its own; how its rows are gone through is
//! here, so that it is the same in each.
//!
//! The rules. The cursor stops at the ends: ↓ on the last row stays
//! there, and ⌘↓ or End is the way to the last, ⌘↑ or Home to the first.
//! ↑ ↓, ^P ^N and ⇧Tab Tab move by one, PageUp and PageDown by as many
//! rows as are in view. A row the cursor may not rest on (a heading, a
//! note) is stepped over. The cursor is kept in view by the keys, a
//! heading over it with it; the wheel moves the rows and leaves the
//! cursor where it is; and the pointer chooses the row it is on only
//! when it has moved, so a list that comes up, or scrolls, under a
//! pointer at rest chooses nothing by it.
//!
//! No gpui here: a picker hands over its keys by name and its pointer as
//! two numbers.

/// The rows a palette shows at once. (The windows' menu, a popover,
/// keeps its own.)
pub const ROWS: usize = 12;

/// How far the pointer goes before it has moved: less is a hand at rest
/// on a trackpad, or no movement at all (what is drawn anew under the
/// pointer is told of it as a move).
const MOVED: f32 = 2.;

/// Has the pointer, last at `from`, moved, now it is at `to`?
pub fn moved(from: (f32, f32), to: (f32, f32)) -> bool {
    (from.0 - to.0).abs() >= MOVED || (from.1 - to.1).abs() >= MOVED
}

/// A way the cursor goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Up,
    Down,
    PageUp,
    PageDown,
    First,
    Last,
}

impl Move {
    /// The move a key asks for, if it asks for one: ↑ ↓, ^P ^N, ⇧Tab
    /// Tab; PageUp PageDown; ⌘↑ ⌘↓, Home End.
    pub fn of(key: &str, control: bool, platform: bool, shift: bool) -> Option<Move> {
        Some(match (key, control, platform) {
            ("up", false, true) | ("home", false, false) => Move::First,
            ("down", false, true) | ("end", false, false) => Move::Last,
            ("up", false, false) | ("p", true, false) => Move::Up,
            ("down", false, false) | ("n", true, false) => Move::Down,
            ("tab", false, false) if shift => Move::Up,
            ("tab", false, false) => Move::Down,
            ("pageup", false, false) => Move::PageUp,
            ("pagedown", false, false) => Move::PageDown,
            _ => return None,
        })
    }
}

/// The pickers, by their keys: ⌘⇧A, ⌘⇧O, ⌘O, ⌘⇧P, ⌘T.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Menu,
    Finder,
    Files,
    Commands,
    Sessions,
}

/// Does `key`, pressed with `up` up, put a picker away and bring none?
/// A picker's own key again closes it; any other's brings that other in
/// its place.
pub fn closes(up: Option<Which>, key: Which) -> bool {
    up == Some(key)
}

/// A list's cursor and the rows in view. How many rows there are (`n`),
/// and which the cursor may rest on (`can`), are the picker's to say
/// each time: its rows change under it as it is typed in.
#[derive(Clone, Debug, PartialEq)]
pub struct List {
    pub cursor: usize,
    /// The first row in view.
    pub top: usize,
    /// How many are in view at once.
    rows: usize,
    /// The wheel's turn not yet a whole row.
    wheel: f32,
    /// Where the pointer was when it was last heeded (or first seen).
    seen: Option<(f32, f32)>,
}

impl List {
    pub fn new(rows: usize) -> List {
        List { cursor: 0, top: 0, rows: rows.max(1), wheel: 0., seen: None }
    }

    /// The rows in view, of `n`.
    pub fn view(&self, n: usize) -> std::ops::Range<usize> {
        let top = self.top.min(n);
        top..(top + self.rows).min(n)
    }

    /// The cursor moved as `m` says, and in view.
    pub fn go(&mut self, m: Move, n: usize, can: impl Fn(usize) -> bool) {
        if n == 0 {
            return self.start();
        }
        let at = self.cursor.min(n - 1);
        let after = |from: usize| (from..n).find(|&i| can(i));
        let before = |to: usize| (0..to.min(n)).rev().find(|&i| can(i));
        let to = match m {
            // by one, over what cannot be rested on; at the end, no further
            Move::Up => before(at),
            Move::Down => after(at + 1),
            // by a page: the row a page on or the nearest it, short of
            // the end only when the end cannot be rested on
            Move::PageUp => {
                let t = at.saturating_sub(self.rows);
                before(t + 1).or_else(|| after(t)).filter(|&i| i < at)
            }
            Move::PageDown => {
                let t = (at + self.rows).min(n - 1);
                after(t).or_else(|| before(t + 1)).filter(|&i| i > at)
            }
            Move::First => after(0),
            Move::Last => before(n),
        };
        self.cursor = to.unwrap_or(at);
        self.show(n, can);
    }

    /// The cursor on row `i`, in view: a row gone to outright (the one
    /// it was on, found again where it is now).
    pub fn to(&mut self, i: usize, n: usize, can: impl Fn(usize) -> bool) {
        self.cursor = i.min(n.saturating_sub(1));
        self.show(n, can);
    }

    /// The list anew: the cursor on its first row, the first rows in view.
    pub fn start(&mut self) {
        self.cursor = 0;
        self.top = 0;
        self.wheel = 0.;
    }

    /// The cursor on row `i` with half a view of rows over it: a list
    /// that opens in its middle.
    pub fn open_at(&mut self, i: usize, n: usize) {
        self.cursor = i.min(n.saturating_sub(1));
        self.top = self.cursor.saturating_sub(self.rows / 2);
        self.clamp(n);
    }

    /// The rows changed under the cursor: it stays on the row it was on
    /// (the last, when there are fewer), goes on to one it may rest on
    /// (back, when none is after), and is in view.
    pub fn settle(&mut self, n: usize, can: impl Fn(usize) -> bool) {
        self.cursor = self.cursor.min(n.saturating_sub(1));
        if n > 0 && !can(self.cursor) {
            self.cursor = (self.cursor..n).find(|&i| can(i)).or_else(|| (0..self.cursor).rev().find(|&i| can(i))).unwrap_or(0);
        }
        self.show(n, can);
    }

    /// The cursor brought into view, moving the rows the least that
    /// shows it -- and, where the rows move back to it, what is over it
    /// and cannot be rested on (its heading) with it.
    fn show(&mut self, n: usize, can: impl Fn(usize) -> bool) {
        if self.cursor < self.top {
            self.top = self.cursor;
        } else if self.cursor >= self.top + self.rows {
            self.top = self.cursor + 1 - self.rows;
        }
        while self.top > 0 && self.top + self.rows > self.cursor + 1 && !can(self.top - 1) {
            self.top -= 1;
        }
        self.clamp(n);
    }

    fn clamp(&mut self, n: usize) {
        self.top = self.top.min(n.saturating_sub(self.rows));
    }

    /// The rows in view moved by `by`, the cursor where it is.
    pub fn scroll(&mut self, by: i32, n: usize) {
        self.top = (self.top as i64 + by as i64).max(0) as usize;
        self.clamp(n);
    }

    /// The wheel turned `rows` rows (a part of one, from a trackpad): the
    /// rows in view move by the whole rows it has come to. Whether they
    /// did.
    pub fn wheel(&mut self, rows: f32, n: usize) -> bool {
        self.wheel += rows;
        let whole = self.wheel.trunc() as i32;
        if whole == 0 {
            return false;
        }
        self.wheel -= whole as f32;
        let was = self.top;
        self.scroll(whole, n);
        // (at an end the turn is spent, not kept for the way back)
        self.top != was
    }

    /// The pointer at `at`, over row `i`, which the cursor may rest on:
    /// the row chosen, when the pointer is heeded (`heeds`). Whether the
    /// cursor moved.
    pub fn pointer(&mut self, at: (f32, f32), i: usize) -> bool {
        let was = self.cursor;
        if self.heeds(at) {
            self.cursor = i;
        }
        self.cursor != was
    }

    /// Is the pointer, now at `at`, to be heeded: has it moved since it
    /// last was? The first it is seen it is only seen: a list come up
    /// under it is no choice, and neither are rows the keys or the wheel
    /// move under it.
    pub fn heeds(&mut self, at: (f32, f32)) -> bool {
        let heeded = self.seen.is_some_and(|seen| moved(seen, at));
        if heeded || self.seen.is_none() {
            self.seen = Some(at);
        }
        heeded
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn any(_: usize) -> bool {
        true
    }

    #[test]
    fn the_cursor_stops_at_the_ends_and_the_first_and_last_are_keys_of_their_own() {
        let mut l = List::new(4);
        l.go(Move::Up, 10, any);
        assert_eq!((l.cursor, l.top), (0, 0), "no way round from the first");
        l.go(Move::Last, 10, any);
        assert_eq!((l.cursor, l.top), (9, 6));
        l.go(Move::Down, 10, any);
        assert_eq!((l.cursor, l.top), (9, 6), "nor from the last");
        l.go(Move::First, 10, any);
        assert_eq!((l.cursor, l.top), (0, 0));
        // nothing listed: nowhere to go, and nothing breaks
        for m in [Move::Up, Move::Down, Move::PageUp, Move::PageDown, Move::First, Move::Last] {
            l.go(m, 0, any);
            assert_eq!((l.cursor, l.top), (0, 0));
        }
    }

    #[test]
    fn the_keys_that_move_it_are_the_arrows_the_emacs_pair_tab_and_the_page_keys() {
        let key = |k: &str| Move::of(k, false, false, false);
        assert_eq!((key("up"), key("down"), key("pageup"), key("pagedown")), (Some(Move::Up), Some(Move::Down), Some(Move::PageUp), Some(Move::PageDown)));
        assert_eq!((Move::of("p", true, false, false), Move::of("n", true, false, false)), (Some(Move::Up), Some(Move::Down)));
        assert_eq!((key("tab"), Move::of("tab", false, false, true)), (Some(Move::Down), Some(Move::Up)));
        assert_eq!((Move::of("up", false, true, false), Move::of("down", false, true, false), key("home"), key("end")), (Some(Move::First), Some(Move::Last), Some(Move::First), Some(Move::Last)));
        // a letter is the field's, and ⌘N and ctrl-tab are other things'
        assert_eq!((key("n"), key("p"), Move::of("n", false, true, false), Move::of("tab", true, false, false)), (None, None, None, None));
    }

    #[test]
    fn a_page_is_the_rows_in_view_and_the_cursor_stays_in_view() {
        let mut l = List::new(4);
        l.go(Move::PageDown, 10, any);
        assert_eq!((l.cursor, l.top), (4, 1));
        l.go(Move::PageDown, 10, any);
        assert_eq!((l.cursor, l.top), (8, 5));
        l.go(Move::PageDown, 10, any);
        assert_eq!((l.cursor, l.top), (9, 6), "a page past the end is the end");
        l.go(Move::PageUp, 10, any);
        assert_eq!((l.cursor, l.top), (5, 5));
        l.go(Move::Up, 10, any);
        assert_eq!((l.cursor, l.top), (4, 4), "the rows move the least that shows it");
        l.go(Move::PageUp, 10, any);
        l.go(Move::PageUp, 10, any);
        assert_eq!((l.cursor, l.top), (0, 0));
        // every row of a long list is come to by ↓ alone
        let mut l = List::new(4);
        for want in 1..60 {
            l.go(Move::Down, 60, any);
            assert_eq!(l.cursor, want);
            assert!(l.view(60).contains(&l.cursor));
        }
        assert_eq!(l.view(60), 56..60);
        // fewer rows than a view: all of them, and no room under them
        assert_eq!(List::new(4).view(3), 0..3);
    }

    #[test]
    fn a_row_that_cannot_be_rested_on_is_stepped_over_and_a_heading_comes_into_view_with_its_first_row() {
        // 0 and 4 are headings, 9 a note at the end
        let can = |i: usize| !matches!(i, 0 | 4 | 9);
        let mut l = List::new(3);
        l.settle(10, can);
        assert_eq!((l.cursor, l.top), (1, 0), "it starts on the first it may rest on");
        l.go(Move::Up, 10, can);
        assert_eq!(l.cursor, 1, "the heading is no row to go to");
        for want in [2, 3, 5] {
            l.go(Move::Down, 10, can);
            assert_eq!(l.cursor, want);
        }
        assert_eq!(l.top, 3);
        l.go(Move::Last, 10, can);
        assert_eq!(l.cursor, 8);
        l.go(Move::Down, 10, can);
        assert_eq!(l.cursor, 8, "nor the note");
        l.go(Move::PageDown, 10, can);
        assert_eq!(l.cursor, 8);
        // back up to a part's first row: its heading in view over it
        l.go(Move::First, 10, can);
        assert_eq!((l.cursor, l.top), (1, 0));
        l.go(Move::PageDown, 10, can);
        assert_eq!(l.cursor, 5, "a page that lands on a heading goes on to the row after");
        l.go(Move::Up, 10, can);
        l.go(Move::Up, 10, can);
        assert_eq!((l.cursor, l.top), (2, 2));
        // the rows changed under it: the row it was on, or the last
        l.go(Move::Last, 10, can);
        l.settle(5, can);
        assert_eq!(l.cursor, 3, "the last is a heading: back to one it may rest on");
        l.settle(0, can);
        assert_eq!((l.cursor, l.top), (0, 0));
    }

    #[test]
    fn the_wheel_moves_the_rows_and_not_the_cursor_and_a_key_brings_the_cursor_back_into_view() {
        let mut l = List::new(4);
        // a trackpad's turn is a part of a row until it is a whole one
        assert!(!l.wheel(0.4, 20));
        assert!(!l.wheel(0.4, 20));
        assert!(l.wheel(0.4, 20));
        assert_eq!((l.cursor, l.top), (0, 1));
        assert!(l.wheel(7., 20));
        assert_eq!((l.cursor, l.top), (0, 8));
        assert!(l.wheel(100., 20));
        assert_eq!(l.top, 16, "to the last view and no further");
        assert!(!l.wheel(3., 20));
        l.go(Move::Down, 20, any);
        assert_eq!((l.cursor, l.top), (1, 1));
        assert!(!List::new(4).wheel(5., 3), "a list all in view does not move");
        // a list that opens in its middle has rows over the cursor
        l.open_at(10, 20);
        assert_eq!((l.cursor, l.top), (10, 8));
        l.open_at(19, 20);
        assert_eq!((l.cursor, l.top), (19, 16));
    }

    #[test]
    fn the_pointer_chooses_a_row_only_when_it_has_moved() {
        let mut l = List::new(4);
        // the list comes up under the pointer, on row 3: no choice
        assert!(!l.pointer((100., 100.), 3));
        assert_eq!(l.cursor, 0);
        // the rows go by under it (the wheel, a key): still none
        assert!(!l.pointer((100., 100.), 5));
        assert!(!l.pointer((101., 100.5), 5), "a hand at rest is not a move");
        assert_eq!(l.cursor, 0);
        // moved: the row it is on, and from there as it goes
        assert!(l.pointer((100., 110.), 4));
        assert_eq!(l.cursor, 4);
        l.go(Move::Down, 20, any);
        assert!(!l.pointer((100., 110.), 4), "at rest again, the keys have it");
        assert_eq!(l.cursor, 5);
        assert!(l.pointer((100., 140.), 6));
        assert!(!l.pointer((100., 150.), 6), "on the row chosen already: nothing changed");
        assert!(moved((0., 0.), (0., 2.)) && !moved((0., 0.), (1.9, -1.9)));
    }

    /// A picker, as far as its list goes.
    trait Picker {
        fn go(&mut self, m: Move);
        fn wheel(&mut self, rows: f32) -> bool;
        fn pointer(&mut self, at: (f32, f32), i: usize) -> bool;
        fn list(&self) -> &List;
    }

    macro_rules! picker {
        ($t:ty) => {
            impl Picker for $t {
                fn go(&mut self, m: Move) {
                    <$t>::go(self, m)
                }
                fn wheel(&mut self, rows: f32) -> bool {
                    <$t>::wheel(self, rows)
                }
                fn pointer(&mut self, at: (f32, f32), i: usize) -> bool {
                    <$t>::pointer(self, at, i)
                }
                fn list(&self) -> &List {
                    &self.list
                }
            }
        };
    }
    picker!(crate::finder::Finder);
    picker!(crate::quickopen::QuickOpen);
    picker!(crate::commands::Commands);
    picker!(crate::shell::Selector);

    /// The four palettes, thirty rows in each: ⌘⇧O's windows, ⌘O's
    /// files, ⌘⇧P's commands (a row chosen, as once something is typed)
    /// and ⌘T's sessions with its host to add.
    fn four() -> Vec<(&'static str, Box<dyn Picker>)> {
        let mut commands = crate::commands::Commands::with((0..30).map(|i| (format!("cmd{i}"), crate::commands::Origin::Recent)).collect());
        commands.chosen = true;
        vec![
            ("⌘⇧O", Box::new(crate::finder::Finder::with(30)) as Box<dyn Picker>),
            ("⌘O", Box::new(crate::quickopen::QuickOpen::with(30))),
            ("⌘⇧P", Box::new(commands)),
            ("⌘T", Box::new(crate::shell::Selector::with(30))),
        ]
    }

    #[test]
    fn the_four_pickers_go_through_their_rows_alike() {
        // each step, and where it leaves the cursor and the first row in
        // view, in a list of thirty with twelve in view
        let steps = [
            (Move::Up, (0, 0)),
            (Move::Down, (1, 0)),
            (Move::PageDown, (13, 2)),
            (Move::PageDown, (25, 14)),
            (Move::PageDown, (29, 18)),
            (Move::Down, (29, 18)),
            (Move::Up, (28, 18)),
            (Move::PageUp, (16, 16)),
            (Move::First, (0, 0)),
            (Move::PageUp, (0, 0)),
            (Move::Last, (29, 18)),
            (Move::PageDown, (29, 18)),
        ];
        let mut all = four();
        for (name, p) in all.iter_mut() {
            assert_eq!((p.list().cursor, p.list().view(30)), (0, 0..ROWS), "{name} as it opens");
            for (i, (m, want)) in steps.iter().enumerate() {
                p.go(*m);
                assert_eq!((p.list().cursor, p.list().top), *want, "{name}, step {i}: {m:?}");
            }
            // the wheel moves the rows of each and the cursor of none
            assert!(p.wheel(-6.), "{name}");
            assert_eq!((p.list().cursor, p.list().top), (29, 12), "{name}");
            assert!(!p.wheel(-0.5), "{name}");
            // and the pointer chooses in each only once it has moved
            assert!(!p.pointer((50., 50.), 14), "{name}");
            assert!(!p.pointer((50., 51.), 15), "{name}");
            assert_eq!(p.list().cursor, 29, "{name}");
            assert!(p.pointer((50., 90.), 15), "{name}");
            assert_eq!((p.list().cursor, p.list().top), (15, 12), "{name}");
        }
    }

    #[test]
    fn a_pickers_own_key_again_puts_it_away_and_anothers_brings_the_other() {
        let all = [Which::Menu, Which::Finder, Which::Files, Which::Commands, Which::Sessions];
        for key in all {
            assert!(!closes(None, key));
            for up in all {
                assert_eq!(closes(Some(up), key), up == key, "{up:?} up, {key:?} pressed");
            }
        }
    }
}
