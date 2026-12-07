//! A PDF in a window, to feel how fast it is:
//!
//!     cargo run --release -p apex-pdf --features gpui --example view -- FILE.pdf
//!
//! The wheel scrolls; ↑ ↓ a third of the view, space and Page Down two
//! thirds (shift-space and Page Up back), Home and End the ends; ⌘+ ⌘−
//! zoom about the pointer and ⌘0 is the width again. A drag selects text
//! (a double click a word, a triple a line), ⌘C copies it, and ⌘G looks
//! for what is selected again (⌘⇧G back). The line at the
//! foot says the page, the zoom, and how long the last bitmap took to
//! draw and to arrive from when it was asked for (and the worst wait
//! for a sharp page so far).

use std::sync::Arc;

use apex_pdf::view::{waker, PdfView};
use apex_pdf::{Document, Pool};
use gpui::{canvas, div, point, prelude::*, px, rgb, size, App, Bounds, Context, FocusHandle, KeyDownEvent, MouseMoveEvent, Pixels, Point, ScrollWheelEvent, Window, WindowBounds, WindowOptions};

struct Viewer {
    view: PdfView,
    _pool: Pool,
    focus: FocusHandle,
    /// Where the body is, and the pointer.
    body: Bounds<Pixels>,
    pointer: Point<Pixels>,
    opened: std::time::Duration,
    /// The last ⌘G: whether it found, and how long it took.
    looked: Option<(bool, std::time::Duration)>,
}

impl Viewer {
    fn key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        let (k, m) = (e.keystroke.key.as_str(), e.keystroke.modifiers);
        let high = self.view.high();
        let at = Some(point(self.pointer.x - self.body.left(), self.pointer.y - self.body.top()));
        match k {
            "=" | "+" if m.platform => self.view.zoom_by(1, at),
            "-" if m.platform => self.view.zoom_by(-1, at),
            "0" if m.platform => self.view.zoom_by(0, at),
            "up" => self.view.scroll_by(0., -high / 3.),
            "down" => self.view.scroll_by(0., high / 3.),
            "pageup" => self.view.scroll_by(0., -high * 2. / 3.),
            "pagedown" => self.view.scroll_by(0., high * 2. / 3.),
            "space" => self.view.scroll_by(0., if m.shift { -high } else { high } * 2. / 3.),
            "home" => self.view.scroll_to_fraction(0.),
            "end" => self.view.scroll_to_fraction(1.),
            "c" if m.platform => {
                if let Some(text) = self.view.selection_text() {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                }
            }
            // ⌘G: what is selected, looked for again (⇧: the one before)
            "g" if m.platform => {
                if let Some(what) = self.view.selection_text() {
                    let t = std::time::Instant::now();
                    let found = self.view.find(&what, m.shift);
                    self.looked = Some((found, t.elapsed()));
                }
            }
            "left" => self.view.scroll_by(-80., 0.),
            "right" => self.view.scroll_by(80., 0.),
            _ => return,
        }
        cx.notify();
    }
}

impl Render for Viewer {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.entity();
        let s = self.view.stats;
        let (page, _) = self.view.page();
        let ms = |d: std::time::Duration| d.as_secs_f64() * 1e3;
        let line = format!(
            "page {} of {}   opened in {:.1} ms   {} bitmaps, {} MB held   last: drawn in {:.1} ms, here {:.1} ms after it was asked for   worst wait {:.1} ms",
            page + 1,
            self.view.document().pages(),
            ms(self.opened),
            s.drawn,
            s.held >> 20,
            ms(s.took),
            ms(s.waited),
            ms(s.worst)
        );
        let line = match self.looked {
            Some((found, took)) => format!("{line}   look: {} in {:.2} ms", if found { "found" } else { "nowhere" }, ms(took)),
            None => line,
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| this.key(e, cx)))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                this.pointer = e.position;
                if e.pressed_button == Some(gpui::MouseButton::Left) {
                    this.view.drag(e.position);
                    cx.notify();
                }
            }))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                    this.view.press(e.position, e.click_count);
                    cx.notify();
                }),
            )
            .on_scroll_wheel(cx.listener(|this, e: &ScrollWheelEvent, _, cx| {
                let d = e.delta.pixel_delta(px(40.));
                this.view.scroll_by(-f32::from(d.x), -f32::from(d.y));
                cx.notify();
            }))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        me.update(cx, |this, cx| {
                            this.body = bounds;
                            this.view.paint(bounds, window, cx);
                        })
                    },
                )
                .flex_1()
                .w_full(),
            )
            .child(div().w_full().px_2().py_1().bg(rgb(0x2B2B2B)).text_color(rgb(0xDDDDDD)).text_size(px(11.)).child(line))
    }
}

fn main() {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: view FILE.pdf");
        std::process::exit(2);
    };
    let bytes = Arc::new(std::fs::read(&path).unwrap_or_else(|e| {
        eprintln!("{path}: {e}");
        std::process::exit(1);
    }));
    let t = std::time::Instant::now();
    let doc = Document::open(bytes).unwrap_or_else(|e| {
        eprintln!("{path}: {e}");
        std::process::exit(1);
    });
    let opened = t.elapsed();
    gpui_platform::application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(940.), px(1100.)), cx);
        let title = std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        cx.open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), titlebar: Some(gpui::TitlebarOptions { title: Some(title.into()), ..Default::default() }), ..Default::default() },
            |window, cx| {
                cx.new(|cx| {
                    let pool = Pool::new(0);
                    let view = PdfView::new(doc.clone(), &pool, waker(cx, |_: &mut Viewer, cx| cx.notify()));
                    doc.read_ahead();
                    let focus = cx.focus_handle();
                    window.focus(&focus, cx);
                    Viewer { view, _pool: pool, focus, body: Bounds::default(), pointer: Point::default(), opened, looked: None }
                })
            },
        )
        .unwrap();
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        cx.activate(true);
    });
}
