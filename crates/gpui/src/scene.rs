// todo("windows"): remove
#![cfg_attr(windows, allow(dead_code))]

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    AtlasTextureId, AtlasTile, Background, Bounds, ContentMask, Corners, Edges, HitboxId, Hsla,
    NativeViewId, Path, PathTiles, Pixels, Point, Radians, ScaledPixels, Size, TimedTransformation,
    bounds_tree::BoundsTree,
    native_material::{Composition, CompositionNode, NativeMaterial},
};
use smallvec::SmallVec;
use std::{
    collections::VecDeque, fmt::Debug, iter::Peekable, ops::Range, rc::Rc, slice, time::Duration,
};

#[expect(missing_docs)]
pub type DrawOrder = u32;

/// A boolean stored as a `u32` so that GPU-facing structs contain no
/// compiler-inserted padding bytes, which would be undefined behavior to
/// reinterpret as `&[u8]` when writing instance buffers. Guaranteed to be
/// `0` or `1` by construction; shaders read it as a `u32`/`uint`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
#[repr(transparent)]
pub struct PaddedBool32(u32);

impl From<bool> for PaddedBool32 {
    fn from(value: bool) -> Self {
        PaddedBool32(value as u32)
    }
}

impl PaddedBool32 {
    /// The wrapped boolean.
    pub fn as_bool(self) -> bool {
        self.0 != 0
    }
}

struct Layer {
    /// Index of the layer's `StartLayer` in the scene's paint operations.
    start: usize,
    primitives: SmallVec<[Range<usize>; 1]>,
    bounds: Bounds<ScaledPixels>,
    max_kind: PrimitiveKind,
    max_shared_kind: PrimitiveKind,
    /// Whether a native view or a backdrop blur was painted in the layer,
    /// which then can't be drawn as one: what was painted after either has to
    /// cover it.
    has_barrier: bool,
}

#[derive(Default)]
#[expect(missing_docs)]
pub struct Scene {
    pub(crate) paint_operations: Vec<PaintOperation>,
    primitive_bounds: BoundsTree,
    layer_stack: Vec<usize>,
    layers: VecDeque<Layer>,
    pub shadows: Vec<Shadow>,
    pub quads: Vec<Quad>,
    pub paths: Vec<PaintedPath>,
    pub underlines: Vec<Underline>,
    pub monochrome_sprites: Vec<MonochromeSprite>,
    pub subpixel_sprites: Vec<SubpixelSprite>,
    pub polychrome_sprites: Vec<PolychromeSprite>,
    pub surfaces: Vec<PaintSurface>,
    pub native_views: Vec<PaintNativeView>,
    /// Regions the renderer snapshots and paints back through glass, in draw
    /// order. Only the Metal renderer draws them.
    pub backdrop_blurs: Vec<BackdropBlur>,
    /// The materials painted, in the order they were begun.
    pub native_materials: Vec<NativeMaterial>,
    /// The materials begun and not yet ended, innermost last.
    material_stack: Vec<usize>,
    animations: Vec<SpriteAnimation>,
    #[cfg(any(test, feature = "test-support"))]
    quad_sources: Vec<(usize, Quad)>,
    #[cfg(any(test, feature = "test-support"))]
    quad_orders: Vec<DrawOrder>,
}

