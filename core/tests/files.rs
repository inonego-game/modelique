/* BLOCK_HEADER_BEGIN =======================================================================
File    : files.rs
Updated : 2026-12-31

# Description
Files through the commands and back: open, cut, undo, save, export and import.

# Notes and constraints
Only the formats that need no other program are here. How Blender is run and what a .blend holds
after saving are in blender.rs.
========================================================================= BLOCK_HEADER_END */

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use common::{grid, scratch};
use modelique_core::commands::SHARED;
use modelique_core::cut::MESH;
use modelique_core::folder::Folder;
use modelique_core::formats::{Options, arrays, in_world, ply};
use modelique_core::mesh::Weights;
use modelique_core::model::{Model, Up};
use modelique_core::npz::{self, Data};
use modelique_core::run::{Context, run};

// --------------------------------------------------------------------------------
/// Two quads side by side, with UVs, two materials and a comment that is not
/// ours to change.
// --------------------------------------------------------------------------------
const QUADS: &str = "# kept as it is
o sheet
v 0 0 0
v 1 0 0
v 1 1 0
v 0 1 0
v 2 0 0
v 2 1 0
vt 0 0
vt 0.5 0
vt 0.5 1
vt 0 1
vt 1 0
vt 1 1
usemtl left
f 1/1 2/2 3/3 4/4
usemtl right
f 2/2 5/5 6/6 3/3
";

// --------------------------------------------------------------------------------
/// Run one command line in a folder; returns what it said when it went well.
// --------------------------------------------------------------------------------
fn call(folder: &Path, line: &str) -> Result<String, String> {
    let words: Vec<String> = line.split(' ').map(String::from).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut context = Context::new(folder.to_path_buf(), BTreeMap::new(), &mut out, &mut err);
    let code = run(&[SHARED, MESH], &words, &mut context);
    let said = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
    match code {
        0 => Ok(said(out)),
        _ => Err(said(err)),
    }
}

fn ok(folder: &Path, line: &str) -> String {
    call(folder, line).unwrap_or_else(|e| panic!("{line}: {e}"))
}

fn model(folder: &Path) -> Model {
    let folder = Folder::open(folder).unwrap();
    folder.read(|view| view.model()).unwrap()
}

#[test]
fn an_obj_is_saved_with_only_what_changed() {
    let root = scratch("files-obj");
    fs::write(root.join("quads.obj"), QUADS).unwrap();
    ok(&root, "open quads.obj");
    ok(&root, "mesh cut sheet --edge 1,2 --work quads --state 1");
    ok(&root, "save --work quads --out cut.obj");

    let cut = fs::read_to_string(root.join("cut.obj")).unwrap();
    assert!(cut.starts_with("# kept as it is\n"), "{cut}");
    assert!(
        cut.contains("usemtl left") && cut.contains("usemtl right"),
        "{cut}"
    );
    // Both faces on the edge got the new corner, with the UV half way along it.
    assert!(cut.contains("vt 0.5 0.5"), "{cut}");
    let corners: Vec<usize> = cut
        .lines()
        .filter_map(|line| line.strip_prefix("f "))
        .map(|line| line.split(' ').count())
        .collect();
    assert_eq!(corners, [5, 5]);

    ok(&root, "undo --work quads --state 2");
    ok(&root, "save --work quads --out back.obj");
    assert_eq!(fs::read_to_string(root.join("back.obj")).unwrap(), QUADS);
}

#[test]
fn uvs_run_down_in_the_folder_and_come_back_as_they_were_written() {
    // Turning V twice does not end at the same number for these.
    let odd = QUADS.replace("vt 0.5 0\n", "vt 0.3 0.0003\n");
    let root = scratch("files-uv");
    fs::write(root.join("quads.obj"), &odd).unwrap();
    ok(&root, "import quads.obj --into brought");
    let uvs = model(&root.join("brought")).parts[0].mesh.uvs[0].at.clone();
    assert_eq!(uvs[0], [0.0, 1.0]);
    assert_eq!(uvs[1], [0.3, 1.0 - 0.0003_f32]);

    ok(&root, "open quads.obj");
    ok(&root, "mesh cut sheet --edge 3,0 --work quads --state 1");
    ok(&root, "save --work quads --out cut.obj");
    let cut = fs::read_to_string(root.join("cut.obj")).unwrap();
    assert!(cut.contains("vt 0.3 0.0003\n"), "{cut}");
}

