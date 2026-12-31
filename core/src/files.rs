/* BLOCK_HEADER_BEGIN =======================================================================
File    : files.rs
Updated : 2026-12-31

# Description
The commands that take files in and give files out: open, import, save and export.

# Notes and constraints
A file that was brought in is never written over. `save` builds on the copy kept in import/. A part
that was begun with `mesh new` is added to the file; an imported one is not. A new
file is written under another name first, read back and compared, and only then takes its name.
`open` takes the points of the vertex group `pin` as a locked selection. A mirror modifier is not
read, so a file that holds one half comes in as that half. `save` writes the faces of the
selections into a .blend as the color attribute `modelique_regions`; it is not read back.
========================================================================= BLOCK_HEADER_END */

use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf, absolute};

use serde_json::{Value, json};

use crate::carry::Origin;
use crate::command::{Args, Command, Opt, Touches};
use crate::folder::Folder;
use crate::formats::blend::{self, Blend, Blender};
use crate::formats::glb::Glb;
use crate::formats::obj::{self, Obj};
use crate::formats::{
    Degree, Format, Kept, Names, Options, Reading, arrays, compare, degree, filled, filled_model,
    glb_write, ply,
};
use crate::mesh::Mesh;
use crate::model::{Model, Source, Up};
use crate::paths::{SELECT, SOURCE};
use crate::reference::Reference;
use crate::run::{Context, Failure, Reply, work_folder};
use crate::select::{self, Selection, Selections};
use crate::stood::put_back;
use crate::symmetry;
use crate::workspace::{self, Workspace};

// ------------------------------------------------------------
/// The vertex group whose points `open` locks.
// ------------------------------------------------------------
const PIN: &str = "pin";

// ------------------------------------------------------------
/// `--into`, as `open` takes it.
// ------------------------------------------------------------
pub const INTO: Opt = Opt {
    name: "--into",
    value: "<folder>",
    default: "",
    about: "the work folder; else one named after the file",
};

// ------------------------------------------------------------
/// `--scale`, as `open` takes it.
// ------------------------------------------------------------
pub const SCALE: Opt = Opt {
    name: "--scale",
    value: "<n>",
    default: "1",
    about: "what one unit of the file is in metres",
};

// ------------------------------------------------------------
/// `--up`, as `open` takes it.
// ------------------------------------------------------------
pub const UP: Opt = Opt {
    name: "--up",
    value: "y|z",
    default: "",
    about: "which way is up in an .obj, .ply or .npz",
};
const OUT: Opt = Opt {
    name: "--out",
    value: "<file>",
    default: "",
    about: "the file to write",
};
const OVERWRITE: Opt = Opt {
    name: "--overwrite",
    value: "",
    default: "",
    about: "write over a file that is there",
};
const SEEN: Opt = Opt {
    name: "--state",
    value: "<number>",
    default: "",
    about: "the state that was seen, when a work folder that exists is added to",
};

// ------------------------------------------------------------
/// Open a file as the thing to be changed.
// ------------------------------------------------------------
pub const OPEN: Command = Command {
    name: "open",
    about: "open a file in a new work folder, to change it and save it back",
    words: &["<file>"],
    options: &[INTO, SCALE, UP],
    touches: Touches::Nothing,
    run: open,
};

// ------------------------------------------------------------
/// Bring a file in as material.
// ------------------------------------------------------------
pub const IMPORT: Command = Command {
    name: "import",
    about: "bring a model in as material, into a work folder or a new one",
    words: &["<file>"],
    options: &[INTO, SCALE, UP, SEEN],
    touches: Touches::Reads,
    run: import,
};

// ------------------------------------------------------------
/// Write the file that was opened, with the changes.
// ------------------------------------------------------------
pub const SAVE: Command = Command {
    name: "save",
    about: "write the opened file with the changes, as a new file of the same kind",
    words: &[],
    options: &[OUT, OVERWRITE],
    touches: Touches::Reads,
    run: save,
};

// ------------------------------------------------------------
/// Write what the folder holds as a new file.
// ------------------------------------------------------------
pub const EXPORT: Command = Command {
    name: "export",
    about: "write what the folder holds as a new .glb, .obj or .blend",
    words: &[],
    options: &[OUT, OVERWRITE],
    touches: Touches::Reads,
    run: export,
};

// ============================================================
/// What a format needs for writing a file that it read.
// ============================================================
enum Map {
    Blend(Blend),
    Glb(Box<Glb>),
    Obj(Obj),
    Other,
}

