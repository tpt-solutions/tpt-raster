// SPDX-License-Identifier: MIT OR Apache-2.0
//! `tpt_canvas::CanvasBackend` for [`Surface`].
//!
//! Vector work stays in `tpt-canvas`. This module turns its paths, paints,
//! transform stack, clips and layers into pixels. Operations this backend cannot
//! draw correctly are counted in [`Surface::unsupported`] and skipped. They are
//! never drawn wrong without a record (spec §7.7 rule 4).

use alloc::rc::Rc;
use alloc::vec;
use alloc::vec::Vec;

use tpt_canvas::color::ColorSpace as CanvasColorSpace;
use tpt_canvas::image::{ImageId, ImageRef};
use tpt_canvas::path::Path;
use tpt_canvas::stroke::stroke_outline;
use tpt_canvas::style::{BlendMode, FillRule, Paint as CanvasPaint, SpreadMode, StrokeStyle};
use tpt_canvas::text::ShapedRun;
use tpt_canvas::{Affine2 as CanvasAffine2, CanvasBackend, Rect};

use crate::colour::convert_premultiplied;
use crate::composite::BlendMode as _;

use crate::colour::premultiply;
use crate::colour::unpremultiply;
use crate::composite::{SourceOver, composite_surface};
use crate::geometry::{Affine2, FlattenedPath, GradientStop, Paint};
use crate::pixel::PixelFormat;
use crate::rasterize::{Mask, coverage_mask, fill_mask_blended};
use crate::sample::{EdgeMode, Interp, sample_premultiplied};
use crate::surface::{Surface, SurfaceError};

/// Flattening tolerance in device pixels. Converted to user units per transform.
const FLATTEN_TOLERANCE_DEVICE: f32 = 0.1;

/// The `tpt-colour` blend mode for a canvas blend mode. The names match one to one.
fn colour_blend(mode: BlendMode) -> tpt_colour::composite::BlendMode {
    use tpt_colour::composite::BlendMode as C;
    match mode {
        BlendMode::Normal => C::Normal,
        BlendMode::Multiply => C::Multiply,
        BlendMode::Screen => C::Screen,
        BlendMode::Overlay => C::Overlay,
        BlendMode::Darken => C::Darken,
        BlendMode::Lighten => C::Lighten,
        BlendMode::Difference => C::Difference,
        BlendMode::Exclusion => C::Exclusion,
        BlendMode::Hue => C::Hue,
        BlendMode::Saturation => C::Saturation,
        BlendMode::Color => C::Color,
        BlendMode::Luminosity => C::Luminosity,
    }
}

/// One open layer: an offscreen surface composited onto its parent on pop.
struct Layer<P: PixelFormat> {
    alpha: f32,
    /// `None` when the layer could not be allocated. Drawing into it is then counted as failed.
    surface: Option<Surface<'static, P>>,
}

