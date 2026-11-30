//! A scene as SVG: for looking at a layout without a window, and for
//! tests that want a picture. The curves are `curve`'s, as `draw`'s are.

use std::fmt::Write;

use crate::curve::beziers;
use crate::{Item, Role, Scene, Weight};

/// `scene` as an SVG document, each role's colour as `colors` says (any
/// CSS colour). Words are set in the reader's sans and fixed faces, so
/// their widths are only as true as the measure the scene was laid out
/// with.
#[doc(hidden)]
pub fn svg(scene: &Scene, colors: &dyn Fn(Role) -> String) -> String {
    let mut s = String::new();
    let paint = |fill: &Option<Role>, stroke: &Option<Role>, width: f32, dashed: bool| {
        let mut p = format!(" fill=\"{}\"", fill.map_or("none".to_string(), colors));
        if let Some(st) = stroke {
            let _ = write!(p, " stroke=\"{}\" stroke-width=\"{}\" stroke-linejoin=\"round\" stroke-linecap=\"butt\"", colors(*st), width);
            if dashed {
                p.push_str(" stroke-dasharray=\"4 4\"");
            }
        }
        p
    };
    let _ = writeln!(s, "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">", w = scene.width.ceil(), h = scene.height.ceil());
    let _ = writeln!(s, "<rect width=\"100%\" height=\"100%\" fill=\"{}\"/>", colors(Role::Paper));
    for item in &scene.items {
        match item {
            Item::Rect { x, y, w, h, radius, fill, stroke, width, dashed } => {
                let _ = writeln!(s, "<rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" rx=\"{radius}\"{}/>", paint(fill, stroke, *width, *dashed));
            }
            Item::Ellipse { cx, cy, rx, ry, fill, stroke, width } => {
                let _ = writeln!(s, "<ellipse cx=\"{cx}\" cy=\"{cy}\" rx=\"{rx}\" ry=\"{ry}\"{}/>", paint(fill, stroke, *width, false));
            }
            Item::Path { points, closed, curved, fill, stroke, width, dashed } => {
                let Some(first) = points.first() else { continue };
                let mut d = format!("M{} {}", first.0, first.1);
                if *curved {
                    for b in beziers(points, *closed) {
                        let _ = write!(d, " C{} {} {} {} {} {}", b[1].0, b[1].1, b[2].0, b[2].1, b[3].0, b[3].1);
                    }
                } else {
                    for p in &points[1..] {
                        let _ = write!(d, " L{} {}", p.0, p.1);
                    }
                }
                if *closed {
                    d.push_str(" Z");
                }
                let _ = writeln!(s, "<path d=\"{d}\"{}/>", paint(fill, stroke, *width, *dashed));
            }
            Item::Text { x, y, text, font, color } => {
                let escaped = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
                // the baseline of a line 1.3 of its size tall
                let _ = writeln!(
                    s,
                    "<text x=\"{x}\" y=\"{}\" font-family=\"{}\" font-size=\"{}\"{}{} fill=\"{}\" xml:space=\"preserve\">{escaped}</text>",
                    y + font.size * 0.98,
                    if font.mono { "Menlo, monospace" } else { "Helvetica, Arial, sans-serif" },
                    font.size,
                    if font.weight == Weight::Bold { " font-weight=\"bold\"" } else { "" },
                    if font.italic { " font-style=\"italic\"" } else { "" },
                    colors(*color),
                );
            }
        }
    }
    s.push_str("</svg>\n");
    s
}
