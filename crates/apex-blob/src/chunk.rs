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
    let n = data.len();
    if n <= MIN {
        return n;
    }
    let end = n.min(MAX);
    let mid = AVG.min(end);
    let mut h: u64 = 0;
    let mut i = MIN;
    while i < mid {
        h = (h << 1).wrapping_add(GEAR[data[i] as usize]);
        if h & HARD == 0 {
            return i + 1;
        }
        i += 1;
    }
    while i < end {
        h = (h << 1).wrapping_add(GEAR[data[i] as usize]);
        if h & EASY == 0 {
            return i + 1;
        }
        i += 1;
    }
    end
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
