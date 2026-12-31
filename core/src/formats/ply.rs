/* BLOCK_HEADER_BEGIN =======================================================================
File    : ply.rs
Updated : 2026-12-31

# Description
Reading .ply files, for models that are only looked at: points, faces, and normals and colours of
the points. The colours of a file are sRGB encoded, whatever their type, and are held as linear.

# Notes and constraints
Text and both binary orders are read. A file has Z up unless told otherwise. No .ply is written.
========================================================================= BLOCK_HEADER_END */

use super::{Options, Reading, z_up};
use crate::mesh::{Attribute, Domain, Mesh, Mix, Values};
use crate::model::{Model, Up};
use crate::srgb::to_linear;

// ================================================================================
/// How one number stands in the data: how many bytes, and whether it is a
/// real or a signed one.
// ================================================================================
#[derive(Clone, Copy)]
struct Kind {
    size: usize,
    real: bool,
    signed: bool,
}

struct Property {
    name: String,

    // ------------------------------------------------------------
    /// The kind of the count, for a list.
    // ------------------------------------------------------------
    list: Option<Kind>,
    kind: Kind,
}

struct Element {
    name: String,
    count: usize,
    properties: Vec<Property>,
}

// ================================================================================
/// The numbers of the data, one after the other, as text or as bytes.
// ================================================================================
enum Data<'a> {
    Text(std::str::SplitAsciiWhitespace<'a>),
    Binary(&'a [u8], bool),
}

impl Data<'_> {
    fn next(&mut self, kind: Kind) -> Option<f64> {
        match self {
            Data::Text(words) => words.next()?.parse().ok().filter(|x: &f64| x.is_finite()),
            Data::Binary(bytes, big) => {
                let (own, rest) = bytes.split_at_checked(kind.size)?;
                *bytes = rest;
                let mut eight = [0; 8];
                eight[..kind.size].copy_from_slice(own);
                if *big {
                    eight[..kind.size].reverse();
                }
                let whole = u64::from_le_bytes(eight);
                let number = match (kind.real, kind.size) {
                    (true, 4) => f64::from(f32::from_bits(whole as u32)),
                    (true, _) => f64::from_bits(whole),
                    (false, size) if kind.signed => {
                        let spare = 64 - size * 8;
                        ((whole << spare) as i64 >> spare) as f64
                    }
                    (false, _) => whole as f64,
                };
                Some(number).filter(|x| x.is_finite())
            }
        }
    }
}

fn kind(name: &str) -> Option<Kind> {
    let (size, real, signed) = match name {
        "char" | "int8" => (1, false, true),
        "uchar" | "uint8" => (1, false, false),
        "short" | "int16" => (2, false, true),
        "ushort" | "uint16" => (2, false, false),
        "int" | "int32" => (4, false, true),
        "uint" | "uint32" => (4, false, false),
        "float" | "float32" => (4, true, true),
        "double" | "float64" => (8, true, true),
        _ => return None,
    };
    Some(Kind { size, real, signed })
}

