/* BLOCK_HEADER_BEGIN =======================================================================
File    : source.rs
Updated : 2026-12-31

# Description
`mesh source`, `new` and `front`: the model that points are kept on, a new empty part to make on it,
and the side that is the front.

# Notes and constraints
A source read from a file does not become a part; parts named as the source are not worked on. Its
faces are stored wound as they are seen in the world. Places that were named on an earlier source are
dropped with it. A folder that `mesh new` makes starts with the empty part, and setting its source is
its first step.
========================================================================= BLOCK_HEADER_END */

use std::fs;
use std::path::{Component, Path};

use serde_json::{Value, json};

use modelique_core::camera::Front;
use modelique_core::command::{Args, Command, Opt, Touches};
use modelique_core::files;
use modelique_core::folder::{Edit, Folder};
use modelique_core::formats::glb::Glb;
use modelique_core::formats::obj::Obj;
use modelique_core::formats::{Format, Options, arrays, blend, in_world, ply};
use modelique_core::mesh::Mesh;
use modelique_core::model::{Model, Part, Up};
use modelique_core::reference::Reference;
use modelique_core::run::{Context, Failure, Reply, work_folder};

use crate::boxes::span;
use crate::edit::usable;
use crate::surface::{pieces, source_triangles};
use crate::vec3::*;
use crate::working::{SOURCE_OBJECTS, SOURCE_PARTS, inside_out};

const UP: Opt = Opt {
    name: "--up",
    value: "y|z",
    default: "",
    about: "which way is up in an .obj, .ply or .npz",
};
const SCALE: Opt = Opt {
    name: "--scale",
    value: "<n>",
    default: "1",
    about: "what one unit of the file is in metres",
};

// ------------------------------------------------------------
/// `mesh source`.
// ------------------------------------------------------------
pub(crate) const SOURCE: Command = Command {
    name: "source",
    about: "set the model that points are kept on\n\
            A file, objects in a file as <file>:<name,...>, or parts of the model. A file does not become a part; \
            parts named here are only the source from then on and are not worked on.",
    words: &["<file|part,...>"],
    options: &[UP, SCALE],
    touches: Touches::Changes,
    run: source,
};

// ------------------------------------------------------------
/// `mesh new`.
// ------------------------------------------------------------
pub(crate) const NEW: Command = Command {
    name: "new",
    about: "begin an empty part on a source, to make its faces\n\
            Without a work folder one is made, named after the part or by --into. With one, --state says which \
            state was seen.",
    words: &["<name>"],
    options: &[
        Opt {
            name: "--source",
            value: "<file|part>",
            default: "",
            about: "the model that the part is made on, as for mesh source",
        },
        UP,
        SCALE,
        Opt {
            name: "--into",
            value: "<folder>",
            default: "",
            about: "the work folder; else the one here, or one named after the part",
        },
        Opt {
            name: "--state",
            value: "<number>",
            default: "",
            about: "the state that was seen, when a work folder that exists is added to",
        },
    ],
    touches: Touches::Reads,
    run: new,
};

// ------------------------------------------------------------
/// `mesh front`.
// ------------------------------------------------------------
pub(crate) const FRONT: Command = Command {
    name: "front",
    about: "say which side is the front; views are counted from there",
    words: &["<-y|+y|-x|+x>"],
    options: &[],
    touches: Touches::Changes,
    run: front,
};

// --------------------------------------------------------------------------------
/// `open` of the whole program: `open`, which may set the source too.
// --------------------------------------------------------------------------------
pub const OPEN: Command = Command {
    name: "open",
    about: "open a file in a new work folder, to change it and save it back\n\
            --source sets the model that points are kept on at the same time, as mesh source does: a file, \
            <file>:<name,...>, or parts of the opened file. --scale and --up are for both files.",
    words: &["<file>"],
    options: &[
        files::INTO,
        files::SCALE,
        files::UP,
        Opt {
            name: "--source",
            value: "<file|part>",
            default: "",
            about: "the model that points are kept on",
        },
    ],
    touches: Touches::Nothing,
    run: open,
};

// region: reading a source

// What is to be the source: a model that was read from a file, or names of parts of the folder.
enum Given {
    File {
        model: Model,
        ids: Vec<u32>,
        notes: Vec<String>,
    },
    Parts(Vec<String>),
}

