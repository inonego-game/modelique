/* BLOCK_HEADER_BEGIN =======================================================================
File    : spread.rs
Updated : 2026-12-31

# Description
Spreading the moves of a few points over the surface between them: the moves are as smooth as they
can be, and what the rules keep whole goes along as it is.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::f64::consts::PI;

use modelique_mesh::matrix::{ALL, M3, part, scaled};
use modelique_mesh::shared;
use modelique_mesh::surface::{Spot, Surface};
use modelique_mesh::vec3::*;
use modelique_mesh::working::{Body, Working};
use modelique_mesh_solve::system::System;

use crate::follow::{Moves, Opening, Pull};
use crate::marked::Marked;
use crate::net::{Net, Under, span};
use crate::parts::{INSIDE, Seen, behind, selected, spans, within};
use crate::rules::{Rules, Whole};

// Units along the surface: what is further than this from all that moves stays.
const REACH: f64 = 1.1;
// How much a given move weighs, of what the surface weighs at a point.
const FIRM: f64 = 1e3;
// Units around a point that show whether it is on a thin strip, what part of a full disk is there
// at most then, and how long a strip is at least.
const STRIP: (f64, f64, f64) = (0.37, 0.35, 0.37);

// A smaller part of a place than this does not count as being on a point.
const SLIGHT: f64 = 1e-3;

// How the points move, and what to say about it.
pub(crate) struct Spread {
    pub(crate) by: Vec<V3>,
    // Whether a point went along with something as part of a whole.
    pub(crate) carried: Vec<bool>,
    pub(crate) said: Vec<String>,
    // What cannot go as told, as it lies partly on locked points.
    pub(crate) locks: Option<String>,
}

// What goes along as it is.
enum Carrier<'a> {
    Opening(&'a Opening),
    Shift(V3),
}

impl Carrier<'_> {
    fn of(&self, p: V3) -> V3 {
        match self {
            Carrier::Opening(opening) => opening.of(p),
            Carrier::Shift(by) => *by,
        }
    }

    fn moves(&self) -> bool {
        match self {
            Carrier::Opening(opening) => opening.moves(),
            Carrier::Shift(by) => *by != ZERO,
        }
    }
}

// The move of every point of the mesh.
pub(crate) fn spread(
    working: &Working,
    marked: &Marked,
    rules: &Rules,
    moves: &Moves,
) -> Result<Spread, String> {
    let (co, unit) = (&working.co, marked.form.frame.unit);
    let net = Net::new(working, unit);
    let count = co.len();
    let mut said = Vec::new();
    // The pieces that are bent: those with named points on them. All others go along with these.
    let named = moves.pulls.iter().flat_map(|pull| pull.spot.corners);
    let named: HashSet<usize> = named.filter_map(|v| net.piece[net.first[v]]).collect();
    let bent = |v: usize| net.piece[v].is_some_and(|piece| named.contains(&piece));
    let used = net.used();
    let loose = net.loose(bent);

    // Which part each point goes along with, as a whole.
    let pulled = moves.pulls.iter().filter(|pull| pull.by != ZERO);
    let pulled: HashSet<usize> = pulled
        .flat_map(|pull| pull.spot.corners.map(|v| net.first[v]))
        .collect();
    let pulls_on = |these: &[usize]| these.iter().any(|v| pulled.contains(v));
    let mut carriers: Vec<Carrier> = Vec::new();
    let mut carried: Vec<Option<usize>> = vec![None; count];
    for whole in &rules.wholes {
        let own = parts(working, marked, moves, &net, whole, &used, &loose, &bent)?;
        // What is in an opening that stays is kept there, if no place on it is moved by itself.
        // What goes with a point that stays is part of the skin around that, and bends as it does.
        let kept = |(carrier, these): &(Carrier, Vec<usize>)| match carrier {
            Carrier::Opening(opening) => opening.moves() || !pulls_on(these),
            Carrier::Shift(by) => *by != ZERO,
        };
        let own = own.into_iter().filter(kept);
        let mut points = 0;
        for (carrier, these) in own {
            points += if carrier.moves() { these.len() } else { 0 };
            these
                .into_iter()
                .for_each(|v| carried[v] = Some(carriers.len()));
            carriers.push(carrier);
        }
        if points > 0 {
            said.push(format!(
                "{}: {points} points go with {} as they are",
                whole.name, whole.with
            ));
        }
    }
    let views: Vec<Seen> = moves.openings.iter().map(Seen::new).collect();

    // Where the moves start.
    let moving = |v: &usize| carried[*v].is_some_and(|k| carriers[k].moves());
    let edges = moves
        .openings
        .iter()
        .filter(|opening| opening.moves())
        .flat_map(|opening| &opening.ring.points);
    let edges: Vec<_> = edges.map(|&p| marked.form.onto(p)).collect();
    let live: HashSet<usize> = pulled
        .iter()
        .copied()
        .chain(used.iter().copied().filter(moving))
        .chain(
            edges
                .iter()
                .flat_map(|spot| spot.corners.map(|v| net.first[v])),
        )
        .collect();
    let mut live: Vec<usize> = live.into_iter().collect();
    live.sort_unstable();
    let near = net.far(co, live, REACH * unit);

    // Thin strips that hang on by one end would whip about; they go with what they hang on.
    let mut hangs = vec![false; count];
    let (around, share, long) = STRIP;
    let mut thin: Vec<usize> = Vec::new();
    let mut seen: HashSet<usize> = near.keys().copied().collect();
    let mut open: Vec<usize> = near.keys().copied().collect();
    while !open.is_empty() {
        open.retain(|&v| bent(v) && carried[v].is_none());
        open.sort_unstable();
        let found = shared(&open, 64, |&v, out| {
            // In the same order each time, as the sum depends on it a little.
            let mut disk: Vec<usize> = net.far(co, [v], around * unit).into_keys().collect();
            disk.sort_unstable();
            let area: f64 = disk.iter().map(|&w| net.area[w]).sum();
            if area < share * PI * (around * unit).powi(2) {
                out.push(v);
            }
        });
        // One that begins near by goes as a whole, however long it is.
        let next = found.iter().flat_map(|&v| &net.near[v]).map(|near| near.0);
        open = next.filter(|&w| seen.insert(w)).collect();
        thin.extend(found);
    }
    // One with a named point on it is told where to go, so it bends like the rest.
    let picked: HashSet<usize> = moves
        .pulls
        .iter()
        .flat_map(|pull| on(&pull.spot))
        .map(|v| net.first[v])
        .collect();
    for strip in net.groups(&thin) {
        if strip.iter().any(|v| picked.contains(v)) {
            continue;
        }
        let (low, high) = span(strip.iter().map(|&v| co[v]));
        if distance(low, high) < long * unit {
            continue;
        }
        let middle = scale(add(low, high), 0.5);
        let lies = |view: &Seen| {
            view.inside(middle, 1.5, 0.0) && view.deep(middle).abs() < INSIDE.0 * unit
        };
        match views.iter().position(lies) {
            Some(at) => {
                strip
                    .iter()
                    .for_each(|&v| carried[v] = Some(carriers.len()));
                carriers.push(Carrier::Opening(&moves.openings[at]));
            }
            None => strip.iter().for_each(|&v| hangs[v] = true),
        }
    }

    // What is given, what stays and what is free.
    let mut stands = vec![false; count];
    (0..count)
        .filter(|&v| working.locked[v])
        .for_each(|v| stands[net.first[v]] = true);
    // One on the spot of a locked one stays with it.
    let locked = |v: usize| stands[net.first[v]];
    let mut by = vec![ZERO; count];
    for v in used.iter().copied() {
        if let Some(k) = carried[v] {
            by[v] = carriers[k].of(co[v]);
        }
    }
    let stuck = |v: usize| locked(v) && by[v] != ZERO;
    let held_back = used.iter().filter(|&&v| stuck(v)).count();
    if held_back > 0 {
        return Err(held(
            working,
            &format!("{held_back} points that go along with it"),
            |v| stuck(net.first[v]),
        ));
    }
    let is_free = |v: usize| {
        bent(v) && !hangs[v] && carried[v].is_none() && !locked(v) && near.contains_key(&v)
    };
    let free: Vec<usize> = used.iter().copied().filter(|&v| is_free(v)).collect();
    // An edge need not be told where to go when the surface inside of it does: that says more
    // exactly how the surface beside it bends.
    let filled = |opening: &Opening| {
        let own = |k: usize| matches!(&carriers[k], Carrier::Opening(other) if other.name == opening.name);
        used.iter().any(|&v| bent(v) && carried[v].is_some_and(own))
    };
    let bare: Vec<&Opening> = moves
        .openings
        .iter()
        .filter(|opening| !filled(opening))
        .collect();
    let told = |name: &str| {
        rules
            .rim_of(name)
            .is_none_or(|rim| bare.iter().any(|opening| opening.name == rim.name))
    };
    let (mut partly, mut stay): (BTreeSet<&str>, HashSet<usize>) =
        (BTreeSet::new(), HashSet::new());
    let mut given: Vec<([usize; 3], V3, V3, bool)> = Vec::new();
    for pull in moves.pulls.iter().filter(|pull| told(&pull.name)) {
        let corners = pull.spot.corners;
        let on: Vec<usize> = on(&pull.spot).collect();
        if pull.by != ZERO && on.iter().all(|&v| locked(v)) {
            return Err(held(working, &pull.name, |v| {
                on.iter().any(|&w| net.first[w] == net.first[v])
            }));
        }
        if pull.by != ZERO && on.iter().any(|&v| locked(v)) {
            partly.insert(pull.name.as_str());
            stay.extend(
                on.iter()
                    .copied()
                    .filter(|&v| locked(v))
                    .map(|v| net.first[v]),
            );
        }
        let alone = rules.middle
            && !moves
                .pulls
                .iter()
                .any(|other| other.name == pull.name && other.side != pull.side);
        given.push((
            corners.map(|v| net.first[v]),
            pull.spot.parts,
            pull.by,
            alone,
        ));
    }
    for opening in bare {
        for &p in &opening.ring.points {
            let spot = marked.form.onto(p);
            given.push((
                spot.corners.map(|v| net.first[v]),
                spot.parts,
                opening.of(spot.of(co)),
                false,
            ));
        }
    }

    if !free.is_empty() {
        let mut system = System::new(working, &free);
        // What hangs on the surface does not hold it.
        let holds = |v: usize| net.near[v].iter().filter(|near| !hangs[near.0]);
        let laplacian = |v: usize| {
            let (mut points, mut weights) =
                (vec![v], vec![holds(v).map(|near| near.1).sum::<f64>()]);
            for &(w, weight) in holds(v) {
                points.push(w);
                weights.push(-weight);
            }
            (points, weights)
        };
        let small = 1e-6 * unit * unit;
        let mut weight = 0.0;
        for &v in &used {
            if !hangs[v] && (is_free(v) || holds(v).any(|&(w, _)| is_free(w))) {
                let (points, weights) = laplacian(v);
                // A place as it was is no bend, so only the moves count.
                let rest = system.still(&by, &points, &weights);
                let by = 1.0 / net.area[v].max(small);
                system.relate(&points, &weights, &scaled(&ALL, by), rest);
                let own = points.iter().zip(&weights).filter(|(v, _)| is_free(**v));
                weight += own.map(|(_, c)| c * c * by).sum::<f64>();
            }
        }
        let firm = FIRM * weight / free.len() as f64;
        let out = marked.form.frame.out;
        for (corners, parts, target, alone) in &given {
            let kept = corners.iter().copied().zip(*parts);
            // The share of what cannot follow is not to be made up for by the others.
            let follows = |v: usize| carried[v].is_none() && !hangs[v] && !locked(v);
            let kept: Vec<(usize, f64)> = kept.filter(|&(v, _)| follows(v)).collect();
            let whole: f64 = kept.iter().map(|kept| kept.1).sum();
            if whole < SLIGHT || !kept.iter().any(|kept| is_free(kept.0)) {
                continue;
            }
            let points: Vec<usize> = kept.iter().map(|kept| kept.0).collect();
            let weights: Vec<f64> = kept.iter().map(|kept| kept.1 / whole).collect();
            let rest = add(system.still(&by, &points, &weights), *target);
            // What is in the middle may be a little beside it on the surface, and that is not to be
            // evened out.
            let matrix: M3 = if *alone { part(out, true) } else { ALL };
            system.relate(&points, &weights, &scaled(&matrix, firm), rest);
        }
        let order = system.order();
        let none = vec![[ZERO; 3]; system.points.len()];
        let open = system.open.clone();
        let factor = system
            .factored(&none, &open, &order)
            .map_err(|why| format!("nothing was changed: {why}"))?;
        let x = factor.solve(&system.right);
        let placed = system.places(&x);
        free.iter()
            .for_each(|&v| by[v] = sub(placed[v], system.from[v]));
    }

    let hanging: Vec<usize> = used
        .iter()
        .copied()
        .filter(|&v| hangs[v] && !locked(v))
        .collect();
    let moves = net.even(working, &hanging, &by, &[])?;
    hanging
        .iter()
        .zip(moves)
        .for_each(|(&v, moved)| by[v] = moved);

    // All that is not bent goes with what is around it that is.
    let under = Under::new(working, &net, bent, unit);
    for piece in loose.values() {
        let own: Vec<usize> = piece
            .iter()
            .copied()
            .filter(|&v| carried[v].is_none())
            .collect();
        let moves = under.along(&own, &by)?;
        own.iter().zip(moves).for_each(|(&v, moved)| by[v] = moved);
    }
    let by = (0..count)
        .map(|v| if locked(v) { ZERO } else { by[net.first[v]] })
        .collect();
    let carried = (0..count)
        .map(|v| carried[net.first[v]].is_some())
        .collect();
    let locks = (!partly.is_empty()).then(|| {
        let names = Vec::from_iter(partly).join(", ");
        let locks = working.locks_on(|v| working.locked[v] && stay.contains(&net.first[v])).join(",");
        format!(
            "partly on points that stay, as they are locked by {locks}: {names}. The surface beside them bends \
             sharply; to have all go as told, modelique undo, then modelique mesh unlock {locks}"
        )
    });
    Ok(Spread {
        by,
        carried,
        said,
        locks,
    })
}

// The points that a place counts as being on.
fn on(spot: &Spot) -> impl Iterator<Item = usize> {
    let Spot { corners, parts } = *spot;
    (0..3)
        .filter(move |&k| parts[k] > SLIGHT)
        .map(move |k| corners[k])
}

fn held(working: &Working, what: &str, these: impl Fn(usize) -> bool) -> String {
    let locks = working
        .locks_on(|v| working.locked[v] && these(v))
        .join(", ");
    format!(
        "nothing was changed: {what} cannot move, as it is locked by {locks}; modelique mesh unlock opens it"
    )
}

// The points of a part that is kept whole, by what carries them.
#[allow(clippy::too_many_arguments)]
fn parts<'a>(
    working: &Working,
    marked: &Marked,
    moves: &'a Moves,
    net: &Net,
    whole: &Whole,
    used: &[usize],
    loose: &BTreeMap<usize, Vec<usize>>,
    bent: &dyn Fn(usize) -> bool,
) -> Result<Vec<(Carrier<'a>, Vec<usize>)>, String> {
    let (co, frame) = (&working.co, &marked.form.frame);
    let selected = selected(working, net, &whole.name);
    let openings: Vec<&Opening> = moves
        .openings
        .iter()
        .filter(|opening| opening.name == whole.with)
        .collect();
    if !openings.is_empty() {
        let of = |(k, opening): (usize, &&'a Opening)| {
            let view = Seen::new(opening);
            let these = match &selected {
                // Of a selection on both sides each part goes with its own.
                Some(these) => {
                    let own = |p: V3| openings.len() < 2 || (frame.side(p) < 0.0) == (k == 1);
                    these.iter().copied().filter(|&v| own(co[v])).collect()
                }
                None => within(co, &view, frame.unit, used, loose, bent),
            };
            (Carrier::Opening(opening), these)
        };
        return Ok(openings.iter().enumerate().map(of).collect());
    }
    let pulls: Vec<&Pull> = moves
        .pulls
        .iter()
        .filter(|pull| pull.name == whole.with)
        .collect();
    let shift = |(pull, these): (&&Pull, Vec<usize>)| (Carrier::Shift(pull.by), these);
    if let Some(these) = selected {
        let own = |side: usize| {
            let own = |v: &usize| pulls.len() < 2 || (frame.side(co[*v]) < 0.0) == (side == 1);
            these.iter().copied().filter(own).collect()
        };
        return Ok(pulls.iter().zip((0..).map(own)).map(shift).collect());
    }
    let lacking = whole.span.iter().find(|name| !marked.finds.has(name));
    let why = match lacking {
        _ if whole.span.is_empty() => Some(format!("there is no selection {}", whole.name)),
        Some(name) => Some(format!("{name}, which says where it is, is not marked")),
        None => None,
    };
    if let Some(why) = why {
        return match pulls.iter().all(|pull| pull.by == ZERO) {
            true => Ok(Vec::new()),
            false => Err(format!(
                "nothing was changed: {} goes along with {}, but {why}; mark what is lacking, or select the part under \
                 the name {}",
                whole.name, whole.with, whole.name
            )),
        };
    }
    let spans = spans(marked, whole);
    let own = spans
        .iter()
        .map(|corners| behind(co, marked, net, corners, used, loose, bent));
    Ok(pulls.iter().zip(own).map(shift).collect())
}

// The move of places that are not points of the mesh: that of the nearest place on it that looks
// the same way.
pub(crate) fn carried(
    working: &Working,
    by: &[V3],
    places: &[V3],
    normals: &[V3],
    reach: f64,
) -> Vec<V3> {
    let triangles = working.triangles_of(Body::Mesh);
    let surface = Surface::new(&working.co, triangles.into_iter(), reach);
    let all: Vec<usize> = (0..places.len()).collect();
    shared(&all, 256, |&v, out| {
        out.push(add(
            places[v],
            surface.hit(places[v], normals[v]).spot.of(by),
        ))
    })
}
