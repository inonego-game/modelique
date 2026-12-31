/* BLOCK_HEADER_BEGIN =======================================================================
File    : made.rs
Updated : 2026-12-31

# Description
What was made before, as the mesh has it now. The folder only keeps which faces each part has
and where its points are; the lines between are found again along the border of these faces, so
they stay true whatever was moved.

# Notes and constraints
Kept per selection: the points of the plan, how the faces are wound, and which are lines.
========================================================================= BLOCK_HEADER_END */

use std::collections::{HashMap, HashSet};

use modelique_mesh::edit::Editing;
use modelique_mesh::mesh::steps;
use modelique_mesh::vec3::*;
use modelique_mesh::working::{Region, Working};

use crate::NAME;
use crate::line::{Lines, Pass, Piece, Sides, ends};
use crate::plan::number;

// --------------------------------------------------------------------------------
/// What is kept about a part beside its points: for each round of its sides
/// whether the faces are wound along it. No point can have this name.
// --------------------------------------------------------------------------------
const ALONG: &str = "wound along";

// --------------------------------------------------------------------------------
/// What is kept about a line, to tell it from a selection of the same name.
// --------------------------------------------------------------------------------
const LINE: &str = "line of the plan";

// ============================================================
/// What the parts that were made have.
// ============================================================
#[derive(Default, Clone)]
pub struct Made {
    // ------------------------------------------------------------
    /// The points that each piece has.
    // ------------------------------------------------------------
    pub pieces: HashMap<Piece, Vec<usize>>,

    // ------------------------------------------------------------
    /// The point that each point of the plan is.
    // ------------------------------------------------------------
    pub seats: HashMap<String, usize>,
}

// --------------------------------------------------------------------------------
/// Whether there is a part that was made by that name. A selection of someone
/// else by that name is refused.
// --------------------------------------------------------------------------------
pub fn has(working: &Working, part: &str) -> Result<bool, String> {
    free(working, part)?;
    if working.region(part).is_err() {
        return Ok(false);
    }
    if working.setting(NAME, part, ALONG).is_null() {
        return Err(format!(
            "there is a selection '{part}' that is not of the plan; drop it or call one of them otherwise"
        ));
    }
    Ok(true)
}

// What the plan makes takes the names of the plan, so another part may not have them.
fn free(working: &Working, name: &str) -> Result<(), String> {
    match working.held_elsewhere(name) {
        Some(other) => Err(format!(
            "there is a selection '{name}' on part {other}, and a name belongs to one part; drop it or call one of \
             them otherwise"
        )),
        None => Ok(()),
    }
}

// --------------------------------------------------------------------------------
/// The selection that has all faces that were made on the part that is worked
/// on: `knit`, or `knit.<part>` where another part has that name.
// --------------------------------------------------------------------------------
pub fn all(working: &Working) -> String {
    let part = working.parts().first().map(|part| part.name.as_str());
    let own = format!("{NAME}.{}", part.unwrap_or_default());
    match working.region(&own).is_ok() || working.held_elsewhere(NAME).is_some() {
        true => own,
        false => NAME.into(),
    }
}

// --------------------------------------------------------------------------------
/// Whether a part that was made has this point of the plan, or one across from
/// it on a band.
// --------------------------------------------------------------------------------
pub fn has_point(working: &Working, part: &str, name: &str) -> bool {
    let is = |own: &str| {
        own == name
            || own
                .strip_prefix(name)
                .is_some_and(|rest| rest.starts_with('.'))
    };
    let settings = working
        .settings(part)
        .into_iter()
        .filter(|(section, _)| *section == NAME);
    settings.flat_map(|(_, kept)| kept).any(|(own, _)| is(own))
}

// ----------------------------------------------------------------------
/// The points of the mesh that points of the plan are in a part.
// ----------------------------------------------------------------------
pub fn seats(working: &Working, part: &str) -> Vec<usize> {
    let settings = working
        .settings(part)
        .into_iter()
        .filter(|(section, _)| *section == NAME);
    let names = settings.flat_map(|(_, kept)| kept).map(|(name, _)| name);
    names
        .filter_map(|name| working.point_setting(NAME, part, name))
        .flatten()
        .collect()
}

// ------------------------------------------------------------
/// The same for a line.
// ------------------------------------------------------------
pub fn has_line(working: &Working, line: &str) -> Result<bool, String> {
    free(working, line)?;
    match working.region(line) {
        Err(_) => Ok(false),
        Ok(_) if working.setting(NAME, line, LINE) == true => Ok(true),
        Ok(_) => Err(format!(
            "there is a selection '{line}' that is not of the plan; drop it or call one of them otherwise"
        )),
    }
}

// ------------------------------------------------------------
/// How many faces all parts have on one half.
// ------------------------------------------------------------
pub fn faces(working: &Working) -> usize {
    let made = |name: &String| !working.setting(NAME, name, ALONG).is_null();
    working
        .regions()
        .iter()
        .filter(|(name, _)| made(name))
        .map(|(_, region)| region.faces.len())
        .sum()
}

// ------------------------------------------------------------
/// Keep which points a part has.
// ------------------------------------------------------------
pub fn keep(
    editing: &mut Editing,
    part: &str,
    seats: &[(String, usize)],
    along: &[bool],
) -> Result<(), String> {
    for (name, v) in seats.iter().filter(|(name, _)| number(name).is_none()) {
        editing.set_point_setting(NAME, part, name, &[*v])?;
    }
    editing.set_setting(NAME, part, ALONG, along.into())
}

// ------------------------------------------------------------
/// Note that a selection is a line of the plan.
// ------------------------------------------------------------
pub fn keep_line(editing: &mut Editing, line: &str) -> Result<(), String> {
    editing.set_setting(NAME, line, LINE, true.into())
}

