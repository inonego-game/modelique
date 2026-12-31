/* BLOCK_HEADER_BEGIN =======================================================================
File    : agree.rs
Updated : 2026-12-31

# Description
The graphics card and the processor on the same small problems: two sheets of which one is sent
through the other, and a point sent past its neighbours. Both have to keep the mesh whole and come
to nearly the same places.

# Notes and constraints
The card is used through Vulkan only. A computer without such a card can set
MODELIQUE_SKIP_GPU_TESTS=1.
========================================================================= BLOCK_HEADER_END */

use std::fs;
use std::path::Path;

use modelique_core::folder::Folder;
use modelique_core::mesh::Mesh;
use modelique_core::model::Model;
use modelique_core::symmetry::{Axis, Plane};
use modelique_gpu::Api;
use modelique_mesh::faces::Faults;
use modelique_mesh::matrix::{ALL, scaled};
use modelique_mesh::vec3::{V3, distance, sub};
use modelique_mesh::working::{Choice, Working};
use modelique_mesh_solve::aim::{Aim, Rail, Reached, TURNS, Within};
use modelique_mesh_solve::card::Card;
use modelique_mesh_solve::system::System;

#[path = "../../../gpu/tests/skip/mod.rs"]
mod skip;

// How many quads a side of a sheet has; a quad is one cell.
const QUADS: usize = 12;
const SIDE: usize = QUADS + 1;

// Sheets of quads across x = 0, one above the other at these heights.
fn sheets(name: &str, heights: &[f64], mirrored: bool) -> Working {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    if root.exists() {
        fs::remove_dir_all(&root).unwrap();
    }
    fs::create_dir_all(&root).unwrap();

    let (mut co, mut faces) = (Vec::new(), Vec::new());
    for (sheet, &z) in heights.iter().enumerate() {
        // Each sheet a little narrower and shifted, so that no edge meets another sheet just where
        // two of its faces meet. Across x = 0 they stay alike on both sides.
        let (wide, along) = (1.0 - 0.07 * sheet as f64, 0.41 * sheet as f64);
        let first = co.len() as u32;
        let half = QUADS as f64 / 2.0;
        let at = |i: usize| {
            [
                wide * ((i % SIDE) as f64 - half),
                (i / SIDE) as f64 + along,
                z,
            ]
        };
        co.extend((0..SIDE * SIDE).map(at));
        for i in (0..SIDE * QUADS).filter(|i| i % SIDE < QUADS) {
            let at = first + i as u32;
            let row = SIDE as u32;
            faces.push(vec![at, at + 1, at + row + 1, at + row]);
        }
    }
    let mut model = Model::default();
    let id = model.add_part("sheets", Mesh::new(co, &faces));
    let folder = Folder::create(&root, &model, &[], &mut |_| {}).unwrap();
    if mirrored {
        let mut edit = folder.edit(1, &mut |_| {}).unwrap();
        let mut symmetry = edit.symmetry().unwrap();
        let plane = Plane {
            axis: Axis::X,
            position: 0.0,
        };
        symmetry.turn_on(&edit.model().unwrap(), &[id], plane);
        edit.put_symmetry(&symmetry).unwrap();
        edit.commit("pairs", &mut |_| {}).unwrap();
    }
    Working::open(&folder, &Choice::default()).unwrap()
}

// Every point shall be at its place in `to`, and lie beside its neighbours as it does there.
fn reach(working: &Working, to: &[V3], rail: Option<(Rail, Vec<usize>)>, card: &Card) -> Reached {
    let mesh = &working.mesh;
    let free: Vec<usize> = (0..mesh.count).collect();
    let mut system = System::new(working, &free);
    for &v in &free {
        system.relate(&[v], &[1.0], &ALL, to[v]);
        for &w in mesh.neighbors[v].iter().filter(|&&w| v < w) {
            system.relate(&[v, w], &[1.0, -1.0], &scaled(&ALL, 4.0), sub(to[v], to[w]));
        }
    }
    let mut on = vec![None; system.points.len()];
    let mut rails = Vec::new();
    if let Some((rail, points)) = rail {
        for v in points {
            if let Some(seat) = system.seat[v] {
                on[seat.row] = Some((0, 100.0));
            }
        }
        rails.push(rail);
    }
    let size = mesh.cell_size(&working.co);
    let moving = vec![true; mesh.count];
    let within = Within {
        working,
        size: &size,
        moving: &moving,
        opened: &working.co,
        shapes: true,
        turns: TURNS,
        card,
    };
    within.reach(&Aim::new(system, 1.0, rails, on)).unwrap()
}

