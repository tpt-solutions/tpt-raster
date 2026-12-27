# Changelog

## Unreleased

Pre-1.0. The API may change.

### Added
- `codec` module, moved from `tpt-canvas-raster`: PNG encode and decode, and zlib compress and
  inflate. `codec::png::decode_rgba8` returns a straight-alpha `Rgba8` surface, so an 8-bit RGBA
  round trip is exact. `codec::png::encode_surface` takes any pixel format, and
  `codec::straight_rgba8` gives the straight bytes.
- `Surface::premultiplied_pixels`, the layout the GPU reference executor uses for comparisons.

### Changed
- Stub crates removed. `tpt-colour`, `tpt-canvas` and `tpt-testkit` are real sibling crates.
  Local geometry and colour helpers live in `geometry` and `colour`, and the crate depends on
  `tpt-colour` for sRGB transfer functions.
- `Surface` implements `tpt_canvas::CanvasBackend`, replacing the stub `RasterBackend` trait.
  Glyph runs without a glyph source, images not registered with `add_image`, images under a
  non-Normal blend mode, and gradients with non-pad spread, non-sRGB interpolation, or unsorted
  or out-of-range stops are counted by `Surface::unsupported()` and skipped.
- The 12 canvas blend modes (`set_blend_mode`) apply to fills, strokes, blurred fills and clears
  through `tpt_colour::composite::blend`. Normal keeps the source-over path.
- Blurs (`fill_path_blurred`) now use three box passes with radii from
  `tpt_canvas::blur::box_radii`, the same widths every backend uses. They were a true Gaussian.
- `draw_image` past the source image's edge repeats the edge pixel (nearest, clamped), as the
  other tpt-canvas backends do. Pixels were previously skipped.
- `clear_path` fades covered pixels toward transparent in proportion to coverage. `fill_path_blurred`
  blurs the coverage mask with a separable Gaussian (sigma in user units). Both respect the clip and
  layers.
- Images registered with `Surface::add_image` draw through `draw_image`: nearest-neighbour
  sampling, the destination quad is anti-aliased, and the clip applies. Images must use the
  target's pixel format.
- `Paint::Pattern` tiles a registered image over the fill, with the image repeating in both
  directions and nearest-neighbour sampling. Patterns with an unregistered or empty image are
  counted by `unsupported()`.
- Glyph runs draw when the context has a glyph source: `Context` lowers each glyph to an outline
  fill before the backend sees it.
- Linear and radial gradients take any number of sorted sRGB stops, clamped at both ends.
  Two-stop gradients keep their original path.
- Clips are coverage masks intersected on push and restored on pop.
- Strokes are built with `tpt_canvas::stroke::stroke_outline` and filled non-zero.
- Layers are offscreen surfaces composited onto their parent with the layer alpha on pop.
- `Rng::below` now takes and returns `usize` (the real `tpt-testkit` signature).

### Added
- `RasterBackend` trait in the `tpt-canvas` stub, implemented for `Surface` in `tpt-raster`, so
  paths and paints from `tpt-canvas` can be drawn through a backend.
- Dual licence: MIT OR Apache-2.0, copyright TPT Solutions.
- Workspace with local stubs for `tpt-color`, `tpt-canvas` and `tpt-testkit`. `tpt-simd` is an
  optional git dependency pinned to `be4f4c4`.
- `Surface` with owned and borrowed buffers, pixel-unit stride, and bounds policy
  (`get_pixel`/`set_pixel` panic, `try_*` report failure).
- Pixel formats `Rgba8`, `Rgba32F`, `Gray8` and `Rgba16F`, with an exhaustive-tested f16.
- `composite_surface` with `SourceOver`, opacity, cross-format and colour-space conversion.
- Remaining Porter-Duff operators and the 15 CSS/SVG blend modes.
- Signed-area rasterizer with NonZero and EvenOdd fill rules, clipping, and solid, linear and
  radial paints.
- Sampling: nearest, bilinear, bicubic (Mitchell) and Lanczos3, with clamp, repeat, mirror and
  transparent edge modes. Transformed image draws, mipmap chains, and mipmapped draws.
- Filters: Gaussian blur, separable and 3×3 convolution, sharpen, Sobel edges, 5×4 colour
  matrices with brightness, contrast, saturate, hue-rotate and sepia presets, and morphology.
- Optional `simd` feature: `round_to_u8_x8`, a SIMD SourceOver composite for Rgba8 destinations (about 1.1–1.4×), and a SIMD separable blur (about 1.1–1.2×). All bit-exact with scalar.
- Opt-in AVX2 build (`.cargo/config.toml`, commented out by default), bit-identical to the default build.
- Stride fuzzing, regression goldens (FNV-1a, six scenes), and a pipeline example.
- Analytic coverage tests for rounded rectangles, thin horizontal and diagonal bands, and a star.
- Byte goldens for a circle, a rounded rectangle and thin lines (literal geometry, platform-independent).
- CI workflow: fmt, clippy, tests on Linux x86_64 and ARM64, macOS and Windows, plus no_std
  builds for wasm32 and thumbv7em.

### Not yet
- SIMD backend beyond rounding and the Rgba8 SourceOver composite. The 10× milestone is not met.
- Surface-backed pattern paint type in `tpt-canvas`.
- Real `tpt-color`, `tpt-canvas` and `tpt-testkit`.
- Crate publishing (`publish = false` until you decide to publish).
- WASM test runner, Criterion benchmarks, and a cross-platform run of the golden suite.
