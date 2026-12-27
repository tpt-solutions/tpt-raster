//! PNG encode and decode: header and chunk layout, round trips, and decoding fixtures written by
//! real encoders. Decoded pixels are straight-alpha RGBA8, compared exactly.

use tpt_raster::Surface;
use tpt_raster::codec::DecodeError;
use tpt_raster::codec::png::{decode_rgba8, encode_rgba8, encode_surface};
use tpt_raster::colour::ColorSpaceId;
use tpt_raster::pixel::{Rgba8, Rgba32F};

fn chunks(png: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut i = 8;
    while i < png.len() {
        let len = u32::from_be_bytes(png[i..i + 4].try_into().unwrap()) as usize;
        let kind = String::from_utf8(png[i + 4..i + 8].to_vec()).unwrap();
        out.push((kind, png[i + 8..i + 8 + len].to_vec()));
        i += 12 + len;
    }
    out
}

fn px(s: &Surface<'_, Rgba8>, x: u32, y: u32) -> [u8; 4] {
    let p = s.get_pixel(x, y);
    [p.r, p.g, p.b, p.a]
}

fn fill(s: &mut Surface<'_, Rgba8>, f: impl Fn(u32, u32) -> [u8; 4]) {
    for y in 0..s.height() {
        for x in 0..s.width() {
            let [r, g, b, a] = f(x, y);
            s.set_pixel(x, y, Rgba8 { r, g, b, a });
        }
    }
}

/// The straight-alpha pixel a fixture is expected to decode to.
fn want(rgb: [u8; 3], a: u8) -> [u8; 4] {
    [rgb[0], rgb[1], rgb[2], a]
}

fn err_of(result: Result<Surface<'static, Rgba8>, DecodeError>) -> DecodeError {
    match result {
        Err(e) => e,
        Ok(_) => panic!("malformed input decoded"),
    }
}

fn load(bytes: &[u8]) -> Surface<'static, Rgba8> {
    decode_rgba8(bytes).expect("fixture decodes")
}

#[test]
fn png_has_ihdr_idat_iend_and_a_valid_zlib_header() {
    let mut s = Surface::<Rgba8>::new(5, 3, ColorSpaceId::Srgb).unwrap();
    fill(&mut s, |_, _| [255, 0, 0, 255]);

    let png = encode_surface(&s);
    let parts = chunks(&png);
    let kinds: Vec<&str> = parts.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(kinds, ["IHDR", "IDAT", "IEND"]);

    let ihdr = &parts[0].1;
    assert_eq!(u32::from_be_bytes(ihdr[0..4].try_into().unwrap()), 5);
    assert_eq!(u32::from_be_bytes(ihdr[4..8].try_into().unwrap()), 3);
    assert_eq!(&ihdr[8..13], &[8, 6, 0, 0, 0]);

    // zlib header: deflate with a 32 KiB window, and the two header bytes must be a multiple of 31.
    let idat = &parts[1].1;
    assert_eq!(idat[0] & 0x0F, 8, "compression method is deflate");
    assert_eq!(
        (idat[0] as u16 * 256 + idat[1] as u16) % 31,
        0,
        "header check bits"
    );

    let back = load(&png);
    assert_eq!((back.width(), back.height()), (5, 3));
    for y in 0..3 {
        for x in 0..5 {
            assert_eq!(px(&back, x, y), [255, 0, 0, 255], "pixel ({x}, {y})");
        }
    }
}

#[test]
fn straight_alpha_survives_the_round_trip_exactly() {
    let mut s = Surface::<Rgba8>::new(3, 1, ColorSpaceId::Srgb).unwrap();
    s.set_pixel(
        0,
        0,
        Rgba8 {
            r: 200,
            g: 100,
            b: 50,
            a: 3,
        },
    );
    s.set_pixel(
        1,
        0,
        Rgba8 {
            r: 1,
            g: 2,
            b: 3,
            a: 128,
        },
    );
    s.set_pixel(
        2,
        0,
        Rgba8 {
            r: 0,
            g: 0,
            b: 0,
            a: 0,
        },
    );

    let back = load(&encode_surface(&s));
    assert_eq!(px(&back, 0, 0), [200, 100, 50, 3]);
    assert_eq!(px(&back, 1, 0), [1, 2, 3, 128]);
    assert_eq!(px(&back, 2, 0), [0, 0, 0, 0]);
}

#[test]
fn encode_rgba8_matches_encode_surface() {
    let mut s = Surface::<Rgba8>::new(2, 2, ColorSpaceId::Srgb).unwrap();
    fill(&mut s, |x, y| [(x * 90) as u8, (y * 90) as u8, 7, 255]);
    let mut bytes = Vec::new();
    for y in 0..2 {
        for x in 0..2 {
            bytes.extend_from_slice(&px(&s, x, y));
        }
    }
    assert_eq!(encode_rgba8(2, 2, &bytes), encode_surface(&s));
}

