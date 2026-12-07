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

pub mod pool;
pub mod raster;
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
        Ok(Arc::new(Document { pdf, sizes, images: hayro::ImageCache::new(IMAGES) }))
    }

    /// How many pages.
    pub fn pages(&self) -> usize {
        self.sizes.len()
    }

    /// Page `page`'s width and height in points (from 0).
    pub fn size(&self, page: usize) -> (f32, f32) {
        self.sizes[page]
    }
}
