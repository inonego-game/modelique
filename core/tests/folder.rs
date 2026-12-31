/* BLOCK_HEADER_BEGIN =======================================================================
File    : folder.rs
Updated : 2026-12-30

# Description
The work folder: undo, state numbers, stopped and failed writes, and the limit of the history.
========================================================================= BLOCK_HEADER_END */

mod common;

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use common::{cut, files, model, scratch, work};
use modelique_core::folder::{Done, Folder};

fn cut_first_part(folder: &Folder, state: u64) -> Result<Done, String> {
    let mut edit = folder.edit(state, &mut |_| {})?;
    let mut model = edit.model()?;
    let change = cut(&model.parts[0].mesh);
    model.reshape(0, &change)?;
    edit.put_model(&model)?;
    edit.commit("cut", &mut |line| panic!("{line}"))
}

fn write(folder: &Folder, state: u64, path: &str, bytes: Vec<u8>) -> u64 {
    let mut edit = folder.edit(state, &mut |_| {}).unwrap();
    edit.write(path, bytes).unwrap();
    edit.commit(path, &mut |line| panic!("{line}"))
        .unwrap()
        .state
}

fn undo(folder: &Folder, state: u64, count: usize) -> Result<u64, String> {
    Ok(folder
        .edit(state, &mut |_| {})?
        .undo(count, &mut |line| panic!("{line}"))?
        .state)
}

fn stored(folder: &Folder, bytes: &[u8]) -> bool {
    folder.store().get(&blake3::hash(bytes).to_hex()).is_ok()
}

fn step_count(folder: &Folder) -> usize {
    folder.read(|view| Ok(view.steps().len())).unwrap()
}

#[test]
fn a_model_comes_back_from_the_folder_as_it_went_in() {
    let root = scratch("round_trip");
    let folder = work(&root, "skirt");
    let (state, found) = folder
        .read(|view| Ok((view.state(), view.model()?)))
        .unwrap();
    assert_eq!((state, &found), (1, &model("skirt")));
    assert_eq!(Folder::find(&root.join("work/mesh/0")), Some(root.clone()));
    assert!(
        Folder::create(&root, &model("skirt"), &[], &mut |_| {})
            .unwrap_err()
            .contains("already")
    );
    assert!(
        Folder::open(&root.join("work"))
            .unwrap_err()
            .contains("not a work folder")
    );
}

#[test]
fn undo_gives_identical_arrays_and_no_number_twice() {
    let folder = work(&scratch("undo"), "skirt");
    let before = files(folder.root());
    let original = folder.read(|view| view.model()).unwrap();

    let done = cut_first_part(&folder, 1).unwrap();
    assert_eq!((done.state, done.changed), (2, true));
    assert_eq!(
        folder.read(|view| view.model()).unwrap().parts[0]
            .mesh
            .co
            .len(),
        7
    );
    assert_eq!(cut_first_part(&folder, 2).unwrap().state, 3);
    assert_eq!(undo(&folder, 3, 2).unwrap(), 4);

    let back = folder.read(|view| view.model()).unwrap();
    assert_eq!(back.parts[0].mesh, original.parts[0].mesh);
    assert_eq!(back.parts[0].origin, original.parts[0].origin);
    let after = files(folder.root());
    for (path, bytes) in before.iter().filter(|file| file.0.ends_with(".npz")) {
        assert_eq!(after.get(path), Some(bytes), "{path}");
    }
    assert!(
        !after
            .keys()
            .any(|path| path.ends_with(".new") || path.ends_with("pending.json"))
    );
    assert_eq!(step_count(&folder), 0);

    // The numbers 6 and 7 were used by the steps that were taken back.
    cut_first_part(&folder, 4).unwrap();
    assert_eq!(
        folder.read(|view| view.model()).unwrap().parts[0]
            .mesh
            .point_id[6],
        8
    );
}

