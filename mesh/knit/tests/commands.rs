/* BLOCK_HEADER_BEGIN =======================================================================
File    : commands.rs
Updated : 2026-12-31

# Description
The names that a plan gives where another part has a selection of the same name, and faces that are
made on a source that was moved.

# Notes and constraints
Places are put where `knit mark` would put them, so that no picture has to be drawn; the graphics
card is left out.
========================================================================= BLOCK_HEADER_END */

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use modelique_core::command::Section;
use modelique_core::commands::SHARED;
use modelique_core::folder::Folder;
use modelique_core::mesh::Mesh;
use modelique_core::model::Model;
use modelique_core::run::{Context, run};
use modelique_mesh::edit::Editing;
use modelique_mesh::places::Place;
use modelique_mesh::pose::Pose;
use modelique_mesh::surface::Spot;
use modelique_mesh::vec3::distance;
use modelique_mesh::working::{Body, Choice};
use serde_json::Value;

// Two parts of one quad each, one above the other.
fn parts(name: &str) -> Folder {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    if root.exists() {
        fs::remove_dir_all(&root).unwrap();
    }
    fs::create_dir_all(&root).unwrap();

    let mut model = Model::default();
    for (part, height) in [("one", 0.0), ("two", 1.0)] {
        let co = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let co = co.map(|[x, y]| [x, y, height]).to_vec();
        model.add_part(part, Mesh::new(co, &[vec![0, 1, 2, 3]]));
    }
    fs::write(
        root.join("plan.txt"),
        "faces 4\nline e a b\nregion r a b c d\n",
    )
    .unwrap();
    Folder::create(&root, &model, &[], &mut |_| {}).unwrap()
}

// Run one changing command; gives what it said.
fn changed(folder: &Folder, line: &str) -> String {
    let mesh = [modelique_mesh::COMMANDS, modelique_mesh_knit::COMMANDS].concat();
    let sections = [
        SHARED,
        Section {
            name: "mesh",
            about: "change meshes",
            commands: mesh.leak(),
        },
    ];
    let state = folder.read(|view| Ok(view.state())).unwrap();
    let mut words: Vec<String> = line.split_whitespace().map(String::from).collect();
    words.extend([
        "--state".into(),
        state.to_string(),
        "--work".into(),
        folder.root().display().to_string(),
        "--json".into(),
    ]);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let cwd = folder.root().to_path_buf();
    let mut context = Context::new(cwd, BTreeMap::new(), &mut out, &mut err);
    let code = run(&sections, &words, &mut context);
    let said: Value = serde_json::from_slice(&out)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&err).into_owned()));
    assert_eq!(code, 0, "{line}: {said}");
    said.to_string()
}

// The part that the selection of a name is on, and whether it is locked.
fn held(folder: &Folder, name: &str) -> (String, bool) {
    folder
        .read(|view| {
            let selections = view.selections()?;
            let found = &selections[name];
            Ok((found.part.clone(), found.locked))
        })
        .unwrap()
}

#[test]
fn a_plan_leaves_the_selections_of_other_parts() {
    let folder = parts("names");
    changed(&folder, "mesh select r --part one --points 0,1");
    changed(&folder, "mesh lock r");

    let said = changed(&folder, "mesh knit load plan.txt --part two");
    assert!(
        said.contains("there is a selection 'r' on part one"),
        "{said}"
    );
    assert_eq!(held(&folder, "r"), ("one".into(), true));

    // Naming it on the other part by hand moves the name, and says so.
    changed(&folder, "mesh unlock r");
    let said = changed(&folder, "mesh select r --part two --points 0,1");
    assert!(said.contains("lost: the selection r of part one"), "{said}");
}

// Puts the points of the plan on the corners of the source that are nearest to where they are wanted.
fn mark(folder: &Folder, wanted: &[(&str, [f64; 3])]) {
    let state = folder.read(|view| Ok(view.state())).unwrap();
    let mut editing = Editing::open(folder, state, &Choice::default(), &mut |_| {}).unwrap();
    let triangles = editing.triangles_of(Body::Source);
    for &(name, at) in wanted {
        let co = editing.points_of(Body::Source).unwrap();
        let far = |v: &usize| distance(co[*v], at);
        let found = triangles.iter().flat_map(|triangle| {
            let corner = |k: usize| (*triangle, k);
            [corner(0), corner(1), corner(2)]
        });
        let (corners, k) = found
            .min_by(|a, b| far(&a.0[a.1]).total_cmp(&far(&b.0[b.1])))
            .unwrap();
        let mut parts = [0.0; 3];
        parts[k] = 1.0;
        let place = Place {
            spot: Spot { corners, parts },
            way: Some([0.0, 1.0, 0.0]),
        };
        editing
            .set_place("knit", Body::Source, name, Some(place))
            .unwrap();
    }
    editing.commit("mark", &mut |_| {}).unwrap();
}

