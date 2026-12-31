/* BLOCK_HEADER_BEGIN =======================================================================
File    : marked.rs
Updated : 2026-12-31

# Description
What is known about the points of the mesh and of the source: the rules and picked places kept in
the working folder, and the points they lead to.
========================================================================= BLOCK_HEADER_END */

use std::collections::HashMap;

use modelique_core::camera::Front;
use modelique_core::marks::MarkFile;
use modelique_mesh::edit::Editing;
use modelique_mesh::marks::{Color, Marks};
use modelique_mesh::pick::{At, sights};
use modelique_mesh::places::Place;
use modelique_mesh::surface::{Hit, Spot, Surface, pieces};
use modelique_mesh::vec3::*;
use modelique_mesh::working::{Body, Working};
use serde_json::{Value, json};

use crate::NAME;
use crate::curve::nth;
use crate::find::{Finds, Form, Lost};
use crate::middle::{self, Frame};
use crate::net::{Net, span};
use crate::rules::Rules;

const LEGEND: &str = "orange: found near a picked place | blue: found from other points | red line: edge around an \
                      opening | green line: a line of the rules | names are written on the first side only";
// How many states of parts the file of marks holds at most.
const KEPT: usize = 24;
const PICKED: Color = [255, 150, 40];
const WORKED_OUT: Color = [70, 150, 255];
const EDGE: Color = [230, 50, 40];
const LINE: Color = [40, 170, 80];
// Of the size of the surface: two places nearer than that are the same one.
const SAME: f64 = 1e-4;
// How square a line of sight has to be to the middle to say where it meets it.
const SQUARE: f64 = 0.2;
// Units: how close to a line of sight the skin is as near to it as can be.
const BESIDE: f64 = 0.1;
// Units: how far beside a picked place an edge may be, how far apart one looks for it, and how much
// deeper it is behind an edge than on it.
const ASIDE: f64 = 0.08;
const STRIDE: f64 = 0.005;
const DEEPER: f64 = 0.05;
// Units: how deep it counts where there is nothing at all.
const NOTHING: f64 = 1e4;
// In how many directions an edge is looked for, and how often the last stride is halved to find it.
const TURNS: usize = 32;
const CLOSER: usize = 12;

// The points of one of the two surfaces.
pub(crate) struct Marked<'a> {
    pub(crate) body: Body,
    pub(crate) form: Form<'a>,
    pub(crate) finds: Finds,
}

// The rules that are kept in the folder.
pub(crate) fn rules(working: &Working) -> Result<Rules, String> {
    let text = working.note(NAME, "rules").as_str();
    Rules::read(
        text.ok_or("no points are marked yet; begin with modelique mesh mold mark --rules <file>")?,
    )
}

// Go by other rules from now on. What was found out about the middle by other ones says nothing any
// more.
pub(crate) fn take_rules(edit: &mut Editing, text: String) -> Result<(), String> {
    let new = Rules::read(&text)?;
    let same = rules(edit).is_ok_and(|old| old.unit == new.unit && old.middle == new.middle);
    edit.set_note(NAME, "rules", text.into())?;
    if !same {
        for body in [Body::Mesh, Body::Source] {
            edit.set_note(NAME, &note_of(body), Value::Null)?;
        }
    }
    Ok(())
}

// Tell where points were picked that the rules of now have not begun with.
pub(crate) fn waiting(working: &Working, rules: &Rules) -> Vec<String> {
    let waits = |body: &Body| {
        !working.places(NAME, *body).is_empty() && working.note(NAME, &note_of(*body)).is_null()
    };
    let said = |body: Body| {
        let unit = rules.unit.join(" and ");
        format!(
            "on the {} pick {unit} again, as these rules begin with them",
            body.name()
        )
    };
    [Body::Mesh, Body::Source]
        .into_iter()
        .filter(waits)
        .map(said)
        .collect()
}

// What the front of the source is kept under where it is not that of the mesh.
pub(crate) const FRONT: &str = "front of source";

fn note_of(body: Body) -> String {
    format!("frame of {}", body.name())
}

