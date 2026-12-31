/* BLOCK_HEADER_BEGIN =======================================================================
File    : command_line.rs
Updated : 2026-12-31

# Description
Command lines from end to end, through a section of the tests' own, also several at once.
========================================================================= BLOCK_HEADER_END */

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::thread;

use common::{cut, scratch, work};
use modelique_core::command::{Args, Command, Opt, Section, Touches};
use modelique_core::commands::SHARED;
use modelique_core::run::{Context, Failure, Reply, run, work_folder};
use modelique_core::settings::User;
use serde_json::Value;

const TEST: Section = Section {
    name: "trial",
    about: "commands of the tests",
    commands: &[
        Command {
            name: "edge cut",
            about: "cut the first edge of a part",
            words: &["<part>"],
            options: &[Opt {
                name: "--times",
                value: "<n>",
                default: "1",
                about: "how often",
            }],
            touches: Touches::Changes,
            run: edge_cut,
        },
        Command {
            name: "boom",
            about: "fail inside",
            words: &[],
            options: &[],
            touches: Touches::Nothing,
            run: boom,
        },
    ],
};
const SECTIONS: &[Section] = &[
    SHARED,
    TEST,
    Section {
        name: "mesh",
        about: "not moved in",
        commands: &[],
    },
];

fn edge_cut(args: &Args, context: &mut Context) -> Result<Reply, Failure> {
    let folder = work_folder(args, context)?;
    let mut edit = folder.edit(args.state()?, &mut |line| context.notice(line))?;
    let mut model = edit.model()?;
    let name = args.need("<part>")?;
    let id = model
        .part_named(name)
        .ok_or_else(|| format!("there is no part {name}"))?
        .id();
    for _ in 0..args.number::<usize>("--times")? {
        let change = cut(&model.part(id).unwrap().mesh);
        for lost in model.reshape(id, &change)? {
            context.notice(&lost.to_string());
        }
    }
    edit.put_model(&model)?;
    let done = edit.commit(&args.line(), &mut |line| context.notice(line))?;
    let mut reply = Reply::new();
    reply.line(format!("cut {name}"));
    reply.set("part", name);
    reply.state(done.state);
    Ok(reply)
}

fn boom(_: &Args, _: &mut Context) -> Result<Reply, Failure> {
    panic!("this is meant to be caught")
}