#[test]
fn png_of_a_single_pixel_round_trips_its_bytes() {
    let mut s = Surface::<Rgba8>::new(1, 1, ColorSpaceId::Srgb).unwrap();
    s.set_pixel(
        0,
        0,
        Rgba8 {
            r: 0,
            g: 255,
            b: 0,
            a: 255,
        },
    );
    let back = load(&encode_surface(&s));
    assert_eq!(px(&back, 0, 0), [0, 255, 0, 255]);
}

#[test]
fn repetitive_images_compress_well() {
    // A flat image has long runs, so the PNG should be far smaller than its raw pixels.
    let mut s = Surface::<Rgba8>::new(256, 256, ColorSpaceId::Srgb).unwrap();
    fill(&mut s, |_, _| [51, 102, 153, 255]);
    let png = encode_surface(&s);
    let raw = 256 * 256 * 4;
    assert!(
        png.len() < raw / 20,
        "PNG is {} bytes for {raw} raw",
        png.len()
    );
    assert!(decode_rgba8(&png).is_ok());
}

#[test]
fn rgba8_with_all_five_filters() {
    let s = load(include_bytes!("fixtures/rgba8_filters.png"));
    assert_eq!((s.width(), s.height()), (16, 16));
    for y in 0..16u32 {
        for x in 0..16u32 {
            let rgb = [(17 * x) as u8, (17 * y) as u8, (x * y) as u8];
            let a = (255 - 8 * x) as u8;
            assert_eq!(px(&s, x, y), want(rgb, a), "pixel ({x}, {y})");
        }
    }
}

#[test]
fn rgb8_stored_blocks() {
    let s = load(include_bytes!("fixtures/rgb8_stored.png"));
    for y in 0..8u32 {
        for x in 0..8u32 {
            let rgb = [(x * 10) as u8, (y * 10) as u8, 200];
            assert_eq!(px(&s, x, y), want(rgb, 255), "pixel ({x}, {y})");
        }
    }
}

#[test]
fn gray_1_2_and_16_bit() {
    let g1 = load(include_bytes!("fixtures/gray1.png"));
    for y in 0..4u32 {
        for x in 0..16u32 {
            let v = if (x / 4 + y) % 2 == 1 { 255 } else { 0 };
            assert_eq!(px(&g1, x, y), want([v; 3], 255), "pixel ({x}, {y})");
        }
    }

    let g2 = load(include_bytes!("fixtures/gray2.png"));
    for y in 0..4u32 {
        for x in 0..16u32 {
            let v = (((x + y) % 4) * 85) as u8;
            assert_eq!(px(&g2, x, y), want([v; 3], 255), "pixel ({x}, {y})");
        }
    }

    // Sixteen-bit gray keeps the high byte.
    let g16 = load(include_bytes!("fixtures/gray16.png"));
    for y in 0..4u32 {
        for x in 0..16u32 {
            let v = ((16 * x + y) & 0xFF) as u8;
            assert_eq!(px(&g16, x, y), want([v; 3], 255), "pixel ({x}, {y})");
        }
    }
}

#[test]
fn palette_with_transparency() {
    let s = load(include_bytes!("fixtures/palette4.png"));
    let palette = [
        [255, 0, 0],
        [0, 255, 0],
        [0, 0, 255],
        [255, 255, 0],
        [0, 255, 255],
    ];
    let alpha = [0u8, 128];
    for y in 0..16u32 {
        for x in 0..16u32 {
            let i = ((x + y) % 5) as usize;
            let a = alpha.get(i).copied().unwrap_or(255);
            assert_eq!(px(&s, x, y), want(palette[i], a), "pixel ({x}, {y})");
        }
    }
}

#[test]
fn gray_with_alpha_and_sixteen_bit_rgb() {
    let ga = load(include_bytes!("fixtures/graya8.png"));
    for y in 0..4u32 {
        for x in 0..8u32 {
            let g = (20 * x + 5 * y) as u8;
            let a = (16 * y + 15) as u8;
            assert_eq!(px(&ga, x, y), want([g; 3], a), "pixel ({x}, {y})");
        }
    }

    let rgb16 = load(include_bytes!("fixtures/rgb16.png"));
    for y in 0..4u32 {
        for x in 0..8u32 {
            let rgb = [(16 * x) as u8, (16 * y) as u8, 128];
            assert_eq!(px(&rgb16, x, y), want(rgb, 255), "pixel ({x}, {y})");
        }
    }
}

#[test]
fn fixed_huffman_block_decodes() {
    // This fixture's first deflate block uses fixed codes (block type 1).
    let s = load(include_bytes!("fixtures/tiny_rgb.png"));
    assert_eq!(px(&s, 0, 0), want([255, 0, 0], 255));
    assert_eq!(px(&s, 1, 0), want([0, 255, 0], 255));
    assert_eq!(px(&s, 0, 1), want([0, 0, 255], 255));
    assert_eq!(px(&s, 1, 1), want([255, 255, 0], 255));
}