fn read_frame(found: &Value) -> Option<Frame> {
    let three = |name: &str| -> Option<V3> {
        Some([
            found[name][0].as_f64()?,
            found[name][1].as_f64()?,
            found[name][2].as_f64()?,
        ])
    };
    let frame = Frame::new(three("front")?, three("out")?, found["middle"].as_f64()?);
    Some(Frame {
        alike: found["alike"].as_bool()?,
        ..frame
    })
}

// Keep which way is what on a surface. How long a unit is follows from the points, wherever these
// are by then.
pub(crate) fn put_frame(edit: &mut Editing, body: Body, frame: &Frame) -> Result<(), String> {
    let mut kept = json!({ "front": frame.front, "out": frame.out, "middle": frame.middle, "alike": frame.alike });
    if body == Body::Mesh && !edit.mirrorings().is_null() {
        kept["mirrored"] = edit.mirrorings().clone();
    }
    edit.set_note(NAME, &note_of(body), kept)
}

// The frame kept for a surface. The plane in the middle of a half is not that of the whole, so where
// a part that the unit is measured on was mirrored since it was found, that of the mesh is found anew,
// on the pieces those points are on, as `mark` finds it.
fn kept_frame(working: &Working, rules: &Rules, body: Body) -> Result<Option<Frame>, String> {
    let found = working.note(NAME, &note_of(body));
    let Some(frame) = read_frame(found) else {
        return Ok(None);
    };
    if body != Body::Mesh {
        return Ok(Some(frame));
    }
    let places = working.places(NAME, body);
    let mirrored = places
        .iter()
        .filter(|(name, _)| rules.unit.contains(name))
        .flat_map(|(_, place)| place.spot.corners)
        .any(|v| {
            let part = working.parts()[working.seat(v).part].id.to_string();
            found["mirrored"][&part] != working.mirrorings()[&part]
        });
    if !mirrored {
        return Ok(Some(frame));
    }
    let co = working.points_of(body)?;
    let picks: HashMap<String, V3> = places
        .iter()
        .map(|(name, place)| (name.clone(), place.spot.of(co)))
        .collect();
    let on = ends(rules, body, &picks)?;
    let triangles = working.triangles_of(body);
    let (first, _) = plane(working, body, rules, &largest(co, &triangles))?;
    let unit = distance(on[0], on[1]);
    let near = Form::new(co, triangles, &on, Frame { unit, ..first });
    Ok(Some(plane(working, body, rules, &near.skin)?.0))
}

// Keep the frame of the mesh as it holds now, before the shape is changed.
pub(crate) fn renew(edit: &mut Editing, rules: &Rules) -> Result<(), String> {
    match kept_frame(edit, rules, Body::Mesh)? {
        Some(frame) => put_frame(edit, Body::Mesh, &frame),
        None => Ok(()),
    }
}

// The front of the folder, before the plane in the middle is known. A source may look another way.
fn front(working: &Working, body: Body) -> Result<V3, String> {
    let own = working
        .note(NAME, FRONT)
        .as_str()
        .filter(|_| body == Body::Source);
    Ok((match own.and_then(Front::parse) {
        Some(front) => front,
        None => working.front()?,
    })
    .facing())
}

// The plane in the middle, and how far the two sides are apart where that had to be found out.
fn plane(
    working: &Working,
    body: Body,
    rules: &Rules,
    triangles: &[[usize; 3]],
) -> Result<(Frame, Option<f64>), String> {
    let front = front(working, body)?;
    let out = Frame::beside(front);
    if !rules.middle {
        return Ok((Frame::new(front, out, 0.0), None));
    }
    if let (Body::Mesh, Some(mirror)) = (body, &working.mirror)
        && front[mirror.axis] == 0.0
    {
        let mut axis = ZERO;
        axis[mirror.axis] = if out[mirror.axis] < 0.0 { -1.0 } else { 1.0 };
        let frame = Frame::new(front, axis, axis[mirror.axis] * mirror.origin);
        return Ok((
            Frame {
                alike: true,
                ..frame
            },
            None,
        ));
    }
    let (frame, apart) = middle::find(working.points_of(body)?, triangles, front);
    Ok((frame, Some(apart)))
}

