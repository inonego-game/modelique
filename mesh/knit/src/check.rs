/* BLOCK_HEADER_BEGIN =======================================================================
File    : check.rs
Updated : 2026-12-31

# Description
What has to be true of faces that were made from a plan, and of a mesh with other rows. If it is
not, nothing is written, as no later step would find out.

# Notes and constraints
Nothing here changes anything; it only refuses.
========================================================================= BLOCK_HEADER_END */

use std::collections::{HashMap, HashSet};

use modelique_mesh::faces::Joints;
use modelique_mesh::mesh::{Edge, Mesh, key, steps};
use modelique_mesh::rebuild::Rebuilt;
use modelique_mesh::working::Working;

use crate::count::Laid;
use crate::fill::Woven;
use crate::line::Piece;

// ----------------------------------------------------------------------
/// How many faces are made at once at most. They take up to 1 GB.
// ----------------------------------------------------------------------
const MOST: usize = 500_000;

// ------------------------------------------------------------
/// Refuses so many new faces before any of them is made.
// ------------------------------------------------------------
pub fn few_enough(faces: usize) -> Result<(), String> {
    match faces <= MOST {
        true => Ok(()),
        false => Err(format!(
            "this would make {faces} faces or more, and {MOST} is the most at once"
        )),
    }
}

// ----------------------------------------------------------------------
/// Looks at the new faces of a mesh that is about to be rebuilt.
// ----------------------------------------------------------------------
pub fn look(
    working: &Working,
    parts: &[Laid],
    woven: &Woven,
    rebuilt: &Rebuilt,
) -> Result<(), String> {
    let fresh = |f: &usize| rebuilt.faces_from[*f].is_none();
    let new: Vec<&Vec<usize>> = (0..rebuilt.faces.len())
        .filter(fresh)
        .map(|f| &rebuilt.faces[f])
        .collect();
    if let Some(face) = new
        .iter()
        .find(|face| face.len() != 4 || face.iter().collect::<HashSet<_>>().len() != 4)
    {
        return Err(wrong(&format!(
            "{face:?} would be no face with four corners"
        )));
    }
    for (v, to) in rebuilt.points_to.iter().enumerate() {
        if to.is_some_and(|to| rebuilt.co[to] != working.co[v]) {
            return Err(wrong(&format!("the point {v} would move")));
        }
    }

    // One half is enough, as the other one is its image. Its points have the numbers that they were made with.
    let mut faces_at: HashMap<Edge, usize> = HashMap::new();
    for (a, b) in woven
        .faces
        .iter()
        .flat_map(|part| &part.1)
        .flat_map(|face| steps(face, true))
    {
        *faces_at.entry(key(a, b)).or_default() += 1;
    }
    let sides: HashSet<Edge> = parts
        .iter()
        .flat_map(Laid::pieces)
        .filter_map(|piece: Piece| woven.made.pieces.get(&piece))
        .flat_map(|points| steps(points, false))
        .map(|(a, b)| key(a, b))
        .collect();
    if let Some((edge, _)) = faces_at
        .iter()
        .find(|(edge, count)| **count == 1 && !sides.contains(edge))
    {
        return Err(wrong(&format!(
            "there would be a hole at the edge {edge:?}, where the plan has none"
        )));
    }
    let stops: HashSet<usize> = woven.made.seats.values().copied().collect();
    let mut around: HashMap<usize, (usize, bool)> = HashMap::new();
    for (&(a, b), &count) in &faces_at {
        for v in [a, b] {
            let own = around.entry(v).or_insert((0, false));
            *own = (own.0 + 1, own.1 || count == 1);
        }
    }
    let pole =
        |(v, (edges, open)): &(&usize, &(usize, bool))| !*open && *edges != 4 && !stops.contains(v);
    match around.iter().find(pole) {
        Some((v, (edges, _))) => Err(wrong(&format!(
            "{edges} edges would meet at the point {v}, which is not in the plan"
        ))),
        None => Ok(()),
    }
}

// --------------------------------------------------------------------------------
/// Looks at a mesh with a row of faces more or fewer, which has so many more
/// open edges by that. What is wrong is said of the row.
// --------------------------------------------------------------------------------
pub fn changed(working: &Working, rebuilt: &Rebuilt, open: isize) -> Result<(), String> {
    keeps(working, rebuilt, open)?;
    let counts = |mesh: &Mesh| {
        let mut counts: Vec<usize> = poles(mesh).map(|v| mesh.neighbors[v].len()).collect();
        counts.sort_unstable();
        counts
    };
    if counts(&working.mesh) != counts(&Mesh::new(rebuilt.faces.clone(), rebuilt.co.len())) {
        return Err("would change the poles beside it".into());
    }
    Ok(())
}

// --------------------------------------------------------------------------------
/// The same for a row along a line, where no poles come but at the points in
/// `turns`.
// --------------------------------------------------------------------------------
pub fn widened(
    working: &Working,
    rebuilt: &Rebuilt,
    open: isize,
    turns: &[usize],
) -> Result<(), String> {
    keeps(working, rebuilt, open)?;
    let (before, after) = (
        &working.mesh,
        Mesh::new(rebuilt.faces.clone(), rebuilt.co.len()),
    );
    let was = |v: usize| v < before.count && before.neighbors[v].len() == after.neighbors[v].len();
    let turns: HashSet<usize> = turns.iter().copied().collect();
    match poles(&after).find(|&v| !turns.contains(&v) && !was(v)) {
        Some(v) => Err(format!(
            "would make a pole at #{v}, where it goes straight on"
        )),
        None => Ok(()),
    }
}

// ------------------------------------------------------------
/// What is true of every other row.
// ------------------------------------------------------------
fn keeps(working: &Working, rebuilt: &Rebuilt, open: isize) -> Result<(), String> {
    let mut points = vec![0; rebuilt.co.len()];
    rebuilt
        .points_to
        .iter()
        .flatten()
        .for_each(|&w| points[w] += 1);
    let away = |v: usize| {
        rebuilt.points_to[v].is_none_or(|w| {
            points[w] == 1
                && (rebuilt.co[w] != working.co[v] || rebuilt.shape[w] != working.shape[v])
        })
    };
    if (0..working.co.len()).any(away) {
        return Err("would move points that are not in it".into());
    }
    let odd = |faces: &[Vec<usize>]| faces.iter().filter(|face| face.len() != 4).count();
    if odd(&rebuilt.faces) != odd(&working.faces) {
        return Err("would leave faces without four sides".into());
    }
    let [before, after] = [&working.faces, &rebuilt.faces].map(|faces| Joints::new(faces));
    if after.crowded.len() > before.crowded.len() || after.against.len() > before.against.len() {
        return Err("would leave more than two faces at an edge".into());
    }
    if after.open.len() as isize != before.open.len() as isize + open {
        return Err("would open or close a hole".into());
    }
    Ok(())
}

// ------------------------------------------------------------
/// The points inside the mesh where not four edges meet.
// ------------------------------------------------------------
fn poles(mesh: &Mesh) -> impl Iterator<Item = usize> {
    (0..mesh.count).filter(|&v| !mesh.boundary[v] && !matches!(mesh.neighbors[v].len(), 0 | 4))
}

fn wrong(what: &str) -> String {
    format!("nothing was changed: {what}")
}
