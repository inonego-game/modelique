/* BLOCK_HEADER_BEGIN =======================================================================
File    : lib.rs
Updated : 2026-12-31

# Description
The knit: make faces on a source from a plan, give lines of a mesh more or fewer cells, and put
rows of faces in along lines. The user says where lines go and which areas lie between them; how
many cells everything gets and where the points are is worked out here.

# Notes and constraints
It works on one part at a time. The plan is kept as it was written, with points of the mesh by their
numbers; inside, they are places in the arrays of the working mesh, and messages are turned back
into numbers. Every command writes the marks `knit` anew for `render --marks knit`.
========================================================================= BLOCK_HEADER_END */

//! Make faces on a source from a plan, give lines more or fewer cells, and put rows of faces in.

mod change;
mod check;
mod count;
mod fill;
mod ground;
mod line;
mod made;
mod mark;
mod plan;
mod rows;
mod sheet;
mod walk;
mod whole;
mod widen;

use std::collections::{HashMap, HashSet};

use modelique_core::command::{Args, Command, Opt, Touches};
use modelique_core::folder::Folder;
use modelique_core::run::{Context, Failure, Reply, work_folder};
use modelique_core::symmetry::ONE_SIDE;
use modelique_mesh::edit::{Committed, Editing};
use modelique_mesh::pick;
use modelique_mesh::pose::Pose;
use modelique_mesh::vec3::*;
use modelique_mesh::working::{Body, Choice, PART, Region, Working};
use serde_json::json;

use count::{Counts, Found};
use fill::{Placed, Weave, Woven};
use ground::Ground;
use line::Pick;
use plan::{Course, Line, Part, Plan, Shape};

// --------------------------------------------------------------------------------
/// The name of the section, of what it keeps in the folder and of the
/// selection of all faces it made.
// --------------------------------------------------------------------------------
const NAME: &str = "knit";

const OPTIONS: &[Opt] = &[PART, ONE_SIDE];

// --------------------------------------------------------------------------------
/// The commands of this part. Their names follow the section's, as in
/// `mesh knit ...`, so each starts with `knit`.
// --------------------------------------------------------------------------------
pub const COMMANDS: &[Command] = &[
    Command {
        name: "knit load",
        about: "read a plan of points, lines, regions and bands into the folder\n\
                It takes the place of the one before. It is kept also when it does not work out yet.",
        words: &["<file>"],
        options: OPTIONS,
        touches: Touches::Changes,
        run: load,
    },
    Command {
        name: "knit plan",
        about: "how many cells everything of the plan gets and what is still to mark",
        words: &[],
        options: OPTIONS,
        touches: Touches::Reads,
        run: tell,
    },
    Command {
        name: "knit mark",
        about: "say where points of the plan are in a picture of the source\n\
                --at '<point>=<x>,<y> <line>=<x>,<y>/<x>,<y> ...': pixels of the picture; a line that is cut has two \
                places with the part to cut between them. What is not named stays.",
        words: &[],
        options: &[
            Opt {
                name: "--view",
                value: "<name>",
                default: "",
                about: "the picture that render drew",
            },
            Opt {
                name: "--at",
                value: "<places>",
                default: "",
                about: "where points and lines are in it",
            },
            PART,
            ONE_SIDE,
        ],
        touches: Touches::Changes,
        run: mark_places,
    },
    Command {
        name: "knit fill",
        about: "make the faces of all parts of the plan that have none yet and whose points are marked",
        words: &[],
        options: &[
            Opt {
                name: "--again",
                value: "<names>",
                default: "",
                about: "make these anew; for a point or a line, all parts that use it: a,b",
            },
            PART,
            ONE_SIDE,
        ],
        touches: Touches::Changes,
        run: fill,
    },
    Command {
        name: "knit set",
        about: "give lines that have faces another number of cells; rows of faces are split or taken out",
        words: &[change::CELLS],
        options: OPTIONS,
        touches: Touches::Changes,
        run: set,
    },
    Command {
        name: "knit add",
        about: "put a row of faces in along lines that have faces beside them\n\
                A line may turn, and comes back to where it began or ends at open borders. The new faces belong to \
                what those on its left belong to.",
        words: &[change::ALONG],
        options: OPTIONS,
        touches: Touches::Changes,
        run: add,
    },
];