// A file, objects of a file as `<file>:<names>`, or else names of parts.
fn given(
    args: &Args,
    context: &Context,
    blender: &mut Option<blend::Blender>,
    text: &str,
) -> Result<Given, String> {
    let names = |text: &str| {
        let names = text.split(',').map(str::trim);
        names
            .filter(|name| !name.is_empty())
            .map(String::from)
            .collect::<Vec<_>>()
    };

    let whole = context.path(text)?;
    if Format::of(&whole).is_ok() && whole.is_file() {
        return read(args, context, blender, &whole, None);
    }

    let low = text.to_ascii_lowercase();
    let endings = [".blend:", ".glb:", ".gltf:", ".obj:", ".ply:", ".npz:"];
    let split = endings
        .iter()
        .filter_map(|ending| low.find(ending).map(|at| at + ending.len() - 1))
        .min();
    if let Some(at) = split {
        let path = context.path(&text[..at])?;
        return read(args, context, blender, &path, Some(names(&text[at + 1..])));
    }

    if Format::of(&whole).is_ok() {
        // Such as a file that is not there; a part may still be called so.
        return match whole.exists() {
            false => Ok(Given::Parts(names(text))),
            true => Err(format!("{}: not a file", whole.display())),
        };
    }
    Ok(Given::Parts(names(text)))
}

fn read(
    args: &Args,
    context: &Context,
    blender: &mut Option<blend::Blender>,
    path: &Path,
    wanted: Option<Vec<String>>,
) -> Result<Given, String> {
    let scale: f64 = args.number("--scale")?;
    if !(scale.is_finite() && scale > 0.0) {
        return Err("--scale needs a number above 0".into());
    }
    let up = match args.has("--up") {
        true => Some(match args.one_of("--up", &["y", "z"])? {
            "y" => Up::Y,
            _ => Up::Z,
        }),
        false => None,
    };
    let options = Options { scale, up };

    let at = |why: String| format!("{}: {why}", path.display());
    let bytes = || fs::read(path).map_err(|e| at(e.to_string()));
    let stem = path.file_stem().and_then(|stem| stem.to_str());
    let stem = stem.unwrap_or("source");
    let format = Format::of(path)?;
    let reading = match format {
        Format::Blend => {
            let blender = blend::Blender::of(blender, context)?;
            blend::read(blender, path, scale).map_err(at)?.1
        }
        // A skin is taken in its pose, each point where the file shows it.
        Format::Glb => Glb::read_posed(&bytes()?, options, None).map_err(at)?,
        Format::Gltf => {
            // Only data that lies beside the file is followed.
            let beside = |file: &str| {
                let mut parts = Path::new(file)
                    .components()
                    .skip_while(|part| *part == Component::CurDir);
                let (Some(Component::Normal(name)), None) = (parts.next(), parts.next()) else {
                    return Err(format!("{}: its data is not beside it", path.display()));
                };
                let file = path.with_file_name(name);
                fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))
            };
            Glb::read_posed(&bytes()?, options, Some(&beside)).map_err(at)?
        }
        Format::Obj => Obj::read(&bytes()?, options).map_err(at)?.1,
        Format::Ply => ply::read(&bytes()?, stem, options).map_err(at)?,
        Format::Npz => arrays::read(&bytes()?, stem, options).map_err(at)?,
    };

    let model = reading.model;
    let ids = match wanted {
        None => model.parts.iter().map(Part::id).collect(),
        Some(wanted) => {
            ids_of(&model, &wanted).map_err(|why| format!("{}: {why}", path.display()))?
        }
    };
    Ok(Given::File {
        model,
        ids,
        notes: reading.notes,
    })
}

fn ids_of(model: &Model, names: &[String]) -> Result<Vec<u32>, String> {
    let one = |name: &String| {
        let found = model.part_named(name).map(Part::id);
        found.ok_or_else(|| {
            let known: Vec<&str> = model.parts.iter().map(|part| part.name.as_str()).collect();
            format!("there is no part '{name}'; there are: {}", known.join(", "))
        })
    };
    if names.is_empty() {
        return Err("no part is named".into());
    }
    names.iter().map(one).collect()
}

