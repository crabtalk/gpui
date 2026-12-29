use gpui::{Bounds, ContentMask, Corners, Pixels, point, px, size};

fn mask(x: f32, y: f32, w: f32, h: f32, radius: f32) -> ContentMask<Pixels> {
    ContentMask::rounded(
        Bounds::new(point(px(x), px(y)), size(px(w), px(h))),
        Corners::all(px(radius)),
    )
}

#[test]
fn flush_square_mask_keeps_the_outer_corners() {
    let outer = mask(0., 0., 100., 100., 10.);
    let inner = mask(0., 0., 100., 100., 0.);
    assert_eq!(outer.intersect(&inner).corner_radii, Corners::all(px(10.)));
    assert_eq!(inner.intersect(&outer).corner_radii, Corners::all(px(10.)));
}

#[test]
fn left_column_takes_only_the_corners_it_shares() {
    let outer = mask(0., 0., 100., 100., 10.);
    let column = mask(0., 0., 40., 100., 0.);
    let radii = outer.intersect(&column).corner_radii;
    assert_eq!(radii.top_left, px(10.));
    assert_eq!(radii.bottom_left, px(10.));
    assert_eq!(radii.top_right, px(0.));
    assert_eq!(radii.bottom_right, px(0.));
}

#[test]
fn inset_mask_keeps_its_own_corners() {
    let outer = mask(0., 0., 100., 100., 10.);
    let inner = mask(5., 5., 90., 90., 4.);
    assert_eq!(outer.intersect(&inner).corner_radii, Corners::all(px(4.)));
}

#[test]
fn a_frame_cut_by_a_scroller_keeps_the_corners_in_view() {
    let viewport = mask(0., 0., 200., 200., 0.);
    let frame = mask(10., -50., 100., 100., 10.);
    for clipped in [viewport.intersect(&frame), frame.intersect(&viewport)] {
        assert_eq!(clipped.bounds, mask(10., 0., 100., 50., 0.).bounds);
        assert_eq!(clipped.rounded_bounds, frame.bounds);
        assert_eq!(clipped.corner_radii.top_left, px(0.));
        assert_eq!(clipped.corner_radii.top_right, px(0.));
        assert_eq!(clipped.corner_radii.bottom_right, px(10.));
        assert_eq!(clipped.corner_radii.bottom_left, px(10.));
    }
}

#[test]
fn an_edge_through_a_corner_keeps_the_rest_of_its_curve() {
    let viewport = mask(0., 0., 200., 200., 0.);
    let frame = mask(10., -4., 100., 100., 10.);
    let clipped = viewport.intersect(&frame);
    assert_eq!(clipped.rounded_bounds, frame.bounds);
    assert_eq!(clipped.corner_radii, frame.corner_radii);
}

#[test]
fn a_child_clear_of_the_corners_is_masked_by_a_plain_rectangle() {
    let frame = mask(0., 0., 100., 100., 10.);
    let child = mask(0., 20., 100., 60., 0.);
    assert_eq!(frame.intersect(&child), child);
}

#[test]
fn a_square_child_just_inside_a_rounded_frame_is_cut_by_its_corners() {
    let frame = mask(0., 0., 100., 100., 10.);
    let child = mask(1., 1., 98., 98., 0.);
    let clipped = frame.intersect(&child);
    assert_eq!(clipped.bounds, child.bounds);
    assert_eq!(clipped.rounded_bounds, frame.bounds);
    assert_eq!(clipped.corner_radii, frame.corner_radii);
}

#[test]
fn overlapping_rounded_masks_keep_the_corners_each_supplies() {
    let first = mask(0., 0., 100., 100., 10.);
    let second = mask(50., 50., 100., 100., 6.);
    let clipped = first.intersect(&second);
    assert_eq!(clipped.bounds, mask(50., 50., 50., 50., 0.).bounds);
    assert_eq!(clipped.corner_radii.top_left, px(6.));
    assert_eq!(clipped.corner_radii.top_right, px(0.));
    assert_eq!(clipped.corner_radii.bottom_right, px(10.));
    assert_eq!(clipped.corner_radii.bottom_left, px(0.));
}
