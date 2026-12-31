/* BLOCK_HEADER_BEGIN =======================================================================
File    : working.rs
Updated : 2026-12-31

# Description
The working mesh on a small symmetric part that stands mirrored and unevenly scaled: moving,
locks, other faces, named places and marks.
========================================================================= BLOCK_HEADER_END */

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use modelique_core::command::Section;
use modelique_core::commands::SHARED;
use modelique_core::folder::Folder;
use modelique_core::mesh::Mesh;
use modelique_core::model::Model;
use modelique_core::run::{Context, run};
use modelique_core::symmetry::{Axis, Plane};
use modelique_mesh::edit::Editing;
use modelique_mesh::marks::Marks;
use modelique_mesh::places::Place;
use modelique_mesh::rebuild::Rebuilt;
use modelique_mesh::surface::Spot;
use modelique_mesh::vec3::{V3, cross, sub};
use modelique_mesh::working::{Body, Choice, Region, Working};

// Two by two quads across x = 0, on a part that stands mirrored, stretched and shifted.
fn sheet(name: &str) -> (PathBuf, Folder) {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    if root.exists() {
        fs::remove_dir_all(&root).unwrap();
    }
    fs::create_dir_all(&root).unwrap();

    let co = (0..9)
        .map(|i| [f64::from(i % 3) - 1.0, f64::from(i / 3), 0.3])
        .collect();
    let faces = [[0, 1, 4, 3], [1, 2, 5, 4], [3, 4, 7, 6], [4, 5, 8, 7]];
    let faces: Vec<Vec<u32>> = faces.iter().map(|face| face.to_vec()).collect();
    let mut model = Model::default();
    let id = model.add_part("sheet", Mesh::new(co, &faces));
    let part = model.part_mut(id).unwrap();
    part.place.scale = [-2.0, 0.7, 1.0];
    part.place.translation = [0.1, 0.2, 0.3];
    let folder = Folder::create(&root, &model, &[], &mut |_| {}).unwrap();

    let mut edit = folder.edit(1, &mut |_| {}).unwrap();
    let mut symmetry = edit.symmetry().unwrap();
    let plane = Plane {
        axis: Axis::X,
        position: 0.0,
    };
    symmetry.turn_on(&edit.model().unwrap(), &[id], plane);
    edit.put_symmetry(&symmetry).unwrap();
    edit.commit("pairs", &mut |_| {}).unwrap();
    (root, folder)
}

fn state(folder: &Folder) -> u64 {
    folder.read(|view| Ok(view.state())).unwrap()
}

fn model(folder: &Folder) -> Model {
    folder.read(|view| view.load_model()).unwrap()().unwrap()
}

fn editing(folder: &Folder) -> Editing {
    Editing::open(folder, state(folder), &Choice::default(), &mut |_| {}).unwrap()
}

fn up(working: &Working, face: usize) -> f64 {
    let at = |i: usize| working.co[working.faces[face][i]];
    cross(sub(at(1), at(0)), sub(at(2), at(0)))[2]
}

#[test]
fn moved_points_are_written_back_and_the_others_keep_their_bits() {
    let (_root, folder) = sheet("moved");
    let before = model(&folder);
    let mut edit = editing(&folder);
    assert!(edit.twins.iter().all(Option::is_some));
    // Seen from outside the part, its faces are wound the other way than they are stored.
    assert!((0..4).all(|f| up(&edit, f) > 0.0));

    let v = edit.point_named("0").unwrap();
    let w = edit.twins[v].unwrap();
    assert_ne!(v, w);
    let mut co = edit.co.clone();
    co[v][2] += 0.25;
    edit.change(co).unwrap();
    let done = edit.commit("move", &mut |_| {}).unwrap();
    assert!(done.changed && done.worse.is_empty());

    let after = model(&folder);
    let (old, new) = (&before.parts[0].mesh, &after.parts[0].mesh);
    for at in 0..old.co.len() {
        let moved = at == v || at == w;
        assert_eq!(old.co[at][0].to_bits(), new.co[at][0].to_bits());
        assert_eq!(old.co[at][1].to_bits(), new.co[at][1].to_bits());
        assert_eq!(old.co[at][2].to_bits() != new.co[at][2].to_bits(), moved);
    }
    assert_eq!(old.corners, new.corners);
    assert!((new.co[v][2] - 0.55).abs() < 1e-12);
}

