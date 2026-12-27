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

/// Paint used to fill a path. Colors are straight `[r, g, b, a]` in `0.0..=1.0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint {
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
}

impl Paint {
    /// Straight colour at a point. Gradient evaluation is plain f32 with a fixed operation order.
    pub fn color_at(&self, x: f32, y: f32) -> [f32; 4] {
        match *self {
            Paint::Solid(c) => c,
            Paint::Linear {
                start,
                end,
                from,
                to,
            } => {
                let (dx, dy) = (end[0] - start[0], end[1] - start[1]);
                let len2 = dx * dx + dy * dy;
                let t = if len2 == 0.0 {
                    0.0
                } else {
                    ((x - start[0]) * dx + (y - start[1]) * dy) / len2
                };
                lerp(from, to, t)
            }
            Paint::Radial {
                center,
                radius,
                from,
                to,
            } => {
                let (dx, dy) = (x - center[0], y - center[1]);
                let t = if radius <= 0.0 {
                    1.0
                } else {
                    libm::sqrtf(dx * dx + dy * dy) / radius
                };
                lerp(from, to, t)
            }
        }
    }
}

/// Linear interpolation between two colours, with `t` clamped to `0.0..=1.0`.
/// A NaN `t` maps to the `from` colour.
fn lerp(from: [f32; 4], to: [f32; 4], t: f32) -> [f32; 4] {
    let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
    [0, 1, 2, 3].map(|i| from[i] + (to[i] - from[i]) * t)
}