// ------------------------------------------------------------
/// The exit code and what went to each output.
// ------------------------------------------------------------
fn call(cwd: &Path, line: &str) -> (u8, String, String) {
    let words: Vec<String> = line.split_whitespace().map(String::from).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut context = Context::new(cwd.to_path_buf(), BTreeMap::new(), &mut out, &mut err);
    let code = run(SECTIONS, &words, &mut context);
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

fn json(cwd: &Path, line: &str) -> Value {
    let (code, out, err) = call(cwd, &format!("{line} --json"));
    let value: Value =
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {code} {out} {err}"));
    assert_eq!(
        value["exit"].as_u64().unwrap_or(0),
        u64::from(code),
        "{value}"
    );
    value
}

#[test]
fn a_change_and_its_undo() {
    let root = scratch("command_change");
    work(&root, "skirt");

    let (code, out, err) = call(&root, "status");
    assert_eq!((code, err.as_str()), (0, ""));
    assert!(
        out.contains("part skirt: 6 points, 2 faces") && out.ends_with("state 1\n"),
        "{out}"
    );

    let (code, out, _) = call(&root, "trial edge cut skirt --times=2 --state 1");
    assert_eq!((code, out.as_str()), (0, "cut skirt\nstate 2\n"));
    let status = json(&root, "status");
    assert_eq!(status["parts"][0]["points"], 8);
    assert_eq!(status["undo"][0], "trial edge cut skirt --times 2");

    let (code, out, _) = call(&root, "undo --state 2");
    assert_eq!(code, 0);
    assert!(
        out.contains("took back: trial edge cut skirt --times 2") && out.contains("state 3"),
        "{out}"
    );
    assert_eq!(json(&root, "status")["parts"][0]["points"], 6);

    // Seen from elsewhere, with the folder named.
    let elsewhere = scratch("command_elsewhere");
    assert_eq!(
        json(&elsewhere, "status --work ../command_change")["state"],
        3
    );
    let (code, _, err) = call(&elsewhere, "status");
    assert!(code == 1 && err.contains("no work folder here"), "{err}");
}

#[test]
fn wrong_words_are_refused_with_the_right_ones() {
    let root = scratch("command_words");
    work(&root, "skirt");
    let refused = |line: &str, part: &str| {
        let (code, out, err) = call(&root, line);
        assert!(
            code == 1 && out.is_empty() && err.contains(part),
            "{line}: {code} {err}"
        );
    };
    refused("stauts", "did you mean 'status'?");
    refused("--state 1", "modelique needs a command");
    refused("trial", "trial needs a command");
    refused("mseh check", "did you mean 'mesh'?");
    refused(
        "undo --step 2 --state 1",
        "unknown option --step; did you mean --steps?",
    );
    refused("status --state 1", "unknown option --state");
    refused("status now", "unexpected 'now'");
    refused("undo", "--state <number>");
    refused("undo --state", "--state needs <number>");
    refused("undo --state one", "--state needs a number");
    refused("undo --state 7", "state 1, not 7");
    refused("undo --state 1", "nothing to undo");
    refused("undo --steps 0 --state 1", "at least 1");
    refused("mesh check", "mesh has no commands yet");
    refused("trial edge --state 1", "trial edge needs one more word");
    refused("trial edge cut --state 1", "needs <part>");
    refused("trial edg", "did you mean 'edge'?");
    refused("status --json=yes", "takes no value");

    let error = json(&root, "undo --stat 1");
    assert_eq!(error["exit"], 1);
    assert!(
        error["error"]
            .as_str()
            .unwrap()
            .contains("did you mean --state?")
    );
}

#[test]
fn help_and_exit_codes() {
    let root = scratch("command_help");
    for line in ["", "help", "--help", "-h"] {
        let (code, out, _) = call(&root, line);
        assert!(
            code == 0 && out.contains("status") && out.contains("mesh") && out.contains("undo"),
            "{line}: {out}"
        );
    }
    let (code, out, _) = call(&root, "undo --help");
    assert!(
        code == 0 && out.contains("--steps <n>") && out.contains("--state <number>"),
        "{out}"
    );
    assert!(call(&root, "help trial").1.contains("edge cut"));
    assert!(call(&root, "trial edge --help").1.contains("edge cut"));
    assert!(
        call(&root, "help trial edge cut")
            .1
            .contains("modelique trial edge cut <part>")
    );
    assert!(call(&root, "--version").1.starts_with("modelique "));
    for line in ["--version", "--json --version"] {
        let version = json(&root, line.trim_end_matches(" --json"));
        assert!(
            version["help"].as_str().unwrap().starts_with("modelique "),
            "{version}"
        );
    }
    assert!(
        json(&root, "help")["help"]
            .as_str()
            .unwrap()
            .contains("sections")
    );

    let (code, out, err) = call(&root, "trial boom");
    assert!(
        code == 2 && out.is_empty() && err.contains("internal error"),
        "{code} {err}"
    );
    assert_eq!(json(&root, "trial boom")["exit"], 2);
}

#[test]
fn commands_on_two_folders_at_once_do_not_mix() {
    let roots = [scratch("together_skirt"), scratch("together_coat")];
    let names = ["skirt", "coat"];
    for (root, name) in roots.iter().zip(names) {
        work(root, name);
    }

    // Two callers for each folder cut and one looks, all in one process.
    let cuts: Vec<usize> = thread::scope(|scope| {
        let callers: Vec<_> = roots
            .iter()
            .zip(names)
            .map(|(root, name)| {
                let cutter = move || {
                    let mut done = 0;
                    for _ in 0..30 {
                        let state = json(root, "status")["state"].as_u64().unwrap();
                        let (code, out, err) =
                            call(root, &format!("trial edge cut {name} --state {state}"));
                        if code == 0 {
                            assert!(out.starts_with(&format!("cut {name}\n")), "{out}");
                            done += 1;
                        } else {
                            assert!(code == 1 && err.contains("is at state"), "{code} {err}");
                        }
                    }
                    done
                };
                let looker = move || {
                    for _ in 0..60 {
                        let status = json(root, "status");
                        assert_eq!(status["parts"][0]["name"], name);
                        assert!(
                            status["folder"]
                                .as_str()
                                .unwrap()
                                .ends_with(&format!("together_{name}"))
                        );
                        // Every cut adds one point and one state, so a half written folder would show.
                        let (state, points) = (
                            status["state"].as_u64(),
                            status["parts"][0]["points"].as_u64(),
                        );
                        assert_eq!(points.unwrap(), state.unwrap() + 5);
                    }
                };
                scope.spawn(looker);
                [scope.spawn(cutter), scope.spawn(cutter)]
            })
            .collect();
        callers
            .into_iter()
            .map(|pair| pair.into_iter().map(|caller| caller.join().unwrap()).sum())
            .collect()
    });

    for ((root, name), cuts) in roots.iter().zip(names).zip(cuts) {
        let status = json(root, "status");
        assert!(cuts > 0);
        assert_eq!(status["state"], 1 + cuts);
        assert_eq!(status["parts"][0]["points"], 6 + cuts);
        assert_eq!(status["parts"][0]["name"], name);
        let undone: Vec<&str> = status["undo"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert!(
            undone
                .iter()
                .all(|did| *did == format!("trial edge cut {name}")),
            "{undone:?}"
        );
    }
}

#[test]
fn an_empty_or_half_named_folder_is_not_the_one_stood_in() {
    let root = scratch("command_empty_work");
    work(&root, "skirt");
    call(&root, "trial edge cut skirt --state 1");

    for line in ["status --work=", "undo --work= --state 2"] {
        let (code, _, err) = call(&root, line);
        assert!(code == 1 && err.contains("--work needs a folder"), "{err}");
    }
    let words = ["undo", "--work", "", "--state", "2"].map(String::from);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut context = Context::new(root.clone(), BTreeMap::new(), &mut out, &mut err);
    assert_eq!(run(SECTIONS, &words, &mut context), 1);
    assert_eq!(json(&root, "status")["state"], 2);

    // Windows drops spaces and dots at the end of a name, so these would name the folder stood in.
    for blank in [" ", "...", ". ."] {
        let words = ["undo", "--work", blank, "--state", "2"].map(String::from);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut context = Context::new(root.clone(), BTreeMap::new(), &mut out, &mut err);
        assert_eq!(run(SECTIONS, &words, &mut context), 1, "'{blank}'");
    }
    assert_eq!(json(&root, "status")["state"], 2);
    assert_eq!(json(&root, "status --work .")["state"], 2);

    #[cfg(windows)]
    for line in ["status --work C:models", "status --work C:"] {
        let (code, _, err) = call(&root, line);
        assert!(code == 1 && err.contains("not known here"), "{err}");
    }
}

#[test]
fn a_command_of_two_words_that_is_not_all_there() {
    const GARMENT: &[Section] = &[Section {
        name: "make",
        about: "things",
        commands: &[two_words("cloth make"), two_words("cloth list")],
    }];
    const fn two_words(name: &'static str) -> Command {
        Command {
            name,
            about: "of cloth",
            words: &[],
            options: &[],
            touches: Touches::Nothing,
            run: boom,
        }
    }
    let said = |line: &str| {
        let words: Vec<String> = line.split_whitespace().map(String::from).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut context = Context::new(scratch("two_words"), BTreeMap::new(), &mut out, &mut err);
        assert_eq!(run(GARMENT, &words, &mut context), 1);
        String::from_utf8(err).unwrap()
    };

    for line in ["make cloth", "make cloth --state 1"] {
        assert!(
            said(line).contains("make cloth needs one more word"),
            "{line}"
        );
    }
    assert!(said("make cloth mkae").contains("did you mean 'make cloth make'?"));
    assert!(said("make cloth folded").contains("make cloth needs one more word"));
    assert!(said("make clot").contains("did you mean 'cloth'?"));
}

#[test]
fn a_misspelled_setting_stops_a_command_and_is_named() {
    let root = scratch("command_settings");
    work(&root, "skirt");
    fs::write(root.join("project.toml"), "fromat = 1\n").unwrap();
    let (code, _, err) = call(&root, "status");
    assert!(code == 1 && err.contains("did you mean format?"), "{err}");
}

#[test]
fn the_settings_of_a_person_are_found_through_the_environment() {
    let home = scratch("command_user");
    let (name, folder) = if cfg!(windows) {
        ("APPDATA", "modelique")
    } else if cfg!(target_os = "macos") {
        ("HOME", "Library/Application Support/modelique")
    } else {
        ("XDG_CONFIG_HOME", "modelique")
    };
    fs::create_dir_all(home.join(folder)).unwrap();
    fs::write(home.join(folder).join("config.toml"), "language = \"ko\"\n").unwrap();

    let load = |env: BTreeMap<String, String>| {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        User::load(&Context::new(home.clone(), env, &mut out, &mut err))
    };
    let set = |name: &str, value: &Path| {
        BTreeMap::from([(name.to_string(), value.to_string_lossy().into_owned())])
    };
    let written = load(set(name, &home)).unwrap();
    let none = load(BTreeMap::new()).unwrap();
    assert_eq!(written.language, "ko");
    assert_ne!(none.language, "ko");
    assert_eq!(load(set(name, Path::new(""))).unwrap(), none);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let empty = set("EMPTY", Path::new(""));
    assert_eq!(
        Context::new(home.clone(), empty, &mut out, &mut err).var("EMPTY"),
        None
    );
    // Windows does not tell capitals apart in the names of the environment.
    #[cfg(windows)]
    assert_eq!(load(set("AppData", &home)).unwrap(), written);

    fs::write(home.join(folder).join("config.toml"), "langauge = 1\n").unwrap();
    let error = load(set(name, &home)).unwrap_err();
    assert!(error.contains("did you mean language?"), "{error}");
}

#[test]
fn a_text_file_is_read_without_its_byte_order_mark() {
    let root = scratch("command_text_mark");
    fs::write(root.join("rules.txt"), "\u{feff}unit a b\n").unwrap();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let context = Context::new(root, BTreeMap::new(), &mut out, &mut err);
    assert_eq!(context.text("rules.txt").unwrap(), "unit a b\n");
    assert!(
        context
            .text("none.txt")
            .unwrap_err()
            .starts_with("none.txt: ")
    );
}