// --------------------------------------------------------------------------------
/// How often the faces are counted at most to find how wide cells have to
/// be, and which share of them may be off.
// --------------------------------------------------------------------------------
const COUNTED: usize = 12;
const NEAR: f64 = 0.03;

// --------------------------------------------------------------------------------
/// How often the lines are laid for that; how they lie depends a little on
/// how wide the cells are.
// --------------------------------------------------------------------------------
const LAID: usize = 2;

type Picks = HashMap<String, Vec<Pick>>;

// region: the plan and the numbers of points

// --------------------------------------------------------------------------------
/// The plan with places in the arrays in the place of the numbers of points.
// --------------------------------------------------------------------------------
fn resolved(working: &Working, text: &str) -> Result<String, String> {
    let mut at: Vec<Option<usize>> = Vec::new();
    for v in 0..working.co.len() {
        let number = working.number(v) as usize;
        if at.len() <= number {
            at.resize(number + 1, None);
        }
        at[number] = Some(v);
    }
    let (text, gone) = plan::renumbered(text, &at);
    match gone {
        0 => Ok(text),
        _ => Err(format!(
            "there is no point for {gone} of the numbers in the plan; correct it and load it again"
        )),
    }
}

// ------------------------------------------------------------
/// The plan that the folder holds.
// ------------------------------------------------------------
fn kept_plan(working: &Working) -> Result<Plan, String> {
    let text = working.note(NAME, "plan").as_str();
    let text = text.ok_or("there is no plan yet; begin with modelique mesh knit load <file>")?;
    Plan::read(&resolved(working, text)?)
}

// --------------------------------------------------------------------------------
/// The plan text after points changed. `numbers` are those of the points
/// before, and `to` says where each of them is in `after`.
// --------------------------------------------------------------------------------
fn renamed(text: &str, numbers: &[u32], to: &[Option<usize>], after: &Working) -> (String, usize) {
    let mut now: Vec<Option<usize>> = Vec::new();
    for (&number, to) in numbers.iter().zip(to) {
        let number = number as usize;
        if now.len() <= number {
            now.resize(number + 1, None);
        }
        now[number] = to.map(|w| after.number(w) as usize);
    }
    plan::renumbered(text, &now)
}

// ------------------------------------------------------------
/// The numbers of all points, by their places.
// ------------------------------------------------------------
fn numbers_of(working: &Working) -> Vec<u32> {
    (0..working.co.len()).map(|v| working.number(v)).collect()
}

// --------------------------------------------------------------------------------
/// A message with `#` before places in the arrays, with their numbers there.
// --------------------------------------------------------------------------------
fn in_numbers(working: &Working, text: &str) -> String {
    let mut pieces = text.split('#');
    let mut out = pieces.next().unwrap_or_default().to_string();
    for piece in pieces {
        let digits = piece.chars().take_while(char::is_ascii_digit).count();
        match piece[..digits].parse::<usize>() {
            Ok(v) if v < working.co.len() => {
                out += &format!("#{}{}", working.number(v), &piece[digits..]);
            }
            _ => out += &format!("#{piece}"),
        }
    }
    out
}

fn list(names: &[&str]) -> String {
    names.join(", ")
}

// endregion: the plan and the numbers of points

// region: running a command

fn one_part(working: &Working) -> Result<(), String> {
    match working.parts().len() {
        1 => Ok(()),
        _ => Err(
            "knit works on one part at a time; name it with --part, or give --one-side where its \
                  left and right are two parts"
                .into(),
        ),
    }
}

// --------------------------------------------------------------------------------
/// Write the marks of the plan anew, and say what of it cannot be drawn.
// --------------------------------------------------------------------------------
fn remark(folder: &Folder, choice: &Choice) -> Vec<String> {
    let drawn = Working::open(folder, choice).and_then(|working| {
        mark::draw_marks(&working)
            .map(|said| said.iter().map(|line| in_numbers(&working, line)).collect())
    });
    drawn.unwrap_or_else(|why| vec![format!("the marks `knit` were not written: {why}")])
}

