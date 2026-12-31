/* BLOCK_HEADER_BEGIN =======================================================================
File    : mirror.rs
Updated : 2026-12-31

# Description
Making a half part whole.

# Notes and constraints
NONE
========================================================================= BLOCK_HEADER_END */

use modelique_core::mesh::{Attribute, Domain, Mesh, Mix, Shape, Values, Weights};
use modelique_core::mirror::Modifier;
use modelique_core::model::Model;
use modelique_core::select::Selection;
use modelique_core::symmetry::Axis;

// A half of two faces along the plane x = 0, and one face in that plane.
fn half() -> Model {
    let co = vec![
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 2.0, 0.0],
        [0.0, 2.0, 0.0],
        [0.0, 0.0, 1.0],
    ];
    let faces = [vec![0, 1, 2, 3], vec![3, 2, 4, 5], vec![0, 3, 6]];
    let mut mesh = Mesh::new(co, &faces);
    mesh.weights = Some(Weights {
        groups: vec!["arm.L".into(), "arm.R".into()],
        width: 1,
        joints: vec![0; 7],
        weights: vec![1.0; 7],
    });
    mesh.shapes = vec![Shape {
        name: "wide".into(),
        value: 0.0,
        at: vec![1],
        delta: vec![[0.5, 0.25, 0.0]],
    }];
    let mut model = Model::default();
    model.add_part("half", mesh);
    model
}

#[test]
fn a_half_becomes_whole_with_what_it_holds() {
    let mut model = half();
    let id = model.parts[0].id();
    let made = model.mirror(id, Axis::X, Modifier::default()).unwrap();
    model.check().unwrap();

    let mesh = &model.parts[0].mesh;
    // Three points are off the plane and get a twin; the face in the plane is gone.
    assert_eq!((mesh.co.len(), mesh.faces()), (10, 4));
    assert_eq!((made.points.len(), made.faces.len()), (3, 2));
    assert_eq!(made.dropped.len(), 1);
    assert_eq!(mesh.co[7], [-1.0, 0.0, 0.0]);
    // The new face is wound the other way, so both face the same side.
    assert_eq!(mesh.face(2), [0, 3, 8, 7]);

    let weights = mesh.weights.as_ref().unwrap();
    // A point on the plane is of both sides, so it needs a second place.
    assert_eq!(weights.width, 2);
    let of = |v: usize| {
        (
            &weights.joints[2 * v..][..2],
            &weights.weights[2 * v..][..2],
        )
    };
    assert_eq!(of(0), (&[0, 1][..], &[0.5, 0.5][..]));
    assert_eq!(of(1), (&[0, -1][..], &[1.0, 0.0][..]));
    assert_eq!(of(7), (&[1, -1][..], &[1.0, 0.0][..]));
    assert_eq!(mesh.shapes[0].at, [1, 7]);
    assert_eq!(mesh.shapes[0].delta[1], [-0.5, 0.25, 0.0]);

    // A rim that ends twice on the plane goes on across it and closes.
    let numbers = |of: &[usize]| of.iter().map(|&v| mesh.point_id[v]).collect::<Vec<_>>();
    let mut selection = Selection {
        part: "half".into(),
        faces: Vec::new(),
        points: numbers(&[1]),
        rim: numbers(&[0, 1, 2, 3]),
        closed: false,
        joints: Vec::new(),
        other_side: Vec::new(),
        locked: false,
        kept: Default::default(),
    };
    assert!(made.extend(&mut selection));
    assert!(selection.closed);
    assert_eq!(selection.rim, numbers(&[0, 1, 2, 3, 8, 7]));
    assert_eq!(selection.points, numbers(&[1, 7]));

    // A rim that ends on the plane and runs along it elsewhere would break there, so it stays.
    selection.rim = numbers(&[0, 3, 2]);
    selection.closed = false;
    let before = selection.clone();
    assert!(!made.extend(&mut selection));
    assert_eq!(selection, before);
}

#[test]
fn what_is_whole_is_not_mirrored_again() {
    let mut model = half();
    let id = model.parts[0].id();
    model.mirror(id, Axis::X, Modifier::default()).unwrap();
    let whole = model.clone();
    assert!(
        model
            .mirror(id, Axis::X, Modifier::default())
            .unwrap_err()
            .contains("no half")
    );
    assert_eq!(model, whole);
}

