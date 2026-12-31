/* BLOCK_HEADER_BEGIN =======================================================================
File    : mark.rs
Updated : 2026-12-31

# Description
Where the points of the plan are: the picked places kept in the working folder.

# Notes and constraints
Places are kept as places of the section `knit`; marks are drawn on the mesh and on the source.
========================================================================= BLOCK_HEADER_END */

use std::collections::HashMap;

use modelique_core::marks::MarkFile;
use modelique_mesh::edit::Editing;
use modelique_mesh::marks::{Color, Marks};
use modelique_mesh::pick::{At, sights};
use modelique_mesh::places::Place;
use modelique_mesh::surface::Surface;
use modelique_mesh::vec3::*;
use modelique_mesh::working::{Body, Working};

use crate::ground::Ground;
use crate::line::{Pick, on_mesh};
use crate::plan::{Course, Plan};
use crate::{NAME, Picks, cell, kept_plan, made};

const LEGEND: &str = "orange: points of the plan | green line: made | blue line: not made yet";
const POINT: Color = [255, 150, 40];
const MADE: Color = [40, 170, 80];
const OPEN: Color = [70, 150, 255];

// ----------------------------------------------------------------------
/// Under which name the k-th place of a line that is cut is kept.
// ----------------------------------------------------------------------
fn nth(name: &str, k: usize) -> String {
    format!("{name} {}", k + 1)
}

// --------------------------------------------------------------------------------
/// The surface that places are picked on, and its points as `Ground` has them.
// --------------------------------------------------------------------------------
fn body(working: &Working) -> Result<(Body, &[V3]), String> {
    match working.kept_on() {
        Some(_) => Ok((Body::Source, working.points_of(Body::Source)?)),
        None => Ok((Body::Mesh, &working.shape)),
    }
}

// ----------------------------------------------------------------------
/// The places of all points and lines of the plan that have theirs.
// ----------------------------------------------------------------------
pub fn picks(working: &Working, plan: &Plan) -> Result<Picks, String> {
    let (body, co) = body(working)?;
    let known: HashMap<String, Place> = working.places(NAME, body).into_iter().collect();
    let one = |name: &str| {
        let own = |k: usize| {
            if plan.picks(name) == Some(1) {
                name.to_string()
            } else {
                nth(name, k)
            }
        };
        let places: Option<Vec<&Place>> =
            (0..plan.picks(name)?).map(|k| known.get(&own(k))).collect();
        let pick = |place: &Place| {
            let (at, normal) = (place.spot.of(co), place.spot.normal(co));
            Pick {
                at,
                normal,
                way: place.way.unwrap_or(scale(normal, -1.0)),
            }
        };
        Some((name.to_string(), places?.into_iter().map(pick).collect()))
    };
    Ok(plan.picked().filter_map(one).collect())
}

// --------------------------------------------------------------------------------
/// The half that faces are made on: the one where some are, or that of the
/// points of the mesh in the plan, or that of the first place that was picked.
// --------------------------------------------------------------------------------
pub fn side(working: &Working, plan: &Plan, picks: &Picks) -> f64 {
    let Some(mirror) = &working.mirror else {
        return 1.0;
    };
    if let Some(side) = working.note(NAME, "side").as_f64() {
        return side;
    }
    let of_mesh = plan
        .of_mesh()
        .into_iter()
        .filter_map(|v| working.co.get(v))
        .copied();
    let picked = |points: bool| {
        let own = move |name: &&str| (plan.picks(name) == Some(1)) == points && !plan.middle(name);
        plan.picked()
            .filter(own)
            .filter_map(|name| Some(picks.get(name)?[0].at))
    };
    let far = |at: V3| at[mirror.axis] - mirror.origin;
    let wide = working
        .co
        .iter()
        .map(|&at| far(at).abs())
        .fold(0.0, f64::max);
    let mut all = of_mesh.chain(picked(true)).chain(picked(false)).map(far);
    all.find(|far| far.abs() > wide * 1e-9)
        .map_or(1.0, f64::signum)
}

