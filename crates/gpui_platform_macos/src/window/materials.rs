//! Platform materials composited among a window's GPUI drawing.
//!
//! A frame with materials is stacked by the scene's composition plan: the
//! window's own layer draws what is beneath every material, and above it, in
//! a view of its own, each material hosts an AppKit effect view with the GPUI
//! drawing painted inside it, in layers of its own, and the drawing between
//! and after materials goes in layers between them. Every layer of a frame is
//! presented in one Core Animation transaction. A native view painted after
//! the first material has its container stacked among these views, at its
//! place in the plan.
//!
//! Fragment shaders read a target's pixel position as scene coordinates, so a
//! layer's target starts at the window's origin and reaches to the far corner
//! of what it holds.

use crate::{
    window::{
        MacWindowState,
        native_views::{self, NativeViews},
    },
    window_appearance::window_appearance_from_native,
};
use anyhow::{Context as _, Result, ensure};
use block2::RcBlock;
use gpui::{
    Bounds, GlobalElementId, NativeViewId, Pixels, Point, Rgba, Scene,
    native_material::{CompositionNode, MaterialState, MaterialStyle, NativeMaterial},
};
use gpui_platform_apple::metal_renderer::MetalRenderer;
use objc2::{
    DeclaredClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyClass, Bool},
    sel,
};
use objc2_app_kit::{
    NSAppearanceCustomization, NSBezierPath, NSColor, NSGlassEffectContainerView,
    NSGlassEffectView, NSGlassEffectViewStyle, NSImage, NSView, NSVisualEffectBlendingMode,
    NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView, NSWindowOrderingMode,
};
use objc2_core_foundation::CGSize;
use objc2_foundation::{NSArray, NSEdgeInsets, NSObjectProtocol, NSPoint, NSRect, NSSize};
use objc2_quartz_core::{CAMetalLayer, CAShapeLayer, CATransaction};
use parking_lot::Mutex;
use std::{
    cell::RefCell,
    mem,
    rc::{Rc, Weak},
};

/// What a material's content view reports its appearance to, and what it
/// calls when that changes.
type AppearanceHook = (MaterialState, Rc<dyn Fn()>);

define_class!(
    /// A view of the composition that the pointer passes through to the GPUI
    /// view beneath.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "GPUIMaterialView"]
    #[ivars = RefCell<Option<AppearanceHook>>]
    struct MaterialView;

    unsafe impl NSObjectProtocol for MaterialView {}

    impl MaterialView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, _point: NSPoint) -> Option<Retained<NSView>> {
            None
        }

        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn appearance_changed(&self) {
            // SAFETY: NSView implements this main-thread notification.
            unsafe {
                let _: () = msg_send![super(self), viewDidChangeEffectiveAppearance];
            }
            self.report_appearance();
        }
    }
);

impl MaterialView {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let view = Self::alloc(mtm).set_ivars(RefCell::new(None));
        // SAFETY: initializes a newly allocated NSView subclass.
        let view: Retained<Self> = unsafe { msg_send![super(view), initWithFrame: NSRect::ZERO] };
        view.setWantsLayer(true);
        view.setAutoresizesSubviews(false);
        view
    }

    /// Tells the material the appearance AppKit gives what it hosts.
    fn report_appearance(&self) {
        let hook = self.ivars().borrow().clone();
        if let Some((state, changed)) = hook {
            let appearance = window_appearance_from_native(Some(&self.effectiveAppearance()));
            if state.set_appearance(appearance) {
                changed();
            }
        }
    }
}

define_class!(
    /// The view the composition is stacked in. The pointer passes through it
    /// to the GPUI view beneath, but for a native view stacked inside it where
    /// GPUI routes the point to that view.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "GPUICompositionRoot"]
    #[ivars = Weak<Mutex<MacWindowState>>]
    struct CompositionRoot;

    unsafe impl NSObjectProtocol for CompositionRoot {}

    impl CompositionRoot {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> Option<Retained<NSView>> {
            let window_state = self.ivars().upgrade();
            window_state.and_then(|window_state| native_views::stacked_hit(&window_state, self, point))
        }
    }
);