// The parts with these numbers as a reference, where they are in the world, and where the points of
// each end.
fn reference(model: &Model, ids: &[u32]) -> (Reference, Vec<usize>) {
    let mut out = Reference::default();
    let mut objects = Vec::new();
    for part in model.parts.iter().filter(|part| ids.contains(&part.id())) {
        if part.mesh.faces() == 0 {
            continue;
        }
        let base = out.co.len() as u32;
        let world = part.mesh.co.iter().map(|&p| in_world(model, part, p));
        out.co.extend(world);
        let turned = inside_out(model, part);
        for f in 0..part.mesh.faces() {
            let mut face = part.mesh.face(f).to_vec();
            if turned {
                face.reverse();
            }
            out.corners.extend(face.iter().map(|&v| base + v));
            out.ends.push(out.corners.len() as u32);
        }
        objects.push(out.co.len());
    }
    (out, objects)
}

fn reach(co: &[V3]) -> String {
    let (low, high) = span(&(0..co.len()).collect::<Vec<_>>(), co, 0.0);
    let shown = decimals(distance(low, high));
    let along = |k: usize| {
        format!(
            "{} {:.shown$} to {:.shown$}",
            &"xyz"[k..=k],
            low[k],
            high[k]
        )
    };
    [0, 1, 2].map(along).join(", ")
}

// A source that can be used: its faces, where the points of each object end, the parts that are the
// source, and the pieces that points are kept on.
struct Gathered {
    found: Reference,
    objects: Vec<usize>,
    parts: Vec<u32>,
    notes: Vec<String>,
    main: usize,
    total: usize,
    others: usize,
}

// What was given as a source of `model`, or why it cannot be one. Nothing is written yet.
fn gathered(model: &Model, given: Given, text: &str) -> Result<Gathered, String> {
    let (found, objects, parts, notes) = match given {
        Given::File {
            model: read,
            ids,
            notes,
        } => {
            let (found, objects) = reference(&read, &ids);
            (found, objects, Vec::new(), notes)
        }
        Given::Parts(names) => {
            let ids = ids_of(model, &names).map_err(|why| {
                format!("'{text}' is no file that can be read and no part: {why}")
            })?;
            if model.parts.iter().all(|part| ids.contains(&part.id())) {
                return Err(
                    "that would leave no part to work on; mesh new begins one on a source".into(),
                );
            }
            let (found, objects) = reference(model, &ids);
            (found, objects, ids, Vec::new())
        }
    };
    if found.ends.is_empty() {
        return Err(format!("{text} has no faces"));
    }

    // The largest piece of each object is what points are kept on.
    let (mut start, mut object) = (0, 0);
    let mut own = vec![Vec::new(); objects.len()];
    for &end in &found.ends {
        let face = &found.corners[start..end as usize];
        start = end as usize;
        while face[0] as usize >= objects[object] {
            object += 1;
        }
        own[object].extend(source_triangles(&found.co, face));
    }
    let (mut main, mut total, mut others) = (0, 0, 0);
    let mut flat = true;
    for own in &own {
        let piece = pieces(&found.co, own);
        main += piece.iter().filter(|&&piece| piece == 0).count();
        others += piece.iter().max().copied().unwrap_or(0);
        total += own.len();
        flat &= own.iter().all(|&[a, b, c]| {
            let co = &found.co;
            norm(cross(sub(co[b], co[a]), sub(co[c], co[a]))) == 0.0
        });
    }
    if flat {
        return Err(format!("the faces of {text} have no area"));
    }

    Ok(Gathered {
        found,
        objects,
        parts,
        notes,
        main,
        total,
        others,
    })
}

