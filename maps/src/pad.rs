/* BLOCK_HEADER_BEGIN =======================================================================
File    : pad.rs
Updated : 2026-12-30

# Description
Spreads a map past the edges of its UV pieces: each texel outside them takes the values of the
nearest texel inside, up to a distance.

# Notes and constraints
Values are copied, never mixed, so ids and normals stay what they were. Of two texels equally
near, the one in the earlier row wins, then the one further left. The border does not wrap.
========================================================================= BLOCK_HEADER_END */

use wgpu::BufferUsages;

use crate::error::Error;
use crate::kernel::over_grid;
use crate::map::Map;

// ------------------------------------------------------------
/// The furthest a map is spread, in texels.
// ------------------------------------------------------------
pub const MAX_PADDING: u32 = 1024;

const ACROSS: &str = include_str!("pad_across.wgsl");
const DOWN: &str = include_str!("pad_down.wgsl");

// ----------------------------------------------------------------------
/// The map spread by `padding` texels past what `coverage` marks.
///
/// `coverage` has one channel and the size of the map; a texel above 0 is inside. Gives exactly
/// what the CPU reference gives.
// ----------------------------------------------------------------------
pub fn pad(map: &Map, coverage: &Map, padding: u32) -> Result<Map, Error> {
    map.matches(coverage, "the coverage")?;

    if coverage.channels != 1 {
        return Err(Error::Input(format!(
            "the coverage has {} channels and has to have 1",
            coverage.channels
        )));
    }

    if padding > MAX_PADDING {
        return Err(Error::Input(format!(
            "padding of {padding} texels: the most is {MAX_PADDING}"
        )));
    }

    let gpu = &map.gpu;
    gpu.run("padding", || {
        let result = Map::empty(gpu, map.width, map.height, map.channels)?;
        // For each texel, the column of the nearest one inside its own row.
        let texels = u64::from(map.width) * u64::from(map.height);
        let near = gpu.buffer("near", texels * 4, BufferUsages::STORAGE)?;
        let grid = [map.width, map.height];
        let cost = u64::from(2 * padding + 1);

        over_grid(
            gpu,
            "padding across",
            ACROSS,
            &[&coverage.buffer, &near],
            grid,
            cost,
            &[padding],
        )?;
        let bound = [&*map.buffer, &*coverage.buffer, &*near, &*result.buffer];
        over_grid(
            gpu,
            "padding down",
            DOWN,
            &bound,
            grid,
            cost,
            &[padding, map.channels],
        )?;
        Ok(result)
    })
}