// Which of the triangles are on the largest piece.
fn largest(co: &[V3], triangles: &[[usize; 3]]) -> Vec<[usize; 3]> {
    let piece = pieces(co, triangles);
    triangles
        .iter()
        .zip(piece)
        .filter(|(_, piece)| *piece == 0)
        .map(|(corners, _)| *corners)
        .collect()
}

// The picked places that a unit lies between.
fn ends(rules: &Rules, body: Body, picks: &HashMap<String, V3>) -> Result<Vec<V3>, String> {
    let ends: Option<Vec<V3>> = rules
        .unit
        .iter()
        .map(|name| picks.get(name).copied())
        .collect();
    ends.ok_or_else(|| {
        format!(
            "on the {} pick {} first; all lengths are measured by them",
            body.name(),
            rules.unit.join(" and ")
        )
    })
}

// The frame with the length of a unit: how far apart the two points are found, which says more than
// the places picked for them do.
fn measured(
    rules: &Rules,
    co: &[V3],
    triangles: &[[usize; 3]],
    picks: &HashMap<String, V3>,
    frame: Frame,
) -> Result<Frame, String> {
    let (low, high) = span(triangles.iter().flatten().map(|&v| co[v]));
    let least = SAME * distance(low, high);
    let long = |a: V3, b: V3| {
        let long = distance(a, b);
        if long > least {
            Ok(long)
        } else {
            Err(format!(
                "{} are at the same place",
                rules.unit.join(" and ")
            ))
        }
    };
    let only: HashMap<String, V3> = rules
        .unit
        .iter()
        .filter_map(|name| Some((name.clone(), *picks.get(name)?)))
        .collect();
    let on: Vec<V3> = rules
        .unit
        .iter()
        .filter_map(|name| only.get(name).copied())
        .collect();
    let [a, b] = on[..] else {
        return Err(format!("the unit needs {}", rules.unit.join(" and ")));
    };
    let frame = Frame {
        unit: long(a, b)?,
        ..frame
    };
    let form = Form::new(co, triangles.to_vec(), &on, frame);
    let finds = form.find(rules, &only)?;
    if let Some(lost) = finds.lost.first() {
        return Err(lost.why.clone());
    }
    match rules.unit.each_ref().map(|name| finds.point(name)) {
        [Some(a), Some(b)] => Ok(Frame {
            unit: long(a[0].of(co), b[0].of(co))?,
            ..frame
        }),
        _ => Ok(frame),
    }
}

// The surface to find points on, with what is known about its edges where that is the mesh.
fn form<'a>(working: &Working, body: Body, co: &'a [V3], on: &[V3], frame: Frame) -> Form<'a> {
    let form = Form::new(co, working.triangles_of(body), on, frame);
    Form {
        net: (body == Body::Mesh).then(|| Net::new(working, frame.unit)),
        ..form
    }
}

// Why something is not found any more. All places were fine when they were picked.
pub(crate) fn gone(body: Body, why: &str) -> String {
    format!(
        "on the {}, {why}. If a change of the shape went too far, modelique undo takes it back",
        body.name()
    )
}

// The points as they are found now, or None where none are marked.
pub(crate) fn read<'a>(
    working: &'a Working,
    rules: &Rules,
    body: Body,
) -> Result<Option<Marked<'a>>, String> {
    let Some(frame) = kept_frame(working, rules, body)? else {
        return Ok(None);
    };
    let co = working.points_of(body)?;
    let picks: HashMap<String, V3> = working
        .places(NAME, body)
        .into_iter()
        .map(|(name, place)| (name, place.spot.of(co)))
        .collect();
    let on = ends(rules, body, &picks)?;
    let frame = measured(rules, co, &working.triangles_of(body), &picks, frame)
        .map_err(|why| gone(body, &why))?;
    let form = form(working, body, co, &on, frame);
    let finds = form.find(rules, &picks).map_err(|why| gone(body, &why))?;
    Ok(Some(Marked { body, form, finds }))
}

