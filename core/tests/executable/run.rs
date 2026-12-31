/* BLOCK_HEADER_BEGIN =======================================================================
File    : run.rs
Updated : 2026-12-30

# Description
The program itself: what goes to which output, with which exit code.

# Notes and constraints
A test of the package of the program, named in the Cargo.toml of the workspace, since only that
package is told where the program was built. The program gets the scratch folder as its home, and
the daemon it may start there is ended with the test: left running, it would keep the program file.
========================================================================= BLOCK_HEADER_END */

#[path = "../common/mod.rs"]
mod common;

use std::path::Path;
use std::process::Command;

use common::{cut, scratch, work};
use serde_json::Value;

// The program as it is run in a folder, which is also its home.
fn command(cwd: &Path, words: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_modelique"));
    command
        .args(words)
        .current_dir(cwd)
        .env("USERPROFILE", cwd)
        .env("HOME", cwd);
    command
}

fn program(cwd: &Path, words: &[&str]) -> (Option<i32>, String, String) {
    let done = command(cwd, words).output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (done.status.code(), text(done.stdout), text(done.stderr))
}

// ============================================================
/// Ends the daemon of a home when it is dropped.
// ============================================================
struct Stop<'a>(&'a Path);

impl Drop for Stop<'_> {
    fn drop(&mut self) {
        // No check of the answer: this also runs while a failed test unwinds.
        let _ = command(self.0, &["daemon", "stop"]).output();
    }
}

fn json(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

#[test]
fn answers_go_out_and_errors_go_to_the_other_output() {
    let root = scratch("program");
    let _stop = Stop(&root);
    let folder = work(&root, "skirt");
    let mut edit = folder.edit(1, &mut |_| {}).unwrap();
    let mut model = edit.model().unwrap();
    model.reshape(0, &cut(&model.parts[0].mesh)).unwrap();
    edit.put_model(&model).unwrap();
    edit.commit("cut an edge", &mut |_| {}).unwrap();

    let (code, out, err) = program(&root, &["status"]);
    assert_eq!((code, err.as_str()), (Some(0), ""));
    assert!(out.contains("part skirt: 7 points"), "{out}");

    let (code, out, err) = program(&root, &["undo", "--state", "1"]);
    assert_eq!((code, out.as_str()), (Some(1), ""));
    assert!(err.starts_with("error: "), "{err}");

    let (code, out, err) = program(&root, &["undo", "--state", "1", "--json"]);
    assert_eq!((code, err.as_str()), (Some(1), ""));
    assert_eq!(json(&out)["exit"], 1);

    let (code, out, _) = program(&root, &["undo", "--state", "2", "--json"]);
    assert_eq!(code, Some(0));
    let answer = json(&out);
    assert_eq!(answer["took_back"][0], "cut an edge");
    assert_eq!((&answer["left"], &answer["state"]), (&0.into(), &3.into()));

    let (code, out, _) = program(&root, &["help"]);
    assert_eq!(code, Some(0));
    for word in ["status", "undo", "make", "mesh", "weathering", "texture"] {
        assert!(out.contains(word), "{word}: {out}");
    }
}
