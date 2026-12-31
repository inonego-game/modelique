/* BLOCK_HEADER_BEGIN =======================================================================
File    : beside.rs
Updated : 2026-12-31

# Description
What the folder keeps beside the model: locks, selections that go along, left and right symmetry,
the parts as they came in, the reference model, what the mesh section remembers, marks and the
records of pictures.
========================================================================= BLOCK_HEADER_END */

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use common::{cut, files, scratch};
use glam::DVec3;
use modelique_core::camera::{Camera, Front};
use modelique_core::carry::{Change, Shares};
use modelique_core::commands::SHARED;
use modelique_core::cut::MESH;
use modelique_core::folder::{Edit, Folder};
use modelique_core::marks::{MarkFile, Marks, digest};
use modelique_core::mesh::Mesh;
use modelique_core::model::Model;
use modelique_core::reference::Pose;
use modelique_core::run::{Context, run};
use modelique_core::select::{Selection, Selections};
use modelique_core::shaping::BaseShape;
use modelique_core::symmetry::Axis;
use modelique_core::views::{On, Pane, ViewRecord, part_digest};
use serde_json::{Value, json};

// ----------------------------------------------------------------------
/// Two quads in the x-z plane that mirror each other across x = 0:
/// points 0 1 2 below, 3 4 5 above.
// ----------------------------------------------------------------------
fn wall() -> Mesh {
    let co = (0..6)
        .map(|i| [f64::from(i % 3) - 1.0, 0.0, f64::from(i / 3)])
        .collect();
    Mesh::new(co, &[vec![0, 1, 4, 3], vec![1, 2, 5, 4]])
}

fn walls(root: &Path) -> Folder {
    let mut model = Model::default();
    model.add_part("wall", wall());
    Folder::create(root, &model, &[], &mut |_| {}).unwrap()
}

fn state(folder: &Folder) -> u64 {
    folder.read(|view| Ok(view.state())).unwrap()
}

fn model(folder: &Folder) -> Model {
    folder.read(|view| view.model()).unwrap()
}

// --------------------------------------------------------------------------------
/// One step: the model changed by `change`, carried over to the other side
/// when `mirrored`.
// --------------------------------------------------------------------------------
fn step(folder: &Folder, mirrored: bool, change: impl FnOnce(&mut Model)) -> Result<(), String> {
    let mut edit = folder.edit(state(folder), &mut |_| {})?;
    let before = edit.model()?;
    let mut after = before.clone();
    change(&mut after);
    if mirrored {
        edit.symmetry()?.carry(&before, &mut after);
    }
    edit.put_model(&after)?;
    edit.commit("step", &mut |_| {}).map(drop)
}

fn keep(folder: &Folder, put: impl FnOnce(&mut Edit)) {
    let mut edit = folder.edit(state(folder), &mut |_| {}).unwrap();
    put(&mut edit);
    edit.commit("keep", &mut |_| {}).unwrap();
}

fn select(folder: &Folder, name: &str, selection: Selection) {
    keep(folder, |edit| {
        let mut all = edit.selections().unwrap();
        all.insert(name.into(), selection);
        edit.put_selections(&all).unwrap();
    });
}

fn selections(folder: &Folder) -> Selections {
    folder.read(|view| view.selections()).unwrap()
}

fn face(faces: &[u32], locked: bool) -> Selection {
    Selection {
        part: "wall".into(),
        faces: faces.to_vec(),
        locked,
        ..Selection::default()
    }
}

fn moved(point: usize, by: [f64; 3]) -> impl FnOnce(&mut Model) {
    move |model| {
        let at = &mut model.parts[0].mesh.co[point];
        *at = [0, 1, 2].map(|i| at[i] + by[i]);
    }
}

// Cut the edge between two points, by their places, half way.
fn cut_between(a: u32, b: u32) -> impl FnOnce(&mut Model) {
    move |model| {
        let mesh = &model.parts[0].mesh;
        let id = model.parts[0].id();
        let change = modelique_core::cut::cut_edge(mesh, [a, b], 0.5).unwrap();
        model.reshape(id, &change).unwrap();
    }
}

fn call(folder: &Path, line: &str) -> Result<Value, String> {
    let words: Vec<String> = line.split_whitespace().map(String::from).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut context = Context::new(folder.to_path_buf(), BTreeMap::new(), &mut out, &mut err);
    match run(&[SHARED], &words, &mut context) {
        0 => Ok(serde_json::from_slice(&out).unwrap_or(Value::Null)),
        _ => Err(String::from_utf8_lossy(&err).into_owned()),
    }
}

