/* BLOCK_HEADER_BEGIN =======================================================================
File    : reference.rs
Updated : 2026-12-31

# Description
The shapes that points are held on: the source, and the shape of the mesh itself.
========================================================================= BLOCK_HEADER_END */

use std::cell::OnceCell;

use modelique_mesh::mesh::Mesh;
use modelique_mesh::surface::{Hit, Joined, Surface, triangles};
use modelique_mesh::vec3::*;
use modelique_mesh::working::Working;

// Cells: a side of the source that looks the same way counts up to here. A point further off is hardly made after it.
pub(crate) const REACH: f64 = 2.0;

// Which shape each point is held on: the source, or, for loose points and without a source, the shape
// of the mesh itself: as it was opened, or as a command that changes shapes left it. A source that the mesh is still
// to be put on holds nothing.
pub(crate) struct Reference<'a> {
    mesh: &'a Mesh,
    shape: &'a [V3],
    reach: f64,
    own: OnceCell<Surface>,
    source: Option<Surface>,
    // The points that are said not to be held on the source.
    pub(crate) loose: Vec<bool>,
    // The points so far beside the source where it ends that it cannot have what they are a part of. They are held
    // on the shape of the mesh.
    past: Vec<bool>,
    // Whether there is a source that the mesh does not lie on yet.
    pub(crate) ahead: bool,
}

impl<'a> Reference<'a> {
    pub(crate) fn new(
        working: &'a Working,
        loose: Vec<bool>,
        size: &[f64],
        moving: &[bool],
    ) -> Reference<'a> {
        let (mesh, shape) = (&working.mesh, working.shape.as_slice());
        let reach = median(size) * REACH;
        let ahead = working.on_source() == Some(false);
        let source = working.kept_on().filter(|_| !ahead);
        let mut past = vec![false; mesh.count];
        let source = source.map(|source| {
            let surface = Surface::new(&source.co, source.main().iter().copied(), reach);
            let joined = Joined::new(&source.co, source.main().to_vec(), median(size));
            for v in (0..mesh.count).filter(|&v| moving[v] && !loose[v]) {
                past[v] =
                    joined.past(working.co[v], &surface.hit(working.co[v], ZERO)) > REACH * size[v];
            }
            surface
        });
        Reference {
            mesh,
            shape,
            reach,
            own: OnceCell::new(),
            source,
            loose,
            past,
            ahead,
        }
    }

    fn own(&self) -> &Surface {
        self.own.get_or_init(|| {
            let halves = self
                .mesh
                .faces
                .iter()
                .flat_map(|face| triangles(self.shape, face));
            Surface::new(self.shape, halves, self.reach)
        })
    }

    // How many points are beside the source where it ends.
    pub(crate) fn beside(&self) -> usize {
        self.past.iter().filter(|&&past| past).count()
    }

    // The source for a point that is held on it.
    fn source(&self, v: usize) -> Option<&Surface> {
        self.source
            .as_ref()
            .filter(|_| !self.loose[v] && !self.past[v])
    }

    // Place and normal on the shape point v is held on.
    pub(crate) fn nearest(&self, v: usize, point: V3, normal: V3) -> Hit {
        if let Some(source) = self.source(v) {
            let hit = source.hit(point, normal);
            if dot(hit.normal, normal) > 0.5 {
                return hit;
            }
        }
        self.own().hit(point, normal)
    }

    // How many of these places, given with how many cells they are from their shape, are too far from the source to
    // belong there.
    pub(crate) fn strangers(&self, apart: &[(usize, f64)]) -> usize {
        apart
            .iter()
            .filter(|&&(v, cells)| self.source(v).is_some() && cells > REACH)
            .count()
    }

    // How far the point is from its shape.
    pub(crate) fn apart(&self, v: usize, point: V3, normal: V3) -> f64 {
        match self.source(v) {
            Some(source) => source.hit(point, normal).distance,
            None => self.own().hit(point, normal).distance,
        }
    }
}
