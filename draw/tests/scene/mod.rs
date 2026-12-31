/* BLOCK_HEADER_BEGIN =======================================================================
File    : mod.rs
Updated : 2026-12-31

# Description
A small scene built in code for the tests of `render`: a textured ball, a floor, a see-through
pane, a pane with holes, a concave face, two selections, marks and a reference model.

# Notes and constraints
The front is -y and v of the UVs runs down from the top of a picture, as the folder holds it.
========================================================================= BLOCK_HEADER_END */

use std::f64::consts::{PI, TAU};
use std::fs;
use std::path::Path;

use glam::DVec3;
use serde_json::json;

use modelique_core::folder::Folder;
use modelique_core::image::Picture;
use modelique_core::marks::{MarkFile, Marks, digest};
use modelique_core::mesh::{Mesh, Uv};
use modelique_core::model::Model;
use modelique_core::npz::{self, Array, Data};

use modelique_draw::material::Material;
use modelique_draw::raster::Surface;
use modelique_draw::textures::{self, Texels};

// --------------------------------------------------------------------------------
/// The materials of the scene, in the order of the surfaces after the bare
/// one.
// --------------------------------------------------------------------------------
pub const MATERIALS: [&str; 4] = ["coat", "floor", "glass", "leaf"];

const AROUND: usize = 32;
const RINGS: usize = 16;
const RADIUS: f64 = 0.45;
const MIDDLE: f64 = 0.65;
const PICTURE: u32 = 256;

// ------------------------------------------------------------
/// A ball of quads with triangles at its poles.
// ------------------------------------------------------------
fn ball(around: usize, rings: usize, radius: f64) -> Mesh {
    let mut co = vec![[0.0, 0.0, MIDDLE - radius]];
    for i in 1..rings {
        for j in 0..around {
            let (up, turn) = (PI * i as f64 / rings as f64, TAU * j as f64 / around as f64);
            let (s, c) = up.sin_cos();
            co.push([
                radius * s * turn.cos(),
                radius * s * turn.sin(),
                MIDDLE - radius * c,
            ]);
        }
    }

    co.push([0.0, 0.0, MIDDLE + radius]);

    let at = |i: usize, j: usize| match i {
        0 => 0,
        i if i == rings => (co.len() - 1) as u32,
        i => (1 + (i - 1) * around + j % around) as u32,
    };
    let mut faces = Vec::new();
    let mut uvs = Vec::new();
    for i in 0..rings {
        for j in 0..around {
            let uv = |i: usize, j: f64| {
                let u = (j / around as f64) as f32;
                [u, 1.0 - i as f32 / rings as f32]
            };
            let (left, right) = (j as f64, j as f64 + 1.0);
            let corners = if i == 0 {
                vec![
                    (at(0, 0), uv(0, left + 0.5)),
                    (at(1, j + 1), uv(1, right)),
                    (at(1, j), uv(1, left)),
                ]
            } else if i == rings - 1 {
                vec![
                    (at(i, j), uv(i, left)),
                    (at(i, j + 1), uv(i, right)),
                    (at(rings, 0), uv(rings, left + 0.5)),
                ]
            } else {
                vec![
                    (at(i, j), uv(i, left)),
                    (at(i, j + 1), uv(i, right)),
                    (at(i + 1, j + 1), uv(i + 1, right)),
                    (at(i + 1, j), uv(i + 1, left)),
                ]
            };
            faces.push(corners.iter().map(|c| c.0).collect::<Vec<u32>>());
            uvs.extend(corners.iter().map(|c| c.1));
        }
    }

    let mut mesh = Mesh::new(co, &faces);
    mesh.smooth.fill(true);
    mesh.uvs = vec![Uv {
        name: "uv".to_string(),
        at: uvs,
    }];
    mesh
}

