/* BLOCK_HEADER_BEGIN =======================================================================
File    : commands.rs
Updated : 2026-12-30

# Description
The commands that stand in front of every section.

# Notes and constraints
status and undo are here; the ones that take files in and give them out are in files.rs.
========================================================================= BLOCK_HEADER_END */

use serde_json::{Value, json};

use crate::command::{Args, Command, Opt, Section, Touches};
use crate::files::{EXPORT, IMPORT, OPEN, SAVE};
use crate::run::{Context, Failure, Reply, work_folder};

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
