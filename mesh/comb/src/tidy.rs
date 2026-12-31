/* BLOCK_HEADER_BEGIN =======================================================================
File    : tidy.rs
Updated : 2026-12-31

# Description
`mesh comb tidy`: moves the points of a selection and the rows around it so that the lines run
smoothly, and tells what came of it.

# Notes and constraints
The new places are always written; whoever asked judges them and takes them back with `undo`. What
is given with --breaks and --loose is kept in the same step, so that one `undo` takes back all.
========================================================================= BLOCK_HEADER_END */

use serde_json::{Value, json};

use modelique_core::command::{Args, Command, Opt, Touches};
use modelique_core::run::{Context, Failure, Reply, work_folder};
use modelique_core::settings::User;
use modelique_core::symmetry::ONE_SIDE;
use modelique_mesh::edit::Editing;
use modelique_mesh::faces::{CROSSED, Faults, LAPPED};
use modelique_mesh::marks::Marks;
use modelique_mesh::mesh::steps;
use modelique_mesh::vec3::*;
use modelique_mesh::working::PART;
use modelique_mesh_solve::PROCESSOR;
use modelique_mesh_solve::aim::Reached;
use modelique_mesh_solve::card::Card;

use crate::area::Area;
use crate::keep::{area, choice, remember};
use crate::report::{KINDS, Report, risen};
use crate::{BREAKS, LOOSE, MARGIN, lines, marks, outline, solve};

// ------------------------------------------------------------
/// `mesh comb tidy`.
// ------------------------------------------------------------
pub(crate) const TIDY: Command = Command {
    name: "comb tidy",
    about: "smooth the flow of a selection\n\
            Moves the points of the selection and of the rows around it: outlines of openings become smooth, bends, \
            cell sizes and band widths even, and flat or folded faces open. Nothing is made to run through itself \
            or to turn over. No face is added or removed. Judge the result, and undo what is not wanted.",
    words: &[],
    options: &[
        PART,
        Opt {
            name: "--region",
            value: "<name>",
            default: "",
            about: "the selection to work on; it has to be given",
        },
        BREAKS,
        LOOSE,
        MARGIN,
        PROCESSOR,
        ONE_SIDE,
    ],
    touches: Touches::Changes,
    run,
};

