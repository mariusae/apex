//! A document's images (DESIGN.md "Figures and a little HTML"): files of
//! the session's host, read as the host's files are -- over the session's
//! I/O plane, or from this machine's disk when the session is here --
//! decoded off the UI's thread, and kept, a bounded few.
//!
//! Nothing here goes anywhere but the host's files. An image's source is
//! asked of `apex_html::host_path` before anything is read: what has a
//! scheme, or a host, is an address, and is never read by being looked
//! at. A read that fails, a file that is no image, one that is too big:
//! each is "not an image", and the document draws its description.
//!
//! What is decoded: PNG, JPEG, GIF (its first frame) and WebP, told by how the
//! file starts, not by its name. Not SVG (a renderer of it reads the
//! files it names), nor anything else.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::RenderImage;

/// The largest file read as an image; the most pixels a side, and bytes
/// decoded, an image may have to be decoded at all; the most a side it
/// is kept at (a larger one is made that small, and still laid out at
/// its own size); and how much of them, decoded, is kept at once.
pub const MOST_FILE: usize = 32 << 20;
pub const MOST_SIDE: u32 = 16384;
pub const MOST_DECODED: u64 = 256 << 20;
pub const KEPT_SIDE: u32 = 4096;
pub const BUDGET: usize = 192 << 20;
/// How many are known of at once, drawn or not.
const MOST_KNOWN: usize = 512;
/// How long before a file that is being drawn is read again, to see
/// whether it changed. (The host's files say nothing of when they were
/// written over the plane: what is asked is the file.)
pub const AGAIN: Duration = Duration::from_secs(30);

/// An image ready to draw: its pixels, and its own size.
#[derive(Clone)]
pub struct Picture {
    pub image: Arc<RenderImage>,
    pub wide: f32,
    pub high: f32,
}

/// What reading a file came to.
pub enum Read {
    Ready { picture: Picture, bytes: usize, mark: u64 },
    /// As it was when last read (`mark`): nothing to do.
    Same,
    /// Unreadable, or no image that is decoded.
    Not,
}

enum State {
    Reading,
    Ready(Picture),
    Not,
}

struct Entry {
    state: State,
    /// Its decoded bytes, a mark of the file's (to tell a change by),
    /// when it was last used and read, and whether it is being read
    /// again now.
    bytes: usize,
    mark: u64,
    used: u64,
    read: Instant,
    again: bool,
}

/// Where a read's result is left by the thread that made it.
pub type Landed = Arc<Mutex<Vec<(String, Read)>>>;

/// A session's images, by the host's path of each.
#[derive(Default)]
pub struct Pictures {
    known: HashMap<String, Entry>,
    landed: Landed,
    held: usize,
    tick: u64,
    /// No longer kept, and still in a window's textures: to be dropped
    /// there (`take_dropped`).
    dropped: Vec<Arc<RenderImage>>,
}

impl Pictures {
    /// The image written as `src` in a document whose directory is
    /// `dir`, if it is read and is one. Not yet asked for, it is asked
    /// for now -- `read` is given its path on the host, the mark it had
    /// when last read, and where to leave what comes of it -- and so is
    /// one read a while ago. An address is nothing, and nothing is asked.
    pub fn get(&mut self, dir: &str, src: &str, read: impl FnOnce(String, u64, Landed)) -> Option<Picture> {
        let path = apex_html::resolve(dir, apex_html::host_path(src)?)?;
        self.land();
        self.tick += 1;
        let now = Instant::now();
        match self.known.get_mut(&path) {
            Some(e) => {
                e.used = self.tick;
                if !e.again && !matches!(e.state, State::Reading) && now.duration_since(e.read) >= AGAIN {
                    e.again = true;
                    read(path, e.mark, self.landed.clone());
                }
                match &e.state {
                    State::Ready(p) => Some(p.clone()),
                    _ => None,
                }
            }
            None => {
                self.forget();
                self.known.insert(path.clone(), Entry { state: State::Reading, bytes: 0, mark: 0, used: self.tick, read: now, again: false });
                read(path, 0, self.landed.clone());
                None
            }
        }
    }

