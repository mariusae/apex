//! The smooth curve through a path's points, and its dashes: one
//! geometry for everything that draws a scene (`draw`, `svg`), so that a
//! curve is the same curve wherever it is seen.

type P = (f32, f32);

/// The cubic Béziers of the curve through `points`: a Catmull-Rom
/// spline, each piece from one point to the next as (from, control,
/// control, to). A closed curve has a piece back to its first point.
pub fn beziers(points: &[P], closed: bool) -> Vec<[P; 4]> {
    let n = points.len();
    if n < 2 {
        return Vec::new();
    }
    let at = |i: isize| -> P {
        if closed {
            points[i.rem_euclid(n as isize) as usize]
        } else {
            points[i.clamp(0, n as isize - 1) as usize]
        }
    };
    let pieces = if closed { n } else { n - 1 };
    (0..pieces as isize)
        .map(|i| {
            let (p0, p1, p2, p3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
            // a control point reaches a sixth of the way along its neighbours' chord, but never past a third of its own piece: a long neighbour does not throw a short piece into a loop
            let len = ((p2.0 - p1.0).powi(2) + (p2.1 - p1.1).powi(2)).sqrt();
            let arm = |from: P, to: P| -> P {
                let (dx, dy) = ((to.0 - from.0) / 6., (to.1 - from.1) / 6.);
                let d = (dx * dx + dy * dy).sqrt();
                let k = if d > len / 3. && d > 0. { len / 3. / d } else { 1. };
                (dx * k, dy * k)
            };
            let (a, b) = (arm(p0, p2), arm(p1, p3));
            [p1, (p1.0 + a.0, p1.1 + a.1), (p2.0 - b.0, p2.1 - b.1), p2]
        })
        .collect()
}

/// A point on a Bézier, `t` of the way along.
pub fn bezier_at(b: &[P; 4], t: f32) -> P {
    let u = 1. - t;
    let (a, c, d, e) = (u * u * u, 3. * u * u * t, 3. * u * t * t, t * t * t);
    (a * b[0].0 + c * b[1].0 + d * b[2].0 + e * b[3].0, a * b[0].1 + c * b[1].1 + d * b[2].1 + e * b[3].1)
}

/// A path as straight pieces: itself if it is not curved, and its curve
/// in short steps if it is. A closed path comes back to its first point.
pub fn flatten(points: &[P], closed: bool, curved: bool) -> Vec<P> {
    if points.len() < 2 {
        return points.to_vec();
    }
    let mut out = vec![points[0]];
    if curved {
        for b in beziers(points, closed) {
            let len = ((b[3].0 - b[0].0).powi(2) + (b[3].1 - b[0].1).powi(2)).sqrt();
            let steps = ((len / 4.).ceil() as usize).clamp(1, 24);
            for s in 1..=steps {
                out.push(bezier_at(&b, s as f32 / steps as f32));
            }
        }
    } else {
        out.extend_from_slice(&points[1..]);
        if closed {
            out.push(points[0]);
        }
    }
    out
}

/// The dashes of a line through `points`: `on` long, `off` apart.
pub fn dashes(points: &[P], on: f32, off: f32) -> Vec<(P, P)> {
    let mut out = Vec::new();
    if on <= 0. || off <= 0. {
        return out;
    }
    // how far into the current dash or gap, and which
    let (mut left, mut drawing) = (on, true);
    for w in points.windows(2) {
        let (mut from, to) = (w[0], w[1]);
        let mut len = ((to.0 - from.0).powi(2) + (to.1 - from.1).powi(2)).sqrt();
        while len > 0. {
            let step = left.min(len);
            let next = (from.0 + (to.0 - from.0) * step / len, from.1 + (to.1 - from.1) * step / len);
            if drawing {
                match out.last_mut() {
                    // a dash carried round a corner is still one dash, in two pieces
                    _ if step > 0. => out.push((from, next)),
                    _ => {}
                }
            }
            from = next;
            len -= step;
            left -= step;
            if left <= 0. {
                drawing = !drawing;
                left = if drawing { on } else { off };
            }
        }
    }
    out
}

/// The outline of a box with rounded corners, as points, clockwise from
/// its top left: what a dashed box's dashes are cut from.
pub fn round_rect(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Vec<P> {
    let r = radius.min(w / 2.).min(h / 2.).max(0.);
    if r < 0.5 {
        return vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h), (x, y)];
    }
    let mut out = Vec::new();
    let corners = [(x + w - r, y + r, -90.), (x + w - r, y + h - r, 0.), (x + r, y + h - r, 90.), (x + r, y + r, 180.)];
    for (cx, cy, from) in corners {
        for s in 0..=4 {
            let a = (from + 90. * s as f32 / 4.) * std::f32::consts::PI / 180.;
            out.push((cx + r * a.cos(), cy + r * a.sin()));
        }
    }
    out.push(out[0]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_curve_passes_through_its_points() {
        let pts = [(0., 0.), (10., 5.), (20., 0.), (30., 30.)];
        let b = beziers(&pts, false);
        assert_eq!(b.len(), 3);
        for (i, piece) in b.iter().enumerate() {
            assert_eq!(piece[0], pts[i]);
            assert_eq!(piece[3], pts[i + 1]);
        }
        assert_eq!(beziers(&pts, true).len(), 4);
    }

    #[test]
    fn a_curve_through_two_points_is_the_line_between_them() {
        let b = beziers(&[(0., 0.), (30., 0.)], false);
        assert_eq!(b, vec![[(0., 0.), (5., 0.), (25., 0.), (30., 0.)]]);
    }

    #[test]
    fn dashes_cover_a_line_on_and_off() {
        let d = dashes(&[(0., 0.), (10., 0.)], 3., 2.);
        assert_eq!(d, vec![((0., 0.), (3., 0.)), ((5., 0.), (8., 0.))]);
    }
}
