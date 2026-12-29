# Release Notes

This file records changes that affect applications using GPUI's published
crates. Each release's notes are copied from here into the
[GitHub release](https://github.com/zed-industries/gpui/releases).

## Adding an entry

Add an entry under **Unreleased** in the same pull request as any change that
an application using GPUI could notice:

- Public API additions, removals, and signature changes.
- Behavior changes, including on a single platform or display backend.
- Bug fixes that applications could observe.
- New platform support, or changes to system requirements or dependencies.

Changes to CI, tests, benchmarks, examples, internal refactoring, and
documentation don't need an entry. Neither do changes to benchmark and test
tooling, such as APIs behind the `bench-support` and `test-support` features.

Write one line per change, prefixed with the main crate, in the section that
fits:

- **Breaking changes**: anything that can stop existing code from compiling or
  change its behavior. Say how to migrate.
- **Added**: new APIs and features.
- **Changed**: other changes to existing behavior.
- **Fixed**: bug fixes.

```markdown
- gpui_platform_windows: Apply mouse wheel setting changes without restarting the app. ([#123](https://github.com/zed-industries/gpui/pull/123))
```

Link the pull request once it's open. When a release is cut, the maintainer
renames **Unreleased** to the version and date, and starts a new empty
**Unreleased** section above it.

## Unreleased

### Breaking changes

- gpui: `CompositionNode` has a `NativeView` variant, a native view painted after the first material, which a platform stacks at that place in the plan.
- gpui: `Primitive` has a `MaterialBoundary` variant, where a material starts or ends, which renderers don't draw.
- gpui: `Shadow` has `element_bounds` and `element_corner_radii`, the shape a drop shadow cuts out of itself; leave them empty to cut nothing out. Renderers outside this repository read eight more words in each shadow. `Primitive` and `PrimitiveBatch` have a `BackdropBlur` variant, which a renderer without glass ignores.
- gpui: `ContentMask` has `corner_radii` and `rounded_bounds`, the rectangle they round, and an element with `overflow` hidden clips its children to its rounded shape, inset by its border. Build a rectangular mask with `ContentMask::new` and a rounded one with `ContentMask::rounded`, and cut one with `ContentMask::clip`. Every primitive's GPU layout carries both, so renderers outside this repository read eight more words after each content mask's bounds.
- gpui: A scroll event only scrolls the axes an element sets to `Overflow::Scroll`, and is no longer remapped onto the other axis. `restrict_scroll_to_axis` is removed: its behavior, locking a pixel-based gesture to its dominant axis, applies everywhere.
- gpui: `KeyDownEvent` and `KeyUpEvent` have a `layout` field. Code that builds them sets `layout: None`.
- gpui_platform: Rename the platform backend and renderer crates: `gpui_macos`, `gpui_windows`, `gpui_linux`, `gpui_ios`, `gpui_web` and `gpui_apple` are now `gpui_platform_macos`, `gpui_platform_windows`, `gpui_platform_linux`, `gpui_platform_ios`, `gpui_platform_web` and `gpui_platform_apple`; `gpui_wgpu` and `gpui_d3d11` are now `gpui_renderer_wgpu` and `gpui_renderer_d3d11`; and `scheduler` is now `gpui_scheduler`. Update dependencies and `use` paths that name these crates directly. ([#284](https://github.com/zed-industries/gpui/pull/284))
- gpui: Update the re-exported `accesskit` crate from 0.24 to 0.25. Applications that build `accesskit` values directly should follow the [accesskit 0.25 changelog](https://github.com/AccessKit/accesskit/blob/main/common/CHANGELOG.md); `accesskit::Tree` is now a deprecated alias for `accesskit::TreeInfo`. ([#336](https://github.com/zed-industries/gpui/pull/336))
- gpui: `#[gpui::test]` and `#[gpui::property_test]` install `env_logger` before running the test, unless the process already has a logger, so a failing test's output includes what it logged. `RUST_LOG` sets the filter; without it only errors are logged. A test body that installs its own logger with a call that panics when one is already set, such as `env_logger::init()`, now panics: use `try_init()` or drop the call and set `RUST_LOG`. ([#340](https://github.com/zed-industries/gpui/pull/340))
- gpui: Remove `guess_compositor` and `GraphicalEnvironment::guess_compositor` on Linux and FreeBSD. Use `App::compositor_name` for the compositor the platform connected to, or read the `GraphicalEnvironment` fields to see which display variables are set. ([#345](https://github.com/zed-industries/gpui/pull/345))
- gpui: `WindowParams::bounds` is replaced by `window_bounds: WindowBounds`, so a platform backend knows when it creates a window whether it opens windowed, maximized or fullscreen. Backends now apply that state themselves; `Window::new` no longer calls `zoom` or `toggle_fullscreen` after `Platform::open_window`. A backend outside this repository should read the bounds with `window_bounds.get_bounds()` and call its own `zoom` or `toggle_fullscreen` when opening a maximized or fullscreen window. ([#350](https://github.com/zed-industries/gpui/pull/350))

### Added

- gpui: Build, read, and act on the accessibility tree from inside the application without a connected screen reader.
- gpui: Expose long-press callbacks on elements and the platform's horizontal size class on windows.
- gpui_platform_ios: Allow apps to pin window appearance. The status bar follows the window appearance by default.
- gpui_platform_macos: Set the radius a `Blurred` window background blurs with, through `WindowOptions::window_background_blur` and `Window::set_background_blur`. `None` keeps the system material's radius.
- gpui: Add `App::render_view_to_image` behind the `headless-renderer` feature, which renders a view into an image in a hidden window once its images have loaded, and `PlatformWindow::render_scene_to_image`, implemented on macOS.
- gpui: Key events carry `layout`, a `KeyLayout` of what the pressed key gives with and without shift and whether shift was held, which macOS fills for text keys.
- gpui: Add `InteractiveText::hoverable_tooltip`, a tooltip that stays open while the pointer moves into it.
- gpui: Add `Window::gpu_time`, the GPU time a window's frames have taken, measured on macOS.
- gpui_platform_apple: Add glass: `Window::paint_backdrop_blur` paints what is already beneath its bounds back blurred, lensed, saturated and tinted through a `GlassEffect`, and `Window::backdrop_blurs` lists the last frame's. Only the Metal renderer draws it. A window that paints glass presents from drawables that aren't framebuffer-only.
- gpui: Add `Window::paint_drop_shadows_outside`, drop shadows with their element's shape cut out, for an element whose fill doesn't cover what is under it.
- gpui: Add native material scopes: `Window::paint_native_material` paints a platform material (`native_material::MaterialStyle`) with content inside it, `Window::native_materials` lists the last frame's, and `Window::native_surfaces` says whether the platform hosts them. `Scene::composition` is the plan a platform stacks a frame by, and `Scene::batches_in` the batches of one order range. No platform hosts materials yet.
- gpui_platform_macos: Composite native materials: glass (`NSGlassEffectView` on macOS 26), popover blur (`NSVisualEffectView`) and glass groups, with what is painted inside them drawn above the material and what is painted after in layers above it, all presented in one transaction. `Window::composition_error` says why a frame's materials weren't composited. A frame without materials draws as before.
- gpui: `Window::paint_native_material` takes the `GlassEffect` to draw in the material's place where a frame's materials aren't composited; it stands in as a `BackdropBlur` with `stands_in` set, which composited frames skip.
- gpui_platform_ios: Composite native materials, as on macOS: Liquid Glass (`UIGlassEffect`, iOS 26) and glass groups, or the system material blur before iOS 26 and for popovers.
- gpui: Add `Entity::cached_movable` and `AnyView::cached_movable`: a cached view clipped to its bounds that is replayed where it moves to, without rendering again, while it paints nothing that takes input or records a position.
- gpui_renderer_d3d11: Copy shared D3D11 textures into a window's sprite atlas on Windows, through `Window::insert_image`, `Window::update_image` and `PlatformAtlas::shared_texture_adapter`, with a completion that runs once the GPU has read the texture. Add `RenderImage::blank` for the image a copied texture is drawn as.
- gpui: Add `MissingGlyph::for_text_indices`, which turns the text indices of glyphs that exhausted font fallback into one report per grapheme cluster, for platform text systems that implement `set_missing_glyph_sink`. ([#385](https://github.com/zed-industries/gpui/pull/385))
- gpui_platform_macos, gpui_platform_windows: `App::on_missing_glyphs` reports graphemes no font covers, as it already did on Linux and the web. Core Text counts glyphs drawn from its LastResort placeholder font as missing. ([#385](https://github.com/zed-industries/gpui/pull/385))
- gpui: Add `StatefulInteractiveElement::aria_disabled` to mark elements disabled in the accessibility tree. ([#321](https://github.com/zed-industries/gpui/pull/321))
- gpui_platform: `current_headless_renderer` returns a Direct3D 11 renderer on Windows, so headless screenshot tests and GPU benchmarks run there with the same pipelines that draw windows. ([#282](https://github.com/zed-industries/gpui/pull/282))
- gpui_platform_windows: Files can be dragged out of a window into other apps, as on macOS and Wayland. ([#316](https://github.com/zed-industries/gpui/pull/316))
- gpui_scheduler: Add `dedicated()` to `BackgroundExecutor` and `LocalExecutor`, returning a `DedicatedBuilder` that names the thread dedicated work runs on: `executor.dedicated().name("worker").spawn(f)`. `Scheduler` implementations that create threads can override the new `Scheduler::spawn_dedicated_with` to honor the name. ([#352](https://github.com/zed-industries/gpui/pull/352))

### Changed

- gpui_macros: The derives and attribute macros name gpui by the calling crate's own dependency on it, whatever its key, or as `bezel::gpui` in a crate that depends on bezel alone, instead of always as `::gpui`.
- gpui: A cached view keeps its cache when an ancestor view renders again, instead of rendering again with it.
- gpui: Fail to load images that would decode to more than 512 MiB, or to more than 128 MiB per animation frame, instead of allocating memory for them. ([#291](https://github.com/zed-industries/gpui/pull/291))
- gpui_platform_apple: Debug builds that compile `test-support` no longer turn off `framebufferOnly` on window layers, so they present windows the same way release builds do. `Window::render_to_image` renders offscreen and never needed it. ([#354](https://github.com/zed-industries/gpui/pull/354))
- gpui: No longer depends on `regex`. SVG text picks an emoji font using `icu_properties`, already a dependency through `url`, which also recognizes the emoji added in Unicode 17.
- gpui_platform_linux: No longer depends on `smol`, and `gpui`'s `hot-reload` feature uses `async-io` directly instead of `smol`. The Linux sleep and wake listener now runs on GPUI's background executor instead of smol's global executor. ([#297](https://github.com/zed-industries/gpui/pull/297))
- gpui: `FileDragPaths::new` resolves relative paths against the current working directory and leaves out paths that can't be resolved, such as empty ones, so a file dragged out of a window is the same file on every platform. On Wayland, relative paths were previously left out of the drag. ([#316](https://github.com/zed-industries/gpui/pull/316))
- gpui: The profiler and hang detector read the time from the app's scheduler clock instead of the system clock, so under `TestAppContext` they measure the deterministic test clock: work only takes time when the test advances the clock. ([#288](https://github.com/zed-industries/gpui/pull/288))
- gpui: `paint_line` skips lines that lie entirely above or below the content mask and works out glyph paint state once per line instead of once per glyph, so text paints faster. A background appearance set while text is being painted, such as from an underline handler, may apply to that text only from the next frame. ([#309](https://github.com/zed-industries/gpui/pull/309))
- gpui: Replaying cached views is faster: a layer without nested layers is re-inserted with the bounds recorded when it was painted instead of being rebuilt, and fewer copies are made of each primitive added to the scene. ([#310](https://github.com/zed-industries/gpui/pull/310))

### Fixed

- gpui: Content in a rounded, clipped element keeps to its corners when a scroller cuts the element, and when the content has a border or rounded corners of its own.
- gpui_platform_macos: A native view inside a rounded, clipped element is clipped to its rounded corners rather than to their bounds.
- gpui_platform_macos: A native view painted after a material is stacked among the composited layers, so the window's drawing beneath it no longer covers it.
- gpui_platform_macos: The pointer over a native view stacked among materials no longer overflows the stack: the composition's view answers AppKit's hit test for it, and the GPUI view's hit test returns only its own descendants again. 0.4.2 crashed this way.
- gpui: What shares the draw order of a native view stacked among materials (what is under it, and what is painted elsewhere at the same depth, such as a toolbar's icons) is drawn beneath it. 0.4.2 and 0.4.3 drew none of it.
- gpui: A mouse move without the left button held no longer starts a drag, and ends one whose release the window was never sent.
- gpui: An svg sprite no longer samples past its atlas tile into the one packed next to it.
- gpui: Once the pointer leaves the window, the last position it had no longer hit-tests as hovered.
- gpui: An image with an auto height keeps its proportions when a maximum width narrows it.
- gpui_platform_macos: A window is ordered front once its first frame is drawn, so it never opens as a black rectangle.
- gpui_platform_macos: Closing a window no longer raises `NSRangeException` after the touch bar observed it.
- gpui_platform_macos: In native fullscreen, the titlebar overlay takes window drags again.
- gpui: Route pinch gestures through scroll hit testing and accumulate trackpad motion before locking an axis.

- gpui_platform_apple: Shape characters a font lacks with the fonts it lists as fallbacks on macOS and iOS when the app added those fonts with `add_fonts`. Core Text looked fallback families up only among installed fonts and used a system font instead. ([#380](https://github.com/zed-industries/gpui/pull/380))
- gpui_renderer_wgpu: Shape characters a font lacks with the fonts it lists as fallbacks on Linux and the web. ASCII characters went to a system font instead, and so did characters only a fallback family's other faces cover, such as a glyph only its Bold face has. ([#380](https://github.com/zed-industries/gpui/pull/380))
- gpui_platform_apple: Keep a byte order mark (U+FEFF) that starts a font run on macOS and iOS. gpui dropped it before Core Text shaped the line, so every glyph after it in the line reported the index of the character before it, and hit testing and cursor positions there were off by one character. ([#383](https://github.com/zed-industries/gpui/pull/383))
- gpui_platform_windows: Break ligatures between two runs of one font that have an empty run between them, as between any other runs. DirectWrite shaped such runs as one, so a ligature such as `>>` formed across them. ([#383](https://github.com/zed-industries/gpui/pull/383))
- gpui_platform_windows: Kern text and position marks like macOS and Linux. DirectWrite applied only the ligature features gpui listed, so pairs such as "AV" and "To" kept their unkerned spacing, and fonts lost their `curs`, `abvm` and `blwm` positioning outside the scripts DirectWrite applies them to. Setting one of these font features to 0 still turns it off, except where DirectWrite requires it, such as `curs` in Arabic. ([#377](https://github.com/zed-industries/gpui/pull/377))
- gpui_platform_linux: `Window::request_attention` asks the compositor to mark the window as wanting attention on Wayland, where it did nothing. ([#307](https://github.com/zed-industries/gpui/pull/307))
- gpui_platform_windows: Omit the hidden native `TitleBar` from the Windows UI Automation tree when a window draws its own titlebar (`appears_transparent: true` or `titlebar: None`), so offscreen native Minimize/Maximize/Close buttons no longer duplicate custom caption buttons. ([#322](https://github.com/zed-industries/gpui/pull/322))
- gpui: `gpui::block_on` no longer deadlocks when called re-entrantly, by updating `pollster` to 1.0. ([#336](https://github.com/zed-industries/gpui/pull/336))
- gpui: Cached views redraw when the rem size changes through `Window::set_rem_size` or `Window::with_rem_size`, instead of replaying output laid out with the old rem size. ([#345](https://github.com/zed-industries/gpui/pull/345))
- gpui_platform_macos: `primary_display` returns `None` and windows open without a display when AppKit lists no screens, instead of panicking. ([#345](https://github.com/zed-industries/gpui/pull/345))
- gpui_platform_windows: Looking up a font that isn't installed no longer blocks the UI thread for a forced refresh of the system font collection. Fonts installed while the app runs are still found. ([#352](https://github.com/zed-industries/gpui/pull/352))
- gpui_platform_windows: Showing and dismissing system notifications no longer blocks the UI thread. Toasts are posted from a worker thread, as on macOS and Linux. ([#352](https://github.com/zed-industries/gpui/pull/352))
- gpui_platform_linux: Wayland layer-shell windows keep explicitly requested dimensions and use compositor suggestions only for dimensions requested as zero.
- gpui_platform_windows: A font's fallback families are found among the fonts added with `add_fonts` too, not only the system's, so a bundled fallback font such as an icon font is used. ([#312](https://github.com/zed-industries/gpui/pull/312))
- gpui_platform_windows: `all_font_names` lists typographic family names too, such as `Segoe UI Variable`, which DirectWrite knows only as `Segoe UI Variable Text`, `Segoe UI Variable Display` and others. ([#312](https://github.com/zed-industries/gpui/pull/312))
- gpui_platform_windows: A fallback family is used for every character any of its faces covers, not only the characters its regular face covers, so a fallback whose bold face has extra glyphs draws them in bold text. ([#341](https://github.com/zed-industries/gpui/pull/341))
- gpui: `#[gpui::bench]`, `bench_group!`, and `bench_main!` reach Criterion through gpui, so a benchmark crate no longer needs its own `criterion` dependency to use them. ([#286](https://github.com/zed-industries/gpui/pull/286))
- gpui: `actions!` and the code generated by gpui's derive and attribute macros name gpui by absolute path, so a local item called `gpui` no longer breaks them. ([#286](https://github.com/zed-industries/gpui/pull/286))
- gpui_util: `debug_panic!` no longer requires the calling crate to depend on `log`. ([#286](https://github.com/zed-industries/gpui/pull/286))
- gpui: A file dropped onto a window from another application is no longer ignored when the last input before the drag was a key press. ([#323](https://github.com/zed-industries/gpui/pull/323))
- gpui_platform_linux: On X11, `window_min_size` is converted to device pixels, so a window with a scale factor above 1 can no longer be resized smaller than its minimum size. ([#302](https://github.com/zed-industries/gpui/pull/302))
- gpui_renderer_wgpu: Typing or deleting a character drawn with a fallback font, such as an emoji, a symbol or CJK text, no longer moves the line up or down on Linux and the web. A line's ascent and descent come from the fonts its runs ask for, as on macOS. ([#319](https://github.com/zed-industries/gpui/pull/319))
- gpui_platform_windows: Typing or deleting a character drawn with a fallback font no longer moves the line up or down. A line's ascent and descent come from the fonts its runs ask for, as on macOS and Linux, so a run in a taller font set explicitly now counts towards them too. ([#319](https://github.com/zed-industries/gpui/pull/319))
- gpui_platform_windows: Windows open at their requested position instead of a few pixels off (frameless windows 4 px too high, windows with a system title bar 12 px too low at 100% scale), because the window frame is no longer assumed to be split evenly on each side. ([#318](https://github.com/zed-industries/gpui/pull/318))
- gpui_platform_windows: Fonts with no family name in the user's locale or in English are listed under their first name instead of being left out with an error. ([#327](https://github.com/zed-industries/gpui/pull/327))
- gpui: `Window::layout_bounds` no longer panics with "parent absolute outer origin should be cached". ([#333](https://github.com/zed-industries/gpui/pull/333))
- gpui_platform_apple: A variable font added with `add_fonts` now provides each of its named instances, so asking for bold draws its Bold instance instead of the default one. Font collections added from bytes provide each of their fonts too. ([#313](https://github.com/zed-industries/gpui/pull/313))
- gpui_renderer_wgpu: A variable font is now loaded once per named instance, and glyphs are measured and drawn at the instance's weight, so asking for bold draws bold instead of the default instance. ([#313](https://github.com/zed-industries/gpui/pull/313))
- gpui_platform_windows: A font whose extra variation axes give it a different weight-stretch-style family name, such as a variable font with a `MONO` axis, can now be selected by its typographic family name. ([#313](https://github.com/zed-industries/gpui/pull/313))
- gpui_platform_windows: Send `MouseExited` when the pointer leaves a window, so hover listeners and tooltips end as they do on other platforms. Moving the pointer between a window's content and its title bar or frame no longer counts as leaving it. ([#326](https://github.com/zed-industries/gpui/pull/326))
- gpui_platform_windows: Windows are shown for the first time only after their first frame is presented, whether they open with `show: true` or are shown later by `activate_window`, so they no longer appear empty or fully transparent for a frame while opening. ([#350](https://github.com/zed-industries/gpui/pull/350))
- gpui_platform_windows: Windows opened maximized or fullscreen appear in that state straight away instead of at their restore size first, and their first frame is drawn at the final size. A window opened maximized with `focus: false` no longer takes focus. ([#350](https://github.com/zed-industries/gpui/pull/350))
- gpui_platform_windows: Windows with a hidden title bar now have the same resize areas along the top edge and corners as windows with a system title bar. The top corners were too wide, and resizing from the sides didn't reach as far up. ([#350](https://github.com/zed-industries/gpui/pull/350))
- gpui_platform_windows: When the display scale changes, maximized windows with a system title bar keep the right size instead of drawing past the bottom of the window, and windows whose size in pixels doesn't change still update to the new scale. ([#350](https://github.com/zed-industries/gpui/pull/350))
- gpui_platform: An image drawn larger than its pixel size no longer shows a faint line of what's next to it in the sprite atlas along its edges, on every renderer. ([#370](https://github.com/zed-industries/gpui/pull/370))
- gpui: A mouse click still fires when a key is pressed or auto-repeats between pressing and releasing the button. ([#356](https://github.com/zed-industries/gpui/pull/356))
- gpui_renderer_wgpu: Linear gradients mix their colors in the color space they ask for, as on macOS and Windows. An sRGB gradient was darker towards its middle, and an Oklab one was mixed from the wrong values. ([#353](https://github.com/zed-industries/gpui/pull/353))
- gpui_renderer_wgpu: Draw colors correctly on surfaces that support only sRGB texture formats. Every color was gamma-encoded twice and came out too light. On backends that can't reinterpret a surface's format, such as OpenGL and WebGL, gpui logs a warning instead. ([#353](https://github.com/zed-industries/gpui/pull/353))
