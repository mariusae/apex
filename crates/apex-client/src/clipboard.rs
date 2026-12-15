//! The Mac's clipboard for programs in a session's terminals, on any
//! host (`apex_server::clip`): a program there that reads it (a stand-in
//! xclip, wl-paste or xsel: Claude Code's ^V) is answered from here, and
//! what one puts there (xclip -i, wl-copy) is put here.
//!
//! In the daemon's words: `TARGETS` is what there is (`image/png` for any
//! image, `image/jpeg` for a JPEG as it is, `text`); `text` what ⌘V
//! would paste (a file copied in the Finder is its path); `image/png` the image as a PNG (a TIFF -- a screenshot copied -- or a
//! JPEG made one); `image/jpeg` a JPEG as it is. What a password manager
//! put there, and marked as it does, is the user's to paste and no
//! program's to read.

#![cfg(target_os = "macos")]

use std::time::Duration;

use objc::{class, msg_send, sel, sel_impl};

use crate::dragdata::{as_png, bytes, has, ns, Id};

const TEXT: &str = "public.utf8-plain-text";
const PNG: &str = "public.png";
const JPEG: &str = "public.jpeg";
const TIFF: [&str; 2] = ["public.tiff", "NSTIFFPboardType"];
const FILE: &str = "public.file-url";
/// The mark of a password (nspasteboard.org).
const SECRET: &str = "org.nspasteboard.ConcealedType";

fn general() -> Id {
    // SAFETY: the shared pasteboard, on the main thread
    unsafe { msg_send![class!(NSPasteboard), generalPasteboard] }
}

/// What there is on `pb`, in the daemon's words, the best first.
fn targets(pb: Id) -> Vec<&'static str> {
    let mut out = Vec::new();
    // SAFETY: plain pasteboard queries on the main thread
    unsafe {
        if has(pb, &[PNG, JPEG, TIFF[0], TIFF[1]]) {
            out.push("image/png");
        }
        if has(pb, &[JPEG]) {
            out.push("image/jpeg");
        }
        if has(pb, &[TEXT, FILE]) {
            out.push("text");
        }
    }
    out
}

/// What there is of `want` on `pb`, as its bytes; none when there is
/// none. `text` is what ⌘V would paste.
fn read(pb: Id, want: &str, text: impl FnOnce() -> Option<String>) -> Option<Vec<u8>> {
    // SAFETY: as `targets`
    unsafe {
        match want {
            "TARGETS" => Some(targets(pb).join("\n").into_bytes()),
            "text" => text().map(String::into_bytes),
            "image/jpeg" => bytes(msg_send![pb, dataForType: ns(JPEG)]),
            "image/png" => bytes(msg_send![pb, dataForType: ns(PNG)]).or_else(|| [TIFF[0], TIFF[1], JPEG].into_iter().find_map(|t| as_png(msg_send![pb, dataForType: ns(t)]))),
            _ => None,
        }
    }
}

/// An image a program put on the clipboard (text comes as OSC 52's
/// does, `ServerMsg::Clipboard`).
pub fn put(want: &str, data: &[u8]) {
    let ty = match want {
        "image/png" => PNG,
        "image/jpeg" => JPEG,
        _ => return,
    };
    let pb = general();
    // SAFETY: an NSData of our bytes set on the shared pasteboard, main thread
    unsafe {
        let d: Id = msg_send![class!(NSData), dataWithBytes: data.as_ptr() length: data.len()];
        let _: isize = msg_send![pb, clearContents];
        let _: bool = msg_send![pb, setData: d forType: ns(ty)];
    }
}

/// The answer to a read of `want` on `pb`: its status and its bytes.
fn answer_of(pb: Id, want: &str, text: impl FnOnce() -> Option<String>) -> (&'static str, Vec<u8>) {
    // SAFETY: as `targets`
    if unsafe { has(pb, &[SECRET]) } {
        return ("403", b"what is copied is marked a password, and is not read".to_vec());
    }
    match read(pb, want, text) {
        Some(b) => ("200", b),
        None => ("404", Vec::new()),
    }
}

/// Answer the daemon's clipboard read `id`: read here, now, then sent on
/// a thread, paced, so an image keeps no key waiting. `text`: the
/// clipboard's, as ⌘V has it.
pub fn answer(plane: apex_server::plane::IoPlane, id: u64, want: &str, text: impl FnOnce() -> Option<String>) {
    let (status, body) = answer_of(general(), want, text);
    std::thread::spawn(move || {
        let _ = plane.put_paced("PUT", &format!("apex-clip-answer:{id}"), &[("Status", status)], &body, Duration::from_secs(60));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pasteboard of the test's own: the user's is not touched.
    fn board(kinds: &[(&str, &[u8])]) -> Id {
        // SAFETY: a pasteboard no one else has, data of our bytes set on it
        unsafe {
            let pb: Id = msg_send![class!(NSPasteboard), pasteboardWithUniqueName];
            let _: isize = msg_send![pb, clearContents];
            for (ty, b) in kinds {
                let d: Id = msg_send![class!(NSData), dataWithBytes: b.as_ptr() length: b.len()];
                let _: bool = msg_send![pb, setData: d forType: ns(ty)];
            }
            pb
        }
    }

    #[test]
    fn a_program_is_answered_what_a_paste_has() {
        let pb = board(&[(TEXT, b"a.txt"), (FILE, b"file:///tmp/a.txt")]);
        assert_eq!(answer_of(pb, "TARGETS", || None), ("200", b"text".to_vec()));
        assert_eq!(answer_of(pb, "text", || Some("/tmp/a.txt".into())), ("200", b"/tmp/a.txt".to_vec()), "as the paste says it");
        assert_eq!(answer_of(pb, "image/png", || None).0, "404");
    }

    #[test]
    fn a_password_is_not_read() {
        let pb = board(&[(TEXT, b"hunter2"), (SECRET, b"1")]);
        for want in ["TARGETS", "text", "image/png"] {
            let (status, said) = answer_of(pb, want, || Some("hunter2".into()));
            assert_eq!(status, "403", "{want}");
            assert!(!String::from_utf8_lossy(&said).contains("hunter2"));
        }
    }
}
