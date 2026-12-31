/* BLOCK_HEADER_BEGIN =======================================================================
File    : lib.rs
Updated : 2026-12-30

# Description
Blur, noise, layering and padding of images on the graphics card, and images in linear colour
going to and from it.

# Notes and constraints
Knows no section and no daemon. All values are linear `f32`; sRGB bytes are converted on the card.
Each operation has a CPU reference in the tests, with the most it may differ written there.
Only a graphics card computes: a software adapter is refused.
========================================================================= BLOCK_HEADER_END */

//! Operations on texture images that more than one section needs.

mod blur;
mod error;
mod kernel;
mod layers;
mod map;
mod noise;
mod pad;

pub use crate::blur::{MAX_SIGMA, blur};
pub use crate::error::Error;
pub use crate::layers::{Content, Layer, composite};
pub use crate::map::{Image, MAX_SIDE, Map};
pub use crate::noise::{MAX_OCTAVES, Noise, noise, noise_at};
pub use crate::pad::{MAX_PADDING, pad};
