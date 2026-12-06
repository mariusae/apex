//! Where bytes are cut into chunks: FastCDC (Xia et al., 2016), with
//! its normalized chunking. A gear hash rolls over the bytes, and a
//! chunk ends where its top bits are all zero -- a harder test before
//! the chunk is as long as it is meant to be on average, an easier one
//! after -- and never shorter than `MIN` or longer than `MAX`. The cuts
//! are the content's own: bytes put in or taken out move the cuts near
//! them, and those past the next cut fall where they fell before.

use std::ops::Range;

/// No chunk is shorter than this, but the last.
pub const MIN: usize = 16 << 10;
/// What a chunk is meant to be, on average.
pub const AVG: usize = 64 << 10;
/// No chunk is longer than this.
pub const MAX: usize = 256 << 10;

/// The gear table: a number for each byte, fixed for good (every store
/// and every app must cut alike), from splitmix64.
const GEAR: [u64; 256] = {
    let mut t = [0u64; 256];
    let mut x: u64 = 0x6170_6578_6170_6578; // "apexapex"
    let mut i = 0;
    while i < 256 {
        x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = x;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        t[i] = z ^ (z >> 31);
        i += 1;
    }
    t
};

/// The top `n` bits.
const fn top(n: u32) -> u64 {
    !0u64 << (64 - n)
}

/// log2(AVG) is 16: two bits harder before it, two easier after.
const HARD: u64 = top(18);
const EASY: u64 = top(14);

/// Where the first chunk of `data` ends.
fn cut(data: &[u8]) -> usize {
    cut_by(data).0
}

/// Where the first chunk of `data` ends, and whether that is said by
/// what is in it: no more bytes after `data` would move it.
fn cut_by(data: &[u8]) -> (usize, bool) {
    let n = data.len();
    if n <= MIN {
        return (n, false);
    }
    let end = n.min(MAX);
    let mid = AVG.min(end);
    let mut h: u64 = 0;
    let mut i = MIN;
    while i < mid {
        h = (h << 1).wrapping_add(GEAR[data[i] as usize]);
        if h & HARD == 0 {
            return (i + 1, true);
        }
        i += 1;
    }
    while i < end {
        h = (h << 1).wrapping_add(GEAR[data[i] as usize]);
        if h & EASY == 0 {
            return (i + 1, true);
        }
        i += 1;
    }
    (end, end == MAX)
}

/// The chunks of `data`, in order, as ranges of it. None for no bytes.
pub fn cuts(data: &[u8]) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        if at >= data.len() {
            return None;
        }
        let n = cut(&data[at..]);
        let r = at..at + n;
        at += n;
        Some(r)
    })
}

/// Where the first chunk of `rest` ends, cut as `cuts` would and then
/// at the end of the line that falls in -- a chunk holds whole lines --
/// unless no line ends before `MAX`, when it is cut after the last line
/// end before (or, a line longer than a chunk, where a rune starts,
/// never between a `\r` and its `\n`). `end`: `rest` is all there is.
/// None when what follows `rest` could move the cut: a text held in
/// pieces is cut as it would be whole, a piece at a time.
pub fn line_cut(rest: &[u8], end: bool) -> Option<usize> {
    if rest.is_empty() {
        return None;
    }
    let (n, said) = cut_by(rest);
    if !said && !end {
        return None;
    }
    if rest[n - 1] == b'\n' || n == rest.len() && end {
        return Some(n);
    }
    if n < MAX {
        if let Some(i) = rest[n..rest.len().min(MAX)].iter().position(|b| *b == b'\n') {
            return Some(n + i + 1);
        }
        // (every decision looks at no more than MAX + 1 bytes)
        if !end && rest.len() <= MAX {
            return None;
        }
    }
    let most = rest.len().min(MAX);
    if let Some(i) = rest[..most].iter().rposition(|b| *b == b'\n') {
        return Some(i + 1);
    }
    // (a line longer than a chunk: where it is cut is where a rune
    // starts, which the next byte says)
    if !end && rest.len() <= MAX {
        return None;
    }
    let mut n = most;
    while n > 1 && n < rest.len() && ((rest[n] & 0xC0) == 0x80 || (rest[n] == b'\n' && rest[n - 1] == b'\r')) {
        n -= 1;
    }
    Some(n)
}