// ----------------------------------------------------------------------
/// The made parts that use a point or a line, or the part itself.
// ----------------------------------------------------------------------
pub fn users(working: &Working, plan: &Plan, name: &str) -> Result<Vec<String>, String> {
    if plan.part(name).is_some() {
        return Ok(vec![name.into()]);
    }
    if plan.line(name).is_none() && plan.band_of(name).is_none() && plan.picks(name).is_none() {
        return Err(format!(
            "the plan has no region, band, line or point {name}"
        ));
    }
    let parts = plan
        .parts
        .iter()
        .filter(|part| plan.uses(part, name) || made::has_point(working, &part.name, name));
    Ok(parts.map(|part| part.name.clone()).collect())
}

// ------------------------------------------------------------
/// Take the places that were picked.
// ------------------------------------------------------------
pub fn mark(
    editing: &mut Editing,
    plan: &Plan,
    view: Option<&str>,
    picked: &[(String, Vec<At>)],
) -> Result<Vec<String>, String> {
    for (name, places) in picked {
        if let Some(At::Point(v)) = places.iter().find(|at| matches!(at, At::Point(_))) {
            return Err(format!(
                "{name}: to join a point of the mesh write its number, #{}, in place of {name} in the plan",
                editing.number(*v)
            ));
        }
        let count = plan.picks(name).ok_or_else(|| {
            let known = plan.picked().collect::<Vec<_>>().join(", ");
            let why = if plan.line(name).is_some() || plan.band_of(name).is_some() {
                "goes by its points"
            } else {
                "is not there"
            };
            format!("the plan has no place to pick for {name}, which {why}; it has: {known}")
        })?;
        if places.len() != count {
            return Err(match count {
                1 => format!("{name} is a point and has one place: {name}=x,y"),
                _ => format!("{name} is a line that is cut and has two places: {name}=x,y/x,y"),
            });
        }
    }
    let flat: Vec<(&String, usize, At)> = picked
        .iter()
        .flat_map(|(name, places)| places.iter().enumerate().map(move |(k, at)| (name, k, *at)))
        .collect();
    let (on, sights) = sights(
        editing,
        view,
        &flat.iter().map(|picked| picked.2).collect::<Vec<_>>(),
    )?;
    let (body, co) = body(editing)?;
    if on != body {
        return Err(format!(
            "the plan is laid on the {}, and this picture shows the {}; draw one with modelique render --on {}",
            body.name(),
            on.name(),
            body.name()
        ));
    }
    let surface = Surface::new(co, editing.triangles_of(body).into_iter(), 1.0);
    let mut places = Vec::new();
    for ((name, k, at), sight) in flat.iter().zip(sights) {
        let (Some((from, way)), At::Pixel([x, y])) = (sight, at) else {
            continue;
        };
        let hit = surface.seen(from, way).ok_or_else(|| {
            format!(
                "{name}: there is nothing at {x},{y} of the picture '{}'",
                view.unwrap_or_default()
            )
        })?;
        let own = if plan.picks(name) == Some(1) {
            name.to_string()
        } else {
            nth(name, *k)
        };
        places.push((
            own,
            Place {
                spot: hit.spot,
                way: Some(way),
            },
        ));
    }
    for (name, place) in places {
        editing.set_place(NAME, body, &name, Some(place))?;
    }

    let names: Vec<&str> = picked.iter().map(|(name, _)| name.as_str()).collect();
    let mut said = vec![format!("marked: {}", names.join(", "))];
    let picks = picks(editing, plan)?;
    if let Some(mirror) = &editing.mirror {
        let side = side(editing, plan, &picks);
        let over = |name: &&&str| {
            let far = |pick: &Pick| (pick.at[mirror.axis] - mirror.origin) * side;
            !plan.middle(name)
                && plan.picks(name) == Some(1)
                && picks[**name].iter().any(|pick| far(pick) < 0.0)
        };
        let over: Vec<&str> = names.iter().filter(over).copied().collect();
        if !over.is_empty() {
            said.push(format!(
                "picked on the other half, so their images are taken: {}",
                over.join(", ")
            ));
        }
    }
    for name in &names {
        let mut users = users(editing, plan, name)?;
        users.retain(|part| made::has(editing, part) == Ok(true));
        if !users.is_empty() {
            said.push(format!(
                "{name} is used by {}, which stay as they are; modelique mesh knit fill --again {name} makes them anew",
                users.join(", ")
            ));
        }
    }
    let missing: Vec<&str> = plan
        .picked()
        .filter(|name| !picks.contains_key(*name))
        .collect();
    said.push(match missing.is_empty() {
        true => "every point of the plan has its place".into(),
        false => format!("still to mark: {}", missing.join(", ")),
    });
    Ok(said)
}

