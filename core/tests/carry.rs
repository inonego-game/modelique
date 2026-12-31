/* BLOCK_HEADER_BEGIN =======================================================================
File    : carry.rs
Updated : 2026-12-30

# Description
Values come along when a mesh changes, and numbers stay.
========================================================================= BLOCK_HEADER_END */

mod common;

use common::{cut, grid, model};
use modelique_core::carry::{Change, Lost, Origin};
use modelique_core::mesh::{Domain, Mesh, Values};

fn values<'a>(mesh: &'a Mesh, name: &str) -> &'a Values {
    &mesh
        .attributes
        .iter()
        .find(|attribute| attribute.name == name)
        .unwrap()
        .values
}

#[test]
fn a_change_that_changes_nothing_keeps_every_array() {
    let mut model = model("skirt");
    let before = model.clone();
    let lost = model.reshape(0, &Change::none(&grid())).unwrap();
    assert!(lost.is_empty(), "{lost:?}");
    assert_eq!(model, before);
}

#[test]
fn a_cut_edge_passes_everything_on() {
    let mut model = model("skirt");
    let lost = model.reshape(0, &cut(&grid())).unwrap();
    assert!(lost.is_empty(), "{lost:?}");
    let mesh = &model.parts[0].mesh;

    assert_eq!(mesh.point_id, [0, 1, 2, 3, 4, 5, 6]);
    assert_eq!(mesh.face_id, [0, 1]);
    assert_eq!(mesh.face(0), [0, 6, 1, 4, 3]);
    assert_eq!(mesh.co[6], [0.5, 0.0, 0.05]);
    assert_eq!(mesh.slot, [0, 1]);
    assert_eq!(mesh.smooth, [true, false]);
    assert_eq!(mesh.uvs[0].at[1], [0.25, 0.0]);
    assert_eq!(
        *values(mesh, "crease"),
        Values::F32(vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 0.5])
    );
    assert_eq!(*values(mesh, "kind"), Values::U32(vec![7, 9]));
    let Values::U8(color) = values(mesh, "color") else {
        panic!("colours stay bytes")
    };
    assert_eq!(color[4..8], [16, 24, 32, 40]);

    // Both halves of the cut edge are what the edge was: not a seam here, and the seam 1-4 stays one.
    assert_eq!(mesh.edges[..2], [[0, 6], [6, 1]]);
    let Values::Bool(seam) = values(mesh, "seam") else {
        panic!("seams stay switches")
    };
    let seams: Vec<[u32; 2]> = mesh
        .edges
        .iter()
        .zip(seam)
        .filter(|e| *e.1)
        .map(|e| *e.0)
        .collect();
    assert_eq!(seams, [[1, 4]]);

    // Weights of 0 and 1 are both all on the hip.
    let weights = mesh.weights.as_ref().unwrap();
    assert_eq!(weights.joints[12..14], [0, -1]);
    assert_eq!(weights.weights[12..14], [1.0, 0.0]);
    assert_eq!(mesh.shapes[0].at, [1, 4, 6]);
    assert_eq!(mesh.shapes[0].delta[2], [0.0, 0.0, 0.5]);

    let origin = model.parts[0].origin.as_ref().unwrap();
    assert_eq!(origin.points[6], vec![(0, 0.5), (1, 0.5)]);
}

#[test]
fn mixed_points_keep_every_group_and_origins_chain() {
    let mut model = model("skirt");
    let mesh = grid();
    // The new point is between point 2, half hip and half knee, and point 4, a quarter knee and the rest toe.
    let mut change = Change::none(&mesh);
    change.co.push([1.5, 0.5, 0.0]);
    change.keeps_points.push(None);
    change.origin.points.push(vec![(2, 1.0), (4, 1.0)]);
    assert!(model.reshape(0, &change).unwrap().is_empty());

    let weights = model.parts[0].mesh.weights.clone().unwrap();
    let row = 6 * weights.width;
    assert_eq!(weights.width, 3);
    assert_eq!(weights.joints[row..], [1, 2, 0]);
    assert_eq!(weights.weights[row..], [0.375, 0.375, 0.25]);

    // A second step from the new point: the origin still says where in the file it is from.
    let mesh = model.parts[0].mesh.clone();
    let mut change = Change::none(&mesh);
    change.co.push([0.0; 3]);
    change.keeps_points.push(None);
    change.origin.points.push(vec![(6, 0.5), (2, 0.5)]);
    model.reshape(0, &change).unwrap();
    assert_eq!(
        model.parts[0].origin.as_ref().unwrap().points[7],
        vec![(2, 0.75), (4, 0.25)]
    );
    assert_eq!(model.parts[0].mesh.point_id[7], 7);
}

