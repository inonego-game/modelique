/* BLOCK_HEADER_BEGIN =======================================================================
File    : textures.rs
Updated : 2026-12-30

# Description
Pictures of materials as the card takes them: four channels and every smaller level.

# Notes and constraints
Colours in sRGB are averaged as light. Several pictures are opened side by side.
========================================================================= BLOCK_HEADER_END */

use std::borrow::Borrow;

use modelique_core::image::Picture;
use modelique_core::srgb::{byte_to_linear, linear_to_byte};
use modelique_core::threads::shared;

// ============================================================
/// A picture with its smaller levels.
// ============================================================
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Texels {
    // ------------------------------------------------------------
    /// Pixels in a row of the largest level.
    // ------------------------------------------------------------
    pub width: u32,

    // ------------------------------------------------------------
    /// Rows of the largest level.
    // ------------------------------------------------------------
    pub height: u32,

    // ------------------------------------------------------------
    /// Whether the colours are in sRGB.
    // ------------------------------------------------------------
    pub srgb: bool,

    // ------------------------------------------------------------
    /// RGBA bytes of each level, the largest first.
    // ------------------------------------------------------------
    pub levels: Vec<Vec<u8>>,
}

// --------------------------------------------------------------------------------
/// Opens the files, several at a time. Each is its bytes, whether its
/// colours are in sRGB, and its name for errors.
// --------------------------------------------------------------------------------
pub fn open(files: &[impl Borrow<(Vec<u8>, bool, String)> + Sync]) -> Result<Vec<Texels>, String> {
    shared(files, 1, |file, out| {
        let (bytes, srgb, name) = file.borrow();
        out.push(
            Picture::read(bytes)
                .map(|picture| Texels::of(&picture, *srgb))
                .map_err(|e| format!("{name}: {e}")),
        );
    })
    .into_iter()
    .collect()
}

impl Texels {
    // region: Creation

    // ------------------------------------------------------------
    /// A single pixel, for where a material names no picture.
    // ------------------------------------------------------------
    pub fn plain(pixel: [u8; 4], srgb: bool) -> Texels {
        Texels {
            width: 1,
            height: 1,
            srgb,
            levels: vec![pixel.to_vec()],
        }
    }

    // ------------------------------------------------------------
    /// The levels of a picture.
    // ------------------------------------------------------------
    pub fn of(picture: &Picture, srgb: bool) -> Texels {
        let channels = usize::from(picture.channels);
        let mut pixels = Vec::with_capacity(picture.width as usize * picture.height as usize * 4);

        for p in picture.pixels.chunks_exact(channels) {
            pixels.extend_from_slice(&match *p {
                [g] => [g, g, g, 255],
                [g, a] => [g, g, g, a],
                [r, g, b] => [r, g, b, 255],
                _ => [p[0], p[1], p[2], p[3]],
            });
        }

        let light: [f32; 256] = std::array::from_fn(|byte| match srgb {
            true => byte_to_linear(byte as u8),
            false => byte as f32 / 255.0,
        });
        let (mut width, mut height) = (picture.width, picture.height);
        let mut levels = vec![pixels];

        while width > 1 || height > 1 {
            let above = &levels[levels.len() - 1];
            let (next_width, next_height) = ((width / 2).max(1), (height / 2).max(1));
            let mut next = Vec::with_capacity(next_width as usize * next_height as usize * 4);

            for y in 0..next_height {
                for x in 0..next_width {
                    let at = |dx: u32, dy: u32| {
                        let x = (2 * x + dx).min(width - 1);
                        let y = (2 * y + dy).min(height - 1);
                        (y * width + x) as usize * 4
                    };
                    let four = [at(0, 0), at(1, 0), at(0, 1), at(1, 1)];

                    for channel in 0..3 {
                        let sum: f32 = four
                            .iter()
                            .map(|&i| light[usize::from(above[i + channel])])
                            .sum();
                        let mean = sum / 4.0;
                        next.push(match srgb {
                            true => linear_to_byte(mean),
                            false => (mean * 255.0 + 0.5) as u8,
                        });
                    }

                    let alpha: u32 = four.iter().map(|&i| u32::from(above[i + 3])).sum();
                    next.push(((alpha + 2) / 4) as u8);
                }
            }

            levels.push(next);
            (width, height) = (next_width, next_height);
        }

        Texels {
            width: picture.width,
            height: picture.height,
            srgb,
            levels,
        }
    }

    // endregion: Creation
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_reach_one_pixel_and_average_light() {
        // Black and white side by side are half the light, which is byte 188 in sRGB.
        let picture = Picture {
            width: 2,
            height: 1,
            channels: 1,
            pixels: vec![0, 255],
        };

        let colour = Texels::of(&picture, true);
        assert_eq!(colour.levels.len(), 2);
        assert_eq!(colour.levels[1], [188, 188, 188, 255]);
        assert_eq!(Texels::of(&picture, false).levels[1], [128, 128, 128, 255]);
    }
}
