//! Files shown as themselves (`Buffer::bytes`, DESIGN.md "Files shown
//! as themselves"): a PDF, an image, an SVG, anything else that is not
//! text. Their windows are made at once, empty, and what is shown in
//! them is read here: from the session's host over its I/O plane (from
//! this machine's disk when the session is here), on a thread of its
//! own, said as it comes -- how much of how much -- and decoded there.
//! Then it is followed: a change on the host is another version in the
//! window's buffer (DESIGN.md "Bytes"), read as what is new in it and
//! shown in its place, the last one shown until then.
//!
//! Each file is read once however many windows show it, and is let go
//! when none does.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};


use crate::pictures::Picture;

/// The room about an image in its window.
const PAD: f32 = 12.;

/// How long until a change that could not be read is tried again.
const MISSED: Duration = Duration::from_secs(5);

/// The largest file read at all; one larger is said to be too large.
pub const MOST: u64 = 512 << 20;

/// What a file was found to be.
#[derive(Clone)]
pub enum Content {
    /// An image, decoded (an SVG drawn).
    Image(Picture),
    /// A PDF: its bytes, for the PDF view.
    Pdf,
    /// Anything else: what it is, as said to the user ("a ZIP archive").
    Other(String),
}

/// A file read whole: what it is, and its bytes.
#[derive(Clone)]
pub struct Read {
    pub content: Content,
    pub bytes: Arc<Vec<u8>>,
    /// The version these bytes are (`apex_blob`): what a change made
    /// here is sent as a patch from.
    pub id: Option<apex_blob::Hash>,
}

