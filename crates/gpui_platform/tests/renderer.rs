//! Rendering behavior that every platform's renderer must share.
//!
//! These tests draw scenes with [`gpui_platform::current_headless_renderer`]: Metal on macOS,
//! Direct3D 11 on Windows and wgpu on Linux, and read back the pixels.

use anyhow::{Context as _, Result};
use gpui::{
    BorderStyle, Bounds, ColorSpace, ContentMask, Corners, DevicePixels, Edges, Hsla,
    PlatformHeadlessRenderer, Point, Quad, Scene, Size, linear_color_stop, linear_gradient,
};

/// Channels may differ by this much from the expected value, so the assertions hold across
/// drivers and gradient dithering without pinning exact rasterizer output.
const TOLERANCE: u8 = 3;

fn headless_renderer() -> Result<Box<dyn PlatformHeadlessRenderer>> {
    gpui_platform::current_headless_renderer()?.context("this platform has no headless renderer")
}

/// Draws a horizontal gradient from `from` to `to` and returns the pixel halfway along it.
fn gradient_midpoint(
    renderer: &mut dyn PlatformHeadlessRenderer,
    from: Hsla,
    to: Hsla,
    color_space: ColorSpace,
) -> Result<[u8; 4]> {
    // An odd width puts the middle pixel's center exactly halfway along the gradient.
    let (width, height) = (65, 4);
    let bounds = Bounds {
        origin: Point::default(),
        size: Size {
            width: (width as f32).into(),
            height: (height as f32).into(),
        },
    };
    let mut scene = Scene::default();
    scene.insert_primitive(Quad {
        order: 0,
        border_style: BorderStyle::Solid,
        bounds,
        content_mask: ContentMask::new(bounds),
        background: linear_gradient(90., linear_color_stop(from, 0.), linear_color_stop(to, 1.))
            .color_space(color_space),
        border_color: from,
        corner_radii: Corners::default(),
        border_widths: Edges::default(),
    });
    scene.finish();
    let size = Size {
        width: DevicePixels(width),
        height: DevicePixels(height),
    };
    let image = renderer.render_scene_to_image(&scene, size)?;
    Ok(image.get_pixel(width as u32 / 2, height as u32 / 2).0)
}

#[track_caller]
fn assert_color(actual: [u8; 4], expected: [u8; 4]) {
    assert!(
        actual
            .iter()
            .zip(expected)
            .all(|(actual, expected)| actual.abs_diff(expected) <= TOLERANCE),
        "pixel was {actual:?}, expected {expected:?}"
    );
}

#[test]
fn gradients_interpolate_in_their_color_space() -> Result<()> {
    let mut renderer = headless_renderer()?;
    let renderer = renderer.as_mut();

    // Halfway between red and blue, as CSS `color-mix()` gives it in each space.
    let (red, blue) = (gpui::red(), gpui::blue());
    let midpoint = gradient_midpoint(renderer, red, blue, ColorSpace::Srgb)?;
    assert_color(midpoint, [128, 0, 128, 255]);
    let midpoint = gradient_midpoint(renderer, red, blue, ColorSpace::Oklab)?;
    assert_color(midpoint, [140, 83, 162, 255]);

    // Red and blue have only 0 and 1 channels, which every transfer function leaves alone.
    // Mid-tone stops check that the stops are read in the right space: mixing them as linear
    // values gives 118 in sRGB and 117 in Oklab.
    let dark: Hsla = gpui::rgb(0x404040).into();
    let light: Hsla = gpui::rgb(0xc0c0c0).into();
    let midpoint = gradient_midpoint(renderer, dark, light, ColorSpace::Srgb)?;
    assert_color(midpoint, [128, 128, 128, 255]);
    let midpoint = gradient_midpoint(renderer, dark, light, ColorSpace::Oklab)?;
    assert_color(midpoint, [125, 125, 125, 255]);
    Ok(())
}