#[test]
fn an_old_state_is_refused_and_nothing_changes() {
    let folder = work(&scratch("old_state"), "skirt");
    cut_first_part(&folder, 1).unwrap();
    let before = files(folder.root());
    let refused = cut_first_part(&folder, 1).unwrap_err();
    assert!(refused.contains("state 2, not 1"), "{refused}");
    assert!(undo(&folder, 1, 1).is_err());
    assert_eq!(files(folder.root()), before);

    // After an undo the number does not come back either.
    assert_eq!(undo(&folder, 2, 1).unwrap(), 3);
    assert!(cut_first_part(&folder, 1).is_err());
    assert!(undo(&folder, 3, 1).unwrap_err().contains("nothing to undo"));
}

#[test]
fn nothing_different_is_no_step() {
    let folder = work(&scratch("no_change"), "skirt");
    let mut edit = folder.edit(1, &mut |_| {}).unwrap();
    let same = edit.model().unwrap();
    edit.put_model(&same).unwrap();
    let done = edit.commit("nothing", &mut |_| {}).unwrap();
    assert_eq!(
        (done.state, done.changed, step_count(&folder)),
        (1, false, 0)
    );
}

#[test]
fn files_that_go_come_back() {
    let folder = work(&scratch("removed"), "skirt");
    let mut edit = folder.edit(1, &mut |_| {}).unwrap();
    let mut changed = edit.model().unwrap();
    changed.parts.clear();
    let coat = changed.add_part("coat", common::grid());
    changed.part_mut(coat).unwrap().materials = vec!["wool".into(), "horn".into()];
    edit.put_model(&changed).unwrap();
    edit.commit("replace", &mut |_| {}).unwrap();
    assert!(!folder.root().join("work/mesh/0").exists());
    assert_eq!(folder.read(|view| view.model()).unwrap().parts[0].id(), 1);

    undo(&folder, 2, 1).unwrap();
    let back = folder.read(|view| view.model()).unwrap();
    assert_eq!(back.parts, model("skirt").parts);
    assert!(!folder.root().join("work/mesh/1").exists());
}

#[test]
fn a_step_cannot_touch_what_keeps_the_folder() {
    let folder = work(&scratch("paths"), "skirt");
    let mut edit = folder.edit(1, &mut |_| {}).unwrap();
    for path in [
        "work/state.json",
        "work/undo/2.json",
        "store/x",
        "work/../x",
        "../x",
        "C:/x",
        "work\\x",
        "x",
    ] {
        assert!(edit.write(path, Vec::new()).is_err(), "{path}");
    }
    assert!(edit.remove("project.toml").is_err() && edit.remove("work/scene.json").is_err());
    edit.write("project.toml", b"format = 1\n[undo]\nmax = 1".to_vec())
        .unwrap();
    assert!(
        edit.commit("settings", &mut |_| {})
            .unwrap_err()
            .contains("undo.max")
    );
}

#[test]
fn a_write_that_fails_changes_nothing() {
    let folder = work(&scratch("failed_write"), "skirt");
    fs::write(
        folder.root().join("work/zz"),
        "a file where a folder would be",
    )
    .unwrap();
    let before = files(folder.root());
    let mut edit = folder.edit(1, &mut |_| {}).unwrap();
    edit.write(
        "work/scene.json",
        b"{\"next_part\": 9, \"parts\": []}".to_vec(),
    )
    .unwrap();
    edit.write("work/zz/inside", vec![1]).unwrap();
    let failure = edit.commit("fails", &mut |_| {}).unwrap_err();
    let mut after = files(folder.root());
    // What was put into the store may stay; nothing names it.
    after.retain(|path, _| !path.starts_with("store/"));
    assert_eq!(after, before, "{failure}");
    assert!(failure.starts_with("nothing was changed"), "{failure}");
    assert_eq!(folder.read(|view| Ok(view.state())).unwrap(), 1);
}

