/* BLOCK_HEADER_BEGIN =======================================================================
File    : check.rs
Updated : 2026-12-31

# Description
`mesh check`: faces that lost their form and edges that are not joined well, beside those of the
parts as they came in, and with `--against source` where the mesh and the source are apart.

# Notes and constraints
It changes nothing: it writes the marks `check` only. How evenly lines run is not looked at here.
The parts as they came in are read from their records in the folder, so the counts in brackets stay
when the history of steps is gone.
========================================================================= BLOCK_HEADER_END */

use serde_json::{Value, json};

use modelique_core::command::{Args, Command, Opt, Touches};
use modelique_core::marks::MarkFile;
use modelique_core::mesh::Mesh;
use modelique_core::run::{Context, Failure, Reply, work_folder};
use modelique_core::symmetry::ONE_SIDE;

use crate::against::{self, Against};
use crate::faces::{self, Faults, Joints, paired};
use crate::marks::{Color, Marks};
use crate::mesh::{Edge, steps};
use crate::working::{Body, Choice, PART, Working};

const FLAT: Color = [255, 140, 30];
const FOLDED: Color = [60, 200, 60];
const OVER: Color = [0, 0, 0];
const CROSSED: Color = [255, 255, 255];
const LAPPED: Color = [130, 130, 130];
const CROWDED: Color = [255, 40, 40];
const AGAINST: Color = [255, 60, 255];
const ODD: Color = [150, 70, 255];
const OPEN: Color = [60, 220, 220];
const ALONE: Color = [255, 225, 60];

const LEGEND: &str = "orange dot: pressed flat | green edge: around a folded face | black edge: around a face turned \
                      over | white edge: runs through its own piece | gray edge: runs through another piece | red \
                      edge: more than two faces | magenta edge: its faces look opposite ways | purple dot: face \
                      that is not a quad | cyan edge: open border | yellow dot: no twin, or at a face without one";

// ------------------------------------------------------------
/// The name that the marks are written under.
// ------------------------------------------------------------
const MARKS: &str = "check";

// ----------------------------------------------------------------------
/// `mesh check`.
// ----------------------------------------------------------------------
pub(crate) const CHECK: Command = Command {
    name: "check",
    about: "count bad faces and edges, now and as opened\n\
            Flat, folded, turned over and crossing faces, and edges that are not joined well. In brackets is what \
            the parts had when they came in. --against source also tells where no face covers the source and where \
            the mesh is off it. The places are drawn by render --marks check.",
    words: &[],
    options: &[
        PART,
        Opt {
            name: "--region",
            value: "<name>",
            default: "",
            about: "only what is at this selection",
        },
        Opt {
            name: "--top",
            value: "<n>",
            default: "8",
            about: "places listed per value",
        },
        Opt {
            name: "--against",
            value: "source",
            default: "",
            about: "also compare with the source",
        },
        ONE_SIDE,
    ],
    touches: Touches::Reads,
    run,
};

// --------------------------------------------------------------------------------
/// `check`, which all sections share: the same over every part, or over
/// those that are named.
// --------------------------------------------------------------------------------
pub const CHECK_ALL: Command = Command {
    name: "check",
    about: "count bad faces and edges of all parts, now and as opened",
    words: &["[part...]"],
    options: &[
        Opt {
            name: "--region",
            value: "<name>",
            default: "",
            about: "only what is at this selection",
        },
        Opt {
            name: "--top",
            value: "<n>",
            default: "8",
            about: "places listed per value",
        },
        Opt {
            name: "--against",
            value: "source",
            default: "",
            about: "also compare with the source",
        },
        ONE_SIDE,
    ],
    touches: Touches::Reads,
    run: run_all,
};

// All that was found in one state of the mesh.
struct Found {
    faults: Faults,
    joints: Joints,
    // Faces that are not quads.
    odd: Vec<Vec<usize>>,
    // Points without a twin on a mirrored mesh, and faces that the other half does not have.
    alone: Vec<usize>,
    uneven: Vec<Vec<usize>>,
}

