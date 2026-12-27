// SPDX-License-Identifier: MIT OR Apache-2.0
//! Geometry and paint types the rasterizer consumes.
//!
//! These are `tpt-raster`'s own shapes. `tpt-canvas` owns the vector API; the
//! conversions from its types live in [`crate::canvas`]. Keeping them here means
//! the pixel code never depends on the vector crate's internal layout.

use alloc::vec::Vec;

/// A 2D affine transform `[a, b, c, d, e, f]`, mapping `(x, y)` to
/// `(a*x + c*y + e, b*x + d*y + f)` (the SVG/Canvas convention).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine2 {
    /// The six matrix entries `[a, b, c, d, e, f]`.
    pub m: [f32; 6],
}

impl Affine2 {
    /// The identity transform.
    pub const IDENTITY: Self = Self {
        m: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
    };

    /// Applies the transform to a point.
    #[inline]
    pub fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        let m = &self.m;
        (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
    }

    /// `self ∘ other`: applies `other` first, then `self`.
    pub fn then_apply(&self, other: &Affine2) -> Affine2 {
        let [a1, b1, c1, d1, e1, f1] = self.m;
        let [a2, b2, c2, d2, e2, f2] = other.m;
        Affine2 {
            m: [
                a1 * a2 + c1 * b2,
                b1 * a2 + d1 * b2,
                a1 * c2 + c1 * d2,
                b1 * c2 + d1 * d2,
                a1 * e2 + c1 * f2 + e1,
                b1 * e2 + d1 * f2 + f1,
            ],
        }
    }

    /// The inverse transform, or `None` if the matrix is singular or non-finite.
    pub fn invert(&self) -> Option<Self> {
        let [a, b, c, d, e, f] = self.m;
        let det = a * d - b * c;
        if det == 0.0 || !det.is_finite() {
            return None;
        }
        let inv = [
            d / det,
            -b / det,
            -c / det,
            a / det,
            (c * f - d * e) / det,
            (b * e - a * f) / det,
        ];
        if inv.iter().all(|v| v.is_finite()) {
            Some(Self { m: inv })
        } else {
            None
        }
    }
}

impl Default for Affine2 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// A path reduced to closed polylines. Curves are assumed to be flattened already.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlattenedPath {
    /// Each inner vector is one contour. The rasterizer closes every contour.
    pub contours: Vec<Vec<[f32; 2]>>,
}

impl FlattenedPath {
    /// An empty path.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds one contour. Contours with fewer than 2 points are kept as-is; the
    /// rasterizer ignores degenerate ones.
    pub fn push_contour(&mut self, points: Vec<[f32; 2]>) {
        self.contours.push(points);
    }
}

/// One gradient stop: a straight `[r, g, b, a]` colour at an offset in `0.0..=1.0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradientStop {
    /// Position along the gradient, in `0.0..=1.0`. Stops must be sorted by offset.
    pub offset: f32,
    /// Straight colour at `offset`.
    pub color: [f32; 4],
}

/// Paint used to fill a path. Colors are straight `[r, g, b, a]` in `0.0..=1.0`.
///
/// Multi-stop gradients borrow their stops, so the paint stays `Copy`. The caller
/// owns the stop buffer for as long as the paint is used.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint<'a> {
    /// One color everywhere.
    Solid([f32; 4]),
    /// Blends `from` at `start` to `to` at `end`. Positions outside the segment clamp to the ends.
    Linear {
        /// Gradient start, in device space.
        start: [f32; 2],
        /// Gradient end, in device space.
        end: [f32; 2],
        /// Colour at `start`.
        from: [f32; 4],
        /// Colour at `end`.
        to: [f32; 4],
    },
    /// Blends `from` at `center` to `to` at distance `radius`. Beyond the radius clamps to `to`.
    Radial {
        /// Circle centre, in device space.
        center: [f32; 2],
        /// Circle radius, in device space.
        radius: f32,
        /// Colour at the centre.
        from: [f32; 4],
        /// Colour at and beyond the radius.
        to: [f32; 4],
    },
    /// Linear gradient through any number of sorted stops, clamped at both ends.
    LinearStops {
        /// Gradient start, in device space.
        start: [f32; 2],
        /// Gradient end, in device space.
        end: [f32; 2],
        /// Stops sorted by offset. An empty slice paints transparent.
        stops: &'a [GradientStop],
    },
    /// Radial gradient through any number of sorted stops, clamped at both ends.
    RadialStops {
        /// Circle centre, in device space.
        center: [f32; 2],
        /// Circle radius, in device space.
        radius: f32,
        /// Stops sorted by offset. An empty slice paints transparent.
        stops: &'a [GradientStop],
    },
    /// A tiled image. `pixels` is row-major straight colour, `width * height` long.
    /// `to_image` maps device space into image pixels; the image repeats in both directions.
    Pattern {
        /// Straight-colour pixels, row-major.
        pixels: &'a [[f32; 4]],
        /// Image width in pixels.
        width: usize,
        /// Image height in pixels.
        height: usize,
        /// Maps device space into image pixel space.
        to_image: Affine2,
    },
}

