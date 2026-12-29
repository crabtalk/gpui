//! The path a native host clips to, for a scene's rounded content mask.

use gpui::{Bounds, ContentMask, Pixels, Point, ScaledPixels};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::CGMutablePath;
use std::ptr;

/// The rounded rectangle of `mask`, in flipped points relative to `origin`, with its corner radii
/// clamped to half its shorter side.
pub fn rounded(
    mask: ContentMask<ScaledPixels>,
    origin: Point<Pixels>,
    scale: f32,
) -> CFRetained<CGMutablePath> {
    let logical = mask.rounded_bounds.map(|value| gpui::px(value.0 / scale));
    let left = f64::from(logical.left() - origin.x);
    let top = f64::from(logical.top() - origin.y);
    let right = f64::from(logical.right() - origin.x);
    let bottom = f64::from(logical.bottom() - origin.y);
    let limit = ((right - left).min(bottom - top) * 0.5).max(0.);
    let corners = mask
        .corner_radii
        .map(|radius| (f64::from(*radius) / scale as f64).clamp(0., limit));
    rounded_rect(
        left,
        top,
        right,
        bottom,
        [
            corners.top_left,
            corners.top_right,
            corners.bottom_right,
            corners.bottom_left,
        ],
    )
}

/// The rounded rectangle of `mask`, in unflipped AppKit points relative to `visible`'s bottom-left
/// origin, with its corner radii clamped to half its shorter side.
pub fn rounded_unflipped(
    mask: ContentMask<ScaledPixels>,
    visible: Bounds<ScaledPixels>,
    scale: f32,
) -> CFRetained<CGMutablePath> {
    let scale = f64::from(scale);
    let left = f64::from(mask.rounded_bounds.left() - visible.left()) / scale;
    let right = f64::from(mask.rounded_bounds.right() - visible.left()) / scale;
    let bottom = f64::from(visible.bottom() - mask.rounded_bounds.bottom()) / scale;
    let top = f64::from(visible.bottom() - mask.rounded_bounds.top()) / scale;
    let limit = ((right - left).min(top - bottom) * 0.5).max(0.);
    let corners = mask
        .corner_radii
        .map(|radius| (f64::from(*radius) / scale).clamp(0., limit));
    rounded_rect(
        left,
        bottom,
        right,
        top,
        [
            corners.bottom_left,
            corners.bottom_right,
            corners.top_right,
            corners.top_left,
        ],
    )
}

fn rounded_rect(
    left: f64,
    y_start: f64,
    right: f64,
    y_end: f64,
    [start_left, start_right, end_right, end_left]: [f64; 4],
) -> CFRetained<CGMutablePath> {
    let path = CGMutablePath::new();
    // SAFETY: path is live and all transforms are null (identity).
    unsafe {
        CGMutablePath::move_to_point(Some(&path), ptr::null(), left + start_left, y_start);
        CGMutablePath::add_arc_to_point(
            Some(&path),
            ptr::null(),
            right,
            y_start,
            right,
            y_end,
            start_right,
        );
        CGMutablePath::add_arc_to_point(
            Some(&path),
            ptr::null(),
            right,
            y_end,
            left,
            y_end,
            end_right,
        );
        CGMutablePath::add_arc_to_point(
            Some(&path),
            ptr::null(),
            left,
            y_end,
            left,
            y_start,
            end_left,
        );
        CGMutablePath::add_arc_to_point(
            Some(&path),
            ptr::null(),
            left,
            y_start,
            right,
            y_start,
            start_left,
        );
    }
    CGMutablePath::close_subpath(Some(&path));
    path
}
