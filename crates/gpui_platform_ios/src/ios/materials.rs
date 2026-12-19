//! Platform materials composited among a window's GPUI drawing on iOS.
//!
//! A frame with materials is stacked by the scene's composition plan, as on
//! macOS: the window's own layer draws what is beneath every material, and
//! above it, in a view of its own, each material is a `UIVisualEffectView`
//! with the GPUI drawing painted inside it in layers above its effect, and the
//! drawing between and after materials goes in layers between them. Every
//! layer of a frame is presented in one Core Animation transaction.
//!
//! Fragment shaders read a target's pixel position as scene coordinates, so a
//! layer's target starts at the window's origin and reaches to the far corner
//! of what it holds.

use anyhow::{Context as _, Result, ensure};
use gpui::{
    Bounds, GlobalElementId, Pixels, Point, Rgba, Scene, WindowAppearance,
    native_material::{CompositionNode, MaterialStyle, NativeMaterial},
};
use gpui_platform_apple::metal_renderer::MetalRenderer;
use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained, runtime::AnyClass};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_quartz_core::{CAMetalLayer, CAShapeLayer, CATransaction};
use objc2_ui_kit::{
    UIBlurEffect, UIBlurEffectStyle, UIColor, UICornerConfiguration, UICornerRadius,
    UIGlassContainerEffect, UIGlassEffect, UIGlassEffectStyle, UITraitEnvironment,
    UIUserInterfaceStyle, UIView, UIVisualEffect, UIVisualEffectView,
};
use std::{mem, rc::Rc};

/// What a material is drawn with, and the parameters it was last given.
#[derive(Clone, Copy, PartialEq)]
enum Effect {
    Glass {
        clear: bool,
        tint: Option<Rgba>,
        interactive: bool,
    },
    Group {
        spacing: f32,
    },
    Blur,
}

impl Effect {
    fn of(style: MaterialStyle) -> Self {
        match style {
            MaterialStyle::Glass {
                clear,
                tint,
                interactive,
                ..
            } if glass_available() => Self::Glass {
                clear,
                tint: tint.map(Rgba::from),
                interactive,
            },
            MaterialStyle::Group { spacing } if glass_available() => Self::Group {
                spacing: f32::from(spacing),
            },
            MaterialStyle::Glass { .. }
            | MaterialStyle::Group { .. }
            | MaterialStyle::Popover { .. } => Self::Blur,
        }
    }

    fn make(self, mtm: MainThreadMarker) -> Retained<UIVisualEffect> {
        match self {
            Self::Glass {
                clear,
                tint,
                interactive,
            } => {
                let effect = UIGlassEffect::effectWithStyle(
                    if clear {
                        UIGlassEffectStyle::Clear
                    } else {
                        UIGlassEffectStyle::Regular
                    },
                    mtm,
                );
                effect.setInteractive(interactive);
                let tint = tint.map(|color| {
                    UIColor::colorWithRed_green_blue_alpha(
                        f64::from(color.r),
                        f64::from(color.g),
                        f64::from(color.b),
                        f64::from(color.a),
                    )
                });
                effect.setTintColor(tint.as_deref());
                Retained::into_super(effect)
            }
            Self::Group { spacing } => {
                let effect = UIGlassContainerEffect::new(mtm);
                effect.setSpacing(f64::from(spacing));
                Retained::into_super(effect)
            }
            Self::Blur => Retained::into_super(UIBlurEffect::effectWithStyle(
                UIBlurEffectStyle::SystemMaterial,
                mtm,
            )),
        }
    }
}

/// Liquid Glass exists from iOS 26.
fn glass_available() -> bool {
    AnyClass::get(c"UIGlassEffect").is_some()
}

/// A view that lays out nothing and takes no touches: the GPUI view beneath
/// the composition receives them all.
fn plain_view(mtm: MainThreadMarker) -> Retained<UIView> {
    let view = UIView::new(mtm);
    view.setUserInteractionEnabled(false);
    view.setAutoresizesSubviews(false);
    view
}

