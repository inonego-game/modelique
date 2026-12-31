/* BLOCK_HEADER_BEGIN =======================================================================
File    : gltf.rs
Updated : 2026-12-31

# Description
Reading .glb: what is right in a file is found, and what is wrong in one is an error, never a panic.
And the numbers that a written one gets: colours, normals and the cuts of faces.
========================================================================= BLOCK_HEADER_END */

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use common::scratch;
use modelique_core::commands::SHARED;
use modelique_core::folder::Folder;
use modelique_core::formats::glb::Glb;
use modelique_core::formats::glb_write;
use modelique_core::formats::{Options, in_world, measured_triangles, obj, ply, triangles};
use modelique_core::mesh::{Attribute, Domain, Mesh, Mix, Values};
use modelique_core::model::{Model, Up};
use modelique_core::run::{Context, run};
use modelique_core::srgb::byte_to_linear;
use serde_json::{Value, json};

const OPTIONS: Options = Options {
    scale: 1.0,
    up: None,
};

// ------------------------------------------------------------
/// A .glb of the description and the data.
// ------------------------------------------------------------
fn glb(description: &Value, data: &[u8]) -> Vec<u8> {
    let mut text = serde_json::to_vec(description).unwrap();
    text.resize(text.len().next_multiple_of(4), b' ');
    let mut data = data.to_vec();
    data.resize(data.len().next_multiple_of(4), 0);

    let mut out = b"glTF".to_vec();
    let total = 12 + 8 + text.len() + 8 + data.len();
    for number in [2, total as u32] {
        out.extend(number.to_le_bytes());
    }
    for (name, bytes) in [(b"JSON", &text), (b"BIN\0", &data)] {
        out.extend((bytes.len() as u32).to_le_bytes());
        out.extend(name);
        out.extend(bytes);
    }
    out
}

// --------------------------------------------------------------------------------
/// A skinned quad that two nodes share, with a value of every kind that is
/// read, one of them sparse and one of them interleaved.
// --------------------------------------------------------------------------------
fn sample() -> (Value, Vec<u8>) {
    let mut data = Vec::new();
    let mut views = Vec::new();
    let mut view = |data: &mut Vec<u8>, bytes: Vec<u8>, stride: Option<usize>| {
        data.resize(data.len().next_multiple_of(4), 0);
        let mut view = json!({"buffer": 0, "byteOffset": data.len(), "byteLength": bytes.len()});
        if let Some(stride) = stride {
            view["byteStride"] = json!(stride);
        }
        data.extend(bytes);
        views.push(view);
    };
    let floats = |numbers: &[f32]| numbers.iter().flat_map(|x| x.to_le_bytes()).collect();
    let shorts = |numbers: &[u16]| numbers.iter().flat_map(|x| x.to_le_bytes()).collect();

    // 0: places and normals, one after the other for each vertex.
    let places = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0f32],
    ];
    let interleaved: Vec<f32> = places
        .iter()
        .flat_map(|p| [p[0], p[1], p[2], 0.0, 0.0, 1.0])
        .collect();
    view(&mut data, floats(&interleaved), Some(24));
    // 1: UVs. 2: colours. 3: joints. 4: weights.
    view(
        &mut data,
        floats(&[0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0]),
        None,
    );
    view(&mut data, vec![255; 16], None);
    view(&mut data, [0, 1, 0, 0].repeat(4), None);
    view(&mut data, floats(&[0.5, 0.5, 0.0, 0.0].repeat(4)), None);
    // 5: triangles. 6 and 7: which vertices a shape key moves, and how.
    view(&mut data, shorts(&[0, 1, 2, 0, 2, 3]), None);
    view(&mut data, shorts(&[1, 3]), None);
    view(&mut data, floats(&[0.0, 0.0, 0.5, 0.0, 0.0, 0.25]), None);
    // 8: where the joints were bound. 9: ids of the points.
    let identity = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0f32,
    ];
    view(&mut data, floats(&identity.repeat(2)), None);
    view(
        &mut data,
        [7u32, 8, 9, 10]
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect(),
        None,
    );

    let table = |view: usize, offset: usize, kind: u32, shape: &str, count: usize| json!({"bufferView": view, "byteOffset": offset, "componentType": kind, "type": shape, "count": count});
    let mut colors = table(2, 0, 5121, "VEC4", 4);
    colors["normalized"] = json!(true);
    let accessors = json!([
        table(0, 0, 5126, "VEC3", 4),
        table(0, 12, 5126, "VEC3", 4),
        table(1, 0, 5126, "VEC2", 4),
        colors,
        table(3, 0, 5121, "VEC4", 4),
        table(4, 0, 5126, "VEC4", 4),
        table(5, 0, 5123, "SCALAR", 6),
        {"componentType": 5126, "type": "VEC3", "count": 4, "sparse": {
            "count": 2,
            "indices": {"bufferView": 6, "byteOffset": 0, "componentType": 5123},
            "values": {"bufferView": 7, "byteOffset": 0},
        }},
        table(8, 0, 5126, "MAT4", 2),
        table(9, 0, 5125, "SCALAR", 4),
    ]);
    let description = json!({
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": [0, 1, 2]}],
        "nodes": [
            {"name": "one", "mesh": 0, "skin": 0},
            {"name": "two", "mesh": 0, "translation": [2.0, 0.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]},
            {"name": "hip", "children": [3]},
            {"name": "knee", "translation": [0.0, 1.0, 0.0]},
        ],
        "meshes": [{"name": "quad", "extras": {"targetNames": ["puff"]}, "primitives": [{
            "mode": 4,
            "material": 0,
            "indices": 6,
            "attributes": {"POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2, "COLOR_0": 3, "JOINTS_0": 4, "WEIGHTS_0": 5, "_POINT_ID": 9},
            "targets": [{"POSITION": 7}],
        }]}],
        "materials": [{"name": "denim"}],
        "skins": [{"joints": [2, 3], "inverseBindMatrices": 8}],
        "accessors": accessors,
        "bufferViews": views,
        "buffers": [{"byteLength": data.len()}],
    });
    (description, data)
}

