/* BLOCK_HEADER_BEGIN =======================================================================
File    : lib.rs
Updated : 2026-12-30

# Description
Tangents for normal maps as MikkTSpace defines them, which Blender and many engines share. The
work is done by the original C code; this crate is a safe way into it.

# Notes and constraints
vendor/mikktspace.c and vendor/mikktspace.h are the sources of github.com/mmikk/MikkTSpace at
commit 3e895b49d05ea07e4c2133156cfa94369e19e409, unchanged, under the zlib licence written at
their top. All `unsafe` of this workspace's use of them is in this file.
========================================================================= BLOCK_HEADER_END */

use std::collections::HashMap;
use std::ffi::{c_int, c_void};
use std::fmt;
use std::thread;

// --------------------------------------------------------------------------------
/// The most faces in one call, so that the 32 bit numbers of the C code hold.
// --------------------------------------------------------------------------------
const MOST_FACES: usize = 1 << 26;

// --------------------------------------------------------------------------------
/// The largest number taken, so that what the C code forms of places and
/// UVs stays finite: it squares products of a difference of each.
// --------------------------------------------------------------------------------
const LARGEST: f32 = 1e9;

// ------------------------------------------------------------
/// What a corner gets that nothing can be worked out for.
// ------------------------------------------------------------
const PLAIN: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

// --------------------------------------------------------------------------------
/// The C code follows the faces around a point by calling itself. Up to
/// so many triangles at one point fit any thread's stack.
// --------------------------------------------------------------------------------
const SHALLOW: usize = 512;

// --------------------------------------------------------------------------------
/// The stack set aside for each of those calls, several times what one
/// takes.
// --------------------------------------------------------------------------------
const PER_CALL: usize = 512;

// ======================================================================
/// One face: its corners in order, as indices into the arrays.
// ======================================================================
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Face {
    Triangle([u32; 3]),
    Quad([u32; 4]),
}

impl Face {
    // ------------------------------------------------------------
    /// The corners in order.
    // ------------------------------------------------------------
    pub fn corners(&self) -> &[u32] {
        match self {
            Face::Triangle(corners) => corners,
            Face::Quad(corners) => corners,
        }
    }
}

// ============================================================
/// Why no tangents were worked out.
// ============================================================
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    // ----------------------------------------------------------------------
    /// The arrays of places, normals and UVs differ in length.
    // ----------------------------------------------------------------------
    Lengths,
    // ------------------------------------------------------------
    /// A face names a corner past the end of the arrays.
    // ------------------------------------------------------------
    NoSuchCorner { face: usize },
    // ----------------------------------------------------------------------
    /// A number of this corner is not finite, or beyond any use.
    // ----------------------------------------------------------------------
    NotANumber { corner: usize },
    // ----------------------------------------------------------------------
    /// More faces than one call takes.
    // ----------------------------------------------------------------------
    TooMany,
    // ----------------------------------------------------------------------
    /// The library gave up, which it does when it gets no memory.
    // ----------------------------------------------------------------------
    Failed,
}

impl fmt::Display for Error {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Lengths => write!(out, "places, normals and UVs differ in number"),
            Error::NoSuchCorner { face } => {
                write!(out, "face {face} names a corner that is not there")
            }
            Error::NotANumber { corner } => {
                write!(
                    out,
                    "corner {corner} has a number that is none or too large"
                )
            }
            Error::TooMany => write!(out, "there are more than {MOST_FACES} faces"),
            Error::Failed => write!(out, "MikkTSpace ran out of memory"),
        }
    }
}

impl std::error::Error for Error {}