// Forget the places picked for these points, lines and rims, on both surfaces.
pub(crate) fn drop(edit: &mut Editing, names: &str) -> Result<Vec<String>, String> {
    let rules = rules(edit)?;
    let (mut gone, mut none) = (Vec::new(), Vec::new());
    for name in names.split(',').map(str::trim) {
        let own: Vec<String> = match rules.rims.iter().find(|rim| rim.name == name) {
            Some(rim) => rim.ends.to_vec(),
            None => vec![name.to_string()],
        };
        if own.iter().any(|name| rules.unit.contains(name)) {
            return Err(format!(
                "{name} is needed, as all lengths are measured by {}",
                rules.unit.join(" and ")
            ));
        }
        let line = rules.curve(name).is_some();
        if !line
            && !own
                .iter()
                .all(|name| rules.picked().any(|picked| picked == name))
        {
            let known = rules.picked().collect::<Vec<_>>().join(", ");
            return Err(format!("no place is picked for {name}, only for: {known}"));
        }
        let mut found = false;
        for body in [Body::Mesh, Body::Source] {
            let places: Vec<String> = edit
                .places(NAME, body)
                .into_iter()
                .map(|place| place.0)
                .collect();
            let own: Vec<String> = match line {
                true => (0..)
                    .map(|k| nth(name, k))
                    .take_while(|name| places.contains(name))
                    .collect(),
                false => own
                    .iter()
                    .filter(|name| places.contains(name))
                    .cloned()
                    .collect(),
            };
            found |= !own.is_empty();
            own.iter()
                .try_for_each(|name| edit.set_place(NAME, body, name, None))?;
        }
        if found { &mut gone } else { &mut none }.push(name);
    }
    let mut said = Vec::new();
    if !gone.is_empty() {
        said.push(format!("dropped: {}", gone.join(", ")));
    }
    if !none.is_empty() {
        said.push(format!("nothing was picked for: {}", none.join(", ")));
    }
    Ok(said)
}