    /// What the reads have left since: kept, the least lately drawn let
    /// go when there is more than the budget.
    fn land(&mut self) {
        let landed = std::mem::take(&mut *self.landed.lock().unwrap());
        for (path, read) in landed {
            let Some(e) = self.known.get_mut(&path) else { continue };
            (e.read, e.again) = (Instant::now(), false);
            let state = match read {
                Read::Same if !matches!(e.state, State::Reading) => continue,
                Read::Ready { picture, bytes, mark } => {
                    self.held += bytes;
                    (State::Ready(picture), bytes, mark)
                }
                Read::Not | Read::Same => (State::Not, 0, 0),
            };
            self.held -= e.bytes;
            if let State::Ready(old) = std::mem::replace(&mut e.state, state.0) {
                self.dropped.push(old.image);
            }
            (e.bytes, e.mark) = (state.1, state.2);
        }
        while self.held > BUDGET {
            let Some(path) = self.known.iter().filter(|(_, e)| e.bytes > 0 && e.used < self.tick).min_by_key(|(_, e)| e.used).map(|(p, _)| p.clone()) else { break };
            self.drop_entry(&path);
        }
    }

    /// Room for one more to be known of: the least lately used gone.
    fn forget(&mut self) {
        while self.known.len() >= MOST_KNOWN {
            let Some(path) = self.known.iter().filter(|(_, e)| !matches!(e.state, State::Reading)).min_by_key(|(_, e)| e.used).map(|(p, _)| p.clone()) else { break };
            self.drop_entry(&path);
        }
    }

    fn drop_entry(&mut self, path: &str) {
        if let Some(e) = self.known.remove(path) {
            self.held -= e.bytes;
            if let State::Ready(p) = e.state {
                self.dropped.push(p.image);
            }
        }
    }

    /// The images let go of since this was last asked, whose textures
    /// are the window's to drop.
    pub fn take_dropped(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.dropped)
    }
}

/// The file at `path` on the host read and decoded, on whatever thread
/// this is called on (never the UI's): over the session's plane, or --
/// with none, the session being this machine's -- from its disk. `mark`
/// is what the file had when last read: the same again is `Same`.
pub fn read(plane: Option<&apex_server::plane::IoPlane>, path: &str, mark: u64) -> Read {
    let bytes = match plane {
        Some(plane) => match plane.fetch("GET", &apex_server::remote::file_url(path), &[], None, Duration::from_secs(30)) {
            Ok((200, _, body)) => body,
            _ => return Read::Not,
        },
        None => match std::fs::metadata(path) {
            Ok(m) if m.is_file() && m.len() as usize <= MOST_FILE => match std::fs::read(path) {
                Ok(b) => b,
                Err(_) => return Read::Not,
            },
            _ => return Read::Not,
        },
    };
    decoded(&bytes, mark)
}

/// A file's bytes as an image; `Same` where they are those marked
/// `mark`.
pub fn decoded(bytes: &[u8], mark: u64) -> Read {
    use std::hash::{Hash, Hasher};
    if bytes.is_empty() || bytes.len() > MOST_FILE {
        return Read::Not;
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    // (never 0, which is "not read yet")
    let now = h.finish() | 1;
    if now == mark {
        return Read::Same;
    }
    let Some(format) = format_of(bytes) else { return Read::Not };
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height, limits.max_alloc) = (Some(MOST_SIDE), Some(MOST_SIDE), Some(MOST_DECODED));
    reader.limits(limits);
    let Ok(img) = reader.decode() else { return Read::Not };
    let (wide, high) = (img.width(), img.height());
    if wide == 0 || high == 0 {
        return Read::Not;
    }
    // kept no larger than a window could want it; laid out at its own size
    let img = if wide.max(high) > KEPT_SIDE { img.resize(KEPT_SIDE, KEPT_SIDE, image::imageops::FilterType::Triangle) } else { img };
    let mut rgba = img.into_rgba8();
    // (gpui's textures are BGRA)
    for p in rgba.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
    let kept = rgba.as_raw().len();
    let image = Arc::new(RenderImage::new(vec![image::Frame::new(rgba)]));
    Read::Ready { picture: Picture { image, wide: wide as f32, high: high as f32 }, bytes: kept, mark: now }
}

