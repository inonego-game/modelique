/* BLOCK_HEADER_BEGIN =======================================================================
File    : area.rs
Updated : 2026-12-31

# Description
One selection with the rows around it that move along, or the whole mesh.
========================================================================= BLOCK_HEADER_END */

use modelique_mesh::mesh::steps;
use modelique_mesh::vec3::median;
use modelique_mesh::working::{Region, Working};

use crate::lines::{Flow, Run};
use crate::reference::Reference;

// Points no further apart than this part of the usual cell lie on one spot.
const LEAST: f64 = 1e-9;

pub(crate) struct Area<'a> {
    pub(crate) working: &'a Working,
    pub(crate) rim: Run<usize>,
    pub(crate) breaks: Vec<bool>,
    pub(crate) moving: Vec<bool>,
    // 0 in the selection, rising to 1 in the outermost row that moves with it.
    pub(crate) margin: Vec<f64>,
    pub(crate) flow: Flow,
    pub(crate) reference: Reference<'a>,
    pub(crate) size: Vec<f64>,
}

// The points that have all their faces in the regions, and their images.
fn within(working: &Working, regions: &[Region]) -> Vec<bool> {
    let mesh = &working.mesh;
    let mut inside = vec![false; mesh.faces.len()];
    regions
        .iter()
        .flat_map(|region| &region.faces)
        .for_each(|&f| inside[f] = true);
    let whole =
        |v: usize| !mesh.faces_of[v].is_empty() && mesh.faces_of[v].iter().all(|&f| inside[f]);
    (0..mesh.count)
        .map(|v| whole(v) || working.twins[v].is_some_and(whole))
        .collect()
}

impl<'a> Area<'a> {
    pub(crate) fn new(
        working: &'a Working,
        region: Option<&Region>,
        breaks: &[usize],
        loose: &[Region],
        rows: usize,
    ) -> Result<Area<'a>, String> {
        let mesh = &working.mesh;
        let mut moving =
            region.map_or_else(|| vec![true; mesh.count], |region| region.covers(mesh));
        let rim = region.map_or((Vec::new(), false), |region| {
            (region.rim.clone(), region.closed)
        });
        let rim = Run {
            items: rim.0,
            closed: rim.1,
        };
        // The halves share their unknowns, so a break holds on both.
        let mut cut = vec![false; mesh.count];
        for &v in breaks {
            cut[v] = true;
            if let Some(w) = working.twins[v].filter(|_| working.mirror.is_some()) {
                cut[w] = true;
            }
        }
        let mut margin = vec![0.0; mesh.count];
        for row in 1..=rows {
            let wider = mesh.spread(&moving);
            if wider == moving {
                break;
            }
            let fresh = (0..mesh.count).filter(|&v| wider[v] && !moving[v]);
            fresh.for_each(|v| margin[v] = row as f64 / rows as f64);
            moving = wider;
        }
        let inside = mesh.spread(&mesh.spread(&moving));
        let size = mesh.cell_size(&working.shape);
        let least = LEAST * median(&size);
        let spot: Vec<usize> = (0..mesh.count)
            .filter(|&v| moving[v] && size[v] <= least)
            .collect();
        if !spot.is_empty() {
            let listed = &spot[..spot.len().min(12)];
            return Err(format!(
                "points on one spot with all that are next to them: {} {listed:?}",
                spot.len()
            ));
        }
        let flow = Flow::new(mesh, &working.shape, &inside, &cut, &rim);
        let reference = Reference::new(working, within(working, loose), &size, &moving);
        Ok(Area {
            working,
            rim,
            breaks: cut,
            moving,
            margin,
            flow,
            reference,
            size,
        })
    }

    // Whether nothing but a lock can keep the point: it moves along, and is on a line that goes on there.
    pub(crate) fn goes(&self, v: usize) -> bool {
        let mesh = &self.working.mesh;
        self.moving[v] && !self.breaks[v] && !mesh.boundary[v] && !mesh.faces_of[v].is_empty()
    }

    // The points that are free to move.
    pub(crate) fn free(&self) -> Vec<usize> {
        let free = |&v: &usize| self.goes(v) && !self.working.held[v];
        (0..self.moving.len()).filter(free).collect()
    }

    // The rim from one break to the next.
    pub(crate) fn rim_pieces(&self) -> Vec<Run<usize>> {
        let n = self.rim.items.len();
        let mut at: Vec<usize> = (0..n).filter(|&i| self.breaks[self.rim.items[i]]).collect();
        if n == 0 || (self.rim.closed && at.is_empty()) {
            return if n == 0 {
                Vec::new()
            } else {
                vec![self.rim.clone()]
            };
        }
        if !self.rim.closed {
            at.extend([0, n - 1]);
            at.sort_unstable();
            at.dedup();
        }
        let piece = |(a, b): (usize, usize)| {
            let end = if b > a { b } else { b + n };
            Run {
                items: (a..=end).map(|i| self.rim.items[i % n]).collect(),
                closed: false,
            }
        };
        steps(&at, self.rim.closed).into_iter().map(piece).collect()
    }
}
