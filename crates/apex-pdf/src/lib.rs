//! PDFs read and drawn natively. The first thing asked of this crate is
//! that it be fast: a page is on the screen in a frame or two of the
//! window's being opened, and scrolling never waits for one.
//!
//! - `Document`: a PDF's bytes read (hayro), its pages' sizes known at
//!   once. Shared between threads.
//! - `Raster`: one thread's means of making pages into bitmaps, its
//!   caches its own (`raster.rs`).
//! - `Pool`: the threads that do, most wanted first (`pool.rs`).

use std::sync::Arc;

use hayro::hayro_syntax::Pdf;

pub mod links;
pub mod marks;
pub mod outline;
pub mod pool;
pub mod raster;
pub mod text;
#[cfg(feature = "gpui")]
pub mod view;

pub use pool::{Client, Done, Key, Pool, Want};
pub use raster::{Bitmap, Raster};

/// A PDF, read.
pub struct Document {
    pub(crate) pdf: Pdf,
    /// Each page's width and height in points, as it is seen (turned
    /// as its rotation says).
    sizes: Vec<(f32, f32)>,
    /// Its images as they were last drawn, kept for every thread that
    /// draws it (`Raster`).
    pub(crate) images: hayro::ImageCache,
    /// Its pages' text, each read when first asked for.
    texts: std::sync::Mutex<std::collections::HashMap<usize, Arc<text::PageText>>>,
    links: std::sync::Mutex<std::collections::HashMap<usize, Arc<Vec<links::Link>>>>,
}

/// The most bytes of decoded images kept for one document.
const IMAGES: usize = 256 << 20;

/// Why bytes are no document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// It asks for a password.
    Locked,
    /// It is no PDF, or one too broken to read.
    Unreadable(String),
    /// It has no pages.
    Empty,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Locked => write!(f, "the PDF is locked with a password"),
            Error::Unreadable(why) => write!(f, "not a PDF that can be read ({why})"),
            Error::Empty => write!(f, "the PDF has no pages"),
        }
    }
}

impl std::error::Error for Error {}

impl Document {
    /// The document `bytes` are. Quick: the pages are found and
    /// measured, and nothing of them is read until they are drawn.
    pub fn open(bytes: Arc<Vec<u8>>) -> Result<Arc<Document>, Error> {
        let pdf = Pdf::new(bytes).map_err(|e| {
            let why = format!("{e:?}");
            if why.contains("Decryption") || why.contains("Password") { Error::Locked } else { Error::Unreadable(why) }
        })?;
        let sizes: Vec<(f32, f32)> = pdf.pages().iter().map(|p| p.render_dimensions()).collect();
        if sizes.is_empty() {
            return Err(Error::Empty);
        }
        Ok(Arc::new(Document { pdf, sizes, images: hayro::ImageCache::new(IMAGES), texts: Default::default(), links: Default::default() }))
    }

    /// How many pages.
    pub fn pages(&self) -> usize {
        self.sizes.len()
    }

    /// Page `page`'s width and height in points (from 0).
    pub fn size(&self, page: usize) -> (f32, f32) {
        self.sizes[page]
    }

    /// Page `page`'s text (from 0): read now if it has not been (about
    /// a millisecond), and kept.
    pub fn text(&self, page: usize) -> Arc<text::PageText> {
        if let Some(t) = self.texts.lock().unwrap().get(&page) {
            return t.clone();
        }
        let t = Arc::new(text::PageText::read(self, page));
        self.texts.lock().unwrap().entry(page).or_insert(t).clone()
    }

    /// Page `page`'s links, read once.
    pub fn links(&self, page: usize) -> Arc<Vec<links::Link>> {
        if let Some(l) = self.links.lock().unwrap().get(&page) {
            return l.clone();
        }
        let l = Arc::new(links::read(self, page));
        self.links.lock().unwrap().entry(page).or_insert(l).clone()
    }

    /// Where the link at (`x`, `y`) on page `page` goes (points from the
    /// page's top left), if one is there.
    pub fn link_at(&self, page: usize, x: f32, y: f32) -> Option<links::To> {
        self.links(page).iter().find(|l| x >= l.at[0] && x <= l.at[2] && y >= l.at[1] && y <= l.at[3]).map(|l| l.to.clone())
    }

    /// Its table of contents (`outline::read`); empty when it has none.
    pub fn outline(&self) -> Vec<outline::Entry> {
        outline::read(self)
    }

    /// Every page's text read, on a thread of its own, so that a Look
    /// through the whole document does not wait for it (half a second
    /// for 750 pages). Stops when no one else has the document.
    pub fn read_ahead(self: &Arc<Self>) {
        let doc = Arc::downgrade(self);
        let _ = std::thread::Builder::new().name("pdf-text".into()).spawn(move || {
            let mut page = 0;
            while let Some(doc) = doc.upgrade() {
                if page >= doc.pages() {
                    break;
                }
                doc.text(page);
                page += 1;
            }
        });
    }

    /// Where `what` is next from character `from.1` of page `from.0`
    /// on, going round from the last page to the first (`back`: the one
    /// before, going round the other way): its page and characters
    /// (`PageText::find`).
    pub fn find(&self, what: &str, from: (usize, usize), back: bool) -> Option<(usize, std::ops::Range<usize>)> {
        let n = self.pages();
        let first = self.text(from.0);
        if let Some(r) = first.find(what, from.1, back) {
            return Some((from.0, r));
        }
        for k in 1..=n {
            let page = if back { (from.0 + n - k % n) % n } else { (from.0 + k) % n };
            let t = self.text(page);
            // (round to the page begun on: the part of it not yet looked at)
            let at = if back { t.chars.len() } else { 0 };
            if let Some(r) = t.find(what, at, back) {
                if page == from.0 && (if back { r.end <= from.1 } else { r.start >= from.1 }) {
                    return None;
                }
                return Some((page, r));
            }
        }
        None
    }
}