/// The views one material is drawn by: a clip to its content mask and its
/// effect view, whose content view holds what is painted inside it.
struct Host {
    id: GlobalElementId,
    style: MaterialStyle,
    clip: Retained<UIView>,
    view: Retained<UIVisualEffectView>,
    effect: Effect,
}

impl Host {
    fn new(material: &NativeMaterial, mtm: MainThreadMarker) -> Self {
        let clip = plain_view(mtm);
        clip.setClipsToBounds(true);
        let effect = Effect::of(material.style);
        let view = UIVisualEffectView::initWithEffect(
            UIVisualEffectView::alloc(mtm),
            Some(&effect.make(mtm)),
        );
        view.setUserInteractionEnabled(false);
        view.contentView().setUserInteractionEnabled(false);
        clip.addSubview(&view);
        Self {
            id: material.id.clone(),
            style: material.style,
            clip,
            view,
            effect,
        }
    }

    /// Whether this host draws `material`, as it did last frame.
    fn draws(&self, material: &NativeMaterial) -> bool {
        self.id == material.id
            && mem::discriminant(&self.style) == mem::discriminant(&material.style)
    }

    /// Places the views for `material`, inside a parent whose origin is
    /// `parent_origin` in the window, in points.
    fn update(
        &mut self,
        material: &NativeMaterial,
        scale: f32,
        parent_origin: Point<Pixels>,
        changed: &Rc<dyn Fn()>,
        mtm: MainThreadMarker,
    ) {
        let bounds = material.bounds.map(|value| gpui::px(value.0 / scale));
        let mask = material
            .content_mask
            .bounds
            .map(|value| gpui::px(value.0 / scale));
        self.clip
            .setFrame(rect(Bounds::new(mask.origin - parent_origin, mask.size)));
        self.clip.setAlpha(f64::from(material.opacity));
        let shape = CAShapeLayer::new();
        shape.setPath(Some(&gpui_platform_apple::clip_path::rounded(
            material.content_mask,
            mask.origin,
            scale,
        )));
        // SAFETY: the shape is a new layer, not an ancestor of the clip's.
        unsafe { self.clip.layer().setMask(Some(&shape)) };

        self.view
            .setFrame(rect(Bounds::new(bounds.origin - mask.origin, bounds.size)));
        let effect = Effect::of(material.style);
        if effect != self.effect {
            self.view.setEffect(Some(&effect.make(mtm)));
            self.effect = effect;
        }
        let radius = match material.style {
            MaterialStyle::Glass { corner_radius, .. }
            | MaterialStyle::Popover { corner_radius } => f64::from(corner_radius),
            MaterialStyle::Group { .. } => 0.,
        };
        self.view
            .setCornerConfiguration(&UICornerConfiguration::configurationWithRadius(
                &UICornerRadius::fixedRadius(radius),
            ));
        if matches!(effect, Effect::Blur) {
            self.view.layer().setCornerRadius(radius);
            self.view.setClipsToBounds(true);
        }

        // What is drawn on the material follows the appearance UIKit gives
        // the effect's content.
        // SAFETY: a trait collection UIKit hands out is read on the main thread.
        let style = unsafe {
            self.view
                .contentView()
                .traitCollection()
                .userInterfaceStyle()
        };
        let appearance = match style {
            UIUserInterfaceStyle::Dark => WindowAppearance::Dark,
            _ => WindowAppearance::Light,
        };
        if material.state.set_appearance(appearance) {
            changed();
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.clip.removeFromSuperview();
    }
}

/// A layer of GPUI drawing between materials.
struct Overlay {
    view: Retained<UIView>,
    layer: Retained<CAMetalLayer>,
}

/// The views a window's materials and the layers among them are drawn in.
pub(crate) struct Materials {
    root: Retained<UIView>,
    hosts: Vec<Host>,
    overlays: Vec<Overlay>,
    changed: Rc<dyn Fn()>,
}

impl Materials {
    /// Composition views above what `gpui_view`'s layer draws. `changed` asks
    /// for a frame when a host's appearance changes.
    pub(crate) fn new(gpui_view: &UIView, changed: Rc<dyn Fn()>, mtm: MainThreadMarker) -> Self {
        let root = plain_view(mtm);
        gpui_view.addSubview(&root);
        Self {
            root,
            hosts: Vec::new(),
            overlays: Vec::new(),
            changed,
        }
    }

