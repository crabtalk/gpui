#![cfg(feature = "test-support")]

use gpui::{
    Context, HitboxBehavior, InteractiveElement as _, IntoElement, ParentElement as _, PinchEvent,
    Render, Styled as _, TestAppContext, TouchPhase, VisualTestContext, Window, div, point, px,
    size,
};
use std::{cell::Cell, rc::Rc};

struct PinchTarget {
    overlay: HitboxBehavior,
    deliveries: Rc<Cell<usize>>,
}

impl Render for PinchTarget {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let deliveries = self.deliveries.clone();
        let child = div().size(px(40.));
        let child = match self.overlay {
            HitboxBehavior::Normal => child,
            HitboxBehavior::BlockMouseExceptScroll => child.block_mouse_except_scroll(),
            HitboxBehavior::BlockMouse => child.occlude(),
        };

        div().size_full().child(
            div()
                .size(px(100.))
                .on_pinch(move |_, _, _| deliveries.set(deliveries.get() + 1))
                .child(child),
        )
    }
}

fn pinch_target(
    cx: &mut TestAppContext,
    overlay: HitboxBehavior,
) -> (VisualTestContext, Rc<Cell<usize>>) {
    let deliveries = Rc::new(Cell::new(0));
    let window = cx.add_window(|_, _| PinchTarget {
        overlay,
        deliveries: deliveries.clone(),
    });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(size(px(200.), px(200.)));
    visual.update(|window, cx| window.draw(cx).clear(cx));
    (visual, deliveries)
}

fn pinch(visual: &mut VisualTestContext, coordinate: f32) {
    visual.simulate_event(PinchEvent {
        position: point(px(coordinate), px(coordinate)),
        delta: 0.25,
        modifiers: Default::default(),
        phase: TouchPhase::Moved,
    });
}

#[gpui::test]
fn pinch_passes_through_child_that_allows_scroll(cx: &mut TestAppContext) {
    let (mut visual, deliveries) = pinch_target(cx, HitboxBehavior::BlockMouseExceptScroll);
    pinch(&mut visual, 20.);
    assert_eq!(deliveries.get(), 1);
}

#[gpui::test]
fn pinch_reaches_target_after_keyboard_input(cx: &mut TestAppContext) {
    let (mut visual, deliveries) = pinch_target(cx, HitboxBehavior::Normal);
    visual.simulate_keystrokes("tab");
    visual.update(|window, _| assert!(window.last_input_was_keyboard()));
    pinch(&mut visual, 20.);
    assert_eq!(deliveries.get(), 1);
}

#[gpui::test]
fn occluding_overlay_blocks_pinch(cx: &mut TestAppContext) {
    let (mut visual, deliveries) = pinch_target(cx, HitboxBehavior::BlockMouse);
    pinch(&mut visual, 20.);
    assert_eq!(deliveries.get(), 0);
    pinch(&mut visual, 60.);
    assert_eq!(deliveries.get(), 1);
}

#[gpui::test]
fn pinch_outside_hitbox_is_ignored(cx: &mut TestAppContext) {
    let (mut visual, deliveries) = pinch_target(cx, HitboxBehavior::Normal);
    pinch(&mut visual, 150.);
    assert_eq!(deliveries.get(), 0);
    pinch(&mut visual, 60.);
    assert_eq!(deliveries.get(), 1);
}