// ------------------------------------------------------------
/// The lines of an answer, which `--json` gives as `said`.
// ------------------------------------------------------------
fn tell_lines(reply: &mut Reply, lines: Vec<String>) {
    for line in &lines {
        reply.line(line.clone());
    }
    reply.set("said", lines);
}

// --------------------------------------------------------------------------------
/// Hold the folder, do the work of a changing command, write it as one step
/// and tell about it.
// --------------------------------------------------------------------------------
fn changing(
    args: &Args,
    context: &mut Context,
    work: impl FnOnce(&mut Editing) -> Result<Vec<String>, String>,
) -> Result<Reply, Failure> {
    let choice = Choice::of(args);
    let folder = work_folder(args, context)?;
    let state = args.state()?;
    let mut editing = Editing::open(&folder, state, &choice, &mut |line| context.notice(line))?;
    one_part(&editing)?;
    let said = work(&mut editing).map_err(|why| in_numbers(&editing, &why))?;
    let every = made::all(&editing);
    let Committed { state, worse, .. } =
        editing.commit(&args.line(), &mut |line| context.notice(line))?;
    let drawn = remark(&folder, &choice);

    let mut reply = Reply::new();
    tell_lines(&mut reply, said.into_iter().chain(drawn).collect());
    for found in &worse {
        reply.line(found.to_string());
    }
    reply.set(
        "worse",
        worse.iter().map(ToString::to_string).collect::<Vec<_>>(),
    );
    if !worse.is_empty() && matches!(args.line().split_whitespace().nth(2), Some("set" | "add")) {
        reply.line(format!(
            "modelique mesh comb tidy --region {every} evens out what was changed"
        ));
    }
    reply.state(state);
    Ok(reply)
}

fn load(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let given = args.need("<file>")?;
    let text = context.text(given)?;
    Plan::read(&text).map_err(|e| format!("{given}: {e}"))?;
    changing(args, context, |editing| {
        editing.set_note(NAME, "plan", text.into())?;
        // The plan is as it was written, so it is kept also when it does not work out yet.
        Ok(told(editing).unwrap_or_else(|why| {
            let why = in_numbers(editing, &why);
            vec![format!("the plan was read, but does not work out: {why}")]
        }))
    })
}

fn tell(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let choice = Choice::of(args);
    let folder = work_folder(args, context)?;
    let working = Working::open(&folder, &choice)?;
    one_part(&working)?;
    let said = told(&working).map_err(|why| in_numbers(&working, &why))?;
    let drawn = remark(&folder, &choice);

    let mut reply = Reply::new();
    let said = said.iter().map(|line| in_numbers(&working, line));
    tell_lines(&mut reply, said.chain(drawn).collect());
    reply.state(working.state());
    Ok(reply)
}

fn mark_places(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let at = args.need("--at")?;
    let view = args.get("--view");
    changing(args, context, |editing| {
        let plan = kept_plan(editing)?;
        let picked = pick::read(editing, at)?;
        mark::mark(editing, &plan, view, &picked)
    })
}

fn set(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let words = args.all(change::CELLS);
    changing(args, context, |editing| change::set(editing, &words))
}

fn add(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let words = args.all(change::ALONG);
    changing(args, context, |editing| change::add(editing, &words))
}

fn fill(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let again = args.get("--again").unwrap_or_default();
    changing(args, context, |editing| filling(editing, again))
}

// endregion: running a command

// ------------------------------------------------------------ the size of a cell

// --------------------------------------------------------------------------------
/// How wide cells were when parts of this plan were first made. None when it
/// asks for another number of faces since.
// --------------------------------------------------------------------------------
fn kept_cell(working: &Working, plan: &Plan) -> Option<f64> {
    let kept = working.note(NAME, "cell");
    kept["size"]
        .as_f64()
        .filter(|_| kept["faces"].as_u64().map(|faces| faces as usize) == plan.faces)
}