/// Canvas state the backend tracks alongside the pixels.
pub struct CanvasState<P: PixelFormat> {
    ctm: Affine2,
    ctm_stack: Vec<Affine2>,
    blend: BlendMode,
    /// The intersection of every open clip, or `None` when unclipped.
    clip: Option<Rc<Mask>>,
    clip_stack: Vec<Option<Rc<Mask>>>,
    layers: Vec<Layer<P>>,
    images: Vec<(ImageId, Rc<Surface<'static, P>>)>,
    unsupported: u64,
    failed: u64,
}

impl<P: PixelFormat> Default for CanvasState<P> {
    fn default() -> Self {
        Self {
            ctm: Affine2::IDENTITY,
            ctm_stack: Vec::new(),
            blend: BlendMode::Normal,
            clip: None,
            clip_stack: Vec::new(),
            layers: Vec::new(),
            images: Vec::new(),
            unsupported: 0,
            failed: 0,
        }
    }
}

impl<P: PixelFormat> CanvasState<P> {
    /// Whether drawing with the current blend mode is unsupported. Blend modes apply to fills
    /// and strokes only; images are drawn with source-over, so a non-normal mode cannot be
    /// honoured for them.
    fn image_blocked(&self) -> bool {
        self.blend != BlendMode::Normal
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

/// Copies a gradient's stops into `buf` as straight sRGB, in device-independent offsets.
///
/// Returns `false` for gradients this rasterizer does not draw: non-pad spread, non-sRGB
/// interpolation, no stops, offsets outside `0..=1`, or offsets out of order.
fn gradient_stops(
    src: &[tpt_canvas::color::Stop],
    spread: SpreadMode,
    space: CanvasColorSpace,
    buf: &mut Vec<GradientStop>,
) -> bool {
    if spread != SpreadMode::Pad || space != CanvasColorSpace::Srgb || src.is_empty() {
        return false;
    }
    let ordered = src
        .iter()
        .all(|s| s.offset.is_finite() && (0.0..=1.0).contains(&s.offset))
        && src.windows(2).all(|w| w[0].offset <= w[1].offset);
    if !ordered {
        return false;
    }
    buf.clear();
    buf.extend(src.iter().map(|s| GradientStop {
        offset: s.offset,
        color: [s.color.r, s.color.g, s.color.b, s.color.a],
    }));
    true
}

/// The two colours of a stop list at offsets 0 and 1, if it has exactly those.
/// Such gradients take the two-colour paths, which are the original fast path.
fn two_colour_fast(stops: &[GradientStop]) -> Option<[[f32; 4]; 2]> {
    match stops {
        [a, b] if a.offset == 0.0 && b.offset == 1.0 => Some([a.color, b.color]),
        _ => None,
    }
}

/// Converts a `tpt-canvas` paint into one this rasterizer draws, in device space.
///
/// Gradient stops are copied into `buf`, and pattern pixels into `pattern`; the returned paint
/// borrows them. Returns `None` for paints the rasterizer does not draw: non-sRGB or non-pad
/// gradients, unsorted or out-of-range stops, radial gradients under a non-uniform map, and
/// patterns whose image is not registered or is empty.
fn to_device_paint<'b, P: PixelFormat>(
    paint: &CanvasPaint,
    ctm: &Affine2,
    images: &[(ImageId, Rc<Surface<'static, P>>)],
    buf: &'b mut Vec<GradientStop>,
    pattern: &'b mut Option<Vec<[f32; 4]>>,
) -> Option<Paint<'b>> {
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
            if !gradient_stops(stops, *spread, *space, buf) {
                return None;
            }
            let (start, end) = (to_device(*start), to_device(*end));
            if let Some([from, to]) = two_colour_fast(buf) {
                return Some(Paint::Linear {
                    start,
                    end,
                    from,
                    to,
                });
            }
            Some(Paint::LinearStops {
                start,
                end,
                stops: buf,
            })
        }
        CanvasPaint::RadialGradient {
            center,
            radius,
            stops,
            spread,
            space,
        } => {
            if !is_similarity(ctm) || !gradient_stops(stops, *spread, *space, buf) {
                return None;
            }
            let (center, radius) = (to_device(*center), radius * device_scale(ctm));
            if let Some([from, to]) = two_colour_fast(buf) {
                return Some(Paint::Radial {
                    center,
                    radius,
                    from,
                    to,
                });
            }
            Some(Paint::RadialStops {
                center,
                radius,
                stops: buf,
            })
        }
        CanvasPaint::Pattern { image, transform } => {
            let (_, source) = images.iter().find(|(k, _)| k == image)?;
            let (w, h) = (source.width(), source.height());
            if w == 0 || h == 0 {
                return None;
            }
            let to_image = ctm.then_apply(&from_canvas_affine(transform)).invert()?;
            let mut pixels = Vec::with_capacity(w as usize * h as usize);
            for y in 0..h {
                for x in 0..w {
                    pixels.push(source.get_pixel(x, y).to_f32());
                }
            }
            let pixels: &'b [[f32; 4]] = pattern.insert(pixels).as_slice();
            Some(Paint::Pattern {
                pixels,
                width: w as usize,
                height: h as usize,
                to_image,
            })
        }
    }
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

/// Fades the pixels under `mask` toward transparent: a pixel with coverage `c` keeps `1 - c` of
/// its premultiplied value. Colour and paint are ignored, as the clear contract requires.
fn clear_mask<P: PixelFormat>(target: &mut Surface<'_, P>, mask: &Mask) {
    for y in 0..target.height() {
        for x in 0..target.width() {
            let cov = mask.get(x, y).clamp(0.0, 1.0);
            if cov <= 0.0 {
                continue;
            }
            let keep = 1.0 - cov;
            let p = premultiply(target.get_pixel(x, y).to_f32()).map(|c| c * keep);
            target.set_pixel(x, y, P::from_f32(unpremultiply(p)));
        }
    }
}

/// Draws `image` (source rectangle `src_rect`, in its own pixels) into `dst_rect` (user space)
/// through `ctm`, restricted to `clip`. Nearest-neighbour sampling, straight-alpha `SourceOver`.
///
/// The destination quad becomes a coverage mask, so edges are anti-aliased and clips apply the
/// same way they do to fills.
fn draw_image_quad<P: PixelFormat>(
    target: &mut Surface<'_, P>,
    image: &Surface<'static, P>,
    src_rect: Rect,
    dst_rect: Rect,
    ctm: &Affine2,
    clip: Option<&Mask>,
) -> Result<(), SurfaceError> {
    let quad = {
        let (x, y, w, h) = (dst_rect.x, dst_rect.y, dst_rect.w, dst_rect.h);
        let mut q = FlattenedPath::new();
        q.push_contour(vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]]);
        q
    };
    let mut mask = coverage_mask(
        target.width(),
        target.height(),
        &quad,
        ctm,
        FillRule::NonZero,
    )?;
    if let Some(clip) = clip {
        mask.multiply_by(clip)?;
    }
    // Source pixel coordinates → user space → device space.
    let scale_x = dst_rect.w / src_rect.w;
    let scale_y = dst_rect.h / src_rect.h;
    let src_to_user = Affine2 {
        m: [
            scale_x,
            0.0,
            0.0,
            scale_y,
            dst_rect.x - src_rect.x * scale_x,
            dst_rect.y - src_rect.y * scale_y,
        ],
    };
    let device_from_src = ctm.then_apply(&src_to_user);
    let inv = device_from_src
        .invert()
        .ok_or(SurfaceError::SingularTransform)?;
    let (src_cs, dst_cs) = (image.color_space(), target.color_space());
    let (sx0, sy0) = (src_rect.x, src_rect.y);
    let (sx1, sy1) = (src_rect.x + src_rect.w, src_rect.y + src_rect.h);
    for y in 0..target.height() {
        for x in 0..target.width() {
            let cov = mask.get(x, y);
            if cov <= 0.0 {
                continue;
            }
            let (sx, sy) = inv.apply(x as f32 + 0.5, y as f32 + 0.5);
            if !(sx >= sx0 && sx < sx1 && sy >= sy0 && sy < sy1) {
                continue;
            }
            let mut s = sample_premultiplied(image, sx, sy, Interp::Nearest, EdgeMode::Transparent);
            if src_cs != dst_cs {
                s = convert_premultiplied(s, src_cs, dst_cs);
            }
            if s[3] <= 0.0 {
                continue;
            }
            let s = s.map(|c| c * cov);
            let d = premultiply(target.get_pixel(x, y).to_f32());
            let out = unpremultiply(SourceOver::blend(s, d));
            target.set_pixel(x, y, P::from_f32(out));
        }
    }
    Ok(())
}