// ------------------------------------------------------------
/// An upright pane seen from the front.
// ------------------------------------------------------------
fn pane(x: [f64; 2], y: f64, z: [f64; 2]) -> Mesh {
    let co = vec![
        [x[0], y, z[0]],
        [x[1], y, z[0]],
        [x[1], y, z[1]],
        [x[0], y, z[1]],
    ];
    let mut mesh = Mesh::new(co, &[vec![0, 1, 2, 3]]);
    mesh.uvs = vec![Uv {
        name: "uv".to_string(),
        at: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
    }];
    mesh
}

fn model() -> Model {
    let mut model = Model::default();
    let mut add = |name: &str, mesh: Mesh, material: &[&str]| {
        let id = model.add_part(name, mesh);
        let part = model.part_mut(id).expect("just added");
        part.materials = material.iter().map(|m| m.to_string()).collect();
    };

    add("body", ball(AROUND, RINGS, RADIUS), &["coat"]);
    let floor = vec![
        [-1.0, -1.0, 0.0],
        [1.0, -1.0, 0.0],
        [1.0, 1.0, 0.0],
        [-1.0, 1.0, 0.0],
    ];
    add("floor", Mesh::new(floor, &[vec![0, 1, 2, 3]]), &["floor"]);
    add("glass", pane([0.1, 0.75], -0.7, [0.15, 0.85]), &["glass"]);
    add("leaf", pane([-0.95, -0.35], -0.5, [0.1, 0.7]), &["leaf"]);
    // An L standing at the right, its inner corner first.
    let notch = [
        (0.75, 0.3),
        (0.75, 0.75),
        (0.55, 0.75),
        (0.55, 0.05),
        (1.0, 0.05),
        (1.0, 0.3),
    ];
    let co = notch.iter().map(|&(x, z)| [x, 0.3, z]).collect();
    add("notch", Mesh::new(co, &[vec![0, 1, 2, 3, 4, 5]]), &[]);

    model
}

// ------------------------------------------------------------
/// Where a point of the ball is, by its number.
// ------------------------------------------------------------
pub fn body_point(number: usize) -> [f64; 3] {
    ball(AROUND, RINGS, RADIUS).co[number]
}

fn image(channels: u8, pixel: impl Fn(u32, u32) -> Vec<u8>) -> Vec<u8> {
    let pixels = (0..PICTURE * PICTURE)
        .flat_map(|i| pixel(i % PICTURE, i / PICTURE))
        .collect();
    let picture = Picture {
        width: PICTURE,
        height: PICTURE,
        channels,
        pixels,
    };
    picture.png().expect("a PNG")
}

fn pictures() -> Vec<(&'static str, Vec<u8>)> {
    // Orange and cream squares, a dark bar near the top of the picture.
    let colour = image(3, |x, y| {
        if (20..36).contains(&y) {
            vec![40, 40, 90]
        } else if (x / 32 + y / 32) % 2 == 0 {
            vec![215, 110, 50]
        } else {
            vec![230, 215, 180]
        }
    });
    // Round bumps: up in the picture is +Y of the normal.
    let normal = image(3, |x, y| {
        let (dx, dy) = ((x % 32) as f64 - 16.0, (y % 32) as f64 - 16.0);
        let far = dx.hypot(dy);
        let (mut nx, mut ny) = (0.0, 0.0);
        if far < 11.0 {
            (nx, ny) = (dx / 14.0, -dy / 14.0);
        }

        let n = DVec3::new(nx, ny, (1.0 - nx * nx - ny * ny).max(0.0).sqrt());
        [n.x, n.y, n.z]
            .map(|v| ((v * 0.5 + 0.5) * 255.0).round() as u8)
            .to_vec()
    });
    // Rough above, smooth below, a metal band between.
    let orm = image(3, |_, y| {
        let metal = if (150..190).contains(&y) { 255 } else { 0 };
        vec![255, if y < 128 { 220 } else { 70 }, metal]
    });
    let leaf = image(4, |x, y| {
        let (dx, dy) = ((x % 64) as f64 - 32.0, (y % 64) as f64 - 32.0);
        vec![60, 160, 70, if dx.hypot(dy) < 20.0 { 0 } else { 255 }]
    });

    vec![
        ("texture/coat_c.png", colour),
        ("texture/coat_n.png", normal),
        ("texture/coat_orm.png", orm),
        ("texture/leaf_c.png", leaf),
    ]
}

