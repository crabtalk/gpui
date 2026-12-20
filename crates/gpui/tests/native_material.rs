use gpui::{
    BorderStyle, Bounds, ContentMask, Corners, DrawOrder, Edges, GlobalElementId, HitboxId,
    NativeViewId, PaintNativeView, PrimitiveBatch, Quad, ScaledPixels, Scene,
    native_material::{CompositionNode, MaterialState, MaterialStyle, NativeMaterial},
    point, px, size,
};

fn rect(x: f32, side: f32) -> Bounds<ScaledPixels> {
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
        content_mask: ContentMask::new(rect(0., 1000.)),
        background: gpui::red().into(),
        border_color: gpui::red(),
        corner_radii: Corners::default(),
        border_widths: Edges::default(),
    }
}

fn material(bounds: Bounds<ScaledPixels>) -> NativeMaterial {
    NativeMaterial {
        id: GlobalElementId::default(),
        state: MaterialState::default(),
        style: MaterialStyle::Popover {
            corner_radius: px(8.),
        },
        bounds,
        content_mask: ContentMask::new(rect(0., 1000.)),
        opacity: 1.,
        order: 0,
        end_order: 0,
        parent: None,
    }
}

fn gpu_orders(node: &CompositionNode) -> std::ops::Range<DrawOrder> {
    match node {
        CompositionNode::Gpu { orders, .. } => orders.clone(),
        CompositionNode::Material { .. } | CompositionNode::NativeView { .. } => {
            panic!("expected GPU drawing, found {node:?}")
        }
    }
}

#[test]
fn a_scene_without_materials_is_one_layer_of_every_order() {
    let mut scene = Scene::default();
    scene.insert_primitive(quad(rect(0., 10.)));
    scene.finish();
    let composition = scene.composition();
    assert_eq!(composition.nodes.len(), 1);
    assert_eq!(gpu_orders(&composition.nodes[0]), 0..DrawOrder::MAX);
}

/// Paints a quad, a material holding a quad, then a quad far from both.
fn material_between_quads(layered: bool) -> Scene {
    let mut scene = Scene::default();
    if layered {
        scene.push_layer();
    }
    scene.insert_primitive(quad(rect(0., 100.)));
    scene.begin_native_material(material(rect(10., 50.)));
    scene.insert_primitive(quad(rect(20., 10.)));
    scene.end_native_material();
    scene.insert_primitive(quad(rect(500., 10.)));
    if layered {
        scene.pop_layer();
    }
    scene.finish();
    scene
}

#[test]
fn what_a_material_holds_stacks_inside_it_between_what_comes_before_and_after() {
    for layered in [false, true] {
        let scene = material_between_quads(layered);
        let [before, inside, after] = [0, 1, 2].map(|index| scene.quads[index].order);
        let material = &scene.native_materials[0];
        assert!(before < material.order, "layered: {layered}");
        assert!(
            material.order < inside && inside < material.end_order,
            "layered: {layered}"
        );
        // Far from the material, and still above it.
        assert!(material.end_order < after, "layered: {layered}");

        let composition = scene.composition();
        let [
            below,
            CompositionNode::Material {
                material: 0,
                children,
            },
            above,
        ] = composition.nodes.as_slice()
        else {
            panic!("unexpected composition {composition:?}");
        };
        assert!(gpu_orders(below).contains(&before));
        assert!(gpu_orders(above).contains(&after));
        assert_eq!(children.nodes.len(), 1);
        assert!(gpu_orders(&children.nodes[0]).contains(&inside));
        let CompositionNode::Gpu { bounds, .. } = &children.nodes[0] else {
            unreachable!()
        };
        assert_eq!(*bounds, rect(20., 10.));
    }
}

#[test]
fn a_material_first_in_the_scene_still_has_a_layer_beneath_it() {
    let mut scene = Scene::default();
    scene.begin_native_material(material(rect(0., 50.)));
    scene.end_native_material();
    scene.finish();
    let composition = scene.composition();
    assert!(matches!(composition.nodes[0], CompositionNode::Gpu { .. }));
    assert!(matches!(
        composition.nodes[1],
        CompositionNode::Material { .. }
    ));
}

