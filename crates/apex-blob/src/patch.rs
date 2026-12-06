//! A version as zstd makes it from the one before: the old bytes are
//! the prefix it refers back into (`zstd --patch-from`), over a window
//! as long as both, with long-distance matching -- a file rewritten,
//! most of it where it was or moved, comes to little more than what is
//! new in it. For a side that holds the old version whole.

use std::io::{Read, Write};

/// The longest an old and a new version may be together and still be
/// patched one from the other: zstd's window, a gigabyte. Longer, and
/// the new one goes as its chunks.
pub const MOST: usize = 1 << 30;

/// The window that holds both, as a power of two (zstd's least is 10).
fn window(old: usize, new: usize) -> u32 {
    let n = (old + new).max(1 << 10);
    (usize::BITS - (n - 1).leading_zeros()).clamp(10, 30)
}

/// `new`, made from `old`. None when they are too long together.
pub fn make(old: &[u8], new: &[u8]) -> Option<Vec<u8>> {
    if old.len() + new.len() > MOST {
        return None;
    }
    let mut out = Vec::new();
    let mut e = zstd::stream::write::Encoder::with_ref_prefix(&mut out, 3, old).ok()?;
    e.window_log(window(old.len(), new.len())).ok()?;
    e.long_distance_matching(true).ok()?;
    e.include_contentsize(true).ok()?;
    e.set_pledged_src_size(Some(new.len() as u64)).ok()?;
    e.write_all(new).ok()?;
    e.finish().ok()?;
    Some(out)
}

/// The new version from `old` and the patch made from it; none longer
/// than `most`. An error says why not.
pub fn apply(old: &[u8], patch: &[u8], most: usize) -> Result<Vec<u8>, String> {
    let mut d = zstd::stream::read::Decoder::with_ref_prefix(patch, old).map_err(|e| e.to_string())?;
    d.window_log_max(30).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    d.take(most as u64 + 1).read_to_end(&mut out).map_err(|e| format!("patch: {e}"))?;
    if out.len() > most {
        return Err(format!("patch: more than {most} bytes"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn a_version_rewritten_little_goes_as_little() {
        let old = noise(8 << 20, 3);
        // a PDF's save: something put in, something moved, a tail added
        let mut new = old.clone();
        new.splice(1000..1000, b"/Annots [12 0 R]".iter().copied());
        let moved: Vec<u8> = new.drain(2 << 20..(2 << 20) + 50_000).collect();
        new.extend_from_slice(&moved);
        new.extend_from_slice(&noise(3000, 4));
        let p = make(&old, &new).unwrap();
        assert!(p.len() < 20_000, "{} bytes", p.len());
        assert_eq!(apply(&old, &p, new.len()).unwrap(), new);
        // nothing like it: as large as it is, near enough
        let other = noise(1 << 20, 5);
        let p = make(&old, &other).unwrap();
        assert_eq!(apply(&old, &p, other.len()).unwrap(), other);
        // and from nothing
        let p = make(&[], b"apex").unwrap();
        assert_eq!(apply(&[], &p, 4).unwrap(), b"apex");
    }

    #[test]
    fn a_patch_applies_to_its_own_old_version_and_says_when_it_is_too_long() {
        let old = noise(100_000, 6);
        let mut new = old.clone();
        new[500] ^= 1;
        let p = make(&old, &new).unwrap();
        assert!(apply(&old, &p, 10).unwrap_err().contains("more than 10"));
        assert!(apply(&old, b"not a patch", 1 << 20).is_err());
    }
}