// ----------------------------------------------------------------------
/// Read the bytes of a file as one part with the given name.
// ----------------------------------------------------------------------
pub fn read(bytes: &[u8], name: &str, options: Options) -> Result<Reading, String> {
    let marker = b"end_header";
    let end = bytes
        .windows(marker.len())
        .position(|w| w == marker)
        .ok_or("it is not a .ply file: the header does not end")?;
    let header = std::str::from_utf8(&bytes[..end]).map_err(|_| "its header is not text")?;
    let mut body = &bytes[end + marker.len()..];
    body = body.strip_prefix(b"\r").unwrap_or(body);
    body = body.strip_prefix(b"\n").unwrap_or(body);

    let mut lines = header.lines().map(str::trim);
    if lines.next() != Some("ply") {
        return Err("it is not a .ply file".into());
    }
    let mut format = None;
    let mut elements: Vec<Element> = Vec::new();
    for line in lines {
        let words: Vec<&str> = line.split_whitespace().collect();
        let odd = || format!("its header has a line that cannot be read: {line}");
        match words[..] {
            ["format", name, _] => format = Some(name),
            ["element", name, count] => elements.push(Element {
                name: name.into(),
                count: count.parse().map_err(|_| odd())?,
                properties: Vec::new(),
            }),
            ["property", "list", count, value, name] => {
                let property = Property {
                    name: name.into(),
                    list: Some(kind(count).ok_or_else(odd)?),
                    kind: kind(value).ok_or_else(odd)?,
                };
                elements
                    .last_mut()
                    .ok_or_else(odd)?
                    .properties
                    .push(property);
            }
            ["property", value, name] => {
                let property = Property {
                    name: name.into(),
                    list: None,
                    kind: kind(value).ok_or_else(odd)?,
                };
                elements
                    .last_mut()
                    .ok_or_else(odd)?
                    .properties
                    .push(property);
            }
            ["comment", ..] | ["obj_info", ..] | [] => {}
            _ => return Err(odd()),
        }
    }

    // What is read of the points goes by their number, so there is one list of them.
    if elements.iter().filter(|e| e.name == "vertex").count() > 1 {
        return Err("its header has more than one element 'vertex'".into());
    }

    let mut data = match format {
        Some("ascii") => Data::Text(
            std::str::from_utf8(body)
                .map_err(|_| "its data is not text")?
                .split_ascii_whitespace(),
        ),
        Some("binary_little_endian") => Data::Binary(body, false),
        Some("binary_big_endian") => Data::Binary(body, true),
        _ => return Err("its header names no format that is read".into()),
    };

    let up = options.up.unwrap_or(Up::Z);
    let turn = |p: [f64; 3]| match up {
        Up::Y => z_up(p),
        Up::Z => p,
    };
    let short = || "it ends before all that its header counts".to_string();
    let (mut co, mut normals, mut colors) = (Vec::new(), Vec::new(), Vec::new());
    let mut faces: Vec<Vec<u32>> = Vec::new();
    let mut notes = Vec::new();
    for element in &elements {
        let at = |name: &str| element.properties.iter().position(|p| p.name == name);
        let vertex = element.name == "vertex";
        let places = [at("x"), at("y"), at("z")];
        if vertex && places.iter().any(Option::is_none) {
            return Err("its vertices have no x, y and z".into());
        }
        let normal = [at("nx"), at("ny"), at("nz")];
        let color = [at("red"), at("green"), at("blue")];
        let alpha = at("alpha");
        let whole = |set: [Option<usize>; 3]| set.iter().all(Option::is_some);
        let taken = |property: &&Property| {
            let name = property.name.as_str();
            match element.name.as_str() {
                "vertex" => {
                    matches!(name, "x" | "y" | "z")
                        || matches!(name, "nx" | "ny" | "nz") && whole(normal)
                        || matches!(name, "red" | "green" | "blue" | "alpha") && whole(color)
                }
                "face" => matches!(name, "vertex_indices" | "vertex_index"),
                _ => false,
            }
        };
        let left: Vec<&str> = element
            .properties
            .iter()
            .filter(|property| !taken(property))
            .map(|property| property.name.as_str())
            .collect();
        if element.count > 0 && !left.is_empty() {
            notes.push(format!(
                "of the element '{}' the values {} are not taken",
                element.name,
                left.join(", ")
            ));
        }
        // Without properties there is nothing to read, and the count could keep this going for ever.
        let rows = match element.properties.is_empty() {
            true => 0,
            false => element.count,
        };
        for _ in 0..rows {
            let mut row = Vec::with_capacity(element.properties.len());
            let mut list = Vec::new();
            for property in &element.properties {
                match property.list {
                    None => row.push(data.next(property.kind).ok_or_else(short)?),
                    Some(count) => {
                        let count = data.next(count).ok_or_else(short)? as usize;
                        let mut items = Vec::new();
                        for _ in 0..count {
                            items.push(data.next(property.kind).ok_or_else(short)?);
                        }
                        if matches!(property.name.as_str(), "vertex_indices" | "vertex_index") {
                            list = items;
                        }
                        row.push(0.0);
                    }
                }
            }

            if vertex {
                let pick = |at: [Option<usize>; 3]| at.map(|at| at.map_or(0.0, |at| row[at]));
                co.push(turn(pick(places)).map(|x| x * options.scale));
                if normal.iter().all(Option::is_some) {
                    normals.push(turn(pick(normal)).map(|x| x as f32));
                }
                if let [Some(r), Some(_), Some(_)] = color {
                    // What stands for full is by the type of each value.
                    let full = |at: usize| match element.properties[at].kind {
                        Kind { real: true, .. } => 1.0,
                        Kind { size, .. } => (1u64 << (size * 8)) as f64 - 1.0,
                    };
                    let [r, g, b] = pick(color).map(|x| to_linear((x / full(r)) as f32));
                    let a = alpha.map_or(1.0, |at| (row[at] / full(at)) as f32);
                    colors.extend([r, g, b, a]);
                }
            } else if element.name == "face" && list.len() >= 3 {
                if list.iter().any(|&x| x < 0.0 || x.fract() != 0.0) {
                    return Err("a face names a point that is not there".into());
                }
                faces.push(list.into_iter().map(|x| x as u32).collect());
            }
        }
    }

    let mut mesh = Mesh::new(co, &faces);
    if !colors.is_empty() {
        mesh.attributes.push(Attribute {
            name: "Color".into(),
            domain: Domain::Point,
            mix: Mix::Linear,
            width: 4,
            values: Values::F32(colors),
        });
    }
    mesh.check()?;
    if !normals.is_empty() {
        let corner = |&p: &u32| normals[p as usize];
        mesh.normal = Some(mesh.corners.iter().map(corner).collect());
    }
    if mesh.faces() == 0 {
        return Err("it has no faces".into());
    }

    let mut model = Model {
        up,
        ..Model::default()
    };
    model.add_part(name, mesh);
    Ok(Reading { model, notes })
}
