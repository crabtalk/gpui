//! Shows platform materials composited among a window's GPUI drawing on macOS.
//!
//! Things to check:
//! - The glass and the popover blur the stripes beneath them, and their text,
//!   painted inside them, stays sharp above the material.
//! - The badge painted after the panels sits above them, unblurred.
//! - The two glass pills in the group merge as they come close (macOS 26).
//! - Switching the system between light and dark changes the materials.

#[cfg(target_os = "macos")]
mod example {
    use gpui::{
        AnyElement, App, Bounds, Context, Element, ElementId, GlobalElementId, InspectorElementId,
        IntoElement, LayoutId, Pixels, Window, WindowOptions, div, hsla,
        native_material::{MaterialState, MaterialStyle},
        prelude::*,
        px, rgb,
    };

    /// Paints `child` inside a platform material of `style`.
    struct Material {
        id: ElementId,
        style: MaterialStyle,
        child: AnyElement,
    }

    fn material(id: &'static str, style: MaterialStyle, child: impl IntoElement) -> Material {
        Material {
            id: id.into(),
            style,
            child: child.into_any_element(),
        }
    }

    impl Element for Material {
        type RequestLayoutState = ();
        type PrepaintState = ();

        fn id(&self) -> Option<ElementId> {
            Some(self.id.clone())
        }

        fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
            None
        }

        fn request_layout(
            &mut self,
            _: Option<&GlobalElementId>,
            _: Option<&InspectorElementId>,
            window: &mut Window,
            cx: &mut App,
        ) -> (LayoutId, ()) {
            (self.child.request_layout(window, cx), ())
        }

        fn prepaint(
            &mut self,
            _: Option<&GlobalElementId>,
            _: Option<&InspectorElementId>,
            _: Bounds<Pixels>,
            _: &mut (),
            window: &mut Window,
            cx: &mut App,
        ) {
            self.child.prepaint(window, cx);
        }

        fn paint(
            &mut self,
            id: Option<&GlobalElementId>,
            _: Option<&InspectorElementId>,
            bounds: Bounds<Pixels>,
            _: &mut (),
            _: &mut (),
            window: &mut Window,
            cx: &mut App,
        ) {
            let id = id.expect("a material has an id").clone();
            let state = MaterialState::default();
            let child = &mut self.child;
            if window
                .paint_native_material(&id, &state, self.style, bounds, None, |window| {
                    child.paint(window, cx)
                })
                .is_err()
            {
                child.paint(window, cx);
            }
        }
    }

    struct Showcase;

    impl Render for Showcase {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let stripes = div()
                .absolute()
                .inset_0()
                .flex()
                .children((0..12).map(|index| {
                    div()
                        .flex_1()
                        .h_full()
                        .bg(hsla(index as f32 / 12., 0.7, 0.55, 1.))
                }));
            let label = |text: &'static str| {
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xl()
                    .child(text)
            };
            div()
                .size_full()
                .relative()
                .child(stripes)
                .child(
                    div()
                        .absolute()
                        .left(px(40.))
                        .top(px(40.))
                        .w(px(260.))
                        .h(px(120.))
                        .child(material(
                            "glass",
                            MaterialStyle::Glass {
                                clear: false,
                                tint: None,
                                corner_radius: px(24.),
                                interactive: true,
                            },
                            label("Glass"),
                        )),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(340.))
                        .top(px(40.))
                        .w(px(260.))
                        .h(px(120.))
                        .child(material(
                            "clear",
                            MaterialStyle::Glass {
                                clear: true,
                                tint: Some(hsla(0.6, 0.8, 0.5, 0.3)),
                                corner_radius: px(24.),
                                interactive: false,
                            },
                            label("Clear, tinted"),
                        )),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(40.))
                        .top(px(200.))
                        .w(px(260.))
                        .h(px(160.))
                        .child(material(
                            "popover",
                            MaterialStyle::Popover {
                                corner_radius: px(12.),
                            },
                            label("Popover"),
                        )),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(340.))
                        .top(px(200.))
                        .w(px(260.))
                        .h(px(160.))
                        .child(material(
                            "group",
                            MaterialStyle::Group { spacing: px(24.) },
                            div().size_full().flex().gap(px(12.)).p(px(20.)).children(
                                ["one", "two"].map(|id| {
                                    div().flex_1().h_full().child(material(
                                        id,
                                        MaterialStyle::Glass {
                                            clear: false,
                                            tint: None,
                                            corner_radius: px(40.),
                                            interactive: true,
                                        },
                                        label(id),
                                    ))
                                }),
                            ),
                        )),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(250.))
                        .top(px(140.))
                        .px(px(12.))
                        .py(px(4.))
                        .rounded_full()
                        .bg(rgb(0x111111))
                        .text_color(rgb(0xffffff))
                        .child("Painted after"),
                )
        }
    }

    pub fn run() {
        gpui_platform::application().run(|cx: &mut App| {
            cx.open_window(WindowOptions::default(), |_, cx| cx.new(|_| Showcase))
                .detach();
            cx.activate(true);
        });
    }
}

#[cfg(target_os = "macos")]
fn main() {
    example::run();
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("Native materials are only composited on macOS.");
}
