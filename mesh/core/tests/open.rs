/* BLOCK_HEADER_BEGIN =======================================================================
File    : open.rs
Updated : 2026-12-31

# Description
`open --source`: the source is set in the same command, and a source that cannot be used leaves no
folder behind. What is told about the opened file stays, and a failure after the folder is made says
how to go on.
========================================================================= BLOCK_HEADER_END */

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use modelique_core::command::Section;
use modelique_core::folder::Folder;
use modelique_core::run::{Context, run};

// Run one command in a folder; gives the exit code.
fn ran(cwd: &Path, line: &str) -> u8 {
    answered(cwd, line).0
}

// The exit code, what was answered and what was told beside it.
fn answered(cwd: &Path, line: &str) -> (u8, String, String) {
    let sections = [Section {
        name: "",
        about: "",
        commands: &[modelique_mesh::OPEN],
    }];
    let words: Vec<String> = line.split_whitespace().map(String::from).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut context = Context::new(cwd.to_path_buf(), BTreeMap::new(), &mut out, &mut err);
    let code = run(&sections, &words, &mut context);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap();
    (code, text(out), text(err))
}

#[test]
fn open_sets_the_source_or_makes_no_folder() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("open_source");
    if root.exists() {
        fs::remove_dir_all(&root).unwrap();
    }
    fs::create_dir_all(&root).unwrap();
    let quad = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nf 1 2 3 4\n";
    fs::write(root.join("mesh.obj"), format!("o mesh\n{quad}")).unwrap();
    fs::write(root.join("source.obj"), format!("o source\n{quad}")).unwrap();

    assert_eq!(ran(&root, "open mesh.obj --into bad --source mesh"), 1);
    assert_eq!(
        ran(&root, "open mesh.obj --into bad --source source.obj:no"),
        1
    );
    assert!(!root.join("bad").exists());

    assert_eq!(ran(&root, "open mesh.obj --into w --source source.obj"), 0);
    let folder = Folder::open(&root.join("w")).unwrap();
    assert_eq!(folder.read(|view| Ok(view.state())).unwrap(), 2);
}

#[test]
fn what_the_opened_file_and_a_failed_source_tell_stays() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("open_source_told");
    if root.exists() {
        fs::remove_dir_all(&root).unwrap();
    }
    fs::create_dir_all(&root).unwrap();
    let quad = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nf 1 2 3 4\n";
    fs::write(root.join("mesh.obj"), format!("o mesh\n{quad}l 1 2\n")).unwrap();
    fs::write(root.join("source.obj"), format!("o source\n{quad}")).unwrap();

    let (code, out, err) = answered(&root, "open mesh.obj --into w --source source.obj --json");
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("lines and lone points are not taken"), "{out}");

    // A folder where a file has to go: the work folder is made, and setting the source then fails.
    fs::create_dir_all(root.join("half/work/shaping.json")).unwrap();
    fs::write(root.join("half/work/creating"), "").unwrap();
    let (code, _, err) = answered(&root, "open mesh.obj --into half --source source.obj");
    assert_ne!(code, 0);
    assert!(err.contains("the source was not set"), "{err}");
    assert!(
        err.contains("modelique mesh source \"source.obj\""),
        "{err}"
    );
    assert!(root.join("half/project.toml").is_file());
}