    /// Draws `scene`, which has materials, across the window's layer and the
    /// composition's.
    pub(crate) fn draw(
        &mut self,
        gpui_view: &UIView,
        renderer: &mut MetalRenderer,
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

        let presents_with_transaction = renderer.presents_with_transaction();
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        renderer.set_presents_with_transaction(true);
        self.root.setFrame(gpui_view.bounds());
        self.root.setHidden(false);
        renderer.draw_orders(scene, orders.clone());
        let mut used = Used::default();
        let root = self.root.clone();
        let arranged = self.arrange(
            rest,
            &root,
            Point::default(),
            renderer,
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

    /// Hides the composition, for frames without materials.
    pub(crate) fn clear(&mut self) {
        self.root.setHidden(true);
        self.hosts.clear();
        for overlay in self.overlays.drain(..) {
            overlay.view.removeFromSuperview();
        }
    }

    /// Stacks `nodes` as `target`'s subviews, back to front. `origin` is
    /// `target`'s origin in the window, in points.
    #[allow(clippy::too_many_arguments)]
    fn arrange(
        &mut self,
        nodes: &[CompositionNode],
        target: &UIView,
        origin: Point<Pixels>,
        renderer: &mut MetalRenderer,
        scene: &Scene,
        scale: f32,
        mtm: MainThreadMarker,
        used: &mut Used,
    ) -> Result<()> {
        let mut arranged: Vec<Retained<UIView>> = Vec::new();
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
                        let view = plain_view(mtm);
                        view.layer().addSublayer(&layer);
                        self.overlays.push(Overlay { view, layer });
                    }
                    let overlay = &self.overlays[index];
                    let far = bounds.bottom_right();
                    let size = CGSize::new(f64::from(far.x.0 / scale), f64::from(far.y.0 / scale));
                    overlay.view.setFrame(CGRect::new(
                        CGPoint::new(-f64::from(origin.x), -f64::from(origin.y)),
                        size,
                    ));
                    overlay
                        .layer
                        .setFrame(CGRect::new(CGPoint::new(0., 0.), size));
                    overlay.layer.setContentsScale(f64::from(scale));
                    overlay.layer.setDrawableSize(CGSize::new(
                        f64::from(far.x.0).ceil(),
                        f64::from(far.y.0).ceil(),
                    ));
                    renderer.draw_into(scene, &overlay.layer, orders.clone());
                    arranged.push(overlay.view.clone());
                }
                CompositionNode::Material { material, children } => {
                    let material = &scene.native_materials[*material];
                    let index = match self.hosts.iter().position(|host| host.draws(material)) {
                        Some(index) => index,
                        None => {
                            self.hosts.push(Host::new(material, mtm));
                            self.hosts.len() - 1
                        }
                    };
                    used.hosts.push(index);
                    let changed = self.changed.clone();
                    self.hosts[index].update(material, scale, origin, &changed, mtm);
                    let content = self.hosts[index].view.contentView();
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
                        scene,
                        scale,
                        mtm,
                        used,
                    )?;
                    arranged.push(clip);
                }
                // iOS attaches no native views.
                CompositionNode::NativeView { .. } => {}
            }
        }
        for view in target.subviews() {
            if !arranged.contains(&view) {
                view.removeFromSuperview();
            }
        }
        for view in &arranged {
            target.addSubview(view);
        }
        Ok(())
    }
}

/// What one frame drew with: how many overlays, and which hosts.
#[derive(Default)]
struct Used {
    overlays: usize,
    hosts: Vec<usize>,
}

fn rect(bounds: Bounds<Pixels>) -> CGRect {
    CGRect::new(
        CGPoint::new(f64::from(bounds.origin.x), f64::from(bounds.origin.y)),
        CGSize::new(f64::from(bounds.size.width), f64::from(bounds.size.height)),
    )
}
