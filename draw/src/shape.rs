/* BLOCK_HEADER_BEGIN =======================================================================
File    : shape.rs
Updated : 2026-12-31

# Description
The parts of a model that a picture shows, placed in the folder's space and cut into triangles,
with the way every corner looks and the frame its normal map is read in.

# Notes and constraints
Points, faces and corners of all shown parts are counted through, one part after the other. A table
leads from a triangle back to its face. Imported normals are used where there are any.
========================================================================= BLOCK_HEADER_END */

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use glam::{DMat3, DMat4, DQuat, DVec3, Vec3};
use modelique_mikktspace::{Face, tangents};

use modelique_core::formats::triangles;
use modelique_core::mesh::Mesh;
use modelique_core::model::{Model, Part};
use modelique_core::threads::shared;

// ============================================================
/// Where one part lies in the arrays of a shape.
// ============================================================
#[derive(Clone, Debug)]
pub struct Piece {
    // ------------------------------------------------------------
    /// The name of the part.
    // ------------------------------------------------------------
    pub name: String,

    // ------------------------------------------------------------
    /// Its points.
    // ------------------------------------------------------------
    pub points: Range<usize>,

    // ------------------------------------------------------------
    /// Its faces.
    // ------------------------------------------------------------
    pub faces: Range<usize>,

    // ------------------------------------------------------------
    /// From the part's own coordinates into the folder's.
    // ------------------------------------------------------------
    pub place: DMat4,
}

// ============================================================
/// What is drawn: the parts, ready for the card.
// ============================================================
#[derive(Clone, Debug, Default)]
pub struct Shape {
    // ------------------------------------------------------------
    /// Where each point is.
    // ------------------------------------------------------------
    pub points: Vec<DVec3>,

    // ------------------------------------------------------------
    /// The number of each point within its part.
    // ------------------------------------------------------------
    pub point_ids: Vec<u32>,

    // ------------------------------------------------------------
    /// The number of each face within its part.
    // ------------------------------------------------------------
    pub face_ids: Vec<u32>,

    // ------------------------------------------------------------
    /// The point of each corner.
    // ------------------------------------------------------------
    pub corners: Vec<u32>,

    // ------------------------------------------------------------
    /// Where each face ends in `corners`.
    // ------------------------------------------------------------
    pub ends: Vec<u32>,

    // ------------------------------------------------------------
    /// The way each corner looks.
    // ------------------------------------------------------------
    pub normals: Vec<Vec3>,

    // ----------------------------------------------------------------------
    /// The way each face looks as a whole, one for all its triangles.
    // ----------------------------------------------------------------------
    pub face_ways: Vec<Vec3>,

    // --------------------------------------------------------------------------------
    /// The place of each corner in the pictures, (0, 0) at the top left and
    /// v running down, as the folder holds it.
    // --------------------------------------------------------------------------------
    pub uvs: Vec<[f32; 2]>,

    // ----------------------------------------------------------------------
    /// The tangent of each corner and the way of the bitangent.
    // ----------------------------------------------------------------------
    pub tangents: Vec<[f32; 4]>,

    // ----------------------------------------------------------------------
    /// The material of each face, as a place in the list given.
    // ----------------------------------------------------------------------
    pub materials: Vec<usize>,

    // ------------------------------------------------------------
    /// Triangles as corners.
    // ------------------------------------------------------------
    pub triangles: Vec<[u32; 3]>,

    // ------------------------------------------------------------
    /// The face of each triangle.
    // ------------------------------------------------------------
    pub triangle_faces: Vec<u32>,

    // ------------------------------------------------------------
    /// The parts in order.
    // ------------------------------------------------------------
    pub pieces: Vec<Piece>,

    // --------------------------------------------------------------------------------
    /// The parts whose tangents could not be worked out, with the reason.
    // --------------------------------------------------------------------------------
    pub without_tangents: Vec<(String, modelique_mikktspace::Error)>,
}

// ======================================================================
/// A part that needs tangents, and where it lies in the shape.
// ======================================================================
struct Bumpy {
    name: String,
    faces: Range<usize>,
    corners: Range<usize>,
    mirrored: bool,
}

impl Shape {
    // region: Creation