impl Paint<'_> {
    /// Straight colour at a point. Gradient evaluation is plain f32 with a fixed operation order.
    pub fn color_at(&self, x: f32, y: f32) -> [f32; 4] {
        match *self {
            Paint::Solid(c) => c,
            Paint::Linear {
                start,
                end,
                from,
                to,
            } => lerp(from, to, linear_t(start, end, x, y)),
            Paint::Radial {
                center,
                radius,
                from,
                to,
            } => lerp(from, to, radial_t(center, radius, x, y)),
            Paint::LinearStops { start, end, stops } => {
                sample_stops(stops, linear_t(start, end, x, y))
            }
            Paint::RadialStops {
                center,
                radius,
                stops,
            } => sample_stops(stops, radial_t(center, radius, x, y)),
            Paint::Pattern {
                pixels,
                width,
                height,
                to_image,
            } => {
                if width == 0 || height == 0 {
                    return [0.0; 4];
                }
                let (u, v) = to_image.apply(x, y);
                let col = wrap_index(u, width);
                let row = wrap_index(v, height);
                pixels.get(row * width + col).copied().unwrap_or([0.0; 4])
            }
        }
    }
}

/// Floors `v` into `0..len` after wrapping it modulo `len`, for tiled sampling.
fn wrap_index(v: f32, len: usize) -> usize {
    let len_f = len as f32;
    let m = v - libm::floorf(v / len_f) * len_f;
    (libm::floorf(m) as usize).min(len - 1)
}

/// Position of `(x, y)` along the axis `start → end`, unclamped.
fn linear_t(start: [f32; 2], end: [f32; 2], x: f32, y: f32) -> f32 {
    let (dx, dy) = (end[0] - start[0], end[1] - start[1]);
    let len2 = dx * dx + dy * dy;
    if len2 == 0.0 {
        0.0
    } else {
        ((x - start[0]) * dx + (y - start[1]) * dy) / len2
    }
}

/// Distance from `center` in units of `radius`, unclamped.
fn radial_t(center: [f32; 2], radius: f32, x: f32, y: f32) -> f32 {
    let (dx, dy) = (x - center[0], y - center[1]);
    if radius <= 0.0 {
        1.0
    } else {
        libm::sqrtf(dx * dx + dy * dy) / radius
    }
}

/// Linear interpolation between two colours, with `t` clamped to `0.0..=1.0`.
/// A NaN `t` maps to the `from` colour.
fn lerp(from: [f32; 4], to: [f32; 4], t: f32) -> [f32; 4] {
    let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
    [0, 1, 2, 3].map(|i| from[i] + (to[i] - from[i]) * t)
}

/// The colour of a sorted stop list at position `t`, with `t` clamped to the first and last offset.
///
/// A NaN `t` maps to the first stop. An empty list gives transparent black.
pub fn sample_stops(stops: &[GradientStop], t: f32) -> [f32; 4] {
    let (Some(first), Some(last)) = (stops.first(), stops.last()) else {
        return [0.0; 4];
    };
    if t.is_nan() || t <= first.offset {
        return first.color;
    }
    if t >= last.offset {
        return last.color;
    }
    // The first stop strictly after `t`. At a hard edge the later colour wins.
    let next = stops.partition_point(|s| s.offset <= t);
    let (a, b) = (stops[next - 1], stops[next]);
    let span = b.offset - a.offset;
    if span <= 0.0 {
        return b.color;
    }
    lerp(a.color, b.color, (t - a.offset) / span)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stop(offset: f32, c: f32) -> GradientStop {
        GradientStop {
            offset,
            color: [c, c, c, 1.0],
        }
    }

    #[test]
    fn sample_stops_clamps_and_interpolates_between_neighbours() {
        let stops = [stop(0.0, 0.0), stop(0.5, 1.0), stop(1.0, 0.0)];
        assert_eq!(sample_stops(&stops, -1.0)[0], 0.0);
        assert_eq!(sample_stops(&stops, 0.25)[0], 0.5);
        assert_eq!(sample_stops(&stops, 0.5)[0], 1.0);
        assert_eq!(sample_stops(&stops, 0.75)[0], 0.5);
        assert_eq!(sample_stops(&stops, 2.0)[0], 0.0);
        assert_eq!(sample_stops(&stops, f32::NAN)[0], 0.0);
    }

    #[test]
    fn sample_stops_with_a_hard_edge_takes_the_later_colour() {
        let stops = [
            stop(0.0, 0.0),
            stop(0.5, 0.2),
            stop(0.5, 0.8),
            stop(1.0, 1.0),
        ];
        assert_eq!(sample_stops(&stops, 0.5)[0], 0.8);
    }

    #[test]
    fn empty_stops_are_transparent() {
        assert_eq!(sample_stops(&[], 0.3), [0.0; 4]);
    }
}
