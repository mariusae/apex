//! acme's mouse pointers: plan9port's big arrow as the default, and the
//! box cursor while a layout box is being dragged (`coldragwin`,
//! `rowdragcol`). The bitmaps are the ones in plan9port (`bigarrow.h`,
//! `acme.c`), in Plan 9's cursor format: a `clr` plane of white pixels and
//! a `set` plane of black ones, 16×16, plus a 32×32 pair for high
//! resolution.
//!
//! gpui chooses among the system cursors by name, so the two we need are
//! put behind two styles nothing else here asks for: `NSCursor`'s
//! `dragLinkCursor` class method returns the big arrow and
//! `dragCopyCursor` the box. The acme area asks for the first (the
//! second while a layout box is held); the title bar, the session
//! selector and the menus keep the system arrow.
//!
//! And the link's hand, badged: the pointing hand with a small round
//! badge at its lower right saying what a click goes to (a file, a
//! folder, a page, another session), as Manifold's `LinkCursor` has it.
//! It is behind a third such style, `BADGED_HAND`, whose class method
//! returns whichever badge the hand wears now (`wear`).

use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::{Mutex, Once};

use objc::declare::ClassDecl;
use objc::runtime::{Class, Imp, Method, Object, Sel};
use objc::{class, msg_send, sel, sel_impl};

extern "C" {
    fn class_getClassMethod(cls: *const Class, sel: Sel) -> *mut Method;
    fn class_getInstanceMethod(cls: *const Class, sel: Sel) -> *mut Method;
    fn method_setImplementation(m: *mut Method, imp: Imp) -> Imp;
}

