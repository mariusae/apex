//! A text written over with another, as the least that makes it so.
//!
//! A window whose whole text is given again -- a file read again after
//! something wrote it, a tool's or an agent's window rendered afresh --
//! is mostly the text it was. Replaced whole, every view of it would be
//! at its start and every dot empty there: the reader scrolled to the
//! top each time the writer wrote. Replaced by the lines that changed
//! (`runs`), each view stays on the lines it was showing and each dot
//! on the text it had, wherever those lines are still there.

/// Past this many pairs of lines the lines between the first and the
/// last that changed are replaced as one: a table of them is not made.
const MOST: usize = 2_000_000;

/// The replacements that make `old` into `new`, the lines both have
/// left as they are: each the runes `[q0, q1)` of `old` and the text in
/// their place, from the end of the text backwards (so that each is
/// still where it says when the ones before it are made). None when
/// the two are the same.
pub fn runs(old: &str, new: &str) -> Vec<(usize, usize, String)> {
    if old == new {
        return Vec::new();
    }
    let (a, b): (Vec<&str>, Vec<&str>) = (old.split_inclusive('\n').collect(), new.split_inclusive('\n').collect());
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (am, bm) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    // where each of old's lines starts, in runes
    let mut at = Vec::with_capacity(a.len() + 1);
    let mut r = 0;
    for l in &a {
        at.push(r);
        r += l.chars().count();
    }
    at.push(r);
    // the stretches that differ, as (lines of old, lines of new), in order
    let mut differ: Vec<((usize, usize), (usize, usize))> = Vec::new();
    let (n, m) = (am.len(), bm.len());
    if n == 0 || m == 0 || n.saturating_mul(m) > MOST {
        differ.push(((0, n), (0, m)));
    } else {
        // the longest run of lines the two share, by the table of it
        let w = m + 1;
        let mut t = vec![0u32; (n + 1) * w];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                t[i * w + j] = if am[i] == bm[j] { t[(i + 1) * w + j + 1] + 1 } else { t[(i + 1) * w + j].max(t[i * w + j + 1]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        let (mut i0, mut j0) = (0, 0);
        while i < n && j < m {
            if am[i] == bm[j] {
                if (i0, j0) != (i, j) {
                    differ.push(((i0, i), (j0, j)));
                }
                (i, j) = (i + 1, j + 1);
                (i0, j0) = (i, j);
            } else if t[(i + 1) * w + j] >= t[i * w + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
        if (i0, j0) != (n, m) {
            differ.push(((i0, n), (j0, m)));
        }
    }
    differ.into_iter().rev().map(|((i0, i1), (j0, j1))| (at[head + i0], at[head + i1], bm[j0..j1].concat())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `old` with `runs` made in it.
    fn made(old: &str, runs: &[(usize, usize, String)]) -> String {
        let mut s: Vec<char> = old.chars().collect();
        for (q0, q1, text) in runs {
            s.splice(*q0..*q1, text.chars());
        }
        s.into_iter().collect()
    }

    #[test]
    fn a_text_written_over_is_changed_only_where_its_lines_differ() {
        let old = "one\ntwo\nthree\nfour\nfive\n";
        // a line changed, one added, one gone: three small replacements,
        // and the lines between them not touched
        let new = "one\nTWO\nthree\nthree and a half\nfour\n";
        let r = runs(old, new);
        assert_eq!(made(old, &r), new);
        assert_eq!(r, vec![(19, 24, String::new()), (14, 14, "three and a half\n".into()), (4, 8, "TWO\n".into())]);
        // the same: nothing to do
        assert!(runs(old, old).is_empty());
        // more at the end, as a writer adds it: one insertion there
        assert_eq!(runs(old, &format!("{old}six\n")), vec![(24, 24, "six\n".into())]);
        // all of it another text
        let r = runs("a\nb\n", "x\ny\nz\n");
        assert_eq!(made("a\nb\n", &r), "x\ny\nz\n");
        // to and from nothing, and a last line with no newline
        for (o, n) in [("", "a\n"), ("a\n", ""), ("a\nb", "a\nb\n"), ("a\nb\n", "a\nb"), ("héllo\nwörld", "héllo\nwörld!\nmore")] {
            assert_eq!(made(o, &runs(o, n)), n, "{o:?} to {n:?}");
        }
    }

    #[test]
    fn too_many_lines_to_compare_are_replaced_between_the_first_and_last_that_changed() {
        let line = |i: usize| format!("line {i}\n");
        let old: String = (0..3000).map(line).collect();
        let new: String = (0..3000).map(|i| if i == 0 || i == 2999 { line(i) } else { format!("LINE {i}\n") }).collect();
        let r = runs(&old, &new);
        assert_eq!(r.len(), 1);
        assert_eq!(made(&old, &r), new);
    }
}