// --------------------------------------------------------------------------------
/// How wide cells are: as kept from when they were first made, or so that the
/// parts of the plan get the faces that it asks for.
// --------------------------------------------------------------------------------
fn cell(working: &Working, plan: &Plan, ground: &Ground, picks: &Picks) -> Result<f64, String> {
    if let Some(size) = kept_cell(working, plan) {
        return Ok(size);
    }
    let Some(faces) = plan.faces else {
        let beside: Vec<usize> = plan
            .of_mesh()
            .into_iter()
            .filter(|&v| v < working.co.len())
            .collect();
        if beside.is_empty() {
            return Err(
                "the plan does not say how many faces all of it shall have; add a row such as: faces 3000".into()
            );
        }
        let sizes = working.mesh.cell_size(&working.co);
        return Ok(median(
            &beside.into_iter().map(|v| sizes[v]).collect::<Vec<_>>(),
        ));
    };
    check::few_enough(faces)?;
    // Not by the area of the source: it may have an inside, or parts that the plan leaves out.
    let first = (ground.area() / faces as f64).sqrt();
    let everything: Vec<String> = plan.parts.iter().map(|part| part.name.clone()).collect();
    let area = Weave::new(working, plan, ground, picks, first, &everything)?.area()?;
    if area == 0.0 {
        return Ok(first);
    }
    // Sides across from each other share their count, so wide places get fewer cells than their area asks for and
    // narrow ones more. Which way that goes shows when everything is counted.
    let mut cell = (area / faces as f64).sqrt();
    for _ in 0..LAID {
        let mut weave = Weave::new(working, plan, ground, picks, cell, &everything)?;
        cell = nearest_cell(&mut weave, faces as f64 / halves(working) as f64)?;
    }
    Ok(cell)
}

// --------------------------------------------------------------------------------
/// How wide cells are when there are as near to so many faces as can be, with
/// the lines as they are laid.
// --------------------------------------------------------------------------------
fn nearest_cell(weave: &mut Weave, faces: f64) -> Result<f64, String> {
    let (mut cell, mut best) = (weave.lines.cell, (f64::MAX, weave.lines.cell, 0));
    // Cells that are known to be too small and too large.
    let (mut small, mut large) = (0.0f64, f64::MAX);
    // Where each piece is one cell already, wider ones do not make fewer. What shall be finer is so against cells that
    // there can be.
    let widest = weave.longest()?;
    for _ in 0..COUNTED {
        cell = cell.min(widest);
        weave.lines.cell = cell;
        let counts = Counts::new(&mut weave.lines, &weave.parts, &weave.made.pieces)?;
        let mut count = counts.least(&weave.parts);
        // What is far too many anyway takes long to count.
        if check::few_enough(count).is_ok() {
            let Ok(found) = counts.found() else { break };
            count = count::faces(&weave.sizes(&found)?);
        }
        let share = count as f64 / faces;
        let off = share.ln().abs();
        if off < best.0 {
            best = (off, cell, count);
        }
        if off < NEAR || (share > 1.0 && cell == widest) {
            break;
        }
        if share > 1.0 {
            small = small.max(cell)
        } else {
            large = large.min(cell)
        }
        let next = cell * share.sqrt();
        // The number of faces goes in steps, so the next guess may lie outside of what is known.
        cell = if small < next && next < large {
            next
        } else {
            (small * large).sqrt()
        };
    }
    // Counts that the plan gives stay, however wide the cells are.
    check::few_enough(best.2.saturating_mul(halves(weave.lines.working)))?;
    Ok(best.1)
}

// ------------------------------------------------------------
/// Both halves count.
// ------------------------------------------------------------
fn halves(working: &Working) -> usize {
    if working.mirror.is_some() { 2 } else { 1 }
}

// ------------------------------------------------------------ plan