fn materials() -> [(&'static str, &'static str); 4] {
    [
        (
            "coat",
            "[textures]\nbase_color = \"texture/coat_c.png\"\nnormal = \"texture/coat_n.png\"\n\
             orm = \"texture/coat_orm.png\"\n",
        ),
        (
            "floor",
            "double_sided = true\n[values]\nbase_color = \"#8a8f98\"\nroughness = 0.9\nmetalness = 0\n",
        ),
        (
            "glass",
            "blend = \"blend\"\ndouble_sided = true\n[values]\nbase_color = \"#4aa3ff60\"\nroughness = 0.15\nmetalness = 0\n",
        ),
        (
            "leaf",
            "blend = \"mask\"\ndouble_sided = true\n[textures]\nbase_color = \"texture/leaf_c.png\"\n\
             [values]\nmetalness = 0\nroughness = 0.8\n",
        ),
    ]
}

// ------------------------------------------------------------
/// The scene without a folder.
// ------------------------------------------------------------
pub fn in_memory() -> (Model, Vec<Texels>, Vec<Surface>) {
    let files = pictures();
    let mut surfaces = vec![Surface {
        material: Material::bare(),
        textures: [None; 3],
    }];
    let mut opened = Vec::new();

    for (name, text) in materials() {
        let (material, _) = Material::parse(text, name).expect("a material");
        let wanted = [
            (&material.base_color_texture, true),
            (&material.orm_texture, false),
            (&material.normal_texture, false),
        ];
        let textures = wanted.map(|(file, srgb)| {
            let file = file.as_deref()?;
            let bytes = &files.iter().find(|f| f.0 == file).expect("there").1;
            opened.push((bytes.clone(), srgb, file.to_string()));
            Some(opened.len() - 1)
        });
        surfaces.push(Surface { material, textures });
    }

    (
        model(),
        textures::open(&opened).expect("pictures"),
        surfaces,
    )
}

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().expect("a folder")).expect("make");
    fs::write(path, bytes).expect("write");
}

// ------------------------------------------------------------
/// Makes the work folder of the scene.
// ------------------------------------------------------------
pub fn build(root: &Path) {
    let model = model();
    Folder::create(root, &model, &[], &mut |_| {}).expect("a folder");
    let work = root.join("work");

    for (path, bytes) in pictures() {
        write(&work.join(path), &bytes);
    }

    for (name, text) in materials() {
        write(
            &work.join("material").join(name).join("material.toml"),
            text.as_bytes(),
        );
    }

    // The cap of the ball, rimmed at its lowest ring, and a locked band.
    let ring = |i: usize| (0..AROUND).map(move |j| 1 + (i - 1) * AROUND + j);
    let faces = |rings: std::ops::Range<usize>| {
        (rings.start * AROUND..rings.end * AROUND).collect::<Vec<_>>()
    };
    let select = json!({"regions": {
        "top": {"part": "body", "faces": faces(11..RINGS), "rim": ring(11).collect::<Vec<_>>(), "closed": true},
        "band": {"part": "body", "faces": faces(3..5), "rim": ring(3).collect::<Vec<_>>(), "closed": true,
                 "locked": true},
    }});
    write(&work.join("select.json"), select.to_string().as_bytes());

    // Marks on the front of the ball.
    let body = &model.part_named("body").expect("body").mesh;
    let front = AROUND * 3 / 4;
    let number = |i: usize| (1 + (i - 1) * AROUND + front) as u32;
    let place = |i: usize, side: usize| DVec3::from_array(body.co[number(i) as usize + side]);
    let marks = Marks {
        edges: (3..10)
            .map(|i| (number(i), number(i + 1), [230, 30, 30]))
            .collect(),
        dots: vec![(number(12), [30, 200, 60]), (number(8) - 4, [30, 200, 60])],
        places: vec![
            (place(8, 3), "HOLE: A".to_string(), [255, 220, 0]),
            (place(5, 0) - DVec3::X * 0.1, "7".to_string(), [255, 0, 255]),
        ],
        lines: vec![((0..8).map(|k| place(6, k)).collect(), [30, 200, 60])],
        specks: (0..20)
            .map(|k| (place(10, 0) + DVec3::X * 0.01 * k as f64, [0, 255, 255]))
            .collect(),
    };
    let file = MarkFile {
        legend: "red: open border | green: doubled points".to_string(),
        states: vec![("body".to_string(), digest(&body.co), marks)],
    };
    write(&work.join("marks/check.json"), file.text().as_bytes());

    // A rougher, larger ball as the reference.
    let source = ball(12, 6, RADIUS + 0.07);
    let flat = |data: Data, shape: &[usize]| Array {
        shape: shape.to_vec(),
        data,
    };
    let arrays = vec![
        (
            "co".to_string(),
            flat(
                Data::F64(source.co.as_flattened().to_vec()),
                &[source.co.len(), 3],
            ),
        ),
        (
            "corners".to_string(),
            flat(Data::U32(source.corners.clone()), &[source.corners.len()]),
        ),
        (
            "ends".to_string(),
            flat(Data::U32(source.ends.clone()), &[source.ends.len()]),
        ),
    ];
    write(
        &work.join("source/geometry.npz"),
        &npz::write(&arrays).expect("an archive"),
    );
}