// region: reading

// --------------------------------------------------------------------------------
/// The name of a file that another one names beside itself, without the ./ it
/// may begin with. None where the name leads elsewhere.
// --------------------------------------------------------------------------------
fn beside_name(named: &str) -> Option<&str> {
    let mut parts = Path::new(named)
        .components()
        .skip_while(|part| *part == Component::CurDir);
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(name)), None) => name.to_str(),
        _ => None,
    }
}

// --------------------------------------------------------------------------------
/// Read a file. `name` is what a part is called in a format that has no names.
/// `blender` is the command's one Blender, for a .blend.
// --------------------------------------------------------------------------------
fn read(
    context: &Context,
    blender: &mut Option<Blender>,
    format: Format,
    path: &Path,
    name: &str,
    options: Options,
) -> Result<(Map, Reading), String> {
    let at = |why: String| format!("{}: {why}", path.display());
    let bytes = || fs::read(path).map_err(|e| at(e.to_string()));
    let read = match format {
        Format::Blend => {
            let blender = Blender::of(blender, context)?;
            let (map, reading) = blend::read(blender, path, options.scale).map_err(at)?;
            (Map::Blend(map), reading)
        }
        Format::Glb => {
            let (map, reading) = Glb::read(&bytes()?, options, None).map_err(at)?;
            (Map::Glb(Box::new(map)), reading)
        }
        Format::Gltf => {
            let beside = |file: &str| {
                let Some(file) = beside_name(file) else {
                    return Err(format!("{}: its data is not beside it", path.display()));
                };
                let file = path.with_file_name(file);
                fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))
            };
            let (map, reading) = Glb::read(&bytes()?, options, Some(&beside)).map_err(at)?;
            (Map::Glb(Box::new(map)), reading)
        }
        Format::Obj => {
            let (map, reading) = Obj::read(&bytes()?, options).map_err(at)?;
            (Map::Obj(map), reading)
        }
        Format::Ply => (Map::Other, ply::read(&bytes()?, name, options).map_err(at)?),
        Format::Npz => (
            Map::Other,
            arrays::read(&bytes()?, name, options).map_err(at)?,
        ),
    };
    Ok(read)
}

fn options(args: &Args) -> Result<Options, String> {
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
    Ok(Options { scale, up })
}

// ================================================================================
/// A file that is brought in: where it is, what it holds, and the files to
/// keep a copy of.
// ================================================================================
struct Incoming {
    path: PathBuf,
    name: String,
    stem: String,
    reading: Reading,
    copies: Vec<(String, Vec<u8>)>,
}

fn incoming(
    args: &Args,
    context: &Context,
    blender: &mut Option<Blender>,
    opening: bool,
) -> Result<Incoming, String> {
    let given = context.path(args.need("<file>")?)?;
    let path = absolute(&given).map_err(|e| format!("{}: {e}", given.display()))?;
    let format = Format::of(&path)?;
    if opening && matches!(format, Format::Gltf | Format::Ply) {
        return Err(format!(
            "{}: a .gltf or .ply is only read; import it, and export what you make of it",
            path.display()
        ));
    }

    let text = |part: Option<&std::ffi::OsStr>| {
        part.and_then(|part| part.to_str())
            .map(String::from)
            .ok_or_else(|| format!("{}: its name is not readable as text", path.display()))
    };
    let (name, stem) = (text(path.file_name())?, text(path.file_stem())?);
    let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let (map, mut reading) = read(context, blender, format, &path, &stem, options(args)?)?;

    let mut copies = vec![(name.clone(), bytes)];
    // The files that the file names and that the copy of it needs beside it.
    let (named, kind) = match &map {
        Map::Obj(obj) => (obj.libraries.clone(), "material"),
        Map::Glb(gltf) if format == Format::Gltf => (gltf.data_files(), "data"),
        _ => (Vec::new(), ""),
    };
    for named in named {
        let found = beside_name(&named)
            .and_then(|file| Some((file, fs::read(path.with_file_name(file)).ok()?)));
        match found {
            // A file that is named twice, once with ./, is kept once.
            Some((file, _)) if copies.iter().any(|(name, _)| name == file) => {
                // NONE
            }
            Some((file, bytes)) => copies.push((file.to_string(), bytes)),
            None => reading.notes.push(format!(
                "the {kind} file {named} is not beside it and is not kept"
            )),
        }
    }

    Ok(Incoming {
        path,
        name,
        stem,
        reading,
        copies,
    })
}