impl CompositionRoot {
    fn new(window_state: Weak<Mutex<MacWindowState>>, mtm: MainThreadMarker) -> Retained<Self> {
        let view = Self::alloc(mtm).set_ivars(window_state);
        // SAFETY: initializes a newly allocated NSView subclass.
        let view: Retained<Self> = unsafe { msg_send![super(view), initWithFrame: NSRect::ZERO] };
        view.setWantsLayer(true);
        view.setAutoresizesSubviews(false);
        view
    }
}

macro_rules! effect_host {
    ($name:ident, $class:literal, $superclass:ident) => {
        define_class!(
            /// An effect view the pointer passes through.
            #[unsafe(super($superclass))]
            #[thread_kind = MainThreadOnly]
            #[name = $class]
            struct $name;

            unsafe impl NSObjectProtocol for $name {}

            impl $name {
                #[unsafe(method(isFlipped))]
                fn is_flipped(&self) -> bool {
                    true
                }

                #[unsafe(method_id(hitTest:))]
                fn hit_test(&self, _point: NSPoint) -> Option<Retained<NSView>> {
                    None
                }
            }
        );

        impl $name {
            fn new(mtm: MainThreadMarker) -> Retained<Self> {
                let view = Self::alloc(mtm).set_ivars(());
                // SAFETY: initializes the newly allocated NSView subclass.
                unsafe { msg_send![super(view), initWithFrame: NSRect::ZERO] }
            }
        }
    };
}

effect_host!(GlassHost, "GPUIGlassHost", NSGlassEffectView);
effect_host!(GroupHost, "GPUIGlassGroupHost", NSGlassEffectContainerView);
effect_host!(BlurHost, "GPUIBlurHost", NSVisualEffectView);

/// The AppKit view a material is drawn by.
enum Effect {
    /// `NSGlassEffectView`, from macOS 26.
    Glass(Retained<GlassHost>),
    /// `NSGlassEffectContainerView`, from macOS 26.
    Group(Retained<GroupHost>),
    /// `NSVisualEffectView`, for popovers and glass before macOS 26.
    Blur(Retained<BlurHost>),
    /// A group before macOS 26, which has nothing to merge.
    Plain,
}

impl Effect {
    fn new(style: MaterialStyle, content: &MaterialView, mtm: MainThreadMarker) -> Self {
        let effect = match style {
            MaterialStyle::Glass { .. } if AnyClass::get(c"NSGlassEffectView").is_some() => {
                let view = GlassHost::new(mtm);
                view.setContentView(Some(content));
                Self::Glass(view)
            }
            MaterialStyle::Group { .. }
                if AnyClass::get(c"NSGlassEffectContainerView").is_some() =>
            {
                let view = GroupHost::new(mtm);
                view.setContentView(Some(content));
                Self::Group(view)
            }
            MaterialStyle::Glass { .. } | MaterialStyle::Popover { .. } => {
                let view = BlurHost::new(mtm);
                view.setWantsLayer(true);
                view.setMaterial(NSVisualEffectMaterial::Popover);
                view.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
                view.setState(NSVisualEffectState::FollowsWindowActiveState);
                view.addSubview(content);
                Self::Blur(view)
            }
            MaterialStyle::Group { .. } => Self::Plain,
        };
        if let Some(view) = effect.view() {
            view.setClipsToBounds(false);
        }
        effect
    }

    fn view(&self) -> Option<&NSView> {
        match self {
            Self::Glass(view) => Some(view),
            Self::Group(view) => Some(view),
            Self::Blur(view) => Some(view),
            Self::Plain => None,
        }
    }
}

/// The views one material is drawn by: a clip to its content mask, its
/// effect, and the content painted inside it.
struct Host {
    id: GlobalElementId,
    style: MaterialStyle,
    clip: Retained<MaterialView>,
    effect: Effect,
    content: Retained<MaterialView>,
    /// The corner radius the blur's mask image was drawn for.
    mask_radius: Option<Pixels>,
}