/// The chunks of `data`, cut by `line_cut`: a text's are its lines, a
/// run of them each, and no rune cut in two. Every file's version is cut
/// so (`Manifest::of`), text or not: one cut for every file.
pub fn line_cuts(data: &[u8]) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        let n = line_cut(&data[at..], true)?;
        let r = at..at + n;
        at += n;
        Some(r)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bytes that look like nothing in particular, the same each time.
    fn noise(n: usize, seed: u64) -> Vec<u8> {
        let mut x = seed;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect()
    }

    #[test]
    fn chunks_cover_the_bytes_within_their_bounds() {
        let data = noise(4 << 20, 1);
        let rs: Vec<_> = cuts(&data).collect();
        assert_eq!(rs.first().unwrap().start, 0);
        assert_eq!(rs.last().unwrap().end, data.len());
        assert!(rs.windows(2).all(|w| w[0].end == w[1].start));
        for r in &rs[..rs.len() - 1] {
            assert!((MIN..=MAX).contains(&r.len()), "{}", r.len());
        }
        let avg = data.len() / rs.len();
        assert!((AVG / 2..AVG * 2).contains(&avg), "averages {avg}");
        assert!(cuts(&[]).next().is_none());
        assert_eq!(cuts(&data[..100]).collect::<Vec<_>>(), vec![0..100]);
    }

    #[test]
    fn a_texts_chunks_are_whole_lines_and_whole_runes() {
        // lines of words, and one long line of runes wider than a byte
        let mut text = String::new();
        let mut x = 7u64;
        while text.len() < 3 << 20 {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            text.push_str(&format!("line {} of the text, {}\n", x >> 40, "é".repeat((x >> 58) as usize)));
        }
        text.push_str(&"ü".repeat(MAX));
        text.push_str("\nend");
        let b = text.as_bytes();
        let rs: Vec<_> = line_cuts(b).collect();
        assert_eq!((rs.first().unwrap().start, rs.last().unwrap().end), (0, b.len()));
        assert!(rs.windows(2).all(|w| w[0].end == w[1].start));
        for r in &rs {
            assert!(std::str::from_utf8(&b[r.clone()]).is_ok(), "a rune cut in two");
            assert!(r.len() <= MAX + 1, "{}", r.len());
        }
        // cut a piece at a time, as much as is sure each time, the same
        let mut got = Vec::new();
        let (mut at, mut have) = (0, 0);
        for piece in b.chunks(50_000) {
            have += piece.len();
            while let Some(n) = line_cut(&b[at..have], have == b.len()) {
                got.push(at..at + n);
                at += n;
            }
        }
        assert_eq!(got, rs);
        // every chunk but the long line's and the last ends a line
        let ends = rs.iter().filter(|r| b[r.end - 1] == b'\n').count();
        assert!(ends + 3 >= rs.len(), "{ends} of {}", rs.len());
    }

    #[test]
    fn bytes_put_in_move_only_the_cuts_near_them() {
        let data = noise(4 << 20, 2);
        let mut edited = data.clone();
        // a few bytes put in, a third of the way in
        let at = data.len() / 3;
        edited.splice(at..at, b"apex was here".iter().copied());
        let chunks = |d: &[u8]| cuts(d).map(|r| d[r].to_vec()).collect::<std::collections::HashSet<_>>();
        let (before, after) = (chunks(&data), chunks(&edited));
        let new = after.difference(&before).count();
        assert!(new <= 2, "{new} chunks of {} are new", after.len());
    }
}
