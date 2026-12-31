/* BLOCK_HEADER_BEGIN =======================================================================
File    : blend.rs
Updated : 2026-12-31

# Description
The way to Blender and back: finding it, running blend.py in it without a window, and turning its
arrays into a model and a model into them.

# Notes and constraints
Blender is needed only for .blend files. A command that needs it starts it once, keeps it while it
runs and ends it with itself, with the current folder and the variables of whoever asked and not
those of this process. Scripts inside an opened file are not run.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, PipeReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};

use serde_json::{Map, Value, json};

use super::{Degree, Reading, degree};
use crate::mesh::{Attribute, Domain, Mesh, Mix, Shape, Uv, Values, Weights};
use crate::model::{Model, Part, Place, Up};
use crate::npz::{self, Array, Data};
use crate::run::Context;
use crate::settings::User;
use crate::workspace::Workspace;

const SCRIPT: &str = include_str!("blend.py");
// What blend.py prints on a line of its own when a reply is written.
const DONE: &str = "modelique: done";

// ------------------------------------------------------------
/// The variable that names the Blender to use.
// ------------------------------------------------------------
const VARIABLE: &str = "MODELIQUE_BLENDER";
const DOMAINS: [(Domain, &str); 4] = [
    (Domain::Point, "POINT"),
    (Domain::Edge, "EDGE"),
    (Domain::Face, "FACE"),
    (Domain::Corner, "CORNER"),
];

// --------------------------------------------------------------------------------
/// The bytes Blender holds of the name of a shape key or vertex group,
/// at most.
// --------------------------------------------------------------------------------
const NAME: usize = 63;

// ----------------------------------------------------------------------
/// How far from 0 Blender lets the value of a shape key be.
// ----------------------------------------------------------------------
const SHAPE_VALUE: f32 = 10.0;

// ================================================================================
/// A .blend that was read: what Blender said about each of its parts.
// ================================================================================
pub struct Blend {
    parts: Vec<Value>,
}

// region: finding

// --------------------------------------------------------------------------------
/// The Blender to run: the one named by the variable or the settings,
/// the one on the PATH, or the newest in the default install folder.
// --------------------------------------------------------------------------------
pub fn find(context: &Context) -> Result<PathBuf, String> {
    let settings = User::load(context)?.blender;
    let settings = Some(settings.as_str()).filter(|path| !path.is_empty());
    for (from, named) in [(VARIABLE, context.var(VARIABLE)), ("the setting", settings)] {
        if let Some(named) = named {
            let path = context.path(named)?;
            return match path.is_file() {
                true => Ok(path),
                false => Err(format!(
                    "{from} names Blender at {}, where there is no file",
                    path.display()
                )),
            };
        }
    }

    let program = format!("blender{}", std::env::consts::EXE_SUFFIX);
    let listed = context.var("PATH").unwrap_or_default();
    if let Some(found) = std::env::split_paths(listed)
        .map(|folder| context.cwd().join(folder).join(&program))
        .find(|file| file.is_file())
    {
        return Ok(found);
    }

    let mut found = Vec::new();
    let installed = context
        .var("ProgramFiles")
        .map(|folder| (Path::new(folder).join("Blender Foundation"), "blender.exe"));
    let applications = (PathBuf::from("/Applications"), "Contents/MacOS/Blender");
    for (place, inside) in installed.into_iter().chain([applications]) {
        for folder in fs::read_dir(place).into_iter().flatten().flatten() {
            let name = folder.file_name().to_string_lossy().into_owned();
            let version: Vec<u32> = name
                .split(|c: char| !c.is_ascii_digit())
                .filter_map(|n| n.parse().ok())
                .collect();
            let file = folder.path().join(inside);
            if name.starts_with("Blender") && file.is_file() {
                found.push((version, file));
            }
        }
    }
    found
        .into_iter()
        .max()
        .map(|newest| newest.1)
        .ok_or_else(|| {
            format!("a .blend needs Blender, which was not found; set {VARIABLE} to the program")
        })
}

// endregion: finding

// region: reading

// ----------------------------------------------------------------------
/// Read the mesh objects of a file, with all that hangs on them.
// ----------------------------------------------------------------------
pub fn read(blender: &mut Blender, file: &Path, scale: f64) -> Result<(Blend, Reading), String> {
    let desk = blender.desk()?;
    let request = json!({"do": "read", "file": file, "scale": scale});
    let reply = blender.ask(&desk, &request)?;
    let specs = reply["parts"].as_array().cloned().unwrap_or_default();

    let mut model = Model {
        up: Up::Z,
        ..Model::default()
    };
    let mut names = super::Names::default();
    for (number, spec) in specs.iter().enumerate() {
        let mesh = match spec["mesh"] == true {
            true => {
                let path = desk.0.join(format!("part_{number}.npz"));
                let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                mesh(spec, npz::read(&bytes)?.into_iter().collect())?
            }
            false => Mesh::default(),
        };
        let name = names.free(spec["name"].as_str().unwrap_or_default());
        let id = model.add_part(&name, mesh);
        let part = model.part_mut(id).ok_or("a part is lost")?;
        part.materials = texts(&spec["materials"]);
        part.place = Place {
            translation: reals(&spec["translation"]).unwrap_or_default(),
            rotation: reals(&spec["rotation"]).unwrap_or([0.0, 0.0, 0.0, 1.0]),
            scale: reals(&spec["scale"]).unwrap_or([1.0; 3]),
        };
        part.parent = spec["parent"].as_u64().map(|parent| parent as u32);
    }
    if model.parts.iter().all(|part| part.mesh.faces() == 0) {
        return Err("it has no mesh objects with faces".into());
    }

    model.left_out = texts(&reply["left_out"]);
    let mut notes = texts(&reply["notes"]);
    notes.extend(model.left_out.iter().cloned());
    let reading = Reading { model, notes };
    Ok((Blend { parts: specs }, reading))
}

// ------------------------------------------------------------
/// The mesh that the arrays of one part make.
// ------------------------------------------------------------
fn mesh(spec: &Value, mut found: BTreeMap<String, Array>) -> Result<Mesh, String> {
    let mut take = |name: &str| {
        found
            .remove(name)
            .ok_or_else(|| format!("Blender gave no array '{name}'"))
    };
    let wrong = |name: &str| format!("Blender gave '{name}' in another form");
    let reals = |array: Array, name: &str| array.to_f32().ok_or_else(|| wrong(name));
    let whole = |array: Array, name: &str| array.to_integers::<u32>().ok_or_else(|| wrong(name));
    let switches = |array: Array, name: &str| array.to_bool().ok_or_else(|| wrong(name));

    let co = take("co")?.to_f64().ok_or_else(|| wrong("co"))?;
    let mut mesh = Mesh {
        co: co.as_chunks::<3>().0.to_vec(),
        corners: whole(take("corners")?, "corners")?,
        ends: whole(take("ends")?, "ends")?,
        edges: whole(take("edges")?, "edges")?.as_chunks::<2>().0.to_vec(),
        slot: take("slot")?
            .to_integers::<u16>()
            .ok_or_else(|| wrong("slot"))?,
        smooth: switches(take("smooth")?, "smooth")?,
        point_id: whole(take("point_id")?, "point_id")?,
        face_id: whole(take("face_id")?, "face_id")?,
        ..Mesh::default()
    };
    let seam = switches(take("seam")?, "seam")?;
    mesh.attributes.push(Attribute {
        name: "seam".into(),
        domain: Domain::Edge,
        mix: Mix::Nearest,
        width: 1,
        values: Values::Bool(seam),
    });
    for (i, name) in texts(&spec["uvs"]).into_iter().enumerate() {
        let key = format!("uv_{i}");
        let at = reals(take(&key)?, &key)?;
        mesh.uvs.push(Uv {
            name,
            at: at.as_chunks::<2>().0.to_vec(),
        });
    }
    let normal = reals(take("normal")?, "normal")?;
    mesh.normal = Some(normal.as_chunks::<3>().0.to_vec());

    for (i, attribute) in spec["attributes"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let key = format!("attr_{i}");
        let array = take(&key)?;
        let kind = attribute["kind"].as_str().unwrap_or_default();
        let (values, mix) = match array.data {
            Data::Bool(values) => (Values::Bool(values), Mix::Nearest),
            Data::U8(values) => (Values::U8(values), Mix::Linear),
            Data::I64(_) => match array.to_integers::<u32>() {
                Some(values) => (Values::U32(values), Mix::Nearest),
                // Whole numbers below zero are kept as reals, which hold them exactly up to millions.
                None => {
                    let whole = array.to_integers::<i64>().ok_or_else(|| wrong(&key))?;
                    (
                        Values::F32(whole.into_iter().map(|x| x as f32).collect()),
                        Mix::Nearest,
                    )
                }
            },
            _ => (Values::F32(reals(array, &key)?), Mix::Linear),
        };
        let domain = DOMAINS
            .iter()
            .find(|domain| attribute["domain"] == domain.1)
            .map_or(Domain::Point, |domain| domain.0);
        mesh.attributes.push(Attribute {
            name: attribute["name"].as_str().unwrap_or_default().into(),
            domain,
            mix: if kind.starts_with("INT") {
                Mix::Nearest
            } else {
                mix
            },
            width: attribute["width"].as_u64().unwrap_or(1) as usize,
            values,
        });
    }

    let groups = texts(&spec["groups"]);
    if !groups.is_empty() {
        let joints = take("joints")?;
        let width = joints.shape.get(1).copied().unwrap_or(1);
        mesh.weights = Some(Weights {
            groups,
            width,
            joints: joints.to_integers::<i32>().ok_or_else(|| wrong("joints"))?,
            weights: reals(take("weights")?, "weights")?,
        });
    }
    for (i, name) in texts(&spec["shapes"]).into_iter().enumerate() {
        let key = format!("shape_{i}");
        let delta = reals(take(&key)?, &key)?;
        let (at, delta) = (0..)
            .zip(delta.as_chunks::<3>().0.iter().copied())
            .filter(|(_, delta)| *delta != [0.0; 3])
            .unzip();
        let value = spec["values"][i].as_f64().unwrap_or_default() as f32;
        mesh.shapes.push(Shape {
            name,
            value,
            at,
            delta,
        });
    }
    mesh.check()?;
    Ok(mesh)
}

// endregion: reading

// region: writing

// ============================================================
/// What `save` writes into the file that a model was read from.
// ============================================================
pub struct Save<'a> {
    // ------------------------------------------------------------
    /// The file that Blender opens.
    // ------------------------------------------------------------
    pub file: &'a Path,

    // ------------------------------------------------------------
    /// Where the new file goes.
    // ------------------------------------------------------------
    pub out: &'a Path,

    // ------------------------------------------------------------
    /// The model as it was read from the file.
    // ------------------------------------------------------------
    pub then: &'a Model,

    // ----------------------------------------------------------------------
    /// The model that the file is to hold. Its parts that were not read from
    /// the file are added as objects of their own.
    // ----------------------------------------------------------------------
    pub now: &'a Model,

    // ------------------------------------------------------------
    /// What one unit of the file is in metres.
    // ------------------------------------------------------------
    pub scale: f64,

    // ------------------------------------------------------------
    /// The folder the file stood in, when `file` is a copy of it.
    // ------------------------------------------------------------
    pub home: Option<&'a Path>,

    // --------------------------------------------------------------------------------
    /// The parts that were turned as a whole. Where their faces are the same,
    /// Blender's own normals would not turn exactly with them.
    // --------------------------------------------------------------------------------
    pub turned: &'a HashSet<u32>,

    // ----------------------------------------------------------------------
    /// The parts that were made whole, each with the axes of its mirrors.
    /// Their mirror modifiers across those are turned off.
    // ----------------------------------------------------------------------
    pub mirrored: &'a Map<String, Value>,

    // ----------------------------------------------------------------------
    /// The color of each face in a selection, by part and face numbers.
    // ----------------------------------------------------------------------
    pub tints: &'a HashMap<u32, BTreeMap<u32, [u8; 3]>>,
}

impl Blend {
    // ----------------------------------------------------------------------
    /// What the mirror modifiers of the file do beyond mirroring, by part
    /// number and axis; None where none does.
    // ----------------------------------------------------------------------
    pub(crate) fn mirror_settings(&self) -> Option<Value> {
        let found: Map<String, Value> = self
            .parts
            .iter()
            .enumerate()
            .filter(|(_, spec)| {
                spec["mirror"]
                    .as_object()
                    .is_some_and(|moves| !moves.is_empty())
            })
            .map(|(number, spec)| (number.to_string(), spec["mirror"].clone()))
            .collect();
        (!found.is_empty()).then(|| Value::Object(found))
    }

    // ----------------------------------------------------------------------
    /// Put the meshes of the model into the file in the place of those that
    /// were read from it, and write it. Returns what of the file could not be
    /// kept.
    // ----------------------------------------------------------------------
    pub fn save(&self, blender: &mut Blender, save: &Save) -> Result<Vec<String>, String> {
        let &Save {
            file,
            out,
            then,
            now,
            scale,
            home,
            turned,
            mirrored,
            tints,
        } = save;
        let desk = blender.desk()?;
        let mut parts = Vec::new();
        for (number, spec) in self.parts.iter().enumerate() {
            let old = then
                .part(number as u32)
                .ok_or("a part of the file is missing")?;
            let new = now.part(number as u32).ok_or_else(|| {
                format!("part {} of the file is no longer in the model", old.name)
            })?;
            let mode = match degree(&new.mesh, &old.mesh) {
                _ if spec["mesh"] != true => "same",
                Degree::Same => "same",
                Degree::Points => "points",
                Degree::Mesh => "mesh",
            };
            let mut request = json!({"name": spec["name"], "mode": mode});
            if mode != "same" {
                let kinds = spec["attributes"].as_array().cloned().unwrap_or_default();
                let custom = spec["custom"] == true;
                desk.put(number, &new.mesh, &mut request, &kinds)?;
                request["custom"] = json!(custom);
            }
            if turned.contains(&(number as u32)) {
                request["turned"] = json!(true);
            }
            if let Some(made) = mirrored.get(&number.to_string()) {
                request["mirrored"] = made.clone();
            }
            request["tints"] = painted(tints.get(&(number as u32)));
            parts.push(request);
        }
        for part in now
            .parts
            .iter()
            .filter(|part| then.part(part.id()).is_none())
        {
            let mut request = json!({
                "name": part.name,
                "mode": "add",
                "translation": part.place.translation,
                "rotation": part.place.rotation,
                "scale": part.place.scale,
                "materials": part.materials,
                "custom": part.mesh.normal.is_some(),
            });
            request["tints"] = painted(tints.get(&part.id()));
            desk.put(parts.len(), &part.mesh, &mut request, &[])?;
            parts.push(request);
        }
        let request = json!({"do": "save", "file": file, "home": home, "out": out, "scale": scale, "parts": parts});
        let reply = blender.ask(&desk, &request)?;
        Ok(texts(&reply["notes"]))
    }
}

// The colors of the faces of a part as the program takes them: face number, red, green, blue.
fn painted(tints: Option<&BTreeMap<u32, [u8; 3]>>) -> Value {
    let faces = tints.into_iter().flatten();
    faces
        .map(|(&face, &[r, g, b])| json!([face, r, g, b]))
        .collect()
}

// --------------------------------------------------------------------------------
/// Make the model one that Blender holds as it is: cut the names of shape keys
/// and vertex groups that are too long, and bring the values of shape keys
/// into the range of a .blend. Returns what is written otherwise.
// --------------------------------------------------------------------------------
pub fn fit_to_blend(model: &mut Model) -> Vec<String> {
    let mut notes = Vec::new();
    for part in &mut model.parts {
        let shapes = part.mesh.shapes.iter_mut().map(|shape| &mut shape.name);
        fit_names(shapes.collect(), &part.name, "shape key", &mut notes);
        if let Some(weights) = &mut part.mesh.weights {
            let groups = weights.groups.iter_mut().collect();
            fit_names(groups, &part.name, "vertex group", &mut notes);
        }

        for shape in &mut part.mesh.shapes {
            let held = shape.value.clamp(-SHAPE_VALUE, SHAPE_VALUE);
            if held != shape.value {
                notes.push(format!(
                    "part {}: the shape key {} is at {}, which a .blend holds as {held}",
                    part.name, shape.name, shape.value
                ));
                shape.value = held;
            }
        }
    }

    notes
}

// --------------------------------------------------------------------------------
/// Cut the names that are longer than Blender holds, each still apart from the
/// others of its list.
// --------------------------------------------------------------------------------
fn fit_names(names: Vec<&mut String>, part: &str, what: &str, notes: &mut Vec<String>) {
    let mut taken: HashSet<String> = names.iter().map(|name| (**name).clone()).collect();
    for name in names {
        if name.len() <= NAME {
            continue;
        }

        let cut = |number: usize| {
            let tail = match number {
                0 => String::new(),
                _ => format!(".{number:03}"),
            };
            let end = name.floor_char_boundary(NAME - tail.len());
            format!("{}{tail}", &name[..end])
        };
        let Some(short) = (0..).map(cut).find(|short| taken.insert(short.clone())) else {
            continue;
        };
        notes.push(format!(
            "part {part}: the {what} {name} is written as {short}, as a .blend holds no longer name"
        ));
        *name = short;
    }
}

// ------------------------------------------------------------
/// A new file of the model.
// ------------------------------------------------------------
pub fn export(blender: &mut Blender, out: &Path, model: &Model) -> Result<Vec<String>, String> {
    let desk = blender.desk()?;
    let mut parts = Vec::new();
    for (number, part) in model.parts.iter().enumerate() {
        let parent = part
            .parent
            .and_then(|id| model.parts.iter().position(|other| other.id() == id));
        let mut request = json!({
            "name": part.name,
            "mesh": !part.mesh.co.is_empty(),
            "parent": parent.map_or(-1, |parent| parent as i64),
            "translation": part.place.translation,
            "rotation": part.place.rotation,
            "scale": part.place.scale,
            "materials": part.materials,
        });
        if !part.mesh.co.is_empty() {
            desk.put(number, &part.mesh, &mut request, &[])?;
            request["custom"] = json!(part.mesh.normal.is_some());
        }
        parts.push(request);
    }
    let request = json!({"do": "export", "out": out, "scale": 1.0, "parts": parts});
    blender.ask(&desk, &request)?;

    // Only the names of the materials are known here: how they looked stays behind.
    let named = |part: &Part| part.mesh.faces() > 0 && !part.materials.is_empty();
    let notes = match model.parts.iter().any(named) {
        true => vec!["materials carry their names only, not their looks".to_string()],
        false => Vec::new(),
    };
    Ok(notes)
}

// endregion: writing

// ================================================================================
/// A Blender that is running blend.py: it takes one request after another and
/// ends when this is dropped, which for a command is at its end.
// ================================================================================
pub struct Blender {
    program: PathBuf,
    child: Child,
    // None once no more requests can go to it.
    requests: Option<ChildStdin>,
    printed: BufReader<PipeReader>,
    // The folder of this run, in which each request has its own.
    root: Workspace,
    asked: usize,
}

impl Blender {
    // --------------------------------------------------------------------------------
    /// The one Blender of a command, which is kept in `kept`: started when
    /// it is first needed, and never a second time.
    // --------------------------------------------------------------------------------
    pub fn of<'a>(
        kept: &'a mut Option<Blender>,
        context: &Context,
    ) -> Result<&'a mut Blender, String> {
        match kept {
            Some(blender) => Ok(blender),
            None => Ok(kept.insert(Blender::start(context, find(context)?)?)),
        }
    }

    fn start(context: &Context, program: PathBuf) -> Result<Blender, String> {
        let root = Workspace::new(context)?;
        let script = root.folder().join("blend.py");
        fs::write(&script, SCRIPT).map_err(|e| format!("{}: {e}", script.display()))?;

        // Both of its outputs go to one pipe, which is read while it works.
        let failed = |e: std::io::Error| format!("{}: {e}", program.display());
        let (printed, output) = std::io::pipe().map_err(failed)?;
        let mut child = Command::new(&program)
            .current_dir(context.cwd())
            .env_clear()
            .envs(context.env())
            .args(["-b", "--factory-startup", "--disable-autoexec"])
            .args(["--python-exit-code", "1", "--python"])
            .arg(&script)
            .arg("--")
            .arg(root.folder())
            .stdin(Stdio::piped())
            .stdout(output.try_clone().map_err(failed)?)
            .stderr(output)
            .spawn()
            .map_err(failed)?;
        Ok(Blender {
            requests: child.stdin.take(),
            program,
            child,
            printed: BufReader::new(printed),
            root,
            asked: 0,
        })
    }

    // The folder for the next request, removed when it is dropped.
    fn desk(&mut self) -> Result<Desk, String> {
        self.asked += 1;
        let folder = self.root.folder().join(self.asked.to_string());
        fs::create_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        Ok(Desk(folder))
    }

    // ------------------------------------------------------------
    /// Have blend.py do a request and return its reply.
    // ------------------------------------------------------------
    fn ask(&mut self, desk: &Desk, request: &Value) -> Result<Value, String> {
        let path = desk.0.join("request.json");
        fs::write(&path, request.to_string()).map_err(|e| format!("{}: {e}", path.display()))?;

        let sent = self
            .requests
            .as_mut()
            .is_some_and(|input| writeln!(input, "{}", self.asked).is_ok());
        // One that cannot be told is let go of, so that what it last printed can be read to the end.
        if !sent {
            self.requests = None;
        }

        let mut last = VecDeque::new();
        let mut line = Vec::new();
        loop {
            line.clear();
            let read = self.printed.read_until(b'\n', &mut line);
            if read.map_err(|e| format!("{}: {e}", self.program.display()))? == 0 {
                let last = Vec::from(last).join("\n");
                return Err(format!("Blender failed:\n{last}"));
            }
            let text = String::from_utf8_lossy(&line).trim_end().to_string();
            if text == DONE {
                break;
            }
            last.push_back(text);
            if last.len() > 25 {
                last.pop_front();
            }
        }

        let reply = fs::read_to_string(desk.0.join("reply.json")).ok();
        let reply = reply.and_then(|text| serde_json::from_str::<Value>(&text).ok());
        let reply = reply.ok_or("Blender gave no reply")?;
        match (reply["refused"].as_str(), reply["failed"].as_str()) {
            (Some(refusal), _) => Err(refusal.into()),
            (None, Some(trace)) => Err(format!("Blender failed:\n{trace}")),
            (None, None) => Ok(reply),
        }
    }
}

impl Drop for Blender {
    fn drop(&mut self) {
        // The end of its input ends blend.py, and Blender with it.
        self.requests = None;
        let _ = self.printed.read_to_end(&mut Vec::new());
        let _ = self.child.wait();
    }
}

// ================================================================================
/// The folder of one request to Blender within that of the run, removed at
/// the end.
// ================================================================================
struct Desk(PathBuf);

impl Desk {
    // --------------------------------------------------------------------------------
    /// Write the arrays of a mesh for Blender and say in the request what they
    /// are. `kinds` are the attributes as Blender described them, for those that
    /// came from it.
    // --------------------------------------------------------------------------------
    fn put(
        &self,
        number: usize,
        mesh: &Mesh,
        request: &mut Value,
        kinds: &[Value],
    ) -> Result<(), String> {
        let whole = |values: &mut dyn Iterator<Item = i64>| Data::I64(values.collect());
        let flat = |values: &[u32]| Array::flat(whole(&mut values.iter().map(|&x| i64::from(x))));
        let mut arrays = vec![
            (
                "co".to_string(),
                Array::rows(3, Data::F64(mesh.co.as_flattened().to_vec())),
            ),
            ("corners".to_string(), flat(&mesh.corners)),
            ("ends".to_string(), flat(&mesh.ends)),
            (
                "edges".to_string(),
                Array::rows(
                    2,
                    whole(&mut mesh.edges.as_flattened().iter().map(|&x| i64::from(x))),
                ),
            ),
            (
                "slot".to_string(),
                Array::flat(whole(&mut mesh.slot.iter().map(|&x| i64::from(x)))),
            ),
            (
                "smooth".to_string(),
                Array::flat(Data::Bool(mesh.smooth.clone())),
            ),
            ("point_id".to_string(), flat(&mesh.point_id)),
            ("face_id".to_string(), flat(&mesh.face_id)),
        ];
        for (i, uv) in mesh.uvs.iter().enumerate() {
            let values = Data::F32(uv.at.as_flattened().to_vec());
            arrays.push((format!("uv_{i}"), Array::rows(2, values)));
        }
        if let Some(normal) = &mesh.normal {
            let values = Data::F32(normal.as_flattened().to_vec());
            arrays.push(("normal".into(), Array::rows(3, values)));
        }

        let mut attributes = Vec::new();
        for attribute in &mesh.attributes {
            let data = match &attribute.values {
                Values::F32(values) => Data::F32(values.clone()),
                Values::U8(values) => Data::U8(values.clone()),
                Values::U16(values) => Data::U16(values.clone()),
                Values::U32(values) => Data::U32(values.clone()),
                Values::Bool(values) => Data::Bool(values.clone()),
            };
            if attribute.name == "seam" && attribute.domain == Domain::Edge {
                arrays.push(("seam".into(), Array::flat(data)));
                continue;
            }

            let kind = kinds
                .iter()
                .find(|kind| kind["name"] == attribute.name.as_str())
                .and_then(|kind| kind["kind"].as_str())
                .or(match (&attribute.values, attribute.width) {
                    (Values::F32(_), 1) => Some("FLOAT"),
                    (Values::F32(_), 2) => Some("FLOAT2"),
                    (Values::F32(_), 3) => Some("FLOAT_VECTOR"),
                    (Values::F32(_), 4) => Some("FLOAT_COLOR"),
                    (Values::U8(_), 4) => Some("BYTE_COLOR"),
                    (Values::Bool(_), 1) => Some("BOOLEAN"),
                    (Values::U16(_) | Values::U32(_), 1) => Some("INT"),
                    (Values::U16(_) | Values::U32(_), 2) => Some("INT32_2D"),
                    _ => None,
                });
            let Some(kind) = kind else {
                return Err(format!("Blender has no attribute like {}", attribute.name));
            };
            let array = match attribute.width {
                1 => Array::flat(data),
                width => Array::rows(width, data),
            };
            arrays.push((format!("attr_{}", attributes.len()), array));
            let domain = DOMAINS
                .iter()
                .find(|domain| domain.0 == attribute.domain)
                .map(|domain| domain.1);
            attributes.push(json!({
                "name": attribute.name, "domain": domain, "width": attribute.width, "kind": kind,
            }));
        }

        let groups = mesh.weights.as_ref().map(|weights| weights.groups.clone());
        if let Some(weights) = &mesh.weights {
            let joints = whole(&mut weights.joints.iter().map(|&x| i64::from(x)));
            arrays.push(("joints".into(), Array::rows(weights.width, joints)));
            let much = Data::F32(weights.weights.clone());
            arrays.push(("weights".into(), Array::rows(weights.width, much)));
        }
        for (i, shape) in mesh.shapes.iter().enumerate() {
            let mut full = vec![0.0f32; mesh.co.len() * 3];
            for (&at, delta) in shape.at.iter().zip(&shape.delta) {
                full[at as usize * 3..][..3].copy_from_slice(delta);
            }
            arrays.push((format!("shape_{i}"), Array::rows(3, Data::F32(full))));
        }

        request["uvs"] = mesh.uvs.iter().map(|uv| uv.name.clone()).collect();
        request["attributes"] = json!(attributes);
        request["groups"] = json!(groups.unwrap_or_default());
        request["shapes"] = mesh.shapes.iter().map(|shape| shape.name.clone()).collect();
        request["values"] = mesh.shapes.iter().map(|shape| shape.value).collect();
        let path = self.0.join(format!("part_{number}.npz"));
        fs::write(&path, npz::write(&arrays)?).map_err(|e| format!("{}: {e}", path.display()))
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn texts(value: &Value) -> Vec<String> {
    let list = value.as_array().into_iter().flatten();
    list.filter_map(Value::as_str).map(String::from).collect()
}

fn reals<const N: usize>(value: &Value) -> Option<[f64; N]> {
    let list = value
        .as_array()?
        .iter()
        .map(Value::as_f64)
        .collect::<Option<Vec<_>>>()?;
    list.try_into().ok()
}