fn read(bytes: &[u8]) -> Result<usize, String> {
    Glb::read(bytes, OPTIONS, None).map(|(_, reading)| reading.model.parts.len())
}

#[test]
fn a_file_is_read_with_all_that_it_holds() {
    let (description, data) = sample();
    let (_, reading) = Glb::read(&glb(&description, &data), OPTIONS, None).unwrap();
    let parts = &reading.model.parts;
    let names: Vec<&str> = parts.iter().map(|part| part.name.as_str()).collect();
    assert_eq!(names, ["one", "two"]);

    let mesh = &parts[1].mesh;
    assert_eq!((mesh.co.len(), mesh.faces()), (4, 2));
    assert_eq!(mesh.point_id, [7, 8, 9, 10]);
    assert_eq!(mesh.uvs[0].at[0], [0.0, 1.0]);
    assert_eq!(parts[1].materials, ["denim"]);
    assert_eq!(mesh.shapes[0].name, "puff");
    assert_eq!(mesh.shapes[0].at, [1, 3]);
    assert_eq!(mesh.normal.as_ref().unwrap()[0], [0.0, -1.0, 0.0]);
    let weights = parts[0].mesh.weights.as_ref().unwrap();
    assert_eq!(weights.groups, ["hip", "knee"]);
    assert_eq!(
        in_world(&reading.model, &parts[1], mesh.co[0]),
        [2.0, 0.0, 0.0]
    );
}

// ------------------------------------------------------------
/// Every place in a description, as a pointer to it.
// ------------------------------------------------------------
fn places(value: &Value, at: String, out: &mut Vec<String>) {
    let below: Vec<(String, &Value)> = match value {
        Value::Object(map) => map
            .iter()
            .map(|(key, value)| (key.clone(), value))
            .collect(),
        Value::Array(list) => (0..)
            .zip(list)
            .map(|(at, v): (usize, _)| (at.to_string(), v))
            .collect(),
        _ => Vec::new(),
    };
    for (key, value) in below {
        let at = format!("{at}/{key}");
        out.push(at.clone());
        places(value, at, out);
    }
}