#[test]
fn what_cannot_come_along_is_told() {
    let mut model = model("skirt");
    let mesh = grid();
    // The second face goes, and a triangle is made where nothing was, on a point from nowhere.
    let change = Change {
        co: [mesh.co.clone(), vec![[0.0, 2.0, 0.0]]].concat(),
        faces: vec![mesh.face(0).to_vec(), vec![3, 4, 6]],
        keeps_points: (0..6).map(Some).chain([None]).collect(),
        keeps_faces: vec![Some(0), None],
        origin: Origin {
            points: (0..6).map(|i| vec![(i, 1.0)]).chain([vec![]]).collect(),
            faces: vec![Some(0), None],
            corners: (0..4)
                .map(|i| vec![(i, 1.0)])
                .chain([vec![], vec![], vec![]])
                .collect(),
        },
    };
    let lost = model.reshape(0, &change).unwrap();
    let has = |what: &str, domain: Domain, count: usize| {
        assert!(
            lost.contains(&Lost {
                what: what.into(),
                domain,
                count
            }),
            "{what} {count}: {lost:?}"
        );
    };
    has("UV set UVMap", Domain::Corner, 3);
    has("attribute crease", Domain::Point, 1);
    has("weights", Domain::Point, 1);
    has("shape key smile", Domain::Point, 1);
    has("material slot and shading", Domain::Face, 1);
    assert_eq!(model.parts[0].mesh.face_id, [0, 2]);
    assert_eq!(model.parts[0].mesh.point_id[6], 6);
}

#[test]
fn a_seam_whose_edge_goes_is_told() {
    let mut model = model("skirt");
    let mesh = grid();
    // The two quads become one face of six corners: the seam between them is gone.
    let points = [0, 1, 2, 5, 4, 3];
    let change = Change {
        co: mesh.co.clone(),
        faces: vec![points.to_vec()],
        keeps_points: (0..6).map(Some).collect(),
        keeps_faces: vec![Some(0)],
        origin: Origin {
            points: Origin::identity(&mesh).points,
            faces: vec![Some(0)],
            corners: [0, 1, 5, 6, 2, 3]
                .iter()
                .map(|&corner| vec![(corner, 1.0)])
                .collect(),
        },
    };
    let lost = model.reshape(0, &change).unwrap();
    assert_eq!(
        lost,
        [Lost {
            what: "attribute seam".into(),
            domain: Domain::Edge,
            count: 1
        }]
    );
}

#[test]
fn a_wrong_change_changes_nothing() {
    let mut model = model("skirt");
    let before = model.clone();
    let mut twice = cut(&grid());
    twice.keeps_points[6] = Some(0);
    assert!(model.reshape(0, &twice).is_err());
    let mut outside = cut(&grid());
    outside.faces[0][0] = 99;
    assert!(model.reshape(0, &outside).is_err());
    assert_eq!(model, before);
}

#[test]
fn merging_two_points_keeps_the_marks_of_the_edges_that_are_left() {
    let mut mesh = grid();
    let Values::Bool(seam) = &mut mesh.attributes[0].values else {
        panic!("seams are switches")
    };
    // Edges 1-4 and 2-5: the first is left as it was, the second then ends at the merged point.
    seam.clear();
    seam.extend([false, true, false, false, false, true, false]);
    let mut model = model("skirt");
    model.part_mut(0).unwrap().mesh = mesh.clone();

    // Point 2 goes into point 1.
    let mut change = Change::none(&mesh);
    change.co.remove(2);
    change.keeps_points = vec![Some(0), Some(1), Some(3), Some(4), Some(5)];
    change.faces = vec![vec![0, 1, 3, 2], vec![1, 4, 3]];
    change.origin.points = vec![
        vec![(0, 1.0)],
        vec![(1, 0.5), (2, 0.5)],
        vec![(3, 1.0)],
        vec![(4, 1.0)],
        vec![(5, 1.0)],
    ];
    change.origin.corners = [0, 1, 2, 3, 4, 6, 7]
        .map(|corner| vec![(corner, 1.0)])
        .to_vec();

    model.reshape(0, &change).unwrap();
    let mesh = &model.parts[0].mesh;
    let Values::Bool(seam) = values(mesh, "seam") else {
        panic!("seams stay switches")
    };
    let marked: Vec<[u32; 2]> = mesh
        .edges
        .iter()
        .zip(seam)
        .filter(|edge| *edge.1)
        .map(|edge| [edge.0[0].min(edge.0[1]), edge.0[0].max(edge.0[1])])
        .collect();
    assert_eq!(marked, [[1, 3], [1, 4]], "{:?}", mesh.edges);
}

