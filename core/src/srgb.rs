/* BLOCK_HEADER_BEGIN =======================================================================
File    : srgb.rs
Updated : 2026-12-30

# Description
The way between the numbers of an sRGB picture and amounts of light, from 0 to 1.
========================================================================= BLOCK_HEADER_END */

// ------------------------------------------------------------
/// The amount of light that an sRGB value stands for.
// ------------------------------------------------------------
pub fn to_linear(value: f32) -> f32 {
    if value <= 0.040_45 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

// ------------------------------------------------------------
/// The sRGB value that stands for an amount of light.
// ------------------------------------------------------------
pub fn from_linear(light: f32) -> f32 {
    if light <= 0.003_130_8 {
        light * 12.92
    } else {
        1.055 * light.powf(1.0 / 2.4) - 0.055
    }
}

// ------------------------------------------------------------
/// The amount of light of a number of a picture.
// ------------------------------------------------------------
pub fn byte_to_linear(byte: u8) -> f32 {
    to_linear(f32::from(byte) / 255.0)
}

// ------------------------------------------------------------
/// The nearest number of a picture for an amount of light.
// ------------------------------------------------------------
pub fn linear_to_byte(light: f32) -> u8 {
    (from_linear(light.clamp(0.0, 1.0)) * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_byte_comes_back() {
        assert!((0..=255).all(|byte| linear_to_byte(byte_to_linear(byte)) == byte));
        assert!((byte_to_linear(188) - 0.5).abs() < 0.005);
        assert_eq!((linear_to_byte(-1.0), linear_to_byte(2.0)), (0, 255));
    }
}
