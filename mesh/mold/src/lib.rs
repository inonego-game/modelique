/* BLOCK_HEADER_BEGIN =======================================================================
File    : lib.rs
Updated : 2026-12-31

# Description
Mold the shape of a mesh: named points on a shape, found by rules that the user gives. Measure by
them, change the shape by moving them, and fit a mesh onto its source by them.

# Notes and constraints
All that is known about what a mesh stands for is in the sheet of rules. Kept in work/shaping.json
under "mold": the sheet as "rules", "frame of mesh" and "frame of source" (which way is what on a
surface), "front of source", and the picked places. What is found is not kept: it is found anew
from the picked places whenever it is asked for. The marks `mold` are written by every command
here; those of the source are filed under the name "source".
========================================================================= BLOCK_HEADER_END */

//! Mold the shape of a mesh by named points.

mod cloth;
mod curve;
mod cut;
mod dense;
mod find;
mod fit;
mod follow;
mod ground;
mod line;
mod lumps;
mod marked;
mod middle;
mod net;
mod pair;
mod parts;
mod pocket;
mod proud;
mod rim;
mod rows;
mod rules;
mod spread;

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use modelique_core::camera::Front;
use modelique_core::command::{Args, Command, Opt, Touches};
use modelique_core::folder::Folder;
use modelique_core::run::{Context, Failure, Reply, work_folder};
use modelique_core::symmetry::ONE_SIDE;
use modelique_mesh::edit::{Committed, Editing};
use modelique_mesh::faces::Worse;
use modelique_mesh::pick::{self, At};
use modelique_mesh::vec3::*;
use modelique_mesh::working::{Body, Choice, PART, Working};
use modelique_mesh_solve::way::toward;

use crate::follow::Told;
use crate::marked::Marked;
use crate::rules::{Course, Rules, Way, way};

// ------------------------------------------------------------
/// The name of this part, and of what it keeps in the folder.
// ------------------------------------------------------------
const NAME: &str = "mold";

// Units: how far a place on the mesh that looks the same way as one of the source may be from it.
const REACH: f64 = 0.3;
// Units: a point that the rules find this far from where it was moved to is told.
const ELSEWHERE: f64 = 0.05;
// How far off a point may end, of the way it was told to go, before it is told.
const OFF: f64 = 0.1;

const MARK: Command = Command {
    name: "mold mark",
    about: "say roughly where points are in a picture; the rules find them exactly\n\
            The pixels are those of a picture that render drew; the picture says whether the points are those of the \
            mesh or of the source (render --on source). A line takes several places, <line>=<x>,<y>/<x>,<y>, and a \
            point of the mesh can be given by its number, <point>=#<number>. Points that are not named stay.",
    words: &[],
    options: &[
        Opt {
            name: "--rules",
            value: "<file>",
            default: "",
            about: "the sheet that says how each point is found (remembered)",
        },
        Opt {
            name: "--view",
            value: "<name>",
            default: "",
            about: "the picture that the pixels of --at are of",
        },
        Opt {
            name: "--at",
            value: "\"<point>=<x>,<y> ...\"",
            default: "",
            about: "where the points roughly are",
        },
        Opt {
            name: "--front",
            value: "-y|+y|-x|+x",
            default: "",
            about: "the side that is the front of the source, where that is not the one of the mesh",
        },
        Opt {
            name: "--drop",
            value: "<name,...>",
            default: "",
            about: "forget what was picked for these points, lines or rims, on the mesh and on the source",
        },
        PART,
    ],
    touches: Touches::Changes,
    run: mark,
};

const MEASURE: Command = Command {
    name: "mold measure",
    about: "distances and shares between the marked points, and draw the marks `mold` anew",
    words: &[],
    options: &[
        Opt {
            name: "--against",
            value: "<file>",
            default: "",
            about: "lines `<point> <low> <high>` to compare the shares with",
        },
        PART,
    ],
    touches: Touches::Reads,
    run: measure,
};