#[expect(missing_docs)]
impl Scene {
    pub fn clear(&mut self) {
        self.paint_operations.clear();
        self.primitive_bounds.clear();
        self.layer_stack.clear();
        self.layers.clear();
        self.paths.clear();
        self.shadows.clear();
        self.quads.clear();
        self.underlines.clear();
        self.monochrome_sprites.clear();
        self.subpixel_sprites.clear();
        self.polychrome_sprites.clear();
        self.surfaces.clear();
        self.native_views.clear();
        self.backdrop_blurs.clear();
        self.native_materials.clear();
        self.material_stack.clear();
        self.animations.clear();
        #[cfg(any(test, feature = "test-support"))]
        {
            self.quad_sources.clear();
            self.quad_orders.clear();
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn record_quad(&mut self, quad: Quad, first_piece: usize) {
        if self.len() > first_piece {
            self.quad_sources.push((first_piece, quad));
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn painted_quads(&self) -> Vec<Quad> {
        self.quad_sources
            .iter()
            .map(|&(first_piece, quad)| Quad {
                order: self.quad_orders[first_piece],
                ..quad
            })
            .collect()
    }

    /// Inserts a sprite that [`Self::advance_animations`] keeps moving. The
    /// sprite's color is taken as its color before the animation's alpha.
    pub(crate) fn insert_animated_sprite(
        &mut self,
        mut sprite: MonochromeSprite,
        mut animation: SpriteAnimation,
    ) {
        sprite.animation = SpriteAnimationId(self.animations.len() as u32);
        animation.base_color = sprite.color;
        if self.try_insert_primitive(sprite.into()) {
            self.animations.push(animation);
        }
    }

    /// How long the window may wait between presents of this scene while only
    /// its animations need a frame: `None` when nothing in it animates, and
    /// zero when an animation wants every frame.
    pub(crate) fn animation_frame_interval(&self) -> Option<Duration> {
        self.animations
            .iter()
            .map(|animation| {
                animation
                    .transformation
                    .min_frame_interval()
                    .unwrap_or_default()
            })
            .min()
    }

    /// Moves every animated sprite to its pose at `elapsed` time on the app's
    /// synced animation clock, without the scene being rebuilt.
    pub(crate) fn advance_animations(&mut self, elapsed: Duration) {
        for animation in &self.animations {
            let Some(sprite) = self.monochrome_sprites.get_mut(animation.sprite_index) else {
                continue;
            };
            let pose = animation.transformation.at(elapsed);
            sprite.transformation = pose.into_matrix(animation.center, animation.scale_factor);
            sprite.color = animation.base_color.opacity(pose.alpha_factor());
        }
    }

    pub fn len(&self) -> usize {
        self.paint_operations.len()
    }

    pub fn push_layer(&mut self) {
        self.layer_stack.push(self.layers.len());
        self.layers.push_back(Layer {
            start: self.paint_operations.len(),
            primitives: SmallVec::new(),
            bounds: Bounds::default(),
            max_kind: PrimitiveKind::Shadow,
            max_shared_kind: PrimitiveKind::MaterialBoundary,
            has_barrier: false,
        });
        self.paint_operations.push(PaintOperation::StartLayer(None));
    }

    pub fn pop_layer(&mut self) {
        let layer = self.layer_stack.pop().map(|index| &self.layers[index]);
        // A layer whose primitives fill everything after its start has no
        // nested layers, so replaying it can insert them all with these bounds.
        if let Some(layer) = layer
            && !layer.has_barrier
            && layer.primitives.as_slice() == [layer.start + 1..self.paint_operations.len()]
        {
            self.paint_operations[layer.start] = PaintOperation::StartLayer(Some(LayerBounds {
                bounds: layer.bounds,
                max_kind: layer.max_kind,
                max_shared_kind: layer.max_shared_kind,
            }));
        }
        if self.layer_stack.is_empty() {
            let paint_operations = std::mem::take(&mut self.paint_operations);
            while let Some(layer) = self.layers.pop_front() {
                self.insert_layer(layer, &paint_operations);
            }
            self.paint_operations = paint_operations;
        }
        self.paint_operations.push(PaintOperation::EndLayer);
    }

    fn insert_layer(&mut self, layer: Layer, paint_operations: &[PaintOperation]) {
        if layer.primitives.is_empty() {
            return;
        }
        if layer.has_barrier {
            self.insert_layer_around_barriers(layer, paint_operations);
            return;
        }
        let order =
            self.primitive_bounds
                .insert(layer.bounds, layer.max_kind, layer.max_shared_kind);
        for index in layer.primitives.into_iter().flatten() {
            if let PaintOperation::Primitive(primitive) = &paint_operations[index] {
                self.push_primitive(primitive, order, index);
            }
        }
    }

    /// Inserts a layer that a native view or a backdrop blur was painted in.
    ///
    /// A layer's primitives share one place in the drawing order, where they
    /// are drawn by kind and not in the order they were painted. A native
    /// view erases what is drawn before it and a blur reads it, so the layer
    /// is inserted in parts: what was painted before each, the view or blur,
    /// and what was painted after.
    fn insert_layer_around_barriers(&mut self, layer: Layer, paint_operations: &[PaintOperation]) {
        let mut part = Vec::new();
        for index in layer.primitives.into_iter().flatten() {
            let PaintOperation::Primitive(primitive) = &paint_operations[index] else {
                continue;
            };
            if primitive.kind().is_barrier() {
                self.insert_layer_part(&part);
                part.clear();
                self.insert_layer_part(&[(index, primitive)]);
            } else {
                part.push((index, primitive));
            }
        }
        self.insert_layer_part(&part);
    }

    fn insert_layer_part(&mut self, primitives: &[(usize, &Primitive)]) {
        let Some((_, first)) = primitives.first() else {
            return;
        };
        let mut bounds = first.clipped_bounds();
        let mut max_kind = PrimitiveKind::Shadow;
        if let [(index, primitive @ Primitive::MaterialBoundary(_))] = primitives {
            let order = self
                .primitive_bounds
                .insert_above(primitive.clipped_bounds(), PrimitiveKind::MaterialBoundary);
            self.push_primitive(primitive, order, *index);
            return;
        }
        let mut max_shared_kind = PrimitiveKind::MaterialBoundary;
        for (_, primitive) in primitives {
            let kind = primitive.kind();
            bounds = bounds.join(&primitive.clipped_bounds());
            max_kind = max_kind.max(kind);
            max_shared_kind = max_shared_kind.min(kind.max_shared_kind());
        }
        let order = self
            .primitive_bounds
            .insert(bounds, max_kind, max_shared_kind);
        for &(index, primitive) in primitives {
            self.push_primitive(primitive, order, index);
        }
    }

    pub fn insert_primitive(&mut self, primitive: impl Into<Primitive>) {
        self.try_insert_primitive(primitive.into());
    }

    /// Returns whether the primitive was kept, rather than clipped away.
    fn try_insert_primitive(&mut self, primitive: Primitive) -> bool {
        let clipped_bounds = primitive.clipped_bounds();
        if clipped_bounds.is_empty() {
            return false;
        }

        let kind = primitive.kind();
        if let Some(&layer) = self.layer_stack.last() {
            let layer = &mut self.layers[layer];
            layer.bounds = layer.bounds.join(&clipped_bounds);
            layer.max_kind = layer.max_kind.max(kind);
            layer.max_shared_kind = layer.max_shared_kind.min(kind.max_shared_kind());
            layer.has_barrier |= kind.is_barrier();
            let index = self.paint_operations.len();
            match layer.primitives.last_mut() {
                Some(range) if range.end == index => range.end += 1,
                _ => layer.primitives.push(index..index + 1),
            }
        } else {
            let order = if kind == PrimitiveKind::MaterialBoundary {
                self.primitive_bounds.insert_above(clipped_bounds, kind)
            } else {
                self.primitive_bounds
                    .insert(clipped_bounds, kind, kind.max_shared_kind())
            };
            self.push_primitive(&primitive, order, self.len());
        }
        self.paint_operations
            .push(PaintOperation::Primitive(primitive));
        true
    }

    #[inline]
    fn push_primitive(&mut self, primitive: &Primitive, order: DrawOrder, _index: usize) {
        match primitive {
            Primitive::Shadow(shadow) => self.shadows.push(Shadow { order, ..*shadow }),
            Primitive::Quad(quad) => {
                self.quads.push(Quad { order, ..*quad });
                #[cfg(any(test, feature = "test-support"))]
                {
                    if self.quad_orders.len() <= _index {
                        self.quad_orders.resize(_index + 1, 0);
                    }
                    self.quad_orders[_index] = order;
                }
            }
            Primitive::Path(path) => {
                let mut path = path.clone();
                path.order = order;
                self.paths.push(path);
            }
            Primitive::Underline(underline) => self.underlines.push(Underline {
                order,
                ..*underline
            }),
            Primitive::MonochromeSprite(sprite) => self
                .monochrome_sprites
                .push(MonochromeSprite { order, ..*sprite }),
            Primitive::SubpixelSprite(sprite) => self
                .subpixel_sprites
                .push(SubpixelSprite { order, ..*sprite }),
            Primitive::PolychromeSprite(sprite) => self
                .polychrome_sprites
                .push(PolychromeSprite { order, ..*sprite }),
            Primitive::Surface(surface) => {
                let mut surface = surface.clone();
                surface.order = order;
                self.surfaces.push(surface);
            }
            Primitive::NativeView(native_view) => self.native_views.push(PaintNativeView {
                order,
                ..*native_view
            }),
            Primitive::BackdropBlur(blur) => {
                self.backdrop_blurs.push(BackdropBlur { order, ..*blur })
            }
            Primitive::MaterialBoundary(boundary) => {
                let material = &mut self.native_materials[boundary.material];
                if boundary.end {
                    material.end_order = order;
                } else {
                    material.order = order;
                }
            }
        }
    }

    /// Starts a material: what is painted until [`Self::end_native_material`]
    /// is painted inside it. Its orders are assigned once its layers are
    /// inserted.
    pub fn begin_native_material(&mut self, mut material: NativeMaterial) {
        material.parent = self.material_stack.last().copied();
        let index = self.native_materials.len();
        self.native_materials.push(material);
        self.material_stack.push(index);
        self.insert_primitive(MaterialBoundary {
            material: index,
            end: false,
        });
    }

    /// Ends the material begun last.
    pub fn end_native_material(&mut self) {
        let index = self
            .material_stack
            .pop()
            .expect("a material ended that wasn't begun");
        self.insert_primitive(MaterialBoundary {
            material: index,
            end: true,
        });
    }

    /// Why a platform can't composite this scene's materials: an id painted
    /// twice, or a material left open.
    pub fn check_native_materials(&self) -> anyhow::Result<()> {
        anyhow::ensure!(self.material_stack.is_empty(), "a material was left open");
        for (index, material) in self.native_materials.iter().enumerate() {
            anyhow::ensure!(
                !self.native_materials[..index]
                    .iter()
                    .any(|other| other.id == material.id),
                "a material id was painted twice in one scene"
            );
        }
        Ok(())
    }

    /// How a platform stacks this frame. The first node is always the GPUI
    /// drawing beneath every material, which the window draws into its own
    /// layer; after it come the materials painted outside any other, each with
    /// what is painted inside it, the native views painted after the first of
    /// them, and the GPUI drawing between and after them. A scene without
    /// materials is that first node alone, holding every order.
    /// Call after [`Self::finish`].
    pub fn composition(&self) -> Composition {
        let mut composition = self.compose(None);
        if !matches!(composition.nodes.first(), Some(CompositionNode::Gpu { .. })) {
            composition.nodes.insert(
                0,
                CompositionNode::Gpu {
                    orders: 0..0,
                    bounds: Bounds::default(),
                },
            );
        }
        composition
    }

    fn compose(&self, scope: Option<usize>) -> Composition {
        let (mut start, end) = match scope {
            Some(index) => {
                let material = &self.native_materials[index];
                (material.order + 1, material.end_order)
            }
            None => (0, DrawOrder::MAX),
        };
        let mut children: Vec<usize> = (0..self.native_materials.len())
            .filter(|&index| self.native_materials[index].parent == scope)
            .collect();
        children.sort_by_key(|&index| self.native_materials[index].order);
        // Native views in the window's own layer stay in it.
        let first_split = match scope {
            Some(_) => start,
            None => children
                .first()
                .map_or(DrawOrder::MAX, |&index| self.native_materials[index].order),
        };
        let inside_child = |order: DrawOrder| {
            children.iter().any(|&index| {
                let material = &self.native_materials[index];
                material.order < order && order < material.end_order
            })
        };
        let mut splits: Vec<(DrawOrder, CompositionNode)> = children
            .iter()
            .map(|&index| {
                (
                    self.native_materials[index].order,
                    CompositionNode::Material {
                        material: index,
                        children: self.compose(Some(index)),
                    },
                )
            })
            .chain(
                self.native_views
                    .iter()
                    .enumerate()
                    .filter(|(_, native_view)| {
                        native_view.order >= first_split
                            && native_view.order < end
                            && !inside_child(native_view.order)
                    })
                    .map(|(native_view, painted)| {
                        (painted.order, CompositionNode::NativeView { native_view })
                    }),
            )
            .collect();
        splits.sort_by_key(|(order, _)| *order);
        let mut nodes = Vec::new();
        for (order, node) in splits {
            // A native view shares its order with what is under it and with
            // what does not overlap it, all of which is drawn beneath it.
            let (below, next) = match &node {
                CompositionNode::Material { material, .. } => {
                    (order, self.native_materials[*material].end_order + 1)
                }
                CompositionNode::Gpu { .. } | CompositionNode::NativeView { .. } => {
                    (order + 1, order + 1)
                }
            };
            self.push_gpu(&mut nodes, start..below.max(start), scope.is_none());
            start = start.max(next);
            nodes.push(node);
        }
        self.push_gpu(&mut nodes, start..end, scope.is_none());
        Composition { nodes }
    }

    /// Pushes the GPUI drawing of `orders`, if it draws anything or is the
    /// root's first node.
    fn push_gpu(&self, nodes: &mut Vec<CompositionNode>, orders: Range<DrawOrder>, root: bool) {
        let bounds = self.bounds_in(orders.clone());
        if bounds.is_some() || root && nodes.is_empty() {
            nodes.push(CompositionNode::Gpu {
                orders,
                bounds: bounds.unwrap_or_default(),
            });
        }
    }

    /// Where the primitives drawn at `orders` draw, clipped, or `None` where
    /// none does.
    fn bounds_in(&self, orders: Range<DrawOrder>) -> Option<Bounds<ScaledPixels>> {
        let mut bounds: Option<Bounds<ScaledPixels>> = None;
        let mut add = |drawn: Bounds<ScaledPixels>, mask: &ContentMask<ScaledPixels>| {
            let clipped = drawn.intersect(&mask.bounds);
            if !clipped.is_empty() {
                bounds = Some(bounds.map_or(clipped, |bounds| bounds.join(&clipped)));
            }
        };
        for item in within(&self.shadows, &orders, |item| item.order) {
            add(item.bounds, &item.content_mask);
        }
        for item in within(&self.quads, &orders, |item| item.order) {
            add(item.bounds, &item.content_mask);
        }
        for item in within(&self.paths, &orders, |item| item.order) {
            add(item.bounds, &item.paint.content_mask);
        }
        for item in within(&self.underlines, &orders, |item| item.order) {
            add(item.bounds, &item.content_mask);
        }
        for item in within(&self.monochrome_sprites, &orders, |item| item.order) {
            add(
                item.transformation.transform_bounds(item.bounds),
                &item.content_mask,
            );
        }
        for item in within(&self.subpixel_sprites, &orders, |item| item.order) {
            add(
                item.transformation.transform_bounds(item.bounds),
                &item.content_mask,
            );
        }
        for item in within(&self.polychrome_sprites, &orders, |item| item.order) {
            add(item.bounds, &item.content_mask);
        }
        for item in within(&self.surfaces, &orders, |item| item.order) {
            add(item.bounds, &item.content_mask);
        }
        for item in within(&self.native_views, &orders, |item| item.order) {
            add(item.bounds, &item.content_mask);
        }
        for item in within(&self.backdrop_blurs, &orders, |item| item.order) {
            add(item.bounds, &item.content_mask);
        }
        bounds
    }

    pub fn replay(&mut self, range: Range<usize>, prev_scene: &Scene) {
        self.replay_translated(range, prev_scene, Point::default());
    }

    /// Whether every operation in `range` can be replayed somewhere else by
    /// [`Self::replay_translated`].
    pub(crate) fn can_translate(&self, range: Range<usize>) -> bool {
        self.paint_operations[range]
            .iter()
            .all(|operation| match operation {
                PaintOperation::Primitive(primitive) => match primitive {
                    Primitive::Quad(_)
                    | Primitive::Underline(_)
                    | Primitive::PolychromeSprite(_) => true,
                    Primitive::MonochromeSprite(sprite) => {
                        sprite.transformation == TransformationMatrix::unit()
                            && self.animations.get(sprite.animation.0 as usize).is_none()
                    }
                    Primitive::SubpixelSprite(sprite) => {
                        sprite.transformation == TransformationMatrix::unit()
                    }
                    Primitive::Shadow(_)
                    | Primitive::Path(_)
                    | Primitive::Surface(_)
                    | Primitive::NativeView(_)
                    | Primitive::BackdropBlur(_)
                    | Primitive::MaterialBoundary(_) => false,
                },
                PaintOperation::StartLayer(_) | PaintOperation::EndLayer => true,
            })
    }

    /// Replays `range` of `prev_scene` moved by `offset`. A nonzero `offset`
    /// requires [`Self::can_translate`] of the range.
    pub(crate) fn replay_translated(
        &mut self,
        range: Range<usize>,
        prev_scene: &Scene,
        offset: Point<ScaledPixels>,
    ) {
        #[cfg(any(test, feature = "test-support"))]
        {
            let start = prev_scene
                .quad_sources
                .partition_point(|(index, _)| *index < range.start);
            let end = prev_scene
                .quad_sources
                .partition_point(|(index, _)| *index < range.end);
            let scene_start = self.len();
            self.quad_sources
                .extend(
                    prev_scene.quad_sources[start..end]
                        .iter()
                        .map(|&(index, mut quad)| {
                            quad.bounds.origin += offset;
                            quad.content_mask.translate(offset);
                            (scene_start + index - range.start, quad)
                        }),
                );
        }
        let moved;
        let mut operations = &prev_scene.paint_operations[range];
        if offset != Point::default() {
            moved = operations
                .iter()
                .map(|operation| operation.translated(offset))
                .collect::<Vec<_>>();
            operations = &moved;
        }
        self.paint_operations.reserve(operations.len());
        while let [operation, rest @ ..] = operations {
            match operation {
                PaintOperation::Primitive(primitive) => {
                    // Animation ids index the scene they were inserted into.
                    if let Primitive::MonochromeSprite(sprite) = primitive
                        && let Some(animation) =
                            prev_scene.animations.get(sprite.animation.0 as usize)
                    {
                        self.insert_animated_sprite(*sprite, *animation);
                    } else if let Primitive::MaterialBoundary(boundary) = primitive {
                        // Material indices index the scene they were painted in.
                        if boundary.end {
                            self.end_native_material();
                        } else {
                            self.begin_native_material(
                                prev_scene.native_materials[boundary.material].clone(),
                            );
                        }
                    } else {
                        self.insert_primitive(primitive.clone());
                    }
                    operations = rest;
                }
                PaintOperation::StartLayer(_) => {
                    match self.try_replay_flat_layer(operations, &prev_scene.animations) {
                        Some(consumed) => operations = &operations[consumed..],
                        None => {
                            self.push_layer();
                            operations = rest;
                        }
                    }
                }
                PaintOperation::EndLayer => {
                    self.pop_layer();
                    operations = rest;
                }
            }
        }
    }

    /// Replays a layer without nested layers in one insertion when it is at
    /// the top level, returning how many operations it consumed.
    ///
    /// `operations` starts at the layer's `StartLayer`.
    fn try_replay_flat_layer(
        &mut self,
        operations: &[PaintOperation],
        prev_animations: &[SpriteAnimation],
    ) -> Option<usize> {
        if !self.layer_stack.is_empty() {
            return None;
        }
        let [PaintOperation::StartLayer(Some(layer_bounds)), body @ ..] = operations else {
            return None;
        };
        // Animated sprites have to be registered with this scene.
        let is_animated = |primitive: &Primitive| {
            matches!(primitive, Primitive::MonochromeSprite(sprite)
                if prev_animations.get(sprite.animation.0 as usize).is_some())
        };
        let end = body.iter().position(|operation| {
            !matches!(operation, PaintOperation::Primitive(primitive) if !is_animated(primitive))
        })?;
        let (primitives, [PaintOperation::EndLayer, ..]) = body.split_at(end) else {
            return None;
        };
        if !primitives.is_empty() {
            let order = self.primitive_bounds.insert(
                layer_bounds.bounds,
                layer_bounds.max_kind,
                layer_bounds.max_shared_kind,
            );
            let start = self.len() + 1;
            for (offset, operation) in primitives.iter().enumerate() {
                if let PaintOperation::Primitive(primitive) = operation {
                    self.push_primitive(primitive, order, start + offset);
                }
            }
        }
        let consumed = end + 2;
        self.paint_operations
            .extend(operations[..consumed].iter().cloned());
        Some(consumed)
    }

    pub fn finish(&mut self) {
        debug_assert!(self.layer_stack.is_empty(), "unbalanced scene layers");
        let keys = &mut Vec::new();
        sort_in_place(&mut self.shadows, keys, |shadow| (shadow.order, 0));
        sort_in_place(&mut self.quads, keys, |quad| (quad.order, 0));
        self.paths.sort_by_key(|path| path.order);
        sort_in_place(&mut self.underlines, keys, |underline| (underline.order, 0));
        sort_in_place(&mut self.monochrome_sprites, keys, |sprite| {
            (sprite.order, sprite.tile.texture_id.index)
        });
        sort_in_place(&mut self.subpixel_sprites, keys, |sprite| {
            (sprite.order, sprite.tile.texture_id.index)
        });
        sort_in_place(&mut self.polychrome_sprites, keys, |sprite| {
            (sprite.order, sprite.tile.texture_id.index)
        });
        self.surfaces.sort_by_key(|surface| surface.order);
        self.native_views
            .sort_by_key(|native_view| native_view.order);
        self.backdrop_blurs.sort_by_key(|blur| blur.order);
        self.keep_first_painted_native_views();

        // Sorting moved the sprites, so animations learn where theirs ended up.
        if !self.animations.is_empty() {
            for (index, sprite) in self.monochrome_sprites.iter().enumerate() {
                if let Some(animation) = self.animations.get_mut(sprite.animation.0 as usize) {
                    animation.sprite_index = index;
                }
            }
        }
    }

    /// Drops every occurrence of a native view but the one painted first,
    /// because a platform view can only be in one place.
    ///
    /// That is the occurrence whose hitbox takes the view's mouse input. It
    /// isn't always the first in the drawing order, which depends on what each
    /// occurrence overlaps.
    fn keep_first_painted_native_views(&mut self) {
        let native_views = &self.native_views;
        let is_repeated = native_views.iter().enumerate().any(|(index, native_view)| {
            native_views[..index]
                .iter()
                .any(|earlier| earlier.id == native_view.id)
        });
        if !is_repeated {
            return;
        }
        let mut first_painted: Vec<(NativeViewId, HitboxId)> = Vec::new();
        for operation in &self.paint_operations {
            if let PaintOperation::Primitive(Primitive::NativeView(native_view)) = operation
                && !first_painted.iter().any(|(id, _)| *id == native_view.id)
            {
                first_painted.push((native_view.id, native_view.hitbox_id));
            }
        }
        self.native_views
            .retain(|native_view| first_painted.contains(&(native_view.id, native_view.hitbox_id)));
    }

    #[cfg_attr(
        all(
            any(target_os = "linux", target_os = "freebsd"),
            not(any(feature = "x11", feature = "wayland"))
        ),
        allow(dead_code)
    )]
    pub fn batches(&self) -> impl Iterator<Item = PrimitiveBatch> + '_ {
        self.batches_in(0..DrawOrder::MAX)
    }

    /// The batches of the primitives drawn at `orders`. Their ranges index the
    /// scene's primitives, as [`Self::batches`]' do.
    pub fn batches_in(
        &self,
        orders: Range<DrawOrder>,
    ) -> impl Iterator<Item = PrimitiveBatch> + '_ {
        fn start<T>(
            items: &[T],
            orders: &Range<DrawOrder>,
            order: impl Fn(&T) -> DrawOrder,
        ) -> usize {
            items.partition_point(|item| order(item) < orders.start)
        }
        BatchIterator {
            shadows_start: start(&self.shadows, &orders, |item| item.order),
            shadows_iter: within(&self.shadows, &orders, |item| item.order)
                .iter()
                .peekable(),
            quads_start: start(&self.quads, &orders, |item| item.order),
            quads_iter: within(&self.quads, &orders, |item| item.order)
                .iter()
                .peekable(),
            paths_start: start(&self.paths, &orders, |item| item.order),
            paths_iter: within(&self.paths, &orders, |item| item.order)
                .iter()
                .peekable(),
            underlines_start: start(&self.underlines, &orders, |item| item.order),
            underlines_iter: within(&self.underlines, &orders, |item| item.order)
                .iter()
                .peekable(),
            monochrome_sprites_start: start(&self.monochrome_sprites, &orders, |item| item.order),
            monochrome_sprites_iter: within(&self.monochrome_sprites, &orders, |item| item.order)
                .iter()
                .peekable(),
            subpixel_sprites_start: start(&self.subpixel_sprites, &orders, |item| item.order),
            subpixel_sprites_iter: within(&self.subpixel_sprites, &orders, |item| item.order)
                .iter()
                .peekable(),
            polychrome_sprites_start: start(&self.polychrome_sprites, &orders, |item| item.order),
            polychrome_sprites_iter: within(&self.polychrome_sprites, &orders, |item| item.order)
                .iter()
                .peekable(),
            surfaces_start: start(&self.surfaces, &orders, |item| item.order),
            surfaces_iter: within(&self.surfaces, &orders, |item| item.order)
                .iter()
                .peekable(),
            native_views_start: start(&self.native_views, &orders, |item| item.order),
            native_views_iter: within(&self.native_views, &orders, |item| item.order)
                .iter()
                .peekable(),
            backdrop_blurs_start: start(&self.backdrop_blurs, &orders, |item| item.order),
            backdrop_blurs_iter: within(&self.backdrop_blurs, &orders, |item| item.order)
                .iter()
                .peekable(),
        }
    }
}

