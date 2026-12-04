//! Drawing a scene with gpui.
//!
//! A scene is painted whole each frame it is on screen, so painting is
//! kept cheap: one layer for all of it, and nothing for what lies
//! outside the window's content mask.

use gpui::{point, px, size, App, Bounds, Hsla, PathBuilder, Pixels, Point, SharedString, TextRun, Window};

use crate::curve::{beziers, dashes, flatten, round_rect};
use crate::{Font, Item, Measure, Role, Scene, Weight};

/// The two faces a scene's words are set in: the text's and the
/// fixed one (`Font::mono`). Their sizes are the scene's to say.
#[derive(Clone)]
pub struct Faces {
    pub text: gpui::Font,
    pub mono: gpui::Font,
}

/// A dashed line's dashes and the gaps between them, in points.
const DASH: (f32, f32) = (4., 4.);

/// The face a scene's font asks for: bold by the face's weight, italic
/// by its style.
fn face(faces: &Faces, font: Font) -> gpui::Font {
    let mut f = if font.mono { faces.mono.clone() } else { faces.text.clone() };
    if font.weight == Weight::Bold {
        f = f.bold();
    }
    if font.italic {
        f = f.italic();
    }
    f
}

fn shape(window: &Window, faces: &Faces, text: &str, font: Font, size: f32, color: Hsla) -> gpui::ShapedLine {
    let run = TextRun { len: text.len(), font: face(faces, font), color, background_color: None, underline: None, strikethrough: None };
    window.text_system().shape_line(SharedString::from(text.to_string()), px(size), &[run], None)
}

/// A `Measure` that asks gpui's text system, so that what is laid
/// out is as wide as what will be drawn.
pub fn measure<'a>(window: &'a Window, faces: &'a Faces) -> impl Measure + 'a {
    struct Asked<'a>(&'a Window, &'a Faces);
    impl Measure for Asked<'_> {
        fn width(&self, text: &str, font: Font) -> f32 {
            if text.is_empty() {
                return 0.;
            }
            shape(self.0, self.1, text, font, font.size, gpui::black()).width.into()
        }
        fn line_height(&self, font: Font) -> f32 {
            font.size * 1.3
        }
    }
    Asked(window, faces)
}