#[test]
fn a_stopped_write_is_put_back_by_the_next_one_to_open_the_folder() {
    let folder = work(&scratch("stopped"), "skirt");
    let state = folder.root().join("work/state.json");
    let (state_before, before) = (fs::read(&state).unwrap(), files(folder.root()));
    cut_first_part(&folder, 1).unwrap();

    // As if the program had stopped just before the new state was written.
    let record = fs::read_to_string(folder.root().join("work/undo/2.json")).unwrap();
    fs::write(
        folder.root().join("work/undo/pending.json"),
        format!("{{\"to\": 2, \"files\": {record}}}"),
    )
    .unwrap();
    fs::write(&state, state_before).unwrap();

    assert_eq!(folder.read(|view| view.model()).unwrap(), model("skirt"));
    let after = files(folder.root());
    for (path, bytes) in &before {
        assert_eq!(after.get(path), Some(bytes), "{path}");
    }
    assert!(!folder.root().join("work/undo/pending.json").exists());

    // Stopped after the new state was written: the change stays.
    cut_first_part(&folder, 1).unwrap();
    fs::write(
        folder.root().join("work/undo/pending.json"),
        "{\"to\": 2, \"files\": {}}",
    )
    .unwrap();
    assert_eq!(
        folder.read(|view| view.model()).unwrap().parts[0]
            .mesh
            .co
            .len(),
        7
    );
    assert!(!folder.root().join("work/undo/pending.json").exists());
}

#[test]
fn records_cannot_reach_outside_the_folder() {
    let outside = scratch("outside");
    let victim = outside.join("victim.txt");
    fs::write(&victim, "stays").unwrap();
    let folder = work(&outside.join("folder"), "skirt");
    let note = folder.root().join("work/undo/pending.json");

    let absolute = victim.to_string_lossy().replace('\\', "/");
    for path in ["../victim.txt", "work/../../victim.txt", &absolute] {
        fs::create_dir_all(note.parent().unwrap()).unwrap();
        fs::write(
            &note,
            format!("{{\"to\": 9, \"files\": {{\"{path}\": null}}}}"),
        )
        .unwrap();
        let error = folder.read(|view| Ok(view.state())).unwrap_err();
        assert!(error.contains("no step can change"), "{error}");
        assert!(folder.edit(1, &mut |_| {}).is_err());
        assert_eq!(fs::read_to_string(&victim).unwrap(), "stays", "{path}");
    }
    fs::remove_file(&note).unwrap();

    write(&folder, 1, "work/select.json", b"{}".to_vec());
    fs::write(
        folder.root().join("work/undo/2.json"),
        "{\"../victim.txt\": null}",
    )
    .unwrap();
    assert!(undo(&folder, 2, 1).is_err());
    assert_eq!(fs::read_to_string(&victim).unwrap(), "stays");
}

#[cfg(windows)]
#[test]
fn a_file_held_open_and_left_as_it_was_does_not_lock_the_folder() {
    use std::os::windows::fs::OpenOptionsExt;

    let folder = work(&scratch("held"), "skirt");
    write(&folder, 1, "work/texture/a.png", b"a1".to_vec());
    write(&folder, 2, "work/texture/b.png", b"b1".to_vec());
    // Others may read and write it, but not put another file in its place.
    let held = fs::File::options()
        .read(true)
        .share_mode(3)
        .open(folder.root().join("work/texture/b.png"))
        .unwrap();

    let mut edit = folder.edit(3, &mut |_| {}).unwrap();
    edit.write("work/texture/a.png", b"a2".to_vec()).unwrap();
    edit.write("work/texture/b.png", b"b2".to_vec()).unwrap();
    let error = edit.commit("both", &mut |_| {}).unwrap_err();
    assert!(error.starts_with("nothing was changed"), "{error}");

    let found = folder
        .read(|view| Ok((view.state(), view.bytes("work/texture/a.png")?)))
        .unwrap();
    assert_eq!(found, (3, Some(b"a1".to_vec())));
    drop(held);
}