// A half of a roof with its ridge in the plane: two faces along it and one more below the first, with
// normals that lean to the side they are on.
fn roof(smooth: bool) -> Model {
    let co = vec![
        [0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 2.0, 0.0],
        [1.0, 0.0, -0.5],
        [1.0, 1.0, -0.5],
        [1.0, 2.0, -0.5],
        [1.0, -1.0, -0.5],
    ];
    let faces = [vec![0, 3, 4, 1], vec![1, 4, 5, 2], vec![0, 6, 3]];
    let mut mesh = Mesh::new(co, &faces);
    mesh.smooth = vec![smooth; 3];
    mesh.normal = Some(vec![[0.6, 0.0, 0.8]; 11]);
    // Sharp are the farther stretch of the ridge and the edge to the face below.
    mesh.edges = vec![[0, 1], [1, 2], [0, 3]];
    mesh.attributes = vec![Attribute {
        name: "sharp_edge".into(),
        domain: Domain::Edge,
        mix: Mix::Nearest,
        width: 1,
        values: Values::Bool(vec![false, true, true]),
    }];
    let mut model = Model::default();
    model.add_part("roof", mesh);
    model
}

// The normals at the corners of a point.
fn normals_at(mesh: &Mesh, point: u32) -> Vec<[f32; 3]> {
    let normals = mesh.normal.as_ref().unwrap();
    let corners = mesh.corners.iter().zip(normals);
    corners
        .filter(|(corner, _)| **corner == point)
        .map(|(_, &normal)| normal)
        .collect()
}

fn leaning(normal: &&[f32; 3]) -> bool {
    normal[0].abs() > 0.5
}

#[test]
fn normals_are_joined_where_the_surface_is_smooth_across_the_plane() {
    for smooth in [true, false] {
        let mut model = roof(smooth);
        let id = model.parts[0].id();
        model.mirror(id, Axis::X, Modifier::default()).unwrap();
        model.check().unwrap();
        let mesh = &model.parts[0].mesh;
        let kept = |point| normals_at(mesh, point).iter().filter(leaning).count();
        // The point between the two stretches reaches a smooth edge of the ridge on every face.
        assert_eq!(kept(1), if smooth { 0 } else { 4 });
        // At the first point the face below is behind a sharp edge, and keeps what it had.
        assert_eq!(normals_at(mesh, 0).len(), 4);
        assert_eq!(kept(0), if smooth { 2 } else { 4 });
        // The last point reaches only the sharp stretch.
        assert_eq!(kept(2), 2);
        // Off the plane nothing changes but the side.
        assert_eq!(kept(3), normals_at(mesh, 3).len());
    }
}

#[test]
fn faces_that_only_meet_at_a_point_of_the_plane_are_joined_when_nothing_is_sharp() {
    for flat_one in [false, true] {
        let co = vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [2.0, 0.0, 0.0],
        ];
        let mut mesh = Mesh::new(co, &[vec![0, 1, 2], vec![1, 3, 2]]);
        // A flat face anywhere keeps the two sides apart, as in Blender.
        mesh.smooth = vec![true, !flat_one];
        mesh.normal = Some(vec![[0.6, 0.0, 0.8]; 6]);
        let mut model = Model::default();
        model.add_part("tip", mesh);
        let id = model.parts[0].id();
        model.mirror(id, Axis::X, Modifier::default()).unwrap();
        model.check().unwrap();
        let found = normals_at(&model.parts[0].mesh, 0);
        assert_eq!(found.len(), 2);
        assert_eq!(
            found.iter().filter(leaning).count(),
            if flat_one { 2 } else { 0 }
        );
    }
}

#[test]
fn faces_that_a_file_shades_flat_stay_flat_across_the_plane() {
    // Two slopes with a hard edge between them that runs away from the plane, each with its own normal.
    let co = vec![
        [0.0, 0.0, 0.0],
        [1.0, -1.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, -1.0, 1.0],
        [0.0, -1.0, -1.0],
        [1.0, -2.0, -1.0],
    ];
    let mut mesh = Mesh::new(co, &[vec![0, 2, 3, 1], vec![0, 1, 5, 4]]);
    mesh.smooth = vec![true; 2];
    let of = |length: f32, normal: [f32; 3]| normal.map(|x| x / length);
    let up = of(2f32.sqrt(), [1.0, 1.0, 0.0]);
    let down = of(3f32.sqrt(), [1.0, 1.0, -1.0]);
    mesh.normal = Some([[up; 4], [down; 4]].concat());
    let mut model = Model::default();
    model.add_part("hinge", mesh);
    let id = model.parts[0].id();
    model.mirror(id, Axis::X, Modifier::default()).unwrap();
    model.check().unwrap();
    let normals = model.parts[0].mesh.normal.as_ref().unwrap();
    assert_eq!(normals.iter().filter(leaning).count(), 16);
}