/// Sorts small `(key, index)` pairs instead of the primitives themselves, then moves each
/// primitive into place once. Primitives are large, so a comparison sort that shuffles them
/// directly spends most of its time copying. Ties keep insertion order, as `sort_by_key`
/// does, because the index is part of what is sorted.
fn sort_in_place<T: Copy>(
    primitives: &mut [T],
    keys: &mut Vec<(u64, u32)>,
    key: impl Fn(&T) -> (u32, u32),
) {
    if primitives.is_sorted_by_key(&key) {
        return;
    }
    keys.clear();
    keys.extend(primitives.iter().enumerate().map(|(index, primitive)| {
        let (major, minor) = key(primitive);
        ((major as u64) << 32 | minor as u64, index as u32)
    }));
    keys.sort_unstable();

    // `keys[target].1` is the source index for `target`. Follow each cycle of that
    // permutation, marking visited slots by pointing them at themselves.
    for start in 0..primitives.len() {
        if keys[start].1 as usize == start {
            continue;
        }
        let displaced = primitives[start];
        let mut target = start;
        loop {
            let source = keys[target].1 as usize;
            keys[target].1 = target as u32;
            if source == start {
                primitives[target] = displaced;
                break;
            }
            primitives[target] = primitives[source];
            target = source;
        }
    }
}

