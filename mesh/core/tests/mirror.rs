/* BLOCK_HEADER_BEGIN =======================================================================
File    : mirror.rs
Updated : 2026-12-31

# Description
`mesh mirror` on an opened file: what the work folder leaves in the file is mirrored too.

# Notes and constraints
NONE
========================================================================= BLOCK_HEADER_END */

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use modelique_core::command::Section;
use modelique_core::commands::SHARED;
use modelique_core::folder::Folder;
use modelique_core::formats::glb::Glb;
use modelique_core::formats::{Options, glb_write};
use modelique_core::mesh::{Mesh, Shape, Uv, Weights};
use modelique_core::model::Model;
use modelique_core::run::{Context, run};
use modelique_mesh::edit::Editing;
use modelique_mesh::working::Choice;

fn ran(cwd: &Path, line: &str) {
    let mesh = Section {
        name: "mesh",
        about: "",
        commands: modelique_mesh::COMMANDS,
    };
    let words: Vec<String> = line.split_whitespace().map(String::from).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut context = Context::new(cwd.to_path_buf(), BTreeMap::new(), &mut out, &mut err);
    let code = run(&[SHARED, mesh], &words, &mut context);
    assert_eq!(code, 0, "{line}: {}", String::from_utf8_lossy(&err));
}

// A quarter of a tilted sheet: a face on the side of +x and +y of both planes, with a UV, normals,
// a shape key and weights in the left group.
fn quarter() -> Model {
    let co = vec![
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 1.0],
        [1.0, 1.0, 1.0],
        [0.0, 1.0, 0.0],
    ];
    let mut mesh = Mesh::new(co, &[vec![0, 1, 2, 3]]);
    mesh.uvs = vec![Uv {
        name: "map".into(),
        at: vec![[0.1, 0.2], [0.4, 0.2], [0.4, 0.6], [0.1, 0.6]],
    }];
    let lean = std::f32::consts::FRAC_1_SQRT_2;
    mesh.normal = Some(vec![[-lean, 0.0, lean]; 4]);
    mesh.shapes = vec![Shape {
        name: "wide".into(),
        value: 0.0,
        at: vec![2],
        delta: vec![[0.5, 0.25, 0.0]],
    }];
    mesh.weights = Some(Weights {
        groups: vec!["arm.L".into(), "arm.R".into()],
        width: 1,
        joints: vec![0; 4],
        weights: vec![1.0; 4],
    });
    let mut model = Model::default();
    model.add_part("sheet", mesh);
    model
}

fn near(a: &[f64], b: &[f64]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4)
}

// What the saved file holds at a place: the group of the point, what the shape adds to it, and the
// normals of its corners.
fn at(mesh: &Mesh, place: [f64; 3]) -> (String, [f64; 3], Vec<[f64; 3]>) {
    let v = mesh
        .co
        .iter()
        .position(|p| near(p, &place))
        .unwrap_or_else(|| panic!("no point at {place:?} in {:?}", mesh.co));
    let weights = mesh.weights.as_ref().expect("weights");
    let row = v * weights.width..(v + 1) * weights.width;
    let group = row
        .filter(|&i| weights.joints[i] >= 0 && weights.weights[i] > 0.5)
        .map(|i| weights.groups[weights.joints[i] as usize].clone())
        .collect();
    let shape = &mesh.shapes[0];
    let delta = shape
        .at
        .iter()
        .position(|&of| of as usize == v)
        .map_or([0.0; 3], |i| shape.delta[i].map(f64::from));
    let normals = mesh.normal.as_ref().expect("normals");
    let normals = mesh
        .corners
        .iter()
        .zip(normals)
        .filter(|(corner, _)| **corner as usize == v)
        .map(|(_, normal)| normal.map(f64::from))
        .collect();
    (group, delta, normals)
}

#[test]
fn an_opened_file_is_mirrored_with_all_that_it_holds() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("mirror_opened");
    if root.exists() {
        fs::remove_dir_all(&root).unwrap();
    }
    fs::create_dir_all(&root).unwrap();
    let (bytes, _) = glb_write::export(&quarter()).unwrap();
    fs::write(root.join("half.glb"), bytes).unwrap();

    ran(&root, "open half.glb --into w");
    ran(&root, "mesh mirror --work w --state 1");
    ran(&root, "mesh mirror --axis y --work w --state 2");
    ran(&root, "save --work w --out whole.glb");

    let bytes = fs::read(root.join("whole.glb")).unwrap();
    let options = Options {
        scale: 1.0,
        up: None,
    };
    let (_, reading) = Glb::read(&bytes, options, None).unwrap();
    let mesh = &reading.model.parts[0].mesh;
    // glTF holds triangles.
    assert_eq!(mesh.faces(), 8);
    let lean = std::f64::consts::FRAC_1_SQRT_2;
    for x in [1.0, -1.0] {
        for y in [1.0, -1.0] {
            let (group, delta, normals) = at(mesh, [x, y, 1.0]);
            // Each mirroring takes the weights to the group of the other side.
            let group_there = if x * y > 0.0 { "arm.L" } else { "arm.R" };
            assert_eq!(group, group_there, "at {x} {y}");
            assert!(
                near(&delta, &[0.5 * x, 0.25 * y, 0.0]),
                "at {x} {y}: {delta:?}"
            );
            for normal in normals {
                assert!(
                    near(&normal, &[-lean * x, 0.0, lean]),
                    "at {x} {y}: {normal:?}"
                );
            }
        }
    }

    // Where the surface runs across a plane, both sides have the one normal between them.
    for place in [[0.0, 1.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 0.0]] {
        for normal in at(mesh, place).2 {
            assert!(near(&normal, &[0.0, 0.0, 1.0]), "at {place:?}: {normal:?}");
        }
    }

    // A later move of the points turns the normals that the part holds.
    let folder = Folder::open(&root.join("w")).unwrap();
    let state = folder.read(|view| Ok(view.state())).unwrap();
    let mut edit = Editing::open(&folder, state, &Choice::default(), &mut |_| {}).unwrap();
    let turned: Vec<_> = edit.co.iter().map(|&[x, y, z]| [x, -z, y]).collect();
    edit.change(turned).unwrap();
    edit.commit("turn", &mut |_| {}).unwrap();
    let model = folder.read(|view| view.load_model()).unwrap()().unwrap();
    let normals = model.parts[0].mesh.normal.as_ref().unwrap();
    assert!(
        normals.iter().all(|n| n[2].abs() < 1e-4 && n[1] < -0.7),
        "{normals:?}"
    );
}
