//! `tpt_canvas::CanvasBackend` on `Surface`: a backend-generic caller produces the same pixels
//! as calling `rasterize_path` directly, through both static and `dyn` dispatch.

use tpt_canvas::color::{Color, ColorSpace, Stop};
use tpt_canvas::image::{ImageId, ImageRef};
use tpt_canvas::path::{Path, PathBuilder};
use tpt_canvas::style::StrokeStyle;
use tpt_canvas::style::{BlendMode, FillRule, Paint, SpreadMode};
use tpt_canvas::{Affine2 as CanvasAffine2, CanvasBackend, Rect, Vec2};
use tpt_raster::Surface;
use tpt_raster::colour::ColorSpaceId;
use tpt_raster::geometry::{Affine2, FlattenedPath, Paint as DevicePaint};
use tpt_raster::pixel::{Rgba8, Rgba32F};
use tpt_raster::rasterize::rasterize_path;

/// Draws two overlapping shapes through the trait alone, as tpt-canvas would.
fn draw_scene<B: CanvasBackend + ?Sized>(backend: &mut B) {
    let mut sq = PathBuilder::new();
    sq.rect(1.0, 1.0, 6.0, 6.0);
    let square = sq.build();
    let mut tr = PathBuilder::new();
    tr.move_to(4.0, 0.5);
    tr.line_to(9.5, 9.5);
    tr.line_to(0.5, 9.5);
    tr.close();
    let tri = tr.build();

    backend.fill_path(
        &square,
        &Paint::Solid(Color::rgba(1.0, 0.0, 0.0, 0.6)),
        FillRule::NonZero,
    );
    backend.fill_path(
        &tri,
        &Paint::LinearGradient {
            start: Vec2 { x: 0.0, y: 0.0 },
            end: Vec2 { x: 10.0, y: 0.0 },
            stops: vec![
                Stop {
                    offset: 0.0,
                    color: Color::rgba(0.0, 0.0, 1.0, 1.0),
                },
                Stop {
                    offset: 1.0,
                    color: Color::rgba(0.0, 1.0, 0.0, 0.5),
                },
            ],
            spread: SpreadMode::Pad,
            space: ColorSpace::Srgb,
        },
        FillRule::EvenOdd,
    );
}

/// The pixel at `(x, y)`. Surfaces made by `Surface::new` have stride equal to width.
fn px(s: &Surface<'_, Rgba8>, x: u32, y: u32) -> [u8; 4] {
    s.as_slice()[(y * s.width() + x) as usize]
}

/// The same scene rasterized directly, with the device-space types.
fn direct<P: tpt_raster::pixel::PixelFormat>() -> Surface<'static, P> {
    let mut s = Surface::<P>::new(10, 10, ColorSpaceId::Srgb).unwrap();
    let mut square = FlattenedPath::new();
    square.push_contour(vec![[1.0, 1.0], [7.0, 1.0], [7.0, 7.0], [1.0, 7.0]]);
    let mut tri = FlattenedPath::new();
    tri.push_contour(vec![[4.0, 0.5], [9.5, 9.5], [0.5, 9.5]]);
    rasterize_path(
        &mut s,
        &square,
        &Affine2::IDENTITY,
        FillRule::NonZero,
        &DevicePaint::Solid([1.0, 0.0, 0.0, 0.6]),
    )
    .unwrap();
    rasterize_path(
        &mut s,
        &tri,
        &Affine2::IDENTITY,
        FillRule::EvenOdd,
        &DevicePaint::Linear {
            start: [0.0, 0.0],
            end: [10.0, 0.0],
            from: [0.0, 0.0, 1.0, 1.0],
            to: [0.0, 1.0, 0.0, 0.5],
        },
    )
    .unwrap();
    s
}

#[test]
fn backend_generic_draw_matches_direct_rasterize_rgba8() {
    let mut s = Surface::<Rgba8>::new(10, 10, ColorSpaceId::Srgb).unwrap();
    draw_scene(&mut s);
    assert_eq!(s.as_slice(), direct::<Rgba8>().as_slice());
    assert_eq!(s.unsupported(), 0);
}