/// The depth step between consecutive quads in a frame with `quad_count` quads.
pub fn quad_depth_scale(quad_count: usize) -> f32 {
    let denominator = (quad_count.min((1 << 24) - 1) + 1).next_power_of_two();
    1.0 / denominator as f32
}

/// Maps a quad's index in [`Scene::quads`] to depth, with greater values closer.
pub fn quad_depth(quad_id: u32, scale: f32) -> f32 {
    ((quad_id + 1) as f32 * scale).min(1.0)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Default)]
#[cfg_attr(
    all(
        any(target_os = "linux", target_os = "freebsd"),
        not(any(feature = "x11", feature = "wayland"))
    ),
    allow(dead_code)
)]
pub(crate) enum PrimitiveKind {
    Shadow,
    #[default]
    Quad,
    Path,
    Underline,
    MonochromeSprite,
    SubpixelSprite,
    PolychromeSprite,
    Surface,
    NativeView,
    BackdropBlur,
    /// Where a material starts or ends. Drawn by no renderer.
    MaterialBoundary,
}

impl PrimitiveKind {
    /// Whether what was painted before a primitive of this kind must be drawn
    /// before it, and what was painted after drawn after it.
    fn is_barrier(self) -> bool {
        matches!(
            self,
            Self::NativeView | Self::BackdropBlur | Self::MaterialBoundary
        )
    }

    /// We guarantee that overlapping primitives are drawn in paint order.
    /// But, to improve GPU draw batching, the renderer sorts primitives that
    /// share a draw order by kind, then by atlas texture, and only then in
    /// paint order. So, a primitive can only share the draw order of the
    /// topmost primitive it overlaps if that primitive's kind is at most the
    /// one returned here. Otherwise, it needs a new draw order.
    fn max_shared_kind(self) -> Self {
        match self {
            Self::MonochromeSprite => Self::Underline,
            Self::SubpixelSprite => Self::MonochromeSprite,
            Self::PolychromeSprite => Self::SubpixelSprite,
            kind @ (Self::Shadow
            | Self::Quad
            | Self::Path
            | Self::Underline
            | Self::Surface
            | Self::NativeView
            | Self::BackdropBlur
            | Self::MaterialBoundary) => kind,
        }
    }
}

#[derive(Clone)]
pub(crate) enum PaintOperation {
    Primitive(Primitive),
    /// Carries the layer's bounds once it's known to have no nested layers.
    StartLayer(Option<LayerBounds>),
    EndLayer,
}

impl PaintOperation {
    fn translated(&self, offset: Point<ScaledPixels>) -> Self {
        match self {
            Self::Primitive(primitive) => {
                let mut primitive = primitive.clone();
                primitive.translate(offset);
                Self::Primitive(primitive)
            }
            Self::StartLayer(Some(layer)) => Self::StartLayer(Some(LayerBounds {
                bounds: Bounds::new(layer.bounds.origin + offset, layer.bounds.size),
                ..layer.clone()
            })),
            Self::StartLayer(None) => Self::StartLayer(None),
            Self::EndLayer => Self::EndLayer,
        }
    }
}

#[derive(Clone)]
pub(crate) struct LayerBounds {
    bounds: Bounds<ScaledPixels>,
    max_kind: PrimitiveKind,
    max_shared_kind: PrimitiveKind,
}

#[derive(Clone)]
#[expect(missing_docs)]
pub enum Primitive {
    Shadow(Shadow),
    Quad(Quad),
    Path(PaintedPath),
    Underline(Underline),
    MonochromeSprite(MonochromeSprite),
    SubpixelSprite(SubpixelSprite),
    PolychromeSprite(PolychromeSprite),
    Surface(PaintSurface),
    NativeView(PaintNativeView),
    BackdropBlur(BackdropBlur),
    MaterialBoundary(MaterialBoundary),
}

#[expect(missing_docs)]
impl Primitive {
    /// Moves a primitive [`Scene::can_translate`] accepts by `offset`.
    fn translate(&mut self, offset: Point<ScaledPixels>) {
        let (bounds, content_mask) = match self {
            Self::Quad(quad) => (&mut quad.bounds, &mut quad.content_mask),
            Self::Underline(underline) => (&mut underline.bounds, &mut underline.content_mask),
            Self::MonochromeSprite(sprite) => (&mut sprite.bounds, &mut sprite.content_mask),
            Self::SubpixelSprite(sprite) => (&mut sprite.bounds, &mut sprite.content_mask),
            Self::PolychromeSprite(sprite) => (&mut sprite.bounds, &mut sprite.content_mask),
            Self::Shadow(_)
            | Self::Path(_)
            | Self::Surface(_)
            | Self::NativeView(_)
            | Self::BackdropBlur(_)
            | Self::MaterialBoundary(_) => {
                unreachable!("only primitives a scene can translate are moved")
            }
        };
        bounds.origin += offset;
        content_mask.translate(offset);
    }

    pub(crate) fn kind(&self) -> PrimitiveKind {
        match self {
            Primitive::Shadow(_) => PrimitiveKind::Shadow,
            Primitive::Quad(_) => PrimitiveKind::Quad,
            Primitive::Path(_) => PrimitiveKind::Path,
            Primitive::Underline(_) => PrimitiveKind::Underline,
            Primitive::MonochromeSprite(_) => PrimitiveKind::MonochromeSprite,
            Primitive::SubpixelSprite(_) => PrimitiveKind::SubpixelSprite,
            Primitive::PolychromeSprite(_) => PrimitiveKind::PolychromeSprite,
            Primitive::Surface(_) => PrimitiveKind::Surface,
            Primitive::NativeView(_) => PrimitiveKind::NativeView,
            Primitive::BackdropBlur(_) => PrimitiveKind::BackdropBlur,
            Primitive::MaterialBoundary(_) => PrimitiveKind::MaterialBoundary,
        }
    }

    pub fn bounds(&self) -> &Bounds<ScaledPixels> {
        match self {
            Primitive::Shadow(shadow) => &shadow.bounds,
            Primitive::Quad(quad) => &quad.bounds,
            Primitive::Path(path) => &path.bounds,
            Primitive::Underline(underline) => &underline.bounds,
            Primitive::MonochromeSprite(sprite) => &sprite.bounds,
            Primitive::SubpixelSprite(sprite) => &sprite.bounds,
            Primitive::PolychromeSprite(sprite) => &sprite.bounds,
            Primitive::Surface(surface) => &surface.bounds,
            Primitive::NativeView(native_view) => &native_view.bounds,
            Primitive::BackdropBlur(blur) => &blur.bounds,
            Primitive::MaterialBoundary(_) => &MaterialBoundary::BOUNDS,
        }
    }