/// Paint `scene` with its top left at `origin`, every length in it
/// times `scale`, each role's colour as `palette` says.
pub fn paint(scene: &Scene, origin: Point<Pixels>, scale: f32, palette: &dyn Fn(Role) -> Hsla, faces: &Faces, window: &mut Window, cx: &mut App) {
    let all = Bounds::new(origin, size(px(scene.width * scale), px(scene.height * scale)));
    let seen = window.content_mask().bounds.intersect(&all);
    if seen.is_empty() || scale <= 0. {
        return;
    }
    // what is seen, in the scene's own points
    let (ox, oy): (f32, f32) = (origin.x.into(), origin.y.into());
    let (sx, sy): (f32, f32) = (seen.origin.x.into(), seen.origin.y.into());
    let (sw, sh): (f32, f32) = (seen.size.width.into(), seen.size.height.into());
    let (left, top, right, bottom) = ((sx - ox) / scale, (sy - oy) / scale, (sx + sw - ox) / scale, (sy + sh - oy) / scale);
    let unseen = |x0: f32, y0: f32, x1: f32, y1: f32| x1 < left - 2. || x0 > right + 2. || y1 < top - 2. || y0 > bottom + 2.;
    let at = |p: (f32, f32)| point(px(ox + p.0 * scale), px(oy + p.1 * scale));
    // a line is never thinner than a pixel
    let pen = |width: f32| (width * scale).max(1.);
    // Whether a line has been painted yet. The scene is one layer, and
    // in a layer gpui draws every box before every line whatever order
    // they were painted in; so a box that is to cover a line -- the
    // paper under an edge's label -- is painted as a shape, which is
    // drawn among the lines in its turn.
    let mut lined = false;
    window.paint_layer(all, |window| {
        for item in &scene.items {
            if matches!(item, Item::Path { .. } | Item::Ellipse { .. }) {
                lined = true;
            }
            match item {
                Item::Rect { x, y, w, h, radius, fill, stroke, width, dashed } => {
                    if unseen(x - width, y - width, x + w + width, y + h + width) {
                        continue;
                    }
                    let bounds = Bounds::new(at((*x, *y)), size(px(w * scale), px(h * scale)));
                    let ground = fill.map_or(gpui::transparent_black(), palette);
                    match stroke {
                        Some(role) if !*dashed => {
                            // gpui's border is inside its box; a scene's line straddles its edge
                            let half = pen(*width) / 2.;
                            let outer = Bounds::new(point(bounds.origin.x - px(half), bounds.origin.y - px(half)), size(bounds.size.width + px(2. * half), bounds.size.height + px(2. * half)));
                            window.paint_quad(gpui::quad(outer, px(radius * scale + half), ground, px(pen(*width)), palette(*role), gpui::BorderStyle::Solid));
                        }
                        None if fill.is_some() && lined => {
                            let mut b = PathBuilder::fill();
                            let shape = round_rect(*x, *y, *w, *h, *radius);
                            b.move_to(at(shape[0]));
                            for p in &shape[1..] {
                                b.line_to(at(*p));
                            }
                            b.close();
                            if let Ok(path) = b.build() {
                                window.paint_path(path, ground);
                            }
                        }
                        _ => {
                            if fill.is_some() {
                                window.paint_quad(gpui::fill(bounds, ground).corner_radii(px(radius * scale)));
                            }
                            if let Some(role) = stroke {
                                dashed_line(&round_rect(*x, *y, *w, *h, *radius), pen(*width), palette(*role), &at, window);
                            }
                        }
                    }
                }
                Item::Ellipse { cx: ex, cy: ey, rx, ry, fill, stroke, width } => {
                    if unseen(ex - rx - width, ey - ry - width, ex + rx + width, ey + ry + width) {
                        continue;
                    }
                    // the four arcs of an ellipse, as Béziers
                    const K: f32 = 0.552_284_8;
                    let outline = |b: &mut PathBuilder| {
                        b.move_to(at((ex + rx, *ey)));
                        for (to, c1, c2) in [((*ex, ey + ry), (ex + rx, ey + K * ry), (ex + K * rx, ey + ry)), ((ex - rx, *ey), (ex - K * rx, ey + ry), (ex - rx, ey + K * ry)), ((*ex, ey - ry), (ex - rx, ey - K * ry), (ex - K * rx, ey - ry)), ((ex + rx, *ey), (ex + K * rx, ey - ry), (ex + rx, ey - K * ry))] {
                            b.cubic_bezier_to(at(to), at(c1), at(c2));
                        }
                        b.close();
                    };
                    if let Some(role) = fill {
                        let mut b = PathBuilder::fill();
                        outline(&mut b);
                        if let Ok(path) = b.build() {
                            window.paint_path(path, palette(*role));
                        }
                    }
                    if let Some(role) = stroke {
                        let mut b = PathBuilder::stroke(px(pen(*width)));
                        outline(&mut b);
                        if let Ok(path) = b.build() {
                            window.paint_path(path, palette(*role));
                        }
                    }
                }
                Item::Path { points, closed, curved, fill, stroke, width, dashed } => {
                    if points.len() < 2 {
                        continue;
                    }
                    // a curve stays within a little of its points
                    let slack = width + if *curved { 12. } else { 0. };
                    let (x0, y0, x1, y1) = points.iter().fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |b, p| (b.0.min(p.0), b.1.min(p.1), b.2.max(p.0), b.3.max(p.1)));
                    if unseen(x0 - slack, y0 - slack, x1 + slack, y1 + slack) {
                        continue;
                    }
                    let outline = |b: &mut PathBuilder| {
                        b.move_to(at(points[0]));
                        if *curved {
                            for c in beziers(points, *closed) {
                                b.cubic_bezier_to(at(c[3]), at(c[1]), at(c[2]));
                            }
                        } else {
                            for p in &points[1..] {
                                b.line_to(at(*p));
                            }
                        }
                        if *closed {
                            b.close();
                        }
                    };
                    if let Some(role) = fill {
                        let mut b = PathBuilder::fill();
                        outline(&mut b);
                        if let Ok(path) = b.build() {
                            window.paint_path(path, palette(*role));
                        }
                    }
                    if let Some(role) = stroke {
                        if *dashed {
                            dashed_line(&flatten(points, *closed, *curved), pen(*width), palette(*role), &at, window);
                        } else {
                            let mut b = PathBuilder::stroke(px(pen(*width)));
                            outline(&mut b);
                            if let Ok(path) = b.build() {
                                window.paint_path(path, palette(*role));
                            }
                        }
                    }
                }
                Item::Text { x, y, text, font, color } => {
                    let height = font.size * 1.3;
                    if text.is_empty() || unseen(*x, *y, f32::MAX, y + height) {
                        continue;
                    }
                    let line = shape(window, faces, text, *font, font.size * scale, palette(*color));
                    let _ = line.paint(at((*x, *y)), px(height * scale), gpui::TextAlign::Left, None, window, cx);
                }
            }
        }
    });
}

/// A dashed line through `points` (in the scene's points): all its
/// dashes as one path, since gpui is asked for each path separately.
fn dashed_line(points: &[(f32, f32)], pen: f32, color: Hsla, at: &dyn Fn((f32, f32)) -> Point<Pixels>, window: &mut Window) {
    let mut b = PathBuilder::stroke(px(pen));
    let mut any = false;
    for (from, to) in dashes(points, DASH.0, DASH.1) {
        b.move_to(at(from));
        b.line_to(at(to));
        any = true;
    }
    if any {
        if let Ok(path) = b.build() {
            window.paint_path(path, color);
        }
    }
}