// --------------------------------------------------------------------------------
/// Give a selection more points or faces. All that is kept about it stays, and
/// so does its lock.
// --------------------------------------------------------------------------------
pub fn grow(editing: &mut Editing, name: &str, region: Region) -> Result<(), String> {
    let before = editing.region(name).ok();
    let region = Region {
        locked: before.as_ref().is_some_and(|before| before.locked),
        ..region
    };
    if before.as_ref() == Some(&region) {
        return Ok(());
    }
    let kept = editing
        .data()
        .selections
        .get(name)
        .map(|found| found.kept.clone());
    // It is all put back right away.
    editing.set_region(name, Some(&region))?;
    for (key, value) in kept.into_iter().flatten() {
        let (section, setting) = key.split_once('.').unwrap_or(("", &key));
        editing.set_setting(section, name, setting, value)?;
    }
    Ok(())
}

// --------------------------------------------------------------------------------
/// Whether what did not come along is something that knit keeps itself.
// --------------------------------------------------------------------------------
pub fn own(lost: &str) -> bool {
    lost.starts_with(&format!("lost: what was kept as {NAME}."))
}

impl Made {
    // ------------------------------------------------------------
    /// Take in the pieces around a part that was made.
    // ------------------------------------------------------------
    pub fn take(&mut self, lines: &mut Lines, part: &str, sides: &Sides) -> Result<(), String> {
        let working = lines.working;
        let next = border(working, &working.region(part)?.faces);
        let along: Vec<bool> = working
            .setting(NAME, part, ALONG)
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|way| way.as_bool())
            .collect();
        let changed = || {
            format!(
                "{part} was made by another plan; make it again with modelique mesh knit fill --again {part}"
            )
        };
        let rounds = sides.rounds();
        if along.len() != rounds.len() {
            return Err(changed());
        }
        for (round, along) in rounds.iter().zip(along) {
            let next: HashMap<usize, usize> = if along {
                next.clone()
            } else {
                next.iter().map(|(&a, &b)| (b, a)).collect()
            };
            let seats: Vec<Option<usize>> = round
                .iter()
                .map(|pass| Self::seat(working, part, ends(pass).0))
                .collect();
            // From one point that is known to the next, and in between to the points that came to the plan since.
            let first = seats.iter().position(Option::is_some).ok_or_else(changed)?;
            let count = round.len();
            let mut from = 0;
            while from < count {
                let long = (1..=count)
                    .find(|k| seats[(first + from + k) % count].is_some())
                    .unwrap_or(count);
                let own: Vec<&Pass> = (0..long)
                    .map(|k| &round[(first + from + k) % count])
                    .collect();
                let [a, b] = [from, from + long].map(|k| seats[(first + k) % count]);
                let run = a
                    .zip(b)
                    .and_then(|(a, b)| way(&next, a, b))
                    .ok_or_else(changed)?;
                self.split(lines, part, &own, &run)?;
                from += long;
            }
        }
        Ok(())
    }

    fn seat(working: &Working, part: &str, name: &str) -> Option<usize> {
        let kept = || {
            working
                .point_setting(NAME, part, name)
                .and_then(|points| points.first().copied())
        };
        number(name).or_else(kept)
    }

    // --------------------------------------------------------------------------------
    /// Share a run of points among pieces in a row. The points between them are
    /// those nearest to where they were picked.
    // --------------------------------------------------------------------------------
    fn split(
        &mut self,
        lines: &mut Lines,
        part: &str,
        own: &[&Pass],
        run: &[usize],
    ) -> Result<(), String> {
        let mut from = 0;
        for (k, pass) in own.iter().enumerate() {
            let left = own.len() - 1 - k;
            let to = if left == 0 {
                run.len() - 1
            } else {
                let places = lines.stretch(&pass.0)?.places;
                let at = if pass.1 {
                    places[places.len() - 1]
                } else {
                    places[0]
                };
                let far = |k: &usize| distance(lines.working.co[run[*k]], at);
                let name = ends(pass).1;
                let near = (from + 1..run.len() - left).min_by(|a, b| far(a).total_cmp(&far(b)));
                near.ok_or_else(|| {
                    format!(
                        "{part} has no point left for {name}; make it again with --again {part}"
                    )
                })?
            };
            let mut points = run[from..=to].to_vec();
            self.seats.insert(ends(pass).0.into(), points[0]);
            self.seats
                .insert(ends(pass).1.into(), points[points.len() - 1]);
            if !pass.1 {
                points.reverse();
            }
            self.pieces.insert(pass.0.clone(), points);
            from = to;
        }
        Ok(())
    }
}

// --------------------------------------------------------------------------------
/// For each point on the border of these faces the next one, with the faces to
/// the left.
// --------------------------------------------------------------------------------
fn border(working: &Working, faces: &[usize]) -> HashMap<usize, usize> {
    let sides: HashSet<(usize, usize)> = faces
        .iter()
        .flat_map(|&f| steps(&working.faces[f], true))
        .collect();
    sides
        .iter()
        .filter(|(a, b)| !sides.contains(&(*b, *a)))
        .copied()
        .collect()
}

// --------------------------------------------------------------------------------
/// From one point to the next until b; all around when they are the same.
// --------------------------------------------------------------------------------
fn way(next: &HashMap<usize, usize>, a: usize, b: usize) -> Option<Vec<usize>> {
    let mut run = vec![a];
    loop {
        let to = *next.get(run.last()?)?;
        run.push(to);
        if to == b {
            return Some(run);
        }
        if run.len() > next.len() {
            return None;
        }
    }
}