#[test]
fn nothing_wrong_in_a_file_makes_the_reader_panic() {
    let (description, data) = sample();
    let mut found = Vec::new();
    places(&description, String::new(), &mut found);
    let wrong = [
        json!(0),
        json!(1),
        json!(2),
        json!(3),
        json!(9),
        json!(10),
        json!(63),
        json!(255),
        json!(65536),
        json!(4294967295u64),
        json!(9223372036854775807u64),
        json!(18446744073709551615u64),
        json!(-1),
        json!(1.5),
        json!(5120),
        json!(5122),
        json!(5125),
        json!(5126),
        json!("x"),
        json!("SCALAR"),
        json!("VEC2"),
        json!("MAT4"),
        json!([]),
        json!([0]),
        json!([0, 0]),
        json!({}),
        json!(null),
    ];
    let mut panicked = Vec::new();
    let mut tried = 0;
    let mut try_one = |changed: &Value, data: &[u8], what: String| {
        tried += 1;
        let bytes = glb(changed, data);
        if catch_unwind(AssertUnwindSafe(|| read(&bytes))).is_err() {
            panicked.push(what);
        }
    };

    for place in &found {
        for value in &wrong {
            let mut changed = description.clone();
            *changed.pointer_mut(place).unwrap() = value.clone();
            try_one(&changed, &data, format!("{place} = {value}"));
        }
        // And without it.
        let (above, key) = place.rsplit_once('/').unwrap();
        let mut changed = description.clone();
        match changed.pointer_mut(above).unwrap() {
            Value::Object(map) => drop(map.remove(key)),
            Value::Array(list) => drop(list.remove(key.parse().unwrap())),
            _ => unreachable!(),
        }
        try_one(&changed, &data, format!("no {place}"));
    }
    // Data that is shorter than the description says.
    for length in (0..data.len()).step_by(4) {
        try_one(&description, &data[..length], format!("data of {length}"));
    }
    let whole = glb(&description, &data);
    for length in 0..whole.len() {
        if catch_unwind(|| read(&whole[..length])).is_err() {
            panicked.push(format!("cut at {length}"));
        }
    }

    assert!(tried > 2000, "{tried}");
    assert!(
        panicked.is_empty(),
        "{} of them: {:#?}",
        panicked.len(),
        &panicked[..panicked.len().min(20)]
    );
}

#[test]
fn a_skin_that_shears_its_mesh_keeps_the_points_where_they_are_through_a_save() {
    let (mut description, data) = sample();
    // The first bone turns about Y under a node that is twice as wide, so it holds the mesh sheared.
    let turn = 15f64.to_radians();
    description["nodes"][2]["rotation"] = json!([0.0, turn.sin(), 0.0, turn.cos()]);
    description["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"scale": [2.0, 1.0, 1.0], "children": [2]}));
    description["scenes"][0]["nodes"] = json!([0, 1, 4]);
    let bytes = glb(&description, &data);
    let (file, reading) = Glb::read(&bytes, OPTIONS, None).unwrap();
    let then = reading.model;

    let (sin, cos) = (2.0 * turn).sin_cos();
    let held = |[x, y, z]: [f64; 3]| [2.0 * (cos * x + sin * z), y, cos * z - sin * x];
    let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-6);
    let one = &then.parts[0];
    let world = |model: &Model, at: usize| {
        let part = &model.parts[0];
        in_world(model, part, part.mesh.co[at])
    };
    // The second point of the quad is at (1, 0, 0) in the file, and the shape key moves it along Z.
    let [x, y, z] = held([1.0, 0.0, 0.0]);
    assert!(near(world(&then, 1), [x, -z, y]), "{:?}", world(&then, 1));
    let moved: [f64; 3] =
        std::array::from_fn(|i| one.mesh.co[1][i] + f64::from(one.mesh.shapes[0].delta[0][i]));
    let [x, y, z] = held([1.0, 0.0, 0.5]);
    assert!(near(in_world(&then, one, moved), [x, -z, y]));

    // A moved point goes into the points of the file, a new UV makes its mesh anew.
    let mut points = then.clone();
    points.parts[0].mesh.co[1][0] += 0.25;
    let mut anew = points.clone();
    anew.parts[0].mesh.uvs[0].at[0] = [0.5, 0.5];
    let mut file = Some(file);
    for now in [points, anew] {
        let file = file
            .take()
            .unwrap_or_else(|| Glb::read(&bytes, OPTIONS, None).unwrap().0);
        let (written, _) = glb_write::save(file, &bytes, &then, &now, 1.0).unwrap();
        let back = Glb::read(&written, OPTIONS, None).unwrap().1.model;
        for (want, got) in now.parts.iter().zip(&back.parts) {
            for (&a, &b) in want.mesh.co.iter().zip(&got.mesh.co) {
                assert!(near(in_world(&now, want, a), in_world(&back, got, b)));
            }
            let normals = |mesh: &Mesh| mesh.normal.as_ref().unwrap()[0].map(f64::from);
            assert!(near(normals(&want.mesh), normals(&got.mesh)));
            for (&a, &b) in want.mesh.shapes[0]
                .delta
                .iter()
                .zip(&got.mesh.shapes[0].delta)
            {
                assert!(near(a.map(f64::from), b.map(f64::from)));
            }
        }
    }
}