#[test]
fn a_locked_point_stays() {
    let (_root, folder) = sheet("locked");
    let mut edit = editing(&folder);
    let v = edit.point_named("0").unwrap();
    let region = modelique_mesh::working::Region {
        points: vec![v],
        locked: true,
        ..Default::default()
    };
    edit.set_region("corner", Some(&region)).unwrap();
    let twin = edit.twins[v].unwrap();
    assert!(edit.locked[v] && edit.locked[twin]);

    let mut co = edit.co.clone();
    co[twin][2] += 0.25;
    let refused = edit.change(co).unwrap_err();
    assert!(refused.contains("corner"), "{refused}");
}

#[test]
fn a_lock_holds_the_twin_when_one_side_is_worked_on() {
    let (_root, folder) = sheet("locked-side");
    let mut edit = editing(&folder);
    let v = edit.point_named("0").unwrap();
    let w = edit.twins[v].unwrap();
    let region = modelique_mesh::working::Region {
        points: vec![v],
        locked: true,
        ..Default::default()
    };
    edit.set_region("corner", Some(&region)).unwrap();
    edit.commit("lock", &mut |_| {}).unwrap();

    let choice = Choice {
        one_side: true,
        ..Choice::default()
    };
    let edit = Editing::open(&folder, state(&folder), &choice, &mut |_| {}).unwrap();
    assert!(edit.twins.iter().all(Option::is_none));
    assert!(edit.locked[v] && edit.locked[w]);
}

// Two parts of one quad each that mirror each other across x = 0.
fn halves(name: &str) -> (PathBuf, Folder) {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    if root.exists() {
        fs::remove_dir_all(&root).unwrap();
    }
    fs::create_dir_all(&root).unwrap();

    let mut model = Model::default();
    for (part, side) in [("left", -1.0), ("right", 1.0)] {
        let co = [[1.0, 0.0], [2.0, 0.0], [2.0, 1.0], [1.0, 1.0]];
        let co = co.map(|[x, z]| [side * x, 0.0, z]).to_vec();
        let face = match side < 0.0 {
            true => vec![0, 3, 2, 1],
            false => vec![0, 1, 2, 3],
        };
        model.add_part(part, Mesh::new(co, &[face]));
    }
    let folder = Folder::create(&root, &model, &[], &mut |_| {}).unwrap();
    (root, folder)
}

#[test]
fn a_twin_in_the_source_is_not_worked_on() {
    let (_root, folder) = halves("source-twin");
    let mut edit = folder.edit(1, &mut |_| {}).unwrap();
    let model = edit.model().unwrap();
    let ids: Vec<u32> = model.parts.iter().map(|part| part.id()).collect();
    let mut symmetry = edit.symmetry().unwrap();
    let plane = Plane {
        axis: Axis::X,
        position: 0.0,
    };
    symmetry.turn_on(&model, &ids, plane);
    edit.put_symmetry(&symmetry).unwrap();
    let mut shaping = edit.shaping().unwrap();
    shaping
        .values
        .insert("source_parts".into(), serde_json::json!([ids[1]]));
    edit.put_shaping(&shaping).unwrap();
    edit.commit("source", &mut |_| {}).unwrap();

    let choice = Choice {
        parts: vec!["left".into()],
        ..Choice::default()
    };
    let working = Working::open(&folder, &choice).unwrap();
    let parts: Vec<&str> = working.parts().iter().map(|part| &*part.name).collect();
    assert_eq!(parts, ["left"]);
    assert!(working.twins.iter().all(Option::is_none));
}

// Run one shared command in a directory.
fn shared(root: &Path, words: &[&str]) {
    let words: Vec<String> = words.iter().map(ToString::to_string).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut context = Context::new(root.to_path_buf(), BTreeMap::new(), &mut out, &mut err);
    let code = run(&[SHARED], &words, &mut context);
    assert_eq!(code, 0, "{}", String::from_utf8_lossy(&err));
}

