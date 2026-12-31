/* BLOCK_HEADER_BEGIN =======================================================================
File    : check.rs
Updated : 2026-12-31

# Description
`mesh comb check`: where lines, cell sizes, band widths and faces are uneven, now and as the parts
came in.

# Notes and constraints
It changes nothing and remembers nothing: it writes the marks `comb` only.
========================================================================= BLOCK_HEADER_END */

use serde_json::{Value, json};

use modelique_core::command::{Args, Command, Opt, Touches};
use modelique_core::run::{Context, Failure, Reply, work_folder};
use modelique_core::symmetry::ONE_SIDE;
use modelique_mesh::faces::{CROSSED, LAPPED};
use modelique_mesh::mesh::Edge;
use modelique_mesh::working::{PART, Working};

use crate::keep::{area, choice};
use crate::report::{KINDS, Report};
use crate::{BREAKS, LOOSE, MARGIN, marks};

// ------------------------------------------------------------
/// `mesh comb check`.
// ------------------------------------------------------------
pub(crate) const CHECK: Command = Command {
    name: "comb check",
    about: "find where the flow is uneven, now and as opened\n\
            Sideways bends, uneven cell lengths and band widths, faces that look off their curve, flat, folded, \
            turned over and crossing faces, and points far from their shape. In brackets is the same for the parts \
            as they came in. Without --region the whole of the chosen parts. The places are drawn by render \
            --marks comb.",
    words: &[],
    options: &[
        PART,
        Opt {
            name: "--region",
            value: "<name>",
            default: "",
            about: "only this selection, with the rows around it that would move",
        },
        BREAKS,
        LOOSE,
        MARGIN,
        Opt {
            name: "--top",
            value: "<n>",
            default: "8",
            about: "places listed per value",
        },
        ONE_SIDE,
    ],
    touches: Touches::Reads,
    run,
};

// What is told about one kind: how many there are now and then, and some places.
struct Told {
    what: &'static str,
    now: usize,
    then: usize,
    // Behind the counts, on their line.
    listed: Option<String>,
    // Each on a line of its own.
    places: Vec<String>,
}

fn told(working: &Working, now: &Report, then: &Report, top: usize) -> Vec<Told> {
    let kind = |what, now, then| Told {
        what,
        now,
        then,
        listed: None,
        places: Vec::new(),
    };
    let listed = |items: Vec<String>| Some(format!("[{}]", items.join(", ")));
    let edges = |edges: &[Edge]| {
        let one = |&(a, b): &Edge| format!("{}-{}", working.name(a), working.name(b));
        listed(edges.iter().take(top).map(one).collect())
    };

    let mut out = Vec::new();
    for of in KINDS {
        let mut told = kind(of.name(), now.off(of).len(), then.off(of).len());
        told.places = (now.off(of).iter().take(top))
            .map(|off| {
                format!(
                    "{}: {:.0}",
                    working.names(&off.points).join("-"),
                    off.amount
                )
            })
            .collect();
        out.push(told);
    }

    let mut turned = kind("points that turn back", now.turned.len(), then.turned.len());
    turned.listed = listed(working.names(&now.turned[..now.turned.len().min(top)]));
    out.push(turned);

    let (a, b) = (&now.faults, &then.faults);
    let mut flat = kind("faces pressed flat", a.flat.len(), b.flat.len());
    flat.places = (a.flat.iter().take(top))
        .map(|corner| format!("at point {}: {:.0}", working.name(corner.at), corner.angle))
        .collect();
    let mut folded = kind("faces folded", a.folded.len(), b.folded.len());
    folded.places = (a.folded.iter().take(top))
        .map(|fold| {
            let quad = working.names(&fold.quad).join("-");
            format!("{quad}: {:.0}", fold.degrees())
        })
        .collect();
    let mut over = kind("faces turned over", a.over.len(), b.over.len());
    let face = |face: &Vec<usize>| working.names(face).join("-");
    over.listed = listed(a.over.iter().take(top).map(face).collect());
    let mut crossed = kind(CROSSED, a.crossed.len(), b.crossed.len());
    crossed.listed = edges(&a.crossed);
    let mut lapped = kind(LAPPED, a.lapped.len(), b.lapped.len());
    lapped.listed = edges(&a.lapped);
    out.extend([flat, folded, over, crossed, lapped]);
    out
}

fn run(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let top: usize = args.number("--top")?;
    let folder = work_folder(args, context)?;
    let choice = choice(&folder, args, args.get("--region"), false)?;
    let working = Working::open(&folder, &choice)?;
    if working.faces.is_empty() {
        return Err("there is nothing to comb: there are no faces yet".into());
    }
    let area = area(&working, args)?;
    let now = Report::new(&area, &working.co);
    let then = Report::new(&area, &working.opened);

    let mut reply = Reply::new();
    let looked_at = area.moving.iter().filter(|&&moving| moving).count();
    reply.line(format!(
        "{looked_at} points looked at, margin rows included (as opened in brackets)"
    ));
    reply.set("points", looked_at);

    let mut checks: Vec<Value> = Vec::new();
    for told in told(&working, &now, &then, top) {
        let listed = told.listed.as_deref().map(|listed| format!(" {listed}"));
        let listed = listed.unwrap_or_default();
        reply.line(format!(
            "{}: {} [{}]{listed}",
            told.what, told.now, told.then
        ));
        for place in &told.places {
            reply.line(format!("  {place}"));
        }
        checks.push(
            json!({"what": told.what, "now": told.now, "opened": told.then, "places": told.places}),
        );
    }
    reply.set("checks", checks);

    if let (Some(now), Some(then)) = (now.shortest, then.shortest) {
        reply.line(format!("shortest edge, of the usual: {now:.2} [{then:.2}]"));
        reply.set("shortest_edge", json!({"now": now, "opened": then}));
    }
    let ((point, cells), (point_then, cells_then)) = (now.farthest, then.farthest);
    reply.line(format!(
        "farthest from its shape, in cells: {cells:.2} at point {} [{cells_then:.2} at {}]",
        working.name(point),
        working.name(point_then)
    ));
    reply.set("farthest", json!({"now": cells, "opened": cells_then}));

    marks::write(&working, then.marks(), now.marks()).map_err(Failure::Tool)?;
    for line in now.advice() {
        reply.line(line);
    }
    reply.line("numbers only point at places; look at them with modelique render --marks comb");
    reply.set("marks", crate::NAME);
    reply.state(working.state());
    Ok(reply)
}
