//! libghostty-vt, as much of it as a terminal window needs.
//!
//! Ghostty's VT library parses the stream and keeps the screen; the pty,
//! the keys and the windows stay apex's (`apex-server`'s `term` and
//! `term_loop`). The C shim beside this file does the walking of the
//! grid, so what crosses here is a cell of the term shard and nothing
//! of the library's own shape; see `shim.c`.

/// A cell as the term shard carries it (`apex_core::Cell`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub ch: u32,
    pub fg: u32,
    pub bg: u32,
    pub flags: u8,
    pub link: u16,
}

/// What a program did that the window answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Bytes for the pty: an answer to a query the program made.
    WritePty(Vec<u8>),
    /// The title (OSC 0, OSC 2).
    Title(String),
    /// OSC 52: text for the snarf buffer.
    Clipboard(String),
    Bell,
    /// OSC 9;4: how the program's work goes, and how far along it is
    /// when it says (0 to 100).
    Progress(Progress, Option<u8>),
    /// OSC 7577: a program resume report's body (after `7577;`), not
    /// yet believed.
    Resume(String),
}

/// What a program says of its work (OSC 9;4, ConEmu's).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// It is over: nothing to show.
    Removed,
    /// It goes on, this far along.
    At,
    /// It failed.
    Failed,
    /// It goes on, with no telling how far.
    Unknown,
    /// It is waiting on something.
    Paused,
}

/// The modes a window asks about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    AppCursor = 1,
    BracketedPaste = 2,
    FocusInOut = 3,
    AltScreen = 4,
    Mouse = 5,
    SgrMouse = 6,
    AltScroll = 7,
}

#[repr(C)]
struct ApexVt {
    _private: [u8; 0],
}

extern "C" {
    fn apex_vt_new(cols: u16, rows: u16, scrollback: usize) -> *mut ApexVt;
    fn apex_vt_free(vt: *mut ApexVt);
    fn apex_vt_write(vt: *mut ApexVt, data: *const u8, len: usize);
    fn apex_vt_resize(vt: *mut ApexVt, cols: u16, rows: u16);
    fn apex_vt_scroll(vt: *mut ApexVt, delta: isize);
    fn apex_vt_scroll_bottom(vt: *mut ApexVt);
    #[allow(clippy::too_many_arguments)]
    fn apex_vt_snapshot(
        vt: *mut ApexVt,
        cells: *mut Cell,
        cap: usize,
        cols: *mut u16,
        rows: *mut u16,
        cursor_x: *mut u16,
        cursor_y: *mut u16,
        cursor_visible: *mut i32,
        top: *mut u64,
        links: *mut u32,
    ) -> i32;
    fn apex_vt_link(vt: *mut ApexVt, i: u32) -> *const std::os::raw::c_char;
    fn apex_vt_mode(vt: *mut ApexVt, which: i32) -> bool;
    fn apex_vt_set_colors(vt: *mut ApexVt, fg: u32, bg: u32, palette: *const u32);
    fn apex_vt_size(vt: *mut ApexVt, scrollback: *mut u64, total: *mut u64, at_bottom: *mut i32);
    fn apex_vt_wrapped(vt: *mut ApexVt, y: u32) -> i32;
    fn apex_vt_cursor(vt: *mut ApexVt, x: *mut u16, y: *mut u16);
    fn apex_vt_track(vt: *mut ApexVt, x: u16, y: u16) -> *mut std::os::raw::c_void;
    fn apex_vt_retrack(vt: *mut ApexVt, r: *mut std::os::raw::c_void, x: u16, y: u16) -> bool;
    fn apex_vt_tracked(r: *mut std::os::raw::c_void, x: *mut u16, y: *mut u32) -> bool;
    fn apex_vt_untrack(r: *mut std::os::raw::c_void);
    fn apex_vt_text(vt: *mut ApexVt, x0: u16, y0: u32, x1: u16, y1: u32, out: *mut u8, cap: usize) -> isize;
    fn apex_vt_next_event(vt: *mut ApexVt, data: *mut *const u8, len: *mut usize) -> i32;
}

/// A terminal: the stream so far, and the screen it made.
pub struct Terminal {
    vt: *mut ApexVt,
    cells: Vec<Cell>,
    cols: u16,
    rows: u16,
    /// The places followed (`track`), by the number each was given, and
    /// the last number given.
    tracked: std::collections::BTreeMap<u64, Tracked>,
    track: u64,
}

