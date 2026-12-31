/* BLOCK_HEADER_BEGIN =======================================================================
File    : commands.rs
Updated : 2026-12-31

# Description
The commands that stand in front of every section.

# Notes and constraints
status, symmetry and undo are here; the ones that take files in and give them out are in files.rs.
========================================================================= BLOCK_HEADER_END */

use serde_json::{Value, json};

use crate::command::{Args, Command, Opt, Section, Touches};
use crate::files::{EXPORT, IMPORT, OPEN, SAVE};
use crate::run::{Context, Failure, Reply, work_folder};
use crate::symmetry::{Axis, Plane};

// ------------------------------------------------------------
/// The commands that every section shares.
// ------------------------------------------------------------
pub const SHARED: Section = Section {
    name: "",
    about: "commands for every section",
    commands: &[
        OPEN,
        IMPORT,
        SAVE,
        EXPORT,
        Command {
            name: "status",
            about: "what is in the work folder and what can be taken back",
            words: &[],
            options: &[],
            touches: Touches::Reads,
            run: status,
        },
        Command {
            name: "symmetry",
            about: "keep the left and right of parts together\n\
                    Turned on, it stays on: a change of one side is carried over to the other where a command \
                    follows it, and points on the plane stay on it. none turns it off. With no part named it \
                    is about every part that has points.",
            words: &["<x|y|z|none>", "[part...]"],
            options: &[Opt {
                name: "--at",
                value: "<number>",
                default: "0",
                about: "where the plane cuts the axis, in the coordinates of the part",
            }],
            touches: Touches::Changes,
            run: symmetry,
        },
        Command {
            name: "undo",
            about: "take back the last steps",
            words: &[],
            options: &[Opt {
                name: "--steps",
                value: "<n>",
                default: "1",
                about: "how many steps",
            }],
            touches: Touches::Changes,
            run: undo,
        },
    ],
};

fn status(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let folder = work_folder(args, context)?;
    // Only the files are taken while writers are held off; they are made a model afterwards.
    let (state, model, steps) =
        folder.read(|view| Ok((view.state(), view.load_model()?, view.steps())))?;
    let model = model()?;
    let mut reply = Reply::new();

    reply.line(format!("work folder {}", folder.root().display()));
    reply.set("folder", folder.root().display().to_string());

    let parts = model.parts.iter().map(|part| {
        let (points, faces) = (part.mesh.co.len(), part.mesh.faces());
        reply.line(format!(
            "part {}: {points} points, {faces} faces",
            part.name
        ));
        json!({"id": part.id(), "name": part.name, "points": points, "faces": faces})
    });
    let parts: Vec<Value> = parts.collect();
    reply.set("parts", parts);

    match steps.last() {
        Some(last) => reply.line(format!(
            "{} to undo, the last: {last}",
            counted(steps.len())
        )),
        None => reply.line("nothing to undo"),
    }
    reply.set("undo", steps);
    reply.state(state);
    Ok(reply)
}

fn symmetry(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let word = args.need("<x|y|z|none>")?;
    let axis = match word {
        "none" => None,
        _ => Some(
            Axis::parse(word)
                .ok_or_else(|| format!("symmetry is x, y, z or none, not '{word}'"))?,
        ),
    };
    let [position] = args.reals("--at")?;
    let folder = work_folder(args, context)?;
    let mut edit = folder.edit(args.state()?, &mut |line| context.notice(line))?;
    let model = edit.model()?;

    let named = args.all("[part...]");
    let parts = match named.is_empty() {
        true => model
            .parts
            .iter()
            .filter(|part| !part.mesh.co.is_empty())
            .map(|part| part.id())
            .collect(),
        false => named
            .iter()
            .map(|name| {
                let part = model.part_named(name);
                part.map(|part| part.id())
                    .ok_or_else(|| format!("there is no part '{name}'"))
            })
            .collect::<Result<Vec<u32>, _>>()?,
    };

    let mut symmetry = edit.symmetry()?;
    let found = match axis {
        Some(axis) => symmetry.turn_on(&model, &parts, Plane { axis, position }),
        None => {
            symmetry.turn_off(&parts);
            Vec::new()
        }
    };
    edit.put_symmetry(&symmetry)?;
    let done = edit.commit(&args.line(), &mut |line| context.notice(line))?;

    let mut reply = Reply::new();
    let name = |id: u32| model.part(id).map_or("", |part| part.name.as_str());
    let found: Vec<Value> = found
        .into_iter()
        .map(|(id, paired)| {
            let part = name(id);
            reply.line(format!(
                "part {part}: symmetric in {word} at {position}: {} pairs, {} points on the plane, {} without a twin",
                paired.pairs, paired.middle, paired.alone
            ));
            json!({"part": part, "axis": word, "position": position, "pairs": paired.pairs,
                "middle": paired.middle, "alone": paired.alone})
        })
        .collect();
    if axis.is_none() {
        let names: Vec<&str> = parts.iter().map(|&id| name(id)).collect();
        reply.line(format!("symmetry is off for {}", names.join(", ")));
    }
    reply.set("symmetry", found);
    reply.state(done.state);
    Ok(reply)
}

fn undo(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let count: usize = args.number("--steps")?;
    let folder = work_folder(args, context)?;
    let edit = folder.edit(args.state()?, &mut |line| context.notice(line))?;
    let undone = edit.undo(count, &mut |line| context.notice(line))?;

    let mut reply = Reply::new();
    for did in &undone.taken_back {
        reply.line(format!("took back: {did}"));
    }
    reply.line(format!("{} left to undo", counted(undone.left)));
    reply.set("took_back", undone.taken_back);
    reply.set("left", undone.left);
    reply.state(undone.state);
    Ok(reply)
}

fn counted(steps: usize) -> String {
    match steps {
        1 => "1 step".into(),
        _ => format!("{steps} steps"),
    }
}