    // --------------------------------------------------------------------------------
    /// The parts of the model that `shown` accepts. `material` gives the
    /// place of a material name in the list of materials and whether it has a
    /// normal map; None stands for a face without a material.
    // --------------------------------------------------------------------------------
    pub fn of(
        model: &Model,
        shown: impl Fn(&Part) -> bool,
        material: impl Fn(Option<&str>) -> (usize, bool),
    ) -> Shape {
        let mut shape = Shape::default();
        let parts = model
            .parts
            .iter()
            .filter(|part| shown(part) && !part.mesh.co.is_empty());

        let mut bumpy = Vec::new();

        for part in parts {
            let place = world(model, part);
            bumpy.extend(shape.add(&part.name, &part.mesh, place, |slot| {
                material(part.materials.get(usize::from(slot)).map(String::as_str))
            }));
        }

        shape.add_tangents(&bumpy);
        shape
    }

    // --------------------------------------------------------------------------------
    /// Adds bare faces under a name, such as those of the reference model.
    // --------------------------------------------------------------------------------
    pub fn add_bare(
        &mut self,
        name: &str,
        co: &[[f64; 3]],
        corners: &[u32],
        ends: &[u32],
        material: usize,
    ) {
        let mesh = Mesh {
            co: co.to_vec(),
            point_id: (0..co.len() as u32).collect(),
            face_id: (0..ends.len() as u32).collect(),
            corners: corners.to_vec(),
            ends: ends.to_vec(),
            slot: vec![0; ends.len()],
            smooth: vec![false; ends.len()],
            ..Mesh::default()
        };
        self.add(name, &mesh, DMat4::IDENTITY, |_| (material, false));
    }

    fn add(
        &mut self,
        name: &str,
        mesh: &Mesh,
        place: DMat4,
        material: impl Fn(u16) -> (usize, bool),
    ) -> Option<Bumpy> {
        let (first_point, first_face, first_corner) =
            (self.points.len(), self.ends.len(), self.corners.len());
        let linear = DMat3::from_mat4(place);
        // A mirrored place turns every face the other way around.
        let mirrored = linear.determinant() < 0.0;
        let turn = if mirrored { -1.0 } else { 1.0 };

        self.points.extend(
            mesh.co
                .iter()
                .map(|&p| place.transform_point3(DVec3::from_array(p))),
        );
        self.point_ids.extend_from_slice(&mesh.point_id);
        self.face_ids.extend_from_slice(&mesh.face_id);
        self.corners
            .extend(mesh.corners.iter().map(|&c| c + first_point as u32));
        self.ends
            .extend(mesh.ends.iter().map(|&e| e + first_corner as u32));
        self.uvs.resize(first_corner, [0.0; 2]);
        match mesh.uvs.first() {
            Some(uv) => self.uvs.extend_from_slice(&uv.at),
            None => self.uvs.resize(first_corner + mesh.corners.len(), [0.0; 2]),
        }

        // The faces of this part: the way each looks, its triangles and its material.
        let mut face_normals = Vec::with_capacity(mesh.ends.len());
        let mut wants_tangents = false;
        let mut at = Vec::new();

        for face in first_face..self.ends.len() {
            let range = self.face(face);
            at.clear();
            at.extend(range.clone().map(|c| self.points[self.corners[c] as usize]));
            face_normals.push((area_way(&at) * turn).normalize_or_zero());

            // The one rule for cutting faces, which exported files follow too.
            let points: &[[f64; 3]] = bytemuck::cast_slice(&self.points);
            for triangle in triangles(points, &self.corners[range.clone()]) {
                let [a, b, c] = triangle.map(|i| (range.start + i) as u32);
                self.triangles
                    .push(if mirrored { [a, c, b] } else { [a, b, c] });
                self.triangle_faces.push(face as u32);
            }

            let slot = mesh.slot.get(face - first_face).copied().unwrap_or(0);
            let (material, bumpy) = material(slot);
            self.materials.push(material);
            wants_tangents |= bumpy;
        }

        self.add_normals(mesh, linear, first_face, first_corner, &face_normals);
        self.face_ways
            .extend(face_normals.iter().map(|n| n.as_vec3()));
        self.pieces.push(Piece {
            name: name.to_string(),
            points: first_point..self.points.len(),
            faces: first_face..self.ends.len(),
            place,
        });

        self.tangents
            .resize(self.corners.len(), [1.0, 0.0, 0.0, 1.0]);
        wants_tangents.then(|| Bumpy {
            name: name.to_string(),
            faces: first_face..self.ends.len(),
            corners: first_corner..self.corners.len(),
            mirrored,
        })
    }

