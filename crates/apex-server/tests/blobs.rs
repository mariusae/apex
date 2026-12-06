//! A file's bytes between a daemon and an app over the session's I/O
//! plane (`apex-blob:`, `blobs.rs`): read, watched, and written back as
//! a patch, through a daemon on a socket.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use apex_blob::wire::Said;
use apex_blob::Store;
use apex_server::blobs::{self, Host, PlaneHost};
use apex_server::daemon::Daemon;
use apex_server::remote::Remote;

fn daemon() -> PathBuf {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("apex-blobs-test-{}-{n}.sock", std::process::id()));
    let p = path.clone();
    std::thread::spawn(move || Daemon::run_with(&p, "main", None).unwrap());
    let deadline = Instant::now() + Duration::from_secs(5);
    while !path.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    path
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("apex-blobs-it-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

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
fn a_file_is_read_watched_and_written_back_as_what_changed() {
    let sock = daemon();
    let r = Remote::connect(&sock, "main", "app").unwrap();
    let host = PlaneHost(r.io_plane());
    let dir = scratch("round");
    let app = Store::open(dir.join("app-store"), 1 << 30).unwrap();
    let path = dir.join("paper.pdf");
    let p = path.to_str().unwrap();
    let v1 = noise(3 << 20, 21);
    std::fs::write(&path, &v1).unwrap();

    // read: all of it comes, said as it comes
    let mut said = Vec::new();
    let (id1, got) = blobs::read(&host, &app, p, None, &mut |a, b| said.push((a, b))).unwrap();
    assert_eq!(got, v1);
    assert!(said.len() > 2 && said.last() == Some(&(v1.len() as u64, v1.len() as u64)), "{said:?}");

    // watched from what is had: nothing, until it changes on the host
    let w = host.watch(p, Some(id1));
    assert!(w.rx.recv_timeout(Duration::from_millis(500)).is_err());
    let mut v2 = v1.clone();
    v2.splice(1_000_000..1_000_000, b"changed on the host".iter().copied());
    std::fs::write(&path, &v2).unwrap();
    let Said::Version { id: id2, manifest } = w.rx.recv_timeout(Duration::from_secs(10)).expect("the change said") else { panic!() };
    let mut came = 0;
    let got = blobs::fetch(&host, &app, id2, &manifest, Some(id1), &mut |_, of| came = of).unwrap();
    assert_eq!(got, v2);
    assert!(came < 600_000, "{came} bytes came for a change of a few");
    drop(w);

    // written here, a PDF's save: it goes as a patch, and is the file
    let mut v3 = v2.clone();
    v3.splice(200..200, b"/Annots [12 0 R]".iter().copied());
    v3.extend_from_slice(b"\n12 0 obj << /Type /Annot /Subtype /Highlight >> endobj\n");
    let id3 = blobs::write(&host, &app, p, Some(id2), &v3).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), v3);
    assert_eq!(host.version(p), Said::Version { id: id3, manifest: app.manifest(&id3).unwrap() });

    // a file that is not there, and a request that is nothing, say so
    assert!(blobs::read(&host, &app, dir.join("none.pdf").to_str().unwrap(), None, &mut |_, _| {}).unwrap_err().contains("none.pdf"));
    assert!(host.write(p, apex_blob::Hash::of(b"never sent")).unwrap_err().contains("not all of it"));
    let _ = std::fs::remove_dir_all(&dir);
}
