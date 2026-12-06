//! A directory's names laid out in columns to fit its window, as acme's
//! `textcolumnate` lays them: down each column and then across, the
//! columns as wide as the widest name and a gap, in whole tab stops, as
//! many as fit the window. The daemon reads one name a line
//! (`Server::read_path`); the leader drawing it measures the names and
//! lays them out (`Node::columnate_dir`). Laid out or not, the names are
//! the same (`names`), and that is what is compared with the disk.

/// The names in a directory's text, one a line in order, as the daemon
/// lists them: whatever tabs and line ends the columns put between them
/// are gone, and the order across the rows is the order down the
/// columns again.
pub fn names(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for n in sorted(text) {
        out.push_str(n);
        out.push('\n');
    }
    out
}

fn sorted(text: &str) -> Vec<&str> {
    let mut v: Vec<&str> = text.split(['\n', '\t']).filter(|n| !n.is_empty()).collect();
    v.sort_unstable();
    v
}

/// How the text is measured, in the window's font: the widths of a
/// string, and of the two things tabs are made of -- `zero`, acme's
/// `mint`, the width of '0', and `space`, the least a tab is drawn as.
pub struct Measures<'a> {
    pub width: &'a dyn Fn(&str) -> f32,
    pub zero: f32,
    pub space: f32,
    /// tab stops this many `zero`s apart (the window's `Tab`)
    pub tabstop: u32,
}

/// The names of `text` in columns in `room` pixels: acme's
/// `textcolumnate`, its tabs reckoned as the client draws them (a tab
/// goes to the next stop, a stop it is on to the one after, and is never
/// narrower than a space). One name a line when not one column more
/// fits.
pub fn columnate(text: &str, room: f32, m: &Measures) -> String {
    let names = sorted(text);
    let maxt = m.zero * m.tabstop.max(1) as f32;
    if names.is_empty() || maxt <= 0. {
        return self::names(text);
    }
    let widths: Vec<f32> = names.iter().map(|n| (m.width)(n)).collect();
    // a column: its widest name and at least a '0' after it, out to a
    // stop
    let colw = widths.iter().map(|w| ((w + m.zero) / maxt - 0.01).ceil().max(1.) * maxt).fold(0., f32::max);
    let ncol = ((room / colw).floor() as usize).max(1);
    if ncol == 1 {
        return self::names(text);
    }
    let nrow = names.len().div_ceil(ncol);
    let mut out = String::with_capacity(text.len() * 2);
    for i in 0..nrow {
        let mut j = i;
        let mut c = 0;
        while j < names.len() {
            out.push_str(names[j]);
            if j + nrow >= names.len() {
                break;
            }
            // tabs to the next column's start, each as the client draws it
            let (start, end) = (c as f32 * colw, (c + 1) as f32 * colw);
            let mut x = start + widths[j];
            while x < end - 0.02 {
                let rel = x;
                let stop = ((rel + 0.02) / maxt).floor() * maxt + maxt;
                x = if stop - rel >= m.space { stop } else { x + m.space };
                out.push('\t');
            }
            j += nrow;
            c += 1;
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mono(tabstop: u32) -> Measures<'static> {
        Measures { width: &|s: &str| s.chars().count() as f32 * 10., zero: 10., space: 10., tabstop }
    }

    #[test]
    fn names_undo_the_columns() {
        assert_eq!(names("a/\t\tc\n\nbb\tdd\n"), "a/\nbb\nc\ndd\n");
        assert_eq!(names(""), "");
    }

    #[test]
    fn names_go_down_then_across_on_stops() {
        // widest "ccc": 30 and a '0' is 40, one stop of 4 '0's
        let t = columnate("a\nbb\nccc\nd\ne\n", 125., &mono(4));
        assert_eq!(t, "a\tccc\te\nbb\td\n");
        assert_eq!(names(&t), "a\nbb\nccc\nd\ne\n");
    }

    #[test]
    fn a_narrow_window_has_one_name_a_line() {
        assert_eq!(columnate("alpha\nbeta\n", 70., &mono(4)), "alpha\nbeta\n");
    }

    #[test]
    fn a_name_on_a_stop_has_a_gap_before_the_next() {
        // "abcd" is 40, a stop: its column is two stops wide
        let t = columnate("abcd\nx\ny\n", 200., &mono(4));
        assert_eq!(t, "abcd\ty\nx\n");
        // with "y" pushed to a third column, x's column is as wide
        let t = columnate("abcd\nx\ny\n", 250., &mono(4));
        assert_eq!(t, "abcd\tx\t\ty\n");
    }

    #[test]
    fn a_tab_short_of_a_space_is_a_space() {
        // proportional: '0' 8, space 4, stops 32 apart; "ab" is 29, 3 short
        // of a stop, so its first tab is a space and the next reaches 64
        let w = |s: &str| if s == "ab" { 29. } else { 5. * s.chars().count() as f32 };
        let m = Measures { width: &w, zero: 8., space: 4., tabstop: 4 };
        let t = columnate("ab\nc\n", 200., &m);
        assert_eq!(t, "ab\t\tc\n");
    }
}