#[test]
fn backend_generic_draw_matches_direct_rasterize_rgba32f() {
    let mut s = Surface::<Rgba32F>::new(10, 10, ColorSpaceId::Srgb).unwrap();
    draw_scene(&mut s);
    assert_eq!(s.as_slice(), direct::<Rgba32F>().as_slice());
}

#[test]
fn dyn_dispatch_draws_the_same_pixels() {
    let mut s = Surface::<Rgba8>::new(10, 10, ColorSpaceId::Srgb).unwrap();
    let backend: &mut dyn CanvasBackend = &mut s;
    draw_scene(backend);
    assert_eq!(s.as_slice(), direct::<Rgba8>().as_slice());
}

#[test]
fn non_finite_path_is_ignored_not_an_error() {
    let mut s = Surface::<Rgba8>::new(4, 4, ColorSpaceId::Srgb).unwrap();
    let mut bad = FlattenedPath::new();
    bad.push_contour(vec![[f32::NAN, 0.0], [2.0, f32::INFINITY], [1.0, 3.0]]);
    rasterize_path(
        &mut s,
        &bad,
        &Affine2::IDENTITY,
        FillRule::NonZero,
        &DevicePaint::Solid([1.0; 4]),
    )
    .unwrap();
    assert!(s.as_slice().iter().all(|p| *p == [0u8; 4]));
}

#[test]
fn transform_stack_applies_and_pops() {
    // A 2x translation pushed then popped: the square lands at x 2..4 while pushed,
    // and at its original place afterwards.
    let mut sq = PathBuilder::new();
    sq.rect(0.0, 0.0, 2.0, 2.0);
    let square = sq.build();
    let paint = Paint::Solid(Color::rgba(1.0, 1.0, 1.0, 1.0));

    let mut s = Surface::<Rgba8>::new(8, 4, ColorSpaceId::Srgb).unwrap();
    s.push_transform(&CanvasAffine2 {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 4.0,
        f: 0.0,
    });
    s.fill_path(&square, &paint, FillRule::NonZero);
    s.pop_transform();
    s.fill_path(&square, &paint, FillRule::NonZero);

    assert_eq!(s.unsupported(), 0);
    assert_eq!(px(&s, 5, 1), [255, 255, 255, 255], "translated fill");
    assert_eq!(px(&s, 0, 0), [255, 255, 255, 255], "fill after pop");
    assert_eq!(px(&s, 1, 0), [255, 255, 255, 255]);
    assert_eq!(px(&s, 2, 0), [0, 0, 0, 0], "gap between the two fills");
}

#[test]
fn layers_are_drawn_through_without_being_counted() {
    let mut sq = PathBuilder::new();
    sq.rect(0.0, 0.0, 4.0, 4.0);
    let square = sq.build();
    let paint = Paint::Solid(Color::rgba(1.0, 0.0, 0.0, 1.0));

    let mut s = Surface::<Rgba8>::new(4, 4, ColorSpaceId::Srgb).unwrap();
    s.push_layer(1.0);
    s.fill_path(&square, &paint, FillRule::NonZero);
    s.pop_layer();
    assert_eq!(s.unsupported(), 0);
    assert_eq!(px(&s, 2, 2), [255, 0, 0, 255]);
}

fn full_red_4x4() -> Surface<'static, Rgba8> {
    let mut sq = PathBuilder::new();
    sq.rect(0.0, 0.0, 4.0, 4.0);
    let mut s = Surface::<Rgba8>::new(4, 4, ColorSpaceId::Srgb).unwrap();
    s.fill_path(
        &sq.build(),
        &Paint::Solid(Color::rgba(1.0, 0.0, 0.0, 1.0)),
        FillRule::NonZero,
    );
    s
}

