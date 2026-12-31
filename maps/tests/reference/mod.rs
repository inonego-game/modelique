/* BLOCK_HEADER_BEGIN =======================================================================
File    : mod.rs
Updated : 2026-12-30

# Description
The plain way on the processor to each texture operation, and the most that the card may differ
from it in a channel.

# Notes and constraints
Written for reading, not for speed, and apart from the shaders: it is what they are checked
against.
========================================================================= BLOCK_HEADER_END */

use modelique_maps::{Image, Noise};

// ----------------------------------------------------------------------
/// The most a channel of a blur may differ, for values from 0 to 1.
// ----------------------------------------------------------------------
pub const BLUR_MOST: f32 = 1e-5;

// ------------------------------------------------------------
/// The most a noise value may differ.
// ------------------------------------------------------------
pub const NOISE_MOST: f32 = 1e-5;

// --------------------------------------------------------------------------------
/// The most a channel of composited layers may differ, for values from 0 to 1.
// --------------------------------------------------------------------------------
pub const COMPOSITE_MOST: f32 = 1e-5;

// ------------------------------------------------------------
/// Padding copies values, so it may not differ at all.
// ------------------------------------------------------------
pub const PADDING_MOST: f32 = 0.0;

// ----------------------------------------------------------------------
/// The most a channel may differ when sRGB bytes are turned linear.
// ----------------------------------------------------------------------
pub const DECODE_MOST: f32 = 1e-5;

// --------------------------------------------------------------------------------
/// The most a byte may differ when linear values are turned into sRGB:
/// one step of 255.
// --------------------------------------------------------------------------------
pub const ENCODE_MOST: u8 = 1;

fn index(image: &Image, x: u32, y: u32) -> usize {
    ((y * image.width + x) * image.channels) as usize
}

// --------------------------------------------------------------------------------
/// The Gaussian blur of `image` with this sigma in texels, cut off at
/// three sigma.
///
/// Rows are blurred first, then columns. Past the edge, the edge texel is used.
// --------------------------------------------------------------------------------
pub fn blur(image: &Image, sigma: f32) -> Image {
    if image.channels % 2 == 1 {
        return blur_each(image, sigma);
    }

    // With alpha: multiply it into the colour, blur all of it, and divide it out again.
    let channels = image.channels as usize;
    let mut weighted = image.clone();
    for texel in weighted.data.chunks_exact_mut(channels) {
        let alpha = texel[channels - 1];
        texel[..channels - 1].iter_mut().for_each(|v| *v *= alpha);
    }

    let mut result = blur_each(&weighted, sigma);
    for (texel, before) in result
        .data
        .chunks_exact_mut(channels)
        .zip(image.data.chunks_exact(channels))
    {
        let alpha = texel[channels - 1];
        for (value, &kept) in texel[..channels - 1].iter_mut().zip(before) {
            *value = if alpha > 0.0 { *value / alpha } else { kept };
        }
    }

    result
}

// ------------------------------------------------------------
/// Each channel on its own.
// ------------------------------------------------------------
fn blur_each(image: &Image, sigma: f32) -> Image {
    let radius = (3.0 * sigma).ceil() as i32;
    let bell: Vec<f64> = (-radius..=radius)
        .map(|k| {
            if k == 0 {
                1.0
            } else {
                (-f64::from(k * k) / (2.0 * f64::from(sigma).powi(2))).exp()
            }
        })
        .collect();
    let sum: f64 = bell.iter().sum();

    let direction = |source: &Image, along: (i32, i32)| {
        let mut result = source.clone();

        for y in 0..source.height {
            for x in 0..source.width {
                for channel in 0..source.channels as usize {
                    let mut value = 0.0;
                    for (k, weight) in (-radius..=radius).zip(&bell) {
                        let there_x =
                            (x as i32 + along.0 * k).clamp(0, source.width as i32 - 1) as u32;
                        let there_y =
                            (y as i32 + along.1 * k).clamp(0, source.height as i32 - 1) as u32;
                        value += weight / sum
                            * f64::from(source.data[index(source, there_x, there_y) + channel]);
                    }
                    result.data[index(source, x, y) + channel] = value as f32;
                }
            }
        }

        result
    };

    direction(&direction(image, (1, 0)), (0, 1))
}