#[test]
fn a_sparse_table_changes_the_elements_of_the_one_under_it() {
    let (mut description, data) = sample();
    // The shape key starts from the table of weights: (0.5, 0.5, 0), (0, 0.5, 0.5) and so on, with Y up.
    description["accessors"][7]["bufferView"] = json!(4);
    let bytes = glb(&description, &data);
    let (_, reading) = Glb::read(&bytes, OPTIONS, None).unwrap();
    let shape = &reading.model.parts[0].mesh.shapes[0];
    assert_eq!(shape.at, [0, 1, 2, 3]);
    assert_eq!(shape.delta[..2], [[0.5, 0.0, 0.5], [0.0, -0.5, 0.0]]);
}

#[test]
fn what_is_wrong_in_a_file_is_told() {
    let (description, data) = sample();
    for (place, value, told) in [
        ("/accessors/0/count", json!(1000000000000u64), "too large"),
        ("/accessors/0/count", json!(5), "outside"),
        ("/accessors/0/bufferView", json!(99), "buffer view"),
        ("/accessors/0/componentType", json!(5124), ""),
        ("/accessors/0/type", json!("VEC2"), "in a row"),
        ("/bufferViews/0/byteStride", json!(8), "overlap"),
        ("/bufferViews/0/byteLength", json!(100000), "outside"),
        (
            "/bufferViews/0/byteOffset",
            json!(18446744073709551615u64),
            "outside",
        ),
        ("/bufferViews/1/buffer", json!(1), "buffer"),
        ("/accessors/7/sparse/count", json!(0), "sparse"),
        ("/accessors/7/sparse/count", json!(3), "outside"),
        ("/accessors/7/sparse/count", json!(5), "sparse"),
        ("/accessors/7/sparse/indices/componentType", json!(5126), ""),
        (
            "/meshes/0/primitives/0/attributes/POSITION",
            json!(99),
            "accessor",
        ),
        ("/meshes/0/primitives/0/indices", json!(99), "accessor"),
        ("/meshes/0/primitives/0/material", json!(4), "material"),
        (
            "/meshes/0/primitives/0/targets/0/POSITION",
            json!(99),
            "accessor",
        ),
        ("/nodes/0/mesh", json!(3), "mesh"),
        ("/nodes/0/skin", json!(3), "skin"),
        ("/nodes/2/children/0", json!(40), "node"),
        ("/nodes/2/children/0", json!(2), "under itself"),
        ("/nodes/2/children", json!([3, 3]), "more than one"),
        ("/skins/0/joints/0", json!(40), "node"),
        ("/skins/0/joints", json!([2]), "joint"),
        ("/scenes/0/nodes/0", json!(40), "node"),
        ("/accessors/6/count", json!(0), "no triangles"),
    ] {
        let mut changed = description.clone();
        *changed.pointer_mut(place).unwrap() = value.clone();
        let error = read(&glb(&changed, &data)).expect_err(&format!("{place} = {value}"));
        assert!(error.contains(told), "{place} = {value}: {error}");
    }

    // Numbers of points that leave no room for new ones are not taken over.
    let mut huge = data.clone();
    let at = description["bufferViews"][9]["byteOffset"]
        .as_u64()
        .unwrap() as usize;
    huge[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    let (_, reading) = Glb::read(&glb(&description, &huge), OPTIONS, None).unwrap();
    assert_eq!(reading.model.parts[0].mesh.point_id, [0, 1, 2, 3]);

    // The elements of a sparse table have to come in their order.
    let mut out_of_order = data.clone();
    let at = description["bufferViews"][6]["byteOffset"]
        .as_u64()
        .unwrap() as usize;
    out_of_order[at..at + 4].copy_from_slice(&[3, 0, 1, 0]);
    let error = read(&glb(&description, &out_of_order)).unwrap_err();
    assert!(error.contains("sparse"), "{error}");
}

#[test]
fn parts_that_shared_a_mesh_are_saved_each_with_its_own_change() {
    let root = scratch("gltf-shared");
    let (description, data) = sample();
    fs::write(root.join("shared.glb"), glb(&description, &data)).unwrap();
    let call = |line: &str| {
        let words: Vec<String> = line.split(' ').map(String::from).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut context = Context::new(root.clone(), BTreeMap::new(), &mut out, &mut err);
        let code = run(&[SHARED], &words, &mut context);
        assert_eq!(code, 0, "{line}: {}", String::from_utf8_lossy(&err));
    };
    call("open shared.glb");

    let folder = Folder::open(&root.join("shared")).unwrap();
    let mut edit = folder.edit(1, &mut |_| {}).unwrap();
    let mut model = edit.model().unwrap();
    // Each part has another point moved.
    model.parts[0].mesh.co[0][2] += 0.25;
    model.parts[1].mesh.co[1][2] += 0.5;
    let want: Vec<Vec<[f64; 3]>> = model
        .parts
        .iter()
        .map(|part| part.mesh.co.clone())
        .collect();
    edit.put_model(&model).unwrap();
    edit.commit("move", &mut |_| {}).unwrap();
    call("save --work shared --out moved.glb");

    let written = fs::read(Path::new(&root).join("moved.glb")).unwrap();
    let (_, reading) = Glb::read(&written, OPTIONS, None).unwrap();
    for (part, want) in reading.model.parts.iter().zip(&want) {
        for (got, want) in part.mesh.co.iter().zip(want) {
            let apart: f64 = got.iter().zip(want).map(|(a, b)| (a - b).abs()).sum();
            assert!(apart < 1e-6, "{}: {got:?} != {want:?}", part.name);
        }
    }
}

#[test]
fn one_number_at_two_places_stays_two_points() {
    // Two triangles, five apart, whose points carry the same numbers.
    let mut data = Vec::new();
    for x in [0.0f32, 5.0] {
        for [a, b, c] in [[x, 0.0, 0.0], [x + 1.0, 0.0, 0.0], [x, 1.0, 0.0]] {
            data.extend([a, b, c].iter().flat_map(|x| x.to_le_bytes()));
        }
    }
    data.extend([0u32, 1, 2].iter().flat_map(|x| x.to_le_bytes()));
    let places = |offset: usize| json!({"bufferView": 0, "byteOffset": offset, "componentType": 5126, "type": "VEC3", "count": 3});
    let primitive = |places: usize| json!({"attributes": {"POSITION": places, "_POINT_ID": 2}});
    let description = json!({
        "asset": {"version": "2.0"},
        "buffers": [{"byteLength": data.len()}],
        "bufferViews": [
            {"buffer": 0, "byteOffset": 0, "byteLength": 72},
            {"buffer": 0, "byteOffset": 72, "byteLength": 12},
        ],
        "accessors": [
            places(0),
            places(36),
            {"bufferView": 1, "componentType": 5125, "type": "SCALAR", "count": 3},
        ],
        "meshes": [{"primitives": [primitive(0), primitive(1)]}],
        "nodes": [{"name": "two", "mesh": 0}],
        "scenes": [{"nodes": [0]}],
    });

    let (_, reading) = Glb::read(&glb(&description, &data), OPTIONS, None).unwrap();
    let mesh = &reading.model.parts[0].mesh;
    assert_eq!(mesh.co.len(), 6);
    assert_eq!(mesh.co[3][0], 5.0);
    assert_eq!(mesh.point_id, [0, 1, 2, 3, 4, 5]);
    assert!(
        reading.notes.iter().any(|note| note.contains("new ones")),
        "{:?}",
        reading.notes
    );
}

// ------------------------------------------------------------
/// The colour of the first corner or point of a model.
// ------------------------------------------------------------
fn colour(model: &Model) -> [f32; 4] {
    match &model.parts[0].mesh.attributes[0].values {
        Values::F32(values) => values[..4].try_into().unwrap(),
        other => panic!("{other:?}"),
    }
}

fn near(found: [f32; 4], wanted: [f32; 4]) {
    let far = (0..4).any(|i| (found[i] - wanted[i]).abs() > 1e-5);
    assert!(!far, "{found:?} instead of {wanted:?}");
}

#[test]
fn a_colour_is_the_same_light_in_every_format() {
    let encoded = [128, 64, 192].map(byte_to_linear);
    let light = [encoded[0], encoded[1], encoded[2], 1.0];
    let text = "ply\nformat ascii 1.0\nelement vertex 3\nproperty float x\nproperty float y\n\
                property float z\nproperty uchar red\nproperty uchar green\nproperty uchar blue\n\
                element face 1\nproperty list uchar int vertex_indices\nend_header\n\
                0 0 0 128 64 192\n1 0 0 128 64 192\n0 1 0 128 64 192\n3 0 1 2\n";
    let from_ply = ply::read(text.as_bytes(), "p", OPTIONS).unwrap().model;
    near(colour(&from_ply), light);

    // An .obj holds sRGB numbers, a .glb linear ones.
    let (written, _) = obj::export(&from_ply, Up::Y);
    let line = String::from_utf8(written.clone()).unwrap();
    let numbers: Vec<f32> = line
        .lines()
        .nth(1)
        .unwrap()
        .split(' ')
        .skip(4)
        .map(|x| x.parse().unwrap())
        .collect();
    assert!((numbers[0] - 128.0 / 255.0).abs() < 1e-5, "{numbers:?}");
    let from_obj = obj::Obj::read(&written, OPTIONS).unwrap().1.model;
    near(colour(&from_obj), light);

    // Bytes of the model are sRGB encoded, their alpha not.
    let mut mesh = Mesh::new(
        vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        &[vec![0, 1, 2]],
    );
    mesh.attributes.push(Attribute {
        name: "Color".into(),
        domain: Domain::Corner,
        mix: Mix::Linear,
        width: 4,
        values: Values::U8([128, 64, 192, 128].repeat(3)),
    });
    let mut model = Model::default();
    model.add_part("bytes", mesh);
    let (bytes, _) = glb_write::export(&model).unwrap();
    let back = Glb::read(&bytes, OPTIONS, None).unwrap().1.model;
    near(colour(&back), [light[0], light[1], light[2], 128.0 / 255.0]);
}

#[test]
fn smooth_faces_without_normals_are_written_with_them() {
    let folded =
        "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 1 0 -1\nv 1 1 -1\ns 1\nf 1 2 3 4\nf 2 5 6 3\n";
    let smooth = obj::Obj::read(folded.as_bytes(), OPTIONS).unwrap().1.model;
    let (bytes, _) = glb_write::export(&smooth).unwrap();
    let back = Glb::read(&bytes, OPTIONS, None).unwrap().1.model;
    let mesh = &back.parts[0].mesh;
    // The two points of the fold have the middle of the two faces.
    let half = 0.5f32.sqrt();
    let normals = mesh.normal.as_ref().expect("normals");
    let mut folded_corners = 0;
    for (&point, normal) in mesh.corners.iter().zip(normals) {
        let [x, y, _] = mesh.co[point as usize];
        if x == 1.0 && y == 0.0 {
            let middle = (normal[0] - half).abs() < 1e-5 && (normal[1] + half).abs() < 1e-5;
            assert!(middle, "{normal:?}");
            folded_corners += 1;
        }
    }

    assert_eq!(folded_corners, 6);

    // Flat ones are said by holding none, which is read as flat again.
    let flat = obj::Obj::read(folded.replace("s 1", "s off").as_bytes(), OPTIONS)
        .unwrap()
        .1
        .model;
    let (bytes, _) = glb_write::export(&flat).unwrap();
    let back = Glb::read(&bytes, OPTIONS, None).unwrap().1.model;
    assert!(back.parts[0].mesh.normal.is_none());
    assert!(!back.parts[0].mesh.smooth.contains(&true));
}

#[test]
fn corners_without_a_normal_get_that_of_the_surface_and_opposite_faces_keep_theirs() {
    let near =
        |normal: [f32; 3], wanted: [f32; 3]| (0..3).all(|i| (normal[i] - wanted[i]).abs() < 1e-5);
    // Two faces lean as the file says; the third has no normal and lies in a slope of its own.
    let partial = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 2 0 1\nvn 0.6 0 0.8\nf 1//1 2//1 3//1\nf \
                   1//1 3//1 4//1\nf 2 5 3\n";
    let model = obj::Obj::read(partial.as_bytes(), OPTIONS).unwrap().1.model;
    let normals = model.parts[0].mesh.normal.clone().expect("normals");
    let half = 0.5f32.sqrt();
    assert!(near(normals[0], [0.6, -0.8, 0.0]), "{normals:?}");
    assert!(near(normals[6], [-half, -half, 0.0]), "{normals:?}");

    // A card with a face on each side of the same points.
    let card = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\ns 1\nf 1 2 3 4\nf 4 3 2 1\n";
    let model = obj::Obj::read(card.as_bytes(), OPTIONS).unwrap().1.model;
    let (bytes, _) = glb_write::export(&model).unwrap();
    let back = Glb::read(&bytes, OPTIONS, None).unwrap().1.model;
    let normals = back.parts[0].mesh.normal.as_ref().expect("normals");
    assert!(near(normals[0], [0.0, -1.0, 0.0]), "{normals:?}");
    assert!(near(normals[6], [0.0, 1.0, 0.0]), "{normals:?}");
}

#[test]
fn what_hangs_under_a_skinned_mesh_stands_where_the_nodes_put_it() {
    let (mut description, data) = sample();
    // The second node hangs under the skinned one, which its bone holds elsewhere than its nodes say.
    description["nodes"][0]["translation"] = json!([5.0, 0.0, 0.0]);
    description["nodes"][0]["children"] = json!([1]);
    description["nodes"][2]["translation"] = json!([0.0, 0.0, 3.0]);
    description["nodes"][2]["scale"] = json!([2.0, 1.0, 1.0]);
    description["scenes"][0]["nodes"] = json!([0, 2]);
    let model = Glb::read(&glb(&description, &data), OPTIONS, None)
        .unwrap()
        .1
        .model;
    let [one, two] = [&model.parts[0], &model.parts[1]];
    assert_eq!(two.parent, Some(one.id()));
    let at = in_world(&model, two, two.mesh.co[0]);
    assert!(
        (0..3).all(|i| (at[i] - [7.0, 0.0, 0.0][i]).abs() < 1e-6),
        "{at:?}"
    );
}

#[test]
fn a_model_that_is_only_looked_at_is_read_in_its_pose() {
    let (description, data) = sample();
    let bytes = glb(&description, &data);
    // Every point follows two bones by half each, and the second bone stands 1 higher than it was bound.
    let model = Glb::read_posed(&bytes, OPTIONS, None).unwrap().model;
    let [one, two] = [&model.parts[0], &model.parts[1]];
    assert_eq!(in_world(&model, one, one.mesh.co[0]), [0.0, 0.0, 0.5]);
    assert_eq!(in_world(&model, two, two.mesh.co[0]), [2.0, 0.0, 0.0]);

    // A model that is worked on keeps the points as they were bound.
    let model = Glb::read(&bytes, OPTIONS, None).unwrap().1.model;
    let one = &model.parts[0];
    assert_eq!(in_world(&model, one, one.mesh.co[0]), [0.0, 0.0, 0.0]);
}

#[test]
fn a_matrix_that_turns_and_flattens_keeps_its_points() {
    let (mut description, data) = sample();
    // A turn of 45 degrees about Z after the width or the height is taken away.
    let half = 0.5f64.sqrt();
    for [x, y] in [[0.0, 1.0], [1.0, 0.0]] {
        description["nodes"][1] = json!({"name": "two", "mesh": 0, "matrix": [
            x * half, x * half, 0.0, 0.0, -y * half, y * half, 0.0, 0.0,
            0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ]});
        let model = Glb::read(&glb(&description, &data), OPTIONS, None)
            .unwrap()
            .1
            .model;
        // The third point of the quad is at (1, 1, 0) in the file.
        let two = &model.parts[1];
        let at = in_world(&model, two, two.mesh.co[2]);
        let wanted = [(x - y) * half, 0.0, (x + y) * half];
        assert!((0..3).all(|i| (at[i] - wanted[i]).abs() < 1e-6), "{at:?}");
    }
}

#[test]
fn a_face_far_from_the_origin_is_cut_inside_its_outline() {
    // An L of sides 0.02 and 0.008, far out.
    let co: Vec<[f64; 3]> = [
        [0.0, 0.0],
        [0.02, 0.0],
        [0.02, 0.008],
        [0.008, 0.008],
        [0.008, 0.02],
        [0.0, 0.02],
    ]
    .iter()
    .map(|&[x, y]| [3e6 + x, -5e6 + y, 7.0])
    .collect();
    let covered: f64 = triangles(&co, &[0, 1, 2, 3, 4, 5])
        .iter()
        .map(|&[a, b, c]| {
            let [u, v] = [b, c].map(|p| [co[p][0] - co[a][0], co[p][1] - co[a][1]]);
            (u[0] * v[1] - u[1] * v[0]).abs() / 2.0
        })
        .sum();
    assert!((covered - 0.000256).abs() < 1e-8, "{covered}");
}

#[test]
fn a_dented_face_is_measured_as_it_is_shown() {
    // An arrow head, dented at its last corner: the shorter diagonal runs outside of it.
    let co = [
        [-0.8, 0.0, 0.0],
        [0.0, 3.0, 0.0],
        [0.8, 0.0, 0.0],
        [0.0, 1.0, 0.0],
    ];
    let shown = triangles(&co, &[0, 1, 2, 3]);
    assert_eq!(shown, [[0, 1, 3], [1, 2, 3]]);
    assert_eq!(measured_triangles(&co, &[0, 1, 2, 3]), shown);

    // The same with a corner more, so that it cannot be cut from its first corner to all others.
    let co = [
        [-0.8, 0.0, 0.0],
        [0.0, 3.0, 0.0],
        [0.8, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [-0.3, 0.5, 0.0],
    ];
    let shown = triangles(&co, &[0, 1, 2, 3, 4]);
    assert_eq!(measured_triangles(&co, &[0, 1, 2, 3, 4]), shown);
}

#[test]
fn a_bent_quad_is_measured_along_its_shorter_diagonal() {
    // Bent over its shorter diagonal by more than a right angle, so it is shown cut the other way, but not dented.
    let co = [
        [0.0, 0.0, 0.0],
        [1.5, -0.5, 0.0],
        [2.0, 0.0, 0.0],
        [0.0, -0.25, 1.5],
    ];
    assert_eq!(triangles(&co, &[0, 1, 2, 3]), [[0, 1, 3], [1, 2, 3]]);
    assert_eq!(
        measured_triangles(&co, &[0, 1, 2, 3]),
        [[0, 1, 2], [0, 2, 3]]
    );
}

#[test]
fn a_quad_that_folds_either_way_is_measured_along_its_shorter_diagonal() {
    // A steep saddle: either diagonal gives triangles that face away from each other.
    let co = [
        [0.5, 0.0, 0.0],
        [0.0, 1.0, 3.0],
        [-0.5, 0.0, 0.0],
        [0.0, -1.0, 3.0],
    ];
    assert_eq!(triangles(&co, &[0, 1, 2, 3]), [[0, 1, 3], [1, 2, 3]]);
    assert_eq!(
        measured_triangles(&co, &[0, 1, 2, 3]),
        [[0, 1, 2], [0, 2, 3]]
    );
}

#[test]
fn a_shape_key_is_shown_as_far_as_its_node_or_else_its_mesh_says() {
    let (mut description, data) = sample();
    // Two nodes show the one mesh, the first further than the mesh says.
    description["meshes"][0]["weights"] = json!([0.25]);
    description["nodes"][0]["weights"] = json!([0.5]);
    let values = |model: &Model| {
        let shapes = model.parts.iter().map(|part| part.mesh.shapes[0].value);
        shapes.collect::<Vec<_>>()
    };
    let read = Glb::read(&glb(&description, &data), OPTIONS, None).unwrap();
    assert_eq!(values(&read.1.model), [0.5, 0.25]);

    let (bytes, _) = glb_write::export(&read.1.model).unwrap();
    let back = Glb::read(&bytes, OPTIONS, None).unwrap().1.model;
    assert_eq!(values(&back), [0.5, 0.25]);
}

#[test]
fn a_flattened_part_is_not_taken_for_a_mirrored_one() {
    // A square turned under a part that is turned and flattened: rounding leaves its volume a hair below 0.
    let co = vec![
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
        [0.0, 1.0, 1.0],
    ];
    let mut model = Model::default();
    let above = model.add_part("above", Mesh::default());
    let place = &mut model.part_mut(above).unwrap().place;
    place.rotation = [
        -0.18505743145942688,
        -0.3811221122741699,
        -0.26998648047447205,
        0.8646426796913147,
    ];
    place.scale = [1.0, 1.0, 0.0];
    let flat = model.add_part("flat", Mesh::new(co, &[vec![0, 1, 2, 3]]));
    let part = model.part_mut(flat).unwrap();
    part.parent = Some(above);
    part.place.rotation = [
        0.5047102570533752,
        0.49524495005607605,
        0.49524495005607605,
        0.5047102570533752,
    ];

    let (bytes, _) = obj::export(&model, Up::Z);
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.contains("\nf 1 2 3 4\n"), "{text}");
}