impl Host {
    fn new(material: &NativeMaterial, changed: Rc<dyn Fn()>, mtm: MainThreadMarker) -> Self {
        let clip = MaterialView::new(mtm);
        clip.setClipsToBounds(true);
        let content = MaterialView::new(mtm);
        // The clip owns the content mask; what is painted inside may reach
        // past the effect.
        content.setClipsToBounds(false);
        *content.ivars().borrow_mut() = Some((material.state.clone(), changed));
        let effect = Effect::new(material.style, &content, mtm);
        clip.addSubview(effect.view().unwrap_or(&content));
        Self {
            id: material.id.clone(),
            style: material.style,
            clip,
            effect,
            content,
            mask_radius: None,
        }
    }

    /// Whether this host draws `material`, as it did last frame.
    fn draws(&self, material: &NativeMaterial) -> bool {
        self.id == material.id
            && mem::discriminant(&self.style) == mem::discriminant(&material.style)
    }

    /// Places the views for `material`, inside a parent whose origin is
    /// `parent_origin` in the window, in points.
    fn update(&mut self, material: &NativeMaterial, scale: f32, parent_origin: Point<Pixels>) {
        let bounds = material.bounds.map(|value| gpui::px(value.0 / scale));
        let mask = material
            .content_mask
            .bounds
            .map(|value| gpui::px(value.0 / scale));
        self.clip
            .setFrame(rect(Bounds::new(mask.origin - parent_origin, mask.size)));
        self.clip.setAlphaValue(f64::from(material.opacity));
        let shape = CAShapeLayer::new();
        shape.setPath(Some(&gpui_platform_apple::clip_path::rounded(
            material.content_mask,
            mask.origin,
            scale,
        )));
        if let Some(layer) = self.clip.layer() {
            // SAFETY: the shape is a new layer, not an ancestor of the clip's.
            unsafe { layer.setMask(Some(&shape)) };
        }
        let inside = Bounds::new(bounds.origin - mask.origin, bounds.size);
        match self.effect.view() {
            Some(effect) => {
                effect.setFrame(rect(inside));
                self.content
                    .setFrame(rect(Bounds::new(Point::default(), bounds.size)));
            }
            None => self.content.setFrame(rect(inside)),
        }
        match (&self.effect, material.style) {
            (
                Effect::Glass(view),
                MaterialStyle::Glass {
                    clear,
                    tint,
                    corner_radius,
                    interactive,
                },
            ) => {
                view.setStyle(if clear {
                    NSGlassEffectViewStyle::Clear
                } else {
                    NSGlassEffectViewStyle::Regular
                });
                view.setCornerRadius(f64::from(corner_radius));
                let tint = tint.map(|color| {
                    let color = Rgba::from(color);
                    NSColor::colorWithSRGBRed_green_blue_alpha(
                        f64::from(color.r),
                        f64::from(color.g),
                        f64::from(color.b),
                        f64::from(color.a),
                    )
                });
                view.setTintColor(tint.as_deref());
                if view.respondsToSelector(sel!(setEffectIsInteractive:)) {
                    // SAFETY: the selector is checked for before it is sent.
                    unsafe {
                        let _: () = msg_send![&**view, setEffectIsInteractive: interactive];
                    }
                }
            }
            (Effect::Group(view), MaterialStyle::Group { spacing }) => {
                view.setSpacing(f64::from(spacing));
            }
            (
                Effect::Blur(view),
                MaterialStyle::Glass { corner_radius, .. }
                | MaterialStyle::Popover { corner_radius },
            ) if self.mask_radius != Some(corner_radius) => {
                view.setMaskImage(Some(&rounded_mask(corner_radius)));
                self.mask_radius = Some(corner_radius);
            }
            _ => {}
        }
        if let Some((state, _)) = self.content.ivars().borrow_mut().as_mut() {
            *state = material.state.clone();
        }
        self.content.report_appearance();
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.clip.removeFromSuperview();
    }
}

/// A resizable image of a rounded rect, for `NSVisualEffectView`'s mask.
fn rounded_mask(corner_radius: Pixels) -> Retained<NSImage> {
    let radius = f64::from(corner_radius);
    let draw = RcBlock::new(move |rect: NSRect| {
        NSColor::whiteColor().setFill();
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect, radius, radius).fill();
        Bool::YES
    });
    let image = NSImage::imageWithSize_flipped_drawingHandler(
        NSSize::new(radius * 2. + 1., radius * 2. + 1.),
        true,
        &draw,
    );
    image.setCapInsets(NSEdgeInsets {
        top: radius,
        left: radius,
        bottom: radius,
        right: radius,
    });
    image
}

