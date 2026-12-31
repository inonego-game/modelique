/* BLOCK_HEADER_BEGIN =======================================================================
File    : material.rs
Updated : 2026-12-30

# Description
What a surface is: the two built-in shaders `pbr` and `unlit`, read from a material.toml, and the
pictures it names.

# Notes and constraints
work/material/<name>/material.toml    one material; paths of pictures are taken from work/
A word that is not known is an error. A shader of one's own (.wgsl) is not drawn yet.
========================================================================= BLOCK_HEADER_END */

use toml::{Table, Value};

use modelique_core::srgb::byte_to_linear;

// ============================================================
/// How a surface takes light.
// ============================================================
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Shader {
    /// Metal and roughness, as in glTF.
    #[default]
    Pbr,
    /// The base colour as it is.
    Unlit,
}

// ============================================================
/// What alpha does.
// ============================================================
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Blend {
    /// Nothing.
    #[default]
    Opaque,
    /// Below the cutoff there is no surface.
    Mask,
    /// What is behind shows through.
    Blend,
}

// ============================================================
/// One material.
// ============================================================
#[derive(Clone, PartialEq, Debug)]
pub struct Material {
    // ------------------------------------------------------------
    /// How it takes light.
    // ------------------------------------------------------------
    pub shader: Shader,

    // ------------------------------------------------------------
    /// What its alpha does.
    // ------------------------------------------------------------
    pub blend: Blend,

    // ------------------------------------------------------------
    /// Whether it is seen from behind too.
    // ------------------------------------------------------------
    pub double_sided: bool,

    // ------------------------------------------------------------
    /// The alpha below which there is nothing, for `mask`.
    // ------------------------------------------------------------
    pub alpha_cutoff: f32,

    // ------------------------------------------------------------
    /// Colour and alpha in light, times the picture.
    // ------------------------------------------------------------
    pub base_color: [f32; 4],

    // ------------------------------------------------------------
    /// Times the picture.
    // ------------------------------------------------------------
    pub roughness: f32,

    // ------------------------------------------------------------
    /// Times the picture.
    // ------------------------------------------------------------
    pub metalness: f32,

    // ------------------------------------------------------------
    /// Light it gives off.
    // ------------------------------------------------------------
    pub emissive: [f32; 3],

    // ------------------------------------------------------------
    /// The picture of its colour, in sRGB.
    // ------------------------------------------------------------
    pub base_color_texture: Option<String>,

    // ------------------------------------------------------------
    /// The picture of its normals.
    // ------------------------------------------------------------
    pub normal_texture: Option<String>,

    // ------------------------------------------------------------
    /// Occlusion, roughness and metal in red, green and blue.
    // ------------------------------------------------------------
    pub orm_texture: Option<String>,
}

impl Default for Material {
    fn default() -> Material {
        Material {
            shader: Shader::Pbr,
            blend: Blend::Opaque,
            double_sided: false,
            alpha_cutoff: 0.5,
            base_color: [1.0; 4],
            roughness: 1.0,
            metalness: 1.0,
            emissive: [0.0; 3],
            base_color_texture: None,
            normal_texture: None,
            orm_texture: None,
        }
    }
}

impl Material {
    // region: Reading

    // ------------------------------------------------------------
    /// What is drawn for a face that has no material.
    // ------------------------------------------------------------
    pub fn bare() -> Material {
        let grey = byte_to_linear(170);

        Material {
            base_color: [grey, grey, grey, 1.0],
            roughness: 0.7,
            metalness: 0.0,
            double_sided: true,
            ..Material::default()
        }
    }