// --------------------------------------------------------------------------------
/// The tangent of each corner of each face, in the order of the faces and
/// their corners.
///
/// The arrays hold the values of the corners. Each tangent is `[x, y, z, sign]`, where the
/// bitangent is `sign * cross(normal, tangent)` and points towards growing v of the given UVs. So
/// for a normal map with +Y up, v has to grow towards the top of the picture: UVs of the work
/// folder, whose v runs down, are given as `[u, 1 - v]`.
///
/// # Errors
///
/// [`Error`] when the arrays do not fit together or hold what is no number.
// --------------------------------------------------------------------------------
pub fn tangents(
    places: &[[f32; 3]],
    normals: &[[f32; 3]],
    uvs: &[[f32; 2]],
    faces: &[Face],
) -> Result<Vec<[f32; 4]>, Error> {
    if places.len() != normals.len() || places.len() != uvs.len() {
        return Err(Error::Lengths);
    }

    if faces.len() > MOST_FACES {
        return Err(Error::TooMany);
    }

    let usable = |values: &[f32]| values.iter().all(|v| v.abs() <= LARGEST);
    let mut starts = Vec::with_capacity(faces.len());
    let mut total = 0;
    let mut first = None;
    let mut apart = false;

    for (face, shape) in faces.iter().enumerate() {
        starts.push(total);
        total += shape.corners().len();

        for &corner in shape.corners() {
            let corner = corner as usize;
            let Some(place) = places.get(corner) else {
                return Err(Error::NoSuchCorner { face });
            };

            // A NaN is not at most anything, so it is refused here as well.
            if !(usable(place) && usable(&normals[corner]) && usable(&uvs[corner])) {
                return Err(Error::NotANumber { corner });
            }

            apart |= *first.get_or_insert(place) != place;
        }
    }

    let mut out = vec![PLAIN; total];

    // With every corner at one point the C code divides nothing by nothing; there is nothing to work out.
    if !apart {
        return Ok(out);
    }

    let mesh = Given {
        places,
        normals,
        uvs,
        faces,
        starts: &starts,
        out: &mut out,
        missed: false,
    };

    match on_enough_stack(mesh) {
        false => Err(Error::Failed),
        true => Ok(out),
    }
}

// --------------------------------------------------------------------------------
/// Runs the C code, on a thread of its own where many faces meet at a point.
/// False when it gave up or no such thread could be had.
// --------------------------------------------------------------------------------
fn on_enough_stack(mesh: Given) -> bool {
    let deepest = most_at_a_point(mesh.places, mesh.faces);

    if deepest <= SHALLOW {
        return call(mesh);
    }

    thread::scope(|scope| {
        let thread = thread::Builder::new()
            .name("mikktspace".to_string())
            .stack_size((1 << 20) + deepest * PER_CALL)
            .spawn_scoped(scope, || call(mesh));
        thread.ok().and_then(|thread| thread.join().ok()) == Some(true)
    })
}

// ------------------------------------------------------------
/// The most triangles that have a corner at one place.
// ------------------------------------------------------------
fn most_at_a_point(places: &[[f32; 3]], faces: &[Face]) -> usize {
    let mut at: HashMap<[u32; 3], usize> = HashMap::new();

    for face in faces {
        for &corner in face.corners() {
            // Adding nothing makes -0 the 0 that the C code takes it for.
            let place = places[corner as usize].map(|v| (v + 0.0).to_bits());
            *at.entry(place).or_default() += face.corners().len() - 2;
        }
    }

    at.into_values().max().unwrap_or(0)
}

// ------------------------------------------------------------
/// The call into the C code. False when it gave up.
// ------------------------------------------------------------
fn call(mut mesh: Given) -> bool {
    let interface = Interface {
        num_faces,
        num_corners,
        place,
        normal,
        uv,
        set_basic,
        set_full: None,
    };
    let context = Context {
        interface: &interface,
        data: (&raw mut mesh).cast(),
    };

    // SAFETY: the context points at an interface and at data that both live through the call, the two structures are
    // laid out as mikktspace.h declares them, and every index the library asks about comes from the counts that
    // `num_faces` and `num_corners` give, which the checks of `tangents` made fit the arrays.
    let done = unsafe { generate_default(&context) != 0 };
    done && !mesh.missed
}

// region: The C side

// ============================================================
/// What the callbacks read and write.
// ============================================================
struct Given<'a> {
    places: &'a [[f32; 3]],
    normals: &'a [[f32; 3]],
    uvs: &'a [[f32; 2]],
    faces: &'a [Face],
    // Where the corners of each face begin in `out`.
    starts: &'a [usize],
    out: &'a mut [[f32; 4]],
    // Whether the library asked about a face that is not there.
    missed: bool,
}

// ============================================================
/// SMikkTSpaceInterface.
// ============================================================
#[repr(C)]
struct Interface {
    num_faces: unsafe extern "C" fn(*const Context) -> c_int,
    num_corners: unsafe extern "C" fn(*const Context, c_int) -> c_int,
    place: unsafe extern "C" fn(*const Context, *mut f32, c_int, c_int),
    normal: unsafe extern "C" fn(*const Context, *mut f32, c_int, c_int),
    uv: unsafe extern "C" fn(*const Context, *mut f32, c_int, c_int),
    set_basic: unsafe extern "C" fn(*const Context, *const f32, f32, c_int, c_int),
    set_full: Option<
        unsafe extern "C" fn(*const Context, *const f32, *const f32, f32, f32, c_int, c_int, c_int),
    >,
}