fn broken(working: &Working, co: &[V3]) -> [usize; 5] {
    let all = vec![true; working.mesh.count];
    let faults = Faults::new(&working.mesh, co, &all);
    [
        faults.crossed.len(),
        faults.lapped.len(),
        faults.over.len(),
        faults.flat.len(),
        faults.folded.len(),
    ]
}

// The card of this computer, or none where skipping the tests that need one was asked for.
fn card() -> Option<Card> {
    match Card::open(0) {
        Card::Missing(why) => {
            skip::missing(&why);
            None
        }
        card => Some(card),
    }
}

// Both ways to the same aim: neither sends anything through anything or turns a face over, the card
// leaves no more corners flat and quads folded than the processor, and no point is further than
// `most` cells (and on the mean than `mean`) from where the other one brought it.
fn agree(working: &Working, to: &[V3], rail: Option<(Rail, Vec<usize>)>, most: f64, mean: f64) {
    let Some(card) = card() else { return };
    let processor = reach(working, to, rail.clone(), &Card::Left);
    let graphics = reach(working, to, rail, &card);
    assert!(processor.card.is_none() && processor.trouble.is_none());
    assert_eq!(graphics.trouble, None);
    assert!(graphics.card.is_some());

    let apart: Vec<f64> = (0..working.mesh.count)
        .map(|v| distance(processor.co[v], graphics.co[v]))
        .collect();
    let furthest = apart.iter().copied().fold(0.0, f64::max);
    let average = apart.iter().sum::<f64>() / apart.len() as f64;
    let moved = (0..working.mesh.count)
        .map(|v| distance(processor.co[v], working.co[v]))
        .fold(0.0, f64::max);
    println!("moved up to {moved:.3} cells; apart: max {furthest:.4}, mean {average:.5}");
    let [one, two] = [&processor.co, &graphics.co].map(|co| broken(working, co));
    println!("faults on the processor {one:?}, on the card {two:?}");
    assert_eq!((&one[..3], &two[..3]), (&[0; 3][..], &[0; 3][..]));
    assert!(two[3] <= one[3] && two[4] <= one[4]);
    assert!(furthest <= most && average <= mean, "{furthest} {average}");
}

// The upper sheet sinks in the middle, this deep.
fn dented(working: &Working, deep: f64) -> Vec<V3> {
    let mut to = working.co.clone();
    for p in to.iter_mut().filter(|p| p[2] > 1.0) {
        let far = (p[0] * p[0] + (p[1] - 6.0).powi(2)).sqrt();
        p[2] -= deep * (1.0 - far / 5.0).max(0.0);
    }
    to
}

#[test]
fn a_way_that_nothing_is_in() {
    let working = sheets("free", &[0.0, 2.0], false);
    let to = dented(&working, 1.0);
    agree(&working, &to, None, 0.05, 0.01);
}

#[test]
fn a_sheet_sent_through_another_stays_above_it() {
    let working = sheets("through", &[0.0, 2.0], false);
    let to = dented(&working, 4.0);
    agree(&working, &to, None, 0.15, 0.02);
}

#[test]
fn both_halves_of_a_mirrored_mesh() {
    let working = sheets("mirrored", &[0.0, 2.0], true);
    let to = dented(&working, 4.0);
    agree(&working, &to, None, 0.15, 0.02);
}

#[test]
fn a_point_sent_past_its_neighbours_keeps_its_faces_open() {
    let working = sheets("past", &[0.0], false);
    let mut to = working.co.clone();
    to[6 * SIDE + 6][0] += 2.5;
    to[6 * SIDE + 6][1] += 0.5;
    agree(&working, &to, None, 0.5, 0.05);
}

#[test]
fn points_held_on_a_line() {
    let working = sheets("rail", &[0.0], false);
    let row: Vec<usize> = (0..SIDE).map(|i| 6 * SIDE + i).collect();
    let line = vec![[-6.0, 6.6, 0.0], [0.0, 7.0, 0.5], [6.0, 6.6, 0.0]];
    let rail = Rail {
        line,
        closed: false,
    };
    agree(&working, &working.co.clone(), Some((rail, row)), 0.1, 0.02);
}

#[test]
fn without_a_card_the_processor_finishes_and_says_why() {
    let working = sheets("missing", &[0.0, 2.0], false);
    let to = dented(&working, 4.0);
    let processor = reach(&working, &to, None, &Card::Left);
    let missing = reach(&working, &to, None, &Card::Missing("there is none".into()));
    assert_eq!(missing.trouble.as_deref(), Some("there is none"));
    assert!(missing.card.is_none());
    assert_eq!(processor.co, missing.co);
}
