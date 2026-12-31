/* BLOCK_HEADER_BEGIN =======================================================================
File    : noise.rs
Updated : 2026-12-30

# Description
Value noise in several octaves, over the texels of an image or over points in space.

# Notes and constraints
Each octave has twice the frequency and half the weight of the one before. This is not the noise
of weathering nor that of weaving, which keep their own patterns.
========================================================================= BLOCK_HEADER_END */

use std::sync::Arc;

use modelique_gpu::Gpu;

use crate::error::Error;
use crate::kernel::over_grid;
use crate::map::{MAX_SIDE, Map};

// ------------------------------------------------------------
/// The most octaves of a noise.
// ------------------------------------------------------------
pub const MAX_OCTAVES: u32 = 16;

const SHADER: &str = include_str!("noise.wgsl");

// ============================================================
/// Which noise.
// ============================================================
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Noise {
    // ------------------------------------------------------------
    /// Which of the patterns.
    // ------------------------------------------------------------
    pub seed: u32,

    // ----------------------------------------------------------------------
    /// Lattice cells of the first octave for each texel, or for each
    /// unit of the points.
    // ----------------------------------------------------------------------
    pub frequency: f32,

    // ------------------------------------------------------------
    /// How many octaves are added up, 1 to [`MAX_OCTAVES`].
    // ------------------------------------------------------------
    pub octaves: u32,
}

// ----------------------------------------------------------------------
/// Noise over the middles of the texels: one channel from 0 to 1.
///
/// Differs from the CPU reference by at most 0.00001.
// ----------------------------------------------------------------------
pub fn noise(gpu: &Arc<Gpu>, width: u32, height: u32, noise: Noise) -> Result<Map, Error> {
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return Err(Error::Input(format!(
            "noise of {width}x{height}: each side has to be 1 to {MAX_SIDE}"
        )));
    }

    run(gpu, [width, height], None, noise)
}

// ----------------------------------------------------------------------
/// Noise at the point each texel holds: one channel from 0 to 1.
///
/// `points` has three channels, such as the positions on a surface, so that the noise runs across
/// the seams of its layout. Differs from the CPU reference by at most 0.00001.
// ----------------------------------------------------------------------
pub fn noise_at(points: &Map, noise: Noise) -> Result<Map, Error> {
    if points.channels != 3 {
        return Err(Error::Input(format!(
            "points have 3 channels, this map has {}",
            points.channels
        )));
    }

    run(
        &points.gpu,
        [points.width, points.height],
        Some(points),
        noise,
    )
}

fn run(
    gpu: &Arc<Gpu>,
    [width, height]: [u32; 2],
    points: Option<&Map>,
    noise: Noise,
) -> Result<Map, Error> {
    let Noise {
        seed,
        frequency,
        octaves,
    } = noise;

    if !(frequency.is_finite() && frequency > 0.0) {
        return Err(Error::Input(format!(
            "noise frequency {frequency}: it has to be above 0"
        )));
    }

    if !(1..=MAX_OCTAVES).contains(&octaves) {
        return Err(Error::Input(format!(
            "{octaves} octaves: noise has 1 to {MAX_OCTAVES}"
        )));
    }

    if gpu.info().software {
        return Err(Error::Gpu(modelique_gpu::Error::NoGraphicsCard));
    }

    gpu.run("noise", || {
        let result = Map::empty(gpu, width, height, 1)?;
        // A binding cannot be left empty; without points a buffer of one number stands there.
        let none = gpu.buffer("no points", 4, wgpu::BufferUsages::STORAGE)?;
        let from = points.map_or(&*none, |points| &*points.buffer);
        let numbers = [
            seed,
            frequency.to_bits(),
            octaves,
            u32::from(points.is_some()),
        ];
        let cost = u64::from(octaves) * 64;
        over_grid(
            gpu,
            "noise",
            SHADER,
            &[from, &result.buffer],
            [width, height],
            cost,
            &numbers,
        )?;
        Ok(result)
    })
}