// What tidying an area came to.
struct Solved {
    co: Vec<V3>,
    said: Vec<String>,
    data: Vec<(&'static str, Value)>,
    // For the mesh as it was opened, and as it is with the new points.
    marks: [Marks; 2],
}

fn run(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let name = args.need("--region")?;
    args.number::<usize>("--margin")?;
    let memory = User::load(context)?.gpu_memory_mb;
    let folder = work_folder(args, context)?;
    let choice = choice(&folder, args, Some(name), true)?;
    let mut edit = Editing::open(&folder, args.state()?, &choice, &mut |line| {
        context.notice(line)
    })?;
    remember(&mut edit, args, Some(name))?;

    let processor = args.has(PROCESSOR.name);
    let card = || match processor {
        true => Card::Left,
        false => Card::open(memory),
    };
    let Solved {
        co,
        mut said,
        data,
        marks: [opened, now],
    } = solved(&area(&edit, args)?, card)?;

    let moved = co != edit.co;
    let all = vec![true; edit.mesh.count];
    let before = Faults::new(&edit.mesh, &edit.co, &all);
    edit.change(co)?;
    let after = Faults::new(&edit.mesh, &edit.co, &all);
    // The report is about the region, this about all that moved with it, such as the other half.
    let whole = risen(&edit, &before, &after);
    marks::write(&edit, opened, now).map_err(Failure::Tool)?;
    // Last, so that an error always means that nothing was changed.
    let done = edit.commit(&args.line(), &mut |line| context.notice(line))?;

    if moved {
        said.extend(
            whole
                .iter()
                .map(|line| format!("in the whole mesh, {line}")),
        );
        said.push(format!(
            "applied. Compare with: modelique render --region {name} --compare | take it back with: modelique undo \
             --state {}",
            done.state
        ));
    } else {
        said.push("nothing moved; the mesh is as it was".into());
    }

    let mut reply = Reply::new();
    for line in said {
        reply.line(line);
    }
    for (key, value) in data {
        reply.set(key, value);
    }
    reply.set("worse_in_the_mesh", whole);
    reply.set("marks", crate::NAME);
    reply.state(done.state);
    Ok(reply)
}

// The new points of an area and what changed.
fn solved(area: &Area, card: impl FnOnce() -> Card) -> Result<Solved, String> {
    let mut said = Vec::new();
    let working = area.working;
    let free = area.free();
    if free.is_empty() {
        let locks = working.locks_on(|v| area.goes(v) && working.locked[v]);
        let why = match locks.is_empty() {
            true => "all are on open borders or breaks, or have no face".into(),
            false => format!(
                "it is locked by {}; modelique mesh unlock opens it",
                locks.join(", ")
            ),
        };
        return Err(format!("no point in this region is free to move: {why}"));
    }
    let card = card();
    let Reached {
        co,
        stuck,
        short,
        card: by,
        trouble,
    } = solve::tidy(area, &free, &card)
        .map_err(|why| format!("{why}. Nothing was changed; tidy a smaller region"))?;

    let (old, new) = (Report::new(area, &working.co), Report::new(area, &co));
    let cells = (0..co.len()).map(|v| distance(co[v], working.co[v]) / area.size[v]);
    let moved: Vec<f64> = cells.filter(|&cells| cells > 1e-7).collect();
    let mean = moved.iter().fold(0.0, |sum, cells| sum + cells) / moved.len().max(1) as f64;
    let most = moved.iter().copied().fold(0.0, f64::max);
    said.push(format!(
        "moved {} points: mean {mean:.2}, max {most:.2} cells",
        moved.len()
    ));
    let by = by.unwrap_or_else(|| "the processor".into());
    said.push(format!("solved on: {by}"));
    if let Some(why) = &trouble {
        let what = match card {
            Card::Ready(_) => "did not go on",
            _ => "was not used",
        };
        said.push(format!("the graphics card {what}: {why}"));
    }
    let stuck = working.names(&stuck);
    if !stuck.is_empty() {
        let listed = stuck[..stuck.len().min(12)].join(", ");
        said.push(format!(
            "points that could not go on, or something there would break: {} [{listed}]",
            stuck.len()
        ));
    }
    if short {
        let why = "so many parts are in each other's way here that to go on takes more than 1 GB";
        said.push(format!("ended early: {why}. A smaller region goes further"));
    }

    let mut checks = Vec::new();
    let mut count = |said: &mut Vec<String>, what: &str, before: usize, after: usize| {
        said.push(format!("{what}: {before} -> {after}"));
        checks.push(json!({"what": what, "before": before, "after": after}));
    };
    let mut worse = Vec::new();
    for kind in KINDS {
        let (before, after) = (old.off(kind).len(), new.off(kind).len());
        count(&mut said, kind.name(), before, after);
        if after > before {
            let points = working.names(&new.worst(kind, 6)).join(", ");
            worse.push(format!("worse: {}, points [{points}]", kind.name()));
        }
    }
    let (before, after) = (old.turned.len(), new.turned.len());
    count(&mut said, "points that turn back", before, after);
    if after > before {
        let points = working.names(&new.turned[..after.min(6)]).join(", ");
        worse.push(format!("worse: points that turn back [{points}]"));
    }
    let (a, b) = (&old.faults, &new.faults);
    count(&mut said, "faces pressed flat", a.flat.len(), b.flat.len());
    count(&mut said, "faces folded", a.folded.len(), b.folded.len());
    count(&mut said, "faces turned over", a.over.len(), b.over.len());
    count(&mut said, CROSSED, a.crossed.len(), b.crossed.len());
    count(&mut said, LAPPED, a.lapped.len(), b.lapped.len());
    worse.extend(risen(working, a, b));
    if let (Some(old), Some(new)) = (old.shortest, new.shortest) {
        said.push(format!("shortest edge, of the usual: {old:.2} -> {new:.2}"));
        if new < old * 0.9 {
            worse.push("worse: shortest edge".into());
        }
    }
    let (point, far) = new.farthest;
    let point = working.name(point);
    said.push(format!(
        "farthest from its shape, in cells: {:.2} -> {far:.2} (point {point})",
        old.farthest.1
    ));
    if far > old.farthest.1 + 0.1 {
        worse.push(format!("worse: distance from the shape at point {point}"));
    }
    let rim = rim_change(area, &co);
    if let Some(change) = rim {
        said.push(format!("overall rim shape changed by {change:.2} cells"));
    }

    let marks = [Report::new(area, &working.opened).marks(), new.marks()];
    said.extend(worse.iter().cloned());
    said.extend(old.advice());
    let data = vec![
        (
            "moved",
            json!({"points": moved.len(), "mean": mean, "max": most}),
        ),
        ("solved_on", json!(by)),
        ("card_trouble", json!(trouble)),
        ("stuck", json!(stuck)),
        ("ended_early", json!(short)),
        ("checks", json!(checks)),
        ("worse", json!(worse)),
        ("rim_change", json!(rim)),
    ];
    Ok(Solved {
        co,
        said,
        data,
        marks,
    })
}

// How far the curve of the rim moved, in cells: measured from line to line, not from point to point.
fn rim_change(area: &Area, co: &[V3]) -> Option<f64> {
    let samples = |co: &[V3], points: &[usize], closed: bool| -> Vec<V3> {
        let line: Vec<V3> = points.iter().map(|&v| co[v]).collect();
        let between = |(a, b)| (0..12).map(move |k| add(a, scale(sub(b, a), k as f64 / 11.0)));
        steps(&outline::through(&line, closed), closed)
            .into_iter()
            .flat_map(between)
            .collect()
    };
    let far = |from: &[V3], to: &[V3]| {
        let nearest = |&p: &V3| to.iter().map(|&q| distance(p, q)).fold(f64::MAX, f64::min);
        from.iter().map(nearest).fold(0.0, f64::max)
    };
    let pieces = area.rim_pieces();
    let change = |piece: &lines::Run<usize>| {
        let old = samples(&area.working.co, &piece.items, piece.closed);
        let new = samples(co, &piece.items, piece.closed);
        let cells: Vec<f64> = piece.items.iter().map(|&v| area.size[v]).collect();
        far(&old, &new).max(far(&new, &old)) / median(&cells)
    };
    pieces
        .iter()
        .filter(|piece| piece.items.len() >= 4)
        .map(change)
        .reduce(f64::max)
}