#[test]
fn clear_removes_the_covered_pixels_only() {
    let mut left = PathBuilder::new();
    left.rect(0.0, 0.0, 2.0, 4.0);
    let mut s = full_red_4x4();
    s.clear_path(&left.build());

    assert_eq!(s.unsupported(), 0);
    assert_eq!(px(&s, 0, 0), [0, 0, 0, 0]);
    assert_eq!(px(&s, 3, 0), [255, 0, 0, 255]);
}

#[test]
fn clear_with_partial_coverage_fades_proportionally() {
    // Half of pixel column 0 is covered, so half its alpha survives.
    let mut half = PathBuilder::new();
    half.rect(0.0, 0.0, 0.5, 4.0);
    let mut s = full_red_4x4();
    s.clear_path(&half.build());

    let a = px(&s, 0, 1)[3] as i32;
    assert!((a - 128).abs() <= 1, "alpha {a}");
    assert_eq!(px(&s, 1, 1), [255, 0, 0, 255]);
}

#[test]
fn clear_respects_the_clip() {
    let mut all = PathBuilder::new();
    all.rect(0.0, 0.0, 4.0, 4.0);
    let all = all.build();
    let mut clip = PathBuilder::new();
    clip.rect(0.0, 0.0, 2.0, 4.0);
    let mut s = full_red_4x4();
    s.push_clip(&clip.build());
    s.clear_path(&all);
    s.pop_clip();

    assert_eq!(px(&s, 0, 0), [0, 0, 0, 0], "inside the clip");
    assert_eq!(px(&s, 3, 0), [255, 0, 0, 255], "outside the clip");
}

#[test]
fn zero_sigma_blurred_fill_is_sharp() {
    let mut sq = PathBuilder::new();
    sq.rect(1.0, 1.0, 2.0, 2.0);
    let mut s = Surface::<Rgba8>::new(4, 4, ColorSpaceId::Srgb).unwrap();
    s.fill_path_blurred(
        &sq.build(),
        &Paint::Solid(Color::rgba(1.0, 0.0, 0.0, 1.0)),
        FillRule::NonZero,
        0.0,
    );

    assert_eq!(s.unsupported(), 0);
    assert_eq!(px(&s, 1, 1), [255, 0, 0, 255]);
    assert_eq!(px(&s, 0, 1), [0, 0, 0, 0]);
}

#[test]
fn blurred_fill_fades_out_from_the_centre() {
    let mut sq = PathBuilder::new();
    sq.rect(2.0, 2.0, 4.0, 4.0);
    let mut s = Surface::<Rgba8>::new(8, 8, ColorSpaceId::Srgb).unwrap();
    s.fill_path_blurred(
        &sq.build(),
        &Paint::Solid(Color::rgba(1.0, 0.0, 0.0, 1.0)),
        FillRule::NonZero,
        1.0,
    );

    let centre = px(&s, 3, 3)[3];
    let edge = px(&s, 1, 3)[3];
    let far = px(&s, 0, 0)[3];
    assert!(centre > 200, "centre {centre}");
    assert!(
        edge > 0 && edge < centre,
        "edge {edge} between far {far} and centre {centre}"
    );
    // Two pixels out at a sigma of 1 leaves only the Gaussian tail.
    assert!(far <= 2, "far corner {far} should be near zero");
}

fn blue_4x4() -> Surface<'static, Rgba8> {
    let mut sq = PathBuilder::new();
    sq.rect(0.0, 0.0, 4.0, 4.0);
    let mut s = Surface::<Rgba8>::new(4, 4, ColorSpaceId::Srgb).unwrap();
    s.fill_path(
        &sq.build(),
        &Paint::Solid(Color::rgba(0.0, 0.0, 1.0, 1.0)),
        FillRule::NonZero,
    );
    s
}