// Take the places picked for these names; a line has several.
pub(crate) fn mark(
    edit: &mut Editing,
    view: Option<&str>,
    front: Option<Front>,
    picked: &[(String, Vec<At>)],
) -> Result<Vec<String>, String> {
    let rules = rules(edit)?;
    // Each place under the name it is kept by.
    let one = |(name, places): &(String, Vec<At>)| -> Vec<(String, String, At)> {
        let own = |k: usize| {
            if rules.curve(name).is_some() {
                nth(name, k)
            } else {
                name.clone()
            }
        };
        places
            .iter()
            .enumerate()
            .map(|(k, at)| (name.clone(), own(k), *at))
            .collect()
    };
    let flat: Vec<(String, String, At)> = picked.iter().flat_map(one).collect();
    let (body, sights) = sights(
        edit,
        view,
        &flat.iter().map(|picked| picked.2).collect::<Vec<_>>(),
    )?;
    if let Some(front) = front {
        if body == Body::Mesh {
            let instead = "that of the mesh is set with modelique mesh front";
            return Err(format!(
                "--front is for a source that looks another way; {instead}"
            ));
        }
        edit.set_note(NAME, FRONT, front.name().into())?;
    }
    let co = edit.points_of(body)?.to_vec();
    let triangles = edit.triangles_of(body);
    let mut said = Vec::new();

    let is_unit = |name: &String| rules.unit.contains(name);
    // What is found anew anyway does not ask for what is kept, which the old unit points may not give.
    let anew = front.is_some() || picked.iter().any(|(name, _)| is_unit(name));
    let known = match anew {
        true => None,
        false => kept_frame(edit, &rules, body)?,
    };
    let (mut frame, mut apart) = match known {
        Some(frame) => (frame, None),
        None => plane(edit, body, &rules, &largest(&co, &triangles))?,
    };
    let whole = Surface::new(&co, triangles.iter().copied(), 1.0);
    let known = edit.places(NAME, body);
    let mut picks: HashMap<String, V3> = known
        .iter()
        .map(|(name, place)| (name.clone(), place.spot.of(&co)))
        .collect();
    // Which way one looked at each; a place that is picked anew forgets how that was before.
    let mut ways: HashMap<&str, Option<V3>> = known
        .iter()
        .map(|(name, place)| (name.as_str(), place.way))
        .collect();
    ways.extend(
        flat.iter()
            .zip(&sights)
            .map(|((_, own, _), sight)| (own.as_str(), sight.map(|sight| sight.1))),
    );
    let place = |name: &str, spot: Spot| Place {
        spot,
        way: ways.get(name).copied().flatten(),
    };
    // A line that is picked anew forgets all its places from before.
    let lines = picked
        .iter()
        .filter(|(name, _)| rules.curve(name).is_some());
    let gone = |(name, places): &(String, Vec<At>)| {
        let known: Vec<String> = (0..)
            .map(|k| nth(name, k))
            .take_while(|name| picks.contains_key(name))
            .collect();
        known
            .into_iter()
            .skip(places.len())
            .collect::<Vec<String>>()
    };
    let gone: Vec<String> = lines.flat_map(gone).collect();
    for name in &gone {
        picks.remove(name);
        edit.set_place(NAME, body, name, None)?;
    }
    type Picks = HashMap<String, V3>;
    let mut take = |frame: &Frame,
                    form: Option<&Form>,
                    only: &dyn Fn(&String) -> bool|
     -> Result<Picks, String> {
        for ((name, own, at), sight) in flat
            .iter()
            .zip(&sights)
            .filter(|((name, ..), _)| only(name))
        {
            let on_line = rules
                .points
                .iter()
                .any(|point| point.name == *name && point.on_line);
            let (from, way, pixel) = match (at, sight) {
                (At::Pixel(pixel), Some((from, way))) => (*from, *way, pixel),
                (At::Point(v), _) => {
                    picks.insert(
                        own.clone(),
                        if on_line { frame.drop(co[*v]) } else { co[*v] },
                    );
                    continue;
                }
                _ => continue,
            };
            let square = dot(way, frame.out);
            let place = if on_line && square.abs() > SQUARE {
                sub(from, scale(way, frame.side(from) / square))
            } else if rules.rim_of(name).is_some() {
                beside(form.ok_or("a rim needs the points of the unit")?, from, way)
            } else if let Some((form, (place, off))) = form.and_then(|form| {
                // What looks away is the inside of the other side, seen through a gap.
                let inside = |hit: Hit| dot(hit.normal, way) * form.outward > 0.0;
                let past = rules.on_edge(name) || whole.seen(from, way).is_none_or(inside);
                Some((
                    form,
                    past.then(|| edge(&whole, from, way, form.frame.unit))??,
                ))
            }) {
                let off = off / form.frame.unit;
                said.push(format!(
                    "{name}: picked just past the edge, so it was put on it, {off:.3} units away"
                ));
                place
            } else {
                let hit = whole.seen(from, way).ok_or_else(|| {
                    let view = view.unwrap_or_default();
                    format!(
                        "{name}: there is nothing at {},{} of the picture '{view}'",
                        pixel[0], pixel[1]
                    )
                })?;
                if on_line {
                    frame.drop(hit.place)
                } else {
                    hit.place
                }
            };
            picks.insert(own.clone(), place);
        }
        Ok(picks.clone())
    };

    let mut on = ends(&rules, body, &take(&frame, None, &is_unit)?)?;
    if apart.is_some() {
        // The largest piece need not be the one that the points are on.
        let near = Form::new(
            &co,
            triangles.clone(),
            &on,
            Frame {
                unit: distance(on[0], on[1]),
                ..frame
            },
        );
        (frame, apart) = plane(edit, body, &rules, &near.skin)?;
        on = ends(&rules, body, &take(&frame, None, &is_unit)?)?;
    }
    let frame = measured(
        &rules,
        &co,
        &triangles,
        &take(&frame, None, &is_unit)?,
        frame,
    )?;
    let form = form(edit, body, &co, &on, frame);
    let picks = take(&frame, Some(&form), &|_| true)?;
    let finds = form.find(&rules, &picks)?;
    // What was lost before is no reason not to take others.
    let now = |lost: &&Lost| picked.iter().any(|(name, _)| lost.names.contains(name));
    if let Some(lost) = finds.lost.iter().find(now) {
        return Err(lost.why.clone());
    }
    if let Some(apart) = apart {
        said.push(format!(
            "the plane in the middle was found from the shape; the two sides differ by {:.3} units on average",
            apart / frame.unit
        ));
    }
    put_frame(edit, body, &frame)?;
    for (name, spot) in &finds.picks {
        edit.set_place(NAME, body, name, Some(place(name, *spot)))?;
    }
    for (_, name, _) in flat.iter().filter(|(name, ..)| rules.curve(name).is_some()) {
        let spot = picks.get(name).map(|&p| form.whole.hit(p, ZERO).spot);
        edit.set_place(NAME, body, name, spot.map(|spot| place(name, spot)))?;
    }
    said.push(format!(
        "on the {}, 1 unit is {:.*} long",
        body.name(),
        decimals(frame.unit),
        frame.unit
    ));
    let lines = finds.curves.iter().map(|curve| curve.0.as_str());
    let named: Vec<&str> = finds
        .points
        .iter()
        .map(|point| point.0.as_str())
        .chain(lines)
        .collect();
    said.push(format!("found {}: {}", named.len(), named.join(", ")));
    said.extend(finds.said);
    said.extend(finds.lost.into_iter().map(|lost| lost.why));
    let missing = |name: &&str| finds.missing.iter().any(|missing| missing == name);
    let to_pick: Vec<&str> = rules.picked().filter(missing).collect();
    if !to_pick.is_empty() {
        said.push(format!(
            "still to pick, if they are needed: {}",
            to_pick.join(", ")
        ));
    }
    Ok(said)
}

