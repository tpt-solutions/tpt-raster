// SPDX-License-Identifier: MIT OR Apache-2.0
//! `tpt_canvas::CanvasBackend` for [`Surface`].
//!
//! Vector work stays in `tpt-canvas`. This module turns its paths, paints and
//! transform stack into pixels. Operations this backend cannot draw correctly
//! are counted in [`Surface::unsupported`] and skipped. They are never drawn
//! wrong without a record (spec §7.7 rule 4).

use alloc::vec::Vec;

use tpt_canvas::color::ColorSpace as CanvasColorSpace;
use tpt_canvas::image::ImageRef;
use tpt_canvas::path::Path;
use tpt_canvas::style::{BlendMode, FillRule, Paint as CanvasPaint, SpreadMode, StrokeStyle};
use tpt_canvas::text::ShapedRun;
use tpt_canvas::{Affine2 as CanvasAffine2, CanvasBackend, Rect};

use crate::geometry::{Affine2, FlattenedPath, Paint};
use crate::pixel::PixelFormat;
use crate::rasterize::rasterize_path;
use crate::surface::Surface;

/// Flattening tolerance in device pixels. Converted to user units per transform.
const FLATTEN_TOLERANCE_DEVICE: f32 = 0.1;

/// Canvas state the backend tracks alongside the pixels.
#[derive(Clone, Debug)]
pub struct CanvasState {
    ctm: Affine2,
    ctm_stack: Vec<Affine2>,
    blend: BlendMode,
    clip_depth: u32,
    layer_alphas: Vec<f32>,
    unsupported: u64,
    failed: u64,
}

impl Default for CanvasState {
    fn default() -> Self {
        Self {
            ctm: Affine2::IDENTITY,
            ctm_stack: Vec::new(),
            blend: BlendMode::Normal,
            clip_depth: 0,
            layer_alphas: Vec::new(),
            unsupported: 0,
            failed: 0,
        }
    }
}

impl CanvasState {
    /// Whether a fill drawn now would need clip, blend or layer support.
    fn fill_blocked(&self) -> bool {
        self.clip_depth > 0
            || self.blend != BlendMode::Normal
            || self.layer_alphas.iter().any(|&a| a != 1.0)
    }
}

/// Converts a `tpt-canvas` affine transform into this crate's representation.
fn from_canvas_affine(t: &CanvasAffine2) -> Affine2 {
    Affine2 {
        m: [t.a, t.b, t.c, t.d, t.e, t.f],
    }
}

/// The device-space scale of a transform, used to turn pixel tolerances into user units.
fn device_scale(t: &Affine2) -> f32 {
    let [a, b, c, d, _, _] = t.m;
    libm::sqrtf(libm::fabsf(a * d - b * c))
}

/// Whether `t` is a rotation, reflection, or uniform scale. Radial gradients need this:
/// a non-uniform map would turn the circle into an ellipse, which this backend does not draw.
fn is_similarity(t: &Affine2) -> bool {
    let [a, b, c, d, _, _] = t.m;
    let scale2 = a * a + b * b;
    let tol = 1e-5 * (1.0 + scale2);
    libm::fabsf((c * c + d * d) - scale2) <= tol && libm::fabsf(a * c + b * d) <= tol
}

/// Converts a `tpt-canvas` paint into one this rasterizer draws, in device space.
///
/// Returns `None` for paints the rasterizer does not draw yet: multi-stop or
/// non-sRGB gradients, non-pad spread, and radial gradients under a non-uniform map.
fn to_device_paint(paint: &CanvasPaint, ctm: &Affine2) -> Option<Paint> {
    let to_device = |p: tpt_canvas::Vec2| {
        let (x, y) = ctm.apply(p.x, p.y);
        [x, y]
    };
    match paint {
        CanvasPaint::Solid(c) => Some(Paint::Solid([c.r, c.g, c.b, c.a])),
        CanvasPaint::LinearGradient {
            start,
            end,
            stops,
            spread,
            space,
        } => {
            let [s0, s1] = two_stops(stops, *spread, *space)?;
            Some(Paint::Linear {
                start: to_device(*start),
                end: to_device(*end),
                from: s0,
                to: s1,
            })
        }
        CanvasPaint::RadialGradient {
            center,
            radius,
            stops,
            spread,
            space,
        } => {
            if !is_similarity(ctm) {
                return None;
            }
            let [s0, s1] = two_stops(stops, *spread, *space)?;
            Some(Paint::Radial {
                center: to_device(*center),
                radius: radius * device_scale(ctm),
                from: s0,
                to: s1,
            })
        }
        _ => None,
    }
}