/// What a window on a file shows now.
pub enum Shown<'a> {
    /// Coming: `got` bytes of `of` (unknown until the host says).
    Loading { got: u64, of: Option<u64> },
    Ready(&'a Read),
    /// Never came, and why.
    Failed(&'a str),
}

enum State {
    Loading { got: u64, of: Option<u64> },
    Ready(Read),
    Failed(String),
}

/// What a reader says, of its generation of a file.
enum Event {
    Progress { got: u64, of: Option<u64> },
    /// Read whole, the first time, or again after a change.
    Done(Read),
    Failed(String),
}

struct File {
    state: State,
    /// The version its buffer holds (`Buffer::bytes`), the one being
    /// read or shown: another is read in its place.
    want: String,
    /// It is being read now.
    reading: bool,
    /// A change that could not be read (the host not there), and since
    /// when: what was shown stands, and it is read again in a while.
    missed: Option<Instant>,
    /// Which read this is; what an earlier one says is not heard.
    generation: u64,
    stop: Arc<AtomicBool>,
    used: Instant,
}

type Events = Arc<Mutex<Vec<(String, u64, Event)>>>;

/// How a read reaches the host: the session's plane, or none (the
/// session is in this process, its files this machine's).
pub type Plane = Option<apex_server::plane::IoPlane>;

#[derive(Default)]
pub struct Medias {
    files: HashMap<String, File>,
    events: Events,
    /// Images no longer shown, their textures still gpui's to free
    /// (`take_dropped`).
    dropped: Vec<Arc<gpui::RenderImage>>,
}

/// An image shown no more, its texture to be freed.
fn let_go(dropped: &mut Vec<Arc<gpui::RenderImage>>, was: State) {
    if let State::Ready(Read { content: Content::Image(p), .. }) = was {
        dropped.push(p.image);
    }
}

impl Medias {
    /// What is shown of `path` for a window whose buffer holds version
    /// `want` of its bytes: read now when it was not, or when it is not
    /// the one read. One read of a file goes at a time, and the next is
    /// of what is wanted when it is done: a file changing faster than it
    /// is read is shown as often as it can be, not never. `plane` and
    /// `wake` are for a read that starts.
    pub fn shown(&mut self, path: &str, want: &str, plane: impl FnOnce() -> Plane, wake: Option<Arc<dyn Fn() + Send + Sync>>) -> Shown<'_> {
        self.land();
        let again = self.files.get(path).is_none_or(|f| !f.reading && (f.want != want || f.missed.is_some_and(|at| at.elapsed() >= MISSED)));
        if again {
            let generation = self.files.get(path).map_or(1, |f| f.generation + 1);
            let stop = Arc::new(AtomicBool::new(false));
            // (what was shown stays shown while another is read, and is
            // what that one is fetched against)
            let state = match self.files.remove(path).map(|f| f.state) {
                Some(State::Ready(r)) => State::Ready(r),
                _ => State::Loading { got: 0, of: None },
            };
            let base = match &state {
                State::Ready(r) => r.id,
                _ => None,
            };
            self.files.insert(path.to_string(), File { state, want: want.to_string(), reading: true, missed: None, generation, stop: stop.clone(), used: Instant::now() });
            let (events, path2, want, plane) = (self.events.clone(), path.to_string(), want.to_string(), plane());
            std::thread::spawn(move || read_version(plane, &path2, &want, base, generation, &events, &stop, wake.as_deref()));
        }
        let f = self.files.get_mut(path).expect("asked for");
        f.used = Instant::now();
        match &f.state {
            State::Loading { got, of } => Shown::Loading { got: *got, of: *of },
            State::Ready(r) => Shown::Ready(r),
            State::Failed(e) => Shown::Failed(e),
        }
    }

    /// A read that failed let go of, to be tried again when it is next
    /// shown (Get in its window).
    pub fn forget_failed(&mut self, path: &str) {
        if self.files.get(path).is_some_and(|f| matches!(f.state, State::Failed(_))) {
            self.files.remove(path);
        }
    }

    /// What it was read as, if it has been.
    pub fn read(&self, path: &str) -> Option<&Read> {
        match &self.files.get(path)?.state {
            State::Ready(r) => Some(r),
            _ => None,
        }
    }

    /// What the readers have said since.
    fn land(&mut self) {
        let landed = std::mem::take(&mut *self.events.lock().unwrap());
        for (path, generation, e) in landed {
            let Some(f) = self.files.get_mut(&path).filter(|f| f.generation == generation) else { continue };
            match e {
                // (a change being read again: what was shown stays)
                Event::Progress { .. } if matches!(f.state, State::Ready(_)) => {}
                Event::Progress { got, of } => f.state = State::Loading { got, of },
                Event::Done(r) => {
                    f.reading = false;
                    let_go(&mut self.dropped, std::mem::replace(&mut f.state, State::Ready(r)));
                }
                Event::Failed(e) => {
                    f.reading = false;
                    match &f.state {
                        State::Ready(_) => f.missed = Some(Instant::now()),
                        _ => f.state = State::Failed(e),
                    }
                }
            }
        }
    }

    /// Only `shown` kept: the rest let go, their readers stopped. Called
    /// once a frame with the paths drawn in it.
    pub fn keep(&mut self, shown: &std::collections::HashSet<String>) {
        let dropped = &mut self.dropped;
        self.files.retain(|path, f| {
            let keep = shown.contains(path) || f.used.elapsed() < Duration::from_secs(5);
            if !keep {
                f.stop.store(true, Ordering::Relaxed);
                let_go(dropped, std::mem::replace(&mut f.state, State::Loading { got: 0, of: None }));
            }
            keep
        });
    }

    /// `image` is shown no more.
    pub fn let_go(&mut self, image: Arc<gpui::RenderImage>) {
        self.dropped.push(image);
    }

    /// The images let go of since this was last asked, whose textures
    /// are the window's to drop.
    pub fn take_dropped(&mut self) -> Vec<Arc<gpui::RenderImage>> {
        std::mem::take(&mut self.dropped)
    }
}