#[test]
fn multiply_blend_multiplies_source_and_backdrop() {
    let mut sq = PathBuilder::new();
    sq.rect(0.0, 0.0, 4.0, 4.0);
    let square = sq.build();
    let red = Paint::Solid(Color::rgba(1.0, 0.0, 0.0, 1.0));

    // Red times blue is black.
    let mut s = blue_4x4();
    s.set_blend_mode(BlendMode::Multiply);
    s.fill_path(&square, &red, FillRule::NonZero);
    s.set_blend_mode(BlendMode::Normal);

    assert_eq!(s.unsupported(), 0);
    assert_eq!(px(&s, 1, 1), [0, 0, 0, 255]);
}

#[test]
fn screen_blend_lightens_source_and_backdrop() {
    let mut sq = PathBuilder::new();
    sq.rect(0.0, 0.0, 4.0, 4.0);
    let square = sq.build();
    let red = Paint::Solid(Color::rgba(1.0, 0.0, 0.0, 1.0));

    // Screen of red over blue is magenta.
    let mut s = blue_4x4();
    s.set_blend_mode(BlendMode::Screen);
    s.fill_path(&square, &red, FillRule::NonZero);
    s.set_blend_mode(BlendMode::Normal);

    assert_eq!(s.unsupported(), 0);
    assert_eq!(px(&s, 1, 1), [255, 0, 255, 255]);
}

#[test]
fn images_in_a_non_normal_blend_mode_are_counted() {
    let mut s = Surface::<Rgba8>::new(4, 1, ColorSpaceId::Srgb).unwrap();
    s.add_image(ImageId(1), red_blue_image());
    s.set_blend_mode(BlendMode::Multiply);
    s.draw_image(
        &image_ref(1),
        Rect::new(0.0, 0.0, 2.0, 1.0),
        Rect::new(0.0, 0.0, 2.0, 1.0),
    );
    s.set_blend_mode(BlendMode::Normal);

    assert_eq!(s.unsupported(), 1);
    assert!(s.as_slice().iter().all(|p| *p == [0u8; 4]));
}

#[test]
fn clip_restricts_fills_to_the_clip_path() {
    let mut full = PathBuilder::new();
    full.rect(0.0, 0.0, 4.0, 4.0);
    let full = full.build();
    let mut half = PathBuilder::new();
    half.rect(0.0, 0.0, 2.0, 4.0);
    let half = half.build();
    let red = Paint::Solid(Color::rgba(1.0, 0.0, 0.0, 1.0));

    let mut s = Surface::<Rgba8>::new(4, 4, ColorSpaceId::Srgb).unwrap();
    s.push_clip(&half);
    s.fill_path(&full, &red, FillRule::NonZero);
    s.pop_clip();

    assert_eq!(s.unsupported(), 0);
    assert_eq!(px(&s, 0, 1), [255, 0, 0, 255], "inside the clip");
    assert_eq!(px(&s, 3, 1), [0, 0, 0, 0], "outside the clip");
}

#[test]
fn nested_clips_intersect_and_pop_restores_the_outer_clip() {
    let mut a = PathBuilder::new();
    a.rect(0.0, 0.0, 3.0, 4.0);
    let a = a.build();
    let mut b = PathBuilder::new();
    b.rect(1.0, 0.0, 3.0, 4.0);
    let b = b.build();
    let mut full = PathBuilder::new();
    full.rect(0.0, 0.0, 4.0, 4.0);
    let full = full.build();
    let red = Paint::Solid(Color::rgba(1.0, 0.0, 0.0, 1.0));
    let green = Paint::Solid(Color::rgba(0.0, 1.0, 0.0, 1.0));

    let mut s = Surface::<Rgba8>::new(4, 4, ColorSpaceId::Srgb).unwrap();
    s.push_clip(&a);
    s.push_clip(&b);
    // Intersection of a and b is x in 1..3.
    s.fill_path(&full, &red, FillRule::NonZero);
    s.pop_clip();
    // Back to clip a only: x in 0..3 is drawn.
    s.fill_path(&full, &green, FillRule::NonZero);
    s.pop_clip();

    assert_eq!(s.unsupported(), 0);
    assert_eq!(px(&s, 0, 0), [0, 255, 0, 255], "x=0 is in a only, so green");
    assert_eq!(
        px(&s, 1, 0),
        [0, 255, 0, 255],
        "x=1 is drawn last, so green"
    );
    assert_eq!(px(&s, 3, 0), [0, 0, 0, 0], "x=3 is in neither clip");
}