fn corner(cell: [i32; 3], seed: u32) -> f32 {
    let [x, y, z] = cell.map(|c| c as u32);
    let mut h = seed
        ^ x.wrapping_mul(0x8da6_b343)
        ^ y.wrapping_mul(0xd816_3841)
        ^ z.wrapping_mul(0xcb1a_b31f);
    h = (h ^ (h >> 16)).wrapping_mul(0x85eb_ca6b);
    h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae35);
    ((h ^ (h >> 16)) >> 8) as f32 / 16_777_216.0
}

fn lattice(at: [f32; 3], seed: u32) -> f32 {
    let cell = at.map(|v| v.floor() as i32);
    let part = at.map(|v| v - v.floor());
    let t = part.map(|v| v * v * (3.0 - 2.0 * v));
    let mut value = 0.0;

    // Each of the eight corners counts as far as the point is near to it.
    for k in 0..8 {
        let side = [k & 1, (k >> 1) & 1, (k >> 2) & 1];
        let weight: f32 = (0..3)
            .map(|a| if side[a] == 1 { t[a] } else { 1.0 - t[a] })
            .product();
        value += weight * corner(std::array::from_fn(|a| cell[a] + side[a]), seed);
    }

    value
}

// --------------------------------------------------------------------------------
/// The noise value at a point, from 0 to 1: the octaves added up, each at
/// twice the frequency and half the weight of the one before.
// --------------------------------------------------------------------------------
pub fn noise_value(point: [f32; 3], noise: Noise) -> f32 {
    let (mut sum, mut whole) = (0.0, 0.0);

    for octave in 0..noise.octaves {
        let weight = 0.5f32.powi(octave as i32);
        let at = point.map(|v| v * noise.frequency * (1u32 << octave) as f32);
        sum += weight
            * lattice(
                at,
                noise.seed.wrapping_add(octave.wrapping_mul(0x9e37_79b9)),
            );
        whole += weight;
    }

    sum / whole
}

// ----------------------------------------------------------------------
/// Noise at the middle of each texel of a `width` by `height` image.
// ----------------------------------------------------------------------
pub fn noise(width: u32, height: u32, noise: Noise) -> Image {
    let mut result = Image::new(width, height, 1);

    for y in 0..height {
        for x in 0..width {
            result.data[(y * width + x) as usize] =
                noise_value([x as f32 + 0.5, y as f32 + 0.5, 0.0], noise);
        }
    }

    result
}

// ----------------------------------------------------------------------
/// Noise at the point each texel of `points` holds, taken from
/// its first three channels.
// ----------------------------------------------------------------------
pub fn noise_at(points: &Image, noise: Noise) -> Image {
    let mut result = Image::new(points.width, points.height, 1);

    for (value, point) in result.data.iter_mut().zip(points.data.as_chunks::<3>().0) {
        *value = noise_value([point[0], point[1], point[2]], noise);
    }

    result
}

// ============================================================
/// What a layer lays on, held in main memory.
// ============================================================
pub enum Over<'a> {
    Image(&'a Image),
    Value([f32; 4]),
}

// ============================================================
/// One layer: what, through which mask, how much.
// ============================================================
pub struct Plain<'a> {
    // ----------------------------------------------------------------------
    /// What the layer lays on: an image, or one value for every texel.
    // ----------------------------------------------------------------------
    pub over: Over<'a>,
    // ----------------------------------------------------------------------
    /// A mask with one value per texel, from 0 to 1, or none to show the
    /// layer everywhere.
    // ----------------------------------------------------------------------
    pub mask: Option<&'a Image>,
    // --------------------------------------------------------------------------------
    /// How much of the layer shows, from 0 to 1, multiplied with the mask.
    // --------------------------------------------------------------------------------
    pub opacity: f32,
}

