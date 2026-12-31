/* BLOCK_HEADER_BEGIN =======================================================================
File    : glb.rs
Updated : 2026-12-31

# Description
Reading .glb and .gltf files: the nodes that have meshes become parts, with their points, faces, UVs,
normals, colours, weights and shape keys, and where every point and face was in the file.

# Notes and constraints
The file is read with the gltf library, with its checks off. The library trusts what it is given and
would stop the program on what is wrong, so every index is checked before anything is followed, and
every table before it is read. The JSON of the file is kept as well, as it was read, for writing back
what did not change. Points that the file holds twice because UVs or normals part there become one.
A place holds no shear: where a skin or a matrix has it, it is put into the points, normals and shape
keys of the mesh, and taken out again when they are written.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, HashMap, HashSet};

use gltf::accessor::util::ItemIter;
use gltf::accessor::{Item, Iter};
use gltf::binary::Glb as Container;
use gltf::buffer::Source;
use gltf::json::accessor::{ComponentType, GenericComponentType, IndexComponentType, Type};
use gltf::json::validation::Checked;
use gltf::json::{Index, Root};
use gltf::mesh::{Mode, Semantic};
use gltf::scene::Transform;
use gltf::{Accessor, Document, Node};
use serde_json::Value;

use super::{Names, Options, Reading, cross, dot, normalized, sub, z_up};
use crate::mesh::{Attribute, Domain, Mesh, Mix, Shape, Uv, Values, Weights};
use crate::model::{Model, Place, Up};

// ============================================================
/// Reads a file that stands beside a .gltf, by its name.
// ============================================================
pub type Beside<'a> = &'a dyn Fn(&str) -> Result<Vec<u8>, String>;

// ----------------------------------------------------------------------
/// Extensions that pack geometry in a way that is not read.
// ----------------------------------------------------------------------
const PACKED: [&str; 3] = [
    "KHR_draco_mesh_compression",
    "EXT_meshopt_compression",
    "KHR_meshopt_compression",
];

// --------------------------------------------------------------------------------
/// How many numbers the tables of one file may give in all. Many nodes
/// can name one mesh and many meshes one table, so that a small file can
/// ask for more than any computer holds.
// --------------------------------------------------------------------------------
const NUMBERS: usize = 1 << 27;

// ------------------------------------------------------------
/// The note for what is neither taken nor written anew.
// ------------------------------------------------------------
const TURNS: &str =
    "tangents and the normals of morph targets are not taken; a new file does not have them";

// ============================================================
/// Where a primitive of the file went in its part.
// ============================================================
pub(super) struct Primitive {
    // ------------------------------------------------------------
    /// Its number among the primitives of the mesh.
    // ------------------------------------------------------------
    pub at: usize,

    // ----------------------------------------------------------------------
    /// The point of the part for each vertex; None for one that no
    /// triangle uses.
    // ----------------------------------------------------------------------
    pub point: Vec<Option<u32>>,

    // ----------------------------------------------------------------------
    /// The vertices of each triangle; the faces of the part are
    /// these, one primitive after the other.
    // ----------------------------------------------------------------------
    pub triangles: Vec<[u32; 3]>,
}

// ============================================================
/// Where a mesh of the file went.
// ============================================================
pub(super) struct MeshMap {
    // ------------------------------------------------------------
    /// The node that has it.
    // ------------------------------------------------------------
    pub node: usize,

    // ------------------------------------------------------------
    /// The number of the mesh in the file.
    // ------------------------------------------------------------
    pub mesh: usize,

    // ------------------------------------------------------------
    /// The primitives that have triangles.
    // ------------------------------------------------------------
    pub primitives: Vec<Primitive>,

    // ------------------------------------------------------------
    /// The material of the file that each slot of the part is.
    // ------------------------------------------------------------
    pub materials: Vec<Option<usize>>,

    // --------------------------------------------------------------------------------
    /// The names of the joints of the skin of the node, as the parts name
    /// their groups; None without a skin.
    // --------------------------------------------------------------------------------
    pub joints: Option<Vec<String>>,

    // ----------------------------------------------------------------------
    /// What was done to the points of the file before they went into the
    /// part; None where its place holds all.
    // ----------------------------------------------------------------------
    pub shear: Option<Shear>,
}

// ================================================================================
/// The shear of a matrix, with Y up, which a place does not hold: x, y and z
/// go to x + a y + b z, y + c z and z.
// ================================================================================
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Shear([f64; 3]);

impl Shear {
    fn apply(self, [x, y, z]: [f64; 3]) -> [f64; 3] {
        let [a, b, c] = self.0;
        [x + a * y + b * z, y + c * z, z]
    }

    // ------------------------------------------------------------
    /// The way back of a point or a move.
    // ------------------------------------------------------------
    pub fn undo(self, [x, y, z]: [f64; 3]) -> [f64; 3] {
        let [a, b, c] = self.0;
        let y = y - c * z;
        [x - a * y - b * z, y, z]
    }

    // A normal stays across its surface.
    fn turn(self, normal: [f32; 3]) -> [f32; 3] {
        let [a, b, c] = self.0;
        let [x, y, z] = normal.map(f64::from);
        let y = y - a * x;
        normalized([x, y, z - b * x - c * y]).map(|x| x as f32)
    }

    // ------------------------------------------------------------
    /// The way back of a normal.
    // ------------------------------------------------------------
    pub fn turn_back(self, normal: [f32; 3]) -> [f32; 3] {
        let [a, b, c] = self.0;
        let [x, y, z] = normal.map(f64::from);
        normalized([x, a * x + y, b * x + c * y + z]).map(|x| x as f32)
    }
}

// ================================================================================
/// A .glb or .gltf that was read: what it said, its data and where each part
/// of the reading was in it.
// ================================================================================
pub struct Glb {
    pub(super) json: Value,
    pub(super) document: Document,
    pub(super) binary: Vec<u8>,

    // ----------------------------------------------------------------------
    /// For each part, by its number; None for one without a mesh.
    // ----------------------------------------------------------------------
    pub(super) maps: Vec<Option<MeshMap>>,
}

impl Glb {
    // region: opening

    // ----------------------------------------------------------------------
    /// Read the bytes of a file. `beside` gives the bytes of a file that
    /// a .gltf names; a .glb has its data in itself.
    // ----------------------------------------------------------------------
    pub fn read(
        bytes: &[u8],
        options: Options,
        beside: Option<Beside>,
    ) -> Result<(Glb, Reading), String> {
        Glb::open(bytes, options, beside, false)
    }

    // --------------------------------------------------------------------------------
    /// The same for a model that is only looked at: every point is where
    /// the scene shows it, those of a skin as its pose holds each of them.
    /// Nothing of this reading can be saved back.
    // --------------------------------------------------------------------------------
    pub fn read_posed(
        bytes: &[u8],
        options: Options,
        beside: Option<Beside>,
    ) -> Result<Reading, String> {
        Glb::open(bytes, options, beside, true).map(|(_, reading)| reading)
    }

    fn open(
        bytes: &[u8],
        options: Options,
        beside: Option<Beside>,
        posed: bool,
    ) -> Result<(Glb, Reading), String> {
        let (text, binary) = match bytes.starts_with(b"glTF") {
            true => {
                // The library takes the length of the header on trust.
                let length = bytes.get(8..12).and_then(|four| four.try_into().ok());
                if length.is_none_or(|four| u32::from_le_bytes(four) < 12) {
                    return Err("it is not a readable .glb: it is cut off".into());
                }

                let container = Container::from_slice(bytes)
                    .map_err(|e| format!("it is not a readable .glb: {e}"))?;
                (
                    container.json.into_owned(),
                    container.bin.map(|bin| bin.into_owned()),
                )
            }
            false => (bytes.to_vec(), None),
        };
        let unreadable = |e| format!("its description cannot be read: {e}");
        let json: Value = serde_json::from_slice(&text).map_err(unreadable)?;
        if !json["asset"]["version"]
            .as_str()
            .is_some_and(|version| version.starts_with("2."))
        {
            return Err("only version 2 of glTF is read".into());
        }
        let used = json["extensionsUsed"].as_array().into_iter().flatten();
        if let Some(name) = used
            .filter_map(Value::as_str)
            .find(|name| PACKED.contains(name))
        {
            return Err(format!(
                "its geometry is compressed ({name}), which is not read; export it without compression"
            ));
        }

        let root: Root = gltf::json::deserialize::from_slice(&text).map_err(unreadable)?;
        check(&root)?;
        let document = Document::from_json_without_validation(root);
        let binary = match binary {
            Some(binary) => binary,
            None => joined_buffers(&document, beside)?,
        };
        let mut file = Glb {
            json,
            document,
            binary,
            maps: Vec::new(),
        };
        let mut reader = Reader::new(&file.document, &file.binary, options.scale)?;
        reader.posed = posed;
        let (reading, maps) = reader.parts()?;
        file.maps = maps;
        Ok((file, reading))
    }

    // ------------------------------------------------------------
    /// The files beside a .gltf that hold its data, by name.
    // ------------------------------------------------------------
    pub fn data_files(&self) -> Vec<String> {
        self.document
            .buffers()
            .filter_map(|buffer| match buffer.source() {
                Source::Uri(uri) if !uri.starts_with("data:") => Some(unescaped(uri)),
                _ => None,
            })
            .collect()
    }

    // endregion: opening
}

// ============================================================
/// Goes through a file whose indices were all checked.
// ============================================================
struct Reader<'a> {
    document: &'a Document,
    binary: &'a [u8],
    scale: f64,
    // The matrix of every node in the file.
    worlds: Vec<Matrix>,
    // How many numbers may still be taken from tables.
    left: usize,
    notes: BTreeMap<String, usize>,
    // Whether every point goes where the scene shows it.
    posed: bool,
}

impl<'a> Reader<'a> {
    fn new(document: &'a Document, binary: &'a [u8], scale: f64) -> Result<Reader<'a>, String> {
        let locals: Vec<Matrix> = document
            .nodes()
            .map(|node| local(node.transform()))
            .collect();
        let children: Vec<Vec<usize>> = document
            .nodes()
            .map(|node| node.children().map(|child| child.index()).collect())
            .collect();
        Ok(Reader {
            document,
            binary,
            scale,
            worlds: chained(&locals, &children)?,
            left: NUMBERS.max(binary.len().saturating_mul(16)),
            notes: BTreeMap::new(),
            posed: false,
        })
    }

    fn node(&self, number: usize) -> Result<Node<'a>, String> {
        let node = self.document.nodes().nth(number);
        node.ok_or_else(|| "it names a node that is not there".into())
    }

    fn spend(&mut self, numbers: usize) -> Result<(), String> {
        self.left = self
            .left
            .checked_sub(numbers)
            .ok_or("its nodes and meshes ask for more numbers than are taken from one file")?;
        Ok(())
    }

    // The library stops the program when asked for a type that the file made up.
    fn shape(&self, table: &Accessor) -> Option<Type> {
        match self.document.as_json().accessors.get(table.index())?.type_ {
            Checked::Valid(shape) => Some(shape),
            Checked::Invalid => None,
        }
    }

    // ------------------------------------------------------------
    /// The numbers of a table, `width` of them in a row.
    // ------------------------------------------------------------
    fn table(&mut self, table: &Accessor, width: usize) -> Result<Vec<f64>, String> {
        let (numbers, found) = accessor(self.document, self.binary, table.index())?;
        if found != width {
            return Err(format!(
                "a table has {found} numbers in a row where {width} are needed"
            ));
        }
        self.spend(numbers.len())?;
        Ok(numbers)
    }

    fn rows<const N: usize>(&mut self, table: &Accessor) -> Result<Vec<[f32; N]>, String> {
        let numbers = self.table(table, N)?;
        let rows = numbers.as_chunks::<N>().0.iter();
        Ok(rows.map(|row| row.map(|x| x as f32)).collect())
    }

    // region: nodes

    fn parts(mut self) -> Result<(Reading, Vec<Option<MeshMap>>), String> {
        let document = self.document;
        let nodes = document.nodes().count();
        let children = |node: &Node| {
            node.children()
                .map(|child| child.index())
                .collect::<Vec<_>>()
        };

        let scene = document.as_json().scene.map_or(0, |scene| scene.value());
        let roots: Vec<usize> = match document.scenes().nth(scene) {
            Some(scene) => scene.nodes().map(|node| node.index()).collect(),
            None => {
                let below: HashSet<usize> =
                    document.nodes().flat_map(|node| children(&node)).collect();
                (0..nodes).filter(|node| !below.contains(node)).collect()
            }
        };

        // Parents before children; a node met twice is no tree.
        let mut order: Vec<(usize, Option<usize>)> = Vec::new();
        let mut open: Vec<(usize, Option<usize>)> =
            roots.iter().rev().map(|&n| (n, None)).collect();
        let mut seen = vec![false; nodes];
        while let Some((node, above)) = open.pop() {
            if std::mem::replace(&mut seen[node], true) {
                return Err(format!("node {node} hangs under more than one other"));
            }
            order.push((node, above));
            let below = children(&self.node(node)?);
            open.extend(below.into_iter().rev().map(|child| (child, Some(node))));
        }

        // Only nodes with a mesh, and those above them, are taken.
        let mut wanted: Vec<bool> = document.nodes().map(|node| node.mesh().is_some()).collect();
        for &(node, above) in order.iter().rev() {
            if let Some(above) = above {
                wanted[above] = wanted[above] || wanted[node];
            }
        }

        let mut reading = Reading {
            model: Model {
                up: Up::Y,
                ..Model::default()
            },
            notes: Vec::new(),
        };
        let mut maps = Vec::new();
        let mut part_of = HashMap::new();
        let mut shears = HashMap::new();
        // For a skinned node whose part is not where the nodes put it: the way from the one to the other.
        let mut ways = HashMap::new();
        let mut names = Names::default();
        for (node, above) in order.into_iter().filter(|&(node, _)| wanted[node]) {
            let entry = self.node(node)?;
            let mesh = entry.mesh();
            let name = entry
                .name()
                .or_else(|| mesh.as_ref().and_then(|mesh| mesh.name()))
                .map_or_else(|| format!("node {node}"), String::from);

            // A skinned mesh stands where its bones hold it; the nodes above it do not move it.
            let mut bound = match entry.mesh().and(entry.skin()) {
                Some(_) if self.posed => Some(IDENTITY),
                Some(skin) => Some(self.bound(&skin)?),
                None => None,
            };
            let mut above = above.filter(|_| bound.is_none());
            if self.posed {
                // Where all that counts is where things are, each node stands by itself.
                bound = bound.or(Some(self.worlds[node]));
                above = None;
            } else if let Some(held) = bound {
                let way = inverse(&held).map(|back| multiply(&back, &self.worlds[node]));
                if way.is_none_or(|way| (0..16).any(|i| (way[i] - IDENTITY[i]).abs() > 1e-6)) {
                    ways.insert(node, way);
                }
            } else if let Some(&way) = above.and_then(|above| ways.get(&above)) {
                // What hangs under a skinned node stands where the nodes put it all the same.
                bound = Some(match way {
                    Some(way) => multiply(&way, &local(entry.transform())),
                    None => {
                        let note = "nodes under a skinned mesh that its bones flatten are placed where \
                                    they stand, without it as their parent";
                        *self.notes.entry(note.into()).or_default() += 1;
                        above = None;
                        self.worlds[node]
                    }
                });
            }

            // What the place above could not hold moves this node as well.
            let shear_above = above.and_then(|above| shears.get(&above).copied());
            let (place, shear, lost) = place(entry.transform(), bound, shear_above, self.scale);
            if let Some(shear) = shear {
                shears.insert(node, shear);
            }
            if lost {
                *self
                    .notes
                    .entry("a matrix flattens and shears; the shear is left out".into())
                    .or_default() += 1;
            } else if shear.is_some() && mesh.is_some() {
                let note = "a place holds no shear; it is put into the points, normals and shape keys \
                            of the mesh";
                *self.notes.entry(note.into()).or_default() += 1;
            }

            let (built, materials, map) = match mesh {
                Some(mesh) => {
                    let (built, names, map) = self
                        .mesh(&entry, &mesh, shear)
                        .map_err(|e| format!("mesh of node {name}: {e}"))?;
                    (built, names, Some(map))
                }
                None => (Mesh::default(), Vec::new(), None),
            };
            let name = names.free(&name);
            let id = reading.model.add_part(&name, built);
            part_of.insert(node, id);

            maps.push(map);
            let part = reading.model.part_mut(id).ok_or("a part is lost")?;
            part.parent = above.and_then(|above| part_of.get(&above).copied());
            part.place = place;
            part.materials = materials;
        }

        if reading
            .model
            .parts
            .iter()
            .all(|part| part.mesh.faces() == 0)
        {
            return Err("it has no triangles".into());
        }

        if self.notes.contains_key(TURNS) {
            reading.model.left_out.push(TURNS.into());
        }

        reading.notes = self
            .notes
            .into_iter()
            .map(|(note, count)| match count {
                0 => note,
                _ => format!("{note} ({count})"),
            })
            .collect();
        Ok((reading, maps))
    }

    // --------------------------------------------------------------------------------
    /// The matrix of each joint of a skin: where it stands times its inverse
    /// bind matrix.
    // --------------------------------------------------------------------------------
    fn bones(&mut self, skin: &gltf::Skin) -> Result<Vec<Matrix>, String> {
        let joints: Vec<usize> = skin.joints().map(|joint| joint.index()).collect();
        let binds = match skin.inverse_bind_matrices() {
            Some(table) => self.table(&table, 16)?,
            None => Vec::new(),
        };
        self.spend(joints.len())?;

        let held = joints.iter().enumerate().map(|(at, &joint)| {
            let bind = binds.get(at * 16..(at + 1) * 16);
            let bind = bind.and_then(|bind| Matrix::try_from(bind).ok());
            multiply(&self.worlds[joint], &bind.unwrap_or(IDENTITY))
        });
        Ok(held.collect())
    }

    // --------------------------------------------------------------------------------
    /// Where the bones of a skinned node hold its mesh: the matrix of the first
    /// joint in the scene times its inverse bind matrix.
    // --------------------------------------------------------------------------------
    fn bound(&mut self, skin: &gltf::Skin) -> Result<Matrix, String> {
        let joints: Vec<usize> = skin.joints().map(|joint| joint.index()).collect();
        let binds = match skin.inverse_bind_matrices() {
            Some(table) => self.table(&table, 16)?,
            None => Vec::new(),
        };
        self.spend(joints.len())?;

        let mut held = joints.iter().enumerate().map(|(at, &joint)| {
            let bind = binds.get(at * 16..(at + 1) * 16);
            let bind = bind.and_then(|bind| Matrix::try_from(bind).ok());
            multiply(&self.worlds[joint], &bind.unwrap_or(IDENTITY))
        });
        let first = held.next().unwrap_or(IDENTITY);
        if held.any(|other| (0..16).any(|i| (other[i] - first[i]).abs() > 1e-4)) {
            *self
                .notes
                .entry("a skin is posed; its mesh is placed as its first bone holds it".into())
                .or_default() += 0;
        }
        Ok(first)
    }

    // endregion: nodes

    // region: meshes

    fn mesh(
        &mut self,
        node: &Node,
        source: &gltf::Mesh,
        shear: Option<Shear>,
    ) -> Result<(Mesh, Vec<String>, MeshMap), String> {
        let scale = self.scale;
        let skin = match node.skin() {
            Some(skin) => Some(self.joint_names(&skin)?),
            None => None,
        };

        // How each bone holds what follows it, where the points are posed.
        let bones = match node.skin().filter(|_| self.posed) {
            Some(skin) => Some(self.bones(&skin)?),
            None => None,
        };

        let mut raw = Vec::new();
        for primitive in source.primitives() {
            let mode = primitive.mode();
            if !matches!(
                mode,
                Mode::Triangles | Mode::TriangleStrip | Mode::TriangleFan
            ) {
                *self
                    .notes
                    .entry("points and lines are not taken".into())
                    .or_default() += 1;
                continue;
            }
            let mut one = self.primitive(&primitive, skin.as_ref().map(Vec::len))?;
            if let Some(shear) = shear {
                one.bend(shear);
            }
            if let Some(bones) = &bones {
                one.pose(bones);
            }
            raw.push(one);
        }

        let sets = |of: fn(&Raw) -> usize| raw.iter().map(of).max().unwrap_or(0);
        let (uvs, colors) = (sets(|r| r.uvs.len()), sets(|r| r.colors.len()));
        let (joint_sets, targets) = (sets(|r| r.joints.len()), sets(|r| r.targets.len()));
        let normals = raw.iter().any(|r| r.normal.is_some());
        let numbered = !raw.is_empty() && raw.iter().all(|r| r.point_id.is_some());

        // What a primitive lacks and another has is filled in, which takes room like what is read.
        let padded = raw
            .iter()
            .map(|r| {
                let corners = r.triangles.len() * 3;
                let lacking = (uvs - r.uvs.len()) * 2 + (colors - r.colors.len()) * 4;
                corners * lacking + r.co.len() * (targets - r.targets.len()) * 3
            })
            .sum();
        self.spend(padded)?;

        // Points that the file holds twice become one.
        let mut mesh = Mesh::default();
        let mut primitives = Vec::new();
        let mut known: HashMap<Vec<u64>, u32> = HashMap::new();
        let mut ids = Vec::new();
        let mut rows: Vec<(Vec<i32>, Vec<f32>)> = Vec::new();
        let mut deltas: Vec<Vec<[f32; 3]>> = vec![Vec::new(); targets];
        for raw in &raw {
            let mut used = vec![false; raw.co.len()];
            for &v in raw.triangles.iter().flatten() {
                used[v as usize] = true;
            }

            let point = (0..raw.co.len())
                .map(|v| {
                    if !used[v] {
                        return None;
                    }

                    let joints: Vec<(i32, f32)> = raw
                        .joints
                        .iter()
                        .flat_map(|(joints, weights)| {
                            (0..4).map(move |i| (joints[v * 4 + i], weights[v * 4 + i]))
                        })
                        .filter(|&(_, weight)| weight > 0.0)
                        .collect();
                    let moved: Vec<[f32; 3]> = (0..targets)
                        .map(|t| raw.targets.get(t).map_or([0.0; 3], |delta| delta[v]))
                        .collect();
                    // A number joins only what is the same otherwise: copies may carry one number to
                    // other places.
                    let number = raw.point_id.as_ref().filter(|_| numbered);
                    let key: Vec<u64> = number
                        .map(|ids| u64::from(ids[v]))
                        .into_iter()
                        .chain(raw.co[v].iter().map(|x| x.to_bits()))
                        .chain(
                            joints
                                .iter()
                                .flat_map(|&(j, w)| [j as u64, u64::from(w.to_bits())]),
                        )
                        .chain(moved.iter().flatten().map(|x| u64::from(x.to_bits())))
                        .collect();
                    let next = mesh.co.len() as u32;
                    let found = *known.entry(key).or_insert(next);
                    if found == next {
                        mesh.co.push(z_up(raw.co[v]).map(|x| x * scale));
                        if let Some(point_id) = &raw.point_id {
                            ids.push(point_id[v]);
                        }
                        rows.push(joints.into_iter().unzip());
                        for (delta, moved) in deltas.iter_mut().zip(&moved) {
                            delta.push(z_up(*moved).map(|x| (f64::from(x) * scale) as f32));
                        }
                    }
                    Some(found)
                })
                .collect();
            primitives.push(Primitive {
                at: raw.at,
                point,
                triangles: raw.triangles.clone(),
            });
        }

        // Faces and what each corner has.
        let mut materials: Vec<Option<usize>> = Vec::new();
        let mut at = vec![Vec::new(); uvs];
        let mut color = vec![Vec::new(); colors];
        let mut normal = Vec::new();
        for (raw, primitive) in raw.iter().zip(&primitives) {
            let slot = match materials.iter().position(|&m| m == raw.material) {
                Some(slot) => slot,
                None => {
                    materials.push(raw.material);
                    materials.len() - 1
                }
            };
            for triangle in &raw.triangles {
                // A primitive without normals is flat, as glTF has it.
                let flat = (normals && raw.normal.is_none()).then(|| {
                    let [a, b, c] = triangle.map(|v| raw.co[v as usize]);
                    normalized(cross(sub(b, a), sub(c, a))).map(|x| x as f32)
                });
                for &v in triangle {
                    let v = v as usize;
                    mesh.corners
                        .push(primitive.point[v].ok_or("a corner has no point")?);
                    for (set, at) in at.iter_mut().enumerate() {
                        at.push(raw.uvs.get(set).map_or([0.0; 2], |uv| uv[v]));
                    }
                    for (set, color) in color.iter_mut().enumerate() {
                        color.extend(raw.colors.get(set).map_or([1.0; 4], |c| c[v]));
                    }
                    if let Some(own) = raw.normal.as_ref().map(|own| own[v]).or(flat) {
                        normal.push(z_up(own));
                    }
                }
                mesh.ends.push(mesh.corners.len() as u32);
                mesh.slot.push(slot as u16);
                // A mesh without normals is flat, as glTF has it.
                mesh.smooth.push(normals);
            }
        }

        mesh.face_id = (0..mesh.ends.len() as u32).collect();
        mesh.point_id = match numbered {
            true => {
                let (ids, again) = one_each(ids);
                if again > 0 {
                    *self
                        .notes
                        .entry("points that had the number of another got new ones".into())
                        .or_default() += again;
                }
                ids
            }
            false => (0..mesh.co.len() as u32).collect(),
        };
        mesh.uvs = at
            .into_iter()
            .enumerate()
            .map(|(set, at)| Uv {
                name: set_name("UVMap", set),
                at,
            })
            .collect();
        mesh.attributes = color
            .into_iter()
            .enumerate()
            .map(|(set, values)| Attribute {
                name: set_name("Color", set),
                domain: Domain::Corner,
                mix: Mix::Linear,
                width: 4,
                values: Values::F32(values),
            })
            .collect();
        mesh.normal = normals.then_some(normal);

        let joint_names = skin.clone();
        if let Some(groups) = skin.filter(|_| joint_sets > 0) {
            let width = rows.iter().map(|row| row.0.len()).max().unwrap_or(0).max(1);
            // Every point gets as many places as the one with the most.
            self.spend(rows.iter().map(|row| (width - row.0.len()) * 2).sum())?;
            let mut weights = Weights {
                groups,
                width,
                joints: Vec::new(),
                weights: Vec::new(),
            };
            for (joints, much) in rows {
                for place in 0..width {
                    weights
                        .joints
                        .push(joints.get(place).copied().unwrap_or(-1));
                    weights
                        .weights
                        .push(much.get(place).copied().unwrap_or(0.0));
                }
            }
            mesh.weights = Some(weights);
        }

        let extras = source.extras().as_ref();
        let extras = extras.and_then(|raw| serde_json::from_str::<Value>(raw.get()).ok());
        let target_names = extras
            .as_ref()
            .and_then(|extras| extras["targetNames"].as_array());
        // The weights of the node stand before those of its mesh.
        let values = node.weights().or_else(|| source.weights());
        let values = values.unwrap_or_default();
        let mut taken = HashSet::new();
        for (t, delta) in deltas.into_iter().enumerate() {
            let wanted = target_names
                .and_then(|names| names.get(t))
                .and_then(Value::as_str)
                .filter(|name| !name.is_empty())
                .map_or_else(|| format!("target_{t}"), String::from);
            let name = match taken.insert(wanted.clone()) {
                true => wanted,
                false => format!("{wanted}.{t}"),
            };
            let (at, delta) = (0..)
                .zip(delta)
                .filter(|(_, delta)| *delta != [0.0; 3])
                .unzip();
            let value = values.get(t).copied().unwrap_or(0.0);
            mesh.shapes.push(Shape {
                name,
                value,
                at,
                delta,
            });
        }

        let materials_of = &materials;
        let names = materials_of
            .iter()
            .map(|material| match material {
                Some(m) => self
                    .document
                    .materials()
                    .nth(*m)
                    .and_then(|material| material.name())
                    .filter(|name| !name.is_empty())
                    .map_or_else(|| format!("material_{m}"), String::from),
                None => "default".into(),
            })
            .collect();
        let names = match materials[..] {
            [None] => Vec::new(),
            _ => names,
        };
        let map = MeshMap {
            node: node.index(),
            mesh: source.index(),
            primitives,
            materials,
            joints: joint_names,
            shear,
        };
        Ok((mesh, names, map))
    }

    // ------------------------------------------------------------
    /// The names of the joints of a skin.
    // ------------------------------------------------------------
    fn joint_names(&mut self, skin: &gltf::Skin) -> Result<Vec<String>, String> {
        let mut taken = HashSet::new();
        let names: Vec<String> = skin
            .joints()
            .map(|joint| {
                let number = joint.index();
                let wanted = joint
                    .name()
                    .filter(|name| !name.is_empty())
                    .map_or_else(|| format!("joint_{number}"), String::from);
                // A joint may have the very name that another would get with its number.
                let mut name = wanted.clone();
                let mut next = number;
                while !taken.insert(name.clone()) {
                    name = format!("{wanted}.{next}");
                    next += 1;
                }
                name
            })
            .collect();
        self.spend(names.len())?;
        Ok(names)
    }

    // ----------------------------------------------------------------------
    /// What a primitive holds. `joints` is how many its skin has, for a
    /// primitive that is skinned.
    // ----------------------------------------------------------------------
    fn primitive(
        &mut self,
        primitive: &gltf::Primitive,
        joints: Option<usize>,
    ) -> Result<Raw, String> {
        let position = primitive
            .get(&Semantic::Positions)
            .ok_or("a primitive has no points")?;
        let co: Vec<[f64; 3]> = self.table(&position, 3)?.as_chunks::<3>().0.to_vec();
        let count = co.len();
        let fits = |found: usize| match found == count {
            true => Ok(()),
            false => Err("a primitive has tables of different lengths".to_string()),
        };

        let normal = match primitive.get(&Semantic::Normals) {
            Some(table) => {
                let rows = self.rows::<3>(&table)?;
                fits(rows.len())?;
                Some(rows)
            }
            None => None,
        };
        let mut uvs = Vec::new();
        while let Some(table) = primitive.get(&Semantic::TexCoords(uvs.len() as u32)) {
            let rows = self.rows::<2>(&table)?;
            fits(rows.len())?;
            uvs.push(rows);
        }
        let mut colors = Vec::new();
        while let Some(table) = primitive.get(&Semantic::Colors(colors.len() as u32)) {
            let rows = match self.shape(&table) {
                Some(Type::Vec3) => self
                    .rows::<3>(&table)?
                    .into_iter()
                    .map(|[r, g, b]| [r, g, b, 1.0])
                    .collect(),
                _ => self.rows::<4>(&table)?,
            };
            fits(rows.len())?;
            colors.push(rows);
        }

        let mut bound = Vec::new();
        if let Some(groups) = joints {
            for set in 0.. {
                let pair = primitive
                    .get(&Semantic::Joints(set))
                    .zip(primitive.get(&Semantic::Weights(set)));
                let Some((which, much)) = pair else { break };

                let which: Vec<i32> = self.table(&which, 4)?.iter().map(|&j| j as i32).collect();
                let much: Vec<f32> = self.table(&much, 4)?.iter().map(|&w| w as f32).collect();
                fits(which.len() / 4)?;
                fits(much.len() / 4)?;
                if which
                    .iter()
                    .zip(&much)
                    .any(|(&j, &w)| w > 0.0 && !(0..groups as i64).contains(&i64::from(j)))
                {
                    return Err("a weight names a joint that is not there".into());
                }
                bound.push((which, much));
            }
        }

        let turned = primitive
            .morph_targets()
            .any(|target| target.normals().is_some() || target.tangents().is_some());
        if turned || primitive.get(&Semantic::Tangents).is_some() {
            self.notes.entry(TURNS.into()).or_default();
        }

        let mut targets = Vec::new();
        for target in primitive.morph_targets() {
            let rows = match target.positions() {
                Some(table) => {
                    let rows = self.rows::<3>(&table)?;
                    fits(rows.len()).map_err(|_| "a morph target does not fit its primitive")?;
                    rows
                }
                None => {
                    self.spend(count * 3)?;
                    vec![[0.0; 3]; count]
                }
            };
            targets.push(rows);
        }

        let point_id = match primitive.get(&Semantic::Extras("POINT_ID".into())) {
            Some(table) => {
                let ids = self.table(&table, 1)?;
                // They are written back as 32 bit reals, which hold whole numbers exactly up to 2^24.
                let whole = ids
                    .iter()
                    .all(|&x| x >= 0.0 && x <= f64::from(1 << 24) && x.fract() == 0.0);
                let kept = ids.len() == count && whole;
                if !kept {
                    *self
                        .notes
                        .entry("point numbers that cannot be kept are replaced".into())
                        .or_default() += 1;
                }
                kept.then(|| ids.iter().map(|&x| x as u32).collect())
            }
            None => None,
        };

        let corners: Vec<u32> = match primitive.indices() {
            None => {
                self.spend(count)?;
                (0..count as u32).collect()
            }
            Some(table) => {
                let numbers = self.table(&table, 1)?;
                if numbers.iter().any(|&v| v < 0.0 || v >= count as f64) {
                    return Err("a face has a point that is not there".into());
                }
                numbers.into_iter().map(|v| v as u32).collect()
            }
        };
        let triangles = match primitive.mode() {
            // In a strip every second one is wound the other way.
            Mode::TriangleStrip => corners
                .windows(3)
                .enumerate()
                .map(|(k, w)| [w[k % 2], w[1 - k % 2], w[2]])
                .filter(|[a, b, c]| a != b && b != c && c != a)
                .collect(),
            Mode::TriangleFan => corners
                .windows(2)
                .skip(1)
                .map(|w| [corners[0], w[0], w[1]])
                .collect(),
            _ => corners.as_chunks::<3>().0.to_vec(),
        };
        Ok(Raw {
            at: primitive.index(),
            material: primitive.material().index(),
            co,
            normal,
            uvs,
            colors,
            joints: bound,
            targets,
            point_id,
            triangles,
        })
    }

    // endregion: meshes
}

// --------------------------------------------------------------------------------
/// The numbers with each only once: the first that has one keeps it, the
/// others get the next free ones. Also how many got new ones.
// --------------------------------------------------------------------------------
fn one_each(mut ids: Vec<u32>) -> (Vec<u32>, usize) {
    let mut next = ids.iter().max().map_or(0, |&id| id + 1);
    let mut taken = HashSet::new();
    let mut again = 0;
    for id in &mut ids {
        if !taken.insert(*id) {
            *id = next;
            next += 1;
            again += 1;
        }
    }
    (ids, again)
}

// region: checks

// --------------------------------------------------------------------------------
/// Every number by which one thing names another has to name something that is
/// there: the library follows them without looking.
// --------------------------------------------------------------------------------
fn check(root: &Root) -> Result<(), String> {
    fn there<T>(index: Index<T>, list: &[T], what: &str) -> Result<(), String> {
        match index.value() < list.len() {
            true => Ok(()),
            false => Err(format!("it names a {what} that is not there")),
        }
    }

    for scene in &root.scenes {
        for &node in &scene.nodes {
            there(node, &root.nodes, "node")?;
        }
    }
    for node in &root.nodes {
        for &child in node.children.iter().flatten() {
            there(child, &root.nodes, "node")?;
        }
        if let Some(mesh) = node.mesh {
            there(mesh, &root.meshes, "mesh")?;
        }
        if let Some(skin) = node.skin {
            there(skin, &root.skins, "skin")?;
        }
    }
    for primitive in root.meshes.iter().flat_map(|mesh| &mesh.primitives) {
        if matches!(primitive.mode, Checked::Invalid) {
            return Err("a primitive has a mode that is not read".into());
        }
        let targets = primitive.targets.iter().flatten();
        let targets =
            targets.flat_map(|target| [target.positions, target.normals, target.tangents]);
        let tables = primitive.attributes.values().copied();
        for table in tables.chain(primitive.indices).chain(targets.flatten()) {
            there(table, &root.accessors, "accessor")?;
        }
        if let Some(material) = primitive.material {
            there(material, &root.materials, "material")?;
        }
    }
    for skin in &root.skins {
        for &joint in &skin.joints {
            there(joint, &root.nodes, "node")?;
        }
        if let Some(table) = skin.inverse_bind_matrices {
            there(table, &root.accessors, "accessor")?;
        }
    }
    Ok(())
}

// --------------------------------------------------------------------------------
/// That `count` elements of `size` bytes lie inside a view and the data, and
/// how far apart they are.
// --------------------------------------------------------------------------------
fn lies_inside(
    root: &Root,
    data: usize,
    view: Index<gltf::json::buffer::View>,
    offset: u64,
    count: u64,
    size: u64,
) -> Result<usize, String> {
    let view = root
        .buffer_views
        .get(view.value())
        .ok_or("it names a buffer view that is not there")?;
    // All data is one buffer here; a table elsewhere would be read from the wrong place.
    if view.buffer.value() != 0 || root.buffers.is_empty() {
        return Err("a table lies in another buffer; export it as one .glb".into());
    }

    let outside = || "a table of numbers reaches outside the data".to_string();
    let length = view.byte_length.0;
    let start = view.byte_offset.map_or(0, |offset| offset.0);
    start
        .checked_add(length)
        .filter(|&end| end <= data as u64)
        .ok_or_else(outside)?;

    let stride = view.byte_stride.map(|stride| stride.0 as u64);
    let stride = stride.filter(|&stride| stride != 0).unwrap_or(size);
    if stride < size {
        return Err("the elements of a table overlap".into());
    }
    (count - 1)
        .checked_mul(stride)
        .and_then(|last| last.checked_add(offset)?.checked_add(size))
        .filter(|&needed| needed <= length)
        .ok_or_else(outside)?;
    Ok(stride as usize)
}

// endregion: checks

// region: accessors

// --------------------------------------------------------------------------------
/// All numbers of an accessor, and how many make one element. The file
/// and the data may be written further while this reads from them.
// --------------------------------------------------------------------------------
pub(super) fn accessor(
    document: &Document,
    binary: &[u8],
    number: usize,
) -> Result<(Vec<f64>, usize), String> {
    let root = document.as_json();
    let (table, json) = document
        .accessors()
        .nth(number)
        .zip(root.accessors.get(number))
        .ok_or("it names a accessor that is not there")?;
    let width = match json.type_ {
        Checked::Valid(Type::Scalar) => 1,
        Checked::Valid(Type::Vec2) => 2,
        Checked::Valid(Type::Vec3) => 3,
        Checked::Valid(Type::Vec4) => 4,
        Checked::Valid(Type::Mat4) => 16,
        _ => return Err("an accessor has a type that is not read".into()),
    };
    let Checked::Valid(GenericComponentType(kind)) = json.component_type else {
        return Err("an accessor has a component type that is not read".into());
    };

    let count = json.count.0;
    let total = usize::try_from(count)
        .ok()
        .and_then(|count| count.checked_mul(width))
        .filter(|&total| total <= binary.len().max(1) * 4 + (1 << 20))
        .ok_or("an accessor is too large for the file")?;
    if total == 0 {
        return Ok((Vec::new(), width));
    }

    let size = (kind.size() * width) as u64;
    if let Some(view) = json.buffer_view {
        let offset = json.byte_offset.map_or(0, |offset| offset.0);
        lies_inside(root, binary.len(), view, offset, count, size)?;
    }
    if let Some(sparse) = &json.sparse {
        let many = sparse.count.0;
        if many == 0 || many > count {
            return Err("a sparse accessor changes none of its elements, or too many".into());
        }
        let Checked::Valid(IndexComponentType(index)) = sparse.indices.component_type else {
            return Err("a sparse accessor has a component type that is not read".into());
        };
        if !matches!(
            index,
            ComponentType::U8 | ComponentType::U16 | ComponentType::U32
        ) {
            return Err("a sparse accessor has a component type that is not read".into());
        }

        let (indices, values) = (&sparse.indices, &sparse.values);
        let offset = indices.byte_offset.0;
        let step = lies_inside(
            root,
            binary.len(),
            indices.buffer_view,
            offset,
            many,
            index.size() as u64,
        )?;
        lies_inside(
            root,
            binary.len(),
            values.buffer_view,
            values.byte_offset.0,
            many,
            size,
        )?;

        // The library passes over an element that does not come in its turn, without a word.
        let view = &root.buffer_views[indices.buffer_view.value()];
        let start = view.byte_offset.map_or(0, |offset| offset.0) as usize + offset as usize;
        let data = &binary[start..start + (many as usize - 1) * step + index.size()];
        let in_order: Vec<u32> = match index {
            ComponentType::U8 => ItemIter::<u8>::new(data, step).map(u32::from).collect(),
            ComponentType::U16 => ItemIter::<u16>::new(data, step).map(u32::from).collect(),
            _ => ItemIter::<u32>::new(data, step).collect(),
        };
        if !in_order.is_sorted_by(|a, b| a < b)
            || in_order.last().is_some_and(|&at| u64::from(at) >= count)
        {
            return Err(
                "a sparse accessor names its elements out of order, or one that is not there"
                    .into(),
            );
        }
    }

    // A table without a view is all zeros, which the library says by giving nothing.
    let mut out = match json.buffer_view.is_none() && json.sparse.is_none() {
        true => vec![0.0; total],
        false => {
            let numbers = match kind {
                ComponentType::I8 => numbers::<i8>(table, binary, width),
                ComponentType::U8 => numbers::<u8>(table, binary, width),
                ComponentType::I16 => numbers::<i16>(table, binary, width),
                ComponentType::U16 => numbers::<u16>(table, binary, width),
                ComponentType::U32 => numbers::<u32>(table, binary, width),
                ComponentType::F32 => numbers::<f32>(table, binary, width),
            };
            numbers
                .filter(|numbers| numbers.len() == total)
                .ok_or("a table of numbers reaches outside the data")?
        }
    };
    let full = match kind {
        ComponentType::I8 => Some(127.0),
        ComponentType::U8 => Some(255.0),
        ComponentType::I16 => Some(32767.0),
        ComponentType::U16 => Some(65535.0),
        ComponentType::U32 | ComponentType::F32 => None,
    };
    if let Some(full) = full.filter(|_| json.normalized) {
        out.iter_mut().for_each(|x| *x = (*x / full).max(-1.0));
    }
    if out.iter().any(|x| !x.is_finite()) {
        return Err("a number in it is not finite".into());
    }
    Ok((out, width))
}

// ----------------------------------------------------------------------
/// The numbers as the library reads them. Only for a table that was
/// checked to lie inside the data.
// ----------------------------------------------------------------------
fn numbers<C: Item + Copy + Into<f64>>(
    table: Accessor,
    data: &[u8],
    width: usize,
) -> Option<Vec<f64>> {
    let get = move |_: gltf::Buffer| Some(data);
    Some(match width {
        1 => Iter::<C>::new(table, get)?.map(Into::into).collect(),
        2 => Iter::<[C; 2]>::new(table, get)?
            .flatten()
            .map(Into::into)
            .collect(),
        3 => Iter::<[C; 3]>::new(table, get)?
            .flatten()
            .map(Into::into)
            .collect(),
        4 => Iter::<[C; 4]>::new(table, get)?
            .flatten()
            .map(Into::into)
            .collect(),
        _ => Iter::<[[C; 4]; 4]>::new(table, get)?
            .flatten()
            .flatten()
            .map(Into::into)
            .collect(),
    })
}

// endregion: accessors

// ============================================================
/// What a primitive holds, as it stands in the file.
// ============================================================
struct Raw {
    at: usize,
    material: Option<usize>,
    co: Vec<[f64; 3]>,
    normal: Option<Vec<[f32; 3]>>,
    uvs: Vec<Vec<[f32; 2]>>,
    colors: Vec<Vec<[f32; 4]>>,
    joints: Vec<(Vec<i32>, Vec<f32>)>,
    targets: Vec<Vec<[f32; 3]>>,
    point_id: Option<Vec<u32>>,
    triangles: Vec<[u32; 3]>,
}

impl Raw {
    // Puts each point where the bones that it follows hold it, by how much it follows which; one that
    // follows none stays. A triangle that the pose mirrors is turned, so that it looks the same way out.
    fn pose(&mut self, bones: &[Matrix]) {
        let mut mirrored = vec![false; self.co.len()];
        for (v, co) in self.co.iter_mut().enumerate() {
            let mut held = [0.0; 16];
            let mut whole = 0.0;
            for (joints, weights) in &self.joints {
                for k in v * 4..v * 4 + 4 {
                    let bone = usize::try_from(joints[k]).ok().and_then(|at| bones.get(at));
                    let weight = f64::from(weights[k]);
                    if let Some(bone) = bone.filter(|_| weight > 0.0) {
                        held.iter_mut()
                            .zip(bone)
                            .for_each(|(held, x)| *held += x * weight);
                        whole += weight;
                    }
                }
            }
            if whole <= 0.0 {
                continue;
            }

            let [x, y, z] = *co;
            let [a, b, c, t] = [0, 4, 8, 12].map(|at| [0, 1, 2].map(|i| held[at + i] / whole));
            *co = [0, 1, 2].map(|i| a[i] * x + b[i] * y + c[i] * z + t[i]);
            mirrored[v] = dot(a, cross(b, c)) < 0.0;
        }
        for triangle in &mut self.triangles {
            if mirrored[triangle[0] as usize] {
                triangle.swap(1, 2);
            }
        }
    }

    fn bend(&mut self, shear: Shear) {
        for co in &mut self.co {
            *co = shear.apply(*co);
        }
        for normal in self.normal.iter_mut().flatten() {
            *normal = shear.turn(*normal);
        }
        for delta in self.targets.iter_mut().flatten() {
            *delta = shear.apply(delta.map(f64::from)).map(|x| x as f32);
        }
    }
}

// ------------------------------------------------------------
/// `UVMap`, `UVMap.001` and so on.
// ------------------------------------------------------------
pub(super) fn set_name(first: &str, set: usize) -> String {
    match set {
        0 => first.into(),
        _ => format!("{first}.{set:03}"),
    }
}

pub(super) fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value[name].as_array().map_or(&[], Vec::as_slice)
}

fn index(value: &Value, count: usize, what: &str) -> Result<usize, String> {
    value
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .filter(|&n| n < count)
        .ok_or_else(|| format!("it names a {what} that is not there"))
}

// --------------------------------------------------------------------------------
/// The place of a node, turned to Z up, the shear it does not hold, and
/// whether a shear was lost. `bound` stands for the transform of the node, and
/// `above` is the shear of the node it hangs under.
// --------------------------------------------------------------------------------
fn place(
    transform: Transform,
    bound: Option<Matrix>,
    above: Option<Shear>,
    scale: f64,
) -> (Place, Option<Shear>, bool) {
    // A move, a turn and a size under a place that holds all are taken as they are.
    if let (
        None,
        None,
        &Transform::Decomposed {
            translation,
            rotation,
            scale: size,
        },
    ) = (bound, above, &transform)
    {
        let wide = |numbers: &[f32]| numbers.iter().map(|&x| f64::from(x)).collect::<Vec<_>>();
        let place = placed(&wide(&translation), &wide(&rotation), &wide(&size), scale);
        return (place, None, false);
    }

    let mut matrix = bound.unwrap_or_else(|| local(transform));
    if let Some(above) = above {
        for column in matrix.as_chunks_mut::<4>().0 {
            let [x, y, z, w] = *column;
            let [x, y, z] = above.apply([x, y, z]);
            *column = [x, y, z, w];
        }
    }
    let (t, r, s, shear, lost) = apart(&matrix);
    (placed(&t, &r, &s, scale), shear, lost)
}

// ----------------------------------------------------------------------
/// A move, a turn and a size with Y up, as a place with Z up.
// ----------------------------------------------------------------------
fn placed(t: &[f64], r: &[f64], s: &[f64], scale: f64) -> Place {
    let [x, y, z] = z_up([r[0], r[1], r[2]]);
    Place {
        translation: z_up([t[0], t[1], t[2]]).map(|x| x * scale),
        rotation: [x, y, z, r[3]],
        scale: [s[0], s[2], s[1]],
    }
}

// ============================================================
/// A 4 by 4 matrix, column by column.
// ============================================================
pub(super) type Matrix = [f64; 16];

const IDENTITY: Matrix = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

fn multiply(a: &Matrix, b: &Matrix) -> Matrix {
    let mut out = [0.0; 16];
    for (at, out) in out.iter_mut().enumerate() {
        let (column, row) = (at / 4, at % 4);
        *out = (0..4).map(|i| a[i * 4 + row] * b[column * 4 + i]).sum();
    }
    out
}

// --------------------------------------------------------------------------------
/// The way back of a matrix that moves, turns, sizes and shears; None
/// where it flattens.
// --------------------------------------------------------------------------------
fn inverse(m: &Matrix) -> Option<Matrix> {
    let [a, b, c, t] = [0, 4, 8, 12].map(|at| [m[at], m[at + 1], m[at + 2]]);
    let rows = [cross(b, c), cross(c, a), cross(a, b)];
    let det = dot(a, rows[0]);
    let size: f64 = [a, b, c].map(|v| dot(v, v).sqrt()).into_iter().product();
    if det.abs() <= 1e-9 * size {
        return None;
    }

    let mut out = IDENTITY;
    for (row, way) in rows.into_iter().enumerate() {
        let way = way.map(|x| x / det);
        for column in 0..3 {
            out[column * 4 + row] = way[column];
        }
        out[12 + row] = -dot(way, t);
    }

    Some(out)
}

// ------------------------------------------------------------
/// The matrix of a node in the node above it.
// ------------------------------------------------------------
fn composed(t: &[f64], r: &[f64], s: &[f64]) -> Matrix {
    let (x, y, z, w) = (r[0], r[1], r[2], r[3]);
    let turn = [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y + w * z),
            2.0 * (x * z - w * y),
        ],
        [
            2.0 * (x * y - w * z),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z + w * x),
        ],
        [
            2.0 * (x * z + w * y),
            2.0 * (y * z - w * x),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ];
    let mut out = IDENTITY;
    for column in 0..3 {
        for row in 0..3 {
            out[column * 4 + row] = turn[column][row] * s[column];
        }
        out[12 + column] = t[column];
    }
    out
}

// The same for a node as the library read it.
fn local(transform: Transform) -> Matrix {
    let wide = |numbers: &[f32]| numbers.iter().map(|&x| f64::from(x)).collect::<Vec<_>>();
    match transform {
        Transform::Matrix { matrix } => {
            let mut out = IDENTITY;
            out.copy_from_slice(&wide(matrix.as_flattened()));
            out
        }
        Transform::Decomposed {
            translation,
            rotation,
            scale,
        } => composed(&wide(&translation), &wide(&rotation), &wide(&scale)),
    }
}

// And for a node of a description that is being written.
fn own_matrix(node: &Value) -> Matrix {
    let numbers = |name: &str| -> Vec<f64> {
        let found = node[name].as_array().into_iter().flatten();
        found.filter_map(Value::as_f64).collect()
    };
    if let Ok(matrix) = Matrix::try_from(numbers("matrix")) {
        return matrix;
    }

    let or = |name: &str, other: &[f64]| match numbers(name) {
        found if found.len() == other.len() => found,
        _ => other.to_vec(),
    };
    composed(
        &or("translation", &[0.0; 3]),
        &or("rotation", &[0.0, 0.0, 0.0, 1.0]),
        &or("scale", &[1.0; 3]),
    )
}

// --------------------------------------------------------------------------------
/// The matrix of every node in the file, from its own and those of the
/// nodes above it.
// --------------------------------------------------------------------------------
fn chained(locals: &[Matrix], children: &[Vec<usize>]) -> Result<Vec<Matrix>, String> {
    let mut above = vec![None; locals.len()];
    for (at, below) in children.iter().enumerate() {
        for &child in below {
            above[child] = Some(at);
        }
    }

    // From the top down, each node once.
    let mut out = locals.to_vec();
    let mut done = vec![false; locals.len()];
    let mut open: Vec<usize> = (0..locals.len()).filter(|&n| above[n].is_none()).collect();
    while let Some(node) = open.pop() {
        done[node] = true;
        for &child in &children[node] {
            if above[child] == Some(node) && !done[child] {
                done[child] = true;
                out[child] = multiply(&out[node], &locals[child]);
                open.push(child);
            }
        }
    }
    match done.iter().position(|done| !done) {
        Some(node) => Err(format!("node {node} hangs under itself")),
        None => Ok(out),
    }
}

// ------------------------------------------------------------
/// The matrix of every node of a description.
// ------------------------------------------------------------
pub(super) fn worlds(json: &Value) -> Result<Vec<Matrix>, String> {
    let nodes = list(json, "nodes");
    let children = nodes
        .iter()
        .map(|node| {
            let below = node["children"].as_array().into_iter().flatten();
            below
                .map(|child| index(child, nodes.len(), "child node"))
                .collect()
        })
        .collect::<Result<Vec<Vec<_>>, String>>()?;
    let locals: Vec<Matrix> = nodes.iter().map(own_matrix).collect();
    chained(&locals, &children)
}

// --------------------------------------------------------------------------------
/// A matrix, column by column, as a move, a turn, a size and the shear that
/// goes before them. A matrix that also flattens keeps no shear, which the
/// last value says.
// --------------------------------------------------------------------------------
fn apart(m: &[f64]) -> (Vec<f64>, Vec<f64>, Vec<f64>, Option<Shear>, bool) {
    let column = |c: usize| [m[c * 4], m[c * 4 + 1], m[c * 4 + 2]];
    let length = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let mut scale = [length(column(0)), length(column(1)), length(column(2))];
    let [a, b, c] = [column(0), column(1), column(2)];
    if dot(a, cross(b, c)) < 0.0 {
        scale[0] = -scale[0];
    }
    let longest = scale.iter().fold(0.0f64, |longest, x| longest.max(x.abs()));
    let mut axes = [0, 1, 2].map(|i| {
        // A column without length has no direction, whatever rounding leaves in it.
        if scale[i].abs() <= longest * 1e-6 {
            return [0.0; 3];
        }
        column(i).map(|x| x / scale[i])
    });

    // Axes that are not at right angles to each other are sheared; the rounding of 32 bit reals is not.
    let sheared = [(0, 1), (0, 2), (1, 2)]
        .iter()
        .any(|&(i, j)| dot(axes[i], axes[j]).abs() > 1e-5);
    let flat = dot(axes[0], cross(axes[1], axes[2])).abs() < 1e-6;
    let mut shear = None;
    if sheared && !flat {
        let x = axes[0];
        let y = normalized(sub(b, x.map(|v| v * dot(x, b))));
        axes = [x, y, cross(x, y)];
        scale = [dot(x, a), dot(y, b), dot(axes[2], c)];
        shear = Some(Shear([
            dot(x, b) / scale[0],
            dot(x, c) / scale[0],
            dot(y, c) / scale[1],
        ]));
    }

    if flat {
        axes = squared(axes);
    }

    // The turn from its matrix; axes[c][r] is row r of column c.
    let e = |r: usize, c: usize| axes[c][r];
    let trace = e(0, 0) + e(1, 1) + e(2, 2);
    let q = if trace > 0.0 {
        let w = (1.0 + trace).sqrt() / 2.0;
        [
            (e(2, 1) - e(1, 2)) / (4.0 * w),
            (e(0, 2) - e(2, 0)) / (4.0 * w),
            (e(1, 0) - e(0, 1)) / (4.0 * w),
            w,
        ]
    } else {
        let i = (0..3)
            .max_by(|&i, &j| e(i, i).total_cmp(&e(j, j)))
            .unwrap_or(0);
        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
        let d = (1.0 + e(i, i) - e(j, j) - e(k, k)).max(0.0).sqrt() / 2.0;
        let mut q = [0.0; 4];
        q[i] = d;
        q[j] = (e(j, i) + e(i, j)) / (4.0 * d);
        q[k] = (e(k, i) + e(i, k)) / (4.0 * d);
        q[3] = (e(k, j) - e(j, k)) / (4.0 * d);
        q
    };
    let lost = sheared && flat;
    (m[12..15].to_vec(), q.to_vec(), scale.to_vec(), shear, lost)
}

// --------------------------------------------------------------------------------
/// Three axes at right angles for a matrix that flattens, which a turn can be
/// made of: its first that has a direction is kept, and the next that points
/// another way as far as it is at right angles to that one.
// --------------------------------------------------------------------------------
fn squared(axes: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let unit = |i: usize| {
        let mut out = [0.0; 3];
        out[i] = 1.0;
        out
    };
    let first = axes.iter().position(|&axis| axis != [0.0; 3]).unwrap_or(0);
    let u = match axes[first] == [0.0; 3] {
        true => unit(first),
        false => axes[first],
    };
    let (second, v) = [(first + 1) % 3, (first + 2) % 3]
        .into_iter()
        .find_map(|i| {
            let v = sub(axes[i], u.map(|x| x * dot(u, axes[i])));
            (dot(v, v) > 1e-10).then(|| (i, normalized(v)))
        })
        .unwrap_or_else(|| {
            // Any axis across the first will do.
            let across = match u[(first + 2) % 3].abs() < 0.9 {
                true => (first + 2) % 3,
                false => (first + 1) % 3,
            };
            ((first + 1) % 3, normalized(cross(unit(across), u)))
        });

    let mut out = [u; 3];
    out[second] = v;
    out[3 - first - second] = match second == (first + 1) % 3 {
        true => cross(u, v),
        false => cross(v, u),
    };
    out
}

// ------------------------------------------------------------
/// The name of a file that a URI stands for.
// ------------------------------------------------------------
fn unescaped(uri: &str) -> String {
    let mut out = Vec::with_capacity(uri.len());
    let mut rest = uri.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        let code = after
            .first_chunk::<2>()
            .filter(|two| first == b'%' && two.iter().all(u8::is_ascii_hexdigit))
            .and_then(|two| std::str::from_utf8(two).ok())
            .and_then(|two| u8::from_str_radix(two, 16).ok());
        out.push(code.unwrap_or(first));
        rest = match code {
            Some(_) => &after[2..],
            None => after,
        };
    }
    String::from_utf8_lossy(&out).into_owned()
}

// --------------------------------------------------------------------------------
/// The data of a .gltf, whose buffers stand beside it or in its text, as one.
// --------------------------------------------------------------------------------
fn joined_buffers(document: &Document, beside: Option<Beside>) -> Result<Vec<u8>, String> {
    let buffers: Vec<gltf::Buffer> = document.buffers().collect();
    let Some(beside) = beside.filter(|_| !buffers.is_empty()) else {
        return match buffers.is_empty() {
            true => Ok(Vec::new()),
            false => Err("its data is in another file; export it as one .glb".into()),
        };
    };
    match &buffers[..] {
        [buffer] => {
            let Source::Uri(uri) = buffer.source() else {
                return Err("a buffer has no data".into());
            };
            match uri.strip_prefix("data:") {
                Some(inline) => {
                    let text = inline
                        .split_once("base64,")
                        .ok_or("its data is not base64")?
                        .1;
                    base64(text)
                }
                None => beside(&unescaped(uri)),
            }
        }
        _ => Err("it has several buffers; export it as one .glb".into()),
    }
}

fn base64(text: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut bits, mut held) = (0u32, 0);
    for c in text
        .bytes()
        .filter(|&c| c != b'=' && !c.is_ascii_whitespace())
    {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err("its data is not base64".into()),
        };
        bits = (bits << 6) | u32::from(value);
        held += 6;
        if held >= 8 {
            held -= 8;
            out.push((bits >> held) as u8);
        }
    }
    Ok(out)
}