/// Version `want` of `path`'s bytes read whole, saying how much has
/// come: as what this app has not of it (`hostfiles`, DESIGN.md
/// "Bytes") -- a patch from `base`, the one shown, or the chunks it
/// lacks.
#[allow(clippy::too_many_arguments)]
fn read_version(plane: Plane, path: &str, want: &str, base: Option<apex_blob::Hash>, generation: u64, events: &Events, stop: &AtomicBool, wake: Option<&(dyn Fn() + Send + Sync)>) {
    let say = |e: Event| {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        events.lock().unwrap().push((path.to_string(), generation, e));
        if let Some(w) = wake {
            w();
        }
    };
    let Some(id) = apex_blob::Hash::parse(want) else { return say(Event::Failed(format!("{want}: not a version"))) };
    let host = crate::hostfiles::host(plane);
    let store = crate::hostfiles::store();
    say(Event::Progress { got: 0, of: None });
    // (said no more often than a frame or so; and only the first time:
    // another version comes in place of what is shown)
    let first = base.is_none();
    let mut told = Instant::now() - Duration::from_secs(1);
    let mut progress = |got: u64, lacking: u64| {
        if first && told.elapsed() >= Duration::from_millis(50) {
            told = Instant::now();
            say(Event::Progress { got, of: Some(lacking) });
        }
    };
    let mut read = || apex_server::blobs::fetch_id(&*host, &store, id, base.or_else(|| crate::hostfiles::last_of(path)), &mut progress);
    let mut came = read();
    // (a change is tried for once more: nothing need draw the window
    // again to ask for it)
    if came.is_err() && !first && !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_secs(1));
        came = read();
    }
    match came {
        Ok(bytes) if bytes.len() as u64 > MOST => say(Event::Failed(format!("too large to show here ({})", size(bytes.len() as u64)))),
        Ok(bytes) => {
            crate::hostfiles::read_as(path, id);
            let mut r = content(path, bytes);
            r.id = Some(id);
            say(Event::Done(r));
        }
        Err(e) => say(Event::Failed(e)),
    }
}

fn digest(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

/// What a file's bytes are, decoded where they are an image.
pub fn content(path: &str, bytes: Vec<u8>) -> Read {
    let content = if bytes.starts_with(b"%PDF-") {
        Content::Pdf
    } else if is_svg(path, &bytes) {
        match svg(&bytes) {
            Some(p) => Content::Image(p),
            None => Content::Other("an SVG that could not be drawn".into()),
        }
    } else if crate::pictures::format_of(&bytes).is_some() {
        match crate::pictures::decoded(&bytes, 0) {
            crate::pictures::Read::Ready { picture, .. } => Content::Image(picture),
            _ => Content::Other(format!("{} that could not be read", what(&bytes))),
        }
    } else {
        Content::Other(what(&bytes))
    };
    Read { content, bytes: Arc::new(bytes), id: None }
}

fn is_svg(path: &str, bytes: &[u8]) -> bool {
    path.to_ascii_lowercase().ends_with(".svg") || {
        let head = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]).to_ascii_lowercase();
        head.trim_start().starts_with("<svg") || (head.trim_start().starts_with("<?xml") && head.contains("<svg"))
    }
}

/// The most a side an SVG is drawn at.
const SVG_SIDE: f32 = 4096.;

/// An SVG drawn, at twice its size (for a Retina screen) or as near as
/// `SVG_SIDE` lets. Nothing it names is read: no file, no address, no
/// font but the system's (`usvg::ImageHrefResolver` answers only what
/// is in the SVG itself, a `data:` image).
fn svg(bytes: &[u8]) -> Option<Picture> {
    use resvg::{tiny_skia, usvg};
    static FONTS: std::sync::OnceLock<Arc<usvg::fontdb::Database>> = std::sync::OnceLock::new();
    let fonts = FONTS.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        Arc::new(db)
    });
    let opt = usvg::Options {
        resources_dir: None,
        image_href_resolver: usvg::ImageHrefResolver { resolve_data: usvg::ImageHrefResolver::default_data_resolver(), resolve_string: Box::new(|_, _| None) },
        fontdb: fonts.clone(),
        ..Default::default()
    };
    let tree = usvg::Tree::from_data(bytes, &opt).ok()?;
    let (wide, high) = (tree.size().width(), tree.size().height());
    if !(wide > 0. && high > 0.) {
        return None;
    }
    let scale = (2.0f32).min(SVG_SIDE / wide.max(high));
    let (pw, ph) = ((wide * scale).ceil().max(1.) as u32, (high * scale).ceil().max(1.) as u32);
    let mut pixmap = tiny_skia::Pixmap::new(pw, ph)?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    // straight alpha, BGRA, as `pictures` hands gpui its images
    let mut rgba = image::RgbaImage::new(pw, ph);
    for (p, q) in pixmap.pixels().iter().zip(rgba.pixels_mut()) {
        let c = p.demultiply();
        *q = image::Rgba([c.blue(), c.green(), c.red(), c.alpha()]);
    }
    let image = Arc::new(gpui::RenderImage::new(vec![image::Frame::new(rgba)]));
    Some(Picture { image, wide, high })
}