#[test]
fn create_leaves_other_work_alone() {
    let again = |root: &std::path::Path| Folder::create(root, &model("coat"), &[], &mut |_| {});

    // The settings are gone, the work is not.
    let folder = work(&scratch("unsettled"), "skirt");
    cut_first_part(&folder, 1).unwrap();
    fs::remove_file(folder.root().join("project.toml")).unwrap();
    let before = files(folder.root());
    assert!(again(folder.root()).unwrap_err().contains("already holds"));
    assert_eq!(files(folder.root()), before);

    // Files of someone else.
    let other = scratch("unrelated");
    fs::create_dir_all(other.join("work")).unwrap();
    fs::write(other.join("work/scene.json"), "mine").unwrap();
    assert!(again(&other).is_err());
    assert_eq!(files(&other).len(), 1);
    assert!(!other.join("work/edit.lock").exists());

    // A create that was stopped is done over, without what it left.
    let folder = work(&scratch("half_made"), "skirt");
    fs::remove_file(folder.root().join("project.toml")).unwrap();
    fs::write(folder.root().join("work/creating"), "").unwrap();
    fs::write(folder.root().join("work/mesh/0/shapes.npz"), "half").unwrap();
    let mut plain = model("coat");
    plain.parts[0].origin = None;
    let folder = Folder::create(folder.root(), &plain, &[], &mut |_| {}).unwrap();
    assert_eq!(folder.read(|view| view.model()).unwrap(), plain);
    assert!(!folder.root().join("work/creating").exists());
    assert!(!folder.root().join("work/mesh/0/origin.npz").exists());
}

#[test]
fn one_step_cannot_hold_two_spellings_of_a_name() {
    let folder = work(&scratch("capitals"), "skirt");
    let mut edit = folder.edit(1, &mut |_| {}).unwrap();
    edit.write("work/texture/Cloth.png", b"A".to_vec()).unwrap();
    let error = edit
        .write("work/texture/cloth.png", b"B".to_vec())
        .unwrap_err();
    assert!(error.contains("capitals"), "{error}");
    edit.write("work/texture/Cloth.png", b"C".to_vec()).unwrap();
    edit.commit("cloth", &mut |line| panic!("{line}")).unwrap();

    // Renamed to other capitals in two steps, and both taken back at once.
    let mut edit = folder.edit(2, &mut |_| {}).unwrap();
    edit.remove("work/texture/Cloth.png").unwrap();
    edit.commit("away", &mut |line| panic!("{line}")).unwrap();
    write(&folder, 3, "work/texture/cloth.png", b"C".to_vec());
    undo(&folder, 4, 2).unwrap();
    assert_eq!(
        fs::read(folder.root().join("work/texture/Cloth.png")).unwrap(),
        b"C"
    );
}

fn names(folder: &Folder, of: &str) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder.root().join(of))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn a_name_changes_its_capitals_in_one_step_and_back() {
    let folder = work(&scratch("rename"), "skirt");
    write(&folder, 1, "work/material/cloth/a.toml", b"A".to_vec());
    write(&folder, 2, "work/Cloth.png", b"P".to_vec());

    let mut edit = folder.edit(3, &mut |_| {}).unwrap();
    edit.remove("work/material/cloth/a.toml").unwrap();
    edit.write("work/material/Cloth/a.toml", b"A".to_vec())
        .unwrap();
    edit.remove("work/Cloth.png").unwrap();
    edit.write("work/cloth.png", b"P".to_vec()).unwrap();
    edit.commit("rename", &mut |line| panic!("{line}")).unwrap();
    assert_eq!(names(&folder, "work/material"), ["Cloth"]);
    assert!(names(&folder, "work").contains(&"cloth.png".to_string()));

    undo(&folder, 4, 1).unwrap();
    assert_eq!(names(&folder, "work/material"), ["cloth"]);
    assert!(names(&folder, "work").contains(&"Cloth.png".to_string()));
    assert_eq!(
        fs::read(folder.root().join("work/Cloth.png")).unwrap(),
        b"P"
    );
}

#[test]
fn a_name_that_is_there_in_other_capitals_is_neither_written_nor_removed() {
    let folder = work(&scratch("twins"), "skirt");
    write(&folder, 1, "work/texture/Cloth.png", b"A".to_vec());

    for (path, bytes) in [
        ("work/texture/cloth.png", Some(b"B".to_vec())),
        ("work/texture/cloth.png", None),
        ("work/Texture/other.png", Some(b"B".to_vec())),
    ] {
        let mut edit = folder.edit(2, &mut |_| {}).unwrap();
        match bytes {
            Some(bytes) => edit.write(path, bytes).unwrap(),
            None => edit.remove(path).unwrap(),
        }
        let error = edit.commit("twin", &mut |_| {}).unwrap_err();
        assert!(error.contains("capitals"), "{path}: {error}");
    }
    assert_eq!(names(&folder, "work/texture"), ["Cloth.png"]);
}

