//! A file's bytes as apex keeps and moves them (DESIGN.md "Bytes"):
//! the one way a file's bytes go between the session's host and an
//! app, whatever the file is and however it is shown.
//!
//! - **Chunks**, cut where the content says (`chunk`, FastCDC) and then
//!   at a line's end (`line_cut`), so a text's are runs of its lines: an
//!   edit moves the cuts near it and no others, so two versions of a
//!   file share most of their chunks. Each is named by its hash
//!   (`Hash`, blake3).
//! - **A version is a manifest** (`Manifest`): its chunks in order, with
//!   their lengths. It is named by its own hash: the version's id,
//!   which says whether two copies are the same without either being
//!   whole.
//! - **A store** (`Store`) of both, on disk, by name: the daemon's, of
//!   the files it serves; an app's, a cache of what it has been sent,
//!   kept between sessions and let go of oldest first.
//! - **A patch** (`patch`): a version as zstd makes it from the one
//!   before (`--patch-from`), for a side that holds that one already --
//!   a file rewritten, most of it as it was, goes as what changed.

pub mod chunk;
pub mod patch;
pub mod store;
pub mod wire;

use serde::{Deserialize, Serialize};

pub use store::Store;

/// What a chunk or a manifest is named by: the blake3 hash of its bytes.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Hash(pub [u8; 32]);

impl Hash {
    pub fn of(bytes: &[u8]) -> Hash {
        Hash(*blake3::hash(bytes).as_bytes())
    }

    pub fn hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The hash written as `hex` writes it; None for anything else.
    pub fn parse(s: &str) -> Option<Hash> {
        let s = s.as_bytes();
        if s.len() != 64 {
            return None;
        }
        let mut out = [0u8; 32];
        for (i, pair) in s.chunks(2).enumerate() {
            let d = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
            out[i] = d(pair[0])? << 4 | d(pair[1])?;
        }
        Some(Hash(out))
    }
}

impl std::fmt::Debug for Hash {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", &self.hex()[..12])
    }
}

impl std::fmt::Display for Hash {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.hex())
    }
}

/// A version of a file: its chunks, in order, each with its length.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub chunks: Vec<(Hash, u32)>,
}

impl Manifest {
    /// The bytes' manifest, and the chunks it names with their bytes.
    pub fn of(bytes: &[u8]) -> (Manifest, Vec<(Hash, &[u8])>) {
        let parts: Vec<(Hash, &[u8])> = chunk::line_cuts(bytes).map(|r| (Hash::of(&bytes[r.clone()]), &bytes[r])).collect();
        (Manifest { chunks: parts.iter().map(|(h, b)| (*h, b.len() as u32)).collect() }, parts)
    }

    /// How long the version is.
    pub fn len(&self) -> u64 {
        self.chunks.iter().map(|(_, n)| u64::from(*n)).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// As it is kept and sent.
    pub fn encode(&self) -> Vec<u8> {
        postcard::to_stdvec(self).expect("a manifest encodes")
    }

    pub fn decode(bytes: &[u8]) -> Option<Manifest> {
        postcard::from_bytes(bytes).ok()
    }

    /// The version's id: its manifest's hash.
    pub fn id(&self) -> Hash {
        Hash::of(&self.encode())
    }

    /// The chunks bytes `from..to` of the version are in, each with
    /// where it starts.
    pub fn covering(&self, from: u64, to: u64) -> Vec<(u64, Hash, u32)> {
        let mut at = 0u64;
        let mut out = Vec::new();
        for (h, n) in &self.chunks {
            let end = at + u64::from(*n);
            if end > from && at < to {
                out.push((at, *h, *n));
            }
            at = end;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hash_is_written_and_read_back_and_nothing_else_reads_as_one() {
        let h = Hash::of(b"apex");
        assert_eq!(Hash::parse(&h.hex()), Some(h));
        assert_eq!(Hash::parse("xyz"), None);
        assert_eq!(Hash::parse(&"g".repeat(64)), None);
    }

    #[test]
    fn a_manifest_names_its_chunks_in_order_and_its_id_is_its_own() {
        let bytes: Vec<u8> = (0..300_000u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
        let (m, parts) = Manifest::of(&bytes);
        assert!(parts.len() > 1, "{} chunks", parts.len());
        assert_eq!(m.len(), bytes.len() as u64);
        assert_eq!(parts.iter().flat_map(|(_, b)| b.iter().copied()).collect::<Vec<_>>(), bytes);
        assert_eq!(Manifest::decode(&m.encode()), Some(m.clone()));
        assert_eq!(m.id(), Hash::of(&m.encode()));
        // the chunks a range is in: the first, and through the one its
        // last byte is in
        let all = m.covering(0, m.len());
        assert_eq!(all.len(), m.chunks.len());
        let first = m.chunks[0].1 as u64;
        assert_eq!(m.covering(0, 1).len(), 1);
        assert_eq!(m.covering(first - 1, first + 1).len(), 2);
        assert_eq!(m.covering(first, first + 1)[0].0, first);
        assert!(Manifest::default().is_empty() && Manifest::of(b"").0.chunks.is_empty());
    }
}