// --------------------------------------------------------------------------------
/// A model of the size of a detailed character: four balls of 65 thousand
/// triangles each, side by side, with eleven pictures of 2048 pixels.
// --------------------------------------------------------------------------------
pub fn build_big(root: &Path) {
    const SIDE: u32 = 2048;
    let mut model = Model::default();
    let names = ["skin", "hair", "coat", "boots"];
    for (at, name) in names.iter().enumerate() {
        let id = model.add_part(name, ball(256, 128, RADIUS));
        let part = model.part_mut(id).expect("just added");
        part.materials = vec![name.to_string()];
        part.place.translation = [(at % 2) as f64 - 0.5, 0.0, (at / 2) as f64];
    }

    Folder::create(root, &model, &[], &mut |_| {}).expect("a folder");
    let work = root.join("work");

    // Broad shapes with a little grain, as painted pictures have.
    let picture = |seed: u32| {
        let pixels = (0..SIDE * SIDE)
            .flat_map(|i| {
                let (x, y) = (i % SIDE, i / SIDE);
                // A grain without a pattern, so that the files are as heavy to read
                // as painted ones.
                let mut hash = i.wrapping_add(seed.wrapping_mul(0x9e37_79b9));
                hash ^= hash >> 16;
                hash = hash.wrapping_mul(0x85eb_ca6b);
                hash ^= hash >> 13;
                hash = hash.wrapping_mul(0xc2b2_ae35);
                hash ^= hash >> 16;
                let grain = |shift: u32| (hash >> shift & 7) as u8;
                [
                    ((x * (seed + 2) / 16) % 200) as u8 + grain(0),
                    ((y * (seed + 3) / 16) % 180) as u8 + grain(3),
                    (((x + y) / 24) % 160) as u8 + grain(6),
                ]
            })
            .collect();
        let picture = Picture {
            width: SIDE,
            height: SIDE,
            channels: 3,
            pixels,
        };
        picture.png().expect("a PNG")
    };
    let mut seed = 0;
    for (at, name) in names.iter().enumerate() {
        // Three pictures for each, two for the last: eleven.
        let slots: &[&str] = if at == 3 {
            &["base_color", "orm"]
        } else {
            &["base_color", "normal", "orm"]
        };
        let mut text = "[textures]\n".to_string();
        for slot in slots {
            let file = format!("texture/{name}_{slot}.png");
            write(&work.join(&file), &picture(seed));
            text += &format!("{slot} = \"{file}\"\n");
            seed += 1;
        }

        write(
            &work.join("material").join(name).join("material.toml"),
            text.as_bytes(),
        );
    }
}