impl Found {
    // Only what touches the selection, if one is named; a state without that name has nothing to show.
    fn new(working: &Working, name: Option<&str>) -> Found {
        let these = match name {
            Some(name) => working
                .region(name)
                .unwrap_or_default()
                .covers(&working.mesh),
            None => vec![true; working.mesh.count],
        };
        let edge = |edges: Vec<Edge>| {
            let near = edges.into_iter().filter(|&(a, b)| these[a] && these[b]);
            near.collect()
        };
        let Joints {
            open,
            crowded,
            against,
        } = Joints::new(&working.faces);
        let touches = |face: &Vec<usize>| face.iter().any(|&v| these[v]);
        let odd = working.faces.iter().filter(|face| face.len() != 4);
        let alone = |&v: &usize| working.mirror.is_some() && these[v] && working.twins[v].is_none();
        let pairs = match working.mirror {
            Some(_) => paired(&working.faces, &working.twins),
            None => vec![true; working.faces.len()],
        };
        let uneven = working.faces.iter().zip(pairs);
        let uneven = uneven.filter(|(face, pair)| !pair && touches(face));

        Found {
            faults: Faults::new(&working.mesh, &working.co, &these),
            joints: Joints {
                open: edge(open),
                crowded: edge(crowded),
                against: edge(against),
            },
            odd: odd.filter(|face| touches(face)).cloned().collect(),
            alone: (0..working.mesh.count).filter(alone).collect(),
            uneven: uneven.map(|(face, _)| face.clone()).collect(),
        }
    }

    // Its marks over those there are already.
    fn marks(&self, mut out: Marks) -> Marks {
        let mut edges = |edges: &[Edge], color| {
            out.edges.extend(edges.iter().map(|&(a, b)| (a, b, color)));
        };
        edges(&self.joints.open, OPEN);
        for fold in &self.faults.folded {
            edges(&steps(&fold.quad, true), FOLDED);
        }
        for face in &self.faults.over {
            edges(&steps(face, true), OVER);
        }
        edges(&self.faults.lapped, LAPPED);
        edges(&self.faults.crossed, CROSSED);
        edges(&self.joints.against, AGAINST);
        edges(&self.joints.crowded, CROWDED);
        let dot = |color| move |&v: &usize| (v, color);
        out.dots
            .extend(self.uneven.iter().flatten().map(dot(ALONE)));
        out.dots.extend(self.alone.iter().map(dot(ALONE)));
        out.dots.extend(self.odd.iter().flatten().map(dot(ODD)));
        out.dots
            .extend(self.faults.flat.iter().map(|corner| (corner.at, FLAT)));
        out
    }

    // What was found, kind by kind: what it is, how many, and no more than `top` places.
    fn kinds(&self, working: &Working, top: usize) -> Vec<(&'static str, usize, Vec<String>)> {
        let edges = |edges: &[Edge]| -> Vec<String> {
            let one = |&(a, b): &Edge| format!("{}-{}", working.name(a), working.name(b));
            edges.iter().take(top).map(one).collect()
        };
        let listed = |faces: &[Vec<usize>]| -> Vec<String> {
            let one = |face: &Vec<usize>| working.names(face).join("-");
            faces.iter().take(top).map(one).collect()
        };
        let (faults, joints) = (&self.faults, &self.joints);
        let corners = faults
            .flat
            .iter()
            .take(top)
            .map(|corner| format!("at point {}: {:.0}", working.name(corner.at), corner.angle));
        let folds = faults.folded.iter().take(top).map(|fold| {
            let quad = working.names(&fold.quad).join("-");
            format!("{quad}: {:.0}", fold.degrees())
        });

        let mut out = vec![
            ("faces pressed flat", faults.flat.len(), corners.collect()),
            ("faces folded", faults.folded.len(), folds.collect()),
            ("faces turned over", faults.over.len(), listed(&faults.over)),
            (faces::CROSSED, faults.crossed.len(), edges(&faults.crossed)),
            (faces::LAPPED, faults.lapped.len(), edges(&faults.lapped)),
            (
                "edges with more than two faces",
                joints.crowded.len(),
                edges(&joints.crowded),
            ),
            (
                "edges whose faces look opposite ways",
                joints.against.len(),
                edges(&joints.against),
            ),
            (
                "faces that are not quads",
                self.odd.len(),
                listed(&self.odd),
            ),
            // An opening is not a fault, so its edges are only counted.
            ("edges on an open border", joints.open.len(), Vec::new()),
        ];
        if working.mirror.is_some() {
            let points = self.alone.iter().take(top);
            let points = points.map(|&v| format!("point {}", working.name(v)));
            out.push(("points without a twin", self.alone.len(), points.collect()));
            out.push((
                "faces without a twin",
                self.uneven.len(),
                listed(&self.uneven),
            ));
        }
        out
    }
}

