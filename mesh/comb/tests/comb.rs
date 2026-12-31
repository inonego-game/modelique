/* BLOCK_HEADER_BEGIN =======================================================================
File    : comb.rs
Updated : 2026-12-31

# Description
The commands of the comb on a small sheet with an opening and uneven points, as they are typed.

# Notes and constraints
The graphics card is left out, so that the test runs anywhere.
========================================================================= BLOCK_HEADER_END */

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use modelique_core::command::Section;
use modelique_core::commands::SHARED;
use modelique_core::folder::Folder;
use modelique_core::mesh::Mesh;
use modelique_core::model::{Model, Place};
use modelique_core::run::{Context, run};
use serde_json::Value;

const SIDE: u32 = 9;

// Eight by eight quads without the four in the middle, with the inner points pushed about.
fn sheet(name: &str) -> Folder {
    placed(name, Place::default())
}

// The same sheet on a part that stands elsewhere.
fn placed(name: &str, place: Place) -> Folder {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    if root.exists() {
        fs::remove_dir_all(&root).unwrap();
    }
    fs::create_dir_all(&root).unwrap();

    let mut used = Vec::new();
    let mut faces = Vec::new();
    for j in 0..SIDE - 1 {
        for i in 0..SIDE - 1 {
            if (3..5).contains(&i) && (3..5).contains(&j) {
                continue;
            }
            let at = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)];
            faces.push(at.map(|at| {
                let known = used.iter().position(|&known| known == at);
                known.unwrap_or_else(|| {
                    used.push(at);
                    used.len() - 1
                }) as u32
            }));
        }
    }
    let co = used
        .iter()
        .map(|&(i, j)| {
            let inner = i > 0 && i < SIDE - 1 && j > 0 && j < SIDE - 1;
            let push = |k: u32| match inner {
                true => f64::from((i * 7 + j * 13 + k) % 5) * 0.12 - 0.24,
                false => 0.0,
            };
            [f64::from(i) + push(0), f64::from(j) + push(2), 0.0]
        })
        .collect();
    let faces: Vec<Vec<u32>> = faces.iter().map(|face| face.to_vec()).collect();
    let mut model = Model::default();
    let id = model.add_part("sheet", Mesh::new(co, &faces));
    model.part_mut(id).unwrap().place = place;
    Folder::create(&root, &model, &[], &mut |_| {}).unwrap()
}

// Run one command; gives the exit code and the answer as JSON, or what was said of the failure.
fn call(folder: &Folder, line: &str) -> (u8, Value) {
    let mesh = [modelique_mesh::COMMANDS, modelique_mesh_comb::COMMANDS].concat();
    let sections = [
        SHARED,
        Section {
            name: "mesh",
            about: "change meshes",
            commands: mesh.leak(),
        },
    ];
    let mut words: Vec<String> = line.split_whitespace().map(String::from).collect();
    words.extend([
        "--work".into(),
        folder.root().display().to_string(),
        "--json".into(),
    ]);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let cwd = folder.root().to_path_buf();
    let mut context = Context::new(cwd, BTreeMap::new(), &mut out, &mut err);
    let code = run(&sections, &words, &mut context);
    let said = serde_json::from_slice(&out)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&err).into_owned()));
    (code, said)
}

fn state(folder: &Folder) -> u64 {
    folder.read(|view| Ok(view.state())).unwrap()
}

fn done(folder: &Folder, line: &str) -> Value {
    let (code, said) = call(folder, line);
    assert_eq!(code, 0, "{line}: {said}");
    said
}

fn changed(folder: &Folder, line: &str) -> Value {
    done(folder, &format!("{line} --state {}", state(folder)))
}

#[test]
fn tidy_evens_out_the_lines_around_an_opening() {
    let folder = sheet("tidy");
    let rim = "mesh select hole --loop";
    // The first edge of the opening, found by the places of its ends.
    let model = folder.read(|view| view.load_model()).unwrap()().unwrap();
    let mesh = &model.parts[0].mesh;
    let near = |x: f64, y: f64| {
        let off = |p: &[f64; 3]| (p[0] - x).powi(2) + (p[1] - y).powi(2);
        let at = (0..mesh.co.len()).min_by(|&a, &b| off(&mesh.co[a]).total_cmp(&off(&mesh.co[b])));
        mesh.point_id[at.unwrap()]
    };
    let edge = format!("{},{}", near(3.0, 3.0), near(4.0, 3.0));
    changed(&folder, &format!("{rim} {edge}"));
    let corner = near(3.0, 3.0);
    changed(&folder, &format!("mesh comb keep hole --breaks {corner}"));

    let before = state(&folder);
    let looked = done(&folder, "mesh comb check --region hole");
    assert_eq!(state(&folder), before);
    let tidied = changed(&folder, "mesh comb tidy --region hole --processor");
    assert!(tidied["moved"]["points"].as_u64() > Some(0), "{tidied}");
    assert_eq!(tidied["solved_on"], "the processor");
    let bends = &tidied["checks"][0];
    assert_eq!(looked["checks"][0]["now"], bends["before"]);
    assert!(
        bends["after"].as_u64() < bends["before"].as_u64(),
        "{bends}"
    );

    let (code, said) = call(&folder, "mesh comb tidy --region hole --state 1");
    assert_eq!(code, 1, "{said}");
}

#[test]
fn what_cannot_be_done_changes_nothing() {
    let folder = sheet("refused");
    changed(&folder, "mesh select all --whole");
    changed(&folder, "mesh lock all");
    let now = state(&folder);
    for line in [
        "mesh comb tidy",
        "mesh comb tidy --region none",
        "mesh comb tidy --region all --processor",
        "mesh comb keep --breaks 1",
        "mesh comb keep all",
        "mesh comb keep --loose none",
        "mesh comb tidy --region all --margin x",
    ] {
        let (code, said) = call(&folder, &format!("{line} --state {now}"));
        assert_eq!(code, 1, "{line}: {said}");
    }
    assert_eq!(state(&folder), now);

    changed(&folder, "mesh comb keep --loose all");
    let listed = done(&folder, "mesh list");
    assert!(listed.to_string().contains("loose"), "{listed}");
}

#[test]
fn a_part_that_stands_mirrored_and_turned_is_tidied_alike() {
    // Twice the size, mirrored, turned a quarter around z and shifted.
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let place = Place {
        translation: [3.0, -2.0, 1.0],
        rotation: [0.0, 0.0, half, half],
        scale: [-2.0, 2.0, 2.0],
    };
    let tidied = |folder: Folder| {
        changed(&folder, "mesh select all --whole");
        changed(&folder, "mesh comb tidy --region all --processor");
        let model = folder.read(|view| view.load_model()).unwrap()().unwrap();
        model.parts[0].mesh.co.clone()
    };
    let plain = tidied(sheet("plain"));
    let turned = tidied(placed("turned", place));
    for (a, b) in plain.iter().zip(&turned) {
        assert!((0..3).all(|k| (a[k] - b[k]).abs() < 1e-3), "{a:?} {b:?}");
    }
}