#[test]
fn stroke_fills_the_band_around_the_line() {
    let mut line = PathBuilder::new();
    line.move_to(0.0, 2.0);
    line.line_to(4.0, 2.0);
    let line = line.build();
    let style = StrokeStyle {
        width: 2.0,
        ..StrokeStyle::default()
    };

    let mut s = Surface::<Rgba8>::new(4, 4, ColorSpaceId::Srgb).unwrap();
    s.stroke_path(
        &line,
        &Paint::Solid(Color::rgba(1.0, 1.0, 1.0, 1.0)),
        &style,
    );

    assert_eq!(s.unsupported(), 0);
    assert_eq!(px(&s, 0, 1), [255, 255, 255, 255], "top half of the band");
    assert_eq!(
        px(&s, 3, 2),
        [255, 255, 255, 255],
        "bottom half of the band"
    );
    assert_eq!(px(&s, 0, 0), [0, 0, 0, 0], "above the band");
    assert_eq!(px(&s, 0, 3), [0, 0, 0, 0], "below the band");
}

#[test]
fn translucent_layer_composites_onto_its_parent() {
    let mut full = PathBuilder::new();
    full.rect(0.0, 0.0, 4.0, 4.0);
    let full = full.build();

    let mut s = Surface::<Rgba8>::new(4, 4, ColorSpaceId::Srgb).unwrap();
    s.fill_path(
        &full,
        &Paint::Solid(Color::rgba(0.0, 0.0, 1.0, 1.0)),
        FillRule::NonZero,
    );
    s.push_layer(0.5);
    s.fill_path(
        &full,
        &Paint::Solid(Color::rgba(1.0, 0.0, 0.0, 1.0)),
        FillRule::NonZero,
    );
    s.pop_layer();

    assert_eq!(s.unsupported(), 0);
    // Half red over blue gives (0.5, 0, 0.5), fully opaque. Allow one step of rounding.
    let p = px(&s, 2, 2);
    assert!((p[0] as i32 - 128).abs() <= 1, "red {p:?}");
    assert_eq!(p[1], 0);
    assert!((p[2] as i32 - 128).abs() <= 1, "blue {p:?}");
    assert_eq!(p[3], 255);
}

fn gradient(stops: Vec<Stop>, spread: SpreadMode) -> Paint {
    Paint::LinearGradient {
        start: Vec2 { x: 0.0, y: 0.0 },
        end: Vec2 { x: 4.0, y: 0.0 },
        stops,
        spread,
        space: ColorSpace::Srgb,
    }
}

#[test]
fn three_stop_gradient_is_drawn_not_counted() {
    let mut sq = PathBuilder::new();
    sq.rect(0.0, 0.0, 4.0, 4.0);
    let square = sq.build();
    // Black at 0, white at 0.5, black at 1, along x from 0 to 4.
    let paint = gradient(
        vec![
            Stop {
                offset: 0.0,
                color: Color::BLACK,
            },
            Stop {
                offset: 0.5,
                color: Color::WHITE,
            },
            Stop {
                offset: 1.0,
                color: Color::BLACK,
            },
        ],
        SpreadMode::Pad,
    );
    let mut s = Surface::<Rgba8>::new(4, 4, ColorSpaceId::Srgb).unwrap();
    s.fill_path(&square, &paint, FillRule::NonZero);

    assert_eq!(s.unsupported(), 0);
    // Pixel centres at x+0.5 give t = 0.125, 0.375, 0.625, 0.875.
    // Channel values: 0.25, 0.75, 0.75, 0.25, i.e. 64, 191, 191, 64.
    for (x, want) in [(0, 64), (1, 191), (2, 191), (3, 64)] {
        let p = px(&s, x, 2);
        assert!((p[0] as i32 - want).abs() <= 1, "x={x}: {p:?}, want {want}");
        assert_eq!(p[0], p[1]);
        assert_eq!(p[3], 255);
    }
}