const MOVE: Command = Command {
    name: "mold move",
    about: "move a point or a rim; the rules say what follows, and the surface between goes along smoothly",
    words: &["<point>"],
    options: &[
        Opt {
            name: "--by",
            value: "<way>=<n>,...",
            default: "",
            about: "units to the front, back, up, down, out (from the middle) or in: front=0.05,up=-0.03",
        },
        Opt {
            name: "--to",
            value: "<share>",
            default: "",
            about: "lie at this share of the way that measure shows for the point",
        },
        Opt {
            name: "--scale",
            value: "<n>",
            default: "",
            about: "make a rim larger around its center, with what is in it; may go with --by",
        },
        Opt {
            name: "--alone",
            value: "",
            default: "",
            about: "no other point follows, whatever the rules say",
        },
        PART,
        ONE_SIDE,
    ],
    touches: Touches::Changes,
    run: move_point,
};

const FIT: Command = Command {
    name: "mold fit",
    about: "put the mesh on the source by the points and lines that are marked on both",
    words: &[],
    options: &[PART, ONE_SIDE],
    touches: Touches::Changes,
    run: fit_on,
};

// ----------------------------------------------------------------------
/// The commands of this part. Their names follow the section's, as in
/// `mesh mold ...`, so each starts with `mold`.
// ----------------------------------------------------------------------
pub const COMMANDS: &[Command] = &[MARK, MEASURE, MOVE, FIT];

// The points and lines of the rules that places are given for.
fn picked(working: &Working, text: &str, rules: &Rules) -> Result<Vec<(String, Vec<At>)>, String> {
    let known: Vec<&str> = rules.picked().collect();
    let takes = |(name, places): &(String, Vec<At>)| -> Result<(), String> {
        let name = name.as_str();
        let line = rules.curve(name).is_some();
        if line && places.len() < 2 {
            return Err(format!(
                "{name} is a line and takes several places: {name}=<x>,<y>/<x>,<y>/..."
            ));
        }
        if !line && places.len() > 1 {
            return Err(format!("{name} is a point and takes one place"));
        }
        let of_rim = rules.curve(name).and_then(|curve| match &curve.course {
            Course::Inner(rim) | Course::Outer(rim) => rules.rim_of(rim),
            _ => None,
        });
        if let Some(rim) = of_rim {
            return Err(format!(
                "{name} goes around {}; pick {} instead",
                rim.name,
                rim.ends.join(", ")
            ));
        }
        if !known.contains(&name) && !line {
            return Err(match rules.names().any(|known| known == name) {
                true => format!("{name} is found from other points and need not be picked"),
                false => format!(
                    "the rules have no point {name}; to pick are: {}",
                    known.join(", ")
                ),
            });
        }
        Ok(())
    };
    let picked = pick::read(working, text)?;
    picked.iter().try_for_each(takes)?;
    Ok(picked)
}

// Write what is found now for pictures. What was written stays written where this fails.
fn draw(folder: &Folder, choice: &Choice) -> Vec<String> {
    match Working::open(folder, choice).and_then(|working| marked::draw_marks(&working)) {
        Ok(_) => Vec::new(),
        Err(why) => vec![format!("the marks were not written: {why}")],
    }
}

fn mark(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let folder = work_folder(args, context)?;
    let choice = Choice::of(args);
    let rules = args
        .get("--rules")
        .map(|path| context.text(path))
        .transpose()?;
    let front = args
        .get("--front")
        .map(|_| args.one_of("--front", &Front::NAMES))
        .transpose()?;
    let front = front.and_then(Front::parse);
    let mut edit = Editing::open(&folder, args.state()?, &choice, &mut |line| {
        context.notice(line)
    })?;

    let mut said = Vec::new();
    if let Some(rules) = rules {
        marked::take_rules(&mut edit, rules)?;
    }
    if let Some(names) = args.get("--drop") {
        said.extend(marked::drop(&mut edit, names)?);
    }
    // Alone, new rules or a dropped point say enough; a picture or a front says how to read --at.
    let alone = args.has("--rules") || args.has("--drop");
    if args.has("--at") || args.has("--view") || front.is_some() || !alone {
        let picked = picked(&edit, args.need("--at")?, &marked::rules(&edit)?)?;
        said.extend(marked::mark(&mut edit, args.get("--view"), front, &picked)?);
    }
    said.extend(marked::waiting(&edit, &marked::rules(&edit)?));
    said.extend(marked::lost(&edit)?);
    let done = edit.commit(&args.line(), &mut |line| context.notice(line))?;
    said.extend(draw(&folder, &choice));
    said.push("look whether they are where they should be: modelique render --marks mold".into());

    Ok(reply(said, done.state))
}