#[test]
fn a_source_is_cut_as_shown_and_the_mesh_along_the_shorter_diagonal() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("source-cut");
    if root.exists() {
        fs::remove_dir_all(&root).unwrap();
    }
    fs::create_dir_all(&root).unwrap();
    let diamond = "o diamond\nv -2 0 0\nv 0 -1 0\nv 2 0 0\nv 0 1 0\nf 1 2 3 4\n";
    fs::write(root.join("diamond.obj"), diamond).unwrap();
    shared(&root, &["open", "diamond.obj", "--into", "work-folder"]);
    let folder = Folder::open(&root.join("work-folder")).unwrap();

    let working = Working::open(&folder, &Choice::default()).unwrap();
    assert_eq!(working.triangles_of(Body::Source), [[0, 1, 2], [0, 2, 3]]);
    assert_eq!(working.triangles_of(Body::Mesh), [[0, 1, 3], [1, 2, 3]]);
}

#[test]
fn a_larger_face_of_a_source_is_cut_from_its_first_corner() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("source-cut-larger");
    if root.exists() {
        fs::remove_dir_all(&root).unwrap();
    }
    fs::create_dir_all(&root).unwrap();
    // Convex and not flat, so that where the cut starts shows in the surface.
    let roof = "o roof\nv -1 0 0\nv 1 0 0\nv 2 1 0\nv 0 2 0.3\nv -1 1 0\nf 1 2 3 4 5\n";
    fs::write(root.join("roof.obj"), roof).unwrap();
    shared(&root, &["open", "roof.obj", "--into", "work-folder"]);
    let folder = Folder::open(&root.join("work-folder")).unwrap();

    let working = Working::open(&folder, &Choice::default()).unwrap();
    let fan = [[0, 1, 2], [0, 2, 3], [0, 3, 4]];
    assert_eq!(working.triangles_of(Body::Source), fan);
    assert_eq!(working.triangles_of(Body::Mesh), fan);
}

#[test]
fn a_part_that_came_in_later_leaves_the_source_as_it_was() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("source-imported");
    if root.exists() {
        fs::remove_dir_all(&root).unwrap();
    }
    fs::create_dir_all(&root).unwrap();
    let two = "o left\nv -2 0 0\nv -1 0 0\nv -1 1 0\nf 1 2 3\no right\nv 1 0 0\nv 2 0 0\nv 1 1 0\nf 4 5 6\n";
    fs::write(root.join("two.obj"), two).unwrap();
    fs::write(
        root.join("late.obj"),
        "o late\nv 5 0 0\nv 6 0 0\nv 5 1 0\nf 1 2 3\n",
    )
    .unwrap();
    shared(&root, &["open", "two.obj", "--into", "work-folder"]);
    let folder = Folder::open(&root.join("work-folder")).unwrap();

    let choice = Choice {
        parts: vec!["left".into()],
        ..Choice::default()
    };
    let before = Working::open(&folder, &choice).unwrap();
    let kept = before.triangles_of(Body::Source).len();
    // The largest piece of each of the two objects.
    assert_eq!(kept, 2);
    assert_eq!(
        before.source.as_ref().map(|source| source.main().len()),
        Some(2)
    );

    let file = root.join("late.obj").display().to_string();
    let now = state(&folder).to_string();
    shared(
        &root.join("work-folder"),
        &["import", &file, "--state", &now],
    );

    let after = Working::open(&folder, &choice).unwrap();
    assert_eq!(
        after.source.as_ref().map(|source| source.main().len()),
        Some(2)
    );
}