#[test]
fn unsorted_gradient_stops_are_counted_and_skipped() {
    let mut sq = PathBuilder::new();
    sq.rect(0.0, 0.0, 4.0, 4.0);
    let square = sq.build();
    let paint = gradient(
        vec![
            Stop {
                offset: 0.5,
                color: Color::WHITE,
            },
            Stop {
                offset: 0.0,
                color: Color::BLACK,
            },
        ],
        SpreadMode::Pad,
    );
    let mut s = Surface::<Rgba8>::new(4, 4, ColorSpaceId::Srgb).unwrap();
    s.fill_path(&square, &paint, FillRule::NonZero);
    assert_eq!(s.unsupported(), 1);
    assert!(s.as_slice().iter().all(|p| *p == [0u8; 4]));
}

#[test]
fn repeat_spread_gradient_is_counted_and_skipped() {
    let mut sq = PathBuilder::new();
    sq.rect(0.0, 0.0, 4.0, 4.0);
    let square = sq.build();
    let paint = gradient(
        vec![
            Stop {
                offset: 0.0,
                color: Color::BLACK,
            },
            Stop {
                offset: 1.0,
                color: Color::WHITE,
            },
        ],
        SpreadMode::Repeat,
    );
    let mut s = Surface::<Rgba8>::new(4, 4, ColorSpaceId::Srgb).unwrap();
    s.fill_path(&square, &paint, FillRule::NonZero);
    assert_eq!(s.unsupported(), 1);
}

/// A font with one glyph: a 2x2 square at the glyph origin, in a 100-unit em.
struct SquareFont;

impl tpt_canvas::GlyphSource for SquareFont {
    fn units_per_em(&self, font_id: u32) -> Option<f32> {
        (font_id == 1).then_some(100.0)
    }

    fn outline(&self, font_id: u32, _glyph: u32) -> Option<Path> {
        if font_id != 1 {
            return None;
        }
        let mut b = PathBuilder::new();
        b.rect(0.0, 0.0, 2.0, 2.0);
        Some(b.build())
    }
}

fn one_glyph_run(x: f32, y: f32, size: f32) -> tpt_canvas::ShapedRun {
    let mut run = tpt_canvas::ShapedRun::new(1, size);
    run.push(0, Vec2 { x, y });
    run
}

#[test]
fn glyph_runs_draw_through_a_glyph_source() {
    // The context lowers each glyph to an outline fill, so the backend needs no glyph support.
    let mut s = Surface::<Rgba8>::new(4, 4, ColorSpaceId::Srgb).unwrap();
    {
        let mut ctx = tpt_canvas::Context::new(&mut s);
        ctx.set_glyph_source(Box::new(SquareFont));
        ctx.set_fill_paint(Paint::Solid(Color::rgba(1.0, 0.0, 0.0, 1.0)));
        // Origin (1, 3): the glyph's y-up square lands on pixels x 1..3, y 1..3.
        ctx.draw_glyphs(&one_glyph_run(1.0, 3.0, 100.0));
    }
    assert_eq!(s.unsupported(), 0);
    assert_eq!(px(&s, 1, 1), [255, 0, 0, 255]);
    assert_eq!(px(&s, 2, 2), [255, 0, 0, 255]);
    assert_eq!(px(&s, 0, 0), [0, 0, 0, 0]);
    assert_eq!(px(&s, 3, 3), [0, 0, 0, 0]);
}

