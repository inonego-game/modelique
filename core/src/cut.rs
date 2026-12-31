/* BLOCK_HEADER_BEGIN =======================================================================
File    : cut.rs
Updated : 2026-12-30

# Description
A small change of faces, for trying how values follow a change: cutting an edge puts a new point on it.

# Notes and constraints
The faces on the edge get one corner more; none is made or removed. The new point and its corners
come from the two ends in the shares of where the cut is.
========================================================================= BLOCK_HEADER_END */

use serde_json::json;

use crate::carry::Change;
use crate::command::{Args, Command, Opt, Section, Touches};
use crate::mesh::Mesh;
use crate::run::{Context, Failure, Reply, work_folder};

// ------------------------------------------------------------
/// The commands that change a mesh by hand.
// ------------------------------------------------------------
pub const MESH: Section = Section {
    name: "mesh",
    about: "change a mesh by hand",
    commands: &[Command {
        name: "cut",
        about: "put a new point on an edge",
        words: &["<part>"],
        options: &[
            Opt {
                name: "--edge",
                value: "<point,point>",
                default: "",
                about: "the numbers of the two points of the edge",
            },
            Opt {
                name: "--at",
                value: "<0..1>",
                default: "0.5",
                about: "how far from the first point to the second",
            },
        ],
        touches: Touches::Changes,
        run: cut,
    }],
};

// --------------------------------------------------------------------------------
/// The change that puts a point on the edge between two points, which
/// are places in the arrays, `at` of the way from the first.
// --------------------------------------------------------------------------------
pub fn cut_edge(mesh: &Mesh, [a, b]: [u32; 2], at: f64) -> Result<Change, String> {
    let mut change = Change::none(mesh);
    let new = mesh.co.len() as u32;
    let (from, to) = (mesh.co[a as usize], mesh.co[b as usize]);
    change
        .co
        .push([0, 1, 2].map(|i| from[i] + (to[i] - from[i]) * at));
    change.keeps_points.push(None);
    change.origin.points.push(vec![(a, 1.0 - at), (b, at)]);

    let mut cut = 0;
    change.origin.corners.clear();
    for (face, points) in change.faces.iter_mut().enumerate() {
        let start = mesh.span(face).start as u32;
        let count = points.len();
        let mut out = Vec::with_capacity(count + 1);
        for k in 0..count {
            let (point, next) = (points[k], points[(k + 1) % count]);
            let corner = start + k as u32;
            out.push(point);
            change.origin.corners.push(vec![(corner, 1.0)]);
            if (point, next) == (a, b) || (point, next) == (b, a) {
                let after = start + ((k + 1) % count) as u32;
                let share = if point == a { at } else { 1.0 - at };
                out.push(new);
                change
                    .origin
                    .corners
                    .push(vec![(corner, 1.0 - share), (after, share)]);
                cut += 1;
            }
        }
        *points = out;
    }
    match cut {
        0 => Err("no face has an edge between these points".into()),
        _ => Ok(change),
    }
}

fn cut(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let name = args.need("<part>")?;
    let [a, b] = args.reals::<2>("--edge")?;
    let at: f64 = args.number("--at")?;
    if !(at > 0.0 && at < 1.0) {
        return Err("--at is between 0 and 1".into());
    }

    let folder = work_folder(args, context)?;
    let mut edit = folder.edit(args.state()?, &mut |line| context.notice(line))?;
    let mut model = edit.model()?;
    let part = model
        .part_named(name)
        .ok_or_else(|| format!("there is no part named {name}"))?;
    let id = part.id();
    let place = |number: f64| {
        part.mesh
            .point_id
            .iter()
            .position(|&point| f64::from(point) == number)
            .map(|at| at as u32)
            .ok_or_else(|| format!("part {name} has no point {number}"))
    };
    let change = cut_edge(&part.mesh, [place(a)?, place(b)?], at)?;
    let lost = model.reshape(id, &change)?;
    let new = model
        .part(id)
        .and_then(|part| part.mesh.point_id.last().copied())
        .ok_or("the part is gone")?;
    edit.put_model(&model)?;
    let done = edit.commit(&args.line(), &mut |line| context.notice(line))?;

    let mut reply = Reply::new();
    reply.line(format!("cut the edge {a}-{b} of {name}: new point {new}"));
    for lost in &lost {
        reply.line(format!("note: {lost}"));
    }
    reply.set("point", new);
    reply.set(
        "notes",
        lost.iter()
            .map(|l| json!(l.to_string()))
            .collect::<Vec<_>>(),
    );
    reply.state(done.state);
    Ok(reply)
}