#[test]
fn a_locked_selection_is_changed_by_nothing() {
    let root = scratch("beside-lock");
    let folder = walls(&root);
    // The left quad: points 0, 1, 3 and 4.
    select(&folder, "left", face(&[0], true));
    let kept = files(&root);

    type Change = Box<dyn FnOnce(&mut Model)>;
    let refused: [Change; 4] = [
        Box::new(moved(0, [0.0, 1e-12, 0.0])),
        Box::new(cut_between(1, 4)),
        Box::new(|model| model.parts[0].place.translation = [1.0, 0.0, 0.0]),
        Box::new(|model| model.parts.clear()),
    ];
    for change in refused {
        let said = step(&folder, false, change).unwrap_err();
        assert!(said.contains("locked by left"), "{said}");
    }
    assert_eq!(files(&root), kept);

    step(&folder, false, moved(2, [0.0, 1.0, 0.0])).unwrap();
    step(&folder, false, cut_between(2, 5)).unwrap();
    // Taking a step back is not held by the lock.
    select(&folder, "right", face(&[1], true));
    let edit = folder.edit(state(&folder), &mut |_| {}).unwrap();
    edit.undo(3, &mut |_| {}).unwrap();
    assert_eq!(model(&folder).parts[0].mesh, wall());

    select(&folder, "left", face(&[0], false));
    step(&folder, false, moved(0, [0.0, 1.0, 0.0])).unwrap();
}

#[test]
fn a_selection_goes_along_when_faces_change() {
    let root = scratch("beside-follow");
    let folder = walls(&root);
    let mut kept = face(&[0], false);
    kept.rim = vec![0, 1, 4, 3];
    kept.closed = true;
    kept.points = vec![2];
    kept.kept
        .insert("trial.breaks".into(), json!({"points": [1, 2]}));
    select(&folder, "ring", kept);
    keep(&folder, |edit| {
        let shape = BaseShape {
            points: (0..6).collect(),
            co: wall().co,
        };
        edit.put_base_shape(0, Some(&shape)).unwrap();
    });

    step(&folder, false, cut_between(0, 1)).unwrap();
    let ring = selections(&folder)["ring"].clone();
    assert_eq!(ring.rim, [0, 6, 1, 4, 3]);
    assert_eq!((ring.faces, ring.points), (vec![0], vec![2]));
    let shape = folder.read(|view| view.base_shape(0)).unwrap().unwrap();
    assert_eq!(shape.points, [0, 1, 2, 3, 4, 5, 6]);
    assert_eq!(shape.co[6], [-0.5, 0.0, 0.0]);

    // The left face split in two: both halves are of the selection.
    step(&folder, false, |model| {
        let mesh = &model.parts[0].mesh;
        let mut change = Change::none(mesh);
        let halves = [vec![0, 6, 1], vec![0, 1, 4, 3]];
        let corner = |point: u32| {
            let at = mesh.face(0).iter().position(|&p| p == point).unwrap() as u32;
            vec![(at, 1.0)] as Shares
        };
        let rest: Vec<Shares> = change.origin.corners.split_off(mesh.face(0).len());
        change.origin.corners = halves
            .iter()
            .flatten()
            .map(|&point| corner(point))
            .chain(rest)
            .collect();
        change.faces.splice(0..1, halves);
        change.keeps_faces.splice(0..1, [Some(0), None]);
        change.origin.faces.splice(0..1, [Some(0), Some(0)]);
        model.reshape(0, &change).unwrap();
    })
    .unwrap();
    assert_eq!(selections(&folder)["ring"].faces, [0, 2]);
}