#[cfg(windows)]
#[test]
fn a_short_name_of_windows_does_not_reach_a_file() {
    let folder = work(&scratch("short_names"), "skirt");
    // A volume can be set to make none; then there is nothing to reach by one.
    if !folder.root().join("work/STATE~1.JSO").exists() {
        return;
    }
    let state = fs::read(folder.root().join("work/state.json")).unwrap();
    for (path, bytes) in [
        ("work/STATE~1.JSO", Some(b"x".to_vec())),
        ("work/STATE~1.JSO", None),
        ("work/SCENE~1.JSO", Some(b"x".to_vec())),
    ] {
        let mut edit = folder.edit(1, &mut |_| {}).unwrap();
        match bytes {
            Some(bytes) => edit.write(path, bytes).unwrap(),
            None => edit.remove(path).unwrap(),
        }
        let error = edit.commit("short", &mut |_| {}).unwrap_err();
        assert!(error.contains("another name"), "{path}: {error}");
    }
    assert_eq!(
        fs::read(folder.root().join("work/state.json")).unwrap(),
        state
    );
    assert!(
        folder
            .put_aside("work/views/long_picture_name.png", b"a")
            .is_ok()
    );
    assert!(folder.put_aside("work/views/LONG_P~1.PNG", b"b").is_err());
}

// A junction needs no rights on Windows, unlike a symlink.
fn link(at: &Path, to: &Path) {
    #[cfg(windows)]
    {
        let done = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            // cmd reads a slash as the start of a switch.
            .args([at, to].map(|path| path.to_string_lossy().replace('/', "\\")))
            .stdout(Stdio::null())
            .status()
            .unwrap();
        assert!(done.success());
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(to, at).unwrap();
}

#[test]
fn nothing_is_read_or_written_through_a_link() {
    let root = scratch("link");
    let outside = root.join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("victim.txt"), b"mine").unwrap();
    let folder = work(&root.join("work_folder"), "skirt");
    link(&folder.root().join("work/link"), &outside);

    let mut edit = folder.edit(1, &mut |_| {}).unwrap();
    assert!(edit.write("work/link/victim.txt", b"B".to_vec()).is_err());
    assert!(edit.remove("work/link/victim.txt").is_err());
    drop(edit);
    assert!(
        folder
            .read(|view| view.bytes("work/link/victim.txt"))
            .is_err()
    );
    assert!(folder.put_aside("work/views/a.png", b"x").is_ok());

    // A record that names a file behind the link, as a program that was stopped would leave it.
    let record = r#"{"to": 9, "files": {"work/link/victim.txt": null}}"#;
    fs::create_dir_all(folder.root().join("work/undo")).unwrap();
    fs::write(folder.root().join("work/undo/pending.json"), record).unwrap();
    let error = folder.read(|_| Ok(())).unwrap_err();
    assert!(error.contains("link"), "{error}");
    assert_eq!(fs::read(outside.join("victim.txt")).unwrap(), b"mine");
}

#[test]
fn an_earlier_model_is_read_from_the_history() {
    let folder = work(&scratch("back"), "skirt");
    let first = folder.read(|view| view.model()).unwrap();
    cut_first_part(&folder, 1).unwrap();
    let second = folder.read(|view| view.model()).unwrap();
    write(&folder, 2, "work/note.txt", b"n".to_vec());
    cut_first_part(&folder, 3).unwrap();

    let back = |steps| {
        let parse = folder.read(|view| view.load_model_back(steps)).unwrap();
        parse.map(|parse| parse().unwrap())
    };
    assert_eq!(back(1).unwrap(), second);
    assert_eq!(back(2).unwrap(), second);
    assert_eq!(back(3).unwrap(), first);
    assert!(back(4).is_none());
    assert_eq!(
        folder.read(|view| Ok(view.steps_to_opened())).unwrap(),
        Some(3)
    );
}

