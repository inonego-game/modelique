/* BLOCK_HEADER_BEGIN =======================================================================
File    : kernel.rs
Updated : 2026-12-30

# Description
Runs a compute shader over a grid, rows in pieces.

# Notes and constraints
Binding 0 of such a shader is the piece: first row, rows, width, height, then its own numbers.
Its workgroups are 8 by 8, and it leaves out what lies past the width and the rows.
========================================================================= BLOCK_HEADER_END */

use modelique_gpu::Gpu;
use wgpu::BufferUsages;

use crate::error::Error;

// --------------------------------------------------------------------------------
/// Runs `shader` over `width` by `height`. `cost` is how many simple steps
/// one place of the grid takes.
///
/// The buffers are bound after the piece, at 1, 2 and so on.
// --------------------------------------------------------------------------------
pub(crate) fn over_grid(
    gpu: &Gpu,
    name: &str,
    shader: &str,
    buffers: &[&wgpu::Buffer],
    [width, height]: [u32; 2],
    cost: u64,
    numbers: &[u32],
) -> Result<(), Error> {
    let pipeline = gpu.compute(name, shader, "main")?;
    let mut piece = vec![0, 0, width, height];
    piece.extend_from_slice(numbers);

    let given = gpu.upload(name, bytemuck::cast_slice(&piece), BufferUsages::STORAGE)?;
    let mut bound: Vec<&wgpu::Buffer> = vec![&given];
    bound.extend_from_slice(buffers);
    let group = gpu.bind_group(&pipeline, &bound)?;

    gpu.in_pieces(height, u64::from(width) * cost, |rows, encoder| {
        let count = rows.end - rows.start;
        gpu.queue()
            .write_buffer(&given, 0, bytemuck::cast_slice(&[rows.start, count]));
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(width.div_ceil(8), count.div_ceil(8), 1);
    })?;

    Ok(())
}
