//! How versions and chunks go over a stream of the session's I/O plane
//! (`apex-blob:`, DESIGN.md "Bytes"): records, each its length (four
//! bytes, big-endian) and then itself, however the stream's frames cut
//! them. A side reads them as they come (`Records`).
//!
//! - A file's version (`Said`): its id and manifest, or why there is
//!   none -- the answer to `GET apex-blob:file:PATH`, one record, and,
//!   watched, one more for each change.
//! - A chunk (`chunk`, `unchunk`): its hash and its bytes -- what
//!   `POST apex-blob:get` sends, and `POST apex-blob:put` is sent.
//! - Hashes (`hashes`, `unhashes`): 32 bytes each, back to back -- what
//!   `POST apex-blob:get` and `apex-blob:missing` are asked.

use serde::{Deserialize, Serialize};

use crate::{Hash, Manifest};

/// What a file is now, as the host says it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Said {
    Version { id: Hash, manifest: Manifest },
    /// No version: not there, not readable, too large; in words.
    Gone(String),
}

impl Said {
    pub fn encode(&self) -> Vec<u8> {
        record(&postcard::to_stdvec(self).expect("encodes"))
    }

    pub fn decode(bytes: &[u8]) -> Option<Said> {
        postcard::from_bytes(bytes).ok()
    }
}

/// `payload` as a record.
pub fn record(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 4);
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
    out
}

/// A chunk as a record: its hash, then its bytes.
pub fn chunk(h: &Hash, bytes: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(bytes.len() + 32);
    p.extend_from_slice(&h.0);
    p.extend_from_slice(bytes);
    record(&p)
}

/// A chunk record's payload as its hash and bytes, when they agree.
pub fn unchunk(payload: &[u8]) -> Option<(Hash, &[u8])> {
    let (h, bytes) = (payload.get(..32)?, &payload[32..]);
    let h = Hash(h.try_into().ok()?);
    (Hash::of(bytes) == h).then_some((h, bytes))
}

pub fn hashes(hs: &[Hash]) -> Vec<u8> {
    hs.iter().flat_map(|h| h.0).collect()
}

/// Hashes back to back; None when they are not whole.
pub fn unhashes(bytes: &[u8]) -> Option<Vec<Hash>> {
    (bytes.len() % 32 == 0).then(|| bytes.chunks(32).map(|c| Hash(c.try_into().expect("32"))).collect())
}

/// The most a record may say it is: more is no stream of these.
pub const MOST_RECORD: usize = 64 << 20;

/// Records read off a stream as its bytes come.
#[derive(Default)]
pub struct Records {
    buf: Vec<u8>,
}

impl Records {
    /// What came; then each record whole by now, in order. An error when
    /// what came is no record.
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<Vec<u8>>, String> {
        self.buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        let mut at = 0;
        while self.buf.len() - at >= 4 {
            let n = u32::from_be_bytes(self.buf[at..at + 4].try_into().expect("4")) as usize;
            if n > MOST_RECORD {
                return Err(format!("a record of {n} bytes"));
            }
            if self.buf.len() - at - 4 < n {
                break;
            }
            out.push(self.buf[at + 4..at + 4 + n].to_vec());
            at += 4 + n;
        }
        self.buf.drain(..at);
        Ok(out)
    }

    /// Whether a record was begun and not finished.
    pub fn partial(&self) -> bool {
        !self.buf.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_come_whole_however_the_stream_cuts_them() {
        let (m, _) = Manifest::of(b"apex");
        let said = Said::Version { id: m.id(), manifest: m };
        let h = Hash::of(b"chunk");
        let mut bytes = said.encode();
        bytes.extend(chunk(&h, b"chunk"));
        bytes.extend(Said::Gone("no such file".into()).encode());
        // one byte at a time
        let mut r = Records::default();
        let mut got = Vec::new();
        for b in &bytes {
            got.extend(r.push(std::slice::from_ref(b)).unwrap());
        }
        assert!(!r.partial());
        assert_eq!(got.len(), 3);
        assert_eq!(Said::decode(&got[0]), Some(said));
        assert_eq!(unchunk(&got[1]), Some((h, &b"chunk"[..])));
        assert_eq!(Said::decode(&got[2]), Some(Said::Gone("no such file".into())));
        // a chunk that is not what it says is none
        assert_eq!(unchunk(&chunk(&h, b"chunK")[4..]), None);
        // nor is a length past reason a record
        assert!(Records::default().push(&u32::MAX.to_be_bytes()).is_err());
        let hs = vec![h, Hash::of(b"x")];
        assert_eq!(unhashes(&hashes(&hs)), Some(hs));
        assert_eq!(unhashes(&[0; 31]), None);
    }
}
