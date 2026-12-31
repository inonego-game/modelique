/* BLOCK_HEADER_BEGIN =======================================================================
File    : tangents.rs
Updated : 2026-12-30

# Description
Tangents of simple shapes whose answers are known by hand, and what is refused.

# Notes and constraints
NONE
========================================================================= BLOCK_HEADER_END */

use std::f32::consts::TAU;
use std::thread;

use modelique_mikktspace::{Error, Face, tangents};

// ============================================================
/// A shape as the arrays of its corners.
// ============================================================
#[derive(Default)]
struct Corners {
    places: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    faces: Vec<Face>,
}

impl Corners {
    // ----------------------------------------------------------------------
    /// A square in the XY plane, looking up, its left edge at `left`.
    // ----------------------------------------------------------------------
    fn square(&mut self, left: f32, uv: impl Fn(f32, f32) -> [f32; 2]) {
        let start = self.places.len() as u32;

        for (x, y) in [
            (left, 0.0),
            (left + 1.0, 0.0),
            (left + 1.0, 1.0),
            (left, 1.0),
        ] {
            self.places.push([x, y, 0.0]);
            self.normals.push([0.0, 0.0, 1.0]);
            self.uvs.push(uv(x, y));
        }

        self.faces
            .push(Face::Quad([start, start + 1, start + 2, start + 3]));
    }

    fn tangents(&self) -> Result<Vec<[f32; 4]>, Error> {
        tangents(&self.places, &self.normals, &self.uvs, &self.faces)
    }
}

fn close(found: [f32; 4], wanted: [f32; 4]) -> bool {
    found.iter().zip(wanted).all(|(a, b)| (a - b).abs() < 1e-5)
}

#[track_caller]
fn all(found: &[[f32; 4]], wanted: [f32; 4]) {
    assert!(
        found.iter().all(|&tangent| close(tangent, wanted)),
        "{wanted:?} {found:?}"
    );
}

#[test]
fn u_to_the_right_and_v_up_is_the_plain_case() {
    let mut shape = Corners::default();
    shape.square(0.0, |x, y| [x, y]);
    all(&shape.tangents().expect("tangents"), [1.0, 0.0, 0.0, 1.0]);
}

#[test]
fn a_turned_island_turns_its_tangents() {
    let mut shape = Corners::default();
    // u runs up the square and v to its left.
    shape.square(0.0, |x, y| [y, 1.0 - x]);
    all(&shape.tangents().expect("tangents"), [0.0, 1.0, 0.0, 1.0]);
}

#[test]
fn a_mirrored_island_keeps_its_own_way_beside_a_plain_one() {
    // Two squares that share an edge, as on the two sides of a body: the right one uses the same
    // picture mirrored, so places, normals and UVs are equal along the shared edge.
    let mut shape = Corners::default();
    shape.square(0.0, |x, y| [x, y]);
    shape.square(1.0, |x, y| [2.0 - x, y]);
    let found = shape.tangents().expect("tangents");

    // The sign makes sign * cross(normal, tangent) point to growing v, +Y, on both.
    all(&found[..4], [1.0, 0.0, 0.0, 1.0]);
    all(&found[4..], [-1.0, 0.0, 0.0, -1.0]);
}

#[test]
fn a_wrapped_cylinder_runs_around() {
    const AROUND: usize = 16;
    let mut shape = Corners::default();

    for i in 0..AROUND {
        let start = shape.places.len() as u32;

        for (at, up) in [(i, 0.0), (i + 1, 0.0), (i + 1, 1.0), (i, 1.0)] {
            let turn = (at % AROUND) as f32 / AROUND as f32 * TAU;
            shape.places.push([turn.cos(), turn.sin(), up]);
            shape.normals.push([turn.cos(), turn.sin(), 0.0]);
            shape.uvs.push([at as f32 / AROUND as f32, up]);
        }

        shape
            .faces
            .push(Face::Quad([start, start + 1, start + 2, start + 3]));
    }

    let found = shape.tangents().expect("tangents");

    for (at, (normal, tangent)) in shape.normals.iter().zip(&found).enumerate() {
        // Where the picture wraps round, a corner has a face on one side only.
        let u = shape.uvs[at][0];
        if u == 0.0 || u == 1.0 {
            continue;
        }

        // Between two faces the tangent is the true one, square to the normal and level.
        let wanted = [-normal[1], normal[0], 0.0, 1.0];
        assert!(
            close(*tangent, wanted),
            "corner {at}: {tangent:?} {wanted:?}"
        );
    }
}

// --------------------------------------------------------------------------------
/// The C code calls itself once for each face around a point, which would run
/// a small stack over.
// --------------------------------------------------------------------------------
#[test]
fn many_faces_around_one_point_are_taken_on_a_small_stack() {
    const AROUND: u32 = 3_000;
    let mut shape = Corners::default();

    for i in 0..AROUND {
        let start = shape.places.len() as u32;

        for at in [None, Some(i), Some(i + 1)] {
            let turn = at.map(|at| (at % AROUND) as f32 / AROUND as f32 * TAU);
            let [x, y] = turn.map_or([0.0, 0.0], |turn| [turn.cos(), turn.sin()]);
            shape.places.push([x, y, 0.0]);
            shape.normals.push([0.0, 0.0, 1.0]);
            shape.uvs.push([x, y]);
        }

        shape
            .faces
            .push(Face::Triangle([start, start + 1, start + 2]));
    }

    let found = thread::Builder::new()
        .stack_size(128 * 1024)
        .spawn(move || shape.tangents())
        .expect("a thread")
        .join()
        .expect("no panic");
    all(&found.expect("tangents"), [1.0, 0.0, 0.0, 1.0]);
}

#[test]
fn what_does_not_fit_is_refused() {
    let square = || {
        let mut shape = Corners::default();
        shape.square(0.0, |x, y| [x, y]);
        shape
    };

    let mut short = square();
    short.uvs.pop();
    assert_eq!(short.tangents(), Err(Error::Lengths));

    let mut past = square();
    past.faces.push(Face::Triangle([0, 1, 4]));
    assert_eq!(past.tangents(), Err(Error::NoSuchCorner { face: 1 }));

    for bad in [f32::NAN, f32::INFINITY, -1e30, 1e10] {
        let mut place = square();
        place.places[2][1] = bad;
        assert_eq!(
            place.tangents(),
            Err(Error::NotANumber { corner: 2 }),
            "{bad}"
        );

        let mut uv = square();
        uv.uvs[3][0] = bad;
        assert_eq!(uv.tangents(), Err(Error::NotANumber { corner: 3 }), "{bad}");
    }
}

#[test]
fn nothing_to_work_out_gives_plain_values() {
    let mut point = Corners::default();
    point.square(0.0, |x, y| [x, y]);
    point.places.fill([0.5, 0.5, 0.5]);
    all(&point.tangents().expect("tangents"), [1.0, 0.0, 0.0, 1.0]);

    assert_eq!(Corners::default().tangents(), Ok(Vec::new()));
}
