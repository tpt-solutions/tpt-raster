//! Image and compression codecs: PNG encode and decode, and zlib compress and inflate.
//!
//! Decoding produces straight-alpha [`Rgba8`](crate::pixel::Rgba8) surfaces, so an
//! encode-decode round trip of 8-bit RGBA is exact.

use core::fmt;

pub mod deflate;
pub mod inflate;
pub mod png;

use crate::pixel::PixelFormat;
use crate::round::unit_to_u8;
use crate::surface::Surface;
use alloc::vec::Vec;

/// Straight-alpha 8-bit RGBA bytes of a surface, row by row, for any pixel format.
pub fn straight_rgba8<P: PixelFormat>(surface: &Surface<'_, P>) -> Vec<u8> {
    let (w, h) = (surface.width(), surface.height());
    let mut out = Vec::with_capacity(w as usize * h as usize * 4);
    for y in 0..h {
        for x in 0..w {
            out.extend(surface.get_pixel(x, y).to_f32().map(unit_to_u8));
        }
    }
    out
}

/// Why a PNG could not be decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// The data ended before the image was complete.
    Truncated,
    /// The file does not start with the PNG signature.
    BadSignature,
    /// A chunk failed its CRC check, or was malformed.
    BadChunk(&'static str),
    /// The compressed data is invalid.
    BadData(&'static str),
    /// The file is valid PNG but uses a feature this decoder does not support.
    Unsupported(&'static str),
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DecodeError::Truncated => write!(f, "PNG data ended early"),
            DecodeError::BadSignature => write!(f, "not a PNG file"),
            DecodeError::BadChunk(what) => write!(f, "bad PNG chunk: {what}"),
            DecodeError::BadData(what) => write!(f, "bad compressed data: {what}"),
            DecodeError::Unsupported(what) => write!(f, "unsupported PNG: {what}"),
        }
    }
}
