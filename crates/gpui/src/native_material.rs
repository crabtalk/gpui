//! Platform materials, such as glass and blur, hosted beneath what a window
//! paints inside them, and the plan that stacks them among GPUI's drawing.

use crate::{
    Bounds, ContentMask, DrawOrder, GlobalElementId, Hsla, Pixels, ScaledPixels, WindowAppearance,
};
use std::{cell::Cell, ops::Range, rc::Rc};

/// What a window's platform can host among its GPUI drawing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NativeSurfaces {
    /// Whether [`crate::Window::paint_native_material`] is composited.
    pub materials: bool,
}

/// The platform material to host. The platform owns its optical treatment
/// and its accessibility adjustments.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MaterialStyle {
    /// A popover's or menu's material.
    Popover {
        /// The material's corner radius.
        corner_radius: Pixels,
    },
    /// Glass, such as macOS 26's.
    Glass {
        /// The clear variant rather than the regular one.
        clear: bool,
        /// A tint over the glass.
        tint: Option<Hsla>,
        /// The glass's corner radius.
        corner_radius: Pixels,
        /// Whether the glass responds to the pointer.
        interactive: bool,
    },
    /// A group that merges the glass painted inside it.
    Group {
        /// How near two glasses come before they merge.
        spacing: Pixels,
    },
}

/// What a material's host reports back, kept by the element across frames.
#[derive(Clone, Debug, Default)]
pub struct MaterialState {
    pub(crate) appearance: Rc<Cell<Option<WindowAppearance>>>,
}

impl MaterialState {
    /// The appearance the host last gave what is painted inside it.
    pub fn appearance(&self) -> Option<WindowAppearance> {
        self.appearance.get()
    }

    /// Records the appearance the host gives what is painted inside it.
    /// `true` means it changed.
    pub fn set_appearance(&self, appearance: WindowAppearance) -> bool {
        self.appearance.replace(Some(appearance)) != Some(appearance)
    }
}

/// A material in a scene. What is painted inside it is drawn at the orders
/// strictly between `order` and `end_order`.
#[derive(Clone, Debug)]
pub struct NativeMaterial {
    /// The element that painted it, the same across frames.
    pub id: GlobalElementId,
    /// What its host reports back.
    pub state: MaterialState,
    /// The material.
    pub style: MaterialStyle,
    /// Where it is, in scene coordinates.
    pub bounds: Bounds<ScaledPixels>,
    /// The clip applied to it.
    pub content_mask: ContentMask<ScaledPixels>,
    /// The element tree's opacity here, for the host to apply. What is painted
    /// inside is painted at full opacity.
    pub opacity: f32,
    /// Where it starts among the scene's draw orders.
    pub order: DrawOrder,
    /// Where it ends.
    pub end_order: DrawOrder,
    /// The material it was painted inside, as an index into the scene's.
    pub parent: Option<usize>,
}

/// How a platform stacks a frame: GPUI's drawing in order ranges, with the
/// materials between them. See [`crate::Scene::composition`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Composition {
    /// Back to front.
    pub nodes: Vec<CompositionNode>,
}

/// One part of a [`Composition`].
#[derive(Clone, Debug, PartialEq)]
pub enum CompositionNode {
    /// GPUI's drawing of the orders in `orders`, which covers `bounds`.
    Gpu {
        /// The draw orders this part holds.
        orders: Range<DrawOrder>,
        /// Where its primitives draw, clipped; empty where it draws nothing.
        bounds: Bounds<ScaledPixels>,
    },
    /// A material, with the stacking of what was painted inside it.
    Material {
        /// The material, as an index into the scene's.
        material: usize,
        /// What it hosts, back to front.
        children: Composition,
    },
    /// A native view, stacked where it was painted. A native view painted
    /// before the first material outside any other is in the first node
    /// instead, shown through an opening in the window's own layer.
    NativeView {
        /// The view, as an index into the scene's `native_views`.
        native_view: usize,
    },
}