/// A layer of GPUI drawing between materials.
struct Overlay {
    view: Retained<MaterialView>,
    layer: Retained<CAMetalLayer>,
}

/// The views a window's materials and the layers among them are drawn in.
pub(super) struct Materials {
    root: Retained<CompositionRoot>,
    hosts: Vec<Host>,
    overlays: Vec<Overlay>,
    changed: Rc<dyn Fn()>,
}

impl Materials {
    /// Composition views above `gpui_view`, among its siblings. `changed`
    /// asks for a frame when a host's appearance changes.
    pub(super) fn new(
        gpui_view: &NSView,
        window_state: Weak<Mutex<MacWindowState>>,
        changed: Rc<dyn Fn()>,
        mtm: MainThreadMarker,
    ) -> Self {
        let root = CompositionRoot::new(window_state, mtm);
        // SAFETY: the GPUI view is in the window's content view on the main thread.
        if let Some(parent) = unsafe { gpui_view.superview() } {
            parent.addSubview_positioned_relativeTo(
                &root,
                NSWindowOrderingMode::Above,
                Some(gpui_view),
            );
        }
        Self {
            root,
            hosts: Vec::new(),
            overlays: Vec::new(),
            changed,
        }
    }

    /// Draws `scene`, which has materials, across the window's layer and the
    /// composition's, and stacks the native views the plan places there.
    pub(super) fn draw(
        &mut self,
        gpui_view: &NSView,
        renderer: &mut MetalRenderer,
        native_views: &mut NativeViews,
        scene: &Scene,
        scale: f32,
    ) -> Result<()> {
        ensure!(
            scale.is_finite() && scale > 0.,
            "the window's scale factor is invalid"
        );
        ensure!(
            scene
                .backdrop_blurs
                .iter()
                .all(|blur| blur.stands_in.as_bool()),
            "a backdrop blur can't read the layers beneath a material"
        );
        scene.check_native_materials()?;
        let mtm = MainThreadMarker::new().context("materials are composited on the main thread")?;
        let composition = scene.composition();
        let [CompositionNode::Gpu { orders, .. }, rest @ ..] = composition.nodes.as_slice() else {
            anyhow::bail!("a composition starts with the window's own layer");
        };
        let mut placed = Vec::new();
        placed_native_views(rest, scene, &mut placed);
        // Before the composition's views are rearranged, so that none leaves
        // the window on its way.
        native_views.gather(gpui_view, &placed);

        let presents_with_transaction = renderer.presents_with_transaction();
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        renderer.set_presents_with_transaction(true);
        self.root.setFrame(gpui_view.frame());
        self.root.setHidden(false);
        renderer.draw_orders(scene, orders.clone());
        let mut used = Used::default();
        let root = self.root.clone();
        let arranged = self.arrange(
            rest,
            &root,
            Point::default(),
            renderer,
            native_views,
            scene,
            scale,
            mtm,
            &mut used,
        );
        CATransaction::commit();
        renderer.set_presents_with_transaction(presents_with_transaction);
        arranged?;

        self.overlays.truncate(used.overlays);
        let mut index = 0;
        self.hosts.retain(|_| {
            index += 1;
            used.hosts.contains(&(index - 1))
        });
        Ok(())
    }

    /// Hides the composition, for frames without materials. Gather the native
    /// views first.
    pub(super) fn clear(&mut self) {
        self.root.setHidden(true);
        self.hosts.clear();
        self.overlays.clear();
        self.root.setSubviews(&NSArray::new());
    }