#[test]
fn other_faces_keep_what_refers_to_them() {
    let (_root, folder) = sheet("rebuilt");
    let mut edit = editing(&folder);
    let first = modelique_mesh::working::Region {
        faces: vec![0],
        ..Default::default()
    };
    edit.set_region("first", Some(&first)).unwrap();
    let spot = Spot {
        corners: [3, 4, 7],
        parts: [0.2, 0.3, 0.5],
    };
    let at = spot.of(&edit.co);
    let place = Place { spot, way: None };
    edit.set_place("comb", Body::Mesh, "mark", Some(place))
        .unwrap();

    // A row of points across the lower two quads, at half their height.
    let mut co: Vec<V3> = edit.co.clone();
    for i in 0..3 {
        let (a, b) = (co[i], co[i + 3]);
        co.push([0, 1, 2].map(|k| (a[k] + b[k]) / 2.0));
    }
    let mut faces = edit.faces.clone();
    let mut faces_from: Vec<Option<usize>> = (0..4).map(Some).collect();
    // The stored winding is turned in the world, as the part stands mirrored.
    for (f, left) in [(0, 0), (1, 1)] {
        let low = [left, left + 1, 10 + left, 9 + left];
        let high = [9 + left, 10 + left, left + 4, left + 3];
        let turn = |mut face: [usize; 4]| {
            face.reverse();
            face.to_vec()
        };
        faces[f] = turn(low);
        faces.push(turn(high));
        faces_from.push(Some(f));
    }
    let mut from_points = vec![Vec::new(); 12];
    for i in 0..3 {
        from_points[9 + i] = vec![(i as u32, 0.5), (i as u32 + 3, 0.5)];
    }
    let pair = |a: usize, b: usize| {
        let x = edit.mirror.unwrap().flip(co[a]);
        modelique_mesh::vec3::distance(x, co[b]) < 1e-9
    };
    let pairs = [(9, 11), (10, 10)];
    assert!(pairs.iter().all(|&(a, b)| pair(a, b)));

    let new = Rebuilt {
        shape: co.clone(),
        co,
        faces,
        faces_from,
        points_to: (0..9).map(Some).collect(),
        pairs: pairs.to_vec(),
        from_points,
    };
    let lost = edit.rebuild(new).unwrap();
    assert!(lost.is_empty(), "{lost:?}");
    assert_eq!((edit.co.len(), edit.faces.len()), (12, 6));
    assert!(edit.twins.iter().all(Option::is_some));
    assert!((0..6).all(|f| up(&edit, f) > 0.0));
    let done = edit.commit("cut", &mut |_| {}).unwrap();
    assert!(done.worse.is_empty());

    let working = Working::open(&folder, &Choice::default()).unwrap();
    model(&folder).check().unwrap();
    assert_eq!(working.region("first").unwrap().faces.len(), 2);
    let places = working.places("comb", Body::Mesh);
    assert_eq!(places.len(), 1);
    let now = places[0].1.spot.of(&working.co);
    assert!(modelique_mesh::vec3::distance(at, now) < 1e-9);

    let marks = Marks {
        edges: vec![(0, 1, [255, 0, 0])],
        dots: vec![(0, [255, 0, 0])],
        ..Default::default()
    };
    let seen = state(&folder);
    working
        .write_marks("found", "red: found", &[(&working.co, marks)])
        .unwrap();
    assert_eq!(state(&folder), seen);
}

#[test]
fn the_shared_check_counts_all_parts_without_being_told_which() {
    let (root, _folder) = halves("check-all");
    let checks = modelique_mesh::CHECK_ALL;
    let shared = Section {
        name: SHARED.name,
        about: SHARED.about,
        commands: [SHARED.commands, &[checks]].concat().leak(),
    };
    let words = ["check".to_string(), "--json".to_string()];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut context = Context::new(root, BTreeMap::new(), &mut out, &mut err);
    let code = run(&[shared], &words, &mut context);
    assert_eq!(code, 0, "{}", String::from_utf8_lossy(&err));
    // Both quads are apart from each other, so all eight of their edges are open borders.
    let said = String::from_utf8_lossy(&out);
    assert!(
        said.contains(r#""edges on an open border","now":8"#),
        "{said}"
    );
}

#[test]
fn a_selection_keeps_the_place_it_was_made_at() {
    let (_root, folder) = sheet("made-order");
    let names = |working: &Working| -> Vec<String> {
        let regions = working.regions().into_iter();
        regions.map(|(name, _)| name).collect()
    };
    let region = |face: usize| Region {
        faces: vec![face],
        ..Region::default()
    };

    let mut edit = editing(&folder);
    edit.set_region("zz", Some(&region(0))).unwrap();
    edit.set_region("aa", Some(&region(1))).unwrap();
    edit.commit("select", &mut |_| {}).unwrap();

    let mut edit = editing(&folder);
    assert_eq!(names(&edit), ["zz", "aa"]);
    edit.set_region("zz", Some(&region(1))).unwrap();
    assert_eq!(names(&edit), ["zz", "aa"]);
    edit.set_region("zz", None).unwrap();
    edit.set_region("zz", Some(&region(0))).unwrap();
    assert_eq!(names(&edit), ["aa", "zz"]);
}