#[test]
fn faces_made_on_a_moved_source_are_put_back_on_the_way_out() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("knit-moved");
    if root.exists() {
        fs::remove_dir_all(&root).unwrap();
    }
    fs::create_dir_all(&root).unwrap();
    // A wall of two by two quads where y is 0.
    let mut wall = String::new();
    for i in 0..9 {
        wall += &format!("v {} 0 {}\n", i % 3 - 1, i / 3 - 1);
    }
    wall += "f 1 2 5 4\nf 2 3 6 5\nf 4 5 8 7\nf 5 6 9 8\n";
    fs::write(root.join("wall.obj"), wall).unwrap();
    let work = root.join("work-folder");
    let shared = |dir: &Path, line: &str| {
        let mesh = modelique_mesh::COMMANDS;
        let sections = [
            SHARED,
            Section {
                name: "mesh",
                about: "change meshes",
                commands: mesh,
            },
        ];
        let words: Vec<String> = line.split_whitespace().map(String::from).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut context = Context::new(dir.to_path_buf(), BTreeMap::new(), &mut out, &mut err);
        let code = run(&sections, &words, &mut context);
        assert_eq!(code, 0, "{line}: {}", String::from_utf8_lossy(&err));
    };
    shared(
        &root,
        "mesh new q --source wall.obj --up z --into work-folder",
    );
    let folder = Folder::open(&work).unwrap();

    let state = folder.read(|view| Ok(view.state())).unwrap();
    let mut editing = Editing::open(&folder, state, &Choice::default(), &mut |_| {}).unwrap();
    let moved = Pose {
        shift: [0.0, 0.5, 0.0],
        ..Pose::STILL
    };
    editing.stand(&moved).unwrap();
    editing.commit("stand", &mut |_| {}).unwrap();

    fs::write(
        work.join("plan.txt"),
        "faces 8\nline m b e\nregion r a b e f\nregion s b c d e\n",
    )
    .unwrap();
    changed(&folder, "mesh knit load plan.txt");
    mark(
        &folder,
        &[
            ("a", [-1.0, 0.5, -1.0]),
            ("b", [0.0, 0.5, -1.0]),
            ("c", [1.0, 0.5, -1.0]),
            ("d", [1.0, 0.5, 1.0]),
            ("e", [0.0, 0.5, 1.0]),
            ("f", [-1.0, 0.5, 1.0]),
        ],
    );
    let said = changed(&folder, "mesh knit fill");
    assert!(said.contains("filled r, s"), "{said}");
    let part = folder.read(|view| view.model()).unwrap().parts.remove(0);
    assert!(part.mesh.co.iter().all(|p| (p[1] - 0.5).abs() < 1e-9));
    // Faces that are made where there were none are smooth.
    assert!(part.mesh.smooth.iter().all(|&smooth| smooth));

    shared(&work, "export --out ../out.obj");
    let out = fs::read_to_string(root.join("out.obj")).unwrap();
    // The .obj is written with y up, so how far each point stands from the wall is its third number.
    let off: Vec<f64> = out
        .lines()
        .filter_map(|line| line.strip_prefix("v "))
        .map(|line| {
            line.split_whitespace()
                .nth(2)
                .unwrap()
                .parse::<f64>()
                .unwrap()
        })
        .collect();
    assert!(!off.is_empty());
    assert!(off.iter().all(|z| z.abs() < 1e-9), "{out}");

    // A row of faces along a line that has faces on both sides.
    let before = part.mesh.faces();
    let said = changed(&folder, "mesh knit add m");
    let after = folder.read(|view| view.model()).unwrap().parts.remove(0);
    assert!(after.mesh.faces() > before, "{said}");
}