#[test]
fn materials_nest() {
    let mut scene = Scene::default();
    scene.begin_native_material(material(rect(0., 100.)));
    scene.begin_native_material(material(rect(10., 50.)));
    scene.insert_primitive(quad(rect(20., 10.)));
    scene.end_native_material();
    scene.end_native_material();
    scene.finish();
    assert_eq!(scene.native_materials[1].parent, Some(0));
    let composition = scene.composition();
    let CompositionNode::Material { children, .. } = &composition.nodes[1] else {
        panic!("unexpected composition {composition:?}");
    };
    let [
        CompositionNode::Material {
            material: 1,
            children: inner,
        },
    ] = children.nodes.as_slice()
    else {
        panic!("unexpected nesting {children:?}");
    };
    assert!(gpu_orders(&inner.nodes[0]).contains(&scene.quads[0].order));
}

fn native_view(id: u64, bounds: Bounds<ScaledPixels>) -> PaintNativeView {
    PaintNativeView {
        order: 0,
        id: NativeViewId::for_test(id),
        hitbox_id: HitboxId::placeholder(),
        bounds,
        content_mask: ContentMask::new(rect(0., 1000.)),
        background: gpui::transparent_black(),
    }
}

#[test]
fn native_views_after_a_material_stack_where_they_were_painted() {
    let mut scene = Scene::default();
    scene.insert_primitive(native_view(0, rect(0., 100.)));
    scene.insert_primitive(quad(rect(0., 100.)));
    scene.begin_native_material(material(rect(0., 50.)));
    scene.insert_primitive(native_view(1, rect(10., 20.)));
    scene.insert_primitive(quad(rect(10., 10.)));
    scene.end_native_material();
    scene.insert_primitive(native_view(2, rect(200., 100.)));
    scene.insert_primitive(quad(rect(200., 10.)));
    scene.finish();
    let [before, inside, after] = [0, 1, 2].map(|index| scene.native_views[index].order);

    let composition = scene.composition();
    let [
        below,
        CompositionNode::Material { children, .. },
        _,
        CompositionNode::NativeView { native_view: 2 },
        above,
    ] = composition.nodes.as_slice()
    else {
        panic!("unexpected composition {composition:?}");
    };
    // Shown through the window's own layer.
    assert!(gpu_orders(below).contains(&before));
    assert!(gpu_orders(above).contains(&scene.quads[2].order));
    assert!(!gpu_orders(above).contains(&after));
    let [_, CompositionNode::NativeView { native_view: 1 }, held] = children.nodes.as_slice()
    else {
        panic!("unexpected children {children:?}");
    };
    assert!(gpu_orders(held).contains(&scene.quads[1].order));
    assert!(!gpu_orders(held).contains(&inside));
}

#[test]
fn what_shares_a_stacked_native_views_order_is_drawn_beneath_it() {
    let mut scene = Scene::default();
    scene.begin_native_material(material(rect(0., 50.)));
    scene.insert_primitive(quad(rect(10., 10.)));
    scene.end_native_material();
    scene.insert_primitive(quad(rect(0., 100.)));
    scene.insert_primitive(native_view(0, rect(0., 100.)));
    // Elsewhere, painted after it.
    scene.insert_primitive(quad(rect(500., 10.)));
    scene.finish();
    let view = scene.native_views[0].order;
    let shared = scene
        .quads
        .iter()
        .find(|quad| quad.bounds.origin.x == ScaledPixels(500.))
        .unwrap()
        .order;
    assert_eq!(shared, view);

    let composition = scene.composition();
    let [
        _,
        CompositionNode::Material { .. },
        beneath,
        CompositionNode::NativeView { native_view: 0 },
    ] = composition.nodes.as_slice()
    else {
        panic!("unexpected composition {composition:?}");
    };
    assert!(gpu_orders(beneath).contains(&shared));
}

#[test]
fn native_views_without_materials_stay_in_the_window_layer() {
    let mut scene = Scene::default();
    scene.insert_primitive(quad(rect(0., 100.)));
    scene.insert_primitive(native_view(0, rect(0., 100.)));
    scene.insert_primitive(quad(rect(0., 10.)));
    scene.finish();
    let composition = scene.composition();
    assert_eq!(composition.nodes.len(), 1);
    assert_eq!(gpu_orders(&composition.nodes[0]), 0..DrawOrder::MAX);
}