// The place on a line of sight that is as deep as the skin beside it. At an opening the line itself
// goes on through.
fn beside(form: &Form, from: V3, way: V3) -> V3 {
    let corners = form
        .skin
        .as_flattened()
        .iter()
        .map(|&v| sub(form.co[v], from));
    let near = corners.map(|p| (norm(sub(p, scale(way, dot(p, way)))), dot(p, way)));
    // Of all that is close to the line the first, as the back of the model is there too.
    let close = near.map(|(off, far)| (off.max(BESIDE * form.frame.unit), far));
    let nearest = close.min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    add(from, scale(way, nearest.map_or(0.0, |nearest| nearest.1)))
}

// The place on the nearest edge beside a line of sight and how far off that is, where the line goes
// past the edge to what lies behind it. Nothing where there is no edge close by, or where the line
// meets what ends at it.
fn edge(whole: &Surface, from: V3, way: V3, unit_: f64) -> Option<(V3, f64)> {
    let side = unit(cross(
        way,
        if way[2].abs() < 0.7 {
            [0.0, 0.0, 1.0]
        } else {
            [1.0, 0.0, 0.0]
        },
    ));
    let up = cross(side, way);
    let deep = |p: V3| {
        whole
            .seen(p, way)
            .map_or(NOTHING * unit_, |hit| hit.distance)
    };
    let here = deep(from);
    let falls = |a: f64, b: f64| b - a > DEEPER * unit_;
    let nearest = (0..TURNS).filter_map(|k| {
        let (sin, cos) = (std::f64::consts::TAU * k as f64 / TURNS as f64).sin_cos();
        let to = add(scale(side, cos), scale(up, sin));
        let at = |off: f64| add(from, scale(to, off));
        let mut last = (0.0, here);
        for step in 1..=(ASIDE / STRIDE) as usize {
            let off = step as f64 * STRIDE * unit_;
            let next = (off, deep(at(off)));
            let (mut a, mut b) = (last, next);
            // A slope gets as flat as one likes from close by, an edge does not.
            for _ in 0..CLOSER {
                let off = (a.0 + b.0) / 2.0;
                let middle = (off, deep(at(off)));
                if (middle.1 - a.1).abs() < (b.1 - middle.1).abs() {
                    a = middle
                } else {
                    b = middle
                }
            }
            if falls(a.1, b.1) {
                return Some((a.0, None));
            }
            if falls(b.1, a.1) {
                return Some((b.0, Some(add(at(b.0), scale(way, b.1)))));
            }
            last = next;
        }
        None
    });
    let (off, place) = nearest.min_by(|a, b| a.0.total_cmp(&b.0))?;
    Some((place?, off))
}