// endregion: reading

// region: open and import

fn open(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let opened = open_as(args, context, &mut None, 1, &mut |_| Ok(()))?;
    Ok(opened.0)
}

// --------------------------------------------------------------------------------
/// `open`, for a command that does more with the folder that it makes.
///
/// `blender` is the command's one Blender, `accept` may refuse the model
/// before a folder is made for it, and `state` is the number that the
/// folder has when the command ends. Returns the answer and the folder.
// --------------------------------------------------------------------------------
pub fn open_as(
    args: &Args,
    context: &mut Context,
    blender: &mut Option<Blender>,
    state: u64,
    accept: &mut dyn FnMut(&Model) -> Result<(), String>,
) -> Result<(Reply, PathBuf), Failure> {
    let found = incoming(args, context, blender, true)?;
    let mut model = found.reading.model.clone();
    let pins = pinned(&model);
    // Only the mesh comes into the folder; the rest stays in the file and is moved over when it is saved.
    for part in &mut model.parts {
        part.mesh = mesh_alone(&part.mesh);
        part.origin = Some(Origin::identity(&part.mesh));
    }
    model.sources = vec![Source {
        file: format!("import/{}", found.name),
        from: found.path.display().to_string(),
        scale: args.number("--scale")?,
        opened: true,
    }];
    accept(&model)?;
    create(args, context, &found, &model, &pins, state)
}

// --------------------------------------------------------------------------------
/// The points that the vertex group `pin` holds, as locked selections: one
/// named pin, or one for each part where several have such points.
// --------------------------------------------------------------------------------
fn pinned(model: &Model) -> Selections {
    let found: Vec<(&str, Vec<u32>)> = model
        .parts
        .iter()
        .filter_map(|part| {
            let weights = part.mesh.weights.as_ref()?;
            let group = weights.groups.iter().position(|group| group == PIN)?;
            let group = i32::try_from(group).ok()?;
            let points: Vec<u32> = part
                .mesh
                .point_id
                .iter()
                .enumerate()
                .filter(|&(at, _)| {
                    weights.joints[at * weights.width..][..weights.width].contains(&group)
                })
                .map(|(_, &number)| number)
                .collect();
            (!points.is_empty()).then_some((part.name.as_str(), points))
        })
        .collect();

    let several = found.len() > 1;
    found
        .into_iter()
        .map(|(part, points)| {
            let name = match several {
                true => format!("{PIN}.{part}"),
                false => PIN.to_string(),
            };
            let selection = Selection {
                part: part.into(),
                points,
                locked: true,
                ..Selection::default()
            };
            (name, selection)
        })
        .collect()
}

fn mesh_alone(mesh: &Mesh) -> Mesh {
    let mut out = mesh.clone();
    out.uvs.clear();
    out.normal = None;
    out.attributes.retain(|attribute| attribute.name == "seam");
    out.weights = None;
    out.shapes.clear();
    out
}

fn import(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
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
    // --work names a folder that is there; only --into makes one.
    if let (None, None, Some(_)) = (&existing, args.get("--into"), args.get("--work"))
        && let Some(root) = &target
    {
        return Err(format!(
            "{} is not a work folder; to make a new one there, use --into",
            root.display()
        )
        .into());
    }
    let found = incoming(args, context, &mut None, false)?;
    let source = |file: String| Source {
        file,
        from: found.path.display().to_string(),
        scale: args.number("--scale").unwrap_or(1.0),
        opened: false,
    };

    let Some(folder) = existing else {
        let mut model = found.reading.model.clone();
        model.sources = vec![source(format!("import/{}", found.name))];
        let made = create(args, context, &found, &model, &Selections::new(), 1)?;
        return Ok(made.0);
    };
    let seen = args.state().map_err(|_| {
        format!(
            "{} is a work folder, so import changes it: add --state <number>, the number that the last answer \
             about it showed",
            folder.root().display()
        )
    })?;
    let mut edit = folder.edit(seen, &mut |line| context.notice(line))?;
    let mut model = edit.model()?;

    // What is already kept stays as it is: where a name is taken, the new files go into a folder of their own.
    let kept = edit.list("import")?;
    let taken = |beside: &str| {
        found.copies.iter().any(|(name, _)| {
            let path = format!("{beside}{name}");
            kept.iter()
                .any(|kept| kept.to_lowercase() == path.to_lowercase())
        })
    };
    let mut beside = "import/".to_string();
    for number in 2.. {
        if !taken(&beside) {
            break;
        }
        beside = format!("import/{number}/");
    }
    for (name, bytes) in &found.copies {
        edit.write(&format!("{beside}{name}"), bytes.clone())?;
    }
    model
        .sources
        .push(source(format!("{beside}{}", found.name)));

    let mut added = Vec::new();
    let mut names = Names::of(&model);
    for part in &found.reading.model.parts {
        let name = names.free(&part.name);
        let id = model.add_part(&name, part.mesh.clone());
        added.push((part.id(), id));
        let parent = part
            .parent
            .and_then(|old| added.iter().find(|pair| pair.0 == old))
            .map(|pair| pair.1);
        if let Some(new) = model.part_mut(id) {
            new.materials = part.materials.clone();
            new.place = part.place;
            new.parent = parent;
        }
    }
    edit.put_model(&model)?;
    for &(_, id) in &added {
        if let Some(part) = model.part(id) {
            edit.put_opened(part)?;
        }
    }
    let done = edit.commit(&args.line(), &mut |line| context.notice(line))?;

    let ids: Vec<u32> = added.iter().map(|pair| pair.1).collect();
    let mut reply = answer(&model, &found.reading.notes, |id| ids.contains(&id));
    reply.set("folder", folder.root().display().to_string());
    reply.state(done.state);
    Ok(reply)
}

