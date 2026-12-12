use gpui::{
    BackdropBlur, BorderStyle, Bounds, ContentMask, Corners, Edges, PrimitiveBatch, Quad,
    ScaledPixels, Scene, point, size,
};

fn square(x: f32, side: f32) -> Bounds<ScaledPixels> {
    Bounds::new(
        point(ScaledPixels(x), ScaledPixels(0.)),
        size(ScaledPixels(side), ScaledPixels(side)),
    )
}

fn quad(bounds: Bounds<ScaledPixels>) -> Quad {
    Quad {
        order: 0,
        border_style: BorderStyle::Solid,
        bounds,
        content_mask: ContentMask::new(square(0., 1000.)),
        background: gpui::red().into(),
        border_color: gpui::red(),
        corner_radii: Corners::default(),
        border_widths: Edges::default(),
    }
}

fn blur(bounds: Bounds<ScaledPixels>) -> BackdropBlur {
    BackdropBlur {
        order: 0,
        blur_radius: ScaledPixels(4.),
        bounds,
        content_mask: ContentMask::new(square(0., 1000.)),
        corner_radii: Corners::default(),
        lens: ScaledPixels(0.),
        reach: ScaledPixels(0.),
        magnify: 0.,
        dispersion: 0.,
        gain: 1.,
        saturation: 1.,
        tint: gpui::transparent_black(),
        edge: 0.,
        edge_width: ScaledPixels(0.),
        edge_aa: ScaledPixels(1.),
        opacity: 1.,
        stands_in: false.into(),
        pad: 0,
    }
}

fn kinds(scene: &Scene) -> Vec<&'static str> {
    scene
        .batches()
        .map(|batch| match batch {
            PrimitiveBatch::Quads(_) => "quads",
            PrimitiveBatch::BackdropBlurs(_) => "blurs",
            _ => "other",
        })
        .collect()
}

#[test]
fn a_blur_draws_between_what_was_painted_before_and_after_it() {
    let mut scene = Scene::default();
    scene.insert_primitive(quad(square(0., 100.)));
    scene.insert_primitive(blur(square(10., 50.)));
    scene.insert_primitive(quad(square(20., 20.)));
    scene.finish();
    assert_eq!(kinds(&scene), ["quads", "blurs", "quads"]);
}

#[test]
fn a_blur_splits_the_layer_it_is_painted_in() {
    let mut scene = Scene::default();
    scene.push_layer();
    scene.insert_primitive(quad(square(0., 100.)));
    scene.insert_primitive(blur(square(10., 50.)));
    scene.insert_primitive(quad(square(20., 20.)));
    scene.pop_layer();
    scene.finish();
    assert_eq!(kinds(&scene), ["quads", "blurs", "quads"]);
}

#[test]
fn what_is_painted_after_near_a_blur_draws_after_it() {
    let mut scene = Scene::default();
    scene.insert_primitive(blur(square(0., 50.)));
    // Outside the glass, but within the reach of its blur.
    scene.insert_primitive(quad(square(55., 5.)));
    scene.finish();
    assert_eq!(kinds(&scene), ["blurs", "quads"]);
}