// What is found on both surfaces as they are now, and why something is not.
fn both<'a>(working: &'a Working, rules: &Rules) -> (Vec<Marked<'a>>, Vec<String>) {
    let (mut found, mut lost) = (Vec::new(), Vec::new());
    for body in [Body::Mesh, Body::Source] {
        match read(working, rules, body) {
            Ok(None) => {}
            Ok(Some(marked)) => {
                lost.extend(marked.finds.lost.iter().map(|lost| gone(body, &lost.why)));
                found.push(marked);
            }
            Err(why) => lost.push(why),
        }
    }
    (
        found,
        lost.into_iter()
            .map(|why| format!("not all points are found any more: {why}"))
            .collect(),
    )
}

// Tell where points are not found any more.
pub(crate) fn lost(working: &Working) -> Result<Vec<String>, String> {
    Ok(both(working, &rules(working)?).1)
}

// Write what is found, for `render --marks mold`. Returns why something is not found.
pub(crate) fn draw_marks(working: &Working) -> Result<Vec<String>, String> {
    let rules = rules(working)?;
    let (found, lost) = both(working, &rules);
    let on = |body: Body| found.iter().filter(move |marked| marked.body == body);
    let states: Vec<_> = on(Body::Mesh)
        .map(|marked| (marked.form.co, marked.marks(&rules)))
        .collect();
    let mut file = MarkFile {
        legend: LEGEND.into(),
        states: working.mark_states(&states)?,
    };
    if let Some(marked) = on(Body::Source).next() {
        file.states
            .extend(working.source_state(&marked.marks(&rules)));
    }
    keep_earlier(working, &mut file)?;
    working.folder().put_marks(NAME, &file)?;
    Ok(lost)
}

// What was written for earlier shapes stays for a while, so that the marks are still there after
// `undo`.
fn keep_earlier(working: &Working, file: &mut MarkFile) -> Result<(), String> {
    let path = format!("work/marks/{NAME}.json");
    let text = working.folder().read(|view| view.bytes(&path))?;
    // One that cannot be read is written over.
    let Some(before) = text.and_then(|text| MarkFile::parse(&text, NAME).ok()) else {
        return Ok(());
    };
    for state in before.states {
        let again = file
            .states
            .iter()
            .any(|new| new.0 == state.0 && new.1 == state.1);
        if !again && file.states.len() < KEPT {
            file.states.push(state);
        }
    }
    Ok(())
}

impl Marked<'_> {
    pub(crate) fn at(&self, spot: &Spot) -> V3 {
        spot.of(self.form.co)
    }

    fn marks(&self, rules: &Rules) -> Marks {
        let mut marks = Marks::default();
        for (name, spots) in &self.finds.points {
            let derived =
                |point: &&crate::rules::Point| point.name == *name && !point.rule.is_picked();
            let color = if rules.points.iter().any(|point| derived(&point)) {
                WORKED_OUT
            } else {
                PICKED
            };
            for (side, spot) in spots.iter().enumerate() {
                let written = if side == 0 {
                    name.clone()
                } else {
                    String::new()
                };
                marks.places.push((self.at(spot), written, color));
            }
        }
        for ring in self.finds.rings.iter().flat_map(|(_, rings)| rings) {
            let closed = ring
                .points
                .iter()
                .chain(ring.points.first())
                .copied()
                .collect();
            marks.lines.push((closed, EDGE));
        }
        for line in self.finds.curves.iter().flat_map(|(_, lines)| lines) {
            marks
                .lines
                .push((line.iter().map(|spot| self.at(spot)).collect(), LINE));
        }
        marks
    }
}
