/* BLOCK_HEADER_BEGIN =======================================================================
File    : blur.rs
Updated : 2026-12-30

# Description
Gaussian blur, rows first and then columns.

# Notes and constraints
Past the border the border texel is taken. In two or four channels the last is alpha and the
colour is weighted by it; where nothing covers, a texel keeps its colour. One or three channels
are blurred each on its own.
========================================================================= BLOCK_HEADER_END */

use wgpu::BufferUsages;

use crate::error::Error;
use crate::kernel::over_grid;
use crate::map::Map;

// ----------------------------------------------------------------------
/// The widest blur, as the sigma of the Gaussian in texels.
// ----------------------------------------------------------------------
pub const MAX_SIGMA: f32 = 1024.0;

const SHADER: &str = include_str!("blur.wgsl");

// --------------------------------------------------------------------------------
/// The map blurred by a Gaussian with this sigma in texels, cut off at
/// three sigma.
///
/// Differs from the CPU reference by at most 0.00001 in each channel for values from 0 to 1.
// --------------------------------------------------------------------------------
pub fn blur(map: &Map, sigma: f32) -> Result<Map, Error> {
    if !(0.0..=MAX_SIGMA).contains(&sigma) {
        return Err(Error::Input(format!(
            "a blur of sigma {sigma}: sigma has to be 0 to {MAX_SIGMA}"
        )));
    }

    let weights = weights(sigma);
    let radius = weights.len() as u32 - 1;
    let gpu = &map.gpu;

    gpu.run("blur", || {
        let weights = gpu.upload(
            "blur weights",
            bytemuck::cast_slice(&weights),
            BufferUsages::STORAGE,
        )?;
        let across = Map::empty(gpu, map.width, map.height, map.channels)?;
        let down = Map::empty(gpu, map.width, map.height, map.channels)?;
        let grid = [map.width, map.height];
        let cost = u64::from(2 * radius + 1) * u64::from(map.channels);

        for (from, to, along) in [(map, &across, [1, 0]), (&across, &down, [0, 1])] {
            let numbers = [map.channels, radius, along[0], along[1]];
            over_grid(
                gpu,
                "blur",
                SHADER,
                &[&from.buffer, &weights, &to.buffer],
                grid,
                cost,
                &numbers,
            )?;
        }

        Ok(down)
    })
}

// --------------------------------------------------------------------------------
/// The weights from the middle outwards, which add up to one over both sides.
// --------------------------------------------------------------------------------
fn weights(sigma: f32) -> Vec<f32> {
    let radius = (3.0 * sigma).ceil() as i32;
    let bell = |k: i32| {
        if k == 0 {
            1.0
        } else {
            (-((k * k) as f32) / (2.0 * sigma * sigma)).exp()
        }
    };
    let sum: f32 = (-radius..=radius).map(bell).sum();
    (0..=radius).map(|k| bell(k) / sum).collect()
}
