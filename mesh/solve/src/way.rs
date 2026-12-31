/* BLOCK_HEADER_BEGIN =======================================================================
File    : way.rs
Updated : 2026-12-31

# Description
The way of the points to where they shall lie, without breaking the mesh.

# Notes and constraints
Runs on the processor.
========================================================================= BLOCK_HEADER_END */

use modelique_mesh::faces::Faults;
use modelique_mesh::matrix::{ALL, scaled};
use modelique_mesh::mesh::Mesh;
use modelique_mesh::vec3::*;
use modelique_mesh::working::Working;

use crate::aim::{Aim, TURNS, Within};
use crate::card::Card;
use crate::system::System;

// How much more it counts that points lie beside each other as they shall than where they lie:
// where something is in the way, those around it give way too.
const TOGETHER: f64 = 10.0;
// Cells: how far the points go at once at most, as what is in each other's way changes on the way.
// A point that is left behind by more than this will not get there any more, and those around it
// only crumple if they go on.
const STRIDE: f64 = 2.0;

// Cells: how far a point may stay off its place before that is worth telling.
const OFF: f64 = 0.5;

// How many of the points left behind are named.
const SHOWN: usize = 6;

// ============================================================
/// How far the points came.
// ============================================================
pub struct Went {
    // ------------------------------------------------------------
    /// Where the points are.
    // ------------------------------------------------------------
    pub co: Vec<V3>,
    // The names of the points furthest behind, as many as are told.
    names: Vec<String>,
    // How much of the way they were taken. Less than 1 where some were left behind, or going on
    // took too much memory.
    share: f64,
    // Those that are not where they shall be on that part, with how many cells they are off, the
    // furthest first.
    behind: Vec<(usize, f64)>,
    // Why they ended there, or were not kept from running through each other at all, where that is
    // the memory.
    full: Option<String>,
}

impl Went {
    // --------------------------------------------------------------------------------
    /// What there is to say about it, with what to do where some were left
    /// behind.
    // --------------------------------------------------------------------------------
    pub fn said(&self, instead: &str) -> Option<String> {
        let behind = || {
            let named = self.names.iter().zip(&self.behind);
            let listed: Vec<String> = named
                .map(|(name, (_, off))| format!("{name} by {off:.1}"))
                .collect();
            listed.join(", ")
        };
        let off = self.behind.iter().filter(|(_, off)| *off > OFF).count();
        let share = 100.0 * self.share;
        match &self.full {
            Some(why) if self.share < 1.0 => Some(format!(
                "the points ended at {share:.0}% of their way: {why}"
            )),
            Some(why) => Some(format!(
                "the mesh was not kept from running through itself: {why}"
            )),
            None if self.share < 1.0 => Some(format!(
                "the points ended at {share:.0}% of their way, as the mesh would run through itself. Left behind, in \
                 cells: {}. {instead}",
                behind()
            )),
            None if off > 0 => Some(format!(
                "{off} points stopped more than {OFF} cells short of their place, or the mesh would run through \
                 itself there: {}",
                behind()
            )),
            None => None,
        }
    }
}

// --------------------------------------------------------------------------------
/// The places nearest to `to` that the points come to without running through
/// each other or turning faces over where they did not before. Only the points
/// of `moving` go, and of these the locked ones stay too.
// --------------------------------------------------------------------------------
pub fn toward(working: &Working, to: &[V3], moving: &[bool]) -> Went {
    let mesh = &working.mesh;
    let start = &working.co;
    // Both halves of a mirrored mesh go alike, so what they come to is measured against places that
    // are alike too.
    let mut to = working.mirrored(to.to_vec());
    (0..mesh.count)
        .filter(|&v| !moving[v])
        .for_each(|v| to[v] = start[v]);
    if whole(mesh, start, &to, moving) {
        return Went {
            co: to,
            names: Vec::new(),
            share: 1.0,
            behind: Vec::new(),
            full: None,
        };
    }
    let size = mesh.cell_size(&working.shape);
    let goes = |v: usize| moving[v] && !mesh.faces_of[v].is_empty() && !working.locked[v];
    let free: Vec<usize> = (0..mesh.count).filter(|&v| goes(v)).collect();
    let far = free
        .iter()
        .map(|&v| distance(start[v], to[v]) / size[v])
        .fold(0.0, f64::max);
    let strides = (far / STRIDE).ceil().max(1.0) as usize;
    let mut went = Went {
        co: start.clone(),
        names: Vec::new(),
        share: 0.0,
        behind: Vec::new(),
        full: None,
    };
    for stride in 1..=strides {
        let share = stride as f64 / strides as f64;
        let place = |v: usize| add(start[v], scale(sub(to[v], start[v]), share));
        let mut system = System::starting(working, &went.co, &free);
        for &v in &free {
            let cell = size[v].powi(2);
            system.relate(&[v], &[1.0], &scaled(&ALL, 1.0 / cell), place(v));
            // An edge between two of them counts once, as one to a point that stays does.
            for &w in mesh.neighbors[v].iter().filter(|&&w| v < w || !goes(w)) {
                system.relate(
                    &[v, w],
                    &[1.0, -1.0],
                    &scaled(&ALL, TOGETHER / cell),
                    sub(place(v), place(w)),
                );
            }
        }
        // Only at the end do they have to be as near as they get.
        let turns = if stride < strides { 1 } else { TURNS };
        let within = Within {
            working,
            size: &size,
            moving,
            opened: start,
            shapes: false,
            turns,
            card: &Card::Left,
        };
        let on = vec![None; system.points.len()];
        let reached = match within.reach(&Aim::new(system, 1.0, Vec::new(), on)) {
            Ok(reached) => reached,
            // What they came to so far is worth more than nothing, and so is a mesh that runs
            // through itself.
            Err(why) if stride > 1 => {
                went.full = Some(why);
                break;
            }
            Err(why) => {
                return Went {
                    co: to,
                    names: Vec::new(),
                    share: 1.0,
                    behind: Vec::new(),
                    full: Some(why),
                };
            }
        };
        let mut behind: Vec<(usize, f64)> = free
            .iter()
            .map(|&v| (v, distance(reached.co[v], place(v)) / size[v]))
            .collect();
        behind.sort_by(|a, b| b.1.total_cmp(&a.1));
        let left = behind.first().is_some_and(|(_, off)| *off > STRIDE);
        let names = behind
            .iter()
            .take(SHOWN)
            .map(|&(v, _)| working.name(v))
            .collect();
        went = Went {
            co: reached.co,
            names,
            share,
            behind,
            full: None,
        };
        if left {
            break;
        }
    }
    // What is on no face goes along as far.
    let bare = (0..mesh.count).filter(|&v| mesh.faces_of[v].is_empty() && !working.locked[v]);
    bare.for_each(|v| went.co[v] = add(start[v], scale(sub(to[v], start[v]), went.share)));
    went
}

// Whether nothing runs through itself or is turned over that was not before.
fn whole(mesh: &Mesh, before: &[V3], now: &[V3], moving: &[bool]) -> bool {
    let now = Faults::new(mesh, now, moving);
    if now.crossed.is_empty() && now.lapped.is_empty() && now.over.is_empty() {
        return true;
    }
    let before = Faults::new(mesh, before, moving);
    now.crossed.iter().all(|edge| before.crossed.contains(edge))
        && now.lapped.iter().all(|edge| before.lapped.contains(edge))
        && now.over.iter().all(|f| before.over.contains(f))
}