/// The two colours of a gradient at offsets 0 and 1, if it has exactly those stops.
fn two_stops(
    stops: &[tpt_canvas::color::Stop],
    spread: SpreadMode,
    space: CanvasColorSpace,
) -> Option<[[f32; 4]; 2]> {
    if spread != SpreadMode::Pad || space != CanvasColorSpace::Srgb || stops.len() != 2 {
        return None;
    }
    let colour = |c: &tpt_canvas::Color| [c.r, c.g, c.b, c.a];
    if stops[0].offset != 0.0 || stops[1].offset != 1.0 {
        return None;
    }
    Some([colour(&stops[0].color), colour(&stops[1].color)])
}

/// Flattens a `tpt-canvas` path into contours in user space.
fn flatten_for(path: &Path, ctm: &Affine2) -> FlattenedPath {
    let scale = device_scale(ctm).max(f32::MIN_POSITIVE);
    let tolerance = FLATTEN_TOLERANCE_DEVICE / scale;
    let flat = path.flatten(tolerance);
    let mut out = FlattenedPath::new();
    for polyline in flat.polylines {
        out.push_contour(polyline.points.iter().map(|p| [p.x, p.y]).collect());
    }
    out
}

impl<P: PixelFormat> Surface<'_, P> {
    /// Number of operations skipped because this backend does not draw them yet.
    ///
    /// Counts every stroke, glyph run, image, blurred fill, clear, clip, layer,
    /// blend mode, and paint or state the rasterizer cannot draw correctly.
    pub fn unsupported(&self) -> u64 {
        self.canvas.unsupported
    }

    /// Number of fills that were supported but failed inside the rasterizer
    /// (for example, a coverage mask too large to allocate).
    pub fn failed_fills(&self) -> u64 {
        self.canvas.failed
    }

    fn count_unsupported(&mut self) {
        self.canvas.unsupported = self.canvas.unsupported.saturating_add(1);
    }
}

impl<P: PixelFormat> CanvasBackend for Surface<'_, P> {
    fn fill_path(&mut self, path: &Path, paint: &CanvasPaint, rule: FillRule) {
        if self.canvas.fill_blocked() {
            self.count_unsupported();
            return;
        }
        let ctm = self.canvas.ctm;
        let Some(device_paint) = to_device_paint(paint, &ctm) else {
            self.count_unsupported();
            return;
        };
        let flat = flatten_for(path, &ctm);
        if rasterize_path(self, &flat, &ctm, rule, &device_paint).is_err() {
            self.canvas.failed = self.canvas.failed.saturating_add(1);
        }
    }

    fn stroke_path(&mut self, _path: &Path, _paint: &CanvasPaint, _style: &StrokeStyle) {
        self.count_unsupported();
    }

    fn draw_glyphs(&mut self, _run: &ShapedRun, _paint: &CanvasPaint) {
        self.count_unsupported();
    }

    fn draw_image(&mut self, _image: &ImageRef, _src_rect: Rect, _dst_rect: Rect) {
        self.count_unsupported();
    }

    fn clear_path(&mut self, _path: &Path) {
        self.count_unsupported();
    }

    fn fill_path_blurred(
        &mut self,
        _path: &Path,
        _paint: &CanvasPaint,
        _rule: FillRule,
        _sigma: f32,
    ) {
        self.count_unsupported();
    }

    fn set_blend_mode(&mut self, mode: BlendMode) {
        self.canvas.blend = mode;
    }

    fn push_clip(&mut self, _path: &Path) {
        self.canvas.clip_depth = self.canvas.clip_depth.saturating_add(1);
        self.count_unsupported();
    }

    fn pop_clip(&mut self) {
        self.canvas.clip_depth = self.canvas.clip_depth.saturating_sub(1);
    }

    fn push_transform(&mut self, transform: &CanvasAffine2) {
        let current = self.canvas.ctm;
        self.canvas.ctm_stack.push(current);
        self.canvas.ctm = current.then_apply(&from_canvas_affine(transform));
    }

    fn pop_transform(&mut self) {
        if let Some(previous) = self.canvas.ctm_stack.pop() {
            self.canvas.ctm = previous;
        }
    }

    fn push_layer(&mut self, alpha: f32) {
        self.canvas.layer_alphas.push(alpha);
        if alpha != 1.0 {
            self.count_unsupported();
        }
    }

    fn pop_layer(&mut self) {
        self.canvas.layer_alphas.pop();
    }
}
