/* BLOCK_HEADER_BEGIN =======================================================================
File    : image.rs
Updated : 2026-12-30

# Description
Pictures with eight bits for each channel: PNG written and read, JPEG read.

# Notes and constraints
The same picture gives the same PNG bytes.
========================================================================= BLOCK_HEADER_END */

use std::io::Cursor;

use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

// ------------------------------------------------------------
/// The most pixels along a side of a picture that is read.
// ------------------------------------------------------------
const LARGEST: usize = 16384;

// ------------------------------------------------------------
/// The first bytes of every PNG file.
// ------------------------------------------------------------
const PNG_START: &[u8] = b"\x89PNG";

// ------------------------------------------------------------
/// The first bytes of every JPEG file.
// ------------------------------------------------------------
const JPEG_START: &[u8] = b"\xff\xd8";

// ============================================================
/// A picture, row by row from the top.
// ============================================================
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Picture {
    // ------------------------------------------------------------
    /// Pixels in a row.
    // ------------------------------------------------------------
    pub width: u32,

    // ------------------------------------------------------------
    /// Rows.
    // ------------------------------------------------------------
    pub height: u32,

    // ----------------------------------------------------------------------
    /// Numbers in a pixel: 1 grey, 2 grey and alpha, 3 colour, 4 colour
    /// and alpha.
    // ----------------------------------------------------------------------
    pub channels: u8,

    // ------------------------------------------------------------
    /// `width * height * channels` numbers.
    // ------------------------------------------------------------
    pub pixels: Vec<u8>,
}

impl Picture {
    // region: reading

    // ----------------------------------------------------------------------
    /// Read the bytes of a PNG or JPEG file. A PNG with 16 bits comes
    /// out with 8, and one with a palette with its colours.
    // ----------------------------------------------------------------------
    pub fn read(bytes: &[u8]) -> Result<Picture, String> {
        if bytes.starts_with(PNG_START) {
            read_png(bytes).map_err(|e| format!("the PNG cannot be read: {e}"))
        } else if bytes.starts_with(JPEG_START) {
            read_jpeg(bytes).map_err(|e| format!("the JPEG cannot be read: {e}"))
        } else {
            Err("not a PNG or JPEG picture".into())
        }
    }

    // endregion: reading

    // region: writing

    // ------------------------------------------------------------
    /// The bytes of a PNG file of the picture.
    // ------------------------------------------------------------
    pub fn png(&self) -> Result<Vec<u8>, String> {
        let color = match self.channels {
            1 => png::ColorType::Grayscale,
            2 => png::ColorType::GrayscaleAlpha,
            3 => png::ColorType::Rgb,
            4 => png::ColorType::Rgba,
            other => return Err(format!("a picture has 1 to 4 channels, not {other}")),
        };
        let wanted = self.width as usize * self.height as usize * usize::from(self.channels);
        if self.pixels.len() != wanted || wanted == 0 {
            return Err(format!(
                "a picture of this size has {wanted} numbers, not {}",
                self.pixels.len()
            ));
        }

        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, self.width, self.height);
        encoder.set_color(color);
        encoder.set_depth(png::BitDepth::Eight);
        let written = encoder.write_header().and_then(|mut writer| {
            writer.write_image_data(&self.pixels)?;
            writer.finish()
        });
        written.map_err(|e| format!("the PNG cannot be written: {e}"))?;
        Ok(out)
    }

    // endregion: writing
}

fn read_png(bytes: &[u8]) -> Result<Picture, String> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_limits(png::Limits {
        bytes: LARGEST * LARGEST * 8,
    });
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let (width, height) = reader.info().size();
    if width as usize > LARGEST || height as usize > LARGEST {
        return Err(format!(
            "it is {width} x {height}, more than {LARGEST} pixels on a side"
        ));
    }

    let size = reader.output_buffer_size().ok_or("it is too large")?;
    let mut pixels = vec![0; size];
    let frame = reader.next_frame(&mut pixels).map_err(|e| e.to_string())?;
    pixels.truncate(frame.buffer_size());
    let channels = frame.color_type.samples() as u8;
    Ok(Picture {
        width: frame.width,
        height: frame.height,
        channels,
        pixels,
    })
}

fn read_jpeg(bytes: &[u8]) -> Result<Picture, String> {
    decode_jpeg(bytes).or_else(|refused| {
        // Some programs pad between the parts of the header. Without the padding it is read as strictly.
        let clean = without_stray_bytes(bytes);
        clean
            .and_then(|clean| decode_jpeg(&clean).ok())
            .ok_or(refused)
    })
}