#[test]
fn a_rounded_content_mask_clips_an_opaque_quad_to_its_corners() -> Result<()> {
    let mut renderer = headless_renderer()?;
    let size_px = 40;
    let bounds = Bounds {
        origin: Point::default(),
        size: Size {
            width: (size_px as f32).into(),
            height: (size_px as f32).into(),
        },
    };
    let mut scene = Scene::default();
    scene.insert_primitive(Quad {
        order: 0,
        border_style: BorderStyle::Solid,
        bounds,
        content_mask: ContentMask {
            bounds,
            corner_radii: Corners::all((size_px as f32 / 2.).into()),
        },
        background: gpui::red().into(),
        border_color: gpui::red(),
        corner_radii: Corners::default(),
        border_widths: Edges::default(),
    });
    scene.finish();
    let image = renderer.render_scene_to_image(
        &scene,
        Size {
            width: DevicePixels(size_px),
            height: DevicePixels(size_px),
        },
    )?;
    assert_color(image.get_pixel(20, 20).0, [255, 0, 0, 255]);
    // Outside the mask's corners only the cleared background shows.
    assert_eq!(
        image.get_pixel(1, 1).0[0],
        0,
        "the masked-off corner is drawn"
    );
    assert_eq!(
        image.get_pixel(38, 38).0[0],
        0,
        "the masked-off corner is drawn"
    );
    Ok(())
}

fn solid_quad(bounds: Bounds<gpui::ScaledPixels>, color: Hsla) -> Quad {
    Quad {
        order: 0,
        border_style: BorderStyle::Solid,
        bounds,
        content_mask: ContentMask::new(bounds),
        background: color.into(),
        border_color: color,
        corner_radii: Corners::default(),
        border_widths: Edges::default(),
    }
}

fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<gpui::ScaledPixels> {
    Bounds {
        origin: Point {
            x: x.into(),
            y: y.into(),
        },
        size: Size {
            width: width.into(),
            height: height.into(),
        },
    }
}

#[test]
fn a_drop_shadow_painted_outside_leaves_its_element_clear() -> Result<()> {
    let mut renderer = headless_renderer()?;
    let element = rect(20., 20., 40., 40.);
    let mut scene = Scene::default();
    scene.insert_primitive(gpui::Shadow {
        order: 0,
        blur_radius: 0f32.into(),
        bounds: rect(10., 10., 60., 60.),
        corner_radii: Corners::default(),
        content_mask: ContentMask::new(rect(0., 0., 80., 80.)),
        color: gpui::red(),
        shape_bounds: rect(15., 15., 50., 50.),
        shape_corner_radii: Corners::default(),
        element_bounds: element,
        element_corner_radii: Corners::default(),
        inset: false.into(),
        pad: 0,
    });
    scene.finish();
    let image = renderer.render_scene_to_image(
        &scene,
        Size {
            width: DevicePixels(80),
            height: DevicePixels(80),
        },
    )?;
    assert!(
        image.get_pixel(17, 40).0[0] > 250,
        "the shadow around the element is missing"
    );
    assert_eq!(
        image.get_pixel(40, 40).0[0],
        0,
        "the shadow covers its element"
    );
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
fn glass_blurs_what_is_beneath_it_and_not_what_is_painted_after() -> Result<()> {
    let mut renderer = headless_renderer()?;
    let mut scene = Scene::default();
    scene.insert_primitive(solid_quad(rect(0., 0., 40., 80.), gpui::red()));
    scene.insert_primitive(solid_quad(rect(40., 0., 40., 80.), gpui::blue()));
    scene.insert_primitive(gpui::BackdropBlur {
        order: 0,
        blur_radius: 8f32.into(),
        bounds: rect(0., 0., 80., 80.),
        content_mask: ContentMask::new(rect(0., 0., 80., 80.)),
        corner_radii: Corners::default(),
        lens: 0f32.into(),
        reach: 0f32.into(),
        magnify: 0.,
        dispersion: 0.,
        gain: 1.,
        saturation: 1.,
        tint: gpui::transparent_black(),
        edge: 0.,
        edge_width: 0f32.into(),
        edge_aa: 1f32.into(),
        opacity: 1.,
        stands_in: false.into(),
        pad: 0,
    });
    scene.insert_primitive(solid_quad(rect(60., 60., 10., 10.), gpui::red()));
    scene.finish();
    let image = renderer.render_scene_to_image(
        &scene,
        Size {
            width: DevicePixels(80),
            height: DevicePixels(80),
        },
    )?;
    let seam = image.get_pixel(40, 40).0;
    assert!(
        seam[0] > 60 && seam[2] > 60,
        "the seam between red and blue is not blurred: {seam:?}"
    );
    assert_color(image.get_pixel(5, 40).0, [255, 0, 0, 255]);
    // Painted after the glass, so drawn sharp over it.
    assert_color(image.get_pixel(65, 65).0, [255, 0, 0, 255]);
    Ok(())
}
