/* BLOCK_HEADER_BEGIN =======================================================================
File    : layers.rs
Updated : 2026-12-30

# Description
Lays layers over a map, the first one first: each a map or one value, through a mask, with an
opacity.

# Notes and constraints
One way of mixing: the layer covers what is under it. In two or four channels the last is
straight alpha, and where nothing covers, the colour under it is kept.
========================================================================= BLOCK_HEADER_END */

use wgpu::BufferUsages;

use crate::error::Error;
use crate::kernel::over_grid;
use crate::map::Map;

const SHADER: &str = include_str!("layers.wgsl");

// ============================================================
/// What a layer lays on.
// ============================================================
#[derive(Clone, Copy)]
pub enum Content<'a> {
    /// A map of the size and channels of the base.
    Map(&'a Map),
    /// The same value everywhere; as many of the four numbers as the base has channels.
    Fill([f32; 4]),
}

// ============================================================
/// One layer.
// ============================================================
#[derive(Clone, Copy)]
pub struct Layer<'a> {
    // ------------------------------------------------------------
    /// What it lays on.
    // ------------------------------------------------------------
    pub content: Content<'a>,

    // ----------------------------------------------------------------------
    /// Where it covers: a map of one channel and the size of the base.
    // ----------------------------------------------------------------------
    pub mask: Option<&'a Map>,

    // ------------------------------------------------------------
    /// How much it covers, 0 to 1.
    // ------------------------------------------------------------
    pub opacity: f32,
}

// ------------------------------------------------------------
/// The base with the layers laid over it.
///
/// Differs from the CPU reference by at most 0.00001 in each channel for values from 0 to 1.
// ------------------------------------------------------------
pub fn composite(base: &Map, layers: &[Layer<'_>]) -> Result<Map, Error> {
    for (number, layer) in (1..).zip(layers) {
        if !(0.0..=1.0).contains(&layer.opacity) {
            return Err(Error::Input(format!(
                "layer {number}: opacity {} is not 0 to 1",
                layer.opacity
            )));
        }

        if let Content::Map(map) = layer.content {
            base.matches(map, &format!("layer {number}"))?;
            if map.channels != base.channels {
                return Err(Error::Input(format!(
                    "layer {number} has {} channels and the base {}",
                    map.channels, base.channels
                )));
            }
        }

        if let Some(mask) = layer.mask {
            base.matches(mask, &format!("the mask of layer {number}"))?;
            if mask.channels != 1 {
                return Err(Error::Input(format!(
                    "the mask of layer {number} has to have 1 channel"
                )));
            }
        }
    }

    let gpu = &base.gpu;
    gpu.run("layers", || {
        let result = Map::empty(gpu, base.width, base.height, base.channels)?;
        let mut encoder = gpu.device().create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&base.buffer, 0, &result.buffer, 0, base.buffer.size());
        gpu.submit(encoder.finish())?;

        // A binding cannot be left empty; where there is no map a buffer of one number stands there.
        let none = gpu.buffer("no map", 4, BufferUsages::STORAGE)?;
        let grid = [base.width, base.height];

        for layer in layers {
            let (content, value) = match layer.content {
                Content::Map(map) => (&*map.buffer, None),
                Content::Fill(value) => (&*none, Some(value)),
            };
            let mask = layer.mask.map_or(&*none, |mask| &*mask.buffer);
            let filled = u32::from(value.is_some());
            let masked = u32::from(layer.mask.is_some());
            let mut numbers = vec![base.channels, filled, masked, layer.opacity.to_bits()];
            numbers.extend(value.unwrap_or_default().map(f32::to_bits));
            let bound = [content, mask, &*result.buffer];
            over_grid(
                gpu,
                "layers",
                SHADER,
                &bound,
                grid,
                u64::from(base.channels) * 4,
                &numbers,
            )?;
        }

        Ok(result)
    })
}