// The chosen parts as they came in. A part that was made here was empty then.
fn as_opened(working: &Working) -> Result<Working, String> {
    let mut data = working.data.clone();
    for part in &mut data.model.parts {
        match data.opened.part(part.id()) {
            Some(then) => {
                part.mesh = then.mesh.clone();
                part.place = then.place;
            }
            None => part.mesh = Mesh::default(),
        }
    }

    let ids: Vec<u32> = working.parts.iter().map(|chosen| chosen.id).collect();
    let one_side = working.mirror.is_none();
    let folder = working.folder.clone();
    Working::new(folder, working.state, data, &ids, one_side, None)
}

fn run(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    checked(args, context, &Choice::of(args))
}

fn run_all(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let named = args.all("[part...]").into_iter().map(String::from);
    let choice = Choice {
        parts: named.collect(),
        every: true,
        ..Choice::of(args)
    };
    checked(args, context, &choice)
}

fn checked(args: &Args, context: &mut Context, choice: &Choice) -> Result<Reply, Failure> {
    let top: usize = args.number("--top")?;
    // The only thing to compare with is the source.
    let against = args.has("--against");
    if against {
        args.one_of("--against", &["source"])?;
    }
    let folder = work_folder(args, context)?;
    let working = Working::open(&folder, choice)?;
    let name = args.get("--region");
    if let Some(name) = name {
        working.region(name)?;
    }
    if against {
        working.points_of(Body::Source)?;
    }

    let opened = as_opened(&working)?;
    let (now, then) = (Found::new(&working, name), Found::new(&opened, name));

    let mut reply = Reply::new();
    reply.line("found now, and in brackets in the parts as they came in");
    let old = then.kinds(&opened, 0);
    let mut checks = Vec::new();
    for (what, count, places) in now.kinds(&working, top) {
        let before = old
            .iter()
            .find(|kind| kind.0 == what)
            .map_or(0, |kind| kind.1);
        reply.line(format!("{what}: {count} [{before}]"));
        for place in &places {
            reply.line(format!("  {place}"));
        }
        checks.push(json!({"what": what, "now": count, "opened": before, "places": places}));
    }
    reply.set("checks", checks);

    let mut marks = Marks::default();
    let mut legend = LEGEND.to_string();
    if against {
        let these = name
            .map(|name| {
                working
                    .region(name)
                    .map(|region| region.covers(&working.mesh))
            })
            .transpose()?;
        let found = Against::new(&working, these.as_deref())?;
        for line in found.said(&working, top) {
            reply.line(line);
        }
        reply.set("against", found.value(&working, top));
        marks = found.marks(top);
        legend = format!("{LEGEND} | {}", against::LEGEND);
    } else {
        reply.set("against", Value::Null);
    }

    // The state that is found first counts, so that of now goes before the one of then.
    let mut states = working.mark_states(&[(&working.co, now.marks(marks))])?;
    states.extend(opened.mark_states(&[(&opened.co, then.marks(Marks::default()))])?);
    folder
        .put_marks(MARKS, &MarkFile { legend, states })
        .map_err(Failure::Tool)?;
    reply.line("look at the places with modelique render --marks check");
    reply.set("marks", MARKS);
    reply.state(working.state);
    Ok(reply)
}