#[test]
fn symmetry_is_turned_on_followed_and_undone() {
    let root = scratch("beside-symmetry");
    let folder = walls(&root);
    let before = files(&root);

    let reply = call(&root, "symmetry x --state 1 --json").unwrap();
    let found = &reply["symmetry"][0];
    assert_eq!(found["pairs"], 2, "{reply}");
    assert_eq!((&found["middle"], &found["alone"]), (&json!(2), &json!(0)));
    let symmetry = folder.read(|view| view.symmetry()).unwrap();
    assert_eq!(symmetry.plane(0).unwrap().axis, Axis::X);
    assert_eq!(symmetry.twin(0, 0), Some((0, 2)));
    assert_eq!(symmetry.twin(0, 1), Some((0, 1)));

    // The right side goes over to the left, and the middle stays on the plane.
    step(&folder, true, |model| {
        moved(2, [0.5, 0.25, 0.0])(model);
        moved(1, [0.25, 0.0, 0.125])(model);
    })
    .unwrap();
    let co = model(&folder).parts[0].mesh.co.clone();
    assert_eq!(co[0], [-1.5, 0.25, 0.0]);
    assert_eq!(co[2], [1.5, 0.25, 0.0]);
    assert_eq!(co[1], [0.0, 0.0, 0.125]);
    assert_eq!(co[3], wall().co[3]);

    // A locked twin refuses the whole change.
    select(&folder, "left", face(&[0], true));
    let said = step(&folder, true, moved(5, [0.5, 0.0, 0.0])).unwrap_err();
    assert!(said.contains("locked by left"), "{said}");
    step(&folder, false, moved(5, [0.5, 0.0, 0.0])).unwrap();
    select(&folder, "left", face(&[0], false));

    // A new point has no twin until the other side gets one too.
    step(&folder, false, cut_between(3, 4)).unwrap();
    let twin = |point| folder.read(|view| view.symmetry()).unwrap().twin(0, point);
    assert_eq!(twin(6), None);
    let second = model(&folder).parts[0].mesh.co.len();
    assert_eq!(second, 7);
    step(&folder, false, |model| {
        cut_between(4, 5)(model);
        // Where the image of the first new point is.
        let image = model.parts[0].mesh.co[6];
        model.parts[0].mesh.co[7] = [-image[0], image[1], image[2]];
    })
    .unwrap();
    assert_eq!((twin(6), twin(7)), (Some((0, 7)), Some((0, 6))));

    let off = format!("symmetry none wall --state {}", state(&folder));
    call(&root, &off).unwrap();
    assert!(!root.join("work/symmetry.json").exists());
    assert!(!root.join("work/symmetry/0.npz").exists());
    let edit = folder.edit(state(&folder), &mut |_| {}).unwrap();
    let steps = folder.read(|view| Ok(view.steps().len())).unwrap();
    edit.undo(steps, &mut |_| {}).unwrap();
    assert!(!root.join("work/symmetry.json").exists());
    assert_eq!(
        files(&root)["work/mesh/0/geometry.npz"],
        before["work/mesh/0/geometry.npz"]
    );
}

#[test]
fn the_twin_of_a_locked_edge_is_not_cut() {
    let root = scratch("beside-twin-lock");
    let folder = walls(&root);
    call(&root, "symmetry x --state 1").unwrap();
    // The left quad is locked; the edge 2-5 is the image of its edge 0-3.
    select(&folder, "left", face(&[0], true));
    let kept = files(&root);

    let line = format!("mesh cut wall --edge 2,5 --state {}", state(&folder));
    let words: Vec<String> = line.split_whitespace().map(String::from).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut context = Context::new(root.clone(), BTreeMap::new(), &mut out, &mut err);
    assert_eq!(run(&[SHARED, MESH], &words, &mut context), 1);
    let said = String::from_utf8_lossy(&err);
    assert!(said.contains("the twin of locked points"), "{said}");
    assert_eq!(files(&root), kept);
}

#[test]
fn a_twin_may_be_in_another_part() {
    let root = scratch("beside-pair");
    let mut made = Model::default();
    let quad = |x: f64| {
        let co = vec![
            [x, 0.0, 0.0],
            [x + 1.0, 0.0, 0.0],
            [x + 1.0, 0.0, 1.0],
            [x, 0.0, 1.0],
        ];
        Mesh::new(co, &[vec![0, 1, 2, 3]])
    };
    made.add_part("left", quad(-3.0));
    made.add_part("right", quad(2.0));
    let folder = Folder::create(&root, &made, &[], &mut |_| {}).unwrap();

    call(&root, "symmetry x left right --state 1").unwrap();
    let symmetry = folder.read(|view| view.symmetry()).unwrap();
    assert_eq!(symmetry.twin(0, 0), Some((1, 1)));
    assert_eq!(symmetry.twin(1, 1), Some((0, 0)));

    step(&folder, true, moved(0, [-0.5, 0.0, 0.0])).unwrap();
    assert_eq!(model(&folder).parts[1].mesh.co[1], [3.5, 0.0, 0.0]);
}

#[test]
fn the_parts_are_kept_as_they_came_in() {
    let root = scratch("beside-opened");
    let folder = walls(&root);
    let record = fs::read(root.join("work/opened/0.npz")).unwrap();
    step(&folder, false, cut_between(0, 1)).unwrap();
    step(&folder, false, |model| {
        model.parts[0].place.translation = [1.0, 0.0, 0.0];
        model.add_part("made", wall());
    })
    .unwrap();

    let (now, opened) = folder
        .read(|view| Ok((view.model()?, view.load_opened()?)))
        .unwrap();
    let opened = opened(&now).unwrap();
    assert_eq!(opened.parts.len(), 1);
    assert_eq!(opened.parts[0].mesh, wall());
    assert_eq!(opened.parts[0].place.translation, [0.0; 3]);
    assert_eq!(fs::read(root.join("work/opened/0.npz")).unwrap(), record);
}

