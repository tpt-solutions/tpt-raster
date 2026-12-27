// SPDX-License-Identifier: MIT OR Apache-2.0
//! Colour helpers for the pixel pipeline.
//!
//! Premultiplication is arithmetic on `[r, g, b, a]` and lives here. The
//! transfer-function work is delegated to `tpt-colour`, the canonical colour
//! crate (spec §7.6), so no second copy of the sRGB curves exists in this repo.

use tpt_colour::space::{ColourSpace, LinearSRgb, SRgb};

/// The colour space a surface's channel values are expressed in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ColorSpaceId {
    /// Gamma-encoded sRGB (the usual UI space).
    #[default]
    Srgb,
    /// Linear-light sRGB primaries.
    LinearSrgb,
}

/// Multiplies the colour channels by alpha. Input and output are `[r, g, b, a]`.
#[inline]
pub fn premultiply(c: [f32; 4]) -> [f32; 4] {
    [c[0] * c[3], c[1] * c[3], c[2] * c[3], c[3]]
}

/// Divides the colour channels by alpha. A fully transparent input maps to `[0; 4]`.
#[inline]
pub fn unpremultiply(c: [f32; 4]) -> [f32; 4] {
    if c[3] == 0.0 {
        [0.0; 4]
    } else {
        [c[0] / c[3], c[1] / c[3], c[2] / c[3], c[3]]
    }
}

/// Converts premultiplied `[r, g, b, a]` from one colour space to another.
///
/// The colour is unpremultiplied, converted through XYZ by `tpt-colour`, and
/// premultiplied again, so the conversion never sees alpha-scaled values.
#[inline]
pub fn convert_premultiplied(c: [f32; 4], from: ColorSpaceId, to: ColorSpaceId) -> [f32; 4] {
    if from == to {
        return c;
    }
    let u = unpremultiply(c);
    let rgb = match (from, to) {
        (ColorSpaceId::Srgb, ColorSpaceId::LinearSrgb) => {
            LinearSRgb.from_xyz(SRgb.to_xyz([u[0], u[1], u[2]]))
        }
        _ => SRgb.from_xyz(LinearSRgb.to_xyz([u[0], u[1], u[2]])),
    };
    premultiply([rgb[0], rgb[1], rgb[2], u[3]])
}