    // --------------------------------------------------------------------------------
    /// Works out the tangents of these parts, side by side as they do not
    /// touch each other.
    // --------------------------------------------------------------------------------
    fn add_tangents(&mut self, parts: &[Bumpy]) {
        let found = shared(parts, 1, |part, out| out.push(self.tangents_of(part)));

        for (part, found) in parts.iter().zip(found) {
            match found {
                Ok(found) => {
                    for (corner, tangent) in found {
                        self.tangents[corner] = tangent;
                    }
                }
                // A tangent of nothing says that there is none.
                Err(why) => {
                    self.tangents[part.corners.clone()].fill([0.0; 4]);
                    self.without_tangents.push((part.name.clone(), why));
                }
            }
        }
    }

    // ------------------------------------------------------------
    /// The corners of one part and their tangents.
    // ------------------------------------------------------------
    fn tangents_of(
        &self,
        part: &Bumpy,
    ) -> Result<Vec<(usize, [f32; 4])>, modelique_mikktspace::Error> {
        let (corners, first_corner) = (part.corners.clone(), part.corners.start);
        let mirrored = part.mirrored;
        // From a point of the part: single precision holds too little of a place far from the origin.
        let near = self.points[self.corners[first_corner] as usize];
        let places: Vec<[f32; 3]> = corners
            .clone()
            .map(|c| {
                (self.points[self.corners[c] as usize] - near)
                    .as_vec3()
                    .to_array()
            })
            .collect();
        let normals: Vec<[f32; 3]> = self.normals[corners.clone()]
            .iter()
            .map(|n| n.to_array())
            .collect();
        // With v turned upwards, so that +Y of a normal map points to the top of the picture.
        let uvs: Vec<[f32; 2]> = self.uvs[corners]
            .iter()
            .map(|&[u, v]| [u, 1.0 - v])
            .collect();

        // Triangles and quads go in as they are, larger faces as their triangles.
        let local = |corner: u32| corner - first_corner as u32;
        let mut faces = Vec::new();

        for face in part.faces.clone() {
            let corners = self.face(face);
            let start = local(corners.start as u32);
            // Going round the other way, like the triangles of a mirrored part, or the bitangent turns back.
            let at = |n: u32| {
                start
                    + if mirrored {
                        (corners.len() as u32 - n) % corners.len() as u32
                    } else {
                        n
                    }
            };

            match corners.len() {
                3 => faces.push(Face::Triangle([at(0), at(1), at(2)])),
                4 => faces.push(Face::Quad([at(0), at(1), at(2), at(3)])),
                _ => {}
            }
        }

        if part.faces.clone().any(|face| self.face(face).len() > 4) {
            for (triangle, &face) in self.triangles.iter().zip(&self.triangle_faces) {
                let face = face as usize;

                if part.faces.contains(&face) && self.face(face).len() > 4 {
                    faces.push(Face::Triangle(triangle.map(local)));
                }
            }
        }

        let found = tangents(&places, &normals, &uvs, &faces)?;
        let order = faces.iter().flat_map(Face::corners);
        Ok(order
            .map(|&corner| first_corner + corner as usize)
            .zip(found)
            .collect())
    }