// --------------------------------------------------------------------------------
/// The plan as it is: what is made, what can be and what is still to mark.
// --------------------------------------------------------------------------------
fn told(working: &Working) -> Result<Vec<String>, String> {
    let plan = kept_plan(working)?;
    let picks = mark::picks(working, &plan)?;
    let mut said = Vec::new();
    for Line { name, course, .. } in &plan.lines {
        if let Course::Mesh { points, closed } = course {
            said.push(match line::on_mesh(working, points, *closed) {
                Ok(points) => format!(
                    "  line {name}: {} cells of the mesh",
                    points.len() - usize::from(!closed)
                ),
                Err(why) => format!("  line {name}: {why}"),
            });
        }
    }
    if plan.parts.is_empty() && plan.picked().next().is_none() {
        return Ok(said);
    }
    let of_mesh = std::mem::take(&mut said);
    let ground = Ground::new(working, mark::side(working, &plan, &picks))?;
    let cell = cell(working, &plan, &ground, &picks)?;
    let mut weave = Weave::new(working, &plan, &ground, &picks, cell, &[])?;
    let counts = weave.counts()?;
    let found = counts.found();
    let (halves, digits) = (halves(working), decimals(cell));
    let sizes = match &found {
        Ok(found) => Some(weave.sizes(found)?),
        Err(_) => None,
    };
    let now: usize = made(&weave)
        .into_iter()
        .map(|k| faces_of(working, &weave, k))
        .sum();
    let all = sizes.as_ref().map(|sizes| {
        let one = |k: usize| match weave.parts[k].made {
            true => faces_of(working, &weave, k),
            false => sizes[k].0 * sizes[k].1 * halves,
        };
        (0..sizes.len()).map(one).sum::<usize>()
    });
    let mut first = format!("{now} faces are made");
    if let Some(all) = all {
        first += &format!(", {all} when all that is marked is filled");
    }
    first += &plan.faces.map_or(String::new(), |faces| {
        format!("; the plan asks for {faces}")
    });
    said.push(format!("{first}. Cells are about {cell:.digits$} wide"));
    for part in &plan.parts {
        let kind = if matches!(part.shape, Shape::Region { .. }) {
            "region"
        } else {
            "band"
        };
        let Some(k) = weave
            .parts
            .iter()
            .position(|laid| laid.part.name == part.name)
        else {
            let missing = missing(&plan, part, &picks).unwrap_or_default();
            said.push(format!(
                "  {kind} {}: still to mark: {}",
                part.name,
                missing.join(", ")
            ));
            continue;
        };
        let made = weave.parts[k].made;
        let there = faces_of(working, &weave, k);
        let size = match sizes.as_ref().map(|sizes| sizes[k]) {
            // A row that turns inside of it leaves no rows and columns to tell.
            Some((across, rows)) if made && across * rows * halves != there => {
                format!("{there} faces, ")
            }
            Some((across, rows)) => format!("{across} x {rows} cells, "),
            None => String::new(),
        };
        said.push(format!(
            "  {kind} {}: {size}{}",
            part.name,
            if made { "made" } else { "not made yet" }
        ));
    }
    said.extend(of_mesh);
    if let Ok(found) = &found {
        for line in plan
            .lines
            .iter()
            .filter(|line| !matches!(line.course, Course::Mesh { .. }))
        {
            let Ok(pieces) = weave.lines.pieces(&line.name) else {
                continue;
            };
            if let Some(cells) = pieces
                .iter()
                .map(|piece| found.get(piece))
                .sum::<Option<usize>>()
            {
                // First what `count` stands for, which `set` takes too.
                let cells = match (weave.lines.halved(&line.name)?, &line.course) {
                    (true, Course::Cut) => format!("{} cells around both halves", cells * 2),
                    (true, _) => format!("{cells} cells, {} around both halves", cells * 2),
                    (false, _) => format!("{cells} cells"),
                };
                said.push(format!("  line {}: {cells}", line.name));
            }
        }
        said.extend(spread_out(&mut weave, found)?);
    }
    said.append(&mut weave.lines.said);
    let unused = |name: &&str| !picks.contains_key(*name);
    let missing: Vec<&str> = plan.picked().filter(unused).collect();
    if !missing.is_empty() {
        said.push(format!("still to mark: {}", list(&missing)));
    }
    if let Err(wrong) = found {
        said.push(stuck(working, &weave, &counts, &wrong));
    }
    Ok(said)
}

