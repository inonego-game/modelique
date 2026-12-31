/* BLOCK_HEADER_BEGIN =======================================================================
File    : main.rs
Updated : 2026-12-31

# Description
Entry of the program. It hands the words of the command line, what is known about the caller and the
table of every section to the daemon side, which has a command run there or here.

# Notes and constraints
This is the only place that reads the state of the process. The table of the mesh section is put
together here from those of its parts; the other sections have not been moved in, so theirs are empty.
========================================================================= BLOCK_HEADER_END */

use std::collections::BTreeMap;
use std::io::{stderr, stdout};
use std::process::ExitCode;

use modelique_core::command::Section;
use modelique_core::commands::SHARED;
use modelique_core::cut::MESH;
use modelique_daemon::{Card, Daemon, STATUS, STOP};

const SECTIONS: &[Section] = &[
    SHARED,
    Section {
        name: "make",
        about: "make something new",
        commands: &[],
    },
    MESH,
    Section {
        name: "weathering",
        about: "let years of use and weather pass",
        commands: &[],
    },
    Section {
        name: "texture",
        about: "put a surface on a model",
        commands: &[],
    },
];

fn main() -> ExitCode {
    let words: Result<Vec<String>, _> = std::env::args_os()
        .skip(1)
        .map(|word| word.into_string())
        .collect();
    let words = match words {
        Ok(words) => words,
        Err(word) => {
            eprintln!("error: '{}' is not readable as text", word.display());
            return ExitCode::from(1);
        }
    };
    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(e) => {
            eprintln!("error: the current folder cannot be read: {e}");
            return ExitCode::from(1);
        }
    };
    // What is not readable as text cannot be asked for by a command either.
    let env: BTreeMap<String, String> = std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect();

    // `check`, `render` and those of the daemon stand with the shared commands, but their code is elsewhere.
    let mut sections = SECTIONS.to_vec();
    let added = [
        modelique_mesh::CHECK_ALL,
        modelique_draw::RENDER,
        STATUS,
        STOP,
    ];
    let mut shared = [SHARED.commands, &added].concat();
    // `open` can set the source of the mesh section too.
    for command in &mut shared {
        if command.name == modelique_mesh::OPEN.name {
            *command = modelique_mesh::OPEN;
        }
    }
    sections[0].commands = shared.leak();
    let mesh = [
        MESH.commands,
        modelique_mesh::COMMANDS,
        modelique_mesh_comb::COMMANDS,
        modelique_mesh_mold::COMMANDS,
        modelique_mesh_knit::COMMANDS,
    ];
    if let Some(section) = sections
        .iter_mut()
        .find(|section| section.name == MESH.name)
    {
        section.commands = mesh.concat().leak();
    }

    let mut daemon = Daemon::new(std::env::current_exe().unwrap_or_default(), sections);
    daemon.card = Card {
        held: || modelique_gpu::held().map_or(0, |gpu| gpu.memory().used),
        release: modelique_draw::release,
    };
    let (mut out, mut err) = (stdout(), stderr());
    ExitCode::from(modelique_daemon::call(
        daemon, &words, &cwd, &env, &mut out, &mut err,
    ))
}