/// A place followed, and whether it is one of the alternate screen's.
struct Tracked {
    place: *mut std::os::raw::c_void,
    alt: bool,
}

/// How much of the screen a program erases (ED, `CSI n J`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Erase {
    /// From the cursor on (0, or nothing said).
    Below,
    /// Up to the cursor (1).
    Above,
    /// All of it (2).
    All,
}

// The terminal is a plain owned allocation; the library makes no threads
// and keeps nothing global (every call takes the handle).
unsafe impl Send for Terminal {}

/// The viewport as the shard shows it.
pub struct Screen<'a> {
    pub cols: u16,
    pub rows: u16,
    /// `cols * rows` cells, the first row first.
    pub cells: &'a [Cell],
    pub cursor: (u16, u16),
    pub cursor_visible: bool,
    /// The row the viewport starts at, counted from the first row the
    /// history holds.
    pub top: u64,
    /// The links the cells name, by their one-based index.
    pub links: Vec<String>,
}

impl Terminal {
    /// A terminal of `cols` by `rows`, keeping `scrollback` lines.
    pub fn new(cols: u16, rows: u16, scrollback: usize) -> Option<Terminal> {
        let cols = cols.max(1);
        let rows = rows.max(1);
        // SAFETY: the library allocates and owns the terminal; null on failure.
        let vt = unsafe { apex_vt_new(cols, rows, scrollback) };
        if vt.is_null() {
            return None;
        }
        Some(Terminal { vt, cells: vec![Cell { ch: b' ' as u32, fg: 0, bg: 0, flags: 0, link: 0 }; cols as usize * rows as usize], cols, rows, tracked: Default::default(), track: 0 })
    }

    /// Bytes from the program.
    pub fn write(&mut self, data: &[u8]) {
        // SAFETY: the slice is borrowed for the call alone.
        unsafe { apex_vt_write(self.vt, data.as_ptr(), data.len()) }
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        let (cols, rows) = (cols.max(1), rows.max(1));
        // SAFETY: the handle is ours.
        unsafe { apex_vt_resize(self.vt, cols, rows) }
        self.cols = cols;
        self.rows = rows;
        self.cells.resize(cols as usize * rows as usize, Cell { ch: b' ' as u32, fg: 0, bg: 0, flags: 0, link: 0 });
    }

    /// The viewport moved by `delta` rows, up into the history when
    /// negative.
    pub fn scroll(&mut self, delta: isize) {
        // SAFETY: the handle is ours.
        unsafe { apex_vt_scroll(self.vt, delta) }
    }

    pub fn scroll_to_bottom(&mut self) {
        // SAFETY: the handle is ours.
        unsafe { apex_vt_scroll_bottom(self.vt) }
    }

    /// The history's rows, the whole screen's rows, and whether the
    /// viewport is at the bottom.
    pub fn size(&mut self) -> (u64, u64, bool) {
        let (mut sb, mut total, mut bottom) = (0u64, 0u64, 0i32);
        // SAFETY: three outs of the stated types.
        unsafe { apex_vt_size(self.vt, &mut sb, &mut total, &mut bottom) }
        (sb, total, bottom != 0)
    }

    /// The colours the embedder draws with: a program that asks (OSC 4,
    /// 10, 11) is answered from these, and a cell with no colour of its
    /// own carries none, for the client's theme to draw. Each is
    /// `0xRRGGBB`.
    pub fn set_colors(&mut self, fg: u32, bg: u32, palette: &[u32; 16]) {
        // SAFETY: sixteen colours at the pointer, as the shim reads.
        unsafe { apex_vt_set_colors(self.vt, fg, bg, palette.as_ptr()) }
    }

    pub fn mode(&mut self, m: Mode) -> bool {
        // SAFETY: the handle is ours.
        unsafe { apex_vt_mode(self.vt, m as i32) }
    }