fn create(
    args: &Args,
    context: &mut Context,
    found: &Incoming,
    model: &Model,
    locks: &Selections,
    state: u64,
) -> Result<(Reply, PathBuf), Failure> {
    let root = match args.get("--into") {
        Some(given) => context.path(given)?,
        None => context.path(&found.stem)?,
    };
    let copies: Vec<(String, &[u8])> = found
        .copies
        .iter()
        .map(|(name, bytes)| (format!("import/{name}"), bytes.as_slice()))
        .collect();
    let reference = Reference::of(model).bytes()?;
    let selections = select::text(locks);
    let mut copies: Vec<(&str, &[u8])> = copies.iter().map(|(p, b)| (p.as_str(), *b)).collect();
    copies.push((SOURCE, &reference));
    if !locks.is_empty() {
        copies.push((SELECT, selections.as_bytes()));
    }
    Folder::create(&root, model, &copies, &mut |line| context.notice(line))?;

    let mut reply = answer(model, &found.reading.notes, |_| true);
    let locked: Vec<Value> = locks
        .iter()
        .map(|(name, selection)| {
            let (part, points) = (&selection.part, selection.points.len());
            reply.line(format!(
                "selection {name}: {points} points of part {part} are locked, as the vertex group {PIN} holds them"
            ));
            json!({"name": name, "part": part, "points": points})
        })
        .collect();
    reply.set("locked", locked);
    let symmetric: Vec<Value> = model
        .parts
        .iter()
        .filter_map(|part| {
            let axis = symmetry::detect(part)?.name();
            let name = &part.name;
            reply.line(format!(
                "part {name} looks symmetric in {axis}; symmetry is off unless you turn it on: modelique symmetry \
                 {axis} {name} --state {state}"
            ));
            Some(json!({"part": name, "axis": axis}))
        })
        .collect();
    reply.set("symmetric", symmetric);
    reply.line(format!("work folder {}", root.display()));
    reply.set("folder", root.display().to_string());
    reply.state(1);
    Ok((reply, root))
}

// ------------------------------------------------------------
/// The parts that came in and what did not.
// ------------------------------------------------------------
fn answer(model: &Model, notes: &[String], new: impl Fn(u32) -> bool) -> Reply {
    let mut reply = Reply::new();
    let parts = model
        .parts
        .iter()
        .filter(|part| new(part.id()))
        .map(|part| {
            let (points, faces) = (part.mesh.co.len(), part.mesh.faces());
            reply.line(format!(
                "part {}: {points} points, {faces} faces",
                part.name
            ));
            json!({"id": part.id(), "name": part.name, "points": points, "faces": faces})
        });
    let parts: Vec<Value> = parts.collect();
    reply.set("parts", parts);
    for note in notes {
        reply.line(format!("note: {note}"));
    }
    reply.set("notes", notes.to_vec());
    reply
}

// endregion: open and import

// region: save and export

