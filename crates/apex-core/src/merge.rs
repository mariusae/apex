//! A text changed in two places, made one (diff3): what a Put over a
//! file that changed on disk writes, when nothing either side did is
//! lost by it.
//!
//! Three texts: `base`, which both came from, `ours` and `theirs`. Each
//! side is matched to the base line by line (Myers' shortest edit
//! script). The base lines both sides kept divide the texts into runs;
//! a run one side left as it was is the other's, a run both made the
//! same is that, and a run each made its own way is a conflict -- then
//! there is no merge, and the caller asks (DESIGN.md §9).

use std::collections::HashMap;

/// The most lines either side may differ from the base by: past it the
/// texts are taken to be too unlike to merge (and the search for how
/// they differ, which grows with the square of this, is not made).
const MOST: usize = 2000;

/// `ours` and `theirs`, both made from `base`, as one text; None where
/// both changed the same lines differently (or either is too unlike the
/// base to say).
pub fn merge3<'a>(base: &'a str, ours: &'a str, theirs: &'a str) -> Option<String> {
    if ours == theirs || theirs == base {
        return Some(ours.to_string());
    }
    if ours == base {
        return Some(theirs.to_string());
    }
    // lines with their ends, so the pieces put together are the text;
    // each line a number, the same for the same line
    let mut ids = HashMap::new();
    let (b, o, t) = (number(&mut ids, base), number(&mut ids, ours), number(&mut ids, theirs));
    let (ol, tl): (Vec<&str>, Vec<&str>) = (ours.split_inclusive('\n').collect(), theirs.split_inclusive('\n').collect());
    // for each base line, the line of each side it is (kept as)
    let mo = kept(&b, &o)?;
    let mt = kept(&b, &t)?;
    let mut out = String::with_capacity(ours.len().max(theirs.len()));
    let (mut bi, mut oi, mut ti) = (0, 0, 0);
    loop {
        // the next base line both kept, or the ends
        let next = (bi..b.len()).find(|&i| mo[i].is_some() && mt[i].is_some());
        let (be, oe, te) = match next {
            Some(i) => (i, mo[i].expect("kept"), mt[i].expect("kept")),
            None => (b.len(), o.len(), t.len()),
        };
        let (bs, os, ts) = (&b[bi..be], &o[oi..oe], &t[ti..te]);
        if os == bs {
            out.extend(tl[ti..te].iter().copied());
        } else if ts == bs || os == ts {
            out.extend(ol[oi..oe].iter().copied());
        } else {
            return None;
        }
        let Some(_) = next else { return Some(out) };
        out.push_str(ol[oe]);
        (bi, oi, ti) = (be + 1, oe + 1, te + 1);
    }
}

/// Which lines of `ours` (each with its end) are `base`'s own, kept as
/// they were: true for each that is. None where the two are too unlike
/// to say (`MOST`). What a Put may tidy is what is not the file's own
/// (`text::trim_trailing_blanks_since`).
pub fn kept_lines(base: &str, ours: &str) -> Option<Vec<bool>> {
    let mut ids = HashMap::new();
    let (b, o) = (number(&mut ids, base), number(&mut ids, ours));
    let mut own = vec![false; o.len()];
    for at in kept(&b, &o)?.into_iter().flatten() {
        own[at] = true;
    }
    Some(own)
}

/// For each line of `a`, the line of `b` it is kept as, in a longest
/// run of lines common to both in order (Myers, "An O(ND) Difference
/// Algorithm"). None past `MOST` differences.
fn kept(a: &[u32], b: &[u32]) -> Option<Vec<Option<usize>>> {
    let mut out = vec![None; a.len()];
    // what is the same at both ends is kept as it is
    let pre = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let suf = a[pre..].iter().rev().zip(b[pre..].iter().rev()).take_while(|(x, y)| x == y).count();
    for i in 0..pre {
        out[i] = Some(i);
    }
    for k in 0..suf {
        out[a.len() - suf + k] = Some(b.len() - suf + k);
    }
    let (a2, b2) = (&a[pre..a.len() - suf], &b[pre..b.len() - suf]);
    let (n, m) = (a2.len() as isize, b2.len() as isize);
    if n == 0 || m == 0 {
        return Some(out);
    }
    // v[off + k]: how far along `a2` the furthest path on diagonal k
    // (x - y) has come; `trace[d]`, v's diagonals -d-1..=d+1 as they
    // were before the paths of d differences were made
    let most = (n + m).min(MOST as isize);
    let off = most + 1;
    let mut v = vec![0isize; (2 * most + 3) as usize];
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let mut found = None;
    'search: for d in 0..=most {
        trace.push(v[(off - d - 1) as usize..=(off + d + 1) as usize].to_vec());
        for k in (-d..=d).step_by(2) {
            let down = k == -d || (k != d && v[(off + k - 1) as usize] < v[(off + k + 1) as usize]);
            let mut x = if down { v[(off + k + 1) as usize] } else { v[(off + k - 1) as usize] + 1 };
            let mut y = x - k;
            while x < n && y < m && a2[x as usize] == b2[y as usize] {
                x += 1;
                y += 1;
            }
            v[(off + k) as usize] = x;
            if x >= n && y >= m {
                found = Some(d);
                break 'search;
            }
        }
    }
    // back along the path from the end: the lines of each step's run
    // of the same are those kept
    let (mut x, mut y) = (n, m);
    for d in (0..=found?).rev() {
        let row = &trace[d as usize];
        let at = |k: isize| row[(k + d + 1) as usize];
        let k = x - y;
        let pk = if k == -d || (k != d && at(k - 1) < at(k + 1)) { k + 1 } else { k - 1 };
        let (px, py) = (at(pk), at(pk) - pk);
        while x > px && y > py {
            x -= 1;
            y -= 1;
            out[pre + x as usize] = Some(pre + y as usize);
        }
        (x, y) = (px, py);
    }
    Some(out)
}

