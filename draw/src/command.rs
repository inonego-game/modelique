/* BLOCK_HEADER_BEGIN =======================================================================
File    : command.rs
Updated : 2026-12-31

# Description
The `render` command: takes what is to be shown out of the work folder, aims the cameras, draws
every view and writes one picture with its camera record.

# Notes and constraints
It reads the folder at one state and writes only the picture and the record, under work/views
unless --out names another place; that is a .png file, and never one of the folder's own files nor
one it was made from. Point and face numbers are those of one part. Views and yaws are counted
from the front of the folder.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::iter;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;

use glam::DVec3;

use modelique_core::camera::{Camera, Front};
use modelique_core::command::{Args, Command, Opt, Touches};
use modelique_core::folder::{Folder, View};
use modelique_core::marks::{Colour, MarkFile, Marks, digest};
use modelique_core::model::{Model, Part};
use modelique_core::reference::Reference;
use modelique_core::run::{Context, Failure, Reply, work_folder};
use modelique_core::select::{self, Selection, Selections};
use modelique_core::settings::{Project, User};
use modelique_core::views::{On, Pane, ViewRecord, part_digest, reference_digest};
use modelique_gpu::{Gpu, Purpose, Texture, Wanted, open};

use crate::kept;
use crate::material::{Blend, Material};
use crate::overlay::{self, BRIGHT_EDGE, Canvas, EDGE, LOCK, POINT, RIM, Word};
use crate::raster::{Drawn, Light, Shading, Stage, Surface};
use crate::shape::{Piece, Shape};
use crate::traced::{self, Traced};

// ------------------------------------------------------------
/// The colour of a face in no selection.
// ------------------------------------------------------------
const BARE: Colour = [170, 160, 152];

// ------------------------------------------------------------
/// Pictures in one row at most.
// ------------------------------------------------------------
const ACROSS: usize = 4;

const fn option(
    name: &'static str,
    value: &'static str,
    default: &'static str,
    about: &'static str,
) -> Opt {
    Opt {
        name,
        value,
        default,
        about,
    }
}

// ----------------------------------------------------------------------
/// `modelique render`, for the shared commands of the program.
// ----------------------------------------------------------------------
pub const RENDER: Command = Command {
    name: "render",
    about: "draw the model into a PNG; several views stand side by side",
    words: &["[part...]"],
    options: &[
        option(
            "--views",
            "<list>",
            "",
            "front, side, back, right, left, top, bottom or a yaw in degrees",
        ),
        option(
            "--yaw",
            "<degrees>",
            "",
            "one view, turned around the model from the front",
        ),
        option(
            "--pitch",
            "<degrees>",
            "",
            "one view, looking down on the model",
        ),
        option("--zoom", "<times>", "1", "closer"),
        option(
            "--center",
            "<point>",
            "",
            "put a point of a part in the middle",
        ),
        option(
            "--at",
            "<x,y>",
            "",
            "put in the middle what is at a pixel of the same view unzoomed",
        ),
        option("--region", "<name>", "", "aim at a named selection"),
        option(
            "--size",
            "<pixels>",
            "",
            "side of each square view, 64 to 8192; project.toml says the default",
        ),
        option(
            "--shading",
            "<way>",
            "",
            "wire, solid, textured, rendered or raytraced",
        ),
        option("--plain", "", "", "no lines of faces"),
        option(
            "--ids",
            "<what>",
            "",
            "point numbers: all, region, rim or numbers such as 3,17",
        ),
        option(
            "--marks",
            "<name>",
            "",
            "show the places found under this name",
        ),
        option(
            "--compare",
            "",
            "",
            "the state the folder began with, beside this one",
        ),
        option(
            "--last",
            "",
            "",
            "the state before the last change, beside this one",
        ),
        option(
            "--outline",
            "<of>",
            "",
            "outline of opened, last or source over the last picture",
        ),
        option("--on", "<what>", "mesh", "mesh, source or both"),
        option(
            "--name",
            "<name>",
            "",
            "name of the picture under work/views",
        ),
        option(
            "--out",
            "<file>",
            "",
            "write the picture to this .png file instead",
        ),
    ],
    touches: Touches::Reads,
    run,
};

// ----------------------------------------------------------------------
/// The most pixels of all pictures together: four of 8192, or 256 of
/// 1024. More would take several gigabytes.
// ----------------------------------------------------------------------
const MOST_PIXELS: u64 = 1 << 28;

// ============================================================
/// Which earlier state is asked for.
// ============================================================
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Earlier {
    /// As the folder began.
    Opened,
    /// As it was before the last change.
    Last,
}

// ============================================================
/// What the numbers on the picture are.
// ============================================================
#[derive(Clone, PartialEq, Debug)]
enum Ids {
    All,
    Region,
    Rim,
    Named(Vec<u32>),
}

// ============================================================
/// What was asked for, checked before anything is read.
// ============================================================
struct Asked {
    parts: Vec<String>,
    views: Option<Vec<(f64, f64)>>,
    zoom: f64,
    center: Option<u32>,
    at: Option<[f64; 2]>,
    region: Option<String>,
    size: Option<u32>,
    shading: Option<String>,
    plain: bool,
    ids: Option<Ids>,
    marks: Option<String>,
    states: Vec<Earlier>,
    outline: Option<String>,
    mesh: bool,
    source: bool,
    name: String,
    out: Option<PathBuf>,
}

// ============================================================
/// What was taken out of the folder.
// ============================================================
struct Taken {
    state: u64,
    project: Project,
    model: Model,
    // Name of a material, and what it is or why it cannot be read.
    materials: HashMap<String, Result<(Material, Option<String>), String>>,
    files: HashMap<String, Vec<u8>>,
    regions: Selections,
    marks: Option<MarkFile>,
    source: Option<Reference>,
    front: Front,
    // The states asked for by --compare and --last, in that order.
    earlier: Vec<Model>,
    // The state --outline asks for, when it is an earlier one.
    outlined: Option<Model>,
    // The parts as they came in, being made ready, when they differ from now and are not drawn anyway.
    kept: Option<thread::JoinHandle<Shape>>,
    // Whether the parts are as they came in.
    unchanged: bool,
}

// ============================================================
/// What the cameras are aimed by.
// ============================================================
struct Aimed<'a> {
    // Framed: the state looked at, and others that the frame holds too.
    framed: &'a Shape,
    also: Vec<&'a Shape>,
    // Where --center takes its point from.
    mesh: &'a Shape,
    // What --at finds the pixel on, and what says which of its triangles that way of drawing shows.
    looked: &'a Shape,
    surfaces: &'a [Surface],
    shading: Shading,
}

// ======================================================================
/// One picture of the sheet: what is drawn and with what on it.
// ======================================================================
struct Side<'a> {
    on: On,
    // The model drawn; none for the reference, which has nothing written on it.
    model: Option<&'a Model>,
    // Which entry of the drawn shapes.
    shape: usize,
}

fn run(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let asked = ask(args, context)?;
    let folder = work_folder(args, context)?;
    let user = User::load(context)?;
    // Opening the card takes long enough to be worth doing while the files are read and made ready.
    let card = thread::spawn(|| open(Purpose::Drawing, Wanted::default()));
    let mut taken = take(&folder, &asked)?;
    let kept = taken.kept.take();
    if let Some(out) = &asked.out {
        may_write(out, &folder, &taken.model)?;
    }

    let mut reply = Reply::new();
    reply.state(taken.state);

    for name in &asked.parts {
        if taken.model.part_named(name).is_none() {
            let names: Vec<&str> = taken.model.parts.iter().map(|p| p.name.as_str()).collect();
            return Err(format!(
                "there is no part '{name}'; the parts are {}",
                names.join(", ")
            )
            .into());
        }
    }

    let region = match &asked.region {
        Some(name) => Some(taken.regions.get(name).ok_or_else(|| {
            let names: Vec<&str> = taken.regions.keys().map(String::as_str).collect();
            match names.is_empty() {
                true => {
                    format!("there is no selection '{name}'; nothing is selected in this folder")
                }
                false => format!(
                    "there is no selection '{name}'; there are {}",
                    names.join(", ")
                ),
            }
        })?),
        None => None,
    };
    let numbered = numbered_part(&asked, &taken.model, region)?;

    // How it is shown.
    let (shading, asked_rays) = shading(&asked, &taken.project)?;
    let res = asked.size.unwrap_or(taken.project.render_size);
    if !(64..=8192).contains(&res) {
        return Err(
            format!("render size in project.toml is {res}; it is from 64 to 8192 pixels").into(),
        );
    }

    let views = match &asked.views {
        Some(views) => views.clone(),
        None => view_list(taken.project.render_views.iter().map(String::as_str))
            .map_err(|e| format!("views in project.toml: {e}"))?,
    };
    let views: Vec<(f64, f64)> = views
        .into_iter()
        .map(|(yaw, pitch)| (yaw + taken.front.yaw(), pitch))
        .collect();
    // The pictures are all held until the sheet of them is written.
    let sides = asked.states.len() + usize::from(asked.mesh) + usize::from(asked.source);
    let panes = (views.len() * sides) as u64;
    if panes * u64::from(res) * u64::from(res) > MOST_PIXELS {
        return Err(format!(
            "{panes} pictures of {res} pixels each are more than can be held at once; ask for fewer views or a smaller \
             --size"
        )
        .into());
    }

    if asked.at.is_some() && views.len() != 1 {
        return Err("--at needs one view: give --yaw, or one name in --views"
            .to_string()
            .into());
    }

    if let Some([x, y]) = asked.at
        && ![x, y].iter().all(|v| (0.0..f64::from(res)).contains(v))
    {
        return Err(format!("--at is outside of the picture, which is {res} pixels wide and high; in a sheet each view is one")
            .into());
    }

    // Materials and their pictures.
    let shown = |part: &Part| asked.parts.is_empty() || asked.parts.contains(&part.name);
    let (surfaces, places, files) = surfaces(&taken, shown, context)?;
    let pictures = thread::spawn(move || kept::decode(files));
    let bare = places[""];

    // The shapes: this state, then the earlier ones, then the reference.
    let shape_of = |model: &Model| {
        Shape::of(model, shown, |name| {
            let at = name
                .and_then(|name| places.get(name).copied())
                .unwrap_or(bare);
            (at, surfaces[at].textures[2].is_some())
        })
    };
    let now = shape_of(&taken.model);
    for (name, why) in &now.without_tangents {
        context.notice(&format!(
            "part {name}: drawn without its normal maps, as no tangents could be made: {why}"
        ));
    }
    // A mesh that has no faces yet is drawn empty, framed on its reference.
    if now.ends.is_empty() && asked.mesh && taken.source.is_none() {
        return Err("there is nothing to draw: the shown parts have no faces"
            .to_string()
            .into());
    }

    let mut shapes = Vec::new();
    let mut sides = Vec::new();
    for (which, model) in asked.states.iter().zip(&taken.earlier) {
        sides.push(Side {
            on: match which {
                Earlier::Opened => On::Opened,
                Earlier::Last => On::Last,
            },
            model: Some(model),
            shape: shapes.len(),
        });
        shapes.push(shape_of(model));
    }

    if let Some(source) = &taken.source {
        let mut shape = Shape::default();
        shape.add_bare(
            "source",
            &source.posed(),
            &source.corners,
            &source.ends,
            bare,
        );
        if asked.source {
            sides.push(Side {
                on: On::Source,
                model: None,
                shape: shapes.len(),
            });
        }

        shapes.push(shape);
    }

    let source_at = taken.source.as_ref().map(|_| shapes.len() - 1);
    let now_at = shapes.len();
    shapes.push(now);
    if asked.mesh {
        sides.push(Side {
            on: On::Mesh,
            model: Some(&taken.model),
            shape: now_at,
        });
    }

    let outline_shape = match asked.outline.as_deref() {
        None => None,
        Some("source") => source_at,
        Some(_) => {
            shapes.push(shape_of(
                taken.outlined.as_ref().expect("read with the folder"),
            ));
            Some(shapes.len() - 1)
        }
    };

    let kept = kept.map(|made| joined(made.join())).transpose()?;

    // The cameras, all framing the same place at the same scale.
    let on_mesh = region.is_some() || (asked.mesh && !shapes[now_at].ends.is_empty());
    let looked_at = match asked.mesh && !shapes[now_at].ends.is_empty() {
        true => now_at,
        false => source_at.expect("source is shown"),
    };
    // Other states of the mesh that the frame holds too.
    let mut also = Vec::new();
    if on_mesh {
        also.extend(&shapes[..asked.states.len()]);
        also.extend(
            outline_shape
                .filter(|&at| Some(at) != source_at)
                .map(|at| &shapes[at]),
        );
        also.extend(&kept);
    }

    let aimed = Aimed {
        framed: match on_mesh {
            true => &shapes[now_at],
            false => &shapes[looked_at],
        },
        also,
        mesh: &shapes[now_at],
        looked: &shapes[looked_at],
        surfaces: &surfaces,
        shading,
    };
    let cameras = cameras(&asked, &views, res, &aimed, region, numbered.as_deref())?;

    // The card.
    let pictures = joined(pictures.join())??;
    let gpu = joined(card.join())?.map_err(|e| Failure::Tool(e.to_string()))?;
    // The card was opened on another thread; this one drops what an earlier command left behind.
    gpu.forget_refused();
    // What this command holds is counted on its own, against the limit of its caller: commands that a daemon runs
    // together each have the whole of theirs.
    let gpu = Arc::new(gpu.for_command(user.gpu_memory_mb.saturating_mul(1 << 20)));
    // Before all that goes on the card, so that it is dropped after it.
    let mut unsettled = Unsettled(Some(gpu.clone()));

    let pictures = kept::upload(&gpu, pictures).map_err(Failure::Tool)?;

    if gpu.info().software {
        context.notice("no graphics card was found: a processor draws instead, which is slow");
    }

    let rays = asked_rays && traces(&gpu, pictures.len(), context);

    let light = Light {
        sun: DVec3::from_array(taken.project.sun_direction),
        strength: taken.project.sun_strength as f32,
        ambient: taken.project.ambient as f32,
        shadows: taken.project.shadows,
    };
    // Lines on faces are dark; alone on a dark background they are bright.
    let dark = taken
        .project
        .render_background
        .iter()
        .map(|&c| u32::from(c))
        .sum::<u32>()
        < 3 * 110;
    let line_colour = match shading {
        Shading::Wire if dark => Some(BRIGHT_EDGE),
        Shading::Wire | Shading::Solid => Some(EDGE),
        Shading::Textured | Shading::Rendered => None,
    }
    .filter(|_| !asked.plain);

    // One side after another, so that each shape goes to the card once.
    let mut canvases: Vec<Option<Canvas>> = (0..views.len() * sides.len()).map(|_| None).collect();
    let mut missed = 0;
    // The point numbers to write, and those of them that some view shows.
    let mut wanted = HashSet::new();
    let mut shown_numbers = HashSet::new();
    let legend = taken.marks.as_ref().map(|marks| marks.legend.clone());
    let mut marked = false;
    let mut odd = BTreeSet::new();

    let outline_near = match outline_shape {
        Some(at) => Some(nearness(
            &gpu,
            &shapes[at],
            &surfaces,
            &pictures,
            light,
            &cameras,
        )?),
        None => None,
    };

    for (column, side) in sides.iter().enumerate() {
        let shape = &shapes[side.shape];
        let tints = tints(shape, side.model, &taken.regions);
        // The reference has no materials of its own.
        let (worn, worn_pictures) = match side.on {
            On::Source => (&surfaces[..1], &pictures[..0]),
            _ => (&surfaces[..], &pictures[..]),
        };
        let mut drawer = match rays {
            true => Traced::new(
                gpu.clone(),
                shape,
                worn,
                worn_pictures,
                light,
                taken.project.render_background,
            )
            .map(|traced| Drawer::Rays(Box::new(traced))),
            false => Stage::new(
                gpu.clone(),
                shape,
                worn,
                worn_pictures,
                &tints,
                light,
                taken.project.render_background,
            )
            .map(|stage| Drawer::Raster(Box::new(stage))),
        }
        .map_err(|e| Failure::Tool(e.to_string()))?;

        let dressed = match side.model {
            None => dress_source(shape, &taken),
            Some(model) => dress(
                shape,
                model,
                &taken,
                &asked,
                region,
                numbered.as_deref(),
                line_colour,
            )?,
        };
        wanted.extend(dressed.labels.iter().map(|&v| shape.point_ids[v]));
        marked |= !dressed.marks.is_empty();
        odd.extend(
            dressed
                .marks
                .iter()
                .flat_map(|(_, marks)| &marks.places)
                .filter(|place| !overlay::writable(&place.1))
                .map(|place| place.1.clone()),
        );

        for (row, camera) in cameras.iter().enumerate() {
            // Lines alone are seen through: nothing hides them.
            let near = shading != Shading::Wire && !dressed.is_empty();
            let drawn = drawer
                .draw(camera, shading, near)
                .map_err(|e| Failure::Tool(e.to_string()))?;
            let mut canvas = Canvas::new(res, &drawn.rgba, drawn.near, camera.size * 0.012);
            if near {
                // What the map of nearness holds: see-through surfaces only where their materials are not shown.
                let covers = matches!(shading, Shading::Wire | Shading::Solid);
                let under = triangles(shape, worn, shading, camera, covers)
                    .map(|t| t.map(|p| camera.project(shape.points[p])));
                canvas.under(under.collect());
            }

            let outline = match (&outline_near, column + 1 == sides.len()) {
                (Some(near), true) => Some(near[row].as_slice()),
                _ => None,
            };
            missed += decorate(&mut canvas, camera, shape, &dressed, outline);
            shown_numbers.extend(
                dressed
                    .labels
                    .iter()
                    .filter(|&&v| canvas.seen(camera.project(shape.points[v]), 3.0))
                    .map(|&v| shape.point_ids[v]),
            );
            // Nothing more is asked about, and the pictures of all views are held together.
            canvas.under(Vec::new());
            canvases[row * sides.len() + column] = Some(canvas);
        }
    }

    // All of it has been sent and waited for.
    unsettled.0 = None;

    let canvases: Vec<Canvas> = canvases
        .into_iter()
        .map(|c| c.expect("every place was drawn"))
        .collect();
    let across = if sides.len() > 1 { sides.len() } else { ACROSS };
    let (png, width, height) = overlay::sheet(&canvases, across).map_err(Failure::Tool)?;

    // What was drawn, so that a pixel of the picture can be traced back.
    let across = canvases.len().min(across);
    let drawn: Vec<(BTreeMap<String, String>, Option<String>)> = sides
        .iter()
        .map(|side| match side.model {
            Some(model) => {
                let parts = model
                    .parts
                    .iter()
                    .filter(|part| shown(part))
                    .map(|part| (part.name.clone(), part_digest(model, part)))
                    .collect();
                (parts, None)
            }
            None => (BTreeMap::new(), taken.source.as_ref().map(reference_digest)),
        })
        .collect();
    let panes = (0..canvases.len())
        .map(|i| {
            let (row, column) = (i / sides.len(), i % sides.len());
            let camera = &cameras[row];
            Pane {
                left: (i % across) as u32 * (res + overlay::GAP),
                top: (i / across) as u32 * (res + overlay::GAP),
                on: sides[column].on,
                yaw: views[row].0,
                pitch: views[row].1,
                center: camera.center.to_array(),
                size: camera.size,
                parts: drawn[column].0.clone(),
                reference: drawn[column].1.clone(),
            }
        })
        .collect();
    let record = ViewRecord {
        state: taken.state,
        res,
        panes,
    }
    .value();
    let panes = record["panes"].clone();

    let path = match &asked.out {
        Some(path) => {
            save(path, &png)?;
            path.clone()
        }
        None => {
            let picture = format!("work/views/{}.png", asked.name);
            folder.put_aside(&picture, &png).map_err(Failure::Tool)?;
            folder
                .put_aside(
                    &format!("work/views/{}.json", asked.name),
                    record.to_string().as_bytes(),
                )
                .map_err(Failure::Tool)?;
            folder
                .root()
                .join("work")
                .join("views")
                .join(format!("{}.png", asked.name))
        }
    };

    reply.line(path.display().to_string());
    reply.set("path", path.display().to_string());
    reply.set("width", width);
    reply.set("height", height);
    reply.set("views", panes);

    if missed > 0 {
        reply.line(format!(
            "{missed} point numbers or names had no free place; zoom in or raise --size"
        ));
        reply.set("unplaced", missed as u64);
    }

    // Of all the points some are always at the back, but one that was named was meant to be seen.
    let hidden = wanted.difference(&shown_numbers).count();
    if matches!(asked.ids, Some(Ids::Named(_))) && hidden > 0 {
        reply.line(format!(
            "{hidden} of the points to label are behind something or outside every view"
        ));
        reply.set("hidden", hidden as u64);
    }

    // What the picture alone does not show: lines of the answer, and notes under --json.
    let mut notes = Vec::new();
    let from_opened =
        asked.states.contains(&Earlier::Opened) || asked.outline.as_deref() == Some("opened");
    if from_opened && taken.unchanged {
        notes.push("nothing has changed since the folder was made, so it looks as it did".into());
    }
    if !asked.states.is_empty() && matches!(shading, Shading::Textured | Shading::Rendered) {
        notes.push("earlier states are drawn with the materials and pictures of now".into());
    }
    if asked.ids.is_some() && !asked.mesh {
        notes.push("numbers are only written on the mesh, not on the source".into());
    }

    if let Some(legend) = legend {
        if !legend.is_empty() {
            reply.line(legend.clone());
        }

        reply.set("legend", legend);
        if !marked {
            notes.push(
                "none of these marks is for what the picture shows; if points moved since they were made, run the \
                 command that makes them again"
                    .to_string(),
            );
        }

        if !odd.is_empty() {
            let odd: Vec<String> = odd.into_iter().collect();
            notes.push(format!(
                "the picture has only plain letters, so ? stands in: {}",
                odd.join(", ")
            ));
        }
    }

    for note in &notes {
        reply.line(note.clone());
    }
    reply.set("notes", notes);

    Ok(reply)
}

// region: Options

fn ask(args: &Args, context: &Context) -> Result<Asked, Failure> {
    let number = |name: &str| -> Result<Option<f64>, String> {
        match args.get(name) {
            None => Ok(None),
            Some(_) => {
                let [value] = args.reals(name)?;
                Ok(Some(value))
            }
        }
    };
    let (yaw, pitch) = (number("--yaw")?, number("--pitch")?);
    let listed = match args.get("--views") {
        Some(list) => Some(view_list(list.split(','))?),
        None => None,
    };
    let views = match (yaw, pitch, listed) {
        (None, None, listed) => {
            // A pixel is named in one view, the front unless said otherwise.
            listed.or_else(|| args.has("--at").then(|| vec![(0.0, 0.0)]))
        }
        (yaw, pitch, None) => Some(vec![(yaw.unwrap_or(0.0), pitch.unwrap_or(0.0))]),
        _ => {
            return Err("give --views, or --yaw and --pitch for one view, not both"
                .to_string()
                .into());
        }
    };

    let zoom = number("--zoom")?.unwrap_or(1.0);
    if !(1e-3..=1e6).contains(&zoom) {
        return Err("--zoom is a number from 0.001 to 1000000"
            .to_string()
            .into());
    }

    let center = match args.get("--center") {
        None => None,
        Some(_) => Some(args.number::<u32>("--center")?),
    };
    let at = match args.get("--at") {
        None => None,
        Some(_) => Some(args.reals::<2>("--at")?),
    };
    if center.is_some() && at.is_some() {
        return Err("give --center or --at, not both".to_string().into());
    }

    let size = match args.get("--size") {
        None => None,
        Some(_) => {
            let size = args.number::<u32>("--size")?;
            if !(64..=8192).contains(&size) {
                return Err("--size is a number of pixels from 64 to 8192"
                    .to_string()
                    .into());
            }

            Some(size)
        }
    };
    let shading = match args.get("--shading") {
        None => None,
        Some(_) => Some(
            args.one_of(
                "--shading",
                &["wire", "solid", "textured", "rendered", "raytraced"],
            )?
            .to_string(),
        ),
    };

    let region = args.get("--region").map(str::to_string);
    let ids = match args.get("--ids") {
        None => None,
        Some("all") => Some(Ids::All),
        Some("region") => Some(Ids::Region),
        Some("rim") => Some(Ids::Rim),
        Some(list) => Some(Ids::Named(
            list.split(',')
                .map(|word| word.trim().parse())
                .collect::<Result<_, _>>()
                .map_err(|_| {
                    "--ids is all, region, rim or point numbers such as 3,17".to_string()
                })?,
        )),
    };
    if region.is_none() && matches!(ids, Some(Ids::Region | Ids::Rim)) {
        return Err("--ids region and --ids rim need --region"
            .to_string()
            .into());
    }

    let on = args.one_of("--on", &["mesh", "source", "both"])?;
    let (mesh, source) = (on != "source", on != "mesh");
    let states: Vec<Earlier> = [("--compare", Earlier::Opened), ("--last", Earlier::Last)]
        .into_iter()
        .filter(|(name, _)| args.has(name))
        .map(|(_, which)| which)
        .collect();
    if !mesh && !states.is_empty() {
        return Err(
            "--compare and --last are for the mesh; add --on both to see the source beside it"
                .to_string()
                .into(),
        );
    }

    let outline = match args.get("--outline") {
        None => None,
        Some(_) => Some(
            args.one_of("--outline", &["opened", "last", "source"])?
                .to_string(),
        ),
    };

    let out = match args.get("--out") {
        None => None,
        Some(given) => Some(context.path(given)?),
    };
    if out.is_some() && args.has("--name") {
        return Err("give --name or --out, not both".to_string().into());
    }

    let name = match args.get("--name") {
        Some(name) => {
            let plain = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | ' ');
            if name.is_empty() || name != name.trim() || !name.chars().all(plain) {
                return Err(
                    "--name is letters, digits, spaces, - and _; use --out for a path"
                        .to_string()
                        .into(),
                );
            }

            name.to_string()
        }
        None => region
            .as_deref()
            .filter(|name| {
                name.chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-'))
            })
            .unwrap_or("view")
            .to_string(),
    };

    Ok(Asked {
        parts: args
            .all("[part...]")
            .into_iter()
            .map(str::to_string)
            .collect(),
        views,
        zoom,
        center,
        at,
        region,
        size,
        shading,
        plain: args.has("--plain"),
        ids,
        marks: args.get("--marks").map(str::to_string),
        states,
        outline,
        mesh,
        source: source && args.has("--on"),
        name,
        out,
    })
}

// ------------------------------------------------------------
/// The yaw and pitch of each named view.
// ------------------------------------------------------------
fn view_list<'a>(names: impl Iterator<Item = &'a str>) -> Result<Vec<(f64, f64)>, String> {
    let one = |name: &str| {
        Ok(match name.trim() {
            "front" => (0.0, 0.0),
            "side" | "right" => (90.0, 0.0),
            "back" => (180.0, 0.0),
            "left" => (270.0, 0.0),
            "top" => (0.0, 90.0),
            "bottom" => (0.0, -90.0),
            other => match other.parse::<f64>() {
                Ok(yaw) if yaw.is_finite() => (yaw, 0.0),
                _ => {
                    return Err(format!(
                        "'{other}' is not a view: front, side, back, right, left, top, bottom or degrees"
                    ));
                }
            },
        })
    };
    let views: Vec<(f64, f64)> = names.map(one).collect::<Result<_, _>>()?;

    if views.is_empty() || views.len() > 32 {
        return Err("there is one view at least and 32 at most".to_string());
    }

    Ok(views)
}

// ------------------------------------------------------------
/// The way of drawing, and whether rays were asked for.
// ------------------------------------------------------------
fn shading(asked: &Asked, project: &Project) -> Result<(Shading, bool), Failure> {
    let looks_at_the_mesh = asked.ids.is_some()
        || asked.marks.is_some()
        || !asked.states.is_empty()
        || asked.outline.is_some()
        || asked.region.is_some()
        || asked.plain
        || asked.source;
    let word = match &asked.shading {
        Some(word) => word.as_str(),
        None if looks_at_the_mesh => "solid",
        None => project.render_shading.as_str(),
    };

    let shading = match word {
        "wire" => Shading::Wire,
        "solid" => Shading::Solid,
        "textured" => Shading::Textured,
        // Rays draw what rendered draws, and rendered stands in where they cannot.
        "rendered" | "raytraced" => Shading::Rendered,
        other => {
            return Err(
                format!("shading in project.toml: '{other}' is not a way of shading").into(),
            );
        }
    };
    Ok((shading, word == "raytraced"))
}

// ----------------------------------------------------------------------
/// Whether rays can be followed, as asked; says why not where they
/// cannot.
// ----------------------------------------------------------------------
fn traces(gpu: &Gpu, pictures: usize, context: &mut Context) -> bool {
    let Some(why) = traced::missing(gpu, pictures) else {
        return true;
    };

    context.notice(&format!(
        "drawn rasterised, as rendered, without ray tracing: {why}"
    ));
    false
}

// endregion: Options

// region: Reading

fn take(folder: &Folder, asked: &Asked) -> Result<Taken, Failure> {
    let project = folder.settings()?;
    let outline = match asked.outline.as_deref() {
        Some("opened") => Some(Earlier::Opened),
        Some("last") => Some(Earlier::Last),
        _ => None,
    };
    let drawn_opened = asked.states.contains(&Earlier::Opened) || outline == Some(Earlier::Opened);
    let on_mesh = asked.mesh || asked.region.is_some();
    let (state, load, before, opened, materials, files, regions, marks, source, front) = folder
        .read(|view| {
            let load = view.load_model()?;
            // None for the parts as they came in, which are made from the model of now.
            let before = asked
                .states
                .iter()
                .copied()
                .chain(outline)
                .map(|which| match which {
                    Earlier::Opened => Ok(None),
                    Earlier::Last => load_last(view).map(Some),
                })
                .collect::<Result<Vec<_>, String>>()?;
            // The frame is kept on how the parts came in, so they are read whatever is drawn.
            let opened = view.load_opened()?;
            let mut materials = HashMap::new();
            let mut files = HashMap::new();
            for path in view.list("work/material")? {
                let Some(name) = path
                    .strip_prefix("work/material/")
                    .and_then(|rest| rest.strip_suffix("/material.toml"))
                else {
                    continue;
                };
                let bytes = view.bytes(&path)?.unwrap_or_default();
                let parsed = String::from_utf8(bytes)
                    .map_err(|_| format!("{path} is not text"))
                    .and_then(|text| Material::parse(&text, &path));
                if let Ok((material, _)) = &parsed {
                    let named = [
                        &material.base_color_texture,
                        &material.orm_texture,
                        &material.normal_texture,
                    ];
                    for file in named.into_iter().flatten() {
                        read_texture(view, file, &mut files)?;
                    }
                }

                materials.insert(name.to_string(), parsed);
            }

            let regions = view.selections()?;
            let marks = match &asked.marks {
                Some(name) => Some(read_marks(view, name)?),
                None => None,
            };
            let source = if asked.source || asked.outline.as_deref() == Some("source") {
                Some(view.reference()?.ok_or(
                    "there is no reference model in this folder (work/target or work/source)",
                )?)
            } else {
                None
            };
            let front = view.shaping()?.front()?;

            Ok((
                view.state(),
                load,
                before,
                opened,
                materials,
                files,
                regions,
                marks,
                source,
                front,
            ))
        })?;

    let model = load()?;
    let opened = opened(&model)?;
    if drawn_opened && opened.parts.is_empty() && !model.parts.is_empty() {
        return Err(
            "--compare and --outline opened: no part of this folder came in from a file"
                .to_string()
                .into(),
        );
    }

    let unchanged = as_it_came(&opened, &model);
    let mut earlier = before
        .into_iter()
        .map(|load| match load {
            Some(load) => load(),
            None => Ok(opened.clone()),
        })
        .collect::<Result<Vec<_>, String>>()?;
    // The one for the outline was asked for last.
    let outlined = outline.and_then(|_| earlier.pop());

    // What has no faces yet is framed on the reference.
    let bare = model
        .parts
        .iter()
        .filter(|part| asked.parts.is_empty() || asked.parts.contains(&part.name))
        .all(|part| part.mesh.faces() == 0);
    let source = match source {
        None if bare && asked.mesh => folder.read(|view| view.reference())?,
        source => source,
    };

    let parts = asked.parts.clone();
    let kept = (on_mesh && !drawn_opened && !unchanged).then(|| {
        thread::spawn(move || {
            let shown = |part: &Part| parts.is_empty() || parts.contains(&part.name);
            // Only the places are of use: no materials, so no tangents.
            Shape::of(&opened, shown, |_| (0, false))
        })
    });

    Ok(Taken {
        state,
        project,
        model,
        earlier,
        outlined,
        kept,
        unchanged,
        materials,
        files,
        regions,
        marks: match marks {
            Some((name, text)) => Some(MarkFile::parse(&text, &name)?),
            None => None,
        },
        source,
        front,
    })
}

// ------------------------------------------------------------
/// Whether the parts and their points and faces are those that came in.
// ------------------------------------------------------------
fn as_it_came(opened: &Model, now: &Model) -> bool {
    opened.parts.len() == now.parts.len()
        && now.parts.iter().all(|part| {
            opened.part(part.id()).is_some_and(|then| {
                then.place == part.place
                    && then.mesh.co == part.mesh.co
                    && then.mesh.corners == part.mesh.corners
                    && then.mesh.ends == part.mesh.ends
            })
        })
}

// --------------------------------------------------------------------------------
/// The bytes of a picture a material names, if it is there; paths are
/// taken from work/.
// --------------------------------------------------------------------------------
fn read_texture(
    view: &View,
    file: &str,
    files: &mut HashMap<String, Vec<u8>>,
) -> Result<(), String> {
    let written = file.replace('\\', "/");
    let mut names = Vec::new();
    for part in Path::new(&written).components() {
        match part {
            Component::CurDir => {}
            Component::Normal(name) => names.extend(name.to_str()),
            // What leads out of work/ is not followed.
            _ => return Ok(()),
        }
    }

    if !names.is_empty()
        && !files.contains_key(file)
        && let Some(bytes) = view.bytes(&format!("work/{}", names.join("/")))?
    {
        files.insert(file.to_string(), bytes);
    }

    Ok(())
}

fn read_marks(view: &View, name: &str) -> Result<(String, Vec<u8>), String> {
    let there: Vec<String> = view
        .list("work/marks")?
        .iter()
        .filter_map(|path| path.strip_prefix("work/marks/")?.strip_suffix(".json"))
        .map(str::to_string)
        .collect();

    if !there.iter().any(|found| found == name) {
        return Err(match there.is_empty() {
            true => format!("there are no marks '{name}'; nothing has been marked in this folder"),
            false => format!(
                "there are no marks '{name}'; there are {}",
                there.join(", ")
            ),
        });
    }

    let text = view
        .bytes(&format!("work/marks/{name}.json"))?
        .unwrap_or_default();
    Ok((name.to_string(), text))
}

// --------------------------------------------------------------------------------
/// The files of the state before the last step, to make its model of them
/// after the folder is let go.
// --------------------------------------------------------------------------------
fn load_last(view: &View) -> Result<impl FnOnce() -> Result<Model, String> + use<>, String> {
    view.load_model_back(1)?.ok_or_else(|| {
        "--last and --outline last: there is no earlier step in this folder".to_string()
    })
}

// endregion: Reading

// region: Materials

// ================================================================================
/// The surfaces of the shown parts, the place of each material by name
/// ("" for none) and the files of their pictures, as `kept::decode`
/// takes them.
// ================================================================================
type Surfaces = (
    Vec<Surface>,
    HashMap<String, usize>,
    Vec<(Vec<u8>, bool, String)>,
);

fn surfaces(
    taken: &Taken,
    shown: impl Fn(&modelique_core::model::Part) -> bool,
    context: &mut Context,
) -> Result<Surfaces, Failure> {
    let names: BTreeSet<&str> = iter::once(&taken.model)
        .chain(&taken.earlier)
        .chain(&taken.outlined)
        .flat_map(|model| &model.parts)
        .filter(|part| shown(part))
        .flat_map(|part| part.materials.iter().map(String::as_str))
        .collect();
    let mut surfaces = vec![Surface {
        material: Material::bare(),
        textures: [None; 3],
    }];
    let mut places = HashMap::from([(String::new(), 0)]);
    let mut files: Vec<(Vec<u8>, bool, String)> = Vec::new();
    let mut opened: HashMap<(&str, bool), usize> = HashMap::new();
    let mut without = Vec::new();

    for name in names {
        let material = match taken.materials.get(name) {
            None => {
                without.push(name);
                continue;
            }
            Some(Err(why)) => return Err(why.clone().into()),
            Some(Ok((material, missing))) => {
                if let Some(missing) = missing {
                    context.notice(missing);
                }

                material
            }
        };
        let wanted = [
            (&material.base_color_texture, true),
            (&material.orm_texture, false),
            (&material.normal_texture, false),
        ];
        let mut textures = [None; 3];
        for (slot, (file, srgb)) in wanted.into_iter().enumerate() {
            let Some(file) = file else { continue };
            let Some(bytes) = taken.files.get(file) else {
                context.notice(&format!(
                    "material {name}: there is no picture work/{file}; drawn without it"
                ));
                continue;
            };
            let at = *opened.entry((file.as_str(), srgb)).or_insert_with(|| {
                files.push((bytes.clone(), srgb, format!("work/{file}")));
                files.len() - 1
            });
            textures[slot] = Some(at);
        }

        places.insert(name.to_string(), surfaces.len());
        surfaces.push(Surface {
            material: material.clone(),
            textures,
        });
    }

    if !without.is_empty() {
        context.notice(&format!(
            "no material.toml under work/material for {}; drawn grey",
            without.join(", ")
        ));
    }

    Ok((surfaces, places, files))
}

// endregion: Materials

// region: Aiming

// --------------------------------------------------------------------------------
/// The part that point numbers are meant for, if any option uses numbers.
// --------------------------------------------------------------------------------
fn numbered_part(
    asked: &Asked,
    model: &Model,
    region: Option<&Selection>,
) -> Result<Option<String>, Failure> {
    if asked.ids.is_none() && asked.center.is_none() {
        return Ok(None);
    }

    let found = match (region, asked.parts.as_slice(), model.parts.as_slice()) {
        (Some(region), _, _) => Some(region.part.clone()),
        (None, [one], _) => Some(one.clone()),
        (None, [], [only]) => Some(only.name.clone()),
        _ => None,
    };

    match found {
        Some(name) => Ok(Some(name)),
        None => Err(
            "point numbers are per part: name one part, as in `render body --ids all`"
                .to_string()
                .into(),
        ),
    }
}

// --------------------------------------------------------------------------------
/// The places among the points of a shape of points given by their numbers.
// --------------------------------------------------------------------------------
fn places_of(shape: &Shape, piece: &Piece, numbers: &[u32]) -> Result<Vec<usize>, String> {
    let by_number = shape.points_by_number(piece);
    numbers
        .iter()
        .map(|number| {
            by_number
                .get(number)
                .copied()
                .ok_or_else(|| format!("the part '{}' has no point {number}", piece.name))
        })
        .collect()
}

// ----------------------------------------------------------------------
/// The points a selection covers: its own and those of its faces.
// ----------------------------------------------------------------------
fn covered(shape: &Shape, piece: &Piece, region: &Selection) -> Vec<usize> {
    let by_number = shape.points_by_number(piece);
    let faces: HashSet<u32> = region.faces.iter().copied().collect();
    let mut out: BTreeSet<usize> = region
        .points
        .iter()
        .chain(&region.rim)
        .filter_map(|n| by_number.get(n).copied())
        .collect();

    for face in piece
        .faces
        .clone()
        .filter(|&f| faces.contains(&shape.face_ids[f]))
    {
        out.extend(shape.face(face).map(|c| shape.corners[c] as usize));
    }

    out.into_iter().collect()
}

fn piece<'a>(shape: &'a Shape, name: &str) -> Option<&'a Piece> {
    shape.pieces.iter().find(|piece| piece.name == name)
}

// --------------------------------------------------------------------------------
/// The points of a shape that a frame holds: those its faces use, or what
/// the selection covers.
// --------------------------------------------------------------------------------
fn framed(shape: &Shape, region: Option<&Selection>) -> Vec<DVec3> {
    match region {
        Some(region) => piece(shape, &region.part)
            .map(|piece| covered(shape, piece, region))
            .unwrap_or_default()
            .into_iter()
            .map(|at| shape.points[at])
            .collect(),
        // Points that no face uses do not count.
        None => {
            let mut used = vec![false; shape.points.len()];
            for &corner in &shape.corners {
                used[corner as usize] = true;
            }

            iter::zip(&shape.points, used)
                .filter_map(|(&point, used)| used.then_some(point))
                .collect()
        }
    }
}

fn cameras(
    asked: &Asked,
    views: &[(f64, f64)],
    res: u32,
    aimed: &Aimed,
    region: Option<&Selection>,
    numbered: Option<&str>,
) -> Result<Vec<Camera>, Failure> {
    let shape = aimed.framed;
    if let Some(region) = region
        && piece(shape, &region.part).is_none()
    {
        return Err(format!(
            "the selection is on the part '{}', which is not shown",
            region.part
        )
        .into());
    }

    let mut shown = framed(shape, region);
    if region.is_some() && shown.is_empty() {
        return Err("the selection covers nothing that is there now"
            .to_string()
            .into());
    }

    for &other in &aimed.also {
        shown.extend(framed(other, region));
    }

    let center = match asked.center {
        Some(number) => {
            let name = numbered.expect("a part was found for numbers");
            let piece =
                piece(aimed.mesh, name).ok_or_else(|| format!("the part '{name}' is not shown"))?;
            Some(aimed.mesh.points[places_of(aimed.mesh, piece, &[number])?[0]])
        }
        None => None,
    };
    // A single point has no extent of its own.
    let least = shape.edge_length().max(1e-6);

    let mut cameras: Vec<Camera> = views
        .iter()
        .map(|&(yaw, pitch)| {
            let mut camera = Camera::new(yaw, pitch, res);
            camera.frame(shown.iter().copied(), least);
            camera
        })
        .collect();
    let size = cameras.iter().map(|c| c.size).fold(0.0, f64::max);

    for camera in &mut cameras {
        camera.size = size;
        if let Some(center) = center {
            camera.center = center;
        }

        if let Some([x, y]) = asked.at {
            // Whatever the pixel shows, whether selected or not.
            let looked = aimed.looked;
            let view = *camera;
            let shown = || triangles(looked, aimed.surfaces, aimed.shading, &view, true);
            let mut on = vec![false; looked.points.len()];
            for point in shown().flatten() {
                on[point] = true;
            }

            let points = iter::zip(&looked.points, on).filter_map(|(&p, on)| on.then_some(p));
            camera.center_under(shown().map(|t| t.map(|p| looked.points[p])), points, x, y);
        }

        camera.size /= asked.zoom;
    }

    Ok(cameras)
}

// --------------------------------------------------------------------------------
/// The triangles of a shape that a view draws, as places among its
/// points. A rendered picture leaves out those turned away whose material
/// is seen from one side; see-through and cut-out ones are left out on request.
// --------------------------------------------------------------------------------
fn triangles<'a>(
    shape: &'a Shape,
    surfaces: &'a [Surface],
    shading: Shading,
    camera: &'a Camera,
    see_through: bool,
) -> impl Iterator<Item = [usize; 3]> + 'a {
    iter::zip(&shape.triangles, &shape.triangle_faces).filter_map(move |(triangle, &face)| {
        let material = &surfaces[shape.materials[face as usize]].material;
        if material.blend != Blend::Opaque && !see_through {
            return None;
        }

        let points = triangle.map(|c| shape.corners[c as usize] as usize);
        if shading == Shading::Rendered && !material.double_sided {
            let [a, b, c] = points.map(|p| camera.project(shape.points[p]));
            // Rows of pixels run down, so that a face turned to the viewer goes round the negative way.
            if (b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y) >= 0.0 {
                return None;
            }
        }

        Some(points)
    })
}

// endregion: Aiming

// region: Drawing on top

// ================================================================================
/// What is drawn over the surfaces of one shape, the same in every view.
// ================================================================================
#[derive(Default)]
struct Dressing {
    // Edge, colour, width; as places among the points.
    edges: Vec<([u32; 2], Colour, i64)>,
    locked: Vec<usize>,
    labels: Vec<usize>,
    // Marks of each marked part, with its piece.
    marks: Vec<(usize, Marks)>,
}

impl Dressing {
    fn is_empty(&self) -> bool {
        self.edges.is_empty()
            && self.locked.is_empty()
            && self.labels.is_empty()
            && self.marks.is_empty()
    }
}

// The marks that were made for the source as it stands.
fn dress_source(shape: &Shape, taken: &Taken) -> Dressing {
    let mut out = Dressing::default();
    let (Some(source), Some(file)) = (&taken.source, &taken.marks) else {
        return out;
    };
    let of = reference_digest(source);
    let found = file
        .states
        .iter()
        .find(|(name, made_for, _)| name == "source" && *made_for == of);
    let at = shape.pieces.iter().position(|piece| piece.name == "source");
    if let (Some((_, _, marks)), Some(at)) = (found, at) {
        out.marks.push((at, marks.clone()));
    }

    out
}

fn dress(
    shape: &Shape,
    model: &Model,
    taken: &Taken,
    asked: &Asked,
    region: Option<&Selection>,
    numbered: Option<&str>,
    line: Option<Colour>,
) -> Result<Dressing, Failure> {
    let mut out = Dressing::default();

    for (index, piece) in shape.pieces.iter().enumerate() {
        let by_number = shape.points_by_number(piece);
        let edge = |a: u32, b: u32| {
            let (a, b) = (*by_number.get(&a)? as u32, *by_number.get(&b)? as u32);
            Some([a.min(b), a.max(b)])
        };
        let found = taken.marks.as_ref().and_then(|file| {
            // Marks hold only for the points they were made for.
            let part = model.part_named(&piece.name)?;
            let of = digest(&part.mesh.co);
            file.states
                .iter()
                .find(|(name, made_for, _)| name == &piece.name && *made_for == of)
        });
        let mut painted: HashMap<[u32; 2], (Colour, i64)> = HashMap::new();

        if line.is_some() {
            for (_, selected) in taken.regions.iter().filter(|(_, r)| r.part == piece.name) {
                let steps = selected.rim.windows(2).map(|w| (w[0], w[1]));
                let last = (selected.closed && selected.rim.len() > 2)
                    .then(|| (selected.rim[selected.rim.len() - 1], selected.rim[0]));
                for (a, b) in steps.chain(last) {
                    if let Some(found) = edge(a, b) {
                        painted.insert(found, (RIM, 2));
                    }
                }

                if selected.locked {
                    out.locked.extend(covered(shape, piece, selected));
                }
            }
        }

        if let Some((_, _, marks)) = found {
            for &(a, b, colour) in &marks.edges {
                if let Some(found) = edge(a, b) {
                    painted.insert(found, (colour, 2));
                }
            }

            out.marks.push((index, marks.clone()));
        }

        if let Some(line) = line {
            for found in shape.edges(piece.faces.clone()) {
                let (colour, width) = painted.remove(&found).unwrap_or((line, 1));
                out.edges.push((found, colour, width));
            }
        }

        // Marked edges show also without the lines, and those that are no edge of a face.
        let mut rest: Vec<_> = painted.into_iter().collect();
        rest.sort_by_key(|entry| entry.0);
        out.edges.extend(
            rest.into_iter()
                .map(|(found, (colour, width))| (found, colour, width)),
        );
    }

    let Some(ids) = &asked.ids else {
        return Ok(out);
    };
    let name = numbered.expect("a part was found for numbers");
    // In an earlier state a part or point to be labelled may not be there yet.
    let now = std::ptr::eq(model, &taken.model);
    let Some(piece) = piece(shape, name) else {
        return match now {
            true => Err(format!("the part '{name}' is not shown").into()),
            false => Ok(out),
        };
    };
    out.labels = match (ids, region) {
        (Ids::All | Ids::Region, Some(region)) => covered(shape, piece, region),
        (Ids::All, None) => piece.points.clone().collect(),
        (Ids::Rim, Some(region)) => {
            if region.rim.is_empty() {
                return Err("--ids rim needs a selection with a rim".to_string().into());
            }

            let by_number = shape.points_by_number(piece);
            region
                .rim
                .iter()
                .filter_map(|n| by_number.get(n).copied())
                .collect()
        }
        (Ids::Named(numbers), _) if now => places_of(shape, piece, numbers)?,
        (Ids::Named(numbers), _) => {
            let by_number = shape.points_by_number(piece);
            numbers
                .iter()
                .filter_map(|n| by_number.get(n).copied())
                .collect()
        }
        (Ids::Region | Ids::Rim, None) => unreachable!("refused when the options were read"),
    };

    Ok(out)
}

// ----------------------------------------------------------------------
/// Draws over one view. Returns how many words found no place.
// ----------------------------------------------------------------------
fn decorate(
    canvas: &mut Canvas,
    camera: &Camera,
    shape: &Shape,
    dressed: &Dressing,
    outline: Option<&[f32]>,
) -> usize {
    let at: Vec<DVec3> = shape.points.iter().map(|&p| camera.project(p)).collect();

    for &([a, b], colour, width) in &dressed.edges {
        canvas.line(at[a as usize], at[b as usize], width, colour, 1.0);
    }

    for &v in &dressed.locked {
        canvas.dot(at[v], 5, LOCK, 4.0);
    }

    for (index, marks) in &dressed.marks {
        let by_number = shape.points_by_number(&shape.pieces[*index]);
        for &(number, colour) in &marks.dots {
            if let Some(&v) = by_number.get(&number) {
                canvas.dot(at[v], 9, colour, 6.0);
            }
        }
    }

    if let Some(near) = outline {
        canvas.outline(near, 0.03 * camera.size);
    }

    let mut words = Vec::new();
    for (index, marks) in &dressed.marks {
        let place = shape.pieces[*index].place;
        let project = |p: DVec3| camera.project(place.transform_point3(p));
        for (run, colour) in &marks.lines {
            for pair in run.windows(2) {
                canvas.line(project(pair[0]), project(pair[1]), 2, *colour, 2.0);
            }
        }

        for &(speck, colour) in &marks.specks {
            canvas.dot(project(speck), 3, colour, 3.0);
        }

        words.extend(marks.places.iter().map(|(p, text, colour)| Word {
            text: text.clone(),
            at: project(*p),
            colour: *colour,
        }));
    }

    words.extend(dressed.labels.iter().map(|&v| Word {
        text: shape.point_ids[v].to_string(),
        at: at[v],
        colour: POINT,
    }));
    words.retain(|word| canvas.seen(word.at, 3.0));

    // No more words can find a place than the picture has room for; the rest only get their dot.
    let room = (canvas.res as usize).pow(2) / 200;
    let mut crowded = 0;
    for word in words.iter_mut().skip(room) {
        word.text.clear();
        crowded += 1;
    }

    canvas.write(&words) + crowded
}

// --------------------------------------------------------------------------------
/// The face colours for solid shading: those of the selections a face is in,
/// as a saved .blend has them. The reference, which has no model, has none.
// --------------------------------------------------------------------------------
fn tints(shape: &Shape, model: Option<&Model>, regions: &Selections) -> Vec<[f32; 3]> {
    let colour = |c: Colour| c.map(|x| f32::from(x) / 255.0);
    let mut out = vec![colour(BARE); shape.ends.len()];
    let Some(model) = model else {
        return out;
    };

    let tinted = select::tints(model, regions);
    for piece in &shape.pieces {
        let part = model.part_named(&piece.name);
        let Some(faces) = part.and_then(|part| tinted.get(&part.id())) else {
            continue;
        };
        for face in piece.faces.clone() {
            if let Some(&tint) = faces.get(&shape.face_ids[face]) {
                out[face] = colour(tint);
            }
        }
    }

    out
}

// ------------------------------------------------------------
/// How near the surfaces of a shape are in each view.
// ------------------------------------------------------------
fn nearness(
    gpu: &std::sync::Arc<modelique_gpu::Gpu>,
    shape: &Shape,
    surfaces: &[Surface],
    pictures: &[Arc<Texture>],
    light: Light,
    cameras: &[Camera],
) -> Result<Vec<Vec<f32>>, Failure> {
    let failed = |e: modelique_gpu::Error| Failure::Tool(e.to_string());
    let mut stage =
        Stage::new(gpu.clone(), shape, surfaces, pictures, &[], light, [0; 3]).map_err(failed)?;

    cameras
        .iter()
        .map(|camera| {
            Ok(stage
                .draw(camera, Shading::Solid, true)
                .map_err(failed)?
                .near)
        })
        .collect()
}

// endregion: Drawing on top

// ================================================================================
/// The handle of a command while it may still fail: what it has written to
/// the card is sent on when this is dropped, so that it can be freed.
// ================================================================================
struct Unsettled(Option<Arc<Gpu>>);

impl Drop for Unsettled {
    fn drop(&mut self) {
        if let Some(gpu) = self.0.take() {
            // The command has failed already with what it tells, and a card that is gone holds nothing.
            let _ = gpu.settle();
        }
    }
}

// ============================================================
/// One side on the card, drawn by one way or the other.
// ============================================================
enum Drawer {
    Raster(Box<Stage>),
    Rays(Box<Traced>),
}

impl Drawer {
    fn draw(
        &mut self,
        camera: &Camera,
        shading: Shading,
        near: bool,
    ) -> Result<Drawn, modelique_gpu::Error> {
        match self {
            Drawer::Raster(stage) => stage.draw(camera, shading, near),
            // Rays find how near everything is on the way.
            Drawer::Rays(traced) => traced.draw(camera),
        }
    }
}

// ------------------------------------------------------------
/// What a thread gave back; a panic in it goes on here.
// ------------------------------------------------------------
fn joined<T>(done: thread::Result<T>) -> Result<T, Failure> {
    Ok(done.unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
}

// --------------------------------------------------------------------------------
/// Refuses an --out that is not a picture, or that would write over a file
/// the work folder was made from or over one of its own that is none of its
/// pictures.
// --------------------------------------------------------------------------------
fn may_write(out: &Path, folder: &Folder, model: &Model) -> Result<(), Failure> {
    let png = out
        .extension()
        .is_some_and(|ending| ending.eq_ignore_ascii_case("png"));
    if !png {
        return Err(format!(
            "--out writes a PNG, so its name ends in .png: {}",
            out.display()
        )
        .into());
    }

    let real = real_path(out);
    let brought = model
        .sources
        .iter()
        .any(|source| fs::canonicalize(&source.from).is_ok_and(|from| from == real));
    if brought {
        return Err(format!(
            "{} was brought into the folder and is never written over; choose another name",
            out.display()
        )
        .into());
    }

    if let Ok(inside) = real.strip_prefix(real_path(folder.root())) {
        let names: Vec<String> = inside
            .iter()
            .map(|name| name.to_string_lossy().to_lowercase())
            .collect();
        let own = match names.first().map(String::as_str) {
            Some("import") => true,
            Some("work") => names.len() < 3 || names[1] != "views",
            _ => false,
        };
        if own {
            return Err(format!(
                "{} is where the work folder keeps its own files; choose a place under work/views or outside them",
                out.display()
            )
            .into());
        }
    }

    Ok(())
}

// --------------------------------------------------------------------------------
/// A path as the disk has it, links followed, as far as it is there; the rest
/// as it was written.
// --------------------------------------------------------------------------------
fn real_path(path: &Path) -> PathBuf {
    path.ancestors()
        .find_map(|there| {
            let real = fs::canonicalize(there).ok()?;
            Some(real.join(path.strip_prefix(there).ok()?))
        })
        .unwrap_or_else(|| path.to_path_buf())
}

// ------------------------------------------------------------
/// Writes a file whole or not at all.
// ------------------------------------------------------------
fn save(path: &Path, bytes: &[u8]) -> Result<(), Failure> {
    let told = |e: std::io::Error| Failure::Tool(format!("{}: {e}", path.display()));
    let folder = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(folder).map_err(told)?;
    // Commands writing to one path at once, in this process or others, must not share the unfinished file.
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let mut unfinished = path.as_os_str().to_owned();
    unfinished.push(format!(".{}-{count}.tmp", std::process::id()));
    let unfinished = PathBuf::from(unfinished);

    fs::write(&unfinished, bytes).map_err(told)?;
    fs::rename(&unfinished, path).map_err(|e| {
        // The half-written file is of no use; that it may stay is said by the error itself.
        drop(fs::remove_file(&unfinished));
        told(e)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skip;

    // ----------------------------------------------------------------------
    /// With the feature off, asking for rays gives a notice and no
    /// rays.
    // ----------------------------------------------------------------------
    #[test]
    fn rays_without_the_feature_are_said_to_be_missing() {
        let wanted = Wanted {
            ray_tracing: false,
            ..Default::default()
        };
        let gpu = match open(Purpose::Drawing, wanted) {
            Ok(gpu) => gpu,
            Err(error) => return skip::missing(&error),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut context = Context::new(PathBuf::new(), BTreeMap::new(), &mut out, &mut err);

        assert!(!traces(&gpu, 0, &mut context));

        let said = String::from_utf8(err).expect("text");
        assert!(said.contains("without ray tracing"), "{said}");
    }
}