// --------------------------------------------------------------------------------
/// Gives parts of the opened file all that it holds for them and a work folder
/// leaves in it, for a command that makes new elements of them and their values
/// with them. Returns notes on values that did not come along, and what the
/// mirror modifiers of the file do beyond mirroring, by part number and axis.
// --------------------------------------------------------------------------------
pub fn take_values(
    root: &Path,
    context: &mut Context,
    model: &mut Model,
    ids: &[u32],
) -> Result<(Vec<String>, Value), String> {
    // A folder in which nothing was opened holds all of its parts.
    let Some(source) = model.sources.iter().find(|source| source.opened) else {
        return Ok((Vec::new(), Value::Null));
    };

    let copy = root.join(&source.file);
    let format = Format::of(&copy)?;
    let original = fs::read(&copy).map_err(|e| format!("{}: {e}", copy.display()))?;
    let same = fs::read(&source.from).is_ok_and(|beside| beside == original);
    // While the original is the same, Blender opens that one, so that the paths it has beside it still fit.
    let file = match (format, same) {
        (Format::Blend, true) => PathBuf::from(&source.from),
        _ => copy,
    };
    let options = Options {
        scale: source.scale,
        up: Some(model.up),
    };
    let name = file.file_stem().and_then(|s| s.to_str()).unwrap_or("part");
    let (map, then) = read(context, &mut None, format, &file, name, options)?;

    let mut notes = Vec::new();
    for &id in ids {
        let (Some(from), Some(part)) = (then.model.part(id), model.part_mut(id)) else {
            continue;
        };
        let (mesh, lost) = filled(part, &from.mesh)?;
        notes.extend(lost.iter().map(|lost| format!("{}: {lost}", part.name)));
        part.mesh = mesh;
    }
    let settings = match &map {
        Map::Blend(blend) => blend.mirror_settings(),
        _ => None,
    };
    Ok((notes, settings.unwrap_or_default()))
}

