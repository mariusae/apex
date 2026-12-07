//! Pages made into bitmaps. A `Raster` is one thread's: what it has
//! learnt of a document (its fonts, its glyphs drawn, its objects read)
//! it keeps for the next page, and the buffers it draws into it uses
//! again.

use hayro::hayro_interpret::InterpreterSettings;
use hayro::kurbo::Affine;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{render_into, RenderCache, RenderSettings};

use crate::Document;

/// A page, or a part of one, drawn: `width` by `height` pixels on
/// white, four bytes each -- blue, green, red, alpha, as gpui takes
/// them -- or red first when asked so.
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// The part of a page to draw, in the pixels of the whole page at the
/// scale asked: its left, top, width and height.
pub type Part = [u32; 4];

pub struct Raster<'a> {
    doc: &'a Document,
    cache: RenderCache<'a>,
    ctx: RenderContext,
    resources: Resources,
    interp: InterpreterSettings,
    /// Red first (a PNG's order), not blue.
    pub rgba: bool,
}

impl<'a> Raster<'a> {
    /// A raster for `doc` that draws with as many threads of its own
    /// as suits this machine beside the pool's (`threads`).
    pub fn new(doc: &'a Document) -> Self {
        Self::with_threads(doc, threads())
    }

    /// A raster whose drawing is shared out over `threads` more
    /// threads (0: all on the thread that asks). A page of many layers
    /// is drawn in less than half the time over three.
    pub fn with_threads(doc: &'a Document, threads: u16) -> Self {
        let ctx = RenderContext::new_with(1, 1, hayro::vello_cpu::RenderSettings { num_threads: threads, ..Default::default() });
        Raster { doc, cache: RenderCache::new().with_images(doc.images.clone()), ctx, resources: Resources::default(), interp: InterpreterSettings::default(), rgba: false }
    }

    /// How many pixels wide and high page `page` is at `scale` pixels
    /// to the point.
    pub fn pixels(doc: &Document, page: usize, scale: f32) -> (u32, u32) {
        let (w, h) = doc.size(page);
        (((w * scale).round() as u32).clamp(1, 65535), ((h * scale).round() as u32).clamp(1, 65535))
    }

    /// Page `page` (from 0) at `scale` pixels to the point: all of it,
    /// or `part`. `quick`: without the images it has that have not been
    /// drawn before -- its text and lines, in a millisecond or two
    /// whatever photographs it has.
    pub fn draw(&mut self, page: usize, scale: f32, part: Option<Part>, quick: bool) -> Bitmap {
        let p = &self.doc.pdf.pages()[page];
        let (pw, ph) = Self::pixels(self.doc, page, scale);
        let [x, y, w, h] = part.unwrap_or([0, 0, pw, ph]);
        let (w, h) = (w.clamp(1, 65535) as u16, h.clamp(1, 65535) as u16);
        // (the page's own size, not the rounded one, is what is scaled:
        // each way by what makes it the whole pixels it is given)
        let (bw, bh) = self.doc.size(page);
        let to = Affine::translate((-(x as f64), -(y as f64))) * Affine::scale_non_uniform(pw as f64 / bw as f64, ph as f64 / bh as f64) * to_kurbo(p.initial_transform(true));
        self.ctx.reset_and_resize(w, h);
        render_into(p, &self.cache, &self.interp, &RenderSettings { skip_new_images: quick, ..Default::default() }, &mut self.ctx, to);
        self.ctx.flush();
        let mut pixmap = Pixmap::new(w, h);
        self.ctx.render_with(&mut pixmap, &mut self.resources, RasterizerSettings { target_init: TargetInit::Clear(WHITE), ..Default::default() });
        let mut data = pixmap.take_rgba8(hayro::vello_cpu::peniko::ImageAlphaType::AlphaPremultiplied);
        if !self.rgba {
            // (a word at a time, which the compiler makes many at a time)
            for px in data.chunks_exact_mut(4) {
                let v = u32::from_le_bytes([px[0], px[1], px[2], px[3]]);
                px.copy_from_slice(&((v & 0xFF00_FF00) | ((v & 0xFF) << 16) | ((v >> 16) & 0xFF)).to_le_bytes());
            }
        }
        Bitmap { width: w as u32, height: h as u32, data }
    }
}

/// How many threads a raster shares its drawing over, by this
/// machine's cores: three where there are eight or more, the pool
/// having four of them (`Pool::new`).
pub fn threads() -> u16 {
    match std::thread::available_parallelism().map_or(4, |n| n.get()) {
        n if n >= 8 => 3,
        n if n >= 4 => 2,
        _ => 0,
    }
}

fn to_kurbo(t: hayro::hayro_syntax::transform::Transform) -> Affine {
    use hayro::hayro_interpret::util::TransformExt;
    t.to_kurbo()
}