// ------------------------------------------------------------
/// The parts that have faces that stay.
// ------------------------------------------------------------
fn made(weave: &Weave) -> Vec<usize> {
    (0..weave.parts.len())
        .filter(|&k| weave.parts[k].made)
        .collect()
}

// ------------------------------------------------------------
/// How many faces a part has, on both halves.
// ------------------------------------------------------------
fn faces_of(working: &Working, weave: &Weave, k: usize) -> usize {
    working
        .region(&weave.parts[k].part.name)
        .map_or(0, |region| region.faces.len())
        * halves(working)
}

fn stuck(working: &Working, weave: &Weave, counts: &count::Counts, wrong: &[usize]) -> String {
    let made: Vec<(usize, usize)> = made(weave)
        .into_iter()
        .map(|k| (k, faces_of(working, weave, k)))
        .collect();
    let again =
        |&k: &usize| !weave.parts[k].made && working.region(&weave.parts[k].part.name).is_ok();
    let again: Vec<usize> = (0..weave.parts.len()).filter(again).collect();
    counts.stuck(wrong, &weave.parts, &made, &again, |name| {
        locked(working, name)
    })
}

// --------------------------------------------------------------------------------
/// Whether a part has faces that are locked, so that it is not made again.
// --------------------------------------------------------------------------------
fn locked(working: &Working, part: &str) -> bool {
    working.region(part).is_ok_and(|region| region.locked)
}

// ------------------------------------------------------------
/// Which parts get more cells because others are finer.
// ------------------------------------------------------------
fn spread_out(weave: &mut Weave, found: &Found) -> Result<Option<String>, String> {
    let finer = |weave: &Weave, k: usize| matches!(weave.parts[k].part.shape, Shape::Region { finer, .. } if finer > 1.0);
    let open = |weave: &Weave| {
        (0..weave.parts.len())
            .filter(|&k| finer(weave, k) && !weave.parts[k].made)
            .count()
    };
    if open(weave) == 0 {
        return Ok(None);
    }
    let Ok(even) = weave.counts()?.even() else {
        return Ok(None);
    };
    let (with, without) = (weave.sizes(found)?, weave.sizes(&even)?);
    let grown: Vec<String> = (0..with.len())
        .filter(|&k| !finer(weave, k) && with[k].0 * with[k].1 > without[k].0 * without[k].1)
        .map(|k| {
            format!(
                "{} ({} faces instead of {})",
                weave.parts[k].part.name,
                with[k].0 * with[k].1,
                without[k].0 * without[k].1
            )
        })
        .collect();
    Ok((!grown.is_empty()).then(|| {
        format!(
            "lines go on beyond what is finer, so these also get more cells, on one half: {}",
            grown.join(", ")
        )
    }))
}

// ------------------------------------------------------------ fill

// ================================================================================
/// A line of the plan as far as it is made, by the numbers that `Woven` has
/// for its points.
// ================================================================================
struct MadeLine {
    name: String,
    points: Vec<usize>,

    // ------------------------------------------------------------
    /// Whether that is all of it.
    // ------------------------------------------------------------
    whole: bool,
    closed: bool,
    sharp: Vec<usize>,
}

// ============================================================
/// What a fill makes, before anything is changed.
// ============================================================
struct Filled {
    woven: Woven,
    placed: Placed,

    // ----------------------------------------------------------------------
    /// The parts that get their faces, and their points of the plan.
    // ----------------------------------------------------------------------
    parts: Vec<(String, Vec<(String, usize)>)>,
    lines: Vec<MadeLine>,
    cell: f64,
    side: f64,
}

