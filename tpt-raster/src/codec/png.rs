//! PNG encode (8-bit RGBA, zlib-compressed) and decode (all colour types, bit depths and Adam7).

use super::DecodeError;
use super::deflate::zlib_compress;
use super::inflate::zlib_decompress;
use crate::codec::straight_rgba8;
use crate::colour::ColorSpaceId;
use crate::pixel::{PixelFormat, Rgba8};
use crate::surface::Surface;
use alloc::vec;
use alloc::vec::Vec;

/// Encodes a surface as a PNG file: straight alpha, 8-bit RGBA, rounded with `round_to_u8`.
pub fn encode_surface<P: PixelFormat>(surface: &Surface<'_, P>) -> Vec<u8> {
    encode_rgba8(surface.width(), surface.height(), &straight_rgba8(surface))
}

/// Encodes straight-alpha RGBA8 pixels (`rgba.len() == width * height * 4`) as a PNG file.
pub fn encode_rgba8(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let row_len = width as usize * 4;

    // Scanlines, each prefixed with filter type 0 (None).
    let mut raw = Vec::with_capacity((row_len + 1) * height as usize);
    for row in rgba.chunks_exact(row_len.max(1)).take(height as usize) {
        raw.push(0);
        raw.extend_from_slice(row);
    }

    let mut out = Vec::new();
    out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    // Bit depth 8, colour type 6 (RGBA), compression 0, filter 0, no interlace.
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    write_chunk(&mut out, b"IHDR", &ihdr);

    write_chunk(&mut out, b"IDAT", &zlib_compress(&raw));
    write_chunk(&mut out, b"IEND", &[]);
    out
}

fn write_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(kind);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Decodes a PNG file into a premultiplied pixmap.
pub fn decode_rgba8(bytes: &[u8]) -> Result<Surface<'static, Rgba8>, DecodeError> {
    const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if bytes.len() < 8 || bytes[..8] != SIGNATURE {
        return Err(DecodeError::BadSignature);
    }

    let mut header: Option<Header> = None;
    let mut palette: Vec<[u8; 3]> = Vec::new();
    let mut palette_alpha: Vec<u8> = Vec::new();
    let mut idat: Vec<u8> = Vec::new();
    let mut pos = 8;
    loop {
        if pos + 8 > bytes.len() {
            return Err(DecodeError::Truncated);
        }
        let len = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
            as usize;
        let kind = &bytes[pos + 4..pos + 8];
        let data_start = pos + 8;
        let data_end = data_start.checked_add(len).ok_or(DecodeError::Truncated)?;
        if data_end + 4 > bytes.len() {
            return Err(DecodeError::Truncated);
        }
        let data = &bytes[data_start..data_end];
        let crc = u32::from_be_bytes([
            bytes[data_end],
            bytes[data_end + 1],
            bytes[data_end + 2],
            bytes[data_end + 3],
        ]);
        if crc32(&bytes[pos + 4..data_end]) != crc {
            return Err(DecodeError::BadChunk("CRC mismatch"));
        }
        match kind {
            b"IHDR" => header = Some(Header::parse(data)?),
            b"PLTE" => {
                if !data.len().is_multiple_of(3) || data.is_empty() {
                    return Err(DecodeError::BadChunk("PLTE length"));
                }
                palette = data.chunks(3).map(|c| [c[0], c[1], c[2]]).collect();
            }
            b"tRNS" => palette_alpha = data.to_vec(),
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => break,
            _ => {}
        }
        pos = data_end + 4;
    }

    let header = header.ok_or(DecodeError::BadChunk("missing IHDR"))?;
    if header.color_type == 3 && palette.is_empty() {
        return Err(DecodeError::BadChunk("palette image without PLTE"));
    }

    // A plain image is one pass over every pixel. An interlaced image is seven passes, each a
    // smaller image with its own filter bytes, and the passes are stored one after another.
    let (w, h) = (header.width as usize, header.height as usize);
    let passes: &[Pass] = if header.interlaced {
        &ADAM7
    } else {
        &[Pass {
            x0: 0,
            y0: 0,
            dx: 1,
            dy: 1,
        }]
    };
    let sizes: Vec<(usize, usize, usize)> = passes
        .iter()
        .map(|p| {
            let pw = pass_size(w, p.x0, p.dx);
            let ph = pass_size(h, p.y0, p.dy);
            let stride = (pw * header.channels * header.depth as usize).div_ceil(8);
            (pw, ph, stride)
        })
        .collect();
    let expected: usize = sizes
        .iter()
        .filter(|(pw, ph, _)| *pw > 0 && *ph > 0)
        .map(|(_, ph, stride)| ph * (stride + 1))
        .sum();
    let raw = zlib_decompress(&idat, expected)?;
    if raw.len() != expected {
        return Err(DecodeError::BadData("image data has the wrong length"));
    }

    let mut surface = Surface::<Rgba8>::new(header.width, header.height, ColorSpaceId::Srgb)
        .map_err(|_| DecodeError::Unsupported("image is too large"))?;
    let mut offset = 0;
    for (pass, &(pw, ph, stride)) in passes.iter().zip(&sizes) {
        if pw == 0 || ph == 0 {
            continue;
        }
        let len = ph * (stride + 1);
        let rows = unfilter(
            &raw[offset..offset + len],
            stride,
            ph,
            header.bytes_per_pixel(),
        )?;
        offset += len;
        for j in 0..ph {
            let row = &rows[j * stride..(j + 1) * stride];
            for i in 0..pw {
                let rgba = header.pixel(row, i, &palette, &palette_alpha)?;
                let x = pass.x0 + i * pass.dx;
                let y = pass.y0 + j * pass.dy;
                surface.set_pixel(
                    x as u32,
                    y as u32,
                    Rgba8 {
                        r: rgba[0],
                        g: rgba[1],
                        b: rgba[2],
                        a: rgba[3],
                    },
                );
            }
        }
    }
    Ok(surface)
}

