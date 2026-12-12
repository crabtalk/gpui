//! The path a native host clips to, for a scene's rounded content mask.

use gpui::{ContentMask, Pixels, Point, ScaledPixels};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::CGMutablePath;
use std::ptr;

/// `mask`, in points relative to `origin`, with its corner radii clamped to
/// half its shorter side.
pub fn rounded(
    mask: ContentMask<ScaledPixels>,
    origin: Point<Pixels>,
    scale: f32,
) -> CFRetained<CGMutablePath> {
    let logical = mask.bounds.map(|value| gpui::px(value.0 / scale));
    let path = CGMutablePath::new();
    let left = f64::from(logical.left() - origin.x);
    let top = f64::from(logical.top() - origin.y);
    let right = f64::from(logical.right() - origin.x);
    let bottom = f64::from(logical.bottom() - origin.y);
    let limit = ((right - left).min(bottom - top) * 0.5).max(0.);
    let corners = mask
        .corner_radii
        .map(|radius| (f64::from(*radius) / scale as f64).clamp(0., limit));
    // SAFETY: path is live and all transforms are null (identity).
    unsafe {
        CGMutablePath::move_to_point(Some(&path), ptr::null(), left + corners.top_left, top);
        CGMutablePath::add_arc_to_point(
            Some(&path),
            ptr::null(),
            right,
            top,
            right,
            bottom,
            corners.top_right,
        );
        CGMutablePath::add_arc_to_point(
            Some(&path),
            ptr::null(),
            right,
            bottom,
            left,
            bottom,
            corners.bottom_right,
        );
        CGMutablePath::add_arc_to_point(
            Some(&path),
            ptr::null(),
            left,
            bottom,
            left,
            top,
            corners.bottom_left,
        );
        CGMutablePath::add_arc_to_point(
            Some(&path),
            ptr::null(),
            left,
            top,
            right,
            top,
            corners.top_left,
        );
    }
    CGMutablePath::close_subpath(Some(&path));
    path
}