// The marked edges of a part, each from its lower point to its higher.
fn seams(mesh: &Mesh) -> Vec<[u32; 2]> {
    let Values::Bool(seam) = values(mesh, "seam") else {
        panic!("seams stay switches")
    };
    let mut marked: Vec<[u32; 2]> = mesh
        .edges
        .iter()
        .zip(seam)
        .filter(|edge| *edge.1)
        .map(|edge| [edge.0[0].min(edge.0[1]), edge.0[0].max(edge.0[1])])
        .collect();
    marked.sort_unstable();
    marked
}

#[test]
fn points_merged_into_a_new_one_keep_the_marked_edge() {
    // Edge 2-5 ends at what points 1 and 2 become, which is neither of them any more.
    let mut mesh = grid();
    let Values::Bool(seam) = &mut mesh.attributes[0].values else {
        panic!("seams are switches")
    };
    seam.clear();
    seam.extend([false, false, false, false, false, true, false]);
    let mut model = model("skirt");
    model.part_mut(0).unwrap().mesh = mesh.clone();

    let mut change = Change::none(&mesh);
    change.co.remove(2);
    change.keeps_points = vec![Some(0), None, Some(3), Some(4), Some(5)];
    change.faces = vec![vec![0, 1, 3, 2], vec![1, 4, 3]];
    change.origin.points = vec![
        vec![(0, 1.0)],
        vec![(1, 0.5), (2, 0.5)],
        vec![(3, 1.0)],
        vec![(4, 1.0)],
        vec![(5, 1.0)],
    ];
    change.origin.corners = [0, 1, 2, 3, 4, 6, 7]
        .map(|corner| vec![(corner, 1.0)])
        .to_vec();

    model.reshape(0, &change).unwrap();
    assert_eq!(seams(&model.parts[0].mesh), [[1, 4]]);
}

#[test]
fn an_edge_that_is_new_does_not_take_a_mark() {
    // Edge 1-4 is marked. Point 0 becomes a mix of 0 and 1 while point 1 stays, and face 0 gets the edge 0-4.
    let mesh = grid();
    let mut model = model("skirt");
    let mut change = Change::none(&mesh);
    change.keeps_points[0] = None;
    change.origin.points[0] = vec![(0, 0.5), (1, 0.5)];
    change.faces[0] = vec![0, 1, 4];
    change.origin.corners = [0, 1, 2, 4, 5, 6, 7]
        .map(|corner| vec![(corner, 1.0)])
        .to_vec();

    model.reshape(0, &change).unwrap();
    assert_eq!(seams(&model.parts[0].mesh), [[1, 4]]);
}

#[test]
fn a_face_made_from_nothing_has_normals_of_its_own() {
    let mut model = model("skirt");
    let mut change = Change::none(&grid());
    change.faces.push(vec![3, 4, 1]);
    change.keeps_faces.push(None);
    change.origin.faces.push(None);
    change.origin.corners.extend([vec![], vec![], vec![]]);

    let lost = model.reshape(0, &change).unwrap();
    assert!(lost.iter().any(|lost| lost.what == "normals"), "{lost:?}");
    let normals = model.parts[0].mesh.normal.as_ref().unwrap();
    for normal in normals {
        let length = normal.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((length - 1.0).abs() < 1e-6, "{normal:?}");
    }
    assert_eq!(normals[0], [0.0, 0.0, 1.0]);
}
