/* BLOCK_HEADER_BEGIN =======================================================================
File    : mesh.rs
Updated : 2026-12-31

# Description
The arrays of one mesh: points, faces and everything that hangs on them.

# Notes and constraints
Faces keep their corners; nothing is cut into triangles. Points and faces have numbers that do not
change; their places in the arrays may, and are not told to the outside.
========================================================================= BLOCK_HEADER_END */

use std::collections::HashSet;

// ============================================================
/// What an attribute has one value for.
// ============================================================
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Domain {
    // ------------------------------------------------------------
    /// Each point.
    // ------------------------------------------------------------
    Point,

    // ------------------------------------------------------------
    /// Each edge of the edge list.
    // ------------------------------------------------------------
    Edge,

    // ------------------------------------------------------------
    /// Each face.
    // ------------------------------------------------------------
    Face,

    // ------------------------------------------------------------
    /// Each corner of each face.
    // ------------------------------------------------------------
    Corner,
}

// ================================================================================
/// How the values of an attribute are mixed where a new element comes
/// from several old ones.
// ================================================================================
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mix {
    // ------------------------------------------------------------
    /// In proportion to the shares.
    // ------------------------------------------------------------
    Linear,

    // --------------------------------------------------------------------------------
    /// In proportion, and then so that the values of one element sum to 1.
    // --------------------------------------------------------------------------------
    Normalized,

    // ------------------------------------------------------------
    /// Those of the old element with the largest share.
    // ------------------------------------------------------------
    Nearest,
}

// ============================================================
/// The values of an attribute.
// ============================================================
#[derive(Clone, PartialEq, Debug)]
pub enum Values {
    // ------------------------------------------------------------
    /// Real numbers.
    // ------------------------------------------------------------
    F32(Vec<f32>),

    // ------------------------------------------------------------
    /// Small whole numbers, such as colours.
    // ------------------------------------------------------------
    U8(Vec<u8>),

    // ------------------------------------------------------------
    /// Whole numbers.
    // ------------------------------------------------------------
    U16(Vec<u16>),

    // ------------------------------------------------------------
    /// Large whole numbers.
    // ------------------------------------------------------------
    U32(Vec<u32>),

    // ------------------------------------------------------------
    /// Switches.
    // ------------------------------------------------------------
    Bool(Vec<bool>),
}

// ============================================================
/// One array with a value for every element of a domain.
// ============================================================
#[derive(Clone, PartialEq, Debug)]
pub struct Attribute {
    // ------------------------------------------------------------
    /// What it is called.
    // ------------------------------------------------------------
    pub name: String,

    // ------------------------------------------------------------
    /// What has one value each.
    // ------------------------------------------------------------
    pub domain: Domain,

    // ------------------------------------------------------------
    /// How values are mixed.
    // ------------------------------------------------------------
    pub mix: Mix,

    // ------------------------------------------------------------
    /// How many numbers one value has.
    // ------------------------------------------------------------
    pub width: usize,

    // ------------------------------------------------------------
    /// `width` numbers for each element.
    // ------------------------------------------------------------
    pub values: Values,
}

// ================================================================================
/// One set of UV coordinates, `uv_<n>` in the work folder. (0, 0) is the
/// top left pixel of a picture and V runs down, as in glTF; a normal map
/// drawn for them has +Y up, as OpenGL has it. A reader of a format that
/// has V up turns V into 1 - V, and the writer turns it back.
// ================================================================================
#[derive(Clone, PartialEq, Debug)]
pub struct Uv {
    // ------------------------------------------------------------
    /// What it is called.
    // ------------------------------------------------------------
    pub name: String,

    // ------------------------------------------------------------
    /// A place for every corner.
    // ------------------------------------------------------------
    pub at: Vec<[f32; 2]>,
}

// ============================================================
/// Skin and vertex group weights of the points.
// ============================================================
#[derive(Clone, PartialEq, Debug)]
pub struct Weights {
    // ------------------------------------------------------------
    /// The names of the groups or bones.
    // ------------------------------------------------------------
    pub groups: Vec<String>,

    // ------------------------------------------------------------
    /// How many places each point has.
    // ------------------------------------------------------------
    pub width: usize,

    // ----------------------------------------------------------------------
    /// For each place of each point the number of its group, or -1
    /// for an empty place.
    // ----------------------------------------------------------------------
    pub joints: Vec<i32>,

    // ------------------------------------------------------------
    /// For each place of each point the weight.
    // ------------------------------------------------------------
    pub weights: Vec<f32>,
}

// ======================================================================
/// A shape key: how some points move away from their place.
// ======================================================================
#[derive(Clone, PartialEq, Debug)]
pub struct Shape {
    // ------------------------------------------------------------
    /// What it is called.
    // ------------------------------------------------------------
    pub name: String,