    fn transformation(&self) -> TransformationMatrix {
        match self {
            Primitive::MonochromeSprite(sprite) => sprite.transformation,
            Primitive::SubpixelSprite(sprite) => sprite.transformation,
            Primitive::Shadow(_)
            | Primitive::Quad(_)
            | Primitive::Path(_)
            | Primitive::Underline(_)
            | Primitive::PolychromeSprite(_)
            | Primitive::Surface(_)
            | Primitive::NativeView(_)
            | Primitive::BackdropBlur(_)
            | Primitive::MaterialBoundary(_) => TransformationMatrix::unit(),
        }
    }

    fn clipped_bounds(&self) -> Bounds<ScaledPixels> {
        let bounds = match self {
            // A blur reads the backdrop around its bounds too, and what is
            // painted later there has to be drawn after it.
            Primitive::BackdropBlur(blur) => blur.bounds.dilate(blur.blur_radius * 3. + blur.reach),
            // Everything painted before a material draws beneath it, and
            // everything after above it, wherever it is.
            Primitive::MaterialBoundary(_) => return MaterialBoundary::BOUNDS,
            _ => self.transformation().transform_bounds(*self.bounds()),
        };
        bounds.intersect(&self.content_mask().bounds)
    }

    pub fn content_mask(&self) -> &ContentMask<ScaledPixels> {
        match self {
            Primitive::Shadow(shadow) => &shadow.content_mask,
            Primitive::Quad(quad) => &quad.content_mask,
            Primitive::Path(path) => &path.paint.content_mask,
            Primitive::Underline(underline) => &underline.content_mask,
            Primitive::MonochromeSprite(sprite) => &sprite.content_mask,
            Primitive::SubpixelSprite(sprite) => &sprite.content_mask,
            Primitive::PolychromeSprite(sprite) => &sprite.content_mask,
            Primitive::Surface(surface) => &surface.content_mask,
            Primitive::NativeView(native_view) => &native_view.content_mask,
            Primitive::BackdropBlur(blur) => &blur.content_mask,
            Primitive::MaterialBoundary(_) => &MaterialBoundary::MASK,
        }
    }
}

#[cfg_attr(
    all(
        any(target_os = "linux", target_os = "freebsd"),
        not(any(feature = "x11", feature = "wayland"))
    ),
    allow(dead_code)
)]
struct BatchIterator<'a> {
    shadows_start: usize,
    shadows_iter: Peekable<slice::Iter<'a, Shadow>>,
    quads_start: usize,
    quads_iter: Peekable<slice::Iter<'a, Quad>>,
    paths_start: usize,
    paths_iter: Peekable<slice::Iter<'a, PaintedPath>>,
    underlines_start: usize,
    underlines_iter: Peekable<slice::Iter<'a, Underline>>,
    monochrome_sprites_start: usize,
    monochrome_sprites_iter: Peekable<slice::Iter<'a, MonochromeSprite>>,
    subpixel_sprites_start: usize,
    subpixel_sprites_iter: Peekable<slice::Iter<'a, SubpixelSprite>>,
    polychrome_sprites_start: usize,
    polychrome_sprites_iter: Peekable<slice::Iter<'a, PolychromeSprite>>,
    surfaces_start: usize,
    surfaces_iter: Peekable<slice::Iter<'a, PaintSurface>>,
    native_views_start: usize,
    native_views_iter: Peekable<slice::Iter<'a, PaintNativeView>>,
    backdrop_blurs_start: usize,
    backdrop_blurs_iter: Peekable<slice::Iter<'a, BackdropBlur>>,
}

impl<'a> Iterator for BatchIterator<'a> {
    type Item = PrimitiveBatch;