// --------------------------------------------------------------------------------
/// The file without bytes that stand between the segments of its header; None
/// when there are none.
// --------------------------------------------------------------------------------
fn without_stray_bytes(bytes: &[u8]) -> Option<Vec<u8>> {
    const START_OF_SCAN: u8 = 0xda;

    let mut out = bytes.get(..2)?.to_vec();
    let mut at = 2;
    let mut dropped = false;
    loop {
        let marker = at + bytes.get(at..)?.iter().position(|&b| b == 0xff)?;
        dropped |= marker > at;
        let code = marker + bytes[marker..].iter().position(|&b| b != 0xff)?;
        match bytes[code] {
            START_OF_SCAN => {
                out.extend_from_slice(&bytes[marker..]);
                return dropped.then_some(out);
            }
            // These stand alone, without a length.
            0x01 | 0xd0..=0xd9 => at = code + 1,
            _ => {
                let length = bytes.get(code + 1..code + 3)?;
                at = code + 1 + usize::from(u16::from_be_bytes([length[0], length[1]]));
            }
        }
        out.extend_from_slice(bytes.get(marker..at)?);
    }
}

fn decode_jpeg(bytes: &[u8]) -> Result<Picture, String> {
    // Strict, or a file that was cut short comes back at full size, much of it wrong.
    let options = DecoderOptions::default()
        .set_strict_mode(true)
        .set_max_width(LARGEST)
        .set_max_height(LARGEST);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    decoder.decode_headers().map_err(|e| e.to_string())?;
    // A grey picture stays grey; everything else comes out as colour.
    let (space, channels) = match decoder.input_colorspace() {
        Some(ColorSpace::Luma) => (ColorSpace::Luma, 1),
        _ => (ColorSpace::RGB, 3),
    };
    decoder.set_options(options.jpeg_set_out_colorspace(space));
    let pixels = decoder.decode().map_err(|e| e.to_string())?;
    let (width, height) = decoder.dimensions().ok_or("it has no size")?;
    Ok(Picture {
        width: width as u32,
        height: height as u32,
        channels,
        pixels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_comes_back_as_it_was() {
        for channels in 1..=4 {
            let pixels = (0..3 * 2 * u32::from(channels))
                .map(|i| (i * 11) as u8)
                .collect();
            let picture = Picture {
                width: 3,
                height: 2,
                channels,
                pixels,
            };
            let bytes = picture.png().unwrap();
            assert_eq!(picture.png().unwrap(), bytes);
            assert_eq!(Picture::read(&bytes).unwrap(), picture);
        }
    }

    #[test]
    fn padding_between_the_parts_of_a_jpeg_header_is_passed_over() {
        let head = [0xff, 0xd8, 0xff, 0xe0, 0x00, 0x04, 1, 2];
        let rest = [0xff, 0xdb, 0x00, 0x02, 0xff, 0xda, 9, 0xff, 0xd9];
        let padded = [&head[..], &[0, 0], &rest[..]].concat();
        assert_eq!(
            without_stray_bytes(&padded),
            Some([&head[..], &rest[..]].concat())
        );
        assert_eq!(without_stray_bytes(&[&head[..], &rest[..]].concat()), None);
    }

    #[test]
    fn jpeg_is_read() {
        // 8 x 8, one grey channel, every pixel 128, written by hand: tables, one block of zeros.
        let mut bytes = vec![0xff, 0xd8, 0xff, 0xdb, 0x00, 0x43, 0x00];
        bytes.extend([1; 64]);
        bytes.extend([
            0xff, 0xc0, 0x00, 0x0b, 0x08, 0x00, 0x08, 0x00, 0x08, 0x01, 0x01, 0x11, 0x00,
        ]);
        for class in [0x00, 0x10] {
            // One code of one bit, for the value 0.
            bytes.extend([0xff, 0xc4, 0x00, 0x14, class, 0x01]);
            bytes.extend([0; 15]);
            bytes.push(0x00);
        }
        bytes.extend([
            0xff, 0xda, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3f, 0x00, 0x3f, 0xff, 0xd9,
        ]);

        let picture = Picture::read(&bytes).unwrap();
        assert_eq!((picture.width, picture.height, picture.channels), (8, 8, 1));
        assert_eq!(picture.pixels, vec![128; 64]);
    }

    #[test]
    fn a_cut_jpeg_is_refused() {
        // 32 x 32 of grey noise.
        let whole = include_bytes!("../tests/data/noise.jpg");
        assert!(Picture::read(whole).is_ok());
        for percent in [10, 50, 90, 99] {
            let cut = &whole[..whole.len() * percent / 100];
            assert!(Picture::read(cut).is_err(), "{percent} %");
        }
    }

    #[test]
    fn other_bytes_are_refused() {
        assert!(Picture::read(b"GIF89a").is_err());
        assert!(Picture::read(b"\x89PNG\r\n\x1a\n").is_err());
        assert!(Picture::read(b"\xff\xd8\xff").is_err());
    }
}