fn save(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let folder = work_folder(args, context)?;
    let (state, model, shaping, selections) = folder.read(|view| {
        let rest = (view.shaping()?, view.selections()?);
        Ok((view.state(), view.load_model()?, rest.0, rest.1))
    })?;
    let model = model()?;
    let source = model.sources.iter().find(|source| source.opened).ok_or(
        "nothing in this folder was opened to be saved back; use export to write it as a new file",
    )?;
    let copy = folder.root().join(&source.file);
    let format = Format::of(&copy)?;
    let out = destination(args, context, &folder, &model)?;
    if Format::of(&out)? != format {
        return Err(format!(
            "save writes the kind of file that was opened; --out has to end like {}",
            source.file
        )
        .into());
    }

    let original = fs::read(&copy).map_err(|e| format!("{}: {e}", copy.display()))?;
    let beside = fs::read(&source.from).ok();
    let changed = beside.as_ref().is_none_or(|bytes| *bytes != original);
    if changed {
        context.notice(&format!(
            "note: {} is not as it was when it was opened; saving builds on the copy taken then",
            source.from
        ));
    }
    // While the original is the same, Blender opens that one, so that the paths it has beside it still fit.
    let file = match (format, changed) {
        (Format::Blend, false) => PathBuf::from(&source.from),
        _ => copy.clone(),
    };

    let scale = source.scale;
    let options = Options {
        scale,
        up: Some(model.up),
    };
    let name = file.file_stem().and_then(|s| s.to_str()).unwrap_or("part");
    let mut blender = None;
    let (map, then) = read(context, &mut blender, format, &file, name, options)?;
    let (mut now, mut notes) = filled_model(&model, &then.model)?;
    let back = put_back(&mut now, &shaping)?;
    // What was imported into the folder is not of this file: it is neither written nor looked for there.
    let made = shaping.made();
    let mut added = Vec::new();
    for part in &now.parts {
        let (id, name) = (part.id(), &part.name);
        if then.model.part(id).is_some() {
            continue;
        }

        if !made.contains(&id) {
            notes.push(format!(
                "part {name} is not of the file that was opened and is not written; export writes all parts"
            ));
        } else if part.mesh.faces() == 0 {
            notes.push(format!("part {name} has no faces yet and is not written"));
        } else if !matches!(map, Map::Glb(_) | Map::Obj(_) | Map::Blend(_)) {
            notes.push(format!(
                "part {name} is not written, as this kind of file holds one part; export writes all parts"
            ));
        } else {
            added.push(id);
        }
    }
    now.parts
        .retain(|part| then.model.part(part.id()).is_some() || added.contains(&part.id()));

    let parts: Vec<(String, Degree)> = then
        .model
        .parts
        .iter()
        .filter_map(|old| {
            let new = now.part(old.id())?;
            Some((new.name.clone(), degree(&new.mesh, &old.mesh)))
        })
        .collect();

    let materials = match &map {
        Map::Obj(map) => map.libraries.clone(),
        _ => Vec::new(),
    };
    // Only a .blend has a place for the selections.
    if !selections.is_empty() && !matches!(map, Map::Blend(_)) {
        notes.push(format!(
            "the selections stay in the work folder: {} has no place for them",
            out.extension().and_then(|e| e.to_str()).map_or_else(
                || "this kind of file".to_string(),
                |ending| format!("an .{ending}")
            )
        ));
    }
    let tints = select::tints(&now, &selections);
    let mirrored = shaping.values.get("mirrored").and_then(Value::as_object);
    let mirrored = mirrored.cloned().unwrap_or_default();
    let temporary = temporary(context, &out)?;
    let kept = match map {
        Map::Glb(map) => {
            let (bytes, more) = glb_write::save(*map, &original, &then.model, &now, scale)?;
            notes.extend(more);
            write(&temporary.file, &bytes)?;
            Kept {
                uvs: usize::MAX,
                weights: true,
                shapes: true,
            }
        }
        Map::Obj(map) => {
            let (bytes, more) = map.save(&original, &then.model, &now, scale)?;
            notes.extend(more);
            write(&temporary.file, &bytes)?;
            Kept {
                uvs: 1,
                weights: false,
                shapes: false,
            }
        }
        Map::Blend(map) => {
            let blender = Blender::of(&mut blender, context)?;
            // A copy is opened where the original changed; the paths in it led from beside the original.
            let home = Path::new(&source.from).parent().filter(|_| changed);
            let request = blend::Save {
                file: &file,
                out: &temporary.file,
                then: &then.model,
                now: &now,
                scale,
                home,
                turned: &back.moved,
                mirrored: &mirrored,
                tints: &tints,
            };
            let more = map.save(blender, &request)?;
            notes.extend(more);
            Kept {
                uvs: usize::MAX,
                weights: true,
                shapes: true,
            }
        }
        Map::Other => {
            let (bytes, more) = arrays::write(&now, scale, &original)?;
            notes.extend(more);
            write(&temporary.file, &bytes)?;
            Kept {
                uvs: usize::MAX,
                weights: true,
                shapes: true,
            }
        }
    };
    finish(
        context,
        &mut blender,
        format,
        &temporary.file,
        &out,
        &now,
        options,
        kept,
        args.has("--overwrite"),
    )?;

    if format == Format::Obj {
        notes.extend(libraries(&folder, source, &out, &materials)?);
    }
    let mut reply = Reply::new();
    for (name, degree) in &parts {
        let what = match degree {
            Degree::Same => "unchanged",
            Degree::Points => "points moved",
            Degree::Mesh => "faces changed",
        };
        reply.line(format!("part {name}: {what}"));
    }
    for part in now.parts.iter().filter(|part| added.contains(&part.id())) {
        reply.line(format!("part {}: added as a new object", part.name));
    }
    notes.extend(back.notes);
    for note in &notes {
        reply.line(format!("note: {note}"));
    }
    reply.line(format!("saved {}", out.display()));
    reply.set("out", out.display().to_string());
    reply.set("notes", notes);
    reply.state(state);
    Ok(reply)
}