impl<P: PixelFormat> Surface<'_, P> {
    /// Number of operations skipped because this backend does not draw them yet.
    ///
    /// Counts every glyph run, image, blurred fill, clear, blend mode, and paint the
    /// rasterizer cannot draw correctly.
    pub fn unsupported(&self) -> u64 {
        self.canvas.unsupported
    }

    /// Number of supported operations that failed inside the rasterizer
    /// (for example, a coverage mask too large to allocate).
    pub fn failed_fills(&self) -> u64 {
        self.canvas.failed
    }

    /// Registers `image` under `id` for [`CanvasBackend::draw_image`]. Registering an existing
    /// id replaces its pixels. Images must use this surface's pixel format.
    pub fn add_image(&mut self, id: ImageId, image: Surface<'static, P>) {
        let image = Rc::new(image);
        match self.canvas.images.iter_mut().find(|(k, _)| *k == id) {
            Some(slot) => slot.1 = image,
            None => self.canvas.images.push((id, image)),
        }
    }

    fn count_unsupported(&mut self) {
        self.canvas.unsupported = self.canvas.unsupported.saturating_add(1);
    }

    fn count_failed(&mut self) {
        self.canvas.failed = self.canvas.failed.saturating_add(1);
    }

    /// Paints a device-space coverage `mask` with `paint`, restricted to the current clip, into
    /// the innermost open layer or into this surface.
    fn draw_mask_fill(&mut self, mut mask: Mask, paint: &Paint) -> Result<(), SurfaceError> {
        if let Some(clip) = self.canvas.clip.clone() {
            mask.multiply_by(&clip)?;
        }
        let mode = colour_blend(self.canvas.blend);
        match self.canvas.layers.last_mut() {
            Some(layer) => match layer.surface.as_mut() {
                Some(surface) => fill_mask_blended(surface, &mask, paint, mode),
                None => Err(SurfaceError::SizeOverflow),
            },
            None => fill_mask_blended(self, &mask, paint, mode),
        }
    }

    /// Clears the device-space coverage `mask`, restricted to the current clip, in the innermost
    /// open layer or in this surface.
    fn draw_mask_clear(&mut self, mut mask: Mask) -> Result<(), SurfaceError> {
        if let Some(clip) = self.canvas.clip.clone() {
            mask.multiply_by(&clip)?;
        }
        match self.canvas.layers.last_mut() {
            Some(layer) => match layer.surface.as_mut() {
                Some(surface) => {
                    clear_mask(surface, &mask);
                    Ok(())
                }
                None => Err(SurfaceError::SizeOverflow),
            },
            None => {
                clear_mask(self, &mask);
                Ok(())
            }
        }
    }

    /// Paints `path` (user space) with `paint` under `rule`, into the innermost open layer
    /// or this surface, clipped and blended as the state says.
    fn draw_fill(&mut self, path: &FlattenedPath, paint: &Paint, rule: FillRule) {
        let ctm = self.canvas.ctm;
        let (w, h) = (self.width(), self.height());
        let result =
            coverage_mask(w, h, path, &ctm, rule).and_then(|mask| self.draw_mask_fill(mask, paint));
        if result.is_err() {
            self.count_failed();
        }
    }
}

