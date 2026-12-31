/* BLOCK_HEADER_BEGIN =======================================================================
File    : mod.rs
Updated : 2026-12-31

# Description
A small model, a way to cut an edge of it, and folders to try things in.
========================================================================= BLOCK_HEADER_END */

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use modelique_core::carry::{Change, Origin, Shares};
use modelique_core::folder::Folder;
use modelique_core::mesh::{Attribute, Domain, Mesh, Mix, Shape, Uv, Values, Weights};
use modelique_core::model::Model;

// ------------------------------------------------------------
/// An empty folder of the given name for one test.
// ------------------------------------------------------------
pub fn scratch(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    if folder.exists() {
        fs::remove_dir_all(&folder).unwrap();
    }
    fs::create_dir_all(&folder).unwrap();
    folder
}

// ------------------------------------------------------------
/// Two quads side by side with a value of every kind.
// ------------------------------------------------------------
pub fn grid() -> Mesh {
    let co: Vec<[f64; 3]> = (0..6)
        .map(|i| [f64::from(i % 3), f64::from(i / 3), 0.1 * f64::from(i)])
        .collect();
    let mut mesh = Mesh::new(co, &[vec![0, 1, 4, 3], vec![1, 2, 5, 4]]);
    let place = |point: &u32| [(point % 3) as f32 / 2.0, (point / 3) as f32];
    mesh.uvs.push(Uv {
        name: "UVMap".into(),
        at: mesh.corners.iter().map(place).collect(),
    });
    mesh.normal = Some(vec![[0.0, 0.0, 1.0]; 8]);
    mesh.edges = vec![[0, 1], [1, 4], [4, 3], [3, 0], [1, 2], [2, 5], [5, 4]];
    mesh.slot = vec![0, 1];
    mesh.smooth = vec![true, false];
    mesh.attributes = vec![
        Attribute {
            name: "seam".into(),
            domain: Domain::Edge,
            mix: Mix::Nearest,
            width: 1,
            values: Values::Bool(vec![false, true, false, false, false, false, false]),
        },
        Attribute {
            name: "color".into(),
            domain: Domain::Corner,
            mix: Mix::Linear,
            width: 4,
            values: Values::U8((0..32).map(|i| i * 8).collect()),
        },
        Attribute {
            name: "crease".into(),
            domain: Domain::Point,
            mix: Mix::Linear,
            width: 1,
            values: Values::F32((0..6).map(|i| i as f32).collect()),
        },
        Attribute {
            name: "kind".into(),
            domain: Domain::Face,
            mix: Mix::Nearest,
            width: 1,
            values: Values::U32(vec![7, 9]),
        },
    ];
    mesh.weights = Some(Weights {
        groups: vec!["hip".into(), "knee".into(), "toe".into()],
        width: 2,
        joints: vec![0, -1, 0, -1, 0, 1, 0, 1, 1, 2, 2, -1],
        weights: vec![1.0, 0.0, 1.0, 0.0, 0.5, 0.5, 0.5, 0.5, 0.25, 0.75, 1.0, 0.0],
    });
    mesh.shapes = vec![Shape {
        name: "smile".into(),
        value: 0.25,
        at: vec![1, 4],
        delta: vec![[0.0, 0.0, 1.0], [0.0, 0.0, 3.0]],
    }];
    mesh
}

// ----------------------------------------------------------------------
/// A model of one part with the grid, as if read from a file.
// ----------------------------------------------------------------------
pub fn model(name: &str) -> Model {
    let mut model = Model::default();
    let id = model.add_part(name, grid());
    let part = model.part_mut(id).unwrap();
    part.materials = vec!["cloth".into(), "metal".into()];
    part.origin = Some(Origin::identity(&part.mesh));
    model
}

// ------------------------------------------------------------
/// A work folder with that model.
// ------------------------------------------------------------
pub fn work(root: &Path, name: &str) -> Folder {
    Folder::create(
        root,
        &model(name),
        &[("import/source.txt", b"the file it came from")],
        &mut |_| {},
    )
    .unwrap()
}

// ------------------------------------------------------------
/// Cut the first edge of the first face in the middle.
// ------------------------------------------------------------
pub fn cut(mesh: &Mesh) -> Change {
    let (a, b) = (mesh.face(0)[0], mesh.face(0)[1]);
    let new = mesh.co.len() as u32;
    let mut change = Change::none(mesh);
    let (from, to) = (mesh.co[a as usize], mesh.co[b as usize]);
    change.co.push([0, 1, 2].map(|i| (from[i] + to[i]) / 2.0));
    change.keeps_points.push(None);
    change.origin.points.push(vec![(a, 0.5), (b, 0.5)]);

    change.origin.corners.clear();
    for face in 0..mesh.faces() {
        let span = mesh.span(face);
        let mut points = Vec::new();
        let mut shares: Vec<Shares> = Vec::new();
        for corner in span.clone() {
            let next = if corner + 1 < span.end {
                corner + 1
            } else {
                span.start
            };
            let (here, there) = (mesh.corners[corner], mesh.corners[next]);
            points.push(here);
            shares.push(vec![(corner as u32, 1.0)]);
            if (here, there) == (a, b) || (here, there) == (b, a) {
                points.push(new);
                shares.push(vec![(corner as u32, 0.5), (next as u32, 0.5)]);
            }
        }
        change.faces[face] = points;
        change.origin.corners.extend(shares);
    }
    change
}

// ----------------------------------------------------------------------
/// Every file below a folder with its bytes, without the lock files.
// ----------------------------------------------------------------------
pub fn files(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, folder: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else if path.extension().is_none_or(|extension| extension != "lock") {
                let name = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(name, fs::read(&path).unwrap());
            }
        }
    }

    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}