#[test]
fn glyph_runs_without_a_source_are_counted() {
    let mut s = Surface::<Rgba8>::new(4, 4, ColorSpaceId::Srgb).unwrap();
    {
        let mut ctx = tpt_canvas::Context::new(&mut s);
        ctx.draw_glyphs(&one_glyph_run(1.0, 3.0, 100.0));
    }
    assert_eq!(s.unsupported(), 1);
    assert!(s.as_slice().iter().all(|p| *p == [0u8; 4]));
}

/// A 2x1 image: red then blue, both opaque.
fn red_blue_image() -> Surface<'static, Rgba8> {
    let mut img = Surface::<Rgba8>::new(2, 1, ColorSpaceId::Srgb).unwrap();
    img.set_pixel(
        0,
        0,
        Rgba8 {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        },
    );
    img.set_pixel(
        1,
        0,
        Rgba8 {
            r: 0,
            g: 0,
            b: 255,
            a: 255,
        },
    );
    img
}

fn image_ref(id: u32) -> ImageRef {
    ImageRef {
        id: ImageId(id),
        width: 2,
        height: 1,
    }
}

#[test]
fn draw_image_copies_registered_pixels() {
    let mut s = Surface::<Rgba8>::new(4, 1, ColorSpaceId::Srgb).unwrap();
    s.add_image(ImageId(1), red_blue_image());
    s.draw_image(
        &image_ref(1),
        Rect::new(0.0, 0.0, 2.0, 1.0),
        Rect::new(0.0, 0.0, 2.0, 1.0),
    );

    assert_eq!(s.unsupported(), 0);
    assert_eq!(px(&s, 0, 0), [255, 0, 0, 255]);
    assert_eq!(px(&s, 1, 0), [0, 0, 255, 255]);
    assert_eq!(
        px(&s, 2, 0),
        [0, 0, 0, 0],
        "outside the destination rectangle"
    );
}

#[test]
fn draw_image_scales_nearest_neighbour_into_the_destination() {
    let mut s = Surface::<Rgba8>::new(4, 1, ColorSpaceId::Srgb).unwrap();
    s.add_image(ImageId(1), red_blue_image());
    s.draw_image(
        &image_ref(1),
        Rect::new(0.0, 0.0, 2.0, 1.0),
        Rect::new(0.0, 0.0, 4.0, 1.0),
    );

    assert_eq!(s.unsupported(), 0);
    assert_eq!(px(&s, 0, 0), [255, 0, 0, 255]);
    assert_eq!(px(&s, 1, 0), [255, 0, 0, 255]);
    assert_eq!(px(&s, 2, 0), [0, 0, 255, 255]);
    assert_eq!(px(&s, 3, 0), [0, 0, 255, 255]);
}

#[test]
fn draw_image_uses_only_the_source_sub_rectangle() {
    let mut s = Surface::<Rgba8>::new(2, 1, ColorSpaceId::Srgb).unwrap();
    s.add_image(ImageId(1), red_blue_image());
    // Only the blue pixel of the source is drawn, stretched over both destination pixels.
    s.draw_image(
        &image_ref(1),
        Rect::new(1.0, 0.0, 1.0, 1.0),
        Rect::new(0.0, 0.0, 2.0, 1.0),
    );

    assert_eq!(px(&s, 0, 0), [0, 0, 255, 255]);
    assert_eq!(px(&s, 1, 0), [0, 0, 255, 255]);
}

#[test]
fn draw_image_with_an_unregistered_id_is_counted() {
    let mut s = Surface::<Rgba8>::new(4, 1, ColorSpaceId::Srgb).unwrap();
    s.draw_image(
        &image_ref(9),
        Rect::new(0.0, 0.0, 2.0, 1.0),
        Rect::new(0.0, 0.0, 2.0, 1.0),
    );
    assert_eq!(s.unsupported(), 1);
    assert!(s.as_slice().iter().all(|p| *p == [0u8; 4]));
}