// Put a source into a folder that is held for a change; `model` is the model of the folder as it will
// be, and `text` what was written for the source. Adds what to say to the answer.
fn put(
    edit: &mut Edit,
    model: &Model,
    gathered: Gathered,
    text: &str,
    reply: &mut Reply,
) -> Result<(), Failure> {
    let Gathered {
        found,
        objects,
        parts,
        notes,
        main,
        total,
        others,
    } = gathered;
    edit.put_reference(&found)?;
    let mut shaping = edit.shaping()?;
    shaping.values.insert(SOURCE_OBJECTS.into(), json!(objects));
    match parts.is_empty() {
        true => drop(shaping.values.shift_remove(SOURCE_PARTS)),
        false => drop(shaping.values.insert(SOURCE_PARTS.into(), json!(parts))),
    }
    // Places on an earlier source are numbers of points that are not there any more.
    let mut dropped = Vec::new();
    for (section, kept) in &mut shaping.values {
        let places = kept.get_mut("places").and_then(Value::as_object_mut);
        if let Some(places) = places
            && let Some(on_source) = places.shift_remove("source")
            && on_source.as_object().is_some_and(|found| !found.is_empty())
        {
            dropped.push(format!("lost: the places of {section} on the source"));
        }
    }
    edit.put_shaping(&shaping)?;

    let of = match objects.len() {
        1 => "its largest piece",
        _ => "the largest piece of each",
    };
    reply.line(format!(
        "source {text}: points are kept on {of}, {main} of {total} triangles"
    ));
    if others > 0 {
        reply.line(format!("  the {others} other pieces are only shown"));
    }
    reply.line(format!("  it reaches: {}", reach(&found.co)));
    let worked: Vec<V3> = model
        .parts
        .iter()
        .filter(|part| !parts.contains(&part.id()))
        .flat_map(|part| {
            let world = part.mesh.co.iter().map(|&p| in_world(model, part, p));
            world.collect::<Vec<_>>()
        })
        .collect();
    if !worked.is_empty() {
        reply.line(format!("  the mesh reaches: {}", reach(&worked)));
    }
    for note in notes
        .iter()
        .map(|note| format!("note: {note}"))
        .chain(dropped)
    {
        reply.line(note);
    }
    reply.set(
        "source",
        json!({"objects": objects.len(), "triangles": total, "kept_on": main, "parts": parts}),
    );
    reply.append("notes", notes);
    Ok(())
}

// endregion: reading a source

// region: commands

// Both files are read with one Blender, and what is wrong with either is said before a folder is made.
fn open(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let Some(text) = args.get("--source") else {
        return (files::OPEN.run)(args, context);
    };
    let mut blender = None;
    let mut waiting = Some(given(args, context, &mut blender, text)?);
    let mut found = None;
    let (mut reply, root) = files::open_as(args, context, &mut blender, 2, &mut |model| {
        let given = waiting.take().ok_or("the source was read twice")?;
        found = Some(gathered(model, given, text)?);
        Ok(())
    })?;
    drop(blender);

    let done = set_opened(args, context, &root, found, text, &mut reply)
        .map_err(|failure| unset(args, &root, text, failure))?;
    reply.state(done);
    Ok(reply)
}

// The source of the folder that `open` just made; returns the state it is at then.
fn set_opened(
    args: &Args,
    context: &mut Context,
    root: &Path,
    found: Option<Gathered>,
    text: &str,
    reply: &mut Reply,
) -> Result<u64, Failure> {
    let folder = Folder::open(root)?;
    let mut edit = folder.edit(1, &mut |line| context.notice(line))?;
    let model = edit.model()?;
    let found = found.ok_or("the source was not read")?;
    put(&mut edit, &model, found, text, reply)?;
    let done = edit.commit(&args.line(), &mut |line| context.notice(line))?;
    Ok(done.state)
}

// What to say when the folder is made and its source could not be set: the folder stays, so say how to go on.
fn unset(args: &Args, root: &Path, text: &str, failure: Failure) -> Failure {
    let given = [files::UP.name, files::SCALE.name]
        .into_iter()
        .filter(|name| args.has(name))
        .filter_map(|name| Some(format!(" {name} {}", args.get(name)?)))
        .collect::<String>();
    let root = root.display();
    let told = |why: String| {
        format!(
            "the source was not set: {why}\nthe work folder {root} was made from the opened file and stays. See its \
             state number with `modelique status --work \"{root}\"`, then set the source with `modelique mesh source \
             \"{text}\"{given} --work \"{root}\" --state <number>`"
        )
    };
    match failure {
        Failure::Request(why) => Failure::Request(told(why)),
        Failure::Tool(why) => Failure::Tool(told(why)),
    }
}

fn source(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let text = args.need("<file|part,...>")?;
    let found = given(args, context, &mut None, text)?;
    let folder = work_folder(args, context)?;
    let mut edit = folder.edit(args.state()?, &mut |line| context.notice(line))?;
    let model = edit.model()?;

    let mut reply = Reply::new();
    let found = gathered(&model, found, text)?;
    put(&mut edit, &model, found, text, &mut reply)?;
    let done = edit.commit(&args.line(), &mut |line| context.notice(line))?;
    reply.state(done.state);
    Ok(reply)
}