    /// The screen as it stands. The cells live until the next call.
    pub fn screen(&mut self) -> Screen<'_> {
        let (mut cols, mut rows) = (0u16, 0u16);
        let (mut cx, mut cy, mut visible, mut top, mut links) = (0u16, 0u16, 0i32, 0u64, 0u32);
        // the library may have been resized under us by the program
        // (DECCOLM): ask, grow, ask again
        for _ in 0..2 {
            // SAFETY: the buffer holds `cap` cells; the outs are of the stated types.
            let r = unsafe { apex_vt_snapshot(self.vt, self.cells.as_mut_ptr(), self.cells.len(), &mut cols, &mut rows, &mut cx, &mut cy, &mut visible, &mut top, &mut links) };
            if r == 0 {
                break;
            }
            self.cells.resize(cols as usize * rows as usize, Cell { ch: b' ' as u32, fg: 0, bg: 0, flags: 0, link: 0 });
        }
        self.cols = cols;
        self.rows = rows;
        let links = (1..=links)
            .map(|i| {
                // SAFETY: the shim keeps the strings until the next snapshot.
                let p = unsafe { apex_vt_link(self.vt, i) };
                if p.is_null() {
                    String::new()
                } else {
                    unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().to_string()
                }
            })
            .collect();
        Screen { cols, rows, cells: &self.cells[..cols as usize * rows as usize], cursor: (cx, cy), cursor_visible: visible != 0, top, links }
    }

    /// Whether row `y` of the whole screen (the history first) was
    /// soft-wrapped, its line going on in the row below; false for a
    /// hard line end, or a row that is not there.
    pub fn wrapped(&mut self, y: u32) -> bool {
        // SAFETY: the handle is ours.
        unsafe { apex_vt_wrapped(self.vt, y) != 0 }
    }

    /// The place the cursor is at followed from here on, under the number
    /// returned: rows scroll, the history is pruned or emptied, a resize
    /// wraps the lines anew, and `place` still says where it is.
    pub fn track(&mut self) -> u64 {
        self.track += 1;
        let (mut x, mut y) = (0u16, 0u16);
        // SAFETY: the handle is ours; two outs of the stated types.
        let place = unsafe {
            apex_vt_cursor(self.vt, &mut x, &mut y);
            apex_vt_track(self.vt, x, y)
        };
        if !place.is_null() {
            let alt = self.mode(Mode::AltScreen);
            self.tracked.insert(self.track, Tracked { place, alt });
        }
        self.track
    }

    /// Where the place followed as `id` is now, `(column, row)`, the row
    /// counted from the first the history holds. None once its row has
    /// gone, or the alternate screen it was on has.
    pub fn place(&mut self, id: u64) -> Option<(u16, u64)> {
        let alt = self.tracked.get(&id)?.alt;
        if alt && !self.mode(Mode::AltScreen) {
            return None;
        }
        let t = self.tracked.get(&id)?;
        let (mut x, mut y) = (0u16, 0u32);
        // SAFETY: the place is ours until `untrack`; two outs of the stated types.
        unsafe { apex_vt_tracked(t.place, &mut x, &mut y) }.then_some((x, y as u64))
    }

    /// Only the places `keep` says are followed from here on.
    pub fn keep_places(&mut self, keep: impl Fn(u64) -> bool) {
        self.tracked.retain(|id, t| {
            let kept = keep(*id);
            if !kept {
                // SAFETY: ours to free, once: it leaves the map with this.
                unsafe { apex_vt_untrack(t.place) }
            }
            kept
        });
    }

    /// How many places are followed.
    pub fn places(&self) -> usize {
        self.tracked.len()
    }

    /// The program is about to erase this much of the screen (the bytes
    /// that say so not yet written): the places that are in what goes.
    /// Each is moved to the start of the first row erased, where what is
    /// drawn next begins. The alternate screen's erasing takes nothing
    /// of the screen under it.
    pub fn erase(&mut self, how: Erase) -> Vec<u64> {
        if self.tracked.is_empty() || self.mode(Mode::AltScreen) {
            return Vec::new();
        }
        let (mut x, mut y) = (0u16, 0u16);
        // SAFETY: the handle is ours; two outs of the stated types.
        unsafe { apex_vt_cursor(self.vt, &mut x, &mut y) };
        // (a row erased in part still says what it did)
        let (from, to) = match how {
            Erase::Below => (if x == 0 { y } else { y + 1 }, self.rows),
            Erase::Above => (0, y),
            Erase::All => (0, self.rows),
        };
        let top = self.size().0;
        let gone = |row: u64| (top + from as u64..top + to as u64).contains(&row);
        let ids: Vec<u64> = self.tracked.keys().copied().collect();
        let ids: Vec<u64> = ids.into_iter().filter(|id| self.place(*id).is_some_and(|p| gone(p.1))).collect();
        for id in &ids {
            // SAFETY: the place and the handle are ours.
            unsafe { apex_vt_retrack(self.vt, self.tracked[id].place, 0, from) };
        }
        ids
    }

    /// The text between two places on the whole screen (the history
    /// first), both ends included; rows are joined by a newline, except
    /// where one soft-wrapped, and none follows the last.
    pub fn text(&mut self, from: (u16, u32), to: (u16, u32)) -> String {
        let mut buf = vec![0u8; 4096];
        loop {
            // SAFETY: the buffer holds `cap` bytes.
            let n = unsafe { apex_vt_text(self.vt, from.0, from.1, to.0, to.1, buf.as_mut_ptr(), buf.len()) };
            if n < 0 {
                // it says how much room it wants, or -1 for no text at all
                let want = (-n) as usize;
                if want <= buf.len() || want > 1 << 28 {
                    return String::new();
                }
                buf.resize(want, 0);
                continue;
            }
            buf.truncate(n as usize);
            return String::from_utf8_lossy(&buf).to_string();
        }
    }

    /// What the program did while its bytes were being read.
    pub fn events(&mut self) -> Vec<Event> {
        let mut out = Vec::new();
        loop {
            let (mut p, mut len) = (std::ptr::null(), 0usize);
            // SAFETY: the bytes are borrowed until the next call, and copied here.
            let kind = unsafe { apex_vt_next_event(self.vt, &mut p, &mut len) };
            if kind == 0 {
                return out;
            }
            // SAFETY: `len` bytes at `p` while this event is held.
            let bytes = if p.is_null() || len == 0 { Vec::new() } else { unsafe { std::slice::from_raw_parts(p, len) }.to_vec() };
            out.push(match kind {
                1 => Event::WritePty(bytes),
                2 => Event::Title(String::from_utf8_lossy(&bytes).to_string()),
                3 => Event::Clipboard(String::from_utf8_lossy(&bytes).to_string()),
                5 => {
                    let state = match bytes.first() {
                        Some(1) => Progress::At,
                        Some(2) => Progress::Failed,
                        Some(3) => Progress::Unknown,
                        Some(4) => Progress::Paused,
                        _ => Progress::Removed,
                    };
                    Event::Progress(state, bytes.get(1).copied().filter(|p| *p <= 100))
                }
                6 => Event::Resume(String::from_utf8_lossy(&bytes).to_string()),
                _ => Event::Bell,
            });
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        self.keep_places(|_| false);
        // SAFETY: ours to free, once.
        unsafe { apex_vt_free(self.vt) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(s: &Screen<'_>, y: u16) -> String {
        s.cells[y as usize * s.cols as usize..][..s.cols as usize].iter().map(|c| char::from_u32(c.ch).unwrap_or(' ')).collect::<String>().trim_end().to_string()
    }

    #[test]
    fn a_terminal_takes_a_stream_and_shows_a_screen() {
        let mut t = Terminal::new(20, 4, 100).unwrap();
        t.write(b"hello\r\nworld");
        let s = t.screen();
        assert_eq!((s.cols, s.rows), (20, 4));
        assert_eq!(line(&s, 0), "hello");
        assert_eq!(line(&s, 1), "world");
        assert_eq!(s.cursor, (5, 1));
        assert!(s.cursor_visible);
    }

    #[test]
    fn colours_and_attributes_come_as_the_shard_carries_them() {
        let mut t = Terminal::new(20, 2, 100).unwrap();
        // bold, one of the sixteen; then an exact colour; then plain; then
        // italic, and bold with it
        t.write(b"\x1b[1;31mA\x1b[0m\x1b[38;2;10;20;30mB\x1b[0mC\x1b[3mD\x1b[1mE\x1b[0m");
        let s = t.screen();
        let c = |x: usize| s.cells[x];
        assert_eq!(c(0).flags & 1, 1, "bold");
        assert_eq!(c(0).fg, 0xfe00_0001, "red is the palette's, for the theme to colour");
        assert_eq!(c(1).fg, 0xff0a_141e, "an exact colour is exact");
        assert_eq!(c(2).fg, 0, "the default ink");
        assert_eq!(c(2).flags, 0);
        assert_eq!((c(3).flags, c(4).flags), (2, 3), "italic, and bold italic");
    }

    #[test]
    fn a_soft_wrapped_row_says_so_on_its_last_cell() {
        let mut t = Terminal::new(8, 4, 100).unwrap();
        // ten characters wrap onto a second row; the newline ends that one
        t.write(b"abcdefghij\r\nxy");
        let s = t.screen();
        let wraps = |y: usize| s.cells[y * 8 + 7].flags & 8 != 0;
        assert_eq!(line(&s, 0), "abcdefgh");
        assert_eq!(line(&s, 1), "ij");
        assert!(wraps(0), "the row the text ran off");
        assert!(!wraps(1), "a hard newline is not a wrap");
        assert!(!wraps(2));
        assert!(s.cells[..7].iter().all(|c| c.flags & 8 == 0), "only the last cell");
    }

    #[test]
    fn a_cleared_screen_keeps_the_colour_it_was_cleared_with() {
        // what a full-screen program paints with: set a background, then
        // erase. The cells it never writes on are blank, and the colour
        // is the cell's own, not a style's -- reading the style alone
        // leaves the colour showing under the text and nowhere else
        let mut t = Terminal::new(8, 2, 100).unwrap();
        t.write(b"\x1b[44m\x1b[2Jhi");
        let s = t.screen();
        assert_eq!(s.cells[0].bg, 0xfe00_0004, "under the text");
        assert_eq!(s.cells[3].bg, 0xfe00_0004, "and where nothing was written");
        assert_eq!(s.cells[8].bg, 0xfe00_0004, "the next row too");
        assert_eq!(s.cells[3].ch, u32::from(b' '), "blank, all the same");
        // an exact colour, and the erase of one line alone
        let mut t = Terminal::new(8, 2, 100).unwrap();
        t.write(b"\x1b[48;2;10;20;30m\x1b[K");
        let s = t.screen();
        assert_eq!(s.cells[4].bg, 0xff0a_141e, "an exact colour is exact");
        assert_eq!(s.cells[8].bg, 0, "and the row below was not erased");
    }

    #[test]
    fn the_history_grows_and_the_viewport_moves_over_it() {
        let mut t = Terminal::new(10, 3, 100).unwrap();
        for i in 0..10 {
            t.write(format!("line{i}\r\n").as_bytes());
        }
        let (sb, total, bottom) = t.size();
        assert!(sb >= 7, "the history has the lines that went by: {sb}");
        assert_eq!(total, sb + 3, "the history and the screen");
        assert!(bottom);
        let was = t.screen().top;
        assert_eq!(was, sb, "at the bottom the viewport starts after the history");
        t.scroll(-3);
        let (_, _, bottom) = t.size();
        assert!(!bottom, "scrolled up into the history");
        let s = t.screen();
        assert_eq!(s.top, was - 3, "three rows up");
        // and it shows the text of the row it starts at
        let at_top = line(&s, 0);
        assert_eq!(t.text((0, (was - 3) as u32), (4, (was - 3) as u32)), at_top);
        t.scroll_to_bottom();
        assert!(t.size().2);
        assert_eq!(t.screen().top, was);
    }

    #[test]
    fn text_comes_back_from_anywhere_in_the_history() {
        let mut t = Terminal::new(10, 3, 100).unwrap();
        for i in 0..8 {
            t.write(format!("line{i}\r\n").as_bytes());
        }
        let (sb, _, _) = t.size();
        assert!(sb >= 5);
        // both ends are taken, as a sweep takes the cell under the pointer
        assert_eq!(t.text((0, 0), (4, 0)), "line0");
        assert_eq!(t.text((1, 0), (2, 0)), "in");
        assert_eq!(t.text((0, 0), (4, 1)), "line0\nline1");
    }

    #[test]
    fn a_row_in_the_history_says_whether_it_wrapped() {
        let mut t = Terminal::new(8, 3, 100).unwrap();
        t.write(b"abcdefghij\r\nxy\r\n");
        for i in 0..6 {
            t.write(format!("l{i}\r\n").as_bytes());
        }
        let (sb, total, _) = t.size();
        assert!(sb >= 2, "the wrapped line went into the history");
        assert!(t.wrapped(0), "the row the text ran off");
        assert!(!t.wrapped(1), "a hard newline is not a wrap");
        assert!(!t.wrapped(2));
        assert!(!t.wrapped(total as u32 + 5), "no such row");
    }

    #[test]
    fn modes_are_the_ones_a_window_asks_about() {
        let mut t = Terminal::new(10, 3, 100).unwrap();
        assert!(!t.mode(Mode::AppCursor) && !t.mode(Mode::BracketedPaste) && !t.mode(Mode::AltScreen));
        t.write(b"\x1b[?1h\x1b[?2004h\x1b[?1049h\x1b[?1006h\x1b[?1000h\x1b[?1004h\x1b[?1007h");
        assert!(t.mode(Mode::AppCursor));
        assert!(t.mode(Mode::BracketedPaste));
        assert!(t.mode(Mode::AltScreen));
        assert!(t.mode(Mode::SgrMouse));
        assert!(t.mode(Mode::Mouse));
        assert!(t.mode(Mode::FocusInOut));
        assert!(t.mode(Mode::AltScroll));
        t.write(b"\x1b[?1l\x1b[?1049l");
        assert!(!t.mode(Mode::AppCursor) && !t.mode(Mode::AltScreen));
    }

    #[test]
    fn a_program_that_asks_is_answered_and_what_it_says_is_heard() {
        let mut t = Terminal::new(10, 3, 100).unwrap();
        // a title, a bell, a device status report, and OSC 52
        t.write(b"\x1b]2;the title\x07\x07\x1b[6n\x1b]52;c;aGVsbG8=\x07");
        let evs = t.events();
        assert!(evs.contains(&Event::Title("the title".into())), "{evs:?}");
        assert!(evs.contains(&Event::Bell), "{evs:?}");
        assert!(evs.iter().any(|e| matches!(e, Event::WritePty(b) if b.starts_with(b"\x1b["))), "the report is answered: {evs:?}");
        assert!(evs.iter().any(|e| matches!(e, Event::Clipboard(s) if s == "hello")), "{evs:?}");
        assert!(t.events().is_empty(), "drained");
    }

    #[test]
    fn a_program_says_how_its_work_goes() {
        let mut t = Terminal::new(20, 3, 100).unwrap();
        // OSC 9;4: going, this far along; going, no telling; over
        t.write(b"\x1b]9;4;1;40\x07");
        assert_eq!(t.events(), vec![Event::Progress(Progress::At, Some(40))]);
        t.write(b"\x1b]9;4;3\x07");
        assert_eq!(t.events(), vec![Event::Progress(Progress::Unknown, None)]);
        t.write(b"\x1b]9;4;2;70\x07");
        assert_eq!(t.events(), vec![Event::Progress(Progress::Failed, Some(70))]);
        t.write(b"\x1b]9;4;4\x07");
        assert_eq!(t.events(), vec![Event::Progress(Progress::Paused, None)]);
        t.write(b"\x1b]9;4;0\x07");
        assert_eq!(t.events(), vec![Event::Progress(Progress::Removed, None)]);
    }

    #[test]
    fn a_link_is_named_once_and_its_cells_point_at_it() {
        let mut t = Terminal::new(20, 2, 100).unwrap();
        t.write(b"\x1b]8;;https://apex.test/\x07link\x1b]8;;\x07 plain");
        let s = t.screen();
        assert_eq!(s.links, vec!["https://apex.test/".to_string()]);
        assert_eq!(s.cells[0].link, 1);
        assert_eq!(s.cells[3].link, 1);
        assert_eq!(s.cells[5].link, 0);
    }

    #[test]
    fn a_program_resume_report_is_passed_on_and_other_unknown_oscs_are_not() {
        let mut t = Terminal::new(40, 5, 100).unwrap();
        t.write(b"a\x1b]7577;pid=1:time=2:clear=1:mac=00\x1b\\b\x1b]7400;x=1\x07c\x1b]7577;pid=3:time=4:clear=1:mac=11\x07");
        let got: Vec<String> = t.events().into_iter().filter_map(|e| match e {
            Event::Resume(b) => Some(b),
            _ => None,
        }).collect();
        assert_eq!(got, ["pid=1:time=2:clear=1:mac=00", "pid=3:time=4:clear=1:mac=11"]);
    }

    #[test]
    fn the_scrollback_keeps_the_lines_it_is_asked_to_whatever_the_width() {
        // the line limit governs, not the library's default byte limit,
        // which kept a few hundred lines, fewer the wider the terminal.
        // Pruning goes by whole pages, so the count is near, not exact
        let mut out = String::new();
        for i in 1..=20000 {
            out.push_str(&format!("{i}\r\n"));
        }
        for cols in [80, 200, 400] {
            let mut t = Terminal::new(cols, 42, 10_000).unwrap();
            t.write(out.as_bytes());
            let (history, _, _) = t.size();
            assert!((8_500..=11_000).contains(&history), "{cols} columns kept {history} lines");
            // a resize keeps it so
            t.resize(cols / 2, 42);
            t.write(out.as_bytes());
            let (history, _, _) = t.size();
            assert!((8_500..=11_000).contains(&history), "{} columns kept {history} lines", cols / 2);
        }
        let mut t = Terminal::new(80, 42, 1_000).unwrap();
        t.write(out.as_bytes());
        let (history, _, _) = t.size();
        assert!(history < 2_000, "a lower limit still holds: {history}");
    }

    #[test]
    fn a_place_followed_is_known_through_scrolling_clearing_and_reflow() {
        let mut t = Terminal::new(10, 4, 100).unwrap();
        t.write(b"one\r\n");
        let two = t.track();
        t.write(b"two\r\nthree\r\nfour\r\nfive\r\nsix\r\n");
        assert_eq!(t.place(two), Some((0, 1)), "in the history");
        let end = t.track();
        assert_eq!(t.place(end), Some((0, 6)));
        // the history emptied: its places gone, the screen's rows
        // counted from nothing
        t.write(b"\x1b[3J");
        assert_eq!((t.place(two), t.place(end)), (None, Some((0, 3))));
        // narrower, a line above takes two rows
        let mut t = Terminal::new(10, 4, 100).unwrap();
        t.write(b"abcdefgh\r\n");
        let b = t.track();
        t.write(b"b\r\n");
        t.resize(5, 4);
        assert_eq!(t.place(b), Some((0, 2)));
        // the viewport in the history: the cursor is where it is
        t.write(b"1\r\n2\r\n3\r\n4\r\n5");
        t.scroll(-3);
        let c = t.track();
        let (_, total, _) = t.size();
        assert_eq!(t.place(c), Some((1, total - 1)));
        t.keep_places(|id| id == c);
        assert_eq!((t.place(b), t.place(c).is_some()), (None, true));
        // a full reset
        t.write(b"\x1bc");
        assert_eq!(t.place(c), None);
    }

    #[test]
    fn an_erase_takes_the_places_in_what_it_erases() {
        let mut t = Terminal::new(10, 4, 100).unwrap();
        let mut at = Vec::new();
        for l in ["a", "b", "c", "d", "e"] {
            at.push(t.track());
            t.write(format!("{l}\r\n").as_bytes());
        }
        // rows: a b in the history; c d e and the cursor's on the screen
        assert_eq!(t.size().0, 2);
        t.write(b"\x1b[2;1H");
        assert_eq!(t.erase(Erase::Below), [at[3], at[4]]);
        assert_eq!(at.iter().map(|id| t.place(*id).unwrap().1).collect::<Vec<_>>(), [0, 1, 2, 3, 3]);
        t.write(b"\x1b[2;2H");
        assert!(t.erase(Erase::Below).is_empty(), "the cursor's row keeps its start");
        assert_eq!(t.erase(Erase::Above), [at[2]]);
        // the alternate screen's are its own
        t.write(b"\x1b[?1049h\x1b[H");
        let alt = t.track();
        assert!(t.erase(Erase::All).is_empty());
        assert_eq!(t.place(alt), Some((0, 0)));
        t.write(b"\x1b[2J\x1b[?1049l");
        assert_eq!(t.place(alt), None);
        assert_eq!(t.erase(Erase::All), [at[2], at[3], at[4]]);
        t.write(b"\x1b[2J");
        assert_eq!(at.iter().map(|id| t.place(*id).unwrap().1).collect::<Vec<_>>(), [0, 1, 2, 2, 2]);
        assert_eq!(t.size().0, 2, "the history is as it was");
    }
}
