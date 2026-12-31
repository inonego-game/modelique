/* BLOCK_HEADER_BEGIN =======================================================================
File    : mirror.rs
Updated : 2026-12-31

# Description
`mesh mirror`: makes half parts whole, with their selections.

# Notes and constraints
A part of an opened file first takes in its UVs, normals, weights and shape keys, which a work folder
leaves in the file, so that both sides get theirs. The axes it was mirrored across are kept in the
folder: `save` turns off the mirror modifiers that would make the other side a second time, and the
normals that the part holds turn with later moves of its points.
========================================================================= BLOCK_HEADER_END */

use serde_json::{Value, json};

use modelique_core::command::{Args, Command, Opt, Touches};
use modelique_core::files::take_values;
use modelique_core::mirror::{Modifier, half};
use modelique_core::run::{Context, Failure, Reply, work_folder};
use modelique_core::symmetry::Axis;

// ------------------------------------------------------------
/// Under which the folder keeps the parts that were mirrored.
// ------------------------------------------------------------
pub(crate) const MIRRORED: &str = "mirrored";

// ------------------------------------------------------------
/// `mesh mirror`.
// ------------------------------------------------------------
pub(crate) const MIRROR: Command = Command {
    name: "mirror",
    about: "make a half part whole: the other side is made as a mirror of the one there is\n\
            The plane goes through the origin of the part, across --axis of its own coordinates, as that of a \
            mirror modifier does. Without parts, every part that is a half across it. Both sides are edited \
            on their own from then on; symmetry keeps edits alike where that is wanted.",
    words: &["[part...]"],
    options: &[Opt {
        name: "--axis",
        value: "x|y|z",
        default: "x",
        about: "the axis of the part that the plane stands across",
    }],
    touches: Touches::Changes,
    run: mirror,
};

fn mirror(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let word = args.need("--axis")?;
    let axis = Axis::parse(word).ok_or_else(|| format!("--axis is x, y or z, not '{word}'"))?;
    let folder = work_folder(args, context)?;
    let mut edit = folder.edit(args.state()?, &mut |line| context.notice(line))?;
    let mut model = edit.model()?;
    let named = args.all("[part...]");
    let chosen: Vec<(u32, String)> = match named.is_empty() {
        true => model
            .parts
            .iter()
            .filter(|part| part.mesh.faces() > 0 && half(&part.mesh, axis))
            .map(|part| (part.id(), part.name.clone()))
            .collect(),
        false => named
            .iter()
            .map(|&name| {
                let part = model.parts.iter().find(|part| part.name == name);
                let part = part.ok_or_else(|| format!("there is no part '{name}'"))?;
                Ok((part.id(), part.name.clone()))
            })
            .collect::<Result<_, String>>()?,
    };
    if chosen.is_empty() {
        return Err(format!(
            "no part is a half across {}: name the parts, or another --axis",
            axis.name()
        )
        .into());
    }

    let ids: Vec<u32> = chosen.iter().map(|(id, _)| *id).collect();
    let (notes, settings) = take_values(folder.root(), context, &mut model, &ids)?;
    let mut selections = edit.selections()?;
    let mut shaping = edit.shaping()?;
    let mut reply = Reply::new();
    for note in notes {
        reply.line(format!("note: {note}"));
    }
    for (id, name) in &chosen {
        let modifier = Modifier::of(&settings[id.to_string()][axis.name()]);
        let made = model.mirror(*id, axis, modifier)?;
        reply.line(format!(
            "part {name}: mirrored across {}, {} points and {} faces added, {} points on the plane",
            axis.name(),
            made.points.len(),
            made.faces.len(),
            made.middle.len()
        ));
        if !made.dropped.is_empty() {
            reply.line(format!(
                "note: {} faces of {name} lay in the plane, inside the whole, and are gone; their points stay",
                made.dropped.len()
            ));
        }
        if !made.unpaired.is_empty() {
            reply.line(format!(
                "note: {name} has no group for the other side of {}; both sides stay in them",
                made.unpaired.join(", ")
            ));
        }
        for (selection_name, selection) in selections
            .iter_mut()
            .filter(|(_, selection)| &selection.part == name)
        {
            if !made.extend(selection) {
                reply.line(format!(
                    "note: the selection {selection_name} stays on the first side, as both sides would be two lines"
                ));
            }
        }

        let kept = shaping.values.entry(MIRRORED).or_insert_with(|| json!({}));
        if let Value::Object(kept) = kept {
            let axes = kept.entry(id.to_string()).or_insert_with(|| json!([]));
            if let Value::Array(axes) = axes {
                axes.push(json!(axis.name()));
            }
        }
    }

    for line in edit.put_model(&model)? {
        reply.line(line);
    }
    edit.put_selections(&selections)?;
    edit.put_shaping(&shaping)?;
    let done = edit.commit(&args.line(), &mut |line| context.notice(line))?;
    reply.state(done.state);
    Ok(reply)
}
