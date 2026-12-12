//! Views drawn into images by the renderer of a hidden window.

use crate::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, Bounds, Context, DevicePixels, Pixels, Render,
    Size, Task, Window, WindowBounds, WindowOptions, point, px,
};
use anyhow::{Result, anyhow};
use image::RgbaImage;
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(16);
const TIMEOUT: Duration = Duration::from_secs(30);
const MAX_DIMENSION: f32 = 16_384.;

/// What the images a capture's frame drew had come to.
#[derive(Default)]
pub(crate) struct Capture {
    /// An image was still loading.
    pub pending: bool,
    /// An image failed to load.
    pub error: Option<String>,
}

/// Removes the hidden window when the render finishes or is dropped.
struct Closing {
    window: AnyWindowHandle,
    cx: AsyncApp,
}

impl Drop for Closing {
    fn drop(&mut self) {
        let window = self.window;
        self.cx
            .spawn(async move |cx| {
                cx.update_window(window, |_, window, _| window.remove_window())
                    .ok();
            })
            .detach();
    }
}

impl App {
    /// Renders the view `build` makes, laid out at `size`, into an image of
    /// `scale` pixels per logical pixel, in a hidden window of its own. The
    /// image is taken once every image the view draws has loaded, which must
    /// happen within 30 seconds. Each side of the image is at most 16,384
    /// pixels.
    pub fn render_view_to_image<V: Render + 'static>(
        &mut self,
        size: Size<Pixels>,
        scale: f32,
        build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
    ) -> Result<Task<Result<RgbaImage>>> {
        anyhow::ensure!(
            scale.is_finite() && scale > 0.,
            "the image scale must be finite and positive"
        );
        let physical = size.map(|length| f32::from(length) * scale);
        anyhow::ensure!(
            [physical.width, physical.height]
                .iter()
                .all(|length| length.is_finite() && *length > 0. && *length <= MAX_DIMENSION),
            "each side of the image must be between 1 and 16384 pixels"
        );
        anyhow::ensure!(!self.quitting, "app is quitting");
        let handle: AnyWindowHandle = self
            .open_window_sync(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size,
                    ))),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                |window, cx| cx.new(|cx| build(window, cx)),
            )?
            .into();
        let closing = Closing {
            window: handle,
            cx: self.to_async(),
        };
        Ok(self.spawn(async move |cx| {
            let _closing = closing;
            let started = Instant::now();
            loop {
                let image = cx.update_window(handle, |_, window, cx| {
                    window.viewport_size = size;
                    window.scale_factor = scale;
                    window.capture = Some(Capture::default());
                    window.refresh();
                    window.draw(cx).clear(cx);
                    let capture = window.capture.take().unwrap_or_default();
                    if let Some(error) = capture.error {
                        return Err(anyhow!("an image failed to load: {error}"));
                    }
                    if capture.pending {
                        return Ok(None);
                    }
                    let pixels = physical.map(|length| DevicePixels(length.ceil() as i32));
                    window
                        .platform_window
                        .render_scene_to_image(&window.rendered_frame.scene, pixels)
                        .map(Some)
                })??;
                if let Some(image) = image {
                    return Ok(image);
                }
                anyhow::ensure!(
                    started.elapsed() < TIMEOUT,
                    "the view's images did not load within 30 seconds"
                );
                cx.background_executor().timer(POLL).await;
            }
        }))
    }
}
