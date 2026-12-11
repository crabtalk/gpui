#![cfg(feature = "test-support")]

use gpui::{
    Context, TestAppContext, VisualTestContext, Window,
    accesskit::{Action, ActionRequest, Role, TreeId},
    div,
    prelude::*,
    px, rgb,
};

struct RoundedQuad;

impl Render for RoundedQuad {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size(px(64.))
            .rounded_md()
            .border_2()
            .border_color(rgb(0x224466))
            .bg(rgb(0x6688aa))
    }
}

#[gpui::test]
async fn painted_quads_reports_each_paint_call_once(cx: &mut TestAppContext) {
    let window = cx
        .update(|cx| cx.open_window(Default::default(), |_, cx| cx.new(|_| RoundedQuad)))
        .await
        .unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();

    cx.update(|window, _| {
        let width = 64. * window.scale_factor();
        let quads: Vec<_> = window
            .painted_quads()
            .into_iter()
            .filter(|quad| quad.bounds.size.width.0 == width)
            .collect();
        assert_eq!(quads.len(), 2);
        assert!(quads.iter().all(|quad| quad.corner_radii.top_left.0 > 0.));
        assert_eq!(
            quads
                .iter()
                .filter(|quad| quad.border_widths.top.0 > 0.)
                .count(),
            1
        );
    });
}

#[derive(Default)]
struct AccessibilityButton {
    clicks: u32,
}

impl Render for AccessibilityButton {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("accessibility-button")
            .size(px(64.))
            .role(Role::Button)
            .aria_label("Click counter")
            .on_click(cx.listener(|button, _, _, _| button.clicks += 1))
    }
}

#[gpui::test]
async fn requested_accessibility_tree_supports_actions(cx: &mut TestAppContext) {
    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|_| AccessibilityButton::default())
            })
        })
        .await
        .unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    cx.update(|window, _| {
        assert!(window.a11y_tree().is_none());
        window.request_a11y_tree(true);
    });
    cx.run_until_parked();

    cx.update(|window, cx| {
        let target_node = window
            .a11y_tree()
            .unwrap()
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::Button && node.label() == Some("Click counter"))
            .unwrap()
            .0;
        window.perform_a11y_action(
            ActionRequest {
                action: Action::Click,
                target_tree: TreeId::ROOT,
                target_node,
                data: None,
            },
            cx,
        );
    });
    let button = window.root(&mut cx).unwrap();
    assert_eq!(button.read_with(&cx, |view, _| view.clicks), 1);
}