fn reply(said: Vec<String>, state: u64) -> Reply {
    let mut reply = Reply::new();
    reply.set("said", said.clone());
    said.into_iter().for_each(|line| reply.line(line));
    reply.state(state);
    reply
}

// The same after a change, with the faults there are more of than before.
fn changed(mut said: Vec<String>, done: &Committed, after: Vec<String>) -> Reply {
    let worse: Vec<String> = done.worse.iter().map(Worse::to_string).collect();
    said.extend(worse.iter().cloned());
    said.extend(after);
    let mut reply = reply(said, done.state);
    reply.set("worse", worse);
    reply
}

// What a point is compared with: from where to where its share may be.
fn ranges(context: &Context, path: &str) -> Result<HashMap<String, [f64; 2]>, String> {
    let text = context.text(path)?;
    let lines = text
        .lines()
        .map(|line| line.split('#').next().unwrap_or_default());
    let lines = lines
        .map(|line| line.split_whitespace().collect::<Vec<_>>())
        .filter(|words| !words.is_empty());
    let range = |words: Vec<&str>| {
        let numbers: Vec<f64> = words[1..]
            .iter()
            .filter_map(|word| word.parse().ok())
            .collect();
        let range = <[f64; 2]>::try_from(numbers)
            .ok()
            .filter(|_| words.len() == 3);
        let range = range
            .ok_or_else(|| format!("{path}: '{}' is not <point> <low> <high>", words.join(" ")))?;
        if range[0] > range[1] {
            return Err(format!(
                "{path}: in '{}' the low end is above the high one",
                words.join(" ")
            ));
        }
        Ok((words[0].to_string(), range))
    };
    lines.map(range).collect()
}

fn measure(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let ranges = args
        .get("--against")
        .map(|path| ranges(context, path))
        .transpose()?
        .unwrap_or_default();
    let working = Working::open(&work_folder(args, context)?, &Choice::of(args))?;
    let rules = marked::rules(&working)?;
    let mut said = Vec::new();
    let mut data = Map::new();
    let has = |name: &String| rules.ratios.iter().any(|ratio| ratio.points.contains(name));
    let mut other: Vec<&str> = ranges
        .keys()
        .filter(|name| !has(name))
        .map(String::as_str)
        .collect();
    if !other.is_empty() {
        other.sort_unstable();
        said.push(format!(
            "the ranges of {} are not used: the rules have no such ratio",
            other.join(", ")
        ));
    }
    for body in [Body::Mesh, Body::Source] {
        if let Some(marked) = marked::read(&working, &rules, body)? {
            let (lines, values) = measured(&marked, &rules, &ranges);
            said.extend(lines);
            data.insert(body.name().into(), values);
        }
    }
    said.extend(marked::waiting(&working, &rules));
    if data.is_empty() {
        said.push("no points are marked yet; pick them with modelique mesh mold mark --at".into());
    } else {
        marked::draw_marks(&working)?;
    }

    let mut reply = reply(said, working.state());
    for (name, values) in data {
        reply.set(&name, values);
    }
    Ok(reply)
}