// ----------------------------------------------------------------------
/// Draw the points and lines of the plan, for `view --marks`.
// ----------------------------------------------------------------------
pub fn draw_marks(working: &Working) -> Result<Vec<String>, String> {
    let plan = kept_plan(working)?;
    let picks = picks(working, &plan)?;
    let laid = Ground::new(working, side(working, &plan, &picks))
        .and_then(|ground| Ok((cell(working, &plan, &ground, &picks)?, ground)));
    let Ok((cell, ground)) = laid else {
        // A plan that cannot be laid has nothing to draw, and what was drawn before is not of it.
        working.write_marks(NAME, LEGEND, &[(&working.co, Marks::default())])?;
        return Ok(Vec::new());
    };
    let mut lines = crate::line::Lines::new(working, &plan, &ground, &picks, cell);
    let (mut runs, mut places, mut said) = (Vec::new(), Vec::new(), Vec::new());
    for name in plan.all_lines() {
        if plan
            .line_needs_of(&name)
            .iter()
            .any(|need| !picks.contains_key(*need))
        {
            continue;
        }
        // One that the mesh has may be on either half.
        if let Some(Course::Mesh { points, closed }) = plan.line(&name).map(|line| &line.course) {
            match on_mesh(working, points, *closed) {
                Ok(points) => {
                    let mut at: Vec<V3> = points.iter().map(|&v| working.co[v]).collect();
                    at.extend(at.first().copied().filter(|_| *closed));
                    places.push((at[at.len() / 2], name, MADE));
                    runs.push((at, MADE));
                }
                Err(why) => said.push(format!("not drawn: {why}")),
            }
            continue;
        }
        match lines.lay(&name) {
            Ok(run) => {
                let mut at = run.places.clone();
                at.extend(run.places.first().filter(|_| run.closed));
                let made = made::has_line(working, &name) == Ok(true);
                places.push((at[at.len() / 2], name, if made { MADE } else { OPEN }));
                runs.push((at, if made { MADE } else { OPEN }));
            }
            Err(why) => said.push(format!("not drawn: {why}")),
        }
    }
    for name in plan
        .picked()
        .filter(|name| plan.picks(name) == Some(1) && picks.contains_key(*name))
    {
        places.push((
            lines.place(name).unwrap_or(picks[name][0].at),
            name.to_string(),
            POINT,
        ));
    }
    for v in plan.of_mesh().into_iter().filter(|&v| v < working.co.len()) {
        places.push((working.co[v], format!("#{}", working.number(v)), POINT));
    }
    let marks = Marks {
        places,
        lines: runs,
        ..Marks::default()
    };
    let source = working.source_state(&marks);
    let mut states = working.mark_states(&[(&working.co, marks)])?;
    states.extend(source);
    let file = MarkFile {
        legend: LEGEND.into(),
        states,
    };
    working.folder().put_marks(NAME, &file)?;
    Ok(said)
}