/// The lines of `s`, each as a number: the same for the same line.
fn number<'a>(ids: &mut HashMap<&'a str, u32>, s: &'a str) -> Vec<u32> {
    s.split_inclusive('\n')
        .map(|l| {
            let n = ids.len() as u32;
            *ids.entry(l).or_insert(n)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lines both texts have in order, by `kept`.
    fn common(a: &str, b: &str) -> String {
        let (al, bl): (Vec<&str>, Vec<&str>) = (a.lines().collect(), b.lines().collect());
        let mut ids = HashMap::new();
        let k = kept(&number(&mut ids, a), &number(&mut ids, b)).unwrap();
        let mut last = None;
        let mut out = String::new();
        for (i, j) in k.iter().enumerate().filter_map(|(i, j)| j.map(|j| (i, j))) {
            assert_eq!(al[i], bl[j], "a kept line is the same line");
            assert!(last.is_none_or(|l| j > l), "and in order");
            last = Some(j);
            out.push_str(al[i]);
        }
        out
    }

    #[test]
    fn the_lines_kept_are_a_longest_run_common_to_both() {
        assert_eq!(common("a\nb\nc\na\nb\nb\na\n", "c\nb\na\nb\na\nc\n").len(), 4, "Myers' own example: four kept");
        assert_eq!(common("a\nb\nc\n", "a\nb\nc\n"), "abc");
        assert_eq!(common("a\nb\nc\n", "x\ny\n"), "");
        assert_eq!(common("a\nb\nc\nd\n", "a\nc\nd\n"), "acd");
        assert_eq!(common("a\nc\nd\n", "a\nb\nc\nd\ne\n"), "acd");
        assert_eq!(common("", "a\n"), "");
        assert_eq!(common("x\na\nb\ny\n", "p\na\nq\nb\nr\n"), "ab");
    }

    #[test]
    fn changes_apart_are_merged_and_changes_to_the_same_lines_are_not() {
        let base = "one\ntwo\nthree\nfour\nfive\nsix\n";
        // each side its own lines
        let ours = "ONE\ntwo\nthree\nfour\nfive\nsix\n";
        let theirs = "one\ntwo\nthree\nfour\nfive\nSIX\nseven\n";
        assert_eq!(merge3(base, ours, theirs).as_deref(), Some("ONE\ntwo\nthree\nfour\nfive\nSIX\nseven\n"));
        assert_eq!(merge3(base, theirs, ours).as_deref(), Some("ONE\ntwo\nthree\nfour\nfive\nSIX\nseven\n"));
        // a line taken out here, one put in there
        assert_eq!(merge3(base, "one\nthree\nfour\nfive\nsix\n", "one\ntwo\nthree\nfour\nnew\nfive\nsix\n").as_deref(), Some("one\nthree\nfour\nnew\nfive\nsix\n"));
        // the same change made by both is made once
        assert_eq!(merge3(base, ours, ours).as_deref(), Some(ours));
        assert_eq!(merge3(base, "one\ntwo\n3\nfour\nfive\nsix\n", "one\ntwo\n3\nfour\nfive\n6\n").as_deref(), Some("one\ntwo\n3\nfour\nfive\n6\n"));
        // one side unchanged: the other's
        assert_eq!(merge3(base, base, theirs).as_deref(), Some(theirs));
        assert_eq!(merge3(base, ours, base).as_deref(), Some(ours));
        // the same line changed two ways, or lines next to each other: no merge
        assert_eq!(merge3(base, "one\nTWO\nthree\nfour\nfive\nsix\n", "one\n2\nthree\nfour\nfive\nsix\n"), None);
        assert_eq!(merge3(base, "one\nTWO\nthree\nfour\nfive\nsix\n", "one\ntwo\nTHREE\nfour\nfive\nsix\n"), None);
        // a last line with no end to it is a line
        assert_eq!(merge3("a\nb\nc", "A\nb\nc", "a\nb\nC").as_deref(), Some("A\nb\nC"));
        // nothing in common but the base's being gone from both
        assert_eq!(merge3("", "mine\n", "theirs\n"), None);
    }

    #[test]
    fn texts_too_unlike_are_not_merged() {
        let base: String = (0..3 * MOST).map(|i| format!("b{i}\n")).collect();
        let ours: String = (0..3 * MOST).map(|i| format!("o{i}\n")).collect();
        assert_eq!(merge3(&base, &ours, &format!("{base}more\n")), None);
    }
}