    fn next(&mut self) -> Option<Self::Item> {
        let mut orders_and_kinds = [
            (
                self.shadows_iter.peek().map(|s| s.order),
                PrimitiveKind::Shadow,
            ),
            (self.quads_iter.peek().map(|q| q.order), PrimitiveKind::Quad),
            (
                self.paths_iter.peek().map(|path| path.order),
                PrimitiveKind::Path,
            ),
            (
                self.underlines_iter.peek().map(|u| u.order),
                PrimitiveKind::Underline,
            ),
            (
                self.monochrome_sprites_iter.peek().map(|s| s.order),
                PrimitiveKind::MonochromeSprite,
            ),
            (
                self.subpixel_sprites_iter.peek().map(|s| s.order),
                PrimitiveKind::SubpixelSprite,
            ),
            (
                self.polychrome_sprites_iter.peek().map(|s| s.order),
                PrimitiveKind::PolychromeSprite,
            ),
            (
                self.surfaces_iter.peek().map(|s| s.order),
                PrimitiveKind::Surface,
            ),
            (
                self.native_views_iter
                    .peek()
                    .map(|native_view| native_view.order),
                PrimitiveKind::NativeView,
            ),
            (
                self.backdrop_blurs_iter.peek().map(|blur| blur.order),
                PrimitiveKind::BackdropBlur,
            ),
        ];
        orders_and_kinds.sort_by_key(|(order, kind)| (order.unwrap_or(u32::MAX), *kind));

        let first = orders_and_kinds[0];
        let second = orders_and_kinds[1];
        let (batch_kind, max_order_and_kind) = if first.0.is_some() {
            (first.1, (second.0.unwrap_or(u32::MAX), second.1))
        } else {
            return None;
        };

        match batch_kind {
            PrimitiveKind::MaterialBoundary => {
                unreachable!("material boundaries are kept by their materials, not drawn")
            }
            PrimitiveKind::Shadow => {
                let shadows_start = self.shadows_start;
                let mut shadows_end = shadows_start + 1;
                self.shadows_iter.next();
                while self
                    .shadows_iter
                    .next_if(|shadow| (shadow.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    shadows_end += 1;
                }
                self.shadows_start = shadows_end;
                Some(PrimitiveBatch::Shadows(shadows_start..shadows_end))
            }
            PrimitiveKind::Quad => {
                let quads_start = self.quads_start;
                let mut quads_end = quads_start + 1;
                self.quads_iter.next();
                while self
                    .quads_iter
                    .next_if(|quad| (quad.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    quads_end += 1;
                }
                self.quads_start = quads_end;
                Some(PrimitiveBatch::Quads(quads_start..quads_end))
            }
            PrimitiveKind::Path => {
                let paths_start = self.paths_start;
                let mut paths_end = paths_start + 1;
                self.paths_iter.next();
                while self
                    .paths_iter
                    .next_if(|path| (path.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    paths_end += 1;
                }
                self.paths_start = paths_end;
                Some(PrimitiveBatch::Paths(paths_start..paths_end))
            }
            PrimitiveKind::Underline => {
                let underlines_start = self.underlines_start;
                let mut underlines_end = underlines_start + 1;
                self.underlines_iter.next();
                while self
                    .underlines_iter
                    .next_if(|underline| (underline.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    underlines_end += 1;
                }
                self.underlines_start = underlines_end;
                Some(PrimitiveBatch::Underlines(underlines_start..underlines_end))
            }
            PrimitiveKind::MonochromeSprite => {
                let texture_id = self.monochrome_sprites_iter.peek().unwrap().tile.texture_id;
                let sprites_start = self.monochrome_sprites_start;
                let mut sprites_end = sprites_start + 1;
                self.monochrome_sprites_iter.next();
                while self
                    .monochrome_sprites_iter
                    .next_if(|sprite| {
                        (sprite.order, batch_kind) < max_order_and_kind
                            && sprite.tile.texture_id == texture_id
                    })
                    .is_some()
                {
                    sprites_end += 1;
                }
                self.monochrome_sprites_start = sprites_end;
                Some(PrimitiveBatch::MonochromeSprites {
                    texture_id,
                    range: sprites_start..sprites_end,
                })
            }
            PrimitiveKind::SubpixelSprite => {
                let texture_id = self.subpixel_sprites_iter.peek().unwrap().tile.texture_id;
                let sprites_start = self.subpixel_sprites_start;
                let mut sprites_end = sprites_start + 1;
                self.subpixel_sprites_iter.next();
                while self
                    .subpixel_sprites_iter
                    .next_if(|sprite| {
                        (sprite.order, batch_kind) < max_order_and_kind
                            && sprite.tile.texture_id == texture_id
                    })
                    .is_some()
                {
                    sprites_end += 1;
                }
                self.subpixel_sprites_start = sprites_end;
                Some(PrimitiveBatch::SubpixelSprites {
                    texture_id,
                    range: sprites_start..sprites_end,
                })
            }
            PrimitiveKind::PolychromeSprite => {
                let texture_id = self.polychrome_sprites_iter.peek().unwrap().tile.texture_id;
                let sprites_start = self.polychrome_sprites_start;
                let mut sprites_end = sprites_start + 1;
                self.polychrome_sprites_iter.next();
                while self
                    .polychrome_sprites_iter
                    .next_if(|sprite| {
                        (sprite.order, batch_kind) < max_order_and_kind
                            && sprite.tile.texture_id == texture_id
                    })
                    .is_some()
                {
                    sprites_end += 1;
                }
                self.polychrome_sprites_start = sprites_end;
                Some(PrimitiveBatch::PolychromeSprites {
                    texture_id,
                    range: sprites_start..sprites_end,
                })
            }
            PrimitiveKind::Surface => {
                let surfaces_start = self.surfaces_start;
                let mut surfaces_end = surfaces_start + 1;
                self.surfaces_iter.next();
                while self
                    .surfaces_iter
                    .next_if(|surface| (surface.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    surfaces_end += 1;
                }
                self.surfaces_start = surfaces_end;
                Some(PrimitiveBatch::Surfaces(surfaces_start..surfaces_end))
            }
            PrimitiveKind::NativeView => {
                let native_views_start = self.native_views_start;
                let mut native_views_end = native_views_start + 1;
                self.native_views_iter.next();
                while self
                    .native_views_iter
                    .next_if(|native_view| (native_view.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    native_views_end += 1;
                }
                self.native_views_start = native_views_end;
                Some(PrimitiveBatch::NativeViews(
                    native_views_start..native_views_end,
                ))
            }
            PrimitiveKind::BackdropBlur => {
                let backdrop_blurs_start = self.backdrop_blurs_start;
                let mut backdrop_blurs_end = backdrop_blurs_start + 1;
                self.backdrop_blurs_iter.next();
                while self
                    .backdrop_blurs_iter
                    .next_if(|blur| (blur.order, batch_kind) < max_order_and_kind)
                    .is_some()
                {
                    backdrop_blurs_end += 1;
                }
                self.backdrop_blurs_start = backdrop_blurs_end;
                Some(PrimitiveBatch::BackdropBlurs(
                    backdrop_blurs_start..backdrop_blurs_end,
                ))
            }
        }
    }
}

#[derive(Debug)]
#[cfg_attr(
    all(
        any(target_os = "linux", target_os = "freebsd"),
        not(any(feature = "x11", feature = "wayland"))
    ),
    allow(dead_code)
)]
#[allow(missing_docs)]
pub enum PrimitiveBatch {
    Shadows(Range<usize>),
    Quads(Range<usize>),
    Paths(Range<usize>),
    Underlines(Range<usize>),
    MonochromeSprites {
        texture_id: AtlasTextureId,
        range: Range<usize>,
    },
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    SubpixelSprites {
        texture_id: AtlasTextureId,
        range: Range<usize>,
    },
    PolychromeSprites {
        texture_id: AtlasTextureId,
        range: Range<usize>,
    },
    Surfaces(Range<usize>),
    NativeViews(Range<usize>),
    BackdropBlurs(Range<usize>),
}

impl PrimitiveBatch {
    #[expect(missing_docs)]
    pub fn label(&self) -> String {
        match self {
            Self::Shadows(range) => format!("shadows ({})", range.len()),
            Self::Quads(range) => format!("quads ({})", range.len()),
            Self::Paths(range) => format!("paths ({})", range.len()),
            Self::Underlines(range) => format!("underlines ({})", range.len()),
            Self::MonochromeSprites { texture_id, range } => {
                format!(
                    "monochrome sprites ({}) on atlas {}",
                    range.len(),
                    texture_id.index
                )
            }
            Self::SubpixelSprites { texture_id, range } => {
                format!(
                    "subpixel sprites ({}) on atlas {}",
                    range.len(),
                    texture_id.index
                )
            }
            Self::PolychromeSprites { texture_id, range } => {
                format!(
                    "polychrome sprites ({}) on atlas {}",
                    range.len(),
                    texture_id.index
                )
            }
            Self::Surfaces(range) => format!("surfaces ({})", range.len()),
            Self::NativeViews(range) => format!("native views ({})", range.len()),
            Self::BackdropBlurs(range) => format!("backdrop blurs ({})", range.len()),
        }
    }
}

#[derive(Default, Debug, Copy, Clone)]
#[repr(C)]
#[expect(missing_docs)]
pub struct Quad {
    pub order: DrawOrder,
    pub border_style: BorderStyle,
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub background: Background,
    pub border_color: Hsla,
    pub corner_radii: Corners<ScaledPixels>,
    pub border_widths: Edges<ScaledPixels>,
}

impl From<Quad> for Primitive {
    fn from(quad: Quad) -> Self {
        Primitive::Quad(quad)
    }
}

#[derive(Debug, Copy, Clone)]
#[repr(C)]
#[expect(missing_docs)]
pub struct Underline {
    pub order: DrawOrder,
    pub pad: u32, // align to 8 bytes
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub color: Hsla,
    pub thickness: ScaledPixels,
    pub wavy: PaddedBool32,
}

impl From<Underline> for Primitive {
    fn from(underline: Underline) -> Self {
        Primitive::Underline(underline)
    }
}

#[derive(Debug, Copy, Clone)]
#[repr(C)]
#[expect(missing_docs)]
pub struct Shadow {
    pub order: DrawOrder,
    pub blur_radius: ScaledPixels,
    pub bounds: Bounds<ScaledPixels>,
    pub corner_radii: Corners<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub color: Hsla,
    pub shape_bounds: Bounds<ScaledPixels>,
    pub shape_corner_radii: Corners<ScaledPixels>,
    /// The shape a drop shadow cuts out of itself, the element casting it.
    /// Empty bounds cut nothing out.
    pub element_bounds: Bounds<ScaledPixels>,
    pub element_corner_radii: Corners<ScaledPixels>,
    pub inset: PaddedBool32,
    pub pad: u32, // align to 8 bytes
}

impl From<Shadow> for Primitive {
    fn from(shadow: Shadow) -> Self {
        Primitive::Shadow(shadow)
    }
}

/// The style of a border.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[repr(C)]
pub enum BorderStyle {
    /// A solid border.
    #[default]
    Solid = 0,
    /// A dashed border.
    Dashed = 1,
}

/// A data type representing a 2 dimensional transformation that can be applied to an element.
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub struct TransformationMatrix {
    /// 2x2 matrix containing rotation and scale,
    /// stored row-major
    pub rotation_scale: [[f32; 2]; 2],
    /// translation vector
    pub translation: [f32; 2],
}

impl Eq for TransformationMatrix {}

impl TransformationMatrix {
    /// The unit matrix, has no effect.
    pub fn unit() -> Self {
        Self {
            rotation_scale: [[1.0, 0.0], [0.0, 1.0]],
            translation: [0.0, 0.0],
        }
    }

    /// Move the origin by a given point
    pub fn translate(self, point: Point<ScaledPixels>) -> Self {
        self.compose(Self {
            rotation_scale: [[1.0, 0.0], [0.0, 1.0]],
            translation: [point.x.0, point.y.0],
        })
    }

    /// Clockwise rotation in radians around the origin
    pub fn rotate(self, angle: Radians) -> Self {
        self.compose(Self {
            rotation_scale: [
                [angle.0.cos(), -angle.0.sin()],
                [angle.0.sin(), angle.0.cos()],
            ],
            translation: [0.0, 0.0],
        })
    }

    /// Scale around the origin
    pub fn scale(self, size: Size<f32>) -> Self {
        self.compose(Self {
            rotation_scale: [[size.width, 0.0], [0.0, size.height]],
            translation: [0.0, 0.0],
        })
    }

    /// Perform matrix multiplication with another transformation
    /// to produce a new transformation that is the result of
    /// applying both transformations: first, `other`, then `self`.
    #[inline]
    pub fn compose(self, other: TransformationMatrix) -> TransformationMatrix {
        if other == Self::unit() {
            return self;
        }
        // Perform matrix multiplication
        TransformationMatrix {
            rotation_scale: [
                [
                    self.rotation_scale[0][0] * other.rotation_scale[0][0]
                        + self.rotation_scale[0][1] * other.rotation_scale[1][0],
                    self.rotation_scale[0][0] * other.rotation_scale[0][1]
                        + self.rotation_scale[0][1] * other.rotation_scale[1][1],
                ],
                [
                    self.rotation_scale[1][0] * other.rotation_scale[0][0]
                        + self.rotation_scale[1][1] * other.rotation_scale[1][0],
                    self.rotation_scale[1][0] * other.rotation_scale[0][1]
                        + self.rotation_scale[1][1] * other.rotation_scale[1][1],
                ],
            ],
            translation: [
                self.translation[0]
                    + self.rotation_scale[0][0] * other.translation[0]
                    + self.rotation_scale[0][1] * other.translation[1],
                self.translation[1]
                    + self.rotation_scale[1][0] * other.translation[0]
                    + self.rotation_scale[1][1] * other.translation[1],
            ],
        }
    }

    /// The smallest bounds that contain `bounds` once it is transformed.
    pub(crate) fn transform_bounds(&self, bounds: Bounds<ScaledPixels>) -> Bounds<ScaledPixels> {
        if *self == Self::unit() {
            return bounds;
        }
        let [[xx, xy], [yx, yy]] = self.rotation_scale;
        let [translate_x, translate_y] = self.translation;
        let corners = [
            bounds.origin,
            bounds.top_right(),
            bounds.bottom_left(),
            bounds.bottom_right(),
        ]
        .map(|corner| {
            Point::new(
                ScaledPixels(xx * corner.x.0 + xy * corner.y.0 + translate_x),
                ScaledPixels(yx * corner.x.0 + yy * corner.y.0 + translate_y),
            )
        });
        let [first, rest @ ..] = corners;
        let top_left = rest.iter().fold(first, |min, corner| min.min(corner));
        let bottom_right = rest.iter().fold(first, |max, corner| max.max(corner));
        Bounds::from_corners(top_left, bottom_right)
    }

    /// Apply transformation to a point, mainly useful for debugging
    pub fn apply(&self, point: Point<Pixels>) -> Point<Pixels> {
        let input = [point.x.0, point.y.0];
        let mut output = self.translation;
        for (i, output_cell) in output.iter_mut().enumerate() {
            for (k, input_cell) in input.iter().enumerate() {
                *output_cell += self.rotation_scale[i][k] * *input_cell;
            }
        }
        Point::new(output[0].into(), output[1].into())
    }
}

impl Default for TransformationMatrix {
    fn default() -> Self {
        Self::unit()
    }
}

#[derive(Copy, Clone, Debug)]
#[repr(C)]
#[expect(missing_docs)]
pub struct MonochromeSprite {
    pub order: DrawOrder,
    pub animation: SpriteAnimationId,
    pub tile: AtlasTile,
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub color: Hsla,
    pub transformation: TransformationMatrix,
}

/// Refers to an animation of the scene a sprite is inserted into.
///
/// A single `u32` so it fits the sprite's existing padding and leaves the
/// instance layout unchanged on every backend; renderers ignore it.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct SpriteAnimationId(u32);

impl SpriteAnimationId {
    /// No animation.
    pub const NONE: Self = Self(u32::MAX);
}

impl Default for SpriteAnimationId {
    fn default() -> Self {
        Self::NONE
    }
}

/// A [`TimedTransformation`] the window applies to a sprite right before
/// every present, so the scene can be presented again without being redrawn.
#[derive(Copy, Clone, Debug)]
pub(crate) struct SpriteAnimation {
    transformation: TimedTransformation,
    center: Point<Pixels>,
    scale_factor: f32,
    base_color: Hsla,
    sprite_index: usize,
}

impl SpriteAnimation {
    pub(crate) fn new(
        transformation: TimedTransformation,
        center: Point<Pixels>,
        scale_factor: f32,
    ) -> Self {
        Self {
            transformation,
            center,
            scale_factor,
            base_color: Hsla::default(),
            sprite_index: usize::MAX,
        }
    }
}

impl From<MonochromeSprite> for Primitive {
    fn from(sprite: MonochromeSprite) -> Self {
        Primitive::MonochromeSprite(sprite)
    }
}

#[derive(Copy, Clone, Debug)]
#[repr(C)]
#[expect(missing_docs)]
pub struct SubpixelSprite {
    pub order: DrawOrder,
    pub pad: u32, // align to 8 bytes
    pub tile: AtlasTile,
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub color: Hsla,
    pub transformation: TransformationMatrix,
}

impl From<SubpixelSprite> for Primitive {
    fn from(sprite: SubpixelSprite) -> Self {
        Primitive::SubpixelSprite(sprite)
    }
}

#[derive(Copy, Clone, Debug)]
#[repr(C)]
#[expect(missing_docs)]
pub struct PolychromeSprite {
    pub order: DrawOrder,
    pub pad: u32,
    pub tile: AtlasTile,
    pub grayscale: PaddedBool32,
    pub opacity: f32,
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub corner_radii: Corners<ScaledPixels>,
}

impl From<PolychromeSprite> for Primitive {
    fn from(sprite: PolychromeSprite) -> Self {
        Primitive::PolychromeSprite(sprite)
    }
}

#[derive(Clone, Debug)]
#[allow(missing_docs)]
pub struct PaintSurface {
    pub order: DrawOrder,
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub image_buffer: objc2_core_foundation::CFRetained<objc2_core_video::CVPixelBuffer>,
}

impl From<PaintSurface> for Primitive {
    fn from(surface: PaintSurface) -> Self {
        Primitive::Surface(surface)
    }
}

/// Where a platform view shows through the scene.
///
/// The view sits beneath the window's rendered content, so the renderer
/// erases everything painted earlier within these bounds, and everything
/// painted later covers the view. The view is therefore treated as opaque.
#[derive(Clone, Copy, Debug)]
pub struct PaintNativeView {
    /// The view's position among the scene's other primitives.
    pub order: DrawOrder,
    /// The view these bounds belong to.
    pub id: NativeViewId,
    /// The hitbox that decides whether a mouse position reaches the view.
    pub hitbox_id: HitboxId,
    /// Where the view is laid out, before clipping.
    pub bounds: Bounds<ScaledPixels>,
    /// The clip applied to the view.
    pub content_mask: ContentMask<ScaledPixels>,
    /// The color to show where the view has not caught up with these bounds,
    /// or a transparent color for none.
    pub background: Hsla,
}

impl From<PaintNativeView> for Primitive {
    fn from(native_view: PaintNativeView) -> Self {
        Primitive::NativeView(native_view)
    }
}

/// A region the renderer snapshots everything drawn beneath and paints back
/// through glass: blurred, lensed, saturated and tinted, inside rounded
/// bounds. Only the Metal renderer draws it; see
/// [`crate::Window::paint_backdrop_blur`].
#[derive(Debug, Copy, Clone)]
#[repr(C)]
pub struct BackdropBlur {
    /// The blur's position among the scene's other primitives.
    pub order: DrawOrder,
    /// Gaussian sigma applied to the snapshot. Zero skips the blur.
    pub blur_radius: ScaledPixels,
    /// The glass's bounds.
    pub bounds: Bounds<ScaledPixels>,
    /// The clip applied to the glass.
    pub content_mask: ContentMask<ScaledPixels>,
    /// The glass's corners.
    pub corner_radii: Corners<ScaledPixels>,
    /// How deep the lens profile reaches in from the rim. Zero paints flat.
    pub lens: ScaledPixels,
    /// The furthest the profile may drag the backdrop.
    pub reach: ScaledPixels,
    /// Displacement amplitude. Positive samples toward the centre, so the
    /// interior magnifies and the rim compresses; negative inverts that.
    pub magnify: f32,
    /// Per-channel spread of the displacement, the chromatic fringe.
    pub dispersion: f32,
    /// Slope of `out = gain * saturated(backdrop) + tint`.
    pub gain: f32,
    /// How far the backdrop's chroma is pushed from its own grey before the
    /// gain. 1 passes it through.
    pub saturation: f32,
    /// The offset in that line. Transparent leaves the blur bare.
    pub tint: Hsla,
    /// How much white the lit rim adds, 0..1.
    pub edge: f32,
    /// How far in that light falls off to nothing.
    pub edge_width: ScaledPixels,
    /// Width of the coverage ramp at the boundary. Zero is a hard edge.
    pub edge_aa: ScaledPixels,
    /// The element tree's opacity here. The pass replaces its region rather
    /// than blending, so a fading glass mixes itself back toward the backdrop.
    pub opacity: f32,
    /// Whether this glass stands in for the material it was painted with,
    /// drawn only where a frame's materials aren't composited.
    pub stands_in: PaddedBool32,
    /// Aligns the struct to 8 bytes.
    pub pad: u32,
}

/// Where a material starts or ends among a scene's primitives, painted by
/// [`Scene::begin_native_material`] and [`Scene::end_native_material`].
#[derive(Debug, Copy, Clone)]
pub struct MaterialBoundary {
    /// The material, as an index into the scene's.
    pub material: usize,
    /// Whether this is where it ends.
    pub end: bool,
}

impl MaterialBoundary {
    const BOUNDS: Bounds<ScaledPixels> = Bounds {
        origin: Point {
            x: ScaledPixels(-1e9),
            y: ScaledPixels(-1e9),
        },
        size: Size {
            width: ScaledPixels(2e9),
            height: ScaledPixels(2e9),
        },
    };
    const MASK: ContentMask<ScaledPixels> = ContentMask {
        bounds: Self::BOUNDS,
        rounded_bounds: Self::BOUNDS,
        corner_radii: Corners {
            top_left: ScaledPixels(0.),
            top_right: ScaledPixels(0.),
            bottom_right: ScaledPixels(0.),
            bottom_left: ScaledPixels(0.),
        },
    };
}

impl From<MaterialBoundary> for Primitive {
    fn from(boundary: MaterialBoundary) -> Self {
        Primitive::MaterialBoundary(boundary)
    }
}

impl From<BackdropBlur> for Primitive {
    fn from(blur: BackdropBlur) -> Self {
        Primitive::BackdropBlur(blur)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
#[expect(missing_docs)]
pub struct PathCurve {
    pub p0: Point<f32>,
    pub p1: Point<f32>,
    pub a: Point<f32>,
    pub b: Point<f32>,
    pub sign: f32,
    pub pad: u32, // align to 8 bytes
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
#[expect(missing_docs)]
pub struct PathPaint {
    /// The path's bounds, in device pixels.
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub color: Background,
    pub even_odd: PaddedBool32,
    pub pad: u32, // align to 8 bytes
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
#[expect(missing_docs)]
pub struct PathTile {
    pub paint: u32,
    pub curve_start: u32,
    pub curve_count: u32,
    pub backdrop: i32,
    pub top_left: Point<f32>,
    pub bottom_right: Point<f32>,
    pub reference: Point<f32>,
    pub curves_top_left: Point<f32>,
    pub curves_bottom_right: Point<f32>,
}

#[derive(Clone, Debug)]
#[expect(missing_docs)]
pub struct PaintedPath {
    order: DrawOrder,
    bounds: Bounds<ScaledPixels>,
    tiles: Rc<PathTiles>,
    paint: PathPaint,
}

#[expect(missing_docs)]
impl PaintedPath {
    /// Bins `path` into tiles, to be filled with `color` within `content_mask`.
    pub fn new(
        path: Path,
        scale_factor: f32,
        content_mask: ContentMask<Pixels>,
        color: Background,
    ) -> Self {
        let content_mask = content_mask.scale(scale_factor);
        let mut tiles = path.bin(scale_factor);
        tiles.retain_visible(content_mask.bounds);
        let paint = PathPaint {
            bounds: tiles.bounds(),
            content_mask,
            color,
            even_odd: path.even_odd().into(),
            pad: 0,
        };
        Self {
            order: 0,
            bounds: tiles.painted_bounds(),
            tiles: Rc::new(tiles),
            paint,
        }
    }

    /// The path's place among the scene's draw orders.
    pub fn order(&self) -> DrawOrder {
        self.order
    }

    pub fn tile_count(&self) -> usize {
        self.tiles.tiles().len()
    }

    pub fn append_to(
        &self,
        paints: &mut Vec<PathPaint>,
        curves: &mut Vec<PathCurve>,
        tiles: &mut Vec<PathTile>,
    ) {
        let paint_index = paints.len() as u32;
        let curve_start = curves.len() as u32;
        paints.push(self.paint);
        curves.extend_from_slice(self.tiles.curves());
        tiles.extend(self.tiles.tiles().iter().map(|tile| PathTile {
            paint: paint_index,
            curve_start: curve_start + tile.curve_start,
            ..*tile
        }));
    }
}

impl From<PaintedPath> for Primitive {
    fn from(path: PaintedPath) -> Self {
        Primitive::Path(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{point, size};

    fn square(x: f32) -> Bounds<ScaledPixels> {
        Bounds {
            origin: point(ScaledPixels(x), ScaledPixels(0.)),
            size: size(ScaledPixels(10.), ScaledPixels(10.)),
        }
    }

    fn quad(x: f32) -> Quad {
        Quad {
            bounds: square(x),
            content_mask: ContentMask::new(square(x)),
            ..Default::default()
        }
    }

    fn underline(x: f32) -> Underline {
        Underline {
            order: 0,
            pad: 0,
            bounds: square(x),
            content_mask: ContentMask::new(square(x)),
            color: Hsla::default(),
            thickness: ScaledPixels(1.),
            wavy: false.into(),
        }
    }

    fn batch_labels(scene: &mut Scene) -> Vec<String> {
        scene.finish();
        scene.batches().map(|batch| batch.label()).collect()
    }

    /// Whether each layer, in paint order, recorded its bounds for replay.
    fn recorded_layer_bounds(scene: &Scene) -> Vec<bool> {
        scene
            .paint_operations
            .iter()
            .filter_map(|operation| match operation {
                PaintOperation::StartLayer(bounds) => Some(bounds.is_some()),
                PaintOperation::Primitive(_) | PaintOperation::EndLayer => None,
            })
            .collect()
    }

    fn draw_orders(scene: &Scene) -> [Vec<DrawOrder>; 3] {
        [
            scene.quads.iter().map(|quad| quad.order).collect(),
            scene
                .underlines
                .iter()
                .map(|underline| underline.order)
                .collect(),
            scene.native_views.iter().map(|view| view.order).collect(),
        ]
    }

    #[test]
    fn a_native_view_in_a_layer_is_covered_by_what_the_layer_paints_after_it() {
        let mut scene = Scene::default();
        scene.push_layer();
        scene.insert_primitive(quad(0.));
        scene.insert_primitive(PaintNativeView {
            order: 0,
            id: NativeViewId::for_test(1),
            hitbox_id: HitboxId::placeholder(),
            bounds: square(0.),
            content_mask: ContentMask::new(square(0.)),
            background: Hsla::default(),
        });
        scene.insert_primitive(quad(0.));
        // A quad beside the view shares nothing with it, so it isn't held back.
        scene.insert_primitive(quad(20.));
        scene.pop_layer();
        assert_eq!(
            batch_labels(&mut scene),
            ["quads (1)", "native views (1)", "quads (2)"]
        );
    }

    #[test]
    fn a_native_view_painted_twice_is_kept_where_it_was_painted_first() {
        let native_view = |hitbox_id: HitboxId, x: f32| PaintNativeView {
            order: 0,
            id: NativeViewId::for_test(1),
            hitbox_id,
            bounds: square(x),
            content_mask: ContentMask::new(square(x)),
            background: Hsla::default(),
        };
        let first_hitbox = HitboxId::placeholder();
        let second_hitbox = first_hitbox.next();
        let mut scene = Scene::default();
        // The quad can't be drawn with the underline it covers, so the first
        // occurrence, painted over both, is drawn after the second, which
        // overlaps nothing.
        scene.insert_primitive(underline(0.));
        scene.insert_primitive(quad(0.));
        scene.insert_primitive(native_view(first_hitbox, 0.));
        scene.insert_primitive(native_view(second_hitbox, 20.));
        scene.finish();

        let shown = scene
            .native_views
            .iter()
            .map(|native_view| native_view.bounds)
            .collect::<Vec<_>>();
        assert_eq!(shown, [square(0.)]);
    }

    #[test]
    fn layers_are_drawn_in_paint_order() {
        // A quad painted after a layer goes above it.
        let mut scene = Scene::default();
        scene.insert_primitive(quad(0.));
        scene.push_layer();
        scene.insert_primitive(underline(0.));
        scene.insert_primitive(underline(5.));
        scene.pop_layer();
        scene.insert_primitive(quad(5.));
        assert_eq!(
            batch_labels(&mut scene),
            ["quads (1)", "underlines (2)", "quads (1)"]
        );

        // A layer goes above the layer painted before it.
        let mut scene = Scene::default();
        scene.push_layer();
        scene.insert_primitive(underline(0.));
        scene.pop_layer();
        scene.push_layer();
        scene.insert_primitive(quad(5.));
        scene.pop_layer();
        assert_eq!(batch_labels(&mut scene), ["underlines (1)", "quads (1)"]);
    }

    #[test]
    fn nested_layers_are_drawn_above_their_parents() {
        // A layer has one draw order, so what it paints after a nested layer
        // still goes below that layer.
        let mut scene = Scene::default();
        scene.push_layer();
        scene.insert_primitive(underline(0.));
        scene.push_layer();
        scene.insert_primitive(quad(5.));
        scene.pop_layer();
        scene.insert_primitive(underline(5.));
        scene.pop_layer();
        assert_eq!(batch_labels(&mut scene), ["underlines (2)", "quads (1)"]);

        // The same holds when the nested layer shares its parent's order.
        let mut scene = Scene::default();
        scene.push_layer();
        scene.insert_primitive(quad(0.));
        scene.push_layer();
        scene.insert_primitive(quad(5.));
        scene.pop_layer();
        scene.insert_primitive(quad(8.));
        scene.pop_layer();
        assert_eq!(batch_labels(&mut scene), ["quads (3)"]);
        assert_eq!(
            scene
                .quads
                .iter()
                .map(|quad| quad.bounds)
                .collect::<Vec<_>>(),
            [square(0.), square(8.), square(5.)]
        );

        // A layer goes above the layers nested in the layer before it.
        let mut scene = Scene::default();
        scene.push_layer();
        scene.push_layer();
        scene.insert_primitive(underline(0.));
        scene.pop_layer();
        scene.pop_layer();
        scene.push_layer();
        scene.insert_primitive(quad(5.));
        scene.pop_layer();
        assert_eq!(batch_labels(&mut scene), ["underlines (1)", "quads (1)"]);
    }

    #[test]
    fn replayed_layers_preserve_batching_across_frames() {
        let mut first = Scene::default();
        first.insert_primitive(quad(0.));
        // Flat layer (fast path on replay).
        first.push_layer();
        first.insert_primitive(underline(0.));
        first.insert_primitive(underline(5.));
        first.pop_layer();
        // Empty layer.
        first.push_layer();
        first.pop_layer();
        // Nested layer (fallback path on replay).
        first.push_layer();
        first.insert_primitive(underline(0.));
        first.push_layer();
        first.insert_primitive(quad(5.));
        first.pop_layer();
        first.insert_primitive(underline(5.));
        first.pop_layer();
        // Layer with a native view (fallback path on replay).
        first.push_layer();
        first.insert_primitive(quad(0.));
        first.insert_primitive(PaintNativeView {
            order: 0,
            id: NativeViewId::for_test(1),
            hitbox_id: HitboxId::placeholder(),
            bounds: square(0.),
            content_mask: ContentMask::new(square(0.)),
            background: Hsla::default(),
        });
        first.insert_primitive(quad(0.));
        first.pop_layer();

        // Only layers without nested layers or native views record their
        // bounds, which is what lets replay take the fast path.
        let flat_layers = [true, false, false, true, false];
        assert_eq!(recorded_layer_bounds(&first), flat_layers);

        let expected = batch_labels(&mut first);

        // Replay twice in a row to verify repeated replays preserve batching.
        let mut second = Scene::default();
        second.replay(0..first.len(), &first);
        assert_eq!(recorded_layer_bounds(&second), flat_layers);
        assert_eq!(batch_labels(&mut second), expected);
        assert_eq!(draw_orders(&second), draw_orders(&first));

        let mut third = Scene::default();
        third.replay(0..second.len(), &second);
        assert_eq!(recorded_layer_bounds(&third), flat_layers);
        assert_eq!(batch_labels(&mut third), expected);
        assert_eq!(draw_orders(&third), draw_orders(&first));

        // Replaying a flat layer inside an already-open layer falls back cleanly.
        let mut nested = Scene::default();
        nested.push_layer();
        nested.replay(0..first.len(), &first);
        nested.pop_layer();
        nested.finish();
        assert_eq!(nested.quads.len(), first.quads.len());
        assert_eq!(nested.underlines.len(), first.underlines.len());
        assert_eq!(nested.native_views.len(), first.native_views.len());
    }
}

/// The items of `items`, sorted by `order`, whose order is in `orders`.
fn within<'a, T>(
    items: &'a [T],
    orders: &Range<DrawOrder>,
    order: impl Fn(&T) -> DrawOrder,
) -> &'a [T] {
    let start = items.partition_point(|item| order(item) < orders.start);
    let end = items.partition_point(|item| order(item) < orders.end);
    &items[start..end.max(start)]
}
