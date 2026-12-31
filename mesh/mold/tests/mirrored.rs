/* BLOCK_HEADER_BEGIN =======================================================================
File    : mirrored.rs
Updated : 2026-12-31

# Description
Points marked on a half that is mirrored afterwards: the plane in the middle is that of the whole.

# Notes and constraints
NONE
========================================================================= BLOCK_HEADER_END */

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use modelique_core::command::Section;
use modelique_core::folder::Folder;
use modelique_core::run::{Context, run};
use modelique_mesh::edit::Editing;
use modelique_mesh::working::Choice;

// The words are parted by spaces; `at` is one word, spaces and all.
fn ran(cwd: &Path, line: &str, at: Option<&str>) {
    let commands = [modelique_mesh::COMMANDS, modelique_mesh_mold::COMMANDS].concat();
    // The shared section holds its commands for good, so these are held so too.
    let commands: &'static [_] = commands.leak();
    let mesh = Section {
        name: "mesh",
        about: "",
        commands,
    };
    let mut words: Vec<String> = line.split_whitespace().map(String::from).collect();
    if let Some(at) = at {
        words.extend(["--at".to_string(), at.to_string()]);
    }
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut context = Context::new(cwd.to_path_buf(), BTreeMap::new(), &mut out, &mut err);
    let shared = modelique_core::commands::SHARED;
    let code = run(&[shared, mesh], &words, &mut context);
    assert_eq!(code, 0, "{line}: {}", String::from_utf8_lossy(&err));
}

// The number that the plane in the middle of the mesh is kept at, and which way it stands.
fn middle(root: &Path, part: &str) -> (f64, f64) {
    let folder = Folder::open(&root.join("w")).unwrap();
    let state = folder.read(|view| Ok(view.state())).unwrap();
    let choice = Choice {
        parts: part.split_whitespace().skip(1).map(String::from).collect(),
        ..Choice::default()
    };
    let edit = Editing::open(&folder, state, &choice, &mut |_| {}).unwrap();
    let frame = edit.note("mold", "frame of mesh");
    let number = |found: &serde_json::Value| found.as_f64().expect("a frame");
    (number(&frame["middle"]), number(&frame["out"][0]))
}

// A half of a bulge: three points across from the plane on, four up, with the front along +z. It is
// put `aside` from the plane and made `size` times as large; `before` points are in the file already.
fn bulge(name: &str, aside: f64, size: f64, before: usize) -> String {
    let mut piece = format!("o {name}\n");
    for up in 0..4 {
        for (across, out) in [(0, 1.0), (1, 0.8), (2, 0.0)] {
            let x = aside + size * f64::from(across);
            let front = size * out * (1.0 + 0.2 * f64::from(up % 3));
            piece.push_str(&format!("v {x} {} {front}\n", size * f64::from(up)));
        }
    }
    for up in 0..3 {
        for across in 0..2 {
            let v = before + up * 3 + across + 1;
            piece.push_str(&format!("f {v} {} {} {}\n", v + 1, v + 4, v + 3));
        }
    }
    piece
}

// Mark a half, make parts whole and mark once more; the middle before and after. `mirror` is what
// the mirror command is given, `part` the option that says which part is marked.
fn marked_then_mirrored(case: &str, half: &str, mirror: &str, part: &str) -> (f64, (f64, f64)) {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(case);
    if root.exists() {
        fs::remove_dir_all(&root).unwrap();
    }
    fs::create_dir_all(&root).unwrap();

    fs::write(root.join("half.obj"), half).unwrap();
    let rules = "unit tip belly\nline middle\npoint tip far front\npoint belly far back\npoint top far up\n";
    fs::write(root.join("rules.txt"), rules).unwrap();

    ran(&root, "open half.obj --into w", None);
    let rules = format!("mesh mold mark --rules rules.txt {part} --work w --state 1");
    ran(&root, &rules, None);
    let mark = format!("mesh mold mark {part} --work w --state");
    ran(&root, &format!("{mark} 2"), Some("tip=#6 belly=#2"));
    let (before, _) = middle(&root, part);
    ran(
        &root,
        &format!("mesh mirror {mirror} --work w --state 3"),
        None,
    );
    ran(&root, &format!("{mark} 4"), Some("top=#9"));
    (before, middle(&root, part))
}

#[test]
fn a_half_that_is_mirrored_after_marking_gets_the_middle_of_the_whole() {
    let half = bulge("half", 0.0, 1.0, 0);
    let (before, (found, out)) = marked_then_mirrored("mirrored_marks", &half, "", "");
    assert!(before.abs() > 0.1, "the middle of the half: {before}");
    assert!(found.abs() < 1e-4, "the middle of the whole: {found}");
    assert!(out.abs() > 0.999, "{out}");
}

#[test]
fn mirroring_another_part_leaves_the_middle() {
    // The marked part has a larger piece beside the one that the unit points are on.
    let mut file = bulge("head", 0.0, 1.0, 0);
    let aside = bulge("aside", 0.2, 3.0, 12);
    file.push_str(aside.trim_start_matches("o aside\n"));
    file.push_str(&bulge("boot", 0.0, 0.2, 24));
    let (before, (found, _)) =
        marked_then_mirrored("mirrored_marks_other", &file, "boot", "--part head");
    assert!((found - before).abs() < 1e-9, "{before} became {found}");
}