    // --------------------------------------------------------------------------------
    /// How much of the key the model shows by default, as the file it came
    /// from has it: 0 for none of the move, 1 for all of it.
    // --------------------------------------------------------------------------------
    pub value: f32,

    // ----------------------------------------------------------------------
    /// The points that move, as places in the arrays, in order.
    // ----------------------------------------------------------------------
    pub at: Vec<u32>,

    // ------------------------------------------------------------
    /// How far each of them moves.
    // ------------------------------------------------------------
    pub delta: Vec<[f32; 3]>,
}

// ============================================================
/// The arrays of one mesh.
// ============================================================
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Mesh {
    // ------------------------------------------------------------
    /// Where each point is, in metres, with Z up.
    // ------------------------------------------------------------
    pub co: Vec<[f64; 3]>,

    // ------------------------------------------------------------
    /// The number of each point.
    // ------------------------------------------------------------
    pub point_id: Vec<u32>,

    // ------------------------------------------------------------
    /// The number of each face.
    // ------------------------------------------------------------
    pub face_id: Vec<u32>,

    // ------------------------------------------------------------
    /// The points of all faces, one face after the other.
    // ------------------------------------------------------------
    pub corners: Vec<u32>,

    // ------------------------------------------------------------
    /// Where each face ends in `corners`.
    // ------------------------------------------------------------
    pub ends: Vec<u32>,

    // ------------------------------------------------------------
    /// The UV sets.
    // ------------------------------------------------------------
    pub uvs: Vec<Uv>,

    // ------------------------------------------------------------
    /// The normals that came with the model, for every corner.
    // ------------------------------------------------------------
    pub normal: Option<Vec<[f32; 3]>>,

    // ------------------------------------------------------------
    /// The edges, in the order of edge attributes.
    // ------------------------------------------------------------
    pub edges: Vec<[u32; 2]>,

    // ------------------------------------------------------------
    /// Every other value the mesh carries.
    // ------------------------------------------------------------
    pub attributes: Vec<Attribute>,

    // ------------------------------------------------------------
    /// The material slot of each face.
    // ------------------------------------------------------------
    pub slot: Vec<u16>,

    // ------------------------------------------------------------
    /// Whether each face is shaded smooth.
    // ------------------------------------------------------------
    pub smooth: Vec<bool>,

    // ------------------------------------------------------------
    /// Skin and vertex group weights.
    // ------------------------------------------------------------
    pub weights: Option<Weights>,

    // ------------------------------------------------------------
    /// Shape keys.
    // ------------------------------------------------------------
    pub shapes: Vec<Shape>,
}

impl Values {
    // ------------------------------------------------------------
    /// How many numbers there are.
    // ------------------------------------------------------------
    pub fn len(&self) -> usize {
        match self {
            Values::F32(values) => values.len(),
            Values::U8(values) => values.len(),
            Values::U16(values) => values.len(),
            Values::U32(values) => values.len(),
            Values::Bool(values) => values.len(),
        }
    }

