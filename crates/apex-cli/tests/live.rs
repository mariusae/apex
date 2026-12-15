//! A PDF open in a window followed as it is written on the host, end to
//! end against a daemon on a thread.

use std::io::Write;
use std::process::Command;
use std::time::{Duration, Instant};

use apex_core::AttachmentKind;
use apex_server::daemon::Daemon;
use apex_server::remote::Remote;

/// Bytes that are a PDF's as far as anything short of drawing it looks.
fn pdf(n: usize, seed: u64) -> Vec<u8> {
    let mut x = seed;
    let mut out = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec();
    out.extend((0..n).map(|_| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x as u8
    }));
    out.extend(b"\nstartxref\n9\n%%EOF\n");
    out
}

#[test]
fn a_pdf_written_over_is_followed_whole_and_only_whole() {
    let sock = std::env::temp_dir().join(format!("apex-live-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&sock); // (one left by a test of the same pid)
    let p = sock.clone();
    std::thread::spawn(move || Daemon::run_with(&p, "main", None).unwrap());
    let deadline = Instant::now() + Duration::from_secs(5);
    while !sock.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    let dir = std::env::temp_dir().join(format!("apex-live-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("paper.pdf");
    let one = pdf(2 << 20, 1);
    std::fs::write(&path, &one).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_apex")).arg(format!("-socket={}", sock.display())).args(["-session=main", "open"]).arg(&path).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let mut r = Remote::connect_as(&sock, "main", "viewer", AttachmentKind::Tool).unwrap();
    // every version the window holds, and when, until it holds `last`
    let follow = |r: &mut Remote, last: &[u8], writing: std::thread::JoinHandle<Instant>| {
        let last = apex_blob::Manifest::of(last).0.id().hex();
        let mut held: Vec<String> = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(20);
        while held.last() != Some(&last) {
            assert!(Instant::now() < deadline, "never came: {held:?}");
            let _ = r.step(Duration::from_millis(5));
            let b = r.node.state.buffers.values().find(|b| b.name.ends_with("paper.pdf")).expect("open");
            assert!(!b.stale() && !b.dirty());
            let id = b.bytes.as_ref().expect("bytes").id.clone();
            if held.last() != Some(&id) {
                held.push(id);
            }
        }
        let here = Instant::now();
        (held, here.saturating_duration_since(writing.join().unwrap()))
    };
    // as LaTeX writes one: emptied, and a part at a time, with pauses
    let mut two = one.clone();
    two.splice(1 << 20..(1 << 20) + 10, *b"another page's words");
    let (to, all) = (path.clone(), two.clone());
    let writing = std::thread::spawn(move || {
        let mut f = std::fs::File::create(to).unwrap();
        for part in all.chunks(all.len() / 8 + 1) {
            f.write_all(part).unwrap();
            std::thread::sleep(Duration::from_millis(250));
        }
        Instant::now() - Duration::from_millis(250)
    });
    let (held, after) = follow(&mut r, &two, writing);
    assert_eq!(held.len(), 2, "the one before, and the whole of the next: {held:?}");
    eprintln!("written in place: whole here {after:?} after it was");
    // and its bytes, as the app has them: from the version before
    let host = r.file_host();
    let store = apex_blob::Store::open(dir.join("store"), 1 << 30).unwrap();
    let (was, _) = store.add(&one).unwrap();
    let id = apex_blob::Hash::parse(&held[1]).unwrap();
    let t = Instant::now();
    let got = apex_server::blobs::fetch_id(&host, &store, id, Some(was), &mut |_, _| {}).unwrap();
    eprintln!("its bytes here in {:?}", t.elapsed());
    assert!(got == two);
    assert!(apex_blob::patch::make(&one, &two).unwrap().len() < 2000, "as little as is new");
    // put in its place whole, as most else does
    let three = pdf(2 << 20, 3);
    let (to, tmp, all) = (path.clone(), dir.join("paper.tmp"), three.clone());
    let writing = std::thread::spawn(move || {
        std::fs::write(&tmp, &all).unwrap();
        std::fs::rename(&tmp, to).unwrap();
        Instant::now()
    });
    let (held, after) = follow(&mut r, &three, writing);
    assert_eq!(held.len(), 2, "{held:?}");
    eprintln!("put in place whole: here {after:?} after it was");
    // nobody here changed it: nothing to undo, and no version but the
    // file's to be held for it
    let b = r.node.state.buffers.values().find(|b| b.name.ends_with("paper.pdf")).expect("open");
    assert!(b.undo.is_empty() && b.versions().iter().all(|v| *v == held[1]), "{:?}", b.versions());
    let _ = std::fs::remove_dir_all(&dir);
}