/// What kind of image a file is, by how it starts: the four that are
/// decoded (PNG, JPEG, GIF, WebP), and no other.
pub fn format_of(bytes: &[u8]) -> Option<image::ImageFormat> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(image::ImageFormat::Png)
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(image::ImageFormat::Jpeg)
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(image::ImageFormat::Gif)
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(image::ImageFormat::WebP)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A PNG `wide` by `high`, all one colour.
    fn png(wide: u32, high: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let img = image::RgbaImage::from_pixel(wide, high, image::Rgba([10, 20, 30, 255]));
        image::DynamicImage::ImageRgba8(img).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    /// The reads asked for, each path noted; what `get` is given to read by.
    fn noting(asked: &std::cell::RefCell<Vec<String>>) -> impl FnOnce(String, u64, Landed) + '_ {
        |path, _, _| asked.borrow_mut().push(path)
    }

    #[test]
    fn an_address_is_never_read_and_only_a_path_of_the_host_is() {
        let asked = std::cell::RefCell::new(Vec::new());
        let mut p = Pictures::default();
        for src in ["http://x.org/a.png", "https://x.org/a.png", "data:image/png;base64,iVBORw0KGgo=", "//cdn.x.org/a.png", "file:///etc/passwd", "ftp://x/a.png", "apexfile://localhost/a.png", "javascript:alert(1)", ""] {
            assert!(p.get("/home/u/doc/", src, noting(&asked)).is_none(), "{src}");
        }
        assert!(asked.borrow().is_empty(), "nothing was asked for: {:?}", asked.borrow());
        assert!(p.known.is_empty(), "and nothing is known of");
        // a path is, from the document's directory or its own root
        assert!(p.get("/home/u/doc/", "img/a.png", noting(&asked)).is_none());
        assert!(p.get("/home/u/doc/", "/abs/b.png", noting(&asked)).is_none());
        assert!(p.get("/home/u/doc/", "../c.png?raw=true", noting(&asked)).is_none());
        assert_eq!(*asked.borrow(), vec!["/home/u/doc/img/a.png", "/abs/b.png", "/home/u/c.png"]);
        // with no directory to reckon from, a path from it is nowhere
        assert!(p.get("", "img/a.png", noting(&asked)).is_none());
        assert_eq!(asked.borrow().len(), 3);
    }

    #[test]
    fn an_image_is_asked_for_once_and_is_its_description_until_it_is_read() {
        let asked = std::cell::RefCell::new(Vec::new());
        let mut p = Pictures::default();
        for _ in 0..3 {
            assert!(p.get("/d/", "a.png", noting(&asked)).is_none());
        }
        assert_eq!(asked.borrow().len(), 1);
        // read: there, at its own size, and not asked for again
        p.landed.lock().unwrap().push(("/d/a.png".into(), decoded(&png(40, 30), 0)));
        let got = p.get("/d/", "a.png", noting(&asked)).unwrap();
        assert_eq!((got.wide, got.high, p.held), (40., 30., 40 * 30 * 4));
        assert_eq!(asked.borrow().len(), 1);
        // one that cannot be read stays its description, and is not asked
        // for at every frame
        assert!(p.get("/d/", "gone.png", noting(&asked)).is_none());
        p.landed.lock().unwrap().push(("/d/gone.png".into(), Read::Not));
        assert!(p.get("/d/", "gone.png", noting(&asked)).is_none());
        assert!(p.get("/d/", "gone.png", noting(&asked)).is_none());
        assert_eq!(asked.borrow().len(), 2);
    }

    #[test]
    fn an_image_drawn_a_while_after_it_was_read_is_read_again_and_kept_if_it_is_the_same() {
        let asked = std::cell::RefCell::new(Vec::new());
        let mut p = Pictures::default();
        p.get("/d/", "a.png", noting(&asked));
        p.landed.lock().unwrap().push(("/d/a.png".into(), decoded(&png(8, 8), 0)));
        let first = p.get("/d/", "a.png", noting(&asked)).unwrap();
        let mark = p.known["/d/a.png"].mark;
        p.known.get_mut("/d/a.png").unwrap().read = Instant::now() - AGAIN;
        // still drawn while it is read again, once
        assert!(p.get("/d/", "a.png", noting(&asked)).is_some());
        assert!(p.get("/d/", "a.png", noting(&asked)).is_some());
        assert_eq!(asked.borrow().len(), 2);
        // the same bytes: the same picture, nothing let go
        assert!(matches!(decoded(&png(8, 8), mark), Read::Same));
        p.landed.lock().unwrap().push(("/d/a.png".into(), Read::Same));
        let again = p.get("/d/", "a.png", noting(&asked)).unwrap();
        assert!(Arc::ptr_eq(&first.image, &again.image));
        assert!(p.take_dropped().is_empty());
        // changed: the new one, and the old one's texture to be dropped
        p.landed.lock().unwrap().push(("/d/a.png".into(), decoded(&png(16, 4), mark)));
        let new = p.get("/d/", "a.png", noting(&asked)).unwrap();
        assert_eq!((new.wide, new.high, p.held), (16., 4., 16 * 4 * 4));
        assert_eq!(p.take_dropped().len(), 1);
    }

    #[test]
    fn no_more_is_kept_than_the_budget_and_the_least_lately_drawn_goes_first() {
        let asked = std::cell::RefCell::new(Vec::new());
        let mut p = Pictures::default();
        // three that are each two fifths of the budget (said to be: what
        // is counted is what a read says it holds)
        let pic = || match decoded(&png(2, 2), 0) {
            Read::Ready { picture, .. } => picture,
            _ => panic!(),
        };
        for name in ["a", "b", "c"] {
            p.get("/d/", name, noting(&asked));
            p.landed.lock().unwrap().push((format!("/d/{name}"), Read::Ready { picture: pic(), bytes: BUDGET / 5 * 2, mark: 1 }));
            p.get("/d/", name, noting(&asked));
        }
        // c landed over the budget: a, drawn longest ago, went
        assert!(p.held <= BUDGET);
        assert!(!p.known.contains_key("/d/a") && p.known.contains_key("/d/b") && p.known.contains_key("/d/c"));
        assert_eq!(p.take_dropped().len(), 1);
        // and is asked for again when it is next drawn
        let before = asked.borrow().len();
        assert!(p.get("/d/", "a", noting(&asked)).is_none());
        assert_eq!(asked.borrow().len(), before + 1);
    }

    #[test]
    fn a_png_a_jpeg_a_gif_and_a_webp_are_decoded_and_nothing_else_is() {
        assert_eq!(format_of(&png(1, 1)), Some(image::ImageFormat::Png));
        assert_eq!(format_of(&[0xff, 0xd8, 0xff, 0xe0, 0, 0]), Some(image::ImageFormat::Jpeg));
        assert_eq!(format_of(b"GIF89a\x01\x00\x01\x00"), Some(image::ImageFormat::Gif));
        assert_eq!(format_of(b"RIFF\0\0\0\0WEBPVP8 "), Some(image::ImageFormat::WebP));
        assert!(matches!(decoded(b"RIFF\0\0\0\0WEBPVP8 ", 0), Read::Not), "not really one");
        for not in [&b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"[..], b"<?xml version=\"1.0\"?><svg/>", b"BM\0\0", b"%PDF-1.7", b"plain text", b""] {
            assert_eq!(format_of(not), None);
            assert!(matches!(decoded(not, 0), Read::Not));
        }
        // a file that starts as one and is not: no image
        assert!(matches!(decoded(b"\x89PNG\r\n\x1a\nnot really", 0), Read::Not));
        assert!(matches!(decoded(&[0xff, 0xd8, 0xff, 0xe0, 1, 2, 3], 0), Read::Not));
        // a gif: its first frame
        let mut gif = Vec::new();
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(3, 2, image::Rgba([1, 2, 3, 255]))).write_to(&mut std::io::Cursor::new(&mut gif), image::ImageFormat::Gif).unwrap();
        match decoded(&gif, 0) {
            Read::Ready { picture, .. } => assert_eq!((picture.wide, picture.high, picture.image.frame_count()), (3., 2., 1)),
            _ => panic!("a gif is decoded"),
        }
    }

    #[test]
    fn an_image_is_kept_no_larger_than_a_side_and_is_still_its_own_size() {
        let wide = KEPT_SIDE + 904;
        match decoded(&png(wide, 10), 0) {
            Read::Ready { picture, bytes, .. } => {
                assert_eq!((picture.wide, picture.high), (wide as f32, 10.), "laid out at its own size");
                let kept = picture.image.size(0);
                assert_eq!(i32::from(kept.width), KEPT_SIDE as i32);
                assert_eq!(bytes, (i32::from(kept.width) * i32::from(kept.height) * 4) as usize);
            }
            _ => panic!(),
        }
        // its pixels are the texture's: blue first
        match decoded(&png(1, 1), 0) {
            Read::Ready { picture, .. } => assert_eq!(picture.image.as_bytes(0), Some(&[30, 20, 10, 255][..])),
            _ => panic!(),
        }
        // from this machine's disk, where the session is here; a file
        // that is not there is no image
        let dir = std::env::temp_dir().join(format!("apex-pictures-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.png");
        std::fs::write(&file, png(5, 7)).unwrap();
        assert!(matches!(read(None, file.to_str().unwrap(), 0), Read::Ready { picture, .. } if (picture.wide, picture.high) == (5., 7.)));
        assert!(matches!(read(None, dir.join("none.png").to_str().unwrap(), 0), Read::Not));
        assert!(matches!(read(None, dir.to_str().unwrap(), 0), Read::Not), "a directory");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