// How far along the line from one place to another a third one is, and how far off to the front of it, in units.
fn share(marked: &Marked, from: V3, to: V3, at: V3) -> Option<(f64, f64)> {
    let along = follow::passed(from, to, at)?;
    let off = sub(at, add(from, scale(sub(to, from), along)));
    Some((
        along,
        norm(off) * dot(off, marked.form.frame.front).signum() / marked.form.frame.unit,
    ))
}

// What there is to tell about the points of a surface, in words and as values.
fn measured(
    marked: &Marked,
    rules: &Rules,
    ranges: &HashMap<String, [f64; 2]>,
) -> (Vec<String>, Value) {
    let frame = &marked.form.frame;
    let first = |name: &str| {
        marked
            .finds
            .places(name, marked.form.co)
            .map(|places| places[0])
    };
    let mut said = vec![format!(
        "on the {}, in units of {:.*}:",
        marked.body.name(),
        decimals(frame.unit),
        frame.unit
    )];
    let (mut shares, mut rims, mut points) = (Vec::new(), Vec::new(), Vec::new());
    for ratio in &rules.ratios {
        let (Some(from), Some(to)) = (first(&ratio.from), first(&ratio.to)) else {
            said.push(format!(
                "  no shares from {} to {}, as not both are marked",
                ratio.from, ratio.to
            ));
            continue;
        };
        said.push(format!(
            "  share of the way from {} to {}, and how far before the line",
            ratio.from, ratio.to
        ));
        for name in &ratio.points {
            let Some(at) = first(name) else {
                said.push(format!("    {name}: not marked"));
                continue;
            };
            let Some((along, off)) = share(marked, from, to, at) else {
                said.push(format!(
                    "    {name}: no share, as {} and {} are at the same place",
                    ratio.from, ratio.to
                ));
                continue;
            };
            let compared = ranges
                .get(name)
                .map_or(String::new(), |[low, high]| match along {
                    _ if along < *low => {
                        format!("  [{low:.3} to {high:.3}] below by {:.3}", low - along)
                    }
                    _ if along > *high => {
                        format!("  [{low:.3} to {high:.3}] above by {:.3}", along - high)
                    }
                    _ => format!("  [{low:.3} to {high:.3}] inside"),
                });
            said.push(format!("    {name}: {along:.3}, {off:.3}{compared}"));
            shares.push(json!({"point": name, "from": ratio.from, "to": ratio.to, "share": along, "off": off}));
        }
    }
    for (name, rings) in &marked.finds.rings {
        let [wide, high] = rings[0].size(marked.form.co).map(|size| size / frame.unit);
        said.push(format!("  {name}: {wide:.3} wide, {high:.3} high"));
        rims.push(json!({"name": name, "wide": wide, "high": high}));
    }
    let origin = first(&rules.unit[0]).unwrap_or(ZERO);
    said.push(format!("  front, up and out from {}", rules.unit[0]));
    for (name, spots) in &marked.finds.points {
        let at = marked.at(&spots[0]);
        let to = |way: V3| dot(sub(at, origin), way) / frame.unit;
        let out = (spots.len() > 1).then(|| frame.side(at) / frame.unit);
        let written = out.map_or(String::new(), |out| format!(", {out:.3}"));
        said.push(format!(
            "    {name}: {:.3}, {:.3}{written}",
            to(frame.front),
            to(frame.up)
        ));
        points
            .push(json!({"name": name, "front": to(frame.front), "up": to(frame.up), "out": out}));
    }
    let lost = marked.finds.lost.iter().map(|lost| &lost.why);
    said.extend(
        marked
            .finds
            .said
            .iter()
            .chain(lost)
            .map(|said| format!("  {said}")),
    );
    let values = json!({"unit": frame.unit, "shares": shares, "rims": rims, "points": points});
    (said, values)
}

// "front=0.05,up=-0.03"
fn by(text: &str) -> Result<Way, String> {
    let mut out = [0.0; 3];
    for part in text.split(',').map(str::trim) {
        let (name, by) = part
            .split_once('=')
            .ok_or_else(|| format!("--by: '{part}' is not <way>=<units>"))?;
        let by: f64 = by
            .parse()
            .ok()
            .filter(|by: &f64| by.is_finite())
            .ok_or_else(|| format!("--by: '{by}' is not a number of units"))?;
        let way = way(name).map_err(|why| format!("--by: {why}"))?;
        (0..3).for_each(|k| out[k] += way[k] * by);
    }
    Ok(out)
}

