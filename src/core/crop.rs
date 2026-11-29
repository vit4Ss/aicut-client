//! 裁剪: dragging the crop rectangle's corners, edges or the whole of it, optionally keeping a shape.
//! Rectangles are [x, y, w, h] as shares of the picture; `ratio` is the shape as width ÷ height in those shares
//! (a 9:16 crop of a 16:9 picture is 9/16 × 9/16 … see `share_ratio`).

use super::model::{clamp_crop, MIN_CROP};

/// The share-space shape for a pixel shape `px_ratio` (width ÷ height) on a `w` × `h` picture.
pub fn share_ratio(px_ratio: f64, w: u32, h: u32) -> f64 {
    px_ratio * h.max(1) as f64 / w.max(1) as f64
}

/// The largest rectangle of share shape `r`, centred.
pub fn fit(r: f64) -> [f64; 4] {
    let (w, h) = if r >= 1. { (1., 1. / r) } else { (r, 1.) };
    [(1. - w) / 2., (1. - h) / 2., w, h]
}

/// Drag `handle` (0–3 corners left-top, right-top, right-bottom, left-bottom; 4–7 edges top, right, bottom,
/// left; 8 the whole rectangle) by (dx, dy) shares, from `start`. With `ratio` the shape is kept.
pub fn drag(start: [f64; 4], handle: u8, dx: f64, dy: f64, ratio: Option<f64>) -> [f64; 4] {
    let [x, y, w, h] = start;
    if handle == 8 {
        return [(x + dx).clamp(0., 1. - w), (y + dy).clamp(0., 1. - h), w, h];
    }
    let (mut l, mut t, mut r, mut b) = (x, y, x + w, y + h);
    let moves_left = matches!(handle, 0 | 3 | 7);
    let moves_right = matches!(handle, 1 | 2 | 5);
    let moves_top = matches!(handle, 0 | 1 | 4);
    let moves_bottom = matches!(handle, 2 | 3 | 6);
    if moves_left {
        l = (l + dx).clamp(0., r - MIN_CROP);
    }
    if moves_right {
        r = (r + dx).clamp(l + MIN_CROP, 1.);
    }
    if moves_top {
        t = (t + dy).clamp(0., b - MIN_CROP);
    }
    if moves_bottom {
        b = (b + dy).clamp(t + MIN_CROP, 1.);
    }
    let Some(k) = ratio.filter(|k| k.is_finite() && *k > 0.) else {
        return clamp_crop([l, t, r - l, b - t]);
    };
    // keep the shape: the dragged side decides the size; the opposite corner (or the middle of the opposite
    // edge) stays where it was
    let (mut nw, mut nh) = (r - l, b - t);
    match handle {
        4 | 6 => nw = nh * k,
        5 | 7 => nh = nw / k,
        _ => {
            // corners: whichever side moved more relative to the shape wins
            if nw / k > nh {
                nh = nw / k
            } else {
                nw = nh * k
            }
        }
    }
    // never bigger than the picture
    let s = (1. / nw).min(1. / nh).min(1.);
    let (nw, nh) = (nw * s, nh * s);
    let (cx, cy) = (x + w / 2., y + h / 2.);
    let nx = if moves_left { x + w - nw } else if moves_right { x } else { cx - nw / 2. };
    let ny = if moves_top { y + h - nh } else if moves_bottom { y } else { cy - nh / 2. };
    clamp_crop([nx, ny, nw, nh])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f64; 4], b: [f64; 4]) -> bool {
        a.iter().zip(b).all(|(p, q)| (p - q).abs() < 1e-9)
    }

    #[test]
    fn free_drags() {
        let full = [0., 0., 1., 1.];
        // left-top corner in by a quarter
        assert!(close(drag(full, 0, 0.25, 0.25, None), [0.25, 0.25, 0.75, 0.75]));
        // the right edge cannot pass the left one
        assert!(close(drag([0.2, 0., 0.5, 1.], 5, -0.9, 0., None), [0.2, 0., MIN_CROP, 1.]));
        // moving stays inside the picture
        assert!(close(drag([0.5, 0.5, 0.4, 0.4], 8, 0.3, -0.7, None), [0.6, 0., 0.4, 0.4]));
    }

    #[test]
    fn shapes_are_kept() {
        // 9:16 crop of a 1920×1080 picture
        let k = share_ratio(9. / 16., 1920, 1080);
        let r = fit(k);
        assert!((r[2] / r[3] - k).abs() < 1e-9 && (r[3] - 1.).abs() < 1e-9, "full height: {r:?}");
        // dragging the right-bottom corner up-left keeps the shape, left-top stays
        let d = drag(r, 2, -0.05, -0.3, Some(k));
        assert!((d[2] / d[3] - k).abs() < 1e-6, "shape: {d:?}");
        assert!((d[0] - r[0]).abs() < 1e-9 && (d[1] - r[1]).abs() < 1e-9);
        // a 1:1 drag of the bottom edge widens around the middle
        let sq = share_ratio(1., 1000, 1000);
        let d = drag([0.25, 0.25, 0.5, 0.5], 6, 0., 0.2, Some(sq));
        assert!((d[2] - 0.7).abs() < 1e-9 && (d[3] - 0.7).abs() < 1e-9 && (d[0] - 0.15).abs() < 1e-9, "{d:?}");
    }
}