fn export(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let folder = work_folder(args, context)?;
    let (state, model, shaping) =
        folder.read(|view| Ok((view.state(), view.load_model()?, view.shaping()?)))?;
    let model = model()?;
    let out = destination(args, context, &folder, &model)?;
    let format = Format::of(&out)?;
    if !matches!(format, Format::Glb | Format::Obj | Format::Blend) {
        return Err("export writes a .glb, an .obj or a .blend".into());
    }

    // What was opened has its UVs, weights and shape keys in the file it came from.
    let mut blender = None;
    let (mut full, mut notes) = match model.sources.iter().find(|source| source.opened) {
        Some(source) => {
            let file = folder.root().join(&source.file);
            let options = Options {
                scale: source.scale,
                up: Some(model.up),
            };
            let name = file.file_stem().and_then(|s| s.to_str()).unwrap_or("part");
            let format = Format::of(&file)?;
            let (_, then) = read(context, &mut blender, format, &file, name, options)?;
            let (full, mut notes) = filled_model(&model, &then.model)?;
            // A new file is written, so what only the file that was opened holds is said again.
            notes.extend(then.model.left_out.iter().cloned());
            (full, notes)
        }
        None => (model.clone(), Vec::new()),
    };
    full.sources.clear();
    notes.extend(put_back(&mut full, &shaping)?.notes);
    if full.parts.iter().all(|part| part.mesh.faces() == 0) {
        return Err("there is nothing to export: no part has faces yet".into());
    }

    let temporary = temporary(context, &out)?;
    let kept = match format {
        Format::Glb => {
            let (bytes, more) = glb_write::export(&full)?;
            notes.extend(more);
            write(&temporary.file, &bytes)?;
            Kept {
                uvs: usize::MAX,
                weights: true,
                shapes: true,
            }
        }
        Format::Obj => {
            let came_as_obj = model
                .sources
                .first()
                .is_some_and(|source| Format::of(Path::new(&source.file)) == Ok(Format::Obj));
            let up = if came_as_obj { model.up } else { Up::Y };
            // A line of an .obj cannot hold a name with blanks around it.
            let plain = |name: &str| name.replace(char::is_control, " ").trim().to_string();
            let mut names = Names::default();
            let holds = |name: &str| !name.is_empty() && plain(name) == name;
            for part in full.parts.iter().filter(|part| holds(&part.name)) {
                names.free(&part.name);
            }
            for part in full.parts.iter_mut().filter(|part| !holds(&part.name)) {
                let name = names.free(&plain(&part.name));
                notes.push(format!(
                    "part {} is written as {name}, as an .obj cannot hold its name",
                    part.name
                ));
                part.name = name;
            }
            let (bytes, more) = obj::export(&full, up);
            notes.extend(more);
            write(&temporary.file, &bytes)?;
            full.up = up;
            Kept {
                uvs: 1,
                weights: false,
                shapes: false,
            }
        }
        _ => {
            notes.extend(blend::fit_to_blend(&mut full));
            let more = blend::export(Blender::of(&mut blender, context)?, &temporary.file, &full)?;
            notes.extend(more);
            Kept {
                uvs: usize::MAX,
                weights: true,
                shapes: true,
            }
        }
    };
    let options = Options {
        scale: 1.0,
        up: (format == Format::Obj).then_some(full.up),
    };
    finish(
        context,
        &mut blender,
        format,
        &temporary.file,
        &out,
        &full,
        options,
        kept,
        args.has("--overwrite"),
    )?;

    let mut reply = Reply::new();
    for note in &notes {
        reply.line(format!("note: {note}"));
    }
    reply.line(format!("exported {}", out.display()));
    reply.set("out", out.display().to_string());
    reply.set("notes", notes);
    reply.state(state);
    Ok(reply)
}