// What a move is told by its options.
fn told(args: &Args) -> Result<Told, String> {
    let shift = args.get("--by").map(by).transpose()?;
    match (shift, args.has("--to"), args.has("--scale")) {
        (Some(by), false, false) => Ok(Told::By(by)),
        (None, true, false) => {
            let [share] = args.reals("--to")?;
            Ok(Told::To(share))
        }
        (by, false, true) => {
            let [size] = args.reals("--scale")?;
            if size <= 0.0 {
                return Err("--scale is a number above 0; 1 leaves the size as it is".into());
            }
            Ok(Told::Rim {
                size,
                by: by.unwrap_or_default(),
            })
        }
        (_, true, _) => Err("--to says all; leave --by and --scale out".into()),
        (None, false, false) => Err("mold move needs --by, --to or --scale".into()),
    }
}

fn move_point(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let name = args.need("<point>")?;
    let told = told(args)?;
    let folder = work_folder(args, context)?;
    let choice = Choice::of(args);
    let mut edit = Editing::open(&folder, args.state()?, &choice, &mut |line| {
        context.notice(line)
    })?;
    let rules = marked::rules(&edit)?;
    marked::renew(&mut edit, &rules)?;
    let marked =
        marked::read(&edit, &rules, Body::Mesh)?.ok_or("no points are marked on the mesh yet")?;
    let unit = marked.form.frame.unit;
    let moves = follow::moves(&marked, &rules, name, told, args.has("--alone"))?;
    let spread = spread::spread(&edit, &marked, &rules, &moves)?;
    let to: Vec<V3> = edit
        .co
        .iter()
        .zip(&spread.by)
        .map(|(&p, &by)| add(p, by))
        .collect();
    let went = toward(&edit, &to, &vec![true; to.len()]);
    let of_way = went
        .said("Take it back with modelique undo and move it less, or tidy the mesh there first");
    let co = went.co;
    let by: Vec<V3> = co
        .iter()
        .zip(&edit.co)
        .map(|(&now, &was)| sub(now, was))
        .collect();
    let far = by.iter().map(|&by| norm(by)).fold(0.0, f64::max) / unit;
    let count = by.iter().filter(|&&by| norm(by) > 1e-6 * unit).count();

    let mut said: Vec<String> = Vec::new();
    for pull in moves
        .pulls
        .iter()
        .filter(|pull| pull.side == 0 && norm(pull.by) > 1e-4 * unit)
    {
        let frame = &marked.form.frame;
        let [front, up, out] =
            [frame.front, frame.up, frame.out].map(|way| dot(pull.spot.of(&by), way) / unit);
        said.push(format!(
            "  {}: front {front:.3}, up {up:.3}, out {out:.3}",
            pull.name
        ));
    }
    let wanted: Vec<(String, V3)> = moves
        .pulls
        .iter()
        .filter(|pull| {
            pull.side == 0 && (pull.name == name || rules.picked().any(|name| name == pull.name))
        })
        .map(|pull| (pull.name.clone(), pull.spot.of(&co)))
        .collect();
    said.insert(
        0,
        format!("moved {count} points, the furthest {far:.3} units; the named ones by:"),
    );
    // What goes along as part of a whole is said to do so.
    let missed = moves.pulls.iter().filter(|pull| {
        let part = pull.spot.corners.iter().any(|&v| spread.carried[v]);
        (pull.name == name || !part)
            && distance(pull.spot.of(&by), pull.by) > OFF * norm(pull.by).max(ELSEWHERE * unit)
    });
    let mut missed: Vec<String> = missed
        .map(|pull| {
            format!(
                "{} by {:.3}",
                pull.name,
                distance(pull.spot.of(&by), pull.by) / unit
            )
        })
        .collect();
    missed.dedup();
    if !missed.is_empty() {
        said.push(format!(
            "not where they were told to go, in units: {}",
            missed.join(", ")
        ));
    }
    // Where a lock is in the way, that is the reason for all else.
    said.extend(
        spread
            .locks
            .clone()
            .or_else(|| follow::swell(&marked, &moves, &spread)),
    );
    said.extend(of_way);
    said.extend(moves.said);
    said.extend(spread.said);
    if count == 0 {
        said.push("nothing moved; the mesh is as it was".into());
        let mut reply = reply(said, edit.state());
        reply.set("moved", 0);
        return Ok(reply);
    }

    let shape = match edit.shape == edit.co {
        true => co.clone(),
        false => spread::carried(
            &edit,
            &by,
            &edit.shape,
            &edit.mesh.normals(&edit.shape),
            REACH * unit,
        ),
    };
    // What the mesh was made on goes along, so that it still can be kept on it. Another model stays what it is.
    let goes = edit.on_source();
    let source = edit.source.as_ref().map(|source| match goes {
        Some(true) => spread::carried(
            &edit,
            &by,
            &source.co,
            &normals(&source.co, &source.triangles),
            REACH * unit,
        ),
        _ => source.co.clone(),
    });
    said.extend(goes.map(|goes| match goes {
        true => "the source goes along, as the mesh lies on it".to_string(),
        false => "the source stays as it is, as the mesh does not lie on it".to_string(),
    }));

    edit.reshape(co, shape, source)?;
    // The rules find the points anew on the shape as it is now. Those found from others lie where these say.
    if let Ok(Some(now)) = marked::read(&edit, &rules, Body::Mesh) {
        for (name, wanted) in wanted {
            let Some(spots) = now.finds.point(&name) else {
                continue;
            };
            let off = distance(now.at(&spots[0]), wanted) / unit;
            if off > ELSEWHERE {
                said.push(format!(
                    "{name} is now found {off:.3} units from where it was moved to; look at it"
                ));
            }
        }
    }
    // The shape is as it was asked for even where the rules lose a point.
    said.extend(marked::lost(&edit)?);
    let done = edit.commit(&args.line(), &mut |line| context.notice(line))?;
    let mut after = draw(&folder, &choice);
    after.push("applied. Look at it with: modelique render --outline last | take it back with: modelique undo".into());

    let mut reply = changed(said, &done, after);
    reply.set("moved", count);
    reply.set("furthest", far);
    Ok(reply)
}