    /// Stacks `nodes` as `target`'s subviews, back to front. `origin` is
    /// `target`'s origin in the window, in points.
    #[allow(clippy::too_many_arguments)]
    fn arrange(
        &mut self,
        nodes: &[CompositionNode],
        target: &NSView,
        origin: Point<Pixels>,
        renderer: &mut MetalRenderer,
        native_views: &mut NativeViews,
        scene: &Scene,
        scale: f32,
        mtm: MainThreadMarker,
        used: &mut Used,
    ) -> Result<()> {
        let mut arranged: Vec<Retained<NSView>> = Vec::new();
        for node in nodes {
            match node {
                CompositionNode::Gpu { orders, bounds } => {
                    if bounds.is_empty() {
                        continue;
                    }
                    let index = used.overlays;
                    used.overlays += 1;
                    if self.overlays.len() <= index {
                        let layer = renderer.new_layer();
                        layer.setPresentsWithTransaction(true);
                        let view = MaterialView::new(mtm);
                        view.setLayer(Some(&layer));
                        self.overlays.push(Overlay { view, layer });
                    }
                    let overlay = &self.overlays[index];
                    let far = bounds.bottom_right();
                    let size = NSSize::new(f64::from(far.x.0 / scale), f64::from(far.y.0 / scale));
                    overlay.view.setFrame(NSRect::new(
                        NSPoint::new(-f64::from(origin.x), -f64::from(origin.y)),
                        size,
                    ));
                    overlay.layer.setContentsScale(f64::from(scale));
                    overlay.layer.setDrawableSize(CGSize::new(
                        f64::from(far.x.0).ceil(),
                        f64::from(far.y.0).ceil(),
                    ));
                    renderer.draw_into(scene, &overlay.layer, orders.clone());
                    arranged.push(Retained::into_super(overlay.view.clone()));
                }
                CompositionNode::Material { material, children } => {
                    let material = &scene.native_materials[*material];
                    let index = match self.hosts.iter().position(|host| host.draws(material)) {
                        Some(index) => index,
                        None => {
                            self.hosts
                                .push(Host::new(material, self.changed.clone(), mtm));
                            self.hosts.len() - 1
                        }
                    };
                    used.hosts.push(index);
                    self.hosts[index].update(material, scale, origin);
                    let content = self.hosts[index].content.clone();
                    let clip = self.hosts[index].clip.clone();
                    let content_origin = material
                        .bounds
                        .origin
                        .map(|value| gpui::px(value.0 / scale));
                    self.arrange(
                        &children.nodes,
                        &content,
                        content_origin,
                        renderer,
                        native_views,
                        scene,
                        scale,
                        mtm,
                        used,
                    )?;
                    arranged.push(Retained::into_super(clip));
                }
                CompositionNode::NativeView { native_view } => {
                    let id = scene.native_views[*native_view].id;
                    let Some(container) = native_views.container(id).cloned() else {
                        continue;
                    };
                    // SAFETY: The container is retained, on the main thread.
                    let superview = unsafe { container.superview() };
                    if superview.as_deref() != Some(target) {
                        // The layout places it once it is here; until then it
                        // stays where it was on screen.
                        container.setFrame(
                            target.convertRect_fromView(container.frame(), superview.as_deref()),
                        );
                        native_views.moved(id);
                    }
                    arranged.push(container);
                }
            }
        }
        target.setSubviews(&NSArray::from_retained_slice(&arranged));
        Ok(())
    }
}

/// Collects the native views `nodes` stack.
fn placed_native_views(nodes: &[CompositionNode], scene: &Scene, placed: &mut Vec<NativeViewId>) {
    for node in nodes {
        match node {
            CompositionNode::Gpu { .. } => {}
            CompositionNode::Material { children, .. } => {
                placed_native_views(&children.nodes, scene, placed)
            }
            CompositionNode::NativeView { native_view } => {
                placed.push(scene.native_views[*native_view].id)
            }
        }
    }
}

/// What one frame drew with: how many overlays, and which hosts.
#[derive(Default)]
struct Used {
    overlays: usize,
    hosts: Vec<usize>,
}

fn rect(bounds: Bounds<Pixels>) -> NSRect {
    NSRect::new(
        NSPoint::new(f64::from(bounds.origin.x), f64::from(bounds.origin.y)),
        NSSize::new(f64::from(bounds.size.width), f64::from(bounds.size.height)),
    )
}