#[test]
fn a_folder_keeps_the_model_it_was_made_from() {
    let root = scratch("files-reference");
    fs::write(root.join("quads.obj"), QUADS).unwrap();
    ok(&root, "open quads.obj");

    let kept = || fs::read(root.join("quads/work/source/geometry.npz")).unwrap();
    let before = kept();
    let arrays: BTreeMap<String, npz::Array> = npz::read(&before).unwrap().into_iter().collect();
    let sheet = &model(&root.join("quads")).parts[0];
    let places: Vec<f64> = sheet.mesh.co.as_flattened().to_vec();
    assert_eq!(arrays["co"].shape, [6, 3]);
    assert_eq!(arrays["co"].data, Data::F64(places));
    assert_eq!(
        arrays["corners"].data,
        Data::U32(sheet.mesh.corners.clone())
    );
    assert_eq!(arrays["ends"].data, Data::U32(vec![4, 8]));

    ok(&root, "mesh cut sheet --edge 1,2 --work quads --state 1");
    ok(&root, "undo --work quads --state 2");
    assert_eq!(kept(), before);
}

#[test]
fn a_file_that_was_brought_in_is_never_written_over() {
    let root = scratch("files-over");
    fs::write(root.join("quads.obj"), QUADS).unwrap();
    ok(&root, "open quads.obj");

    for out in ["quads.obj", "quads/import/quads.obj"] {
        let said = call(&root, &format!("save --work quads --out {out} --overwrite")).unwrap_err();
        assert!(said.contains("never written over"), "{said}");
    }
    fs::write(root.join("there.obj"), "mine").unwrap();
    let said = call(&root, "export --work quads --out there.obj").unwrap_err();
    assert!(said.contains("--overwrite"), "{said}");
    assert_eq!(fs::read_to_string(root.join("there.obj")).unwrap(), "mine");
}

#[test]
fn a_glb_is_saved_after_a_cut() {
    let root = scratch("files-glb");
    fs::write(root.join("quads.obj"), QUADS).unwrap();
    ok(&root, "open quads.obj");
    ok(&root, "export --work quads --out made.glb");
    ok(&root, "open made.glb");
    ok(&root, "save --work made --out same.glb");
    assert_eq!(
        fs::read(root.join("made.glb")).unwrap(),
        fs::read(root.join("same.glb")).unwrap()
    );

    // Saving compares the written file with what it was to hold, so a success is the check.
    let points = model(&root.join("made")).parts[0].mesh.point_id.clone();
    let edge = format!("{},{}", points[0], points[1]);
    ok(
        &root,
        &format!("mesh cut sheet --edge {edge} --work made --state 1"),
    );
    ok(&root, "save --work made --out cut.glb");
    ok(&root, "import cut.glb --into back");
    let back = model(&root.join("back"));
    assert_eq!(back.parts[0].mesh.co.len(), 7);
    assert_eq!(back.parts[0].mesh.uvs.len(), 1);
}

#[test]
fn a_skinned_part_under_a_moved_parent_stays_where_it_is() {
    let root = scratch("files-skin");
    let mut made = Model::default();
    made.up = Up::Z;
    let parent = made.add_part("frame", Default::default());
    let mut mesh = grid();
    mesh.weights = Some(Weights {
        groups: vec!["bone".into()],
        width: 1,
        joints: vec![0; mesh.co.len()],
        weights: vec![1.0; mesh.co.len()],
    });
    let child = made.add_part("cloth", mesh);
    made.part_mut(child).unwrap().materials = vec!["cloth".into(), "metal".into()];
    made.part_mut(parent).unwrap().place.translation = [1.0, 2.0, 3.0];
    made.part_mut(child).unwrap().parent = Some(parent);
    Folder::create(&root.join("made"), &made, &[], &mut |_| {}).unwrap();

    ok(&root, "export --work made --out skin.glb");
    ok(&root, "import skin.glb --into back");
    let back = model(&root.join("back"));
    let world = |model: &Model| {
        let part = model.part(model.part_named("cloth").unwrap().id()).unwrap();
        let mut points: Vec<[i64; 3]> = part
            .mesh
            .co
            .iter()
            .map(|&p| in_world(model, part, p).map(|x| (x * 1e4).round() as i64))
            .collect();
        points.sort();
        points
    };
    assert_eq!(world(&made), world(&back));
}