/// What a file that is no image is, by how it starts, as said to the user.
pub fn what(bytes: &[u8]) -> String {
    let starts = |m: &[u8]| bytes.starts_with(m);
    let ftyp = |b: &[&[u8]]| bytes.len() >= 12 && &bytes[4..8] == b"ftyp" && b.contains(&&bytes[8..12]);
    match () {
        _ if starts(b"PK\x03\x04") => "a ZIP archive",
        _ if starts(&[0x1f, 0x8b]) => "a gzip file",
        _ if starts(b"7z\xbc\xaf\x27\x1c") => "a 7-Zip archive",
        _ if starts(b"\x7fELF") => "a program (ELF)",
        _ if starts(&[0xcf, 0xfa, 0xed, 0xfe]) || starts(&[0xca, 0xfe, 0xba, 0xbe]) => "a program (Mach-O)",
        _ if starts(b"SQLite format 3\0") => "an SQLite database",
        _ if starts(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") => "a WebP image",
        _ if ftyp(&[b"heic", b"heix", b"mif1", b"msf1"]) => "a HEIC image",
        _ if ftyp(&[b"avif"]) => "an AVIF image",
        _ if ftyp(&[b"qt  "]) => "a QuickTime movie",
        _ if bytes.len() >= 8 && &bytes[4..8] == b"ftyp" => "a video",
        _ if starts(b"ID3") || starts(&[0xff, 0xfb]) => "an MP3",
        _ if starts(b"II*\0") || starts(b"MM\0*") => "a TIFF image",
        _ => "a file that is not text",
    }
    .to_string()
}

/// A size as said to the user.
pub fn size(n: u64) -> String {
    match n {
        n if n < 1 << 10 => format!("{n} bytes"),
        n if n < 1 << 20 => format!("{:.0} KB", n as f64 / 1024.),
        n if n < 1 << 30 => format!("{:.1} MB", n as f64 / (1 << 20) as f64),
        n => format!("{:.1} GB", n as f64 / (1 << 30) as f64),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_told_by_how_it_starts() {
        assert!(matches!(content("/x/a.pdf", b"%PDF-1.7\n".to_vec()).content, Content::Pdf));
        assert!(matches!(content("/x/a.bin", b"PK\x03\x04rest".to_vec()).content, Content::Other(ref s) if s == "a ZIP archive"));
        assert!(matches!(content("/x/a.bin", vec![0, 1, 2]).content, Content::Other(ref s) if s == "a file that is not text"));
    }

    #[test]
    fn an_svg_is_drawn_and_reads_nothing_it_names() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="20" height="10"><rect width="20" height="10" fill="red"/><image href="/etc/hosts" width="5" height="5"/><image xlink:href="https://example.com/x.png" width="5" height="5"/></svg>"#;
        let r = content("/x/a.svg", svg.to_vec());
        let Content::Image(p) = r.content else { panic!("drawn") };
        assert_eq!((p.wide, p.high), (20., 10.));
    }

    #[test]
    fn a_version_is_read_by_its_id_with_its_progress() {
        let dir = std::env::temp_dir().join(format!("apex-media-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("big.bin");
        let bytes: Vec<u8> = (0..(3u32 << 20) + 5).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
        std::fs::write(&path, &bytes).unwrap();
        // the version as the host has it (in this process: here)
        let id = match apex_server::blobs::version(&crate::hostfiles::store(), &path) {
            apex_blob::wire::Said::Version { id, .. } => id,
            apex_blob::wire::Said::Gone(why) => panic!("{why}"),
        };
        let events: Events = Default::default();
        let stop = AtomicBool::new(false);
        read_version(None, path.to_str().unwrap(), &id.hex(), None, 1, &events, &stop, None);
        let said = std::mem::take(&mut *events.lock().unwrap());
        let Some((_, _, Event::Done(done))) = said.iter().find(|(_, _, e)| matches!(e, Event::Done(_))) else { panic!("read") };
        assert_eq!(*done.bytes, bytes);
        assert_eq!(done.id, Some(id));
        assert!(matches!(said.first(), Some((_, _, Event::Progress { got: 0, of: None }))), "the window says something at once");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file that changes while it is read: what is being read is shown
    /// when it comes, and then the latest, the ones between not read.
    #[test]
    fn a_file_changing_faster_than_it_is_read_is_shown_as_it_comes() {
        let store = crate::hostfiles::store();
        let png = |side: u32| {
            let mut out = Vec::new();
            let img = image::RgbaImage::from_pixel(side, 4, image::Rgba([1, 2, 3, 255]));
            image::DynamicImage::ImageRgba8(img).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
            store.add(&out).unwrap().0.hex()
        };
        let ids: Vec<String> = (1..5).map(png).collect();
        let mut m = Medias::default();
        // (asked for by its id, whatever the file of the name is now)
        assert!(matches!(m.shown("/x/plot.png", &ids[0], || None, None), Shown::Loading { .. }));
        for id in &ids[1..] {
            let _ = m.shown("/x/plot.png", id, || None, None);
        }
        let mut seen: Vec<String> = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        while seen.last() != ids.last() && Instant::now() < deadline {
            if let Shown::Ready(r) = m.shown("/x/plot.png", &ids[3], || None, None) {
                let id = r.id.unwrap().hex();
                if seen.last() != Some(&id) {
                    seen.push(id);
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(seen.last(), ids.last());
        assert!(seen.len() <= 2 && !seen.contains(&ids[2]), "{seen:?}");
        // the one shown before is let go of, and the last when it is
        assert_eq!(m.take_dropped().len(), seen.len() - 1);
        m.files.get_mut("/x/plot.png").unwrap().used = Instant::now() - Duration::from_secs(6);
        m.keep(&Default::default());
        assert_eq!(m.take_dropped().len(), 1);
    }

    #[test]
    fn sizes_are_said_plainly() {
        assert_eq!((size(512), size(2048), size(5 << 20)), ("512 bytes".to_string(), "2 KB".to_string(), "5.0 MB".to_string()));
    }
}

// ---- drawn -----------------------------------------------------------------

use gpui::prelude::*;
use gpui::{div, img, px, rgb, AnyElement, Context, MouseButton, ObjectFit};

use crate::app::Acme;
use apex_core::FaceRef;

impl Acme {
    /// The body of a window on a file's bytes (`at`, its file `path`,
    /// the version its buffer holds `want`): what has come of them so
    /// far, in the window's place from the moment it is made.
    pub fn media_body(&self, at: FaceRef, path: &str, want: &str, cx: &mut Context<Self>) -> AnyElement {
        let t = crate::theme::theme();
        self.media_drawn.borrow_mut().insert(path.to_string());
        let backend = &self.backend;
        let plane = || match backend {
            crate::app::Backend::Remote(link) => Some(link.io_plane()),
            crate::app::Backend::Local(_) => None,
        };
        let name = path.rsplit('/').find(|p| !p.is_empty()).unwrap_or(path).to_string();
        let column = |d: gpui::Div| d.size_full().flex().flex_col().items_center().justify_center().gap(px(8.)).px(px(24.)).font_family(crate::fonts::ui()).text_size(px(13.)).bg(rgb(t.body_bg));
        let title = |s: String| div().max_w_full().truncate().text_size(px(15.)).text_color(rgb(t.text)).child(s);
        let dim = |s: String| div().max_w_full().text_color(rgb(t.text_dim)).child(s);
        let button = |id: &'static str, word: &'static str, cx: &mut Context<Self>| {
            [MouseButton::Left, MouseButton::Middle].into_iter().fold(
                div().id((id, at.window.0)).h(px(26.)).px(px(12.)).rounded(px(6.)).flex().items_center().border_1().border_color(rgb(t.body_border)).text_color(rgb(t.text)).cursor_default().hover(|s| s.bg(rgb(crate::theme::step(t.body_bg, 1)))).child(word),
                |d, b| {
                    d.on_mouse_down(
                        b,
                        cx.listener(move |this, _, _, cx| {
                            // (a read that failed is tried again)
                            if word == "Get" {
                                let path = this.node.path_of(at);
                                this.medias.borrow_mut().forget_failed(&path);
                            }
                            this.execute(at.ctx(), word, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                },
            )
        };
        let mut medias = self.medias.borrow_mut();
        match medias.shown(path, want, plane, self.wake.clone()) {
            Shown::Loading { got, of } => {
                // how much has come, as a bar when how much there is is
                // known, else in words
                let frac = of.filter(|n| *n > 0).map(|n| (got as f32 / n as f32).clamp(0., 1.));
                let said = match of {
                    Some(n) => format!("{} of {}", size(got), size(n)),
                    None if got > 0 => format!("{} so far", size(got)),
                    None => "Reading…".into(),
                };
                let bar = div().w(px(200.)).h(px(4.)).rounded(px(2.)).bg(rgb(crate::theme::step(t.body_bg, 2))).children(frac.map(|f| div().h_full().w(px(200. * f)).rounded(px(2.)).bg(rgb(t.accent))));
                column(div()).child(title(name)).child(bar).child(dim(said)).into_any_element()
            }
            Shown::Failed(why) => {
                let why = why.to_string();
                column(div()).child(title(name)).child(dim(why)).child(div().pt(px(6.)).flex().flex_row().items_center().gap(px(8.)).child(button("media-get", "Get", cx)).child(dim("to try again".into()))).into_any_element()
            }
            Shown::Ready(r) => match &r.content {
                Content::Image(p) => {
                    let p = p.clone();
                    drop(medias);
                    self.image_element(at, &p, cx)
                }
                Content::Pdf => {
                    // (with the changes made here on their way, drawn now)
                    let bytes = self.pdf_preview_of(at.window).unwrap_or_else(|| r.bytes.clone());
                    drop(medias);
                    self.pdf_body(at, bytes, cx)
                }
                Content::Other(_) => {
                    let what = match &r.content {
                        Content::Other(w) => w.clone(),
                        _ => unreachable!(),
                    };
                    let len = r.bytes.len() as u64;
                    column(div())
                        .child(title(name))
                        .child(dim(format!("{what}, {}", size(len))))
                        .child(div().pt(px(6.)).flex().flex_row().items_center().gap(px(8.)).child(button("media-open", "Open", cx)).child(dim("in the app the Mac opens it with".into())))
                        .into_any_element()
                }
            },
        }
    }

    /// An image drawn in body `at`: at its own size or smaller, in the
    /// middle, or at the scale ⌘+ ⌘− have it at (`zoom_image`).
    fn image_element(&self, at: FaceRef, p: &Picture, cx: &mut Context<Self>) -> AnyElement {
        let t = crate::theme::theme();
        let (wide, high) = (p.wide, p.high);
        let picture = img(gpui::ImageSource::Render(p.image.clone()));
        // where it is drawn, and the scale it fits at there, for ⌘+ ⌘−
        let me = cx.entity();
        let measure = gpui::canvas(
            move |bounds, _, cx| {
                let fit = ((f32::from(bounds.size.width) - 2. * PAD) / wide).min((f32::from(bounds.size.height) - 2. * PAD) / high).clamp(0.01, 1.);
                me.read(cx).image_bodies.borrow_mut().insert(at, (bounds, fit));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let zoom = self.image_zoom.borrow().get(&at).copied();
        let body = match zoom {
            // at its own size or smaller, never larger, in the middle
            None => div().size_full().flex().items_center().justify_center().p(px(PAD)).child(picture.max_w(px(wide)).max_h(px(high)).size_full().object_fit(ObjectFit::Contain)),
            // zoomed: at that scale, scrolled about in when larger
            Some(z) => div().size_full().child(
                div()
                    .id(("image-zoom", at.window.0))
                    .size_full()
                    .overflow_scroll()
                    .child(div().min_w_full().min_h_full().flex().items_center().justify_center().p(px(PAD)).child(picture.flex_none().w(px(wide * z)).h(px(high * z)))),
            ),
        };
        div().relative().size_full().bg(rgb(t.body_bg)).child(measure).child(body).into_any_element()
    }

    /// An SVG's own window: the picture its text draws (`is_picture`),
    /// drawn again as the text changes -- written in its `%source` lens,
    /// Got, changed on disk. A text that draws nothing says so.
    pub fn picture_body(&self, at: FaceRef, cx: &mut Context<Self>) -> AnyElement {
        let t = crate::theme::theme();
        let Some(b) = self.node.pane(at).and_then(|p| p.body_buffer()) else { return div().into_any_element() };
        let Ok(buf) = self.node.state.buffer(b) else { return div().into_any_element() };
        let version = buf.version;
        let drawn = {
            let mut svgs = self.svgs.borrow_mut();
            match svgs.get(&b) {
                Some((v, p)) if *v == version => p.clone(),
                _ => {
                    // (a large one waits for its text, as reading it does)
                    let p = svg(buf.text.to_string().as_bytes());
                    if let Some((_, Some(was))) = svgs.insert(b, (version, p.clone())) {
                        self.medias.borrow_mut().let_go(was.image);
                    }
                    p
                }
            }
        };
        match drawn {
            Some(p) => self.image_element(at, &p, cx),
            None => {
                let name = buf.name.rsplit('/').find(|p| !p.is_empty()).unwrap_or(&buf.name).to_string();
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .px(px(24.))
                    .font_family(crate::fonts::ui())
                    .text_size(px(13.))
                    .bg(rgb(t.body_bg))
                    .child(div().max_w_full().truncate().text_size(px(15.)).text_color(rgb(t.text)).child(name))
                    .child(div().text_color(rgb(t.text_dim)).child("an SVG that does not draw: Source shows its text"))
                    .into_any_element()
            }
        }
    }

    /// ⌘+ ⌘− ⌘0 over an image (the window's point `point`): a step
    /// bigger or smaller, from the scale it is at (fitted, the first
    /// time), or fitted to its window again. False when no image is
    /// there.
    pub fn zoom_image(&mut self, point: gpui::Point<gpui::Pixels>, by: i8) -> bool {
        let Some((at, fit)) = self.image_bodies.borrow().iter().find(|(at, (b, _))| b.contains(&point) && self.node.pane(**at).is_some()).map(|(at, (_, f))| (*at, *f)) else { return false };
        let mut zoom = self.image_zoom.borrow_mut();
        match by {
            0 => {
                zoom.remove(&at);
            }
            _ => {
                let now = zoom.get(&at).copied().unwrap_or(fit);
                let next = if by > 0 { now * 1.25 } else { now / 1.25 };
                zoom.insert(at, next.clamp(0.05, 16.));
            }
        }
        true
    }

    /// A PDF's body: apex's own view of it (`pdf.rs`), the lane down
    /// its left as a page's has. B1 selects in its text; B2 and B3 over
    /// it are the word under the pointer (or the selection, the pointer
    /// in it) run, or looked for and plumbed, from this window. A PDF
    /// that cannot be read is said to be so.
    fn pdf_body(&self, at: FaceRef, bytes: Arc<Vec<u8>>, cx: &mut Context<Self>) -> AnyElement {
        let t = crate::theme::theme();
        let paper = t.column;
        if let Err(why) = self.pdfs.document(&bytes) {
            let name = self.node.path_of(at).rsplit('/').next().unwrap_or_default().to_string();
            return div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .px(px(24.))
                .font_family(crate::fonts::ui())
                .text_size(px(13.))
                .bg(rgb(t.body_bg))
                .child(div().max_w_full().truncate().text_size(px(15.)).text_color(rgb(t.text)).child(name))
                .child(div().text_color(rgb(t.text_dim)).child(format!("a PDF that does not draw: {why}")))
                .into_any_element();
        }
        self.pdf_drawn.borrow_mut().insert(at);
        let scroll = self.node.pane(at).map_or((0, None), |p| (p.scrolls, p.scroll));
        let over = self.pdfs.over(at);
        let me = cx.entity();
        let me_bar = me.clone();
        let place = gpui::canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                me.update(cx, |acme, cx| {
                    // (a page drawn on another thread is here at the
                    // next frame)
                    let wake = |cx: &mut Context<Acme>| apex_pdf::view::waker(cx, |_, cx| cx.notify());
                    acme.pdfs.place(at, bounds, &bytes, scroll, || wake(cx));
                    let lit = acme.copied.filter(|c| c.at == crate::shimmer::Where::Pdf(at)).and_then(|c| crate::shimmer::phase(c.since.elapsed()));
                    acme.pdfs.paint(at, lit, window, cx);
                    if acme.pdfs.news() {
                        cx.notify();
                    }
                });
            },
        )
        .size_full();
        // the lane: where the view is, and the PDF's table of contents
        // down it as a text's outline is (`lane_marks`)
        // (a page's lane, as the session's clicks and wheel find it:
        // `web_bars`, `web_scrollbar_click`)
        let bar = gpui::canvas(
            move |bounds, _, cx| {
                me_bar.update(cx, |acme, _| {
                    acme.web_bars.insert(at, bounds);
                    let (t0, t1) = acme.pdfs.thumb(at);
                    let (used, again) = acme.scroller(at.view(), (t0 * 1e6) as u64);
                    let open = acme.lane_open(at.view()) || acme.outline.open == Some(at);
                    (t0, t1, used || open, open, again, acme.lane_marks(at, f32::from(bounds.size.height)), acme.lane_chosen(at))
                })
            },
            move |bounds, (t0, t1, used, aimed, again, marks, chosen), window, _| {
                crate::lane::paint_lane(window, bounds, crate::lane::Lane { ground: paper, s0: t0, s1: t1, used, aimed, ticks: &[], here: None, marks: marks.as_deref(), chosen });
                if let Some(at) = again {
                    crate::text_element::draw_again_at(window, at);
                }
            },
        )
        .flex_none()
        .w(px(crate::text_element::LANE))
        .h_full();
        fn press(this: &mut Acme, at: FaceRef, b: MouseButton, e: &gpui::MouseDownEvent, cx: &mut Context<Acme>) {
            match (b, this.pdfs.word_at(at, e.position)) {
                (MouseButton::Left, _) => this.pdfs.press(at, e.position, e.click_count),
                (MouseButton::Right, Some(word)) => this.look(at.ctx(), &word),
                (_, Some(word)) => this.execute(at.ctx(), &word, cx),
                _ => {}
            }
            cx.stop_propagation();
            cx.notify();
        }
        div()
            .size_full()
            .flex()
            .flex_row()
            .bg(rgb(paper))
            .child(bar)
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .pr(px(crate::web::PAGE_INSET))
                    .pb(px(crate::web::PAGE_INSET))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |this, e, _, cx| press(this, at, MouseButton::Right, e, cx)))
                    .on_mouse_down(MouseButton::Middle, cx.listener(move |this, e, _, cx| press(this, at, MouseButton::Middle, e, cx)))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, e, _, cx| press(this, at, MouseButton::Left, e, cx)))
                    .on_mouse_move(cx.listener(move |this, e: &gpui::MouseMoveEvent, _, cx| {
                        if this.pdfs.moved(at, e.position, e.pressed_button == Some(MouseButton::Left)) {
                            cx.notify();
                        }
                    }))
                    // a click on a link: there in the document, or the
                    // address plumbed as one looked for is
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, e: &gpui::MouseUpEvent, _, cx| {
                            if let Some(url) = this.pdfs.released(at, e.position) {
                                this.look(at.ctx(), &url);
                            }
                            cx.notify();
                        }),
                    )
                    .map(|d| match over {
                        Some(crate::pdf::Over::Link) => d.cursor_pointer(),
                        Some(crate::pdf::Over::Text) => d.cursor_text(),
                        None => d,
                    })
                    .child(place),
            )
            .into_any_element()
    }

    /// `Open` in a window on a file shown as itself: the file handed to
    /// the app the Mac opens it with -- the file itself where the
    /// session is this machine's, else a copy of what was read, in a
    /// folder of apex's own.
    pub fn media_open(&mut self, path: &str) -> Result<(), String> {
        let here = matches!(self.backend, crate::app::Backend::Local(_)) || self.url.is_local();
        if here {
            return crate::app::client_do("open", path);
        }
        let medias = self.medias.borrow();
        let r = medias.read(path).ok_or_else(|| format!("{path}: not read yet"))?;
        let name = path.rsplit('/').find(|p| !p.is_empty()).unwrap_or("file");
        let dir = std::env::temp_dir().join("apex-open").join(format!("{:016x}", digest(path.as_bytes())));
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let copy = dir.join(name);
        std::fs::write(&copy, &*r.bytes).map_err(|e| format!("{}: {e}", copy.display()))?;
        crate::app::client_do("open", &copy.to_string_lossy())
    }
}