// --------------------------------------------------------------------------------
/// Lays `layers` over `base` one after another, in the plain way. `base`
/// itself is not changed.
// --------------------------------------------------------------------------------
pub fn composite(base: &Image, layers: &[Plain<'_>]) -> Image {
    let mut result = base.clone();
    let channels = base.channels as usize;

    for layer in layers {
        for (texel, under) in result.data.chunks_exact_mut(channels).enumerate() {
            let top: Vec<f32> = match layer.over {
                Over::Image(image) => image.data[texel * channels..][..channels].to_vec(),
                Over::Value(value) => value[..channels].to_vec(),
            };
            let cover = layer.opacity
                * layer
                    .mask
                    .map_or(1.0, |mask| mask.data[texel].clamp(0.0, 1.0));

            if channels == 2 || channels == 4 {
                let last = channels - 1;
                let above = top[last].clamp(0.0, 1.0) * cover;
                let alpha = above + under[last] * (1.0 - above);
                if alpha > 0.0 {
                    for k in 0..last {
                        under[k] =
                            (top[k] * above + under[k] * under[last] * (1.0 - above)) / alpha;
                    }
                }
                under[last] = alpha;
            } else {
                for k in 0..channels {
                    under[k] = under[k] * (1.0 - cover) + top[k] * cover;
                }
            }
        }
    }

    result
}

// --------------------------------------------------------------------------------
/// Fills each texel outside `coverage` with the nearest covered texel within
/// `padding` texels. A texel with none in reach keeps its value.
// --------------------------------------------------------------------------------
pub fn pad(image: &Image, coverage: &Image, padding: u32) -> Image {
    // Every step to a neighbour within reach, the nearest first, then the earlier row, then the further left.
    let reach = padding as i32;
    let mut steps: Vec<(i32, i32, i32)> = (-reach..=reach)
        .flat_map(|dy| (-reach..=reach).map(move |dx| (dx * dx + dy * dy, dy, dx)))
        .filter(|&(distance, ..)| distance <= reach * reach)
        .collect();
    steps.sort_unstable();

    let mut result = image.clone();
    let inside = |x: i32, y: i32| {
        x >= 0
            && y >= 0
            && x < image.width as i32
            && y < image.height as i32
            && coverage.data[(y as u32 * image.width + x as u32) as usize] > 0.0
    };

    for y in 0..image.height as i32 {
        for x in 0..image.width as i32 {
            if inside(x, y) {
                continue;
            }

            let nearest = steps.iter().find(|&&(_, dy, dx)| inside(x + dx, y + dy));
            if let Some(&(_, dy, dx)) = nearest {
                let from = index(image, (x + dx) as u32, (y + dy) as u32);
                let to = index(image, x as u32, y as u32);
                result.data[to..to + image.channels as usize]
                    .copy_from_slice(&image.data[from..from + image.channels as usize]);
            }
        }
    }

    result
}

// --------------------------------------------------------------------------------
/// The linear value of an sRGB byte. With `alpha`, the byte is a plain value
/// from 0 to 1.
// --------------------------------------------------------------------------------
pub fn decode(byte: u8, alpha: bool) -> f32 {
    let value = f64::from(byte) / 255.0;
    let linear = match value {
        _ if alpha => value,
        v if v <= 0.04045 => v / 12.92,
        v => ((v + 0.055) / 1.055).powf(2.4),
    };
    linear as f32
}

// --------------------------------------------------------------------------------
/// The sRGB byte of a linear value, clamped to 0 to 1. With `alpha`, the byte
/// is the plain value.
// --------------------------------------------------------------------------------
pub fn encode(value: f32, alpha: bool) -> u8 {
    let value = f64::from(value.clamp(0.0, 1.0));
    let stored = match value {
        _ if alpha => value,
        v if v <= 0.003_130_8 => v * 12.92,
        v => 1.055 * v.powf(1.0 / 2.4) - 0.055,
    };
    (stored * 255.0 + 0.5).floor() as u8
}