#[test]
fn a_picture_is_put_aside_without_a_step() {
    let folder = work(&scratch("aside"), "skirt");
    folder.put_aside("work/views/a.png", b"one").unwrap();
    folder.put_aside("work/views/a.png", b"two").unwrap();
    assert_eq!(
        fs::read(folder.root().join("work/views/a.png")).unwrap(),
        b"two"
    );
    assert_eq!(folder.read(|view| Ok(view.state())).unwrap(), 1);
    for path in [
        "work/a.png",
        "work/views/../scene.json",
        "work/views/a.new",
        "work/views/a.",
    ] {
        assert!(folder.put_aside(path, b"x").is_err(), "{path}");
    }
    let mut edit = folder.edit(1, &mut |_| {}).unwrap();
    assert!(edit.write("work/views/a.png", b"x".to_vec()).is_err());
}

#[test]
fn a_part_that_is_listed_twice_is_refused() {
    let folder = work(&scratch("listed_twice"), "skirt");
    let path = folder.root().join("work/scene.json");
    let text = fs::read_to_string(&path).unwrap();
    let mut scene: serde_json::Value = serde_json::from_str(&text).unwrap();
    let parts = scene["parts"].as_array_mut().unwrap();
    parts.push(parts[0].clone());
    fs::write(&path, scene.to_string()).unwrap();
    let error = folder.read(|view| view.model()).unwrap_err();
    assert!(error.contains("twice"), "{error}");
}

#[test]
fn a_model_whose_place_is_not_a_number_is_not_written() {
    let folder = work(&scratch("place"), "skirt");
    let mut edit = folder.edit(1, &mut |_| {}).unwrap();
    let mut model = edit.model().unwrap();
    for wrong in [f64::NAN, f64::INFINITY] {
        model.parts[0].place.scale[0] = wrong;
        let error = edit.put_model(&model).unwrap_err();
        assert!(error.contains("not finite"), "{error}");
    }
}

#[test]
fn what_stopped_programs_left_is_removed_by_the_next_change() {
    let folder = work(&scratch("leftovers"), "skirt");
    let orphan = folder.store().put(b"named by nothing").unwrap();
    let versioned = folder.store().put(b"named by a version").unwrap();
    fs::create_dir_all(folder.root().join("versions")).unwrap();
    fs::write(
        folder.root().join("versions/0001.json"),
        format!("{{\"files\": {{\"a\": \"{versioned}\"}}}}"),
    )
    .unwrap();

    let half = |path: &str| {
        let path = folder.root().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "half").unwrap();
    };
    let unfinished = [
        "project.toml.1-0.new",
        "work/mesh/0/geometry.npz.12-3.new",
        "work/undo/2.json.12-4.new",
        "store/ab/abcd.12-5.new",
    ];
    unfinished.iter().for_each(|path| half(path));
    // A file of the person's own with the same ending.
    half("import/notes.new");

    write(&folder, 1, "work/select.json", b"{}".to_vec());
    for path in unfinished {
        assert!(!folder.root().join(path).exists(), "{path}");
    }
    assert!(folder.root().join("import/notes.new").exists());
    assert!(folder.store().get(&orphan).is_err());
    assert!(folder.store().get(&versioned).is_ok());
}

#[test]
fn readers_that_overlap_do_not_keep_a_writer_waiting() {
    let folder = work(&scratch("readers"), "skirt");
    write(&folder, 1, "work/texture/skin.png", vec![1; 1024 * 1024]);
    let stop = AtomicBool::new(false);

    let worst = thread::scope(|scope| {
        for _ in 0..16 {
            scope.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    folder
                        .read(|view| view.bytes("work/texture/skin.png"))
                        .unwrap();
                }
            });
        }
        let mut worst = Duration::ZERO;
        for state in 2..12 {
            let start = Instant::now();
            write(&folder, state, "work/select.json", state.to_string().into());
            worst = worst.max(start.elapsed());
        }
        stop.store(true, Ordering::Relaxed);
        worst
    });

    // Without the gate one change waits many seconds behind this many readers.
    assert!(worst < Duration::from_secs(3), "{worst:?}");
}