fn filling(editing: &mut Editing, given: &str) -> Result<Vec<String>, String> {
    let plan = kept_plan(editing)?;
    let picks = mark::picks(editing, &plan)?;
    let mut again = Vec::new();
    for name in given
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        again.extend(mark::users(editing, &plan, name)?);
    }
    again.sort_unstable();
    again.dedup();
    let locked: Vec<&str> = again
        .iter()
        .map(String::as_str)
        .filter(|name| locked(editing, name))
        .collect();
    if !locked.is_empty() {
        let locked = list(&locked);
        return Err(format!(
            "nothing was changed: {locked} would be made again, but are locked; modelique mesh unlock opens them"
        ));
    }
    let waits =
        |name: &str, missing: Vec<String>| format!("{name} waits for {}", missing.join(", "));
    let mut waits: Vec<String> = plan
        .parts
        .iter()
        .filter_map(|part| Some(waits(&part.name, missing(&plan, part, &picks)?)))
        .collect();
    if let (Some(faces), None, false) = (plan.faces, kept_cell(editing, &plan), waits.is_empty()) {
        waits.push(format!(
            "cells are as wide as {faces} faces need for what is marked by now; what waits comes on top"
        ));
    }
    let Some(filled) = filled(editing, &plan, &picks, &again)? else {
        return Ok([
            vec!["there is nothing to fill: every part whose points are marked is made".into()],
            waits,
        ]
        .concat());
    };
    let said = keep(editing, &plan, &again, filled)?;
    Ok([said, waits].concat())
}

// --------------------------------------------------------------------------------
/// What still has to be marked for a part; None when nothing is missing.
// --------------------------------------------------------------------------------
fn missing(plan: &Plan, part: &Part, picks: &Picks) -> Option<Vec<String>> {
    let missing = plan
        .needs(part)
        .into_iter()
        .filter(|name| !picks.contains_key(*name));
    Some(missing.map(String::from).collect()).filter(|missing: &Vec<String>| !missing.is_empty())
}

// ------------------------------------------------------------
/// Make what can be made; None when there is nothing.
// ------------------------------------------------------------
fn filled(
    working: &Working,
    plan: &Plan,
    picks: &Picks,
    again: &[String],
) -> Result<Option<Filled>, String> {
    let side = mark::side(working, plan, picks);
    let ground = Ground::new(working, side)?;
    let cell = cell(working, plan, &ground, picks)?;
    let mut weave = Weave::new(working, plan, &ground, picks, cell, again)?;
    if weave.parts.iter().all(|laid| laid.made) {
        return Ok(None);
    }
    let counts = weave.counts()?;
    let found = counts
        .found()
        .map_err(|wrong| stuck(working, &weave, &counts, &wrong))?;
    let woven = weave.faces(&found)?;
    let placed = woven.placed(working, &weave.leaving())?;
    check::look(working, &weave.parts, &woven, &placed.mesh)?;
    let mut lines = Vec::new();
    for name in plan.all_lines() {
        // Lines that wait for places have nothing that is made.
        let Ok(pieces) = weave.lines.pieces(&name) else {
            continue;
        };
        let (points, whole) = woven.line(&pieces);
        if !points.is_empty() {
            made::has_line(working, &name)?;
            let closed = weave.lines.lay(&name)?.closed;
            let sharp = plan
                .sharp(&name)
                .iter()
                .filter_map(|name| woven.made.seats.get(name).copied())
                .collect();
            lines.push(MadeLine {
                name,
                points,
                whole,
                closed,
                sharp,
            });
        }
    }
    let part = |(k, _): &(usize, _)| {
        (
            weave.parts[*k].part.name.clone(),
            weave.seats(*k, &woven.made),
        )
    };
    let parts = woven.faces.iter().map(part).collect();
    Ok(Some(Filled {
        parts,
        lines,
        cell,
        side,
        woven,
        placed,
    }))
}