#[test]
fn a_part_that_was_imported_does_not_stop_saving() {
    let root = scratch("files-imported");
    fs::write(root.join("quads.obj"), QUADS).unwrap();
    fs::write(
        root.join("ref.obj"),
        "o ref\nv 0 0 1\nv 1 0 1\nv 0 1 1\nf 1 2 3\n",
    )
    .unwrap();
    ok(&root, "open quads.obj");
    ok(&root, "export --work quads --out made.glb");
    ok(&root, "open made.glb");

    for (work, out) in [("quads", "out.obj"), ("made", "out.glb")] {
        ok(&root, &format!("import ref.obj --into {work} --state 1"));
        let said = ok(&root, &format!("save --work {work} --out {out}"));
        assert!(said.contains("part ref is not of the file"), "{said}");
        ok(&root, &format!("import {out} --into back-{work}"));
        let back = model(&root.join(format!("back-{work}")));
        assert_eq!(back.parts.len(), 1);
    }
}

#[test]
fn opening_writes_over_nothing_that_is_in_the_folder() {
    let root = scratch("files-unclaimed");
    fs::write(root.join("quads.obj"), QUADS).unwrap();
    let mine = root.join("project/import/quads.obj");
    fs::create_dir_all(mine.parent().unwrap()).unwrap();
    fs::write(&mine, "mine").unwrap();

    for line in [
        "open quads.obj --into project",
        "import quads.obj --into project",
    ] {
        let said = call(&root, line).unwrap_err();
        assert!(said.contains("not written over"), "{said}");
        assert_eq!(fs::read_to_string(&mine).unwrap(), "mine");
        assert!(!root.join("project/project.toml").exists());
    }
}

#[test]
fn a_joint_number_cannot_ask_for_any_number_of_groups() {
    let array =
        |name: &str, width: usize, data: Data| (name.to_string(), npz::Array::rows(width, data));
    let arrays = vec![
        array(
            "co",
            3,
            Data::F64(vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]),
        ),
        (
            "corners".to_string(),
            npz::Array::flat(Data::U32(vec![0, 1, 2])),
        ),
        ("ends".to_string(), npz::Array::flat(Data::U32(vec![3]))),
        array("joints", 1, Data::I32(vec![0, 0, 2_000_000])),
        array("weights", 1, Data::F32(vec![1.0; 3])),
    ];
    let bytes = npz::write(&arrays).unwrap();
    let options = Options {
        scale: 1.0,
        up: None,
    };
    let said = arrays::read(&bytes, "part", options).unwrap_err();
    assert!(said.contains("joint number"), "{said}");
}

#[test]
fn a_ply_that_counts_elements_without_values_still_ends() {
    let ply = "ply
format ascii 1.0
element junk 1000000000000000000
element vertex 3
property float x
property float y
property float z
element face 1
property list uchar int vertex_indices
end_header
0 0 0
1 0 0
0 1 0
3 0 1 2
";
    let options = Options {
        scale: 1.0,
        up: None,
    };
    let reading = ply::read(ply.as_bytes(), "part", options).unwrap();
    assert_eq!(reading.model.parts[0].mesh.faces(), 1);
}

#[test]
fn a_symmetric_file_is_told_and_each_part_is_kept_as_it_came() {
    let root = scratch("files-symmetric");
    let wall =
        "o wall\nv -1 0 0\nv 0 0 0\nv 1 0 0\nv -1 0 1\nv 0 0 1\nv 1 0 1\nf 1 2 5 4\nf 2 3 6 5\n";
    fs::write(root.join("wall.obj"), wall).unwrap();
    let said = ok(&root, "open wall.obj --up z");
    assert!(said.contains("part wall looks symmetric in x"), "{said}");
    assert!(!root.join("wall/work/symmetry.json").exists());
    assert!(root.join("wall/work/opened/0.npz").is_file());

    fs::write(root.join("quads.obj"), QUADS).unwrap();
    ok(&root, "import quads.obj --into wall --state 1");
    assert!(root.join("wall/work/opened/1.npz").is_file());
}