fn fit_on(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let folder = work_folder(args, context)?;
    let choice = Choice::of(args);
    let mut edit = Editing::open(&folder, args.state()?, &choice, &mut |line| {
        context.notice(line)
    })?;
    let rules = marked::rules(&edit)?;
    let fit::Fitted { mut said, selected } = fit::fit(&mut edit, &rules)?;
    edit.keep_stood()?;
    said.extend(marked::lost(&edit)?);
    let done = edit.commit(&args.line(), &mut |line| context.notice(line))?;
    let mut after = draw(&folder, &choice);
    if !selected.is_empty() {
        let names = selected.join(",");
        after.push(format!("selected as {names}; before evening out the mesh keep them: modelique mesh lock {names}"));
    }
    after.push(
        "applied. Look at it with: modelique render --compare | take it back with: modelique undo"
            .into(),
    );

    let mut reply = changed(said, &done, after);
    reply.set("selected", selected);
    Ok(reply)
}

// Where a surface looks at each of its points.
fn normals(co: &[V3], triangles: &[[usize; 3]]) -> Vec<V3> {
    let mut out = vec![ZERO; co.len()];
    for &[a, b, c] in triangles {
        let area = cross(sub(co[b], co[a]), sub(co[c], co[a]));
        [a, b, c]
            .into_iter()
            .for_each(|v| out[v] = add(out[v], area));
    }
    out.into_iter().map(unit).collect()
}
