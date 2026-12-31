/* BLOCK_HEADER_BEGIN =======================================================================
File    : stood.rs
Updated : 2026-12-31

# Description
Fitting a part moves the reference to the part first. On the way out the part is put where the
reference was before, with its shape keys and normals turned as it is.

# Notes and constraints
Only the model that is written changes; the work folder keeps the part and the reference together.
========================================================================= BLOCK_HEADER_END */

use std::collections::HashSet;

use crate::camera::Front;
use crate::formats::{axes, in_world, normalized};
use crate::model::Model;
use crate::reference::Pose;
use crate::shaping::Shaping;
use crate::vec3::{add, cross, dot, sub};

// ================================================================================
/// What was done to the model, for a writer that keeps normals of its own and
/// for the answer.
// ================================================================================
#[derive(Default)]
pub(crate) struct PutBack {
    // ------------------------------------------------------------
    /// The parts that were moved as a whole.
    // ------------------------------------------------------------
    pub(crate) moved: HashSet<u32>,

    // ------------------------------------------------------------
    /// What to say.
    // ------------------------------------------------------------
    pub(crate) notes: Vec<String>,
}

// --------------------------------------------------------------------------------
/// Puts the parts that were fitted where the reference stood before it was
/// moved to them.
// --------------------------------------------------------------------------------
pub(crate) fn put_back(model: &mut Model, shaping: &Shaping) -> Result<PutBack, String> {
    let mut out = PutBack::default();
    let mut moved = Vec::new();
    let mut turned = None;
    for at in 0..model.parts.len() {
        let part = &model.parts[at];
        let Some(pose) = shaping.stood(part.id()) else {
            continue;
        };
        let origin = in_world(model, part, [0.0; 3]);
        let [x, y, z] = axes(model, part);
        let size = dot(x, cross(y, z));
        if size == 0.0 || !size.is_finite() || pose.size <= 0.0 {
            continue;
        }

        // The rows of the inverse of the matrix whose columns are the axes of the part.
        let inverse = [cross(y, z), cross(z, x), cross(x, y)].map(|row| row.map(|v| v / size));
        let local = |world: [f64; 3]| inverse.map(|row| dot(row, world));
        let along = |v: [f64; 3]| [0, 1, 2].map(|i| x[i] * v[0] + y[i] * v[1] + z[i] * v[2]);
        let back = |way: [f64; 3]| unturned(&pose, way).map(|v| v / pose.size);
        let points: Vec<[f64; 3]> = part
            .mesh
            .co
            .iter()
            .map(|&p| {
                let world = sub(in_world(model, part, p), pose.shift);
                local(sub(back(world), origin))
            })
            .collect();
        let offsets = |d: [f32; 3]| {
            let turned = local(back(along(d.map(f64::from))));
            turned.map(|v| v as f32)
        };
        // Normals go the other way round through what stretches the part.
        let looks = |n: [f64; 3]| {
            let out = [0, 1, 2].map(|i| (0..3).map(|k| inverse[k][i] * n[k]).sum::<f64>());
            let out = unturned(&pose, out);
            [dot(x, out), dot(y, out), dot(z, out)]
        };

        let name = part.name.clone();
        let id = part.id();
        let part = &mut model.parts[at];
        part.mesh.co = points;
        for shape in &mut part.mesh.shapes {
            for delta in &mut shape.delta {
                *delta = offsets(*delta);
            }
        }
        for normal in part.mesh.normal.iter_mut().flatten() {
            let turned = normalized(looks(normal.map(f64::from)));
            *normal = turned.map(|v| v as f32);
        }
        out.moved.insert(id);
        moved.push(name);
        turned = Some(pose);
    }

    let Some(pose) = turned else {
        return Ok(out);
    };
    out.notes.push(format!(
        "{} is put where the reference stood before mold fit moved it to the mesh",
        moved.join(", ")
    ));
    let front = shaping.front()?;
    let now = unturned(&pose, front.facing());
    let nearest = Front::NAMES
        .into_iter()
        .filter_map(Front::parse)
        .max_by(|&a, &b| dot(a.facing(), now).total_cmp(&dot(b.facing(), now)));
    if let Some(nearest) = nearest.filter(|&side| side != front) {
        let side = nearest.name();
        out.notes.push(format!(
            "its front is {side} there; say so after opening it again: modelique mesh front {side}"
        ));
    }

    Ok(out)
}

// A direction with the turn of a pose taken out of it.
fn unturned(pose: &Pose, v: [f64; 3]) -> [f64; 3] {
    // The rows of the turn are the columns of the way back.
    let [a, b, c] = pose.turn;
    add(
        add(a.map(|x| x * v[0]), b.map(|x| x * v[1])),
        c.map(|x| x * v[2]),
    )
}
