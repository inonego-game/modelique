/* BLOCK_HEADER_BEGIN =======================================================================
File    : map.rs
Updated : 2026-12-30

# Description
An image in main memory, the same held by the card, and sRGB bytes going to and from it.

# Notes and constraints
Texels follow row by row, channels side by side. One channel is grey, two are grey and alpha,
three are colour, four are colour and alpha. Alpha is straight, not multiplied into the colour,
and never converted from or to sRGB.
========================================================================= BLOCK_HEADER_END */

use std::sync::Arc;

use modelique_gpu::{Buffer, Gpu};
use wgpu::BufferUsages;

use crate::error::Error;
use crate::kernel::over_grid;

// ------------------------------------------------------------
/// The longest side an image may have.
// ------------------------------------------------------------
pub const MAX_SIDE: u32 = 32_768;

// --------------------------------------------------------------------------------
/// How many words of bytes one row of the grid takes when converting to sRGB.
// --------------------------------------------------------------------------------
const WORDS: u32 = 256;

const DECODE: &str = include_str!("srgb_decode.wgsl");
const ENCODE: &str = include_str!("srgb_encode.wgsl");

// ============================================================
/// An image of linear values in main memory.
// ============================================================
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    // ------------------------------------------------------------
    /// Texels in a row.
    // ------------------------------------------------------------
    pub width: u32,

    // ------------------------------------------------------------
    /// Rows.
    // ------------------------------------------------------------
    pub height: u32,

    // ------------------------------------------------------------
    /// Values in a texel, 1 to 4.
    // ------------------------------------------------------------
    pub channels: u32,

    // ------------------------------------------------------------
    /// The values, `width * height * channels` of them.
    // ------------------------------------------------------------
    pub data: Vec<f32>,
}

impl Image {
    // ------------------------------------------------------------
    /// An image of zeroes.
    // ------------------------------------------------------------
    pub fn new(width: u32, height: u32, channels: u32) -> Image {
        let count = width as usize * height as usize * channels as usize;
        Image {
            width,
            height,
            channels,
            data: vec![0.0; count],
        }
    }
}

// ============================================================
/// An image held by the card.
// ============================================================
pub struct Map {
    pub(crate) gpu: Arc<Gpu>,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) channels: u32,
    pub(crate) buffer: Buffer,
}

impl Map {
    // region: Creation

    // ------------------------------------------------------------
    /// Puts an image on the card.
    // ------------------------------------------------------------
    pub fn upload(gpu: &Arc<Gpu>, image: &Image) -> Result<Map, Error> {
        check_shape(image.width, image.height, image.channels, image.data.len())?;
        computing(gpu)?;

        gpu.run("upload", || {
            let usage = BufferUsages::STORAGE | BufferUsages::COPY_SRC;
            let buffer = gpu.upload("map", bytemuck::cast_slice(&image.data), usage)?;
            let Image {
                width,
                height,
                channels,
                ..
            } = *image;
            Ok(Map {
                gpu: gpu.clone(),
                width,
                height,
                channels,
                buffer,
            })
        })
    }

    // ----------------------------------------------------------------------
    /// Puts sRGB bytes on the card and turns them linear there.
    // ----------------------------------------------------------------------
    pub fn from_srgb8(
        gpu: &Arc<Gpu>,
        width: u32,
        height: u32,
        channels: u32,
        bytes: &[u8],
    ) -> Result<Map, Error> {
        check_shape(width, height, channels, bytes.len())?;
        computing(gpu)?;

        gpu.run("from sRGB", || {
            let map = Map::empty(gpu, width, height, channels)?;
            let source = gpu.upload("sRGB bytes", bytes, BufferUsages::STORAGE)?;
            let grid = [width * channels, height];
            over_grid(
                gpu,
                "from sRGB",
                DECODE,
                &[&source, &map.buffer],
                grid,
                4,
                &[channels],
            )?;
            Ok(map)
        })
    }