// ============================================================
/// SMikkTSpaceContext.
// ============================================================
#[repr(C)]
struct Context {
    interface: *const Interface,
    data: *mut c_void,
}

unsafe extern "C" {
    #[link_name = "genTangSpaceDefault"]
    fn generate_default(context: *const Context) -> c_int;
}

// ------------------------------------------------------------
/// The data of a call.
///
/// # Safety
///
/// `context` is the one `tangents` made, and nothing else holds its data.
// ------------------------------------------------------------
unsafe fn given<'a>(context: *const Context) -> &'a mut Given<'a> {
    // SAFETY: as the caller says; the library calls back on one thread and never from within a callback.
    unsafe { &mut *(*context).data.cast::<Given>() }
}

unsafe extern "C" fn num_faces(context: *const Context) -> c_int {
    // SAFETY: the library hands back the context it was given.
    unsafe { given(context) }.faces.len() as c_int
}

unsafe extern "C" fn num_corners(context: *const Context, face: c_int) -> c_int {
    // SAFETY: the library hands back the context it was given.
    unsafe { given(context) }.faces[face as usize]
        .corners()
        .len() as c_int
}

// --------------------------------------------------------------------------------
/// Writes the values of one corner of a face where the library wants them.
///
/// # Safety
///
/// As `given`, and `out` has room for `N` numbers.
// --------------------------------------------------------------------------------
unsafe fn hand<const N: usize>(
    context: *const Context,
    out: *mut f32,
    face: c_int,
    corner: c_int,
    of: impl FnOnce(&Given, usize) -> [f32; N],
) {
    // SAFETY: as the caller says.
    let given = unsafe { given(context) };
    let at = given
        .faces
        .get(face as usize)
        .and_then(|face| face.corners().get(corner as usize));
    // Without memory for its tables the library asks about face -1. It cannot be stopped from here and a panic would
    // end the process, so it gets zeros and the call counts as failed.
    let Some(&at) = at else {
        given.missed = true;
        // SAFETY: as below.
        unsafe { out.write_bytes(0, N) };
        return;
    };
    let values = of(given, at as usize);
    // SAFETY: the library gives an array of the size that mikktspace.h asks for, which is `N`.
    unsafe { out.copy_from_nonoverlapping(values.as_ptr(), N) };
}

unsafe extern "C" fn place(context: *const Context, out: *mut f32, face: c_int, corner: c_int) {
    // SAFETY: a place is three numbers.
    unsafe { hand(context, out, face, corner, |given, at| given.places[at]) };
}

unsafe extern "C" fn normal(context: *const Context, out: *mut f32, face: c_int, corner: c_int) {
    // SAFETY: a normal is three numbers.
    unsafe { hand(context, out, face, corner, |given, at| given.normals[at]) };
}

unsafe extern "C" fn uv(context: *const Context, out: *mut f32, face: c_int, corner: c_int) {
    // SAFETY: a UV is two numbers.
    unsafe { hand(context, out, face, corner, |given, at| given.uvs[at]) };
}

unsafe extern "C" fn set_basic(
    context: *const Context,
    tangent: *const f32,
    sign: f32,
    face: c_int,
    corner: c_int,
) {
    // SAFETY: the library hands back the context it was given, and a tangent is three numbers.
    let (given, tangent) = unsafe { (given(context), tangent.cast::<[f32; 3]>().read()) };
    let at = given.starts[face as usize] + corner as usize;
    given.out[at] = [tangent[0], tangent[1], tangent[2], sign];
}

// endregion: The C side

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_face_that_is_not_there_is_answered_and_noted() {
        let mut mesh = Given {
            places: &[],
            normals: &[],
            uvs: &[],
            faces: &[],
            starts: &[],
            out: &mut [],
            missed: false,
        };
        let context = Context {
            interface: std::ptr::null(),
            data: (&raw mut mesh).cast(),
        };
        let mut got = [1.0f32; 3];

        // SAFETY: the context points at the data, and `got` has room for the three numbers of a place.
        unsafe { place(&context, got.as_mut_ptr(), -1, 3) };

        assert_eq!(got, [0.0; 3]);
        assert!(mesh.missed);
    }
}