/// `APEX_CURSOR_DEBUG=1`: every `-[NSCursor set]` logged (who asks for
/// what pointer, and when), to tell whether a page ever asks for its
/// hand over a link.
static mut ORIGINAL_SET: Option<extern "C" fn(&Object, Sel)> = None;
extern "C" fn logged_set(this: &Object, sel: Sel) {
    unsafe {
        let me = this as *const Object as Id;
        let named = |sel_name: &'static str, s: Sel| -> Option<&'static str> {
            let c: Id = msg_send![class!(NSCursor), performSelector: s];
            (c == me).then_some(sel_name)
        };
        let which = if me == ARROW {
            "apex big arrow"
        } else if me == BOXC {
            "apex box"
        } else if me == NATIVE {
            "apex no-op"
        } else if me == HAND.load(Ordering::Relaxed) {
            "apex badged hand"
        } else {
            named("system arrow", sel!(arrowCursor))
                .or_else(|| named("pointing hand", sel!(pointingHandCursor)))
                .or_else(|| named("I-beam", sel!(IBeamCursor)))
                .or_else(|| named("current", sel!(currentCursor)))
                .unwrap_or("other")
        };
        // who asks: the frames above us, the ones from a framework or us
        let bt = std::backtrace::Backtrace::force_capture().to_string();
        let frames: Vec<String> = bt
            .lines()
            .filter(|l| l.contains("WebKit") || l.contains("AppKit") || l.contains("gpui") || l.contains("apex") || l.contains("wry"))
            .filter(|l| !l.contains("logged_set"))
            .take(6)
            .map(|l| l.trim().to_string())
            .collect();
        crate::shell::log_line(&format!("cursor set: {which} {me:p} via {}", frames.join(" | ")));
        if let Some(orig) = ORIGINAL_SET {
            orig(this, sel);
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct NSPoint {
    x: f64,
    y: f64,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct NSSize {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct NSRect {
    origin: NSPoint,
    size: NSSize,
}

fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect { origin: NSPoint { x, y }, size: NSSize { width, height } }
}

type Id = *mut Object;

/// Plan 9 `Cursor`: offset, then 16 rows of 2 bytes for each plane.
struct Cursor {
    offset: (i32, i32),
    clr: [u8; 32],
    set: [u8; 32],
}

/// Plan 9 `Cursor2`: 32 rows of 4 bytes for each plane.
struct Cursor2 {
    offset: (i32, i32),
    clr: [u8; 128],
    set: [u8; 128],
}

static BIGARROW: Cursor = Cursor {
    offset: (-1, -1),
    clr: [
        0xFF, 0xFF, 0x80, 0x01, 0x80, 0x02, 0x80, 0x0C, 0x80, 0x10, 0x80, 0x10, 0x80, 0x08, 0x80, 0x04, 0x80, 0x02, 0x80, 0x01, 0x80, 0x02,
        0x8C, 0x04, 0x92, 0x08, 0x91, 0x10, 0xA0, 0xA0, 0xC0, 0x40,
    ],
    set: [
        0x00, 0x00, 0x7F, 0xFE, 0x7F, 0xFC, 0x7F, 0xF0, 0x7F, 0xE0, 0x7F, 0xE0, 0x7F, 0xF0, 0x7F, 0xF8, 0x7F, 0xFC, 0x7F, 0xFE, 0x7F, 0xFC,
        0x73, 0xF8, 0x61, 0xF0, 0x60, 0xE0, 0x40, 0x40, 0x00, 0x00,
    ],
};

static BIGARROW2: Cursor2 = Cursor2 {
    offset: (-2, -2),
    clr: [
        0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xC0, 0x00, 0x00, 0x03, 0xC0, 0x00, 0x00, 0x07, 0xC0, 0x00, 0x00, 0x1E, 0xC0, 0x00,
        0x00, 0x3C, 0xC0, 0x00, 0x00, 0xF0, 0xC0, 0x00, 0x03, 0xE0, 0xC0, 0x00, 0x0F, 0x80, 0xC0, 0x00, 0x0E, 0x00, 0xC0, 0x00, 0x07, 0x00,
        0xC0, 0x00, 0x03, 0x80, 0xC0, 0x00, 0x01, 0xC0, 0xC0, 0x00, 0x00, 0xE0, 0xC0, 0x00, 0x00, 0x70, 0xC0, 0x00, 0x00, 0x38, 0xC0, 0x00,
        0x00, 0x1C, 0xC0, 0x00, 0x00, 0x0E, 0xC0, 0x00, 0x00, 0x07, 0xC0, 0x00, 0x00, 0x03, 0xC0, 0xC0, 0x00, 0x07, 0xC0, 0xE0, 0x00, 0x0E,
        0xC1, 0xF0, 0x00, 0x1C, 0xC1, 0xB8, 0x00, 0x38, 0xC3, 0x9C, 0x00, 0x70, 0xC3, 0x0E, 0x00, 0xE0, 0xC7, 0x07, 0x01, 0xC0, 0xCE, 0x03,
        0x83, 0x80, 0xCC, 0x01, 0xC7, 0x00, 0xDC, 0x00, 0xEE, 0x00, 0xF8, 0x00, 0x7C, 0x00, 0xF0, 0x00, 0x38, 0x00,
    ],
    set: [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x3F, 0xFF, 0xFF, 0xFC, 0x3F, 0xFF, 0xFF, 0xF8, 0x3F, 0xFF, 0xFF, 0xE0, 0x3F, 0xFF,
        0xFF, 0xC0, 0x3F, 0xFF, 0xFF, 0x00, 0x3F, 0xFF, 0xFC, 0x00, 0x3F, 0xFF, 0xF0, 0x00, 0x3F, 0xFF, 0xF0, 0x00, 0x3F, 0xFF, 0xF8, 0x00,
        0x3F, 0xFF, 0xFC, 0x00, 0x3F, 0xFF, 0xFE, 0x00, 0x3F, 0xFF, 0xFF, 0x00, 0x3F, 0xFF, 0xFF, 0x80, 0x3F, 0xFF, 0xFF, 0xC0, 0x3F, 0xFF,
        0xFF, 0xE0, 0x3F, 0xFF, 0xFF, 0xF0, 0x3F, 0xFF, 0xFF, 0xF8, 0x3F, 0xFF, 0xFF, 0xFC, 0x3F, 0x3F, 0xFF, 0xF8, 0x3F, 0x1F, 0xFF, 0xF0,
        0x3E, 0x0F, 0xFF, 0xE0, 0x3E, 0x07, 0xFF, 0xC0, 0x3C, 0x03, 0xFF, 0x80, 0x3C, 0x01, 0xFF, 0x00, 0x38, 0x00, 0xFE, 0x00, 0x30, 0x00,
        0x7C, 0x00, 0x30, 0x00, 0x38, 0x00, 0x20, 0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ],
};

static BOX: Cursor = Cursor {
    offset: (-7, -7),
    clr: [
        0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xF8, 0x1F, 0xF8, 0x1F, 0xF8, 0x1F, 0xF8, 0x1F, 0xF8, 0x1F, 0xF8, 0x1F,
        0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
    ],
    set: [
        0x00, 0x00, 0x7F, 0xFE, 0x7F, 0xFE, 0x7F, 0xFE, 0x70, 0x0E, 0x70, 0x0E, 0x70, 0x0E, 0x70, 0x0E, 0x70, 0x0E, 0x70, 0x0E, 0x70, 0x0E,
        0x70, 0x0E, 0x7F, 0xFE, 0x7F, 0xFE, 0x7F, 0xFE, 0x00, 0x00,
    ],
};

static BOX2: Cursor2 = Cursor2 {
    offset: (-15, -15),
    clr: [
        0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
        0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xC0, 0x03, 0xFF,
        0xFF, 0xC0, 0x03, 0xFF, 0xFF, 0xC0, 0x03, 0xFF, 0xFF, 0xC0, 0x03, 0xFF, 0xFF, 0xC0, 0x03, 0xFF, 0xFF, 0xC0, 0x03, 0xFF, 0xFF, 0xC0,
        0x03, 0xFF, 0xFF, 0xC0, 0x03, 0xFF, 0xFF, 0xC0, 0x03, 0xFF, 0xFF, 0xC0, 0x03, 0xFF, 0xFF, 0xC0, 0x03, 0xFF, 0xFF, 0xC0, 0x03, 0xFF,
        0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
        0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
    ],
    set: [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x3F, 0xFF, 0xFF, 0xFC, 0x3F, 0xFF, 0xFF, 0xFC, 0x3F, 0xFF, 0xFF, 0xFC, 0x3F, 0xFF,
        0xFF, 0xFC, 0x3F, 0xFF, 0xFF, 0xFC, 0x3F, 0xFF, 0xFF, 0xFC, 0x3F, 0x00, 0x00, 0xFC, 0x3F, 0x00, 0x00, 0xFC, 0x3F, 0x00, 0x00, 0xFC,
        0x3F, 0x00, 0x00, 0xFC, 0x3F, 0x00, 0x00, 0xFC, 0x3F, 0x00, 0x00, 0xFC, 0x3F, 0x00, 0x00, 0xFC, 0x3F, 0x00, 0x00, 0xFC, 0x3F, 0x00,
        0x00, 0xFC, 0x3F, 0x00, 0x00, 0xFC, 0x3F, 0x00, 0x00, 0xFC, 0x3F, 0x00, 0x00, 0xFC, 0x3F, 0x00, 0x00, 0xFC, 0x3F, 0x00, 0x00, 0xFC,
        0x3F, 0x00, 0x00, 0xFC, 0x3F, 0x00, 0x00, 0xFC, 0x3F, 0xFF, 0xFF, 0xFC, 0x3F, 0xFF, 0xFF, 0xFC, 0x3F, 0xFF, 0xFF, 0xFC, 0x3F, 0xFF,
        0xFF, 0xFC, 0x3F, 0xFF, 0xFF, 0xFC, 0x3F, 0xFF, 0xFF, 0xFC, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ],
};

/// RGBA pixels from a pair of 1-bit planes: `set` bits are black, `clr`
/// bits white, the rest transparent.
fn pixels(w: usize, h: usize, clr: &[u8], set: &[u8]) -> Vec<u8> {
    let stride = w / 8;
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let bit = 0x80 >> (x % 8);
            let i = y * stride + x / 8;
            let px = &mut out[(y * w + x) * 4..(y * w + x) * 4 + 4];
            if set[i] & bit != 0 {
                px.copy_from_slice(&[0, 0, 0, 255]);
            } else if clr[i] & bit != 0 {
                px.copy_from_slice(&[255, 255, 255, 255]);
            }
        }
    }
    out
}

unsafe fn bitmap_rep(w: usize, h: usize, rgba: &[u8]) -> Id {
    let rep: Id = msg_send![class!(NSBitmapImageRep), alloc];
    let space: Id = msg_send![class!(NSString), stringWithUTF8String: c"NSCalibratedRGBColorSpace".as_ptr()];
    let rep: Id = msg_send![rep,
        initWithBitmapDataPlanes: std::ptr::null_mut::<*mut u8>()
        pixelsWide: w as isize
        pixelsHigh: h as isize
        bitsPerSample: 8isize
        samplesPerPixel: 4isize
        hasAlpha: true
        isPlanar: false
        colorSpaceName: space
        bytesPerRow: (w * 4) as isize
        bitsPerPixel: 32isize];
    let data: *mut u8 = msg_send![rep, bitmapData];
    std::ptr::copy_nonoverlapping(rgba.as_ptr(), data, rgba.len());
    rep
}

/// An `NSCursor` from a Plan 9 cursor and its double-resolution twin.
unsafe fn make(c: &Cursor, c2: &Cursor2) -> Id {
    let image: Id = msg_send![class!(NSImage), alloc];
    let image: Id = msg_send![image, initWithSize: NSSize { width: 16., height: 16. }];
    let rep1 = bitmap_rep(16, 16, &pixels(16, 16, &c.clr, &c.set));
    let rep2 = bitmap_rep(32, 32, &pixels(32, 32, &c2.clr, &c2.set));
    // both represent 16 points; the second is the 2× rendition
    let _: () = msg_send![rep1, setSize: NSSize { width: 16., height: 16. }];
    let _: () = msg_send![rep2, setSize: NSSize { width: 16., height: 16. }];
    let _: () = msg_send![image, addRepresentation: rep1];
    let _: () = msg_send![image, addRepresentation: rep2];
    // Plan 9 draws the image at mouse + offset: the hot spot is -offset
    // (the 2× cursor's offset is the same point at twice the resolution)
    debug_assert_eq!((c2.offset.0 / 2, c2.offset.1 / 2), c.offset);
    let hot = NSPoint { x: -c.offset.0 as f64, y: -c.offset.1 as f64 };
    let cursor: Id = msg_send![class!(NSCursor), alloc];
    msg_send![cursor, initWithImage: image hotSpot: hot]
}

static INSTALL: Once = Once::new();
static mut ARROW: Id = std::ptr::null_mut();
static mut BOXC: Id = std::ptr::null_mut();
static mut NATIVE: Id = std::ptr::null_mut();

extern "C" fn arrow_cursor(_cls: &Class, _sel: Sel) -> Id {
    unsafe { ARROW }
}
extern "C" fn box_cursor(_cls: &Class, _sel: Sel) -> Id {
    unsafe { BOXC }
}
extern "C" fn native_cursor(_cls: &Class, _sel: Sel) -> Id {
    unsafe { NATIVE }
}
/// `-[ApexNoCursor set]`: nothing. gpui puts the hovered style's cursor
/// in a cursor rect over its whole view; over a page that rect must not
/// speak, so the page's own tracking areas (a hand over a link, a beam
/// over text) decide.
extern "C" fn set_nothing(_this: &Object, _sel: Sel) {}

/// `+[NSCursor IBeamCursorForVerticalLayout]`, here: the hand with the
/// badge it wears now -- the plain hand before it has worn any.
extern "C" fn badged_cursor(_cls: &Class, _sel: Sel) -> Id {
    let hand = HAND.load(Ordering::Relaxed);
    if hand.is_null() {
        unsafe { msg_send![class!(NSCursor), pointingHandCursor] }
    } else {
        hand
    }
}

// (main's acme area asks for the big arrow as `DragLink` and the box as
// `DragCopy`; the modern-mac branch's asks for the system's own, and
// only the page's no-op below and the hint's badged hand are used)
/// The style over a web or preview body: a cursor that sets nothing,
/// leaving the pointer to the page.
pub const NATIVE_CURSOR: gpui::CursorStyle = gpui::CursorStyle::ContextualMenu;

/// The style over what a ⌘-click would open or go to: the pointing hand
/// with a badge saying which (`wear` chooses the badge). The style is
/// one nothing here asks for otherwise -- a page's vertical text gets
/// the plain I-beam (`Webs::set_cursor`).
pub const BADGED_HAND: gpui::CursorStyle = gpui::CursorStyle::IBeamCursorForVerticalLayout;

/// The hand `BADGED_HAND` shows now, and the symbol on its badge.
static HAND: AtomicPtr<Object> = AtomicPtr::new(std::ptr::null_mut());
static WORN: Mutex<Option<&'static str>> = Mutex::new(None);
/// The hands made, one a symbol, each made once and kept for the life
/// of the process (0: the system has no such symbol, and it is not
/// tried again).
static MADE: Mutex<Vec<(&'static str, usize)>> = Mutex::new(Vec::new());

/// The side of the badge, in points, and of the symbol in it: Manifold's.
const BADGE: f64 = 14.;
const GLYPH: f64 = 9.;

/// The pointing hand badged with an SF Symbol, made once for each; None
/// where it cannot be made (no such symbol on this system, no hand to
/// draw), and the plain hand is to be used.
fn badged(symbol: &'static str) -> Option<Id> {
    let mut made = MADE.lock().unwrap();
    let c = match made.iter().find(|(s, _)| *s == symbol) {
        Some((_, c)) => *c as Id,
        None => {
            // SAFETY: AppKit's drawing, into bitmaps of our own
            let c = unsafe { make_badged(symbol) }.unwrap_or(std::ptr::null_mut());
            made.push((symbol, c as usize));
            c
        }
    };
    (!c.is_null()).then_some(c)
}

/// `BADGED_HAND` is the hand badged with `symbol` from now on. None
/// when there is no such hand (the caller keeps the plain one); else
/// whether that is another hand than it was -- gpui's cursor rect still
/// holds the old one then, and is to be made again
/// (`dragdata::cursor_again`).
pub fn wear(symbol: &'static str) -> Option<bool> {
    let hand = badged(symbol)?;
    HAND.store(hand, Ordering::Relaxed);
    Some(WORN.lock().unwrap().replace(symbol) != Some(symbol))
}

/// What a bitmap is drawn into: `w` by `h` points at `scale` pixels a
/// point, transparent, and `draw` called with it the current context,
/// its origin at the lower left as AppKit's is.
unsafe fn drawn_rep(w: f64, h: f64, scale: usize, draw: impl FnOnce()) -> Option<Id> {
    let (pw, ph) = (w as usize * scale, h as usize * scale);
    let rep = bitmap_rep(pw, ph, &vec![0u8; pw * ph * 4]);
    // the rep's size in points is what makes its context draw at `scale`
    let _: () = msg_send![rep, setSize: NSSize { width: w, height: h }];
    let ctx: Id = msg_send![class!(NSGraphicsContext), graphicsContextWithBitmapImageRep: rep];
    if ctx.is_null() {
        return None;
    }
    let _: () = msg_send![class!(NSGraphicsContext), saveGraphicsState];
    let _: () = msg_send![class!(NSGraphicsContext), setCurrentContext: ctx];
    draw();
    let _: () = msg_send![ctx, flushGraphics];
    let _: () = msg_send![class!(NSGraphicsContext), restoreGraphicsState];
    Some(rep)
}

/// Where an image has anything drawn, in points from its top left:
/// (left, top, right, bottom). The hand's image has room round the hand,
/// and the badge goes against the hand, not the room.
unsafe fn visible_bounds(image: Id, size: NSSize) -> Option<(f64, f64, f64, f64)> {
    const SCALE: usize = 2;
    let (w, h) = (size.width.ceil(), size.height.ceil());
    let rep = drawn_rep(w, h, SCALE, || {
        let _: () = msg_send![image, drawInRect: rect(0., 0., size.width, size.height) fromRect: rect(0., 0., 0., 0.) operation: 2usize fraction: 1.0f64];
    })?;
    let (pw, ph) = (w as usize * SCALE, h as usize * SCALE);
    let data: *const u8 = msg_send![rep, bitmapData];
    let stride: isize = msg_send![rep, bytesPerRow];
    let (mut x0, mut y0, mut x1, mut y1) = (pw, ph, 0usize, 0usize);
    for y in 0..ph {
        for x in 0..pw {
            // (the first row is the top one)
            if *data.add(y * stride as usize + x * 4 + 3) > 76 {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
    }
    let pt = |p: usize| p as f64 / SCALE as f64;
    (x1 > x0).then(|| (pt(x0), pt(y0), pt(x1), pt(y1)))
}

/// An SF Symbol, bold and small and white, for the badge; None where
/// the system has none of that name.
unsafe fn symbol_image(name: &str) -> Option<Id> {
    let name = std::ffi::CString::new(name).ok()?;
    let name: Id = msg_send![class!(NSString), stringWithUTF8String: name.as_ptr()];
    let image: Id = msg_send![class!(NSImage), imageWithSystemSymbolName: name accessibilityDescription: std::ptr::null_mut::<Object>()];
    if image.is_null() {
        return None;
    }
    // (0.4: NSFontWeightBold)
    let conf: Id = msg_send![class!(NSImageSymbolConfiguration), configurationWithPointSize: GLYPH weight: 0.4f64];
    let white: Id = msg_send![class!(NSColor), whiteColor];
    let colors: Id = msg_send![class!(NSArray), arrayWithObject: white];
    let palette: Id = msg_send![class!(NSImageSymbolConfiguration), configurationWithPaletteColors: colors];
    let conf: Id = msg_send![conf, configurationByApplyingConfiguration: palette];
    let image: Id = msg_send![image, imageWithSymbolConfiguration: conf];
    (!image.is_null()).then_some(image)
}

/// Where the badge goes on a hand drawn as far as `corner` (its lower
/// right, from the top left) in an image of `size`: the badge's own top
/// left, a little under half of it over the hand's corner, and the size
/// the image is grown to so as to hold it and its ring.
fn badge_box(size: (f64, f64), corner: (f64, f64)) -> ((f64, f64), (f64, f64)) {
    let (bx, by) = ((corner.0 - BADGE * 0.45).round(), (corner.1 - BADGE * 0.45).round());
    ((bx, by), (size.0.max(bx + BADGE + 1.5).ceil(), size.1.max(by + BADGE + 1.5).ceil()))
}

/// The system's pointing hand with a badge against its lower right: a
/// white ring, a dark disc, the symbol white in it. The image is grown
/// to hold the badge, the hand where it was in it, so the hot spot
/// (from the top left) is the hand's own. Drawn once at each of the
/// two resolutions, as `make`'s cursors are.
unsafe fn make_badged(symbol: &str) -> Option<Id> {
    let hand: Id = msg_send![class!(NSCursor), pointingHandCursor];
    if hand.is_null() {
        return None;
    }
    let base: Id = msg_send![hand, image];
    if base.is_null() {
        return None;
    }
    let hot: NSPoint = msg_send![hand, hotSpot];
    let size: NSSize = msg_send![base, size];
    let glyph = symbol_image(symbol)?;
    let glyph_size: NSSize = msg_send![glyph, size];
    let (_, _, right, bottom) = visible_bounds(base, size).unwrap_or((0., 0., size.width, size.height));
    let ((bx, by), (w, h)) = badge_box((size.width, size.height), (right, bottom));
    let image: Id = msg_send![class!(NSImage), alloc];
    let image: Id = msg_send![image, initWithSize: NSSize { width: w, height: h }];
    for scale in [1, 2] {
        let rep = drawn_rep(w, h, scale, || {
            // (from the lower left here: the hand at the top, the badge
            // as far up as it is down from the top)
            let nowhere = rect(0., 0., 0., 0.);
            let _: () = msg_send![base, drawInRect: rect(0., h - size.height, size.width, size.height) fromRect: nowhere operation: 2usize fraction: 1.0f64];
            let disc = rect(bx, h - by - BADGE, BADGE, BADGE);
            let ring = rect(disc.origin.x - 1., disc.origin.y - 1., BADGE + 2., BADGE + 2.);
            let white: Id = msg_send![class!(NSColor), whiteColor];
            let _: () = msg_send![white, setFill];
            let path: Id = msg_send![class!(NSBezierPath), bezierPathWithOvalInRect: ring];
            let _: () = msg_send![path, fill];
            let dark: Id = msg_send![class!(NSColor), colorWithWhite: 0.18f64 alpha: 1.0f64];
            let _: () = msg_send![dark, setFill];
            let path: Id = msg_send![class!(NSBezierPath), bezierPathWithOvalInRect: disc];
            let _: () = msg_send![path, fill];
            let at = rect(bx + (BADGE - glyph_size.width) / 2., h - by - BADGE + (BADGE - glyph_size.height) / 2., glyph_size.width, glyph_size.height);
            let _: () = msg_send![glyph, drawInRect: at fromRect: nowhere operation: 2usize fraction: 1.0f64];
        })?;
        let _: () = msg_send![image, addRepresentation: rep];
    }
    let cursor: Id = msg_send![class!(NSCursor), alloc];
    let cursor: Id = msg_send![cursor, initWithImage: image hotSpot: hot];
    (!cursor.is_null()).then_some(cursor)
}

/// Set the system cursor for a style now, over a page: gpui's cursor
/// rect there is the no-op, so this stands until the page says otherwise.
/// (And the badged hand over a hint, set as its badge comes or changes:
/// gpui's cursor rect says the same hand, so nothing takes it back.)
pub fn apply(style: gpui::CursorStyle) {
    use gpui::CursorStyle::*;
    unsafe {
        let cls = class!(NSCursor);
        let c: Id = match style {
            BADGED_HAND => badged_cursor(cls, sel!(IBeamCursorForVerticalLayout)),
            PointingHand => msg_send![cls, pointingHandCursor],
            IBeam => msg_send![cls, IBeamCursor],
            OpenHand => msg_send![cls, openHandCursor],
            ClosedHand => msg_send![cls, closedHandCursor],
            Crosshair => msg_send![cls, crosshairCursor],
            ResizeLeftRight => msg_send![cls, resizeLeftRightCursor],
            ResizeUpDown => msg_send![cls, resizeUpDownCursor],
            OperationNotAllowed => msg_send![cls, operationNotAllowedCursor],
            _ => msg_send![cls, arrowCursor],
        };
        if !c.is_null() {
            let _: () = msg_send![c, set];
        }
    }
}

/// Put the cursors behind their styles, for the life of the process.
pub fn install() {
    INSTALL.call_once(|| unsafe {
        ARROW = make(&BIGARROW, &BIGARROW2);
        BOXC = make(&BOX, &BOX2);
        // a cursor that does nothing when set, for the pages
        NATIVE = {
            let mut decl = ClassDecl::new("ApexNoCursor", class!(NSCursor)).expect("a fresh class name");
            decl.add_method(sel!(set), set_nothing as extern "C" fn(&Object, Sel));
            let no_cls = decl.register();
            let image: Id = msg_send![class!(NSImage), alloc];
            let image: Id = msg_send![image, initWithSize: NSSize { width: 1., height: 1. }];
            let c: Id = msg_send![no_cls, alloc];
            msg_send![c, initWithImage: image hotSpot: NSPoint { x: 0., y: 0. }]
        };
        let cls: *const Class = class!(NSCursor);
        if std::env::var_os("APEX_CURSOR_DEBUG").is_some() {
            let set_m = class_getInstanceMethod(cls, sel!(set));
            if !set_m.is_null() {
                let imp: Imp = std::mem::transmute(logged_set as extern "C" fn(&Object, Sel));
                let prev = method_setImplementation(set_m, imp);
                ORIGINAL_SET = Some(std::mem::transmute(prev));
            }
        }
        let arrow_m = class_getClassMethod(cls, sel!(dragLinkCursor));
        let cross_m = class_getClassMethod(cls, sel!(dragCopyCursor));
        let native_m = class_getClassMethod(cls, sel!(contextualMenuCursor));
        let hand_m = class_getClassMethod(cls, sel!(IBeamCursorForVerticalLayout));
        if !hand_m.is_null() {
            let imp: Imp = std::mem::transmute(badged_cursor as extern "C" fn(&Class, Sel) -> Id);
            method_setImplementation(hand_m, imp);
        }
        if !native_m.is_null() {
            let imp: Imp = std::mem::transmute(native_cursor as extern "C" fn(&Class, Sel) -> Id);
            method_setImplementation(native_m, imp);
        }
        if !arrow_m.is_null() {
            let imp: Imp = std::mem::transmute(arrow_cursor as extern "C" fn(&Class, Sel) -> Id);
            method_setImplementation(arrow_m, imp);
        }
        if !cross_m.is_null() {
            let imp: Imp = std::mem::transmute(box_cursor as extern "C" fn(&Class, Sel) -> Id);
            method_setImplementation(cross_m, imp);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cursor's image as (size in points, hot spot, each rep's pixels
    /// wide and high and its bytes).
    unsafe fn reps(cursor: Id) -> (NSSize, NSPoint, Vec<(usize, usize, Vec<u8>)>) {
        let image: Id = msg_send![cursor, image];
        let size: NSSize = msg_send![image, size];
        let hot: NSPoint = msg_send![cursor, hotSpot];
        let all: Id = msg_send![image, representations];
        let n: usize = msg_send![all, count];
        let mut out = Vec::new();
        for i in 0..n {
            let rep: Id = msg_send![all, objectAtIndex: i];
            let (w, h): (isize, isize) = (msg_send![rep, pixelsWide], msg_send![rep, pixelsHigh]);
            let data: *const u8 = msg_send![rep, bitmapData];
            out.push((w as usize, h as usize, std::slice::from_raw_parts(data, (w * h * 4) as usize).to_vec()));
        }
        (size, hot, out)
    }

    #[test]
    fn the_badged_hand_is_the_hand_with_a_badge_at_its_lower_right() {
        unsafe {
            let hand: Id = msg_send![class!(NSCursor), pointingHandCursor];
            let base: Id = if hand.is_null() { hand } else { msg_send![hand, image] };
            // (no window server to ask for a hand: nothing to badge)
            let Some(cursor) = (!base.is_null()).then(|| badged("folder")).flatten() else { return };
            let plain: NSSize = msg_send![base, size];
            let plain_hot: NSPoint = msg_send![hand, hotSpot];
            let (_, _, right, bottom) = visible_bounds(base, plain).expect("a hand drawn in its image");
            let ((bx, by), grown) = badge_box((plain.width, plain.height), (right, bottom));
            let (size, hot, reps) = reps(cursor);
            // grown to hold the badge, the hot spot where the hand's is
            assert!(size.width >= plain.width && size.height >= plain.height);
            assert_eq!((size.width, size.height), grown);
            assert_eq!((hot.x, hot.y), (plain_hot.x, plain_hot.y));
            // drawn at one and at two pixels a point
            assert_eq!(reps.iter().map(|r| (r.0, r.1)).collect::<Vec<_>>(), vec![(size.width as usize, size.height as usize), (size.width as usize * 2, size.height as usize * 2)]);
            for (scale, (w, h, px)) in reps.iter().enumerate().map(|(i, r)| (i + 1, r)) {
                let at = |x: f64, y: f64| {
                    let i = ((y * scale as f64) as usize * w + (x * scale as f64) as usize) * 4;
                    (px[i], px[i + 1], px[i + 2], px[i + 3])
                };
                // the badge is against the hand's lower right: its ring
                // white at the left of its middle row, and its disc dark
                let (cx, cy) = (bx + BADGE / 2., by + BADGE / 2.);
                let ring = at(cx - BADGE / 2. - 0.5, cy);
                assert!(ring.0 > 200 && ring.3 > 200, "the ring at {scale}x: {ring:?}");
                let inside = |x: usize, y: usize| (x as f64 / scale as f64 - cx).hypot(y as f64 / scale as f64 - cy) < BADGE / 2. - 1.;
                let darks = (0..*h).flat_map(|y| (0..*w).map(move |x| (x, y))).filter(|(x, y)| inside(*x, *y) && px[(y * w + x) * 4] < 60 && px[(y * w + x) * 4 + 3] == 255);
                assert!(darks.count() > 30 * scale * scale, "the disc at {scale}x");
                // and the symbol is white in it
                let whites = (0..*h).flat_map(|y| (0..*w).map(move |x| (x, y))).filter(|(x, y)| inside(*x, *y) && px[(y * w + x) * 4] > 120);
                assert!(whites.count() > 4 * scale, "a symbol in the disc at {scale}x");
            }
            // made once: the same cursor again
            assert_eq!(badged("folder"), Some(cursor));
            // and a symbol the system has not: no hand, the plain one's to use
            assert_eq!(badged("apex.no.such.symbol"), None);
            assert_eq!(wear("apex.no.such.symbol"), None);
            // worn: another hand the first time, the same after
            assert_eq!(wear("folder"), Some(true));
            assert_eq!(wear("folder"), Some(false));
            assert_eq!(apply_target(), cursor);
        }
    }

    /// What `BADGED_HAND`'s class method answers.
    unsafe fn apply_target() -> Id {
        badged_cursor(class!(NSCursor), sel!(IBeamCursorForVerticalLayout))
    }
}