#[test]
fn the_reference_moves_without_being_stored_again() {
    let root = scratch("beside-reference");
    let folder = walls(&root);
    assert!(folder.read(|view| view.reference()).unwrap().is_none());

    let reference = modelique_core::reference::Reference::of(&model(&folder));
    keep(&folder, |edit| edit.put_reference(&reference).unwrap());
    let stored = fs::read(root.join("work/target/geometry.npz")).unwrap();
    let pose = Pose {
        size: 2.0,
        shift: [0.0, 0.0, 1.0],
        ..Pose::default()
    };
    keep(&folder, |edit| edit.put_reference_pose(pose).unwrap());
    assert_eq!(
        fs::read(root.join("work/target/geometry.npz")).unwrap(),
        stored
    );
    let found = folder.read(|view| view.reference()).unwrap().unwrap();
    assert_eq!(found.pose, pose);
    assert_eq!(found.posed()[0], [-2.0, 0.0, 1.0]);
}

#[test]
fn the_front_and_the_marks_are_kept() {
    let root = scratch("beside-front");
    let folder = walls(&root);
    let front = || folder.read(|view| view.shaping()?.front()).unwrap();
    assert_eq!(front(), Front::NegativeY);
    keep(&folder, |edit| {
        let mut shaping = edit.shaping().unwrap();
        shaping.set_front(Front::PositiveX);
        edit.put_shaping(&shaping).unwrap();
    });
    assert_eq!(front(), Front::PositiveX);

    // Marks belong to no state.
    let marks = MarkFile {
        legend: "red: flat".into(),
        states: vec![(
            "wall".into(),
            digest(&wall().co),
            Marks {
                dots: vec![(1, [255, 0, 0])],
                places: vec![(DVec3::X, "A".into(), [1, 2, 3])],
                ..Marks::default()
            },
        )],
    };
    let at = state(&folder);
    folder.put_marks("check", &marks).unwrap();
    assert_eq!(state(&folder), at);
    let written = fs::read(root.join("work/marks/check.json")).unwrap();
    assert_eq!(MarkFile::parse(&written, "check").unwrap(), marks);
}

#[test]
fn a_pixel_is_traced_back_while_the_picture_is_current() {
    let root = scratch("beside-pick");
    let folder = walls(&root);
    let now = model(&folder);
    let mut camera = Camera::new(0.0, 0.0, 100);
    camera.center = DVec3::new(0.0, 0.0, 0.5);
    camera.size = 2.0;
    let record = ViewRecord {
        state: 1,
        res: 100,
        panes: vec![Pane {
            left: 10,
            top: 0,
            on: On::Mesh,
            yaw: 0.0,
            pitch: 0.0,
            center: camera.center.to_array(),
            size: camera.size,
            parts: BTreeMap::from([("wall".into(), part_digest(&now, &now.parts[0]))]),
            reference: None,
        }],
    };
    let written = record.value().to_string();
    folder
        .put_aside("work/views/view.json", written.as_bytes())
        .unwrap();
    let record = folder.read(|view| view.view_record("view")).unwrap();

    let at = camera.project(DVec3::new(0.5, 0.0, 0.25));
    let (ray, pane) = record.pick([at.x + 10.0, at.y], &now, None).unwrap();
    assert_eq!(pane.on, On::Mesh);
    assert!((ray.direction - DVec3::Y).length() < 1e-12);
    assert!(ray.origin.y < 0.0);
    let reached = ray.origin + ray.direction * -ray.origin.y;
    assert!((reached - DVec3::new(0.5, 0.0, 0.25)).length() < 1e-9);
    assert!(record.pick([5.0, 5.0], &now, None).is_err());

    step(&folder, false, moved(0, [0.0, 1.0, 0.0])).unwrap();
    let said = record
        .pick([50.0, 50.0], &model(&folder), None)
        .unwrap_err();
    assert!(said.contains("draw it again"), "{said}");
}

#[test]
fn a_cut_of_a_test_mesh_is_noted_for_followers() {
    let root = scratch("beside-note");
    let folder = common::work(&root, "skirt");
    select(
        &folder,
        "edge",
        Selection {
            part: "skirt".into(),
            rim: vec![0, 1],
            ..Selection::default()
        },
    );
    step(&folder, false, |model| {
        let change = cut(&model.parts[0].mesh);
        model.reshape(0, &change).unwrap();
    })
    .unwrap();
    assert_eq!(selections(&folder)["edge"].rim, [0, 6, 1]);
}