impl<P: PixelFormat> CanvasBackend for Surface<'_, P> {
    fn fill_path(&mut self, path: &Path, paint: &CanvasPaint, rule: FillRule) {
        let ctm = self.canvas.ctm;
        let mut stops = Vec::new();
        let mut pattern = None;
        let Some(device_paint) =
            to_device_paint(paint, &ctm, &self.canvas.images, &mut stops, &mut pattern)
        else {
            self.count_unsupported();
            return;
        };
        let flat = flatten_for(path, &ctm);
        self.draw_fill(&flat, &device_paint, rule);
    }

    fn stroke_path(&mut self, path: &Path, paint: &CanvasPaint, style: &StrokeStyle) {
        let ctm = self.canvas.ctm;
        let mut stops = Vec::new();
        let mut pattern = None;
        let Some(device_paint) =
            to_device_paint(paint, &ctm, &self.canvas.images, &mut stops, &mut pattern)
        else {
            self.count_unsupported();
            return;
        };
        // The outline is built in user space, so the stroke width scales with the transform.
        let scale = device_scale(&ctm).max(f32::MIN_POSITIVE);
        let user_tolerance = FLATTEN_TOLERANCE_DEVICE / scale;
        let flat = path.flatten(user_tolerance);
        let mut outline = FlattenedPath::new();
        for polygon in stroke_outline(&flat, style, user_tolerance) {
            outline.push_contour(polygon.iter().map(|p| [p.x, p.y]).collect());
        }
        // Stroke outlines are filled non-zero, as in the reference raster backend.
        self.draw_fill(&outline, &device_paint, FillRule::NonZero);
    }

    fn draw_glyphs(&mut self, _run: &ShapedRun, _paint: &CanvasPaint) {
        self.count_unsupported();
    }

    fn draw_image(&mut self, image: &ImageRef, src_rect: Rect, dst_rect: Rect) {
        if self.canvas.image_blocked() {
            self.count_unsupported();
            return;
        }
        let Some(source) = self
            .canvas
            .images
            .iter()
            .find(|(k, _)| *k == image.id)
            .map(|(_, s)| Rc::clone(s))
        else {
            // Never registered: the caller drew with an image this backend does not have.
            self.count_unsupported();
            return;
        };
        if source.width() != image.width || source.height() != image.height {
            self.count_unsupported();
            return;
        }
        let finite = [
            src_rect.x, src_rect.y, src_rect.w, src_rect.h, dst_rect.x, dst_rect.y, dst_rect.w,
            dst_rect.h,
        ]
        .iter()
        .all(|v| v.is_finite());
        if !finite
            || src_rect.w <= 0.0
            || src_rect.h <= 0.0
            || dst_rect.w == 0.0
            || dst_rect.h == 0.0
        {
            return;
        }
        let ctm = self.canvas.ctm;
        let clip = self.canvas.clip.clone();
        let result = match self.canvas.layers.last_mut() {
            Some(layer) => match layer.surface.as_mut() {
                Some(surface) => {
                    draw_image_quad(surface, &source, src_rect, dst_rect, &ctm, clip.as_deref())
                }
                None => Err(SurfaceError::SizeOverflow),
            },
            None => draw_image_quad(self, &source, src_rect, dst_rect, &ctm, clip.as_deref()),
        };
        if result.is_err() {
            self.count_failed();
        }
    }

    fn clear_path(&mut self, path: &Path) {
        let ctm = self.canvas.ctm;
        let flat = flatten_for(path, &ctm);
        let (w, h) = (self.width(), self.height());
        let result = coverage_mask(w, h, &flat, &ctm, FillRule::NonZero)
            .and_then(|mask| self.draw_mask_clear(mask));
        if result.is_err() {
            self.count_failed();
        }
    }

    fn fill_path_blurred(&mut self, path: &Path, paint: &CanvasPaint, rule: FillRule, sigma: f32) {
        let ctm = self.canvas.ctm;
        let mut stops = Vec::new();
        let mut pattern = None;
        let Some(device_paint) =
            to_device_paint(paint, &ctm, &self.canvas.images, &mut stops, &mut pattern)
        else {
            self.count_unsupported();
            return;
        };
        // The contract gives sigma in user units; the mask is blurred in device pixels.
        let device_sigma = sigma * device_scale(&ctm);
        let flat = flatten_for(path, &ctm);
        let (w, h) = (self.width(), self.height());
        let result = coverage_mask(w, h, &flat, &ctm, rule)
            .map(|mask| mask.blurred(device_sigma))
            .and_then(|mask| self.draw_mask_fill(mask, &device_paint));
        if result.is_err() {
            self.count_failed();
        }
    }

    fn set_blend_mode(&mut self, mode: BlendMode) {
        self.canvas.blend = mode;
    }

    fn push_clip(&mut self, path: &Path) {
        let ctm = self.canvas.ctm;
        let previous = self.canvas.clip.clone();
        self.canvas.clip_stack.push(previous.clone());
        let flat = flatten_for(path, &ctm);
        let (w, h) = (self.width(), self.height());
        let mut mask = match coverage_mask(w, h, &flat, &ctm, FillRule::NonZero) {
            Ok(mask) => mask,
            Err(_) => {
                // A clip that cannot be built clips everything away, rather than nothing.
                self.count_failed();
                Mask::zeros(w, h)
            }
        };
        if let Some(prev) = previous.as_deref()
            && mask.multiply_by(prev).is_err()
        {
            self.count_failed();
            mask = Mask::zeros(w, h);
        }
        self.canvas.clip = Some(Rc::new(mask));
    }

    fn pop_clip(&mut self) {
        self.canvas.clip = self.canvas.clip_stack.pop().unwrap_or(None);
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
        let (w, h, cs) = (self.width(), self.height(), self.color_space());
        let surface = Surface::<P>::new(w, h, cs).ok();
        if surface.is_none() {
            self.count_failed();
        }
        self.canvas.layers.push(Layer {
            alpha: alpha.clamp(0.0, 1.0),
            surface,
        });
    }

    fn pop_layer(&mut self) {
        let Some(layer) = self.canvas.layers.pop() else {
            return;
        };
        let Some(content) = layer.surface else {
            return;
        };
        // Composite into the enclosing layer if there is one, otherwise into this surface.
        let result = match self.canvas.layers.last_mut() {
            Some(parent) => match parent.surface.as_mut() {
                Some(parent) => composite_surface(parent, &content, layer.alpha, SourceOver),
                None => Err(SurfaceError::SizeOverflow),
            },
            None => composite_surface(self, &content, layer.alpha, SourceOver),
        };
        if result.is_err() {
            self.count_failed();
        }
    }
}