    fn add_normals(
        &mut self,
        mesh: &Mesh,
        linear: DMat3,
        first_face: usize,
        first_corner: usize,
        face_normals: &[DVec3],
    ) {
        if let Some(given) = &mesh.normal {
            let turned = linear.inverse().transpose();
            self.normals.extend(given.iter().map(|&n| {
                (turned * Vec3::from_array(n).as_dvec3())
                    .normalize_or_zero()
                    .as_vec3()
            }));
            return;
        }

        // At a point of smooth faces, each of them counts by its angle there.
        let mut around = vec![DVec3::ZERO; mesh.co.len()];
        for (at, &normal) in face_normals.iter().enumerate() {
            if !mesh.smooth.get(at).copied().unwrap_or(false) {
                continue;
            }

            let range = self.face(first_face + at);
            for corner in range.clone() {
                let step = |to: usize| {
                    let here = self.points[self.corners[corner] as usize];
                    let there = self.points[self.corners
                        [range.start + (corner - range.start + to) % range.len()]
                        as usize];
                    (there - here).normalize_or_zero()
                };
                let angle = step(1).dot(step(range.len() - 1)).clamp(-1.0, 1.0).acos();
                around[mesh.corners[corner - first_corner] as usize] += normal * angle;
            }
        }

        for (at, &normal) in face_normals.iter().enumerate() {
            let smooth = mesh.smooth.get(at).copied().unwrap_or(false);
            for corner in self.face(first_face + at) {
                let way = if smooth {
                    around[mesh.corners[corner - first_corner] as usize].normalize_or_zero()
                } else {
                    normal
                };
                self.normals.push(way.as_vec3());
            }
        }
    }

    // endregion: Creation

    // region: Reading

    // ------------------------------------------------------------
    /// The corners of a face.
    // ------------------------------------------------------------
    pub fn face(&self, face: usize) -> Range<usize> {
        let start = match face {
            0 => 0,
            _ => self.ends[face - 1] as usize,
        };
        start..self.ends[face] as usize
    }

    // ------------------------------------------------------------
    /// The edges of the faces, each once, as points.
    // ------------------------------------------------------------
    pub fn edges(&self, faces: Range<usize>) -> Vec<[u32; 2]> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();

        for face in faces {
            let range = self.face(face);
            for corner in range.clone() {
                let next = if corner + 1 == range.end {
                    range.start
                } else {
                    corner + 1
                };
                let (a, b) = (self.corners[corner], self.corners[next]);
                let edge = [a.min(b), a.max(b)];

                if seen.insert(edge) {
                    out.push(edge);
                }
            }
        }

        out
    }

    // ------------------------------------------------------------
    /// The places of the points of a part by their numbers.
    // ------------------------------------------------------------
    pub fn points_by_number(&self, piece: &Piece) -> HashMap<u32, usize> {
        piece
            .points
            .clone()
            .map(|at| (self.point_ids[at], at))
            .collect()
    }

    // ------------------------------------------------------------
    /// The median length of an edge, or 0 where there is none.
    // ------------------------------------------------------------
    pub fn edge_length(&self) -> f64 {
        let mut lengths: Vec<f64> = self
            .edges(0..self.ends.len())
            .iter()
            .map(|&[a, b]| self.points[a as usize].distance(self.points[b as usize]))
            .collect();

        if lengths.is_empty() {
            return 0.0;
        }

        let middle = lengths.len() / 2;
        *lengths.select_nth_unstable_by(middle, f64::total_cmp).1
    }

    // endregion: Reading
}

// --------------------------------------------------------------------------------
/// Twice the area of a face as a vector along its normal, by Newell's
/// way, which also holds for faces that are not flat. Counted from the first
/// corner: far from the origin, products of the places themselves lose a
/// small face in their rounding.
// --------------------------------------------------------------------------------
fn area_way(corners: &[DVec3]) -> DVec3 {
    let first = corners.first().copied().unwrap_or_default();
    corners
        .windows(2)
        .map(|pair| (pair[0] - first).cross(pair[1] - first))
        .sum()
}

// --------------------------------------------------------------------------------
/// From a part's own coordinates into the folder's, through the parts it
/// hangs under.
// --------------------------------------------------------------------------------
fn world(model: &Model, part: &Part) -> DMat4 {
    let own = |part: &Part| {
        let place = &part.place;
        DMat4::from_scale_rotation_translation(
            DVec3::from_array(place.scale),
            DQuat::from_array(place.rotation).normalize(),
            DVec3::from_array(place.translation),
        )
    };
    let mut out = own(part);
    let mut above = part.parent;

    // The model was checked, so this ends.
    while let Some(parent) = above.and_then(|id| model.part(id)) {
        out = own(parent) * out;
        above = parent.parent;
    }

    out
}
