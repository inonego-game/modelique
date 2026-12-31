/* BLOCK_HEADER_BEGIN =======================================================================
File    : fit.rs
Updated : 2026-12-31

# Description
Putting the mesh on another model: what the rules name goes to the same place there, the rest goes
along as smoothly as it can and then onto the surface. No face is joined in another way.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, HashSet};

use modelique_mesh::edit::Editing;
use modelique_mesh::matrix::times;
use modelique_mesh::pose::{Pose, onto};
use modelique_mesh::surface::Spot;
use modelique_mesh::vec3::*;
use modelique_mesh::working::{Body, Region, Working};
use modelique_mesh_solve::way::toward;
use serde_json::Value;

use crate::cloth::Cloth;
use crate::follow::Opening;
use crate::ground::Ground;
use crate::lumps::{bare, lumps};
use crate::marked::{self, Marked};
use crate::middle::Frame;
use crate::net::{Net, Under};
use crate::pair::{Pairs, Pin, pairs, shared_points};
use crate::parts::{FOUND, Seen, behind, chosen, selected, spans, within};
use crate::pocket;
use crate::rim::Ring;
use crate::rows;
use crate::rules::Rules;
use crate::{NAME, normals};

// How much a pin weighs against how smoothly the points beside it move.
const PULL: f64 = 10.0;
// Onto the surface in rounds: how far away it may be, in cells, and how stiff the mesh is.
const ROUNDS: [(f64, f64); 5] = [
    (3.0, 30.0),
    (2.0, 6.0),
    (1.2, 0.9),
    (0.8, 0.12),
    (0.8, 0.03),
];

// How stiff a part is where its foot goes along with the skin around it, against how firmly it
// stays as it is. At this it gives way within a row or two.
const FOOT: f64 = 1.0;

// Units: how long a cell is at least for these rounds to be enough. A finer mesh is as far from the
// surface at first, but that is more cells, so rounds go before them in which it sees and bends in
// larger steps, each so many times the next one.
const COARSE: f64 = 0.08;
const STEP: f64 = 1.6;

// What to do where the mesh cannot get to the source.
const INSTEAD: &str = "Where the mesh ran through itself before, undo and tidy that first. Otherwise a point near \
    these is likely marked in the wrong place: undo, look with modelique render --marks mold, mark it \
    anew and fit again";

// What fitting left.
pub(crate) struct Fitted {
    pub(crate) said: Vec<String>,
    // Parts that were put in place on purpose, by the names they are selected under.
    pub(crate) selected: Vec<String>,
}

// Bring the source to the mesh: its front, what is up and its middle, then its size and how it
// nods.
fn stand(edit: &mut Editing, rules: &Rules) -> Result<Pose, String> {
    let lacking = |body: Body| {
        format!(
            "nothing was changed: no points are marked on the {} yet",
            body.name()
        )
    };
    marked::renew(edit, rules)?;
    let (pose, frame) = {
        let mesh = marked::read(edit, rules, Body::Mesh)?.ok_or_else(|| lacking(Body::Mesh))?;
        let source =
            marked::read(edit, rules, Body::Source)?.ok_or_else(|| lacking(Body::Source))?;
        let (own, their) = (mesh.form.frame, source.form.frame);
        let ways = [
            (own.front, their.front),
            (own.up, their.up),
            (own.out, their.out),
        ];
        let turn = [0, 1, 2].map(|k| {
            ways.iter()
                .fold(ZERO, |sum, (own, their)| add(sum, scale(*their, own[k])))
        });
        let size = own.unit / their.unit;
        let roughly = Pose {
            size,
            turn,
            shift: scale(own.out, own.middle - size * their.middle),
        };
        let (to, from): (Vec<V3>, Vec<V3>) = shared_points(rules, &mesh, &source, &mut Vec::new())
            .into_iter()
            .map(|pin| (mesh.at(&pin.spot), roughly.at(pin.to)))
            .unzip();
        if from.len() < 3 {
            return Err("nothing was changed: the mesh and the source have fewer than 3 marked points in common".into());
        }
        let pose = roughly.then(&onto(
            &from,
            &to,
            rules.middle.then_some((own.out, own.middle)),
        ));
        let way = |way: V3| times(&pose.turn, way);
        let in_middle = pose.at(scale(their.out, their.middle));
        let out = way(their.out);
        let frame = Frame::new(way(their.front), out, dot(out, in_middle));
        (
            pose,
            Frame {
                alike: their.alike,
                ..frame
            },
        )
    };
    edit.stand(&pose)?;
    marked::put_frame(edit, Body::Source, &frame)?;
    // It looks the same way as the mesh now.
    edit.set_note(NAME, marked::FRONT, Value::Null)?;
    Ok(pose)
}

// The points in holes: inside of the edges of openings, in the parts that the rules say go along
// with one, and what the surface hides.
fn pockets(
    working: &Working,
    rules: &Rules,
    (mesh, net): (&Marked, &Net),
    pairs: &Pairs,
    looks: &[V3],
    bent: &dyn Fn(usize) -> bool,
) -> (Vec<Vec<usize>>, Vec<String>) {
    let form = &mesh.form;
    let mut said = Vec::new();
    let used = net.used();
    let loose = net.loose(bent);
    let on_lines: HashSet<usize> = pairs.on_lines.iter().copied().collect();
    let mut found: HashSet<usize> = HashSet::new();
    let inside = |edge: &[usize]| -> Vec<usize> {
        let outside = net.outside(edge);
        let own =
            |v: &usize| net.piece[*v] == net.piece[edge[0]] && !outside[*v] && !edge.contains(v);
        used.iter().copied().filter(own).collect()
    };
    pairs
        .edges
        .iter()
        .for_each(|edge| found.extend(inside(edge)));
    // One that the source does not have goes along with its edge and the band around it.
    for (_, row) in &pairs.lone {
        found.extend(inside(&row.iter().map(|row| row.0).collect::<Vec<_>>()));
        found.extend(row.iter().flat_map(|&(v, next)| [v, next]));
    }
    for whole in &rules.wholes {
        let rings = mesh
            .finds
            .ring(&whole.with)
            .filter(|_| pairs.rowless.contains(&whole.with));
        let lacking = std::iter::once(&whole.with)
            .chain(&whole.span)
            .find(|name| !mesh.finds.has(name));
        let these = match (selected(working, net, &whole.name), rings) {
            (Some(these), _) => these,
            (None, Some(rings)) => {
                let own = |ring: &Ring| {
                    let (name, center) = (whole.with.clone(), ring.center(form.co));
                    let opening = Opening {
                        name,
                        ring: ring.clone(),
                        center,
                        size: 1.0,
                        shift: ZERO,
                    };
                    within(
                        form.co,
                        &Seen::new(&opening),
                        form.frame.unit,
                        &used,
                        &loose,
                        bent,
                    )
                };
                rings.iter().flat_map(own).collect()
            }
            (None, None) => {
                // The inside of an edge is known without this.
                let inside = whole.span.is_empty() && mesh.finds.ring(&whole.with).is_some();
                if !inside && (whole.span.is_empty() || lacking.is_some()) {
                    let why = match lacking {
                        Some(name) => format!("{name} is not marked on the mesh"),
                        None => "there is no selection of that name".into(),
                    };
                    said.push(format!(
                        "{}: {why}, so it is put on like the skin around it",
                        whole.name
                    ));
                }
                let spans = if lacking.is_some() || whole.span.is_empty() {
                    Vec::new()
                } else {
                    spans(mesh, whole)
                };
                spans
                    .iter()
                    .flat_map(|places| behind(form.co, mesh, net, places, &used, &loose, bent))
                    .collect()
            }
        };
        found.extend(these);
    }
    let skin: Vec<usize> = used.iter().copied().filter(|&v| bent(v)).collect();
    found.extend(pocket::hidden(form, &skin, looks));
    let mut all: Vec<usize> = found
        .into_iter()
        .filter(|&v| bent(v) && !on_lines.contains(&v))
        .collect();
    all.sort_unstable();
    (net.groups(&all), said)
}

// The rows that the rules want beside a line, put there anew. What there is to say, and the points
// of the rows to keep by the names of the rows.
fn laid(
    working: &Working,
    rules: &Rules,
    (mesh, source): (&Marked, &Marked),
    skin: &[[usize; 3]],
    cell: f64,
    co: &mut [V3],
) -> (Vec<String>, Vec<(String, Vec<usize>)>) {
    let (mut said, mut kept) = (Vec::new(), Vec::new());
    let Some(net) = &mesh.form.net else {
        return (said, kept);
    };
    let start = &working.co;
    let trail = |line: &Vec<Spot>| {
        net.trail(
            start,
            &line.iter().map(|spot| spot.of(start)).collect::<Vec<_>>(),
            false,
        )
    };
    for rows in &rules.rows {
        let name = &rows.name;
        let lines: Option<Vec<_>> = rows
            .from
            .iter()
            .map(|name| mesh.finds.curve(name))
            .collect();
        let lines: Option<Vec<Vec<usize>>> =
            lines.and_then(|lines| lines.into_iter().flatten().map(trail).collect());
        let there = rows
            .from
            .iter()
            .all(|name| source.finds.curve(name).is_some());
        let Some(lines) = lines.filter(|_| there) else {
            said.push(format!("{name}: the lines it begins at are not marked on both, so its rows stay as they are"));
            continue;
        };
        let outward = mesh.form.outward;
        let looks: Vec<V3> = normals(co, &net.triangles)
            .into_iter()
            .map(|look| scale(look, outward))
            .collect();
        let sizes = (cell, mesh.form.frame.unit);
        let on = (source.form.co, skin);
        let placed = rows::place(
            &working.mesh,
            net,
            co,
            &looks,
            on,
            &lines,
            rows.count,
            sizes,
        );
        if placed.columns.is_empty() {
            let count = rows.count + 1;
            said.push(format!(
                "{name}: the mesh has no {count} regular rows of faces out from the lines {}, so they are put on like \
                 the skin around them. Look whether these lines are marked along edges of the mesh",
                rows.from.join(" and ")
            ));
            continue;
        }
        let lost = match placed.lost {
            0 => String::new(),
            lost => format!("; {lost} of them go by those beside them"),
        };
        said.push(format!(
            "{name}: {} rows at {} points{lost}",
            rows.count,
            placed.columns.len()
        ));
        if rows.keep > 0 {
            let mut these: Vec<usize> = placed
                .columns
                .iter()
                .flat_map(|column| column[1..=rows.keep].iter().copied())
                .collect();
            these.sort_unstable();
            these.dedup();
            kept.push((name.clone(), these));
        }
    }
    (said, kept)
}

// The rounds for a mesh with cells of so many units.
fn rounds(cell: f64) -> impl Iterator<Item = (f64, f64)> {
    let before = ((COARSE / cell).ln() / STEP.ln()).ceil().max(0.0) as i32;
    // The width over which a mesh is smooth goes with the fourth root of how stiff it is.
    let larger = (1..=before).rev().map(|step| STEP.powi(step));
    larger
        .map(|size| (ROUNDS[0].0 * size, ROUNDS[0].1 * size.powi(4)))
        .chain(ROUNDS)
}

// Put the mesh on the source.
pub(crate) fn fit(edit: &mut Editing, rules: &Rules) -> Result<Fitted, String> {
    if edit.kept_on().is_none() {
        return Err(
            "there is nothing to fit the mesh to; give it with modelique mesh source <file>".into(),
        );
    }
    let locks = edit.locks_on(|v| edit.locked[v]);
    if !locks.is_empty() {
        return Err(format!(
            "nothing was changed: fitting moves all points, but some are locked; modelique mesh unlock {}",
            locks.join(",")
        ));
    }
    let again = edit.stood != Pose::STILL;
    let size = stand(edit, rules)?.size;
    let working: &Working = edit;
    let start = &working.co;
    let marks =
        |body: Body| marked::read(working, rules, body)?.ok_or("nothing is marked".to_string());
    let (mesh, source) = (marks(Body::Mesh)?, marks(Body::Source)?);
    let unit = mesh.form.frame.unit;
    let net = mesh.form.net.as_ref().ok_or("the mesh has no edges")?;
    // The piece with the marked points is bent; all others go along with it.
    let named = mesh
        .finds
        .points
        .iter()
        .flat_map(|(_, spots)| spots)
        .flat_map(|spot| spot.corners);
    let named: HashSet<usize> = named.filter_map(|v| net.piece[net.first[v]]).collect();
    let bent = |v: usize| net.piece[v].is_some_and(|piece| named.contains(&piece));
    let used: Vec<usize> = net.used().into_iter().filter(|&v| bent(v)).collect();
    let long = |co: &[V3]| {
        let own = used
            .iter()
            .flat_map(|&v| net.joined[v].iter().map(move |&w| (v, w)));
        median(
            &own.filter(|(v, w)| v < w)
                .map(|(v, w)| distance(co[v], co[w]))
                .collect::<Vec<_>>(),
        )
    };
    let pairs = pairs(rules, &mesh, &source, long(start))?;
    let on_lines: HashSet<usize> = pairs.on_lines.iter().copied().collect();

    let mut by = vec![ZERO; start.len()];
    let (parts, of_parts) = lumps(working, rules, (&mesh, &source), net, &mut by);
    let in_part: HashSet<usize> = parts.values().flatten().copied().collect();
    let looks: Vec<V3> = normals(start, &net.triangles)
        .into_iter()
        .map(|n| scale(n, mesh.form.outward))
        .collect();
    let (pockets, of_pockets) = pockets(working, rules, (&mesh, net), &pairs, &looks, &bent);
    let pockets: Vec<Vec<usize>> = pockets
        .into_iter()
        .map(|pocket| {
            pocket
                .into_iter()
                .filter(|v| !in_part.contains(v))
                .collect::<Vec<_>>()
        })
        .filter(|pocket| !pocket.is_empty())
        .collect();
    let hidden: HashSet<usize> = pockets.iter().flatten().copied().collect();
    let free: Vec<usize> = used
        .iter()
        .copied()
        .filter(|v| !in_part.contains(v))
        .collect();
    if free.is_empty() {
        return Err("nothing was changed: no point of the mesh is free to move".into());
    }

    // First only what the two have in common, as smoothly as it can be.
    let common = pairs.points.iter().chain(&pairs.lines).map(|pin| Pin {
        weight: PULL * pin.weight,
        ..*pin
    });
    Cloth::new(working, net, &used, start).settle(
        start,
        &free,
        &common.collect::<Vec<_>>(),
        1.0,
        &mut by,
    )?;
    let mut co: Vec<V3> = start.iter().zip(&by).map(|(&p, &by)| add(p, by)).collect();

    // Then onto the surface.
    let beside_part = |v: usize| net.joined[v].iter().any(|w| in_part.contains(w));
    let mut lands = vec![false; co.len()];
    for &v in &free {
        lands[v] = !hidden.contains(&v) && !on_lines.contains(&v) && !beside_part(v);
    }
    let cell = long(&co);
    let skin = bare(rules, &source);
    let rounds: Vec<(f64, f64)> = rounds(cell / unit).collect();
    let ground = Ground::new(
        source.form.co,
        &skin,
        rounds[0].0,
        cell,
        (net, mesh.form.outward),
    );
    let cloth = Cloth::new(working, net, &used, &co);
    let to = |v: usize, to: V3| Pin {
        spot: Spot::at(v),
        to,
        weight: 1.0,
    };
    let mut met = 0;
    for (reach, stiff) in rounds {
        let ways = ground.meets(&co, &lands, reach);
        let pins = ways
            .iter()
            .enumerate()
            .filter_map(|(v, way)| Some(to(v, add(co[v], (*way)?))));
        let pins: Vec<Pin> = pins.chain(pairs.lines.iter().copied()).collect();
        let mut on = vec![ZERO; co.len()];
        cloth.settle(&co, &free, &pins, stiff, &mut on)?;
        co.iter_mut().zip(on).for_each(|(p, by)| *p = add(*p, by));
        met = ways.iter().flatten().count();
    }
    // Where the skin ended the part may not stand on it as it did, so its foot goes along with the
    // skin.
    let feet: Vec<usize> = used
        .iter()
        .copied()
        .filter(|&v| in_part.contains(&v) || beside_part(v))
        .collect();
    let stays: Vec<Pin> = parts.values().flatten().map(|&v| to(v, co[v])).collect();
    by = co
        .iter()
        .zip(start)
        .map(|(&now, &was)| sub(now, was))
        .collect();
    Cloth::new(working, net, &used, start).settle(start, &feet, &stays, FOOT, &mut by)?;
    feet.iter().for_each(|&v| co[v] = add(start[v], by[v]));
    let (of_rows, kept) = laid(working, rules, (&mesh, &source), &skin, cell, &mut co);

    // What nobody sees goes along with where all else ended.
    by = co
        .iter()
        .zip(start)
        .map(|(&now, &was)| sub(now, was))
        .collect();
    pocket::follow(&mesh.form, net, &pockets, &mut by)?;
    let under = Under::new(working, net, bent, unit);
    for piece in net.loose(bent).values() {
        let moves = under.along(piece, &by)?;
        piece
            .iter()
            .zip(moves)
            .for_each(|(&v, moved)| by[v] = moved);
    }
    let co: Vec<V3> = (0..start.len())
        .map(|v| add(start[v], by[net.first[v]]))
        .collect();
    let went = toward(working, &co, &vec![true; co.len()]);
    let of_way = went.said(INSTEAD);
    let co = went.co;

    let far = ground.far(&co, |v| lands[v] || on_lines.contains(&v));
    let mut said = vec![
        format!(
            "the source stands on the mesh now, {size:.*} times as large; the mesh stays where and as large as it was",
            decimals(size)
        ),
        format!(
            "{met} of {} points met the surface; the faces are {:.2} cells from it on average, {} of {} more than one",
            lands.iter().filter(|lands| **lands).count(),
            far.iter().map(|far| far.min(1.0)).sum::<f64>() / far.len().max(1) as f64,
            far.iter().filter(|far| **far > 1.0).count(),
            far.len()
        ),
    ];
    if again {
        let why = "the mesh was fitted before, and what was pressed together then is pressed more by each further time";
        said.push(format!(
            "{why}; to fit it anew, undo until before the first one"
        ));
    }
    if let (false, Some(mirror)) = (rules.middle, &working.mirror) {
        said.push(format!(
            "the two sides of the mesh stay alike along {}, but the rules have no middle that the source is put to; \
             add one, or turn the symmetry off",
            ["x", "y", "z"][mirror.axis]
        ));
    }
    let lost = [&mesh, &source]
        .into_iter()
        .flat_map(|marked| marked.finds.lost.iter().map(|lost| (marked.body, lost)));
    said.extend(lost.map(|(body, lost)| format!("left out: {}", marked::gone(body, &lost.why))));
    said.extend(of_way);
    said.extend(of_parts.into_iter().chain(of_pockets).chain(of_rows));
    let mut lone: Vec<&str> = pairs.lone.iter().map(|lone| lone.0.as_str()).collect();
    lone.dedup();
    said.extend(lone.iter().map(|name| {
        format!("{name}: closed on the source or not marked there, so it goes along with the skin around it")
    }));
    let mut rowless = pairs.rowless.clone();
    rowless.dedup();
    said.extend(rowless.iter().map(|name| {
        format!(
            "{name}: closed on the source or not marked there, and no row of edges goes around it on the mesh where \
             its ends are marked, so its edge is put on like the skin around it. Look with modelique render --marks mold"
        )
    }));
    if !pairs.swallowed.is_empty() {
        let names = pairs.swallowed.join(", ");
        said.push(format!(
            "in an opening on one of the two and beside it on the other, so left out: {names}"
        ));
    }
    if !pairs.alone.is_empty() {
        said.push(format!(
            "marked on only one of the two, so left out: {}",
            pairs.alone.join(", ")
        ));
    }
    let (first, source_now) = (net.first.clone(), source.form.co.to_vec());
    drop((mesh, source));
    edit.reshape(co.clone(), co, Some(source_now))?;

    let mut selected: Vec<String> = Vec::new();
    let parts = parts
        .into_iter()
        .map(|(name, these)| (name.to_string(), these));
    for (name, these) in kept.into_iter().chain(parts) {
        if chosen(edit, &name).is_some() {
            said.push(format!(
                "{name}: there is a selection of that name already, and it stays as it is"
            ));
            selected.push(name);
            continue;
        }
        // A selection belongs to one part.
        let mut own: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for v in (0..first.len()).filter(|&v| these.binary_search(&first[v]).is_ok()) {
            own.entry(edit.seat(v).part).or_default().push(v);
        }
        let several = own.len() > 1;
        for (part, points) in own {
            let own = edit.parts()[part].name.clone();
            let mut name = match several {
                true => format!("{name}.{own}"),
                false => name.clone(),
            };
            if let Some(other) = edit.held_elsewhere(&name).map(String::from) {
                said.push(format!(
                    "{name}: part {other} has a selection of that name, so it is {name}.{own} here"
                ));
                name = format!("{name}.{own}");
            }
            if edit.region(&name).is_ok() {
                edit.set_setting(NAME, &name, FOUND, false.into())?;
            }
            said.extend(edit.set_region(
                &name,
                Some(&Region {
                    points,
                    ..Region::default()
                }),
            )?);
            edit.set_setting(NAME, &name, FOUND, true.into())?;
            selected.push(name);
        }
    }
    Ok(Fitted { said, selected })
}
