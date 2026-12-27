# tpt-raster

A pure-Rust 2D rasterization and compositing engine for the TPT ecosystem. It turns flattened
paths into anti-aliased coverage, composites pixels with Porter-Duff and CSS/SVG blend modes,
samples images, and runs convolution, colour and morphology filters.

- `no_std` + `alloc` for the core. No `unsafe` code.
- All pixel math is `f32`. Conversion to `u8` goes through one function, `round_to_u8`.
- Output is meant to be deterministic: the same inputs give the same bytes on every platform.

**Status: pre-1.0.** Phases 0–2 and 4 of [TODO.md](TODO.md) are implemented on the scalar path.
The SIMD backend (Phase 3) is partial. Rounding and SourceOver composite are implemented on tpt-simd and match the scalar code bit for bit. The composite only helps Rgba8 destinations, by about 1.1–1.4×, and the 10× milestone is not met. Cross-platform identity has not been verified.

## Layout

| Module | Purpose |
| --- | --- |
| `surface` | Pixel buffers, owned or borrowed, with stride |
| `pixel` | `Rgba8`, `Rgba32F`, `Gray8`, `Rgba16F` (hand-rolled f16) |
| `rasterize` | Coverage masks from paths, fills with solid, linear or radial paints |
| `composite` | `SourceOver` and `composite_surface`, with colour-space conversion |
| `modes` | Remaining Porter-Duff operators and the 15 CSS/SVG blend modes |
| `sample` | Nearest, bilinear, bicubic and Lanczos3 sampling, edge modes, mipmaps, image draws |
| `filter` | Gaussian blur, convolution, sharpen, Sobel, colour matrices, morphology |
| `round` | The single f32 → u8 rounding function |

Surface values are straight alpha. Compositing and filtering work in premultiplied space.

## Build and test

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build -p tpt-raster --no-default-features --target thumbv7em-none-eabihf
cargo build -p tpt-raster --no-default-features --target wasm32-unknown-unknown

# Example: the spec §4 pipeline as ASCII.
cargo run -p tpt-raster --example pipeline

# Opt-in: build the SIMD kernels for AVX2-class CPUs (x86_64 only). The output is bit-identical
# to the default build. Either uncomment the `[build]` block in `.cargo/config.toml`, or run:
RUSTFLAGS="-C target-cpu=x86-64-v3" cargo test -p tpt-raster --features simd --release

# Slow fuzz run (about 30 s):
cargo test -p tpt-raster --test rasterize -- --ignored
```

The colour, vector and test crates are the real sibling crates, path-pinned in the workspace
manifest: `tpt-colour` (colour spaces and transfer functions), `tpt-canvas` (paths, paints, the
`CanvasBackend` trait) and `tpt-testkit` (dev-dependency only, `fuzz` feature). `tpt-raster` owns
rasterisation: `Surface` implements `CanvasBackend`, and operations it cannot draw yet are counted
by `Surface::unsupported()` rather than drawn wrong.

## Licence

Dual-licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

Copyright (c) 2026 TPT Solutions.
