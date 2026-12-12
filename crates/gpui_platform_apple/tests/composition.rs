#![cfg(all(target_os = "macos", feature = "headless-renderer"))]

use gpui::{
    BorderStyle, Bounds, ContentMask, Corners, DevicePixels, Edges, GlobalElementId, Hsla, Quad,
    ScaledPixels, Scene, Size,
    native_material::{CompositionNode, MaterialState, MaterialStyle, NativeMaterial},
    point, px, size,
};
use gpui_platform_apple::metal_renderer::MetalHeadlessRenderer;

fn rect(x: f32, side: f32) -> Bounds<ScaledPixels> {
    Bounds::new(
        point(ScaledPixels(x), ScaledPixels(0.)),
        size(ScaledPixels(side), ScaledPixels(side)),
    )
}

fn quad(bounds: Bounds<ScaledPixels>, color: Hsla) -> Quad {
    Quad {
        order: 0,
        border_style: BorderStyle::Solid,
        bounds,
        content_mask: ContentMask::new(rect(0., 1000.)),
        background: color.into(),
        border_color: color,
        corner_radii: Corners::default(),
        border_widths: Edges::default(),
    }
}

#[test]
fn each_layer_of_a_composited_frame_holds_only_its_orders() {
    let mut scene = Scene::default();
    scene.insert_primitive(quad(rect(0., 20.), gpui::red()));
    scene.begin_native_material(NativeMaterial {
        id: GlobalElementId::default(),
        state: MaterialState::default(),
        style: MaterialStyle::Popover {
            corner_radius: px(4.),
        },
        bounds: rect(20., 20.),
        content_mask: ContentMask::new(rect(0., 1000.)),
        opacity: 1.,
        order: 0,
        end_order: 0,
        parent: None,
    });
    scene.insert_primitive(quad(rect(20., 20.), gpui::blue()));
    scene.end_native_material();
    scene.finish();
    let composition = scene.composition();
    let [
        CompositionNode::Gpu { orders: below, .. },
        CompositionNode::Material { children, .. },
    ] = composition.nodes.as_slice()
    else {
        panic!("unexpected composition {composition:?}");
    };
    let CompositionNode::Gpu { orders: inside, .. } = &children.nodes[0] else {
        panic!("unexpected material children {children:?}");
    };

    let mut renderer = MetalHeadlessRenderer::new().unwrap();
    let frame = Size {
        width: DevicePixels(40),
        height: DevicePixels(20),
    };
    let base = renderer
        .render_orders_to_image(&scene, frame, below.clone())
        .unwrap();
    assert_eq!(base.get_pixel(10, 10).0, [255, 0, 0, 255]);
    assert_eq!(
        base.get_pixel(30, 10).0[3],
        0,
        "the material's content is in the base layer"
    );

    let layer = renderer
        .render_orders_to_image(&scene, frame, inside.clone())
        .unwrap();
    assert_eq!(layer.get_pixel(30, 10).0, [0, 0, 255, 255]);
    assert_eq!(
        layer.get_pixel(10, 10).0[3],
        0,
        "what is beneath the material is in its layer"
    );
}

#[test]
fn glass_standing_in_for_a_material_is_drawn_only_where_composition_is_refused() {
    let mut scene = Scene::default();
    scene.insert_primitive(quad(rect(0., 20.), gpui::red()));
    scene.insert_primitive(quad(rect(20., 20.), gpui::blue()));
    scene.begin_native_material(NativeMaterial {
        id: GlobalElementId::default(),
        state: MaterialState::default(),
        style: MaterialStyle::Popover {
            corner_radius: px(0.),
        },
        bounds: rect(0., 40.),
        content_mask: ContentMask::new(rect(0., 1000.)),
        opacity: 1.,
        order: 0,
        end_order: 0,
        parent: None,
    });
    scene.insert_primitive(gpui::BackdropBlur {
        order: 0,
        blur_radius: ScaledPixels(6.),
        bounds: Bounds::new(
            point(ScaledPixels(0.), ScaledPixels(0.)),
            size(ScaledPixels(40.), ScaledPixels(20.)),
        ),
        content_mask: ContentMask::new(rect(0., 1000.)),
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
        stands_in: true.into(),
        pad: 0,
    });
    scene.end_native_material();
    scene.finish();
    let CompositionNode::Gpu { orders: below, .. } = &scene.composition().nodes[0] else {
        panic!("a composition starts with the window's own layer");
    };

    let mut renderer = MetalHeadlessRenderer::new().unwrap();
    let frame = Size {
        width: DevicePixels(40),
        height: DevicePixels(20),
    };
    let composited = renderer
        .render_orders_to_image(&scene, frame, below.clone())
        .unwrap();
    assert_eq!(
        composited.get_pixel(19, 10).0,
        [255, 0, 0, 255],
        "composited, yet blurred"
    );

    let refused =
        gpui::PlatformHeadlessRenderer::render_scene_to_image(&mut renderer, &scene, frame)
            .unwrap();
    let seam = refused.get_pixel(19, 10).0;
    assert!(
        seam[0] < 250 && seam[2] > 5,
        "refused, and not blurred: {seam:?}"
    );
}