    // ----------------------------------------------------------------------
    /// A map of these sizes whose values are still to be written.
    // ----------------------------------------------------------------------
    pub(crate) fn empty(
        gpu: &Arc<Gpu>,
        width: u32,
        height: u32,
        channels: u32,
    ) -> Result<Map, Error> {
        let bytes = u64::from(width) * u64::from(height) * u64::from(channels) * 4;
        let usage = BufferUsages::STORAGE | BufferUsages::COPY_SRC | BufferUsages::COPY_DST;
        let buffer = gpu.buffer("map", bytes, usage)?;
        Ok(Map {
            gpu: gpu.clone(),
            width,
            height,
            channels,
            buffer,
        })
    }

    // endregion: Creation

    // region: Size

    // ------------------------------------------------------------
    /// Texels in a row.
    // ------------------------------------------------------------
    pub fn width(&self) -> u32 {
        self.width
    }

    // ------------------------------------------------------------
    /// Rows.
    // ------------------------------------------------------------
    pub fn height(&self) -> u32 {
        self.height
    }

    // ------------------------------------------------------------
    /// Values in a texel.
    // ------------------------------------------------------------
    pub fn channels(&self) -> u32 {
        self.channels
    }

    // ----------------------------------------------------------------------
    /// Fails when `other` differs in size, or when it was put on another
    /// device than this one.
    // ----------------------------------------------------------------------
    pub(crate) fn matches(&self, other: &Map, what: &str) -> Result<(), Error> {
        if !Arc::ptr_eq(&self.gpu, &other.gpu) {
            return Err(Error::Input(format!(
                "{what} was made on another device: upload it again"
            )));
        }

        if (self.width, self.height) != (other.width, other.height) {
            return Err(Error::Input(format!(
                "{what} is {}x{} and has to be {}x{}",
                other.width, other.height, self.width, self.height
            )));
        }

        Ok(())
    }

    // endregion: Size

    // region: Reading

    // ------------------------------------------------------------
    /// The values, read back from the card.
    // ------------------------------------------------------------
    pub fn read(&self) -> Result<Image, Error> {
        self.gpu.run("read", || {
            let data = bytemuck::pod_collect_to_vec(&self.gpu.read(&self.buffer)?);
            Ok(Image {
                width: self.width,
                height: self.height,
                channels: self.channels,
                data,
            })
        })
    }

    // ----------------------------------------------------------------------
    /// The values as sRGB bytes, turned on the card. Values past 0 and 1
    /// are cut off.
    // ----------------------------------------------------------------------
    pub fn to_srgb8(&self) -> Result<Vec<u8>, Error> {
        let count = self.width as usize * self.height as usize * self.channels as usize;
        let words = (count as u32).div_ceil(4);

        self.gpu.run("to sRGB", || {
            let usage = BufferUsages::STORAGE | BufferUsages::COPY_SRC;
            let packed = self.gpu.buffer("sRGB bytes", u64::from(words) * 4, usage)?;
            let grid = [WORDS, words.div_ceil(WORDS)];
            let numbers = [self.channels, count as u32];
            over_grid(
                &self.gpu,
                "to sRGB",
                ENCODE,
                &[&self.buffer, &packed],
                grid,
                16,
                &numbers,
            )?;

            let mut bytes = self.gpu.read(&packed)?;
            bytes.truncate(count);
            Ok(bytes)
        })
    }

    // endregion: Reading
}

fn computing(gpu: &Gpu) -> Result<(), Error> {
    match gpu.info().software {
        true => Err(Error::Gpu(modelique_gpu::Error::NoGraphicsCard)),
        false => Ok(()),
    }
}

fn check_shape(width: u32, height: u32, channels: u32, values: usize) -> Result<(), Error> {
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return Err(Error::Input(format!(
            "an image of {width}x{height}: each side has to be 1 to {MAX_SIDE}"
        )));
    }

    if !(1..=4).contains(&channels) {
        return Err(Error::Input(format!(
            "{channels} channels: an image has 1 to 4"
        )));
    }

    let wanted = u64::from(width) * u64::from(height) * u64::from(channels);
    if values as u64 != wanted {
        return Err(Error::Input(format!(
            "{values} values for {width}x{height}x{channels}, which needs {wanted}"
        )));
    }

    // The shaders count values in 32 bits.
    if wanted > u64::from(u32::MAX) {
        return Err(Error::Input(format!(
            "{width}x{height}x{channels} is too large for one image"
        )));
    }

    Ok(())
}