    // --------------------------------------------------------------------------------
    /// Reads the text of a material.toml; `name` says which in errors. The
    /// second answer is what was asked for and cannot be drawn yet.
    // --------------------------------------------------------------------------------
    pub fn parse(text: &str, name: &str) -> Result<(Material, Option<String>), String> {
        let table: Table = text.parse().map_err(|e| format!("{name}: {e}"))?;
        let mut out = Material::default();
        let mut missing = None;

        for (key, value) in &table {
            match (key.as_str(), value) {
                ("shader", Value::String(word)) => match word.as_str() {
                    "pbr" => out.shader = Shader::Pbr,
                    "unlit" => out.shader = Shader::Unlit,
                    own if own.ends_with(".wgsl") => {
                        missing = Some(format!(
                            "{name}: shaders of one's own are not drawn yet; drawn as pbr"
                        ));
                    }
                    other => return Err(format!("{name}: shader is pbr or unlit, not '{other}'")),
                },
                ("blend", Value::String(word)) => {
                    out.blend = match word.as_str() {
                        "opaque" => Blend::Opaque,
                        "mask" => Blend::Mask,
                        "blend" => Blend::Blend,
                        other => {
                            return Err(format!(
                                "{name}: blend is opaque, mask or blend, not '{other}'"
                            ));
                        }
                    }
                }
                ("double_sided", Value::Boolean(on)) => out.double_sided = *on,
                ("alpha_cutoff", value) => out.alpha_cutoff = number(value, name, key)?,
                ("textures", Value::Table(textures)) => {
                    for (key, value) in textures {
                        let slot = match key.as_str() {
                            "base_color" => &mut out.base_color_texture,
                            "normal" => &mut out.normal_texture,
                            "orm" => &mut out.orm_texture,
                            other => {
                                return Err(format!(
                                    "{name}: [textures] has base_color, normal and orm, not '{other}'"
                                ));
                            }
                        };
                        let path = value
                            .as_str()
                            .ok_or_else(|| format!("{name}: {key} is a path"))?;
                        *slot = Some(path.to_string());
                    }
                }
                ("values", Value::Table(values)) => {
                    for (key, value) in values {
                        match key.as_str() {
                            "base_color" => out.base_color = colour(value, name, key)?,
                            "roughness" => out.roughness = number(value, name, key)?,
                            "metalness" => out.metalness = number(value, name, key)?,
                            "emissive" => {
                                let [r, g, b, _] = colour(value, name, key)?;
                                out.emissive = [r, g, b];
                            }
                            other => {
                                return Err(format!(
                                    "{name}: [values] has base_color, roughness, metalness and emissive, not \
                                     '{other}'"
                                ));
                            }
                        }
                    }
                }
                _ => {
                    return Err(format!(
                        "{name}: '{key}' is not a word of a material, or has a value of another kind"
                    ));
                }
            }
        }

        Ok((out, missing))
    }

    // endregion: Reading
}

fn number(value: &Value, name: &str, key: &str) -> Result<f32, String> {
    let found = match value {
        Value::Float(x) => Some(*x),
        Value::Integer(x) => Some(*x as f64),
        _ => None,
    };

    found
        .filter(|x| x.is_finite() && *x >= 0.0)
        .map(|x| x as f32)
        .ok_or_else(|| format!("{name}: {key} is a number from 0 up"))
}

// ----------------------------------------------------------------------
/// `#rrggbb` or `#rrggbbaa` in sRGB, as light and straight alpha.
// ----------------------------------------------------------------------
fn colour(value: &Value, name: &str, key: &str) -> Result<[f32; 4], String> {
    let wrong = || format!("{name}: {key} is a colour such as \"#ffffff\"");
    let digits = value
        .as_str()
        .and_then(|text| text.strip_prefix('#'))
        .filter(|digits| [6, 8].contains(&digits.len()))
        .filter(|digits| digits.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(wrong)?;
    let byte = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).map_err(|_| wrong());
    let alpha = if digits.len() == 8 { byte(6)? } else { 255 };

    Ok([
        byte_to_linear(byte(0)?),
        byte_to_linear(byte(2)?),
        byte_to_linear(byte(4)?),
        f32::from(alpha) / 255.0,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_example_is_read() {
        let text = r##"
            shader = "pbr"
            blend = "mask"
            double_sided = true
            alpha_cutoff = 0.25
            [textures]
            base_color = "texture/coat_c.png"
            normal = "texture/coat_n.png"
            orm = "texture/coat_orm.png"
            [values]
            base_color = "#ff0000"
            roughness = 0.5
            metalness = 0
            emissive = "#000000"
        "##;
        let (material, missing) = Material::parse(text, "coat").unwrap();

        assert!(missing.is_none());
        assert_eq!(material.blend, Blend::Mask);
        assert_eq!(material.base_color, [1.0, 0.0, 0.0, 1.0]);
        assert_eq!((material.roughness, material.metalness), (0.5, 0.0));
        assert_eq!(
            material.orm_texture.as_deref(),
            Some("texture/coat_orm.png")
        );
    }

    #[test]
    fn unknown_words_are_refused() {
        for text in [
            "shade = 'pbr'",
            "shader = 'toon'",
            "[values]\ncolor = '#ffffff'",
            "[values]\nbase_color = 'red'",
            "[textures]\nemissive = 'a.png'",
        ] {
            assert!(Material::parse(text, "m").is_err(), "{text}");
        }

        assert!(
            Material::parse("shader = 'own.wgsl'", "m")
                .unwrap()
                .1
                .is_some()
        );
    }
}