#[test]
fn batches_in_an_order_range_index_the_whole_scene() {
    let scene = material_between_quads(false);
    let inside = scene.quads[1].order;
    let batches: Vec<_> = scene.batches_in(inside..inside + 1).collect();
    assert!(matches!(batches.as_slice(), [PrimitiveBatch::Quads(range)] if *range == (1..2)));
}

#[test]
fn an_open_material_is_refused() {
    let mut scene = Scene::default();
    scene.begin_native_material(material(rect(0., 50.)));
    assert!(scene.check_native_materials().is_err());
}

mod window {
    use gpui::{
        AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, StyleRefinement,
        Styled as _, TestAppContext, VisualTestContext, Window, canvas, div,
        native_material::{MaterialState, MaterialStyle},
        px, size,
    };
    use std::{cell::Cell, rc::Rc};

    struct Glass {
        renders: Rc<Cell<usize>>,
        painted: Rc<Cell<Option<bool>>>,
        stand_in: bool,
    }

    impl Render for Glass {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.renders.set(self.renders.get() + 1);
            let painted = self.painted.clone();
            let glass = self.stand_in.then_some(gpui::GlassEffect {
                blur_radius: px(10.),
                lens: px(0.),
                reach: px(0.),
                magnify: 0.,
                dispersion: 0.,
                gain: 1.,
                saturation: 1.,
                tint: gpui::transparent_black(),
                edge: 0.,
                edge_width: px(0.),
                edge_aa: px(1.),
            });
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let result = window.paint_native_material(
                        &gpui::GlobalElementId::default(),
                        &MaterialState::default(),
                        MaterialStyle::Popover {
                            corner_radius: px(8.),
                        },
                        bounds,
                        glass,
                        |window| window.paint_quad(gpui::fill(bounds, gpui::red())),
                    );
                    painted.set(Some(result.is_ok()));
                },
            )
            .size_full()
        }
    }

    struct Host(Entity<Glass>);

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(
                self.0
                    .clone()
                    .cached(StyleRefinement::default().w(px(100.)).h(px(80.))),
            )
        }
    }

    fn open(
        materials: bool,
        stand_in: bool,
        cx: &mut TestAppContext,
    ) -> (
        Entity<Host>,
        Rc<Cell<usize>>,
        Rc<Cell<Option<bool>>>,
        VisualTestContext,
    ) {
        let renders = Rc::new(Cell::new(0));
        let painted = Rc::new(Cell::new(None));
        let window = cx.add_window({
            let (renders, painted) = (renders.clone(), painted.clone());
            move |_, cx| {
                Host(cx.new(|_| Glass {
                    renders,
                    painted,
                    stand_in,
                }))
            }
        });
        let host = window.root(cx).unwrap();
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.simulate_resize(size(px(300.), px(200.)));
        visual.update(|window, cx| {
            window.native_surfaces.materials = materials;
            window.refresh();
            window.draw(cx).clear(cx);
        });
        (host, renders, painted, visual)
    }

    #[gpui::test]
    fn a_material_in_a_cached_view_survives_the_cache_being_replayed(cx: &mut TestAppContext) {
        let (host, renders, painted, mut cx) = open(true, false, cx);
        assert_eq!(painted.get(), Some(true));
        let before = renders.get();
        host.update(&mut cx, |_, cx| cx.notify());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(renders.get(), before, "the cached view rendered again");
        cx.update(|window, _| {
            let materials = window.native_materials();
            assert_eq!(materials.len(), 1);
            assert!(materials[0].order < materials[0].end_order);
        });
    }

    #[gpui::test]
    fn a_window_without_materials_refuses_to_paint_one(cx: &mut TestAppContext) {
        let (_, _, painted, mut cx) = open(false, false, cx);
        assert_eq!(painted.get(), Some(false));
        cx.update(|window, _| assert!(window.native_materials().is_empty()));
    }

    #[gpui::test]
    fn glass_given_with_a_material_stands_in_between_its_start_and_end(cx: &mut TestAppContext) {
        let (_, _, _, mut cx) = open(true, true, cx);
        cx.update(|window, _| {
            let material = &window.native_materials()[0];
            let [blur] = window.backdrop_blurs() else {
                panic!("expected one stand-in");
            };
            assert!(blur.stands_in.as_bool());
            assert!(material.order < blur.order && blur.order < material.end_order);
        });
    }
}
