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