#[test]
fn an_obj_with_normals_keeps_its_lines_when_only_points_move() {
    let root = scratch("files-obj-normals");
    let text = "o sheet\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 2 0 0\nv 2 1 0\n\
                vn 0 1 0\nvn 0 1 0\nvn 0 1 0\nvn 0 1 0\nvn 0 1 0\nvn 0 1 0\n\
                f 1//1 2//2 3//3 4//4\nf 2//2 5//5 6//6 3//3\nl 1 6\n";
    fs::write(root.join("sheet.obj"), text).unwrap();
    ok(&root, "open sheet.obj --up z --into work");
    let work = root.join("work");
    let folder = Folder::open(&work).unwrap();
    let mut edit = folder.edit(1, &mut |_| {}).unwrap();
    let mut changed = edit.model().unwrap();
    changed.parts[0].mesh.co[0][2] += 0.5;
    edit.put_model(&changed).unwrap();
    edit.commit("move", &mut |_| {}).unwrap();

    ok(&work, "save --out ../out.obj");
    let saved = fs::read_to_string(root.join("out.obj")).unwrap();
    let starts = |word: &str| saved.lines().filter(|line| line.starts_with(word)).count();
    assert_eq!((starts("v "), starts("vn "), starts("l ")), (6, 6, 1));
    for line in ["f 1//1 2//2 3//3 4//4", "f 2//2 5//5 6//6 3//3", "l 1 6"] {
        assert!(saved.lines().any(|saved| saved == line), "{saved}");
    }
    // The surface turned at the moved point and beside it, and their normals with it.
    assert!(
        saved
            .lines()
            .any(|line| line.starts_with("vn ") && line != "vn 0 1 0")
    );
    assert!(saved.contains("v 0 0 0.5"), "{saved}");
}

#[test]
fn a_normal_that_corners_share_is_split_where_they_turn_apart() {
    let root = scratch("files-obj-shared-normal");
    let text = "o sheet\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 2 0 0\nv 2 1 0\n\
                vn 0 0 1\nf 1//1 2//1 3//1 4//1\nf 2//1 5//1 6//1 3//1\nl 1 6\n";
    fs::write(root.join("sheet.obj"), text).unwrap();
    ok(&root, "open sheet.obj --up z --into work");
    let work = root.join("work");
    let folder = Folder::open(&work).unwrap();
    let mut edit = folder.edit(1, &mut |_| {}).unwrap();
    let mut changed = edit.model().unwrap();
    changed.parts[0].mesh.co[0][2] += 0.5;
    edit.put_model(&changed).unwrap();
    edit.commit("move", &mut |_| {}).unwrap();

    ok(&work, "save --out ../out.obj");
    let saved = fs::read_to_string(root.join("out.obj")).unwrap();
    let lines: Vec<&str> = saved.lines().collect();
    let count = |word: &str| lines.iter().filter(|line| line.starts_with(word)).count();
    // Points and lines stay; the corners that did not turn keep their normal.
    assert_eq!((count("v "), count("l ")), (6, 1), "{saved}");
    assert!(count("vn ") > 1, "{saved}");
    assert!(saved.contains(" 5//1 6//1 "), "{saved}");
    assert!(lines.contains(&"l 1 6"), "{saved}");
}

#[test]
fn a_model_without_faces_is_refused_with_the_reason() {
    let root = scratch("files-empty");
    let mut empty = Model::default();
    empty.add_part("new", Default::default());
    Folder::create(&root.join("work"), &empty, &[], &mut |_| {}).unwrap();
    for ending in ["obj", "glb"] {
        let said = call(
            &root.join("work"),
            &format!("export --out ../none.{ending}"),
        )
        .unwrap_err();
        assert!(said.contains("no part has faces"), "{said}");
        assert!(!root.join(format!("none.{ending}")).exists());
    }
}