/// One pass of an interlaced image: where its first pixel sits, and the step between pixels.
struct Pass {
    x0: usize,
    y0: usize,
    dx: usize,
    dy: usize,
}

/// The seven Adam7 passes, in the order they are stored.
const ADAM7: [Pass; 7] = [
    Pass {
        x0: 0,
        y0: 0,
        dx: 8,
        dy: 8,
    },
    Pass {
        x0: 4,
        y0: 0,
        dx: 8,
        dy: 8,
    },
    Pass {
        x0: 0,
        y0: 4,
        dx: 4,
        dy: 8,
    },
    Pass {
        x0: 2,
        y0: 0,
        dx: 4,
        dy: 4,
    },
    Pass {
        x0: 0,
        y0: 2,
        dx: 2,
        dy: 4,
    },
    Pass {
        x0: 1,
        y0: 0,
        dx: 2,
        dy: 2,
    },
    Pass {
        x0: 0,
        y0: 1,
        dx: 1,
        dy: 2,
    },
];

/// How many pixels a pass covers along one axis: the pixels from `start` every `step`.
fn pass_size(size: usize, start: usize, step: usize) -> usize {
    if size <= start {
        0
    } else {
        (size - start).div_ceil(step)
    }
}

/// The fields of the IHDR chunk that decoding needs.
struct Header {
    width: u32,
    height: u32,
    depth: u8,
    color_type: u8,
    channels: usize,
    interlaced: bool,
}

impl Header {
    fn parse(data: &[u8]) -> Result<Header, DecodeError> {
        if data.len() != 13 {
            return Err(DecodeError::BadChunk("IHDR length"));
        }
        let width = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
        let height = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
        let depth = data[8];
        let color_type = data[9];
        if data[10] != 0 || data[11] != 0 {
            return Err(DecodeError::BadChunk(
                "unknown compression or filter method",
            ));
        }
        let interlaced = match data[12] {
            0 => false,
            1 => true,
            _ => return Err(DecodeError::BadChunk("interlace method")),
        };
        if width == 0 || height == 0 {
            return Err(DecodeError::BadChunk("zero size"));
        }
        let (channels, depths): (usize, &[u8]) = match color_type {
            0 => (1, &[1, 2, 4, 8, 16]),
            2 => (3, &[8, 16]),
            3 => (1, &[1, 2, 4, 8]),
            4 => (2, &[8, 16]),
            6 => (4, &[8, 16]),
            _ => return Err(DecodeError::BadChunk("colour type")),
        };
        if !depths.contains(&depth) {
            return Err(DecodeError::BadChunk("bit depth for colour type"));
        }
        Ok(Header {
            width,
            height,
            depth,
            color_type,
            channels,
            interlaced,
        })
    }