    // ------------------------------------------------------------
    /// Whether there are no numbers.
    // ------------------------------------------------------------
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Mesh {
    // region: construction

    // ------------------------------------------------------------
    /// Points and faces alone, numbered in their order.
    // ------------------------------------------------------------
    pub fn new(co: Vec<[f64; 3]>, faces: &[Vec<u32>]) -> Mesh {
        let mut mesh = Mesh {
            point_id: (0..co.len() as u32).collect(),
            face_id: (0..faces.len() as u32).collect(),
            slot: vec![0; faces.len()],
            smooth: vec![false; faces.len()],
            co,
            ..Mesh::default()
        };
        for face in faces {
            mesh.corners.extend(face);
            mesh.ends.push(mesh.corners.len() as u32);
        }
        mesh
    }

    // endregion: construction

    // region: faces

    // ------------------------------------------------------------
    /// How many faces there are.
    // ------------------------------------------------------------
    pub fn faces(&self) -> usize {
        self.ends.len()
    }

    // ------------------------------------------------------------
    /// Where the corners of a face are in `corners`.
    // ------------------------------------------------------------
    pub fn span(&self, face: usize) -> std::ops::Range<usize> {
        let start = face
            .checked_sub(1)
            .map_or(0, |before| self.ends[before] as usize);
        start..self.ends[face] as usize
    }

    // ------------------------------------------------------------
    /// The points of a face.
    // ------------------------------------------------------------
    pub fn face(&self, face: usize) -> &[u32] {
        &self.corners[self.span(face)]
    }

    // endregion: faces

    // region: checks

    // ------------------------------------------------------------
    /// How many elements a domain has.
    // ------------------------------------------------------------
    pub fn count(&self, domain: Domain) -> usize {
        match domain {
            Domain::Point => self.co.len(),
            Domain::Edge => self.edges.len(),
            Domain::Face => self.faces(),
            Domain::Corner => self.corners.len(),
        }
    }

    // ----------------------------------------------------------------------
    /// Whether every length and every index is in order. What comes from
    /// a file is checked here before anything uses it.
    // ----------------------------------------------------------------------
    pub fn check(&self) -> Result<(), String> {
        self.check_faces()?;
        let points = self.co.len();

        unique("UV sets", self.uvs.iter().map(|uv| uv.name.as_str()))?;
        for uv in &self.uvs {
            sized(
                &format!("UV set {}", uv.name),
                uv.at.len(),
                self.corners.len(),
            )?;
            finite(&uv.name, uv.at.as_flattened())?;
        }
        if let Some(normal) = &self.normal {
            sized("normals", normal.len(), self.corners.len())?;
            finite("normals", normal.as_flattened())?;
        }

        let mut edges = HashSet::new();
        for &[a, b] in &self.edges {
            let inside = (a as usize) < points && (b as usize) < points;
            if !inside || a == b || !edges.insert((a.min(b), a.max(b))) {
                return Err(format!(
                    "the edge {a}-{b} is listed twice or does not join two points"
                ));
            }
        }

        unique(
            "attributes",
            self.attributes
                .iter()
                .map(|attribute| attribute.name.as_str()),
        )?;
        for attribute in &self.attributes {
            let name = format!("attribute {}", attribute.name);
            let count = self.count(attribute.domain);
            if attribute.width == 0 {
                return Err(format!("{name} has no width"));
            }

            sized(
                &name,
                attribute.values.len(),
                count.saturating_mul(attribute.width),
            )?;
            if let Values::F32(values) = &attribute.values {
                finite(&name, values)?;
            }
        }

        if let Some(weights) = &self.weights {
            let places = points.saturating_mul(weights.width);
            unique("vertex groups", weights.groups.iter().map(String::as_str))?;
            sized("joints", weights.joints.len(), places)?;
            sized("weights", weights.weights.len(), places)?;
            finite("weights", &weights.weights)?;
            let groups = weights.groups.len() as i64;
            if weights.width == 0
                || weights
                    .joints
                    .iter()
                    .any(|&joint| joint < -1 || i64::from(joint) >= groups)
            {
                return Err("a weight is for a vertex group that is not there".into());
            }
        }

        unique(
            "shape keys",
            self.shapes.iter().map(|shape| shape.name.as_str()),
        )?;
        for shape in &self.shapes {
            let name = format!("shape key {}", shape.name);
            let in_order = shape.at.windows(2).all(|pair| pair[0] < pair[1]);
            if !in_order || shape.at.last().is_some_and(|&last| last as usize >= points) {
                return Err(format!("{name} does not name points in their order"));
            }

            sized(&name, shape.delta.len(), shape.at.len())?;
            finite(&name, shape.delta.as_flattened())?;
            finite(&name, &[shape.value])?;
        }
        Ok(())
    }

    fn check_faces(&self) -> Result<(), String> {
        let points = self.co.len();
        if self.co.as_flattened().iter().any(|x| !x.is_finite()) {
            return Err("a point is not at a finite place".into());
        }

        sized("point numbers", self.point_id.len(), points)?;
        sized("face numbers", self.face_id.len(), self.faces())?;
        sized("material slots", self.slot.len(), self.faces())?;
        sized("smooth switches", self.smooth.len(), self.faces())?;
        for (what, ids) in [("points", &self.point_id), ("faces", &self.face_id)] {
            let mut seen = HashSet::with_capacity(ids.len());
            if let Some(id) = ids.iter().find(|&&id| !seen.insert(id)) {
                return Err(format!("two {what} have the number {id}"));
            }
        }

        let mut start = 0;
        for &end in &self.ends {
            if end < start + 3 || end as usize > self.corners.len() {
                return Err(
                    "a face has fewer than three corners or ends outside the corners".into(),
                );
            }
            start = end;
        }
        sized("corners", self.corners.len(), start as usize)?;
        match self.corners.iter().find(|&&point| point as usize >= points) {
            Some(point) => Err(format!("a face has the point {point}, which is not there")),
            None => Ok(()),
        }
    }

    // endregion: checks
}

fn sized(what: &str, found: usize, wanted: usize) -> Result<(), String> {
    match found == wanted {
        true => Ok(()),
        false => Err(format!(
            "there are {found} {what} where {wanted} are needed"
        )),
    }
}

fn finite(what: &str, values: &[f32]) -> Result<(), String> {
    match values.iter().all(|x| x.is_finite()) {
        true => Ok(()),
        false => Err(format!("{what}: a value is not finite")),
    }
}

fn unique<'a>(what: &str, mut names: impl Iterator<Item = &'a str>) -> Result<(), String> {
    let mut seen = HashSet::new();
    match names.find(|&name| name.is_empty() || !seen.insert(name)) {
        Some("") => Err(format!("one of the {what} has no name")),
        Some(name) => Err(format!("two {what} are named {name}")),
        None => Ok(()),
    }
}