// --------------------------------------------------------------------------------
/// Put what was made into the mesh, with the names of all parts and lines, and
/// tell about it.
// --------------------------------------------------------------------------------
fn keep(
    editing: &mut Editing,
    plan: &Plan,
    again: &[String],
    filled: Filled,
) -> Result<Vec<String>, String> {
    let Filled {
        woven,
        placed: Placed {
            mesh,
            faces,
            numbers,
        },
        parts,
        lines,
        cell,
        side,
    } = filled;
    let mut lost = Vec::new();
    // What is made again goes with all that is kept about it, before its faces do.
    for name in again {
        if editing.region(name).is_ok() {
            lost.extend(
                editing
                    .set_region(name, None)?
                    .into_iter()
                    .filter(|lost| !made::own(lost)),
            );
        }
    }
    // Faces of a part that had none are made on the source where it stands now. Where it was moved there, `save`
    // and `export` move the part back with it.
    let new_on_moved = editing.faces.is_empty() && editing.stood != Pose::STILL;
    let before = numbers_of(editing);
    let points_to = mesh.points_to.clone();
    // These get their names back below, with all that belongs to them; only what others keep about one can be lost.
    let others = |name: &str| {
        editing
            .settings(name)
            .iter()
            .any(|(section, _)| *section != NAME)
    };
    let every = made::all(editing);
    let back = lines
        .iter()
        .map(|line| line.name.clone())
        .chain([every.clone()]);
    let bare: Vec<String> = back.filter(|name| !others(name)).collect();
    let mut unnamed = editing.rebuild(mesh)?;
    if new_on_moved {
        editing.keep_stood()?;
    }
    unnamed.retain(|lost| {
        let name_goes = |name: &String| {
            lost.starts_with(&format!("lost: the selection {name},"))
                || lost.starts_with(&format!("lost: the selection {name}:"))
        };
        let rim_goes =
            |line: &MadeLine| lost.starts_with(&format!("lost: the rim of {} ", line.name));
        !bare.iter().any(name_goes) && !lines.iter().any(rim_goes)
    });
    let text = editing.note(NAME, "plan").as_str().unwrap_or_default();
    let (text, gone) = renamed(text, &before, &points_to, editing);
    editing.set_note(NAME, "plan", text.into())?;
    editing.set_note(NAME, "cell", json!({"size": cell, "faces": plan.faces}))?;
    editing.set_note(NAME, "side", side.into())?;

    let mut all = editing.region(&every).unwrap_or_default();
    let number = |v: &usize| numbers[*v];
    for (((name, seats), faces), along) in parts.iter().zip(&faces).zip(&woven.along) {
        let region = Region {
            faces: faces.clone(),
            ..Region::default()
        };
        lost.extend(editing.set_region(name, Some(&region))?);
        let seats: Vec<(String, usize)> = seats
            .iter()
            .filter_map(|(name, v)| Some((name.clone(), number(v)?)))
            .collect();
        made::keep(editing, name, &seats, along)?;
        all.faces.extend(faces);
    }
    all.faces.sort_unstable();
    for line in lines {
        let points: Vec<usize> = line.points.iter().filter_map(number).collect();
        let joints: Vec<usize> = line.sharp.iter().filter_map(number).collect();
        let mut region = Region {
            joints,
            closed: line.whole && line.closed,
            ..Region::default()
        };
        match line.whole {
            true if line.closed => region.rim = points[..points.len() - 1].to_vec(),
            true => region.rim = points,
            false => region.points = once(points),
        }
        made::grow(editing, &line.name, region)?;
        made::keep_line(editing, &line.name)?;
    }
    made::grow(editing, &every, all)?;
    let made = made::faces(editing) * halves(editing);

    let new = faces.iter().map(Vec::len).sum::<usize>() * halves(editing);
    let names: Vec<&str> = parts.iter().map(|part| part.0.as_str()).collect();
    let digits = decimals(cell);
    let asked = plan.faces.map_or(String::new(), |faces| {
        format!("; the plan asks for {faces}")
    });
    let source = editing
        .kept_on()
        .map(|_| editing.triangles_of(Body::Source).len());
    let source = source.map_or(String::new(), |count| {
        format!("; the source has {count} triangles")
    });
    let mut said = vec![
        format!(
            "filled {}: {new} faces, about {cell:.digits$} wide",
            list(&names)
        ),
        format!("{made} faces are made by now{asked}{source}"),
    ];
    said.extend(woven.said);
    if gone > 0 {
        said.push(format!(
            "{gone} points that the plan names by number are gone; give the plan again"
        ));
    }
    said.extend(lost);
    said.extend(unnamed);
    Ok(said)
}

fn once(points: Vec<usize>) -> Vec<usize> {
    let mut seen = HashSet::new();
    points.into_iter().filter(|&v| seen.insert(v)).collect()
}