#[test]
fn a_writer_that_just_came_does_not_hold_up_those_who_read() {
    let folder = work(&scratch("behind_a_long_read"), "skirt");
    let (hold, held) = mpsc::channel::<()>();
    let (release, released) = mpsc::channel::<()>();
    let folder = &folder;

    thread::scope(|scope| {
        scope.spawn(move || {
            folder
                .read(|_| {
                    hold.send(()).unwrap();
                    released.recv_timeout(Duration::from_secs(10)).ok();
                    Ok(())
                })
                .unwrap();
        });
        held.recv().unwrap();
        let writer = scope.spawn(|| write(folder, 1, "work/select.json", b"{}".to_vec()));
        thread::sleep(Duration::from_millis(100));

        let start = Instant::now();
        folder.read(|_| Ok(())).unwrap();
        let waited = start.elapsed();
        release.send(()).unwrap();
        assert_eq!(writer.join().unwrap(), 2);
        assert!(waited < Duration::from_secs(1), "{waited:?}");
    });
}

#[test]
fn the_history_stays_under_its_limit() {
    let folder = work(&scratch("limit"), "skirt");
    let settings = folder.root().join("project.toml");
    let text = fs::read_to_string(&settings)
        .unwrap()
        .replace("max_mb = 0", "max_mb = 1");
    fs::write(&settings, text).unwrap();

    // Each step keeps the 400 kB that were there before it, so two fit under 1 MB.
    let picture = |n: u8| vec![n; 400 * 1024];
    let mut state = 1;
    for n in 1..=6 {
        state = write(&folder, state, "work/texture/skin.png", picture(n));
    }
    assert_eq!(step_count(&folder), 2);
    assert!(stored(&folder, &picture(5)) && stored(&folder, &picture(4)));
    assert!(!stored(&folder, &picture(3)) && !stored(&folder, &picture(1)));

    // A version that names a dropped content keeps it in the store.
    fs::create_dir_all(folder.root().join("versions")).unwrap();
    let hash = blake3::hash(&picture(4)).to_hex();
    fs::write(
        folder.root().join("versions/0001.json"),
        format!("{{\"files\": {{\"a\": \"{hash}\"}}}}"),
    )
    .unwrap();
    for n in 7..=8 {
        state = write(&folder, state, "work/texture/skin.png", picture(n));
    }
    assert!(stored(&folder, &picture(4)) && !stored(&folder, &picture(5)));

    // The last step can always be taken back, however large.
    let large = vec![9; 3 * 1024 * 1024];
    state = write(&folder, state, "work/texture/skin.png", large);
    state = write(&folder, state, "work/texture/skin.png", picture(10));
    assert_eq!(step_count(&folder), 1);
    undo(&folder, state, 1).unwrap();
    assert_eq!(
        fs::read(folder.root().join("work/texture/skin.png"))
            .unwrap()
            .len(),
        3 * 1024 * 1024
    );
}

#[test]
fn a_second_change_waits_for_the_first_and_is_then_refused() {
    let folder = work(&scratch("waiting"), "skirt");
    let mut first = folder.edit(1, &mut |_| {}).unwrap();
    let (tell, told) = mpsc::channel();
    let second = folder.clone();
    let second = thread::spawn(move || {
        second
            .edit(1, &mut |line| tell.send(line.to_string()).unwrap())
            .err()
    });

    assert!(told.recv().unwrap().contains("waiting"));
    // Looking does not wait for the one who holds the folder.
    assert_eq!(folder.read(|view| Ok(view.state())).unwrap(), 1);
    first.write("work/select.json", b"{}".to_vec()).unwrap();
    first.commit("first", &mut |_| {}).unwrap();
    assert!(second.join().unwrap().unwrap().contains("state 2, not 1"));
}