#[test]
fn rejects_a_file_that_is_not_png() {
    assert_eq!(
        err_of(decode_rgba8(b"GIF89a....")),
        DecodeError::BadSignature
    );
}

#[test]
fn rejects_truncated_files() {
    let bytes = include_bytes!("fixtures/rgb8_stored.png");
    let err = err_of(decode_rgba8(&bytes[..bytes.len() / 2]));
    assert_eq!(err, DecodeError::Truncated);
}

#[test]
fn a_corrupted_chunk_fails_its_crc() {
    let mut bytes = include_bytes!("fixtures/rgb8_stored.png").to_vec();
    // Flip a byte inside the IDAT data, which comes after the 33-byte IHDR chunk.
    let idat = bytes.windows(4).position(|w| w == b"IDAT").unwrap();
    bytes[idat + 6] ^= 0xFF;
    assert_eq!(
        err_of(decode_rgba8(&bytes)),
        DecodeError::BadChunk("CRC mismatch")
    );
}

/// CRC-32 as PNG uses it, for rebuilding a chunk after editing it in a test.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[test]
fn an_unknown_interlace_method_is_rejected() {
    let mut bytes = include_bytes!("fixtures/rgb8_stored.png").to_vec();
    // IHDR starts at offset 8: length (4), type (4), then 13 data bytes. Interlace is the last
    // data byte. Only 0 and 1 are defined, so 2 is malformed. Recompute the CRC so only that
    // rule fails.
    let data_start = 16;
    bytes[data_start + 12] = 2;
    let crc = crc32(&bytes[12..data_start + 13]);
    bytes[data_start + 13..data_start + 17].copy_from_slice(&crc.to_be_bytes());
    assert_eq!(
        err_of(decode_rgba8(&bytes)),
        DecodeError::BadChunk("interlace method")
    );
}

#[test]
fn libpng_written_rgba_matches_an_independent_decode() {
    // The PNG was written by libpng (through PyMuPDF). The expected bytes were computed with
    // Python's zlib and a separate unfilter, see fixtures/make_libpng_fixture.py.
    let s = load(include_bytes!("fixtures/libpng_rgba.png"));
    let expected = include_bytes!("fixtures/libpng_rgba.expected");
    assert_eq!(expected.len(), (s.width() * s.height() * 4) as usize);
    for (i, chunk) in expected.as_chunks::<4>().0.iter().enumerate() {
        let (x, y) = (i as u32 % s.width(), i as u32 / s.width());
        assert_eq!(
            px(&s, x, y),
            [chunk[0], chunk[1], chunk[2], chunk[3]],
            "pixel {i}"
        );
    }
}

#[test]
fn interlaced_rgba_decodes_every_pass_into_place() {
    // Written by make_interlaced_fixtures.py with the Adam7 passes. Odd dimensions (13 by 11)
    // leave partial rows and columns in several passes.
    let s = load(include_bytes!("fixtures/rgba8_interlaced.png"));
    assert_eq!((s.width(), s.height()), (13, 11));
    for y in 0..11u32 {
        for x in 0..13u32 {
            let rgb = [(17 * x) as u8, (17 * y) as u8, (x * y) as u8];
            let a = (255 - 8 * x) as u8;
            assert_eq!(px(&s, x, y), want(rgb, a), "pixel ({x}, {y})");
        }
    }
}

#[test]
fn interlaced_sub_byte_gray_unpacks_within_each_pass() {
    let s = load(include_bytes!("fixtures/gray2_interlaced.png"));
    assert_eq!((s.width(), s.height()), (10, 9));
    for y in 0..9u32 {
        for x in 0..10u32 {
            let v = (((x + y) % 4) * 85) as u8;
            assert_eq!(px(&s, x, y), want([v; 3], 255), "pixel ({x}, {y})");
        }
    }
}

#[test]
fn premultiplied_pixels_multiply_colour_by_alpha() {
    let mut s = Surface::<Rgba32F>::new(2, 1, ColorSpaceId::Srgb).unwrap();
    s.set_pixel(
        0,
        0,
        Rgba32F {
            r: 1.0,
            g: 0.5,
            b: 0.0,
            a: 0.5,
        },
    );
    s.set_pixel(
        1,
        0,
        Rgba32F {
            r: 0.2,
            g: 0.4,
            b: 0.6,
            a: 1.0,
        },
    );
    let p = s.premultiplied_pixels();
    assert_eq!(p[0], [0.5, 0.25, 0.0, 0.5]);
    assert_eq!(p[1], [0.2, 0.4, 0.6, 1.0]);
}