#[test]
fn draw_image_respects_the_clip() {
    let mut s = Surface::<Rgba8>::new(4, 1, ColorSpaceId::Srgb).unwrap();
    s.add_image(ImageId(1), red_blue_image());
    let mut left = PathBuilder::new();
    left.rect(0.0, 0.0, 1.0, 1.0);
    let left = left.build();

    s.push_clip(&left);
    s.draw_image(
        &image_ref(1),
        Rect::new(0.0, 0.0, 2.0, 1.0),
        Rect::new(0.0, 0.0, 2.0, 1.0),
    );
    s.pop_clip();

    assert_eq!(s.unsupported(), 0);
    assert_eq!(px(&s, 0, 0), [255, 0, 0, 255], "inside the clip");
    assert_eq!(px(&s, 1, 0), [0, 0, 0, 0], "outside the clip");
}

fn pattern(id: u32, tx: f32) -> Paint {
    Paint::Pattern {
        image: ImageId(id),
        transform: CanvasAffine2 {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: tx,
            f: 0.0,
        },
    }
}

#[test]
fn pattern_fill_tiles_the_registered_image() {
    let mut sq = PathBuilder::new();
    sq.rect(0.0, 0.0, 4.0, 4.0);
    let mut s = Surface::<Rgba8>::new(4, 4, ColorSpaceId::Srgb).unwrap();
    s.add_image(ImageId(1), red_blue_image());
    s.fill_path(&sq.build(), &pattern(1, 0.0), FillRule::NonZero);

    assert_eq!(s.unsupported(), 0);
    for y in 0..4 {
        assert_eq!(px(&s, 0, y), [255, 0, 0, 255]);
        assert_eq!(px(&s, 1, y), [0, 0, 255, 255]);
        assert_eq!(px(&s, 2, y), [255, 0, 0, 255]);
        assert_eq!(px(&s, 3, y), [0, 0, 255, 255]);
    }
}

#[test]
fn pattern_transform_moves_the_tile() {
    let mut sq = PathBuilder::new();
    sq.rect(0.0, 0.0, 4.0, 1.0);
    let mut s = Surface::<Rgba8>::new(4, 1, ColorSpaceId::Srgb).unwrap();
    s.add_image(ImageId(1), red_blue_image());
    // Shifting the pattern right by one pixel puts the red column at x = 1.
    s.fill_path(&sq.build(), &pattern(1, 1.0), FillRule::NonZero);

    assert_eq!(px(&s, 0, 0), [0, 0, 255, 255]);
    assert_eq!(px(&s, 1, 0), [255, 0, 0, 255]);
    assert_eq!(px(&s, 2, 0), [0, 0, 255, 255]);
}

#[test]
fn pattern_with_unregistered_image_is_counted() {
    let mut sq = PathBuilder::new();
    sq.rect(0.0, 0.0, 4.0, 4.0);
    let mut s = Surface::<Rgba8>::new(4, 4, ColorSpaceId::Srgb).unwrap();
    s.fill_path(&sq.build(), &pattern(9, 0.0), FillRule::NonZero);

    assert_eq!(s.unsupported(), 1);
    assert!(s.as_slice().iter().all(|p| *p == [0u8; 4]));
}

#[test]
fn draw_image_source_past_the_edge_repeats_the_edge_pixel() {
    let mut s = Surface::<Rgba8>::new(4, 1, ColorSpaceId::Srgb).unwrap();
    s.add_image(ImageId(1), red_blue_image());
    // The source rectangle runs past the 2-pixel image, so the last column repeats, as the
    // other tpt-canvas backends do.
    s.draw_image(
        &image_ref(1),
        Rect::new(0.0, 0.0, 4.0, 1.0),
        Rect::new(0.0, 0.0, 4.0, 1.0),
    );
    assert_eq!(px(&s, 0, 0), [255, 0, 0, 255]);
    assert_eq!(px(&s, 1, 0), [0, 0, 255, 255]);
    assert_eq!(px(&s, 2, 0), [0, 0, 255, 255]);
    assert_eq!(px(&s, 3, 0), [0, 0, 255, 255]);
}