// ------------------------------------------------------------
/// Where `--out` leads, when a file may be written there.
// ------------------------------------------------------------
fn destination(
    args: &Args,
    context: &Context,
    folder: &Folder,
    model: &Model,
) -> Result<PathBuf, String> {
    let out = context.path(args.need("--out")?)?;
    let out = absolute(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    // The file is first written beside where it goes, so a missing folder would be told by a name nobody gave.
    if let Some(parent) = out.parent().filter(|parent| !parent.is_dir()) {
        return Err(format!(
            "{}: there is no such folder; make it first",
            parent.display()
        ));
    }

    let Ok(found) = fs::canonicalize(&out) else {
        return Ok(out);
    };

    let same = |other: &Path| fs::canonicalize(other).is_ok_and(|other| other == found);
    let brought = model
        .sources
        .iter()
        .any(|source| same(Path::new(&source.from)));
    let kept = fs::canonicalize(folder.root().join("import"))
        .is_ok_and(|import| found.starts_with(import));
    if brought || kept {
        return Err(format!(
            "{} was brought into the folder and is never written over; choose another name",
            out.display()
        ));
    }
    match args.has("--overwrite") {
        true => Ok(out),
        false => Err(taken(&out)),
    }
}

fn taken(out: &Path) -> String {
    format!(
        "{} exists; add --overwrite or choose another name",
        out.display()
    )
}

// ================================================================================
/// A file that is written before it takes its name. What still has this name
/// when the command ends is removed, or by a later run where this one was
/// stopped.
// ================================================================================
struct Temporary {
    file: PathBuf,

    // ----------------------------------------------------------------------
    /// Holds the note of the file, which goes after the file has.
    // ----------------------------------------------------------------------
    _noted: Workspace,
}

impl Drop for Temporary {
    fn drop(&mut self) {
        // Nothing is here after a rename; after a link this is the file's other name.
        let _ = fs::remove_file(&self.file);
    }
}

// --------------------------------------------------------------------------------
/// A name beside the destination, with the same ending, that no other write
/// has.
// --------------------------------------------------------------------------------
fn temporary(context: &Context, out: &Path) -> Result<Temporary, String> {
    let stem = out.file_stem().and_then(|s| s.to_str()).unwrap_or("out");
    let ending = out.extension().and_then(|s| s.to_str()).unwrap_or_default();
    let file = out.with_file_name(format!("{stem}.{}.new.{ending}", workspace::unique()));
    let noted = Workspace::new(context)?;
    noted.beside(&file)?;
    Ok(Temporary {
        file,
        _noted: noted,
    })
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

// --------------------------------------------------------------------------------
/// Read the written file back, compare it with what it was to hold, and give
/// it its name.
// --------------------------------------------------------------------------------
#[expect(clippy::too_many_arguments)]
fn finish(
    context: &Context,
    blender: &mut Option<Blender>,
    format: Format,
    temporary: &Path,
    out: &Path,
    want: &Model,
    options: Options,
    kept: Kept,
    overwrite: bool,
) -> Result<(), Failure> {
    let name = want.parts.first().map_or("part", |part| &part.name);
    let checked = read(context, blender, format, temporary, name, options)
        .and_then(|(_, got)| compare(want, &got.model, kept));
    if let Err(e) = checked {
        return Err(Failure::Tool(format!(
            "the written file does not hold what it was to; nothing was saved ({e})"
        )));
    }

    take_name(temporary, out, overwrite)
}

// --------------------------------------------------------------------------------
/// Give a written file its name. Without --overwrite a name that was taken
/// after it was looked at is refused, and what has it stays.
// --------------------------------------------------------------------------------
fn take_name(temporary: &Path, out: &Path, overwrite: bool) -> Result<(), Failure> {
    let failed = |e: std::io::Error| match e.kind() {
        ErrorKind::AlreadyExists => Failure::Request(taken(out)),
        _ => Failure::Tool(format!("{}: {e}", out.display())),
    };
    if overwrite {
        return fs::rename(temporary, out).map_err(failed);
    }

    // std has no rename that refuses a taken name, but a second name for a file is refused one.
    match fs::hard_link(temporary, out) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Err(failed(e)),
        // Where there are no hard links, an empty file claims the name and is then replaced.
        Err(_) => File::create_new(out)
            .and_then(|claim| {
                drop(claim);
                fs::rename(temporary, out).inspect_err(|_| drop(fs::remove_file(out)))
            })
            .map_err(failed),
    }
}

// --------------------------------------------------------------------------------
/// The material files of an .obj go with it where they are not there. Their
/// textures are not copied. Returns what the saved file will not find.
// --------------------------------------------------------------------------------
fn libraries(
    folder: &Folder,
    source: &Source,
    out: &Path,
    materials: &[String],
) -> Result<Vec<String>, String> {
    let copy = folder.root().join(&source.file);
    let mut notes = Vec::new();
    for name in materials {
        // Only a file that stood beside the original has a copy here.
        let beside = beside_name(name);
        let to = out.with_file_name(beside.unwrap_or(name));
        let kept = beside.and_then(|file| fs::read(copy.with_file_name(file)).ok());
        let library = match (fs::read(&to), kept) {
            (Ok(there), Some(bytes)) if there != bytes => {
                notes.push(format!(
                    "{} there is another one and was left as it is",
                    to.display()
                ));
                continue;
            }
            (Ok(there), _) => there,
            (Err(_), Some(bytes)) => {
                write(&to, &bytes)?;
                bytes
            }
            (Err(_), None) => {
                notes.push(format!(
                    "the material file {name} is not written and will not be found beside the saved file"
                ));
                continue;
            }
        };

        // A texture is named from where its material file is.
        let lost: Vec<String> = obj::textures(&library)
            .into_iter()
            .filter(|texture| !to.with_file_name(texture).is_file())
            .collect();
        if !lost.is_empty() {
            notes.push(format!(
                "textures are not copied; those of {name} that will not be found beside the saved file: {}",
                lost.join(", ")
            ));
        }
    }

    Ok(notes)
}

// endregion: save and export