fn new(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let name = args.need("<name>")?;
    usable(name)?;
    let text = args.need("--source")?;
    let found = given(args, context, &mut None, text)?;

    let target = match args.get("--into").or(args.get("--work")) {
        Some(given) => Some(context.path(given)?),
        None => Folder::find(context.cwd()),
    };
    // A work folder that cannot be opened is still one: what is wrong with it is said, and no other is made.
    let existing = target
        .as_deref()
        .filter(|root| Folder::find(root).as_deref() == Some(*root))
        .map(Folder::open)
        .transpose()?;
    if let (None, None, Some(_)) = (&existing, args.get("--into"), args.get("--work"))
        && let Some(root) = &target
    {
        return Err(format!(
            "{} is not a work folder; to make a new one there, use --into",
            root.display()
        )
        .into());
    }

    let empty = || Mesh::new(Vec::new(), &[]);
    let (folder, seen, made) = match existing {
        Some(folder) => {
            let seen = args.state().map_err(|_| {
                format!(
                    "{} is a work folder, so mesh new changes it: add --state <number>, the number that the last \
                     answer about it showed",
                    folder.root().display()
                )
            })?;
            (folder, seen, false)
        }
        None => {
            let Given::File { model: read, .. } = &found else {
                return Err(format!(
                    "--source {text} is no file that can be read, and there is no work folder whose parts it could \
                     name"
                )
                .into());
            };
            let mut model = Model::default();
            model.up = read.up;
            model.add_part(name, empty());
            let root = match args.get("--into") {
                Some(given) => context.path(given)?,
                None => context.path(name)?,
            };
            let folder = Folder::create(&root, &model, &[], &mut |line| context.notice(line))?;
            // A new folder holds the empty part from the start.
            (folder, 1, true)
        }
    };

    let mut edit = folder.edit(seen, &mut |line| context.notice(line))?;
    let mut model = edit.model()?;
    if !made {
        if model.part_named(name).is_some() {
            return Err(format!("there is a part '{name}' already").into());
        }
        model.add_part(name, empty());
        edit.put_model(&model)?;
    }

    let mut reply = Reply::new();
    reply.line(format!("began {name} as an empty mesh"));
    let found = gathered(&model, found, text)?;
    put(&mut edit, &model, found, text, &mut reply)?;
    // `save` adds it to the file as a new object.
    if let Some(part) = model.part_named(name) {
        let mut shaping = edit.shaping()?;
        shaping.add_made(part.id());
        edit.put_shaping(&shaping)?;
    }
    let done = edit.commit(&args.line(), &mut |line| context.notice(line))?;
    reply.line(format!("work folder {}", folder.root().display()));
    reply.line(format!(
        "where both halves shall be alike, turn symmetry on: modelique symmetry x {name} --state {}",
        done.state
    ));
    reply.set("part", name);
    reply.set("folder", folder.root().display().to_string());
    reply.state(done.state);
    Ok(reply)
}

fn front(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let word = args.need("<-y|+y|-x|+x>")?;
    let front = Front::parse(word).ok_or_else(|| {
        format!(
            "the front is one of {}, not '{word}'",
            Front::NAMES.join(", ")
        )
    })?;
    let folder = work_folder(args, context)?;
    let mut edit = folder.edit(args.state()?, &mut |line| context.notice(line))?;
    let (model, symmetry) = (edit.model()?, edit.symmetry()?);
    let mut shaping = edit.shaping()?;
    shaping.set_front(front);
    edit.put_shaping(&shaping)?;
    let done = edit.commit(&args.line(), &mut |line| context.notice(line))?;

    let mut reply = Reply::new();
    reply.line(format!("the front is {}", front.name()));
    // A plane across the way that the front looks mirrors the front to the back.
    let ahead = usize::from(!front.name().ends_with('x'));
    for part in &model.parts {
        let Some(plane) = symmetry.plane(part.id()) else {
            continue;
        };
        let mut unit = [0.0; 3];
        unit[plane.axis as usize] = 1.0;
        let way = sub(
            in_world(&model, part, unit),
            in_world(&model, part, [0.0; 3]),
        );
        if way[ahead].abs() > 0.9 * norm(way) {
            reply.line(format!(
                "note: the symmetry of part {} mirrors the front to the back; is that the front?",
                part.name
            ));
        }
    }
    reply.set("front", front.name());
    reply.state(done.state);
    Ok(reply)
}

// endregion: commands