    /// Bytes per complete pixel, used by the row filters. At least one.
    fn bytes_per_pixel(&self) -> usize {
        (self.channels * self.depth as usize).div_ceil(8).max(1)
    }

    /// The RGBA of pixel `x` in an unfiltered row. Sixteen-bit samples keep their high byte.
    fn pixel(
        &self,
        row: &[u8],
        x: usize,
        palette: &[[u8; 3]],
        palette_alpha: &[u8],
    ) -> Result<[u8; 4], DecodeError> {
        let depth = self.depth as usize;
        let sample = |channel: usize| -> u32 {
            let index = x * self.channels + channel;
            match depth {
                8 => row[index] as u32,
                16 => row[index * 2] as u32,
                _ => {
                    let bit = index * depth;
                    let shift = 8 - depth - bit % 8;
                    ((row[bit / 8] >> shift) as u32) & ((1 << depth) - 1)
                }
            }
        };
        let scale_gray = |v: u32| -> u8 {
            // Scale a sub-byte gray level to the full 0 to 255 range.
            (v * 255 / ((1 << depth) - 1)) as u8
        };
        Ok(match self.color_type {
            0 => {
                let g = if depth < 8 {
                    scale_gray(sample(0))
                } else {
                    sample(0) as u8
                };
                [g, g, g, 255]
            }
            2 => [sample(0) as u8, sample(1) as u8, sample(2) as u8, 255],
            3 => {
                let index = sample(0) as usize;
                let [r, g, b] = *palette
                    .get(index)
                    .ok_or(DecodeError::BadData("palette index out of range"))?;
                let a = palette_alpha.get(index).copied().unwrap_or(255);
                [r, g, b, a]
            }
            4 => {
                let g = sample(0) as u8;
                [g, g, g, sample(1) as u8]
            }
            _ => [
                sample(0) as u8,
                sample(1) as u8,
                sample(2) as u8,
                sample(3) as u8,
            ],
        })
    }
}

/// Removes the row filters. `raw` holds one filter byte before each row.
fn unfilter(raw: &[u8], stride: usize, height: usize, bpp: usize) -> Result<Vec<u8>, DecodeError> {
    let mut out = vec![0u8; stride * height];
    for y in 0..height {
        let filter = raw[y * (stride + 1)];
        let src = &raw[y * (stride + 1) + 1..(y + 1) * (stride + 1)];
        let (before, rest) = out.split_at_mut(y * stride);
        let prev: &[u8] = if y == 0 {
            &[]
        } else {
            &before[(y - 1) * stride..]
        };
        let cur = &mut rest[..stride];
        for i in 0..stride {
            let a = (if i >= bpp { cur[i - bpp] } else { 0 }) as i32;
            let b = (if y > 0 { prev[i] } else { 0 }) as i32;
            let c = (if y > 0 && i >= bpp { prev[i - bpp] } else { 0 }) as i32;
            let predictor = match filter {
                0 => 0,
                1 => a,
                2 => b,
                3 => (a + b) / 2,
                4 => paeth(a, b, c),
                _ => return Err(DecodeError::BadData("unknown row filter")),
            };
            cur[i] = (src[i] as i32 + predictor) as u8;
        }
    }
    Ok(out)
}

/// The Paeth predictor from the PNG spec.
fn paeth(a: i32, b: i32, c: i32) -> i32 {
    let p = a + b - c;
    let (pa, pb, pc) = ((p - a).abs(), (p - b).abs(), (p - c).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksums_match_reference_values() {
        assert_eq!(crc32(b"IEND"), 0xAE42_6082);
    }

    #[test]
    fn empty_image_is_still_a_valid_stream() {
        let png = encode_rgba8(0, 0, &[]);
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        assert!(png.ends_with(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82]));
    }
}
