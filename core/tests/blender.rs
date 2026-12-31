/* BLOCK_HEADER_BEGIN =======================================================================
File    : blender.rs
Updated : 2026-12-31

# Description
How the commands run Blender: once for each, however much they ask of it. And what a .blend keeps
when it is saved, also with a sheared transform and shape keys relative to each other.

# Notes and constraints
A small script stands where Blender is named, counts each start and hands on to the real one. The
test that needs the real one does nothing where there is none.
========================================================================= BLOCK_HEADER_END */

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::scratch;
use modelique_core::carry::Change;
use modelique_core::commands::SHARED;
use modelique_core::cut::MESH;
use modelique_core::folder::Folder;
use modelique_core::formats::{blend, in_world};
use modelique_core::run::{Context, run};
use modelique_core::select::Selection;

// ------------------------------------------------------------
/// A square and a triangle beside it.
// ------------------------------------------------------------
const SHEET: &str = "o sheet
v 0 0 0
v 1 0 0
v 1 1 0
v 0 1 0
v 2 0 0
f 1 2 3 4
f 2 5 3
";

// --------------------------------------------------------------------------------
/// Makes a sheet whose shape keys are moved by an action, a driver and strips
/// that meet between two frames, and that another object reads; two objects
/// that share a mesh; and a hidden one that hangs from a bone. The sheet has
/// a hook, two UV sets and large whole numbers; another mesh has sculpted
/// detail.
// --------------------------------------------------------------------------------
const RIG: &str = r#"
import bpy, sys
bpy.ops.wm.read_factory_settings(use_empty=True)
link = bpy.context.scene.collection.objects.link

def thing(name, mesh, at):
    obj = bpy.data.objects.new(name, mesh)
    link(obj)
    obj.location = at
    return obj

sheet = bpy.data.meshes.new("sheet")
sheet.from_pydata([(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)], [], [(0, 1, 2, 3)])
face = thing("face", sheet, (0, 0, 0))
for name in ("Basis", "smile", "blink"):
    face.shape_key_add(name=name, from_mix=False)
keys = sheet.shape_keys
keys.key_blocks["smile"].data[2].co = (1, 1, 1)
keys.key_blocks["blink"].data[3].co = (0, 1, 1)
for frame, value in ((1, 0.0), (10, 1.0)):
    keys.key_blocks["smile"].value = value
    keys.key_blocks["smile"].keyframe_insert("value", frame=frame)
driver = keys.key_blocks["blink"].driver_add("value").driver
driver.expression = "frame / 10"

bend = bpy.data.actions.new("bend")
holder = bpy.data.meshes.new("holder")
holder.from_pydata([(0, 0, 0), (1, 0, 0), (0, 1, 0)], [], [(0, 1, 2)])
other = thing("other", holder, (0, 0, 9))
other.shape_key_add(name="Basis", from_mix=False)
other.shape_key_add(name="smile", from_mix=False)
for frame, value in ((1, 0.0), (21, 1.0)):
    holder.shape_keys.key_blocks["smile"].value = value
    holder.shape_keys.key_blocks["smile"].keyframe_insert("value", frame=frame)
bend = holder.shape_keys.animation_data.action
track = keys.animation_data.nla_tracks.new()
first = track.strips.new("first", 1, bend)
first.frame_end = 10.5
second = track.strips.new("second", 100, bend)
second.repeat, second.scale = 3.0, 2.0
second.frame_start_raw, second.frame_end_raw = 10.5, 130.5
# A mesh that is kept for its own sake, and something else that reads its key.
sheet.use_fake_user = True
reader = bpy.data.objects.new("reader", None)
link(reader)
variable = reader.driver_add("location", 0).driver.variables.new()
variable.targets[0].id_type = "KEY"
variable.targets[0].id = keys
variable.targets[0].data_path = 'key_blocks["smile"].value'
reader.animation_data.drivers[0].driver.expression = variable.name

# What the model does not hold, or holds less exactly, on the mesh whose faces change.
for name in ("UVMap", "second"):
    sheet.uv_layers.new(name=name)
sheet.uv_layers.active = sheet.uv_layers["second"]
sheet.uv_layers["second"].active_render = True
numbers = sheet.attributes.new("large", "INT", "POINT")
numbers.data.foreach_set("value", [-1987654321 + 7 * i for i in range(4)])
hook = face.modifiers.new("hook", "HOOK")
hook.vertex_indices_set([2])
hook.object = reader

# A raised middle that only the detail of a modifier holds.
carved = bpy.data.meshes.new("carved")
carved.from_pydata([(x, y, 0) for y in range(4) for x in range(4)], [],
                   [(y * 4 + x, y * 4 + x + 1, y * 4 + x + 5, y * 4 + x + 4) for y in range(3) for x in range(3)])
low = thing("carved", carved, (10, 0, 0))
bpy.context.view_layer.objects.active = low
detail = low.modifiers.new("detail", "MULTIRES")
for _ in range(2):
    bpy.ops.object.multires_subdivide(modifier="detail", mode="SIMPLE")
shape = bpy.data.meshes.new_from_object(low.evaluated_get(bpy.context.evaluated_depsgraph_get()))
high = thing("high", shape, (10, 0, 0))
for vertex in shape.vertices:
    if 0.9 < vertex.co.x < 2.1 and 0.9 < vertex.co.y < 2.1:
        vertex.co.z = 0.3
bpy.ops.object.select_all(action="DESELECT")
high.select_set(True)
low.select_set(True)
bpy.context.view_layer.objects.active = low
bpy.ops.object.multires_reshape(modifier="detail")
bpy.data.objects.remove(high)

eye = bpy.data.meshes.new("eye")
eye.from_pydata([(0, 0, 0), (1, 0, 0), (0, 1, 0)], [], [(0, 1, 2)])
thing("left", eye, (0, 0, 2))
thing("right", eye, (3, 0, 2))

bones = bpy.data.armatures.new("bones")
rig = thing("rig", bones, (0, 0, 0))
bpy.context.view_layer.objects.active = rig
bpy.ops.object.mode_set(mode="EDIT")
bone = bones.edit_bones.new("bone")
bone.head, bone.tail = (0, 0, 0), (0, 0, 1)
bpy.ops.object.mode_set(mode="OBJECT")
hat = bpy.data.meshes.new("hat")
hat.from_pydata([(0, 0, 0), (1, 0, 0), (0, 1, 0)], [], [(0, 1, 2)])
worn = thing("hat", hat, (0, 0, 0))
worn.parent, worn.parent_type, worn.parent_bone = rig, "BONE", "bone"
bpy.context.view_layer.update()
worn.matrix_world.translation = (0, 0, 5)
bpy.context.view_layer.update()
worn.hide_viewport = True
bpy.ops.wm.save_as_mainfile(filepath=sys.argv[sys.argv.index("--") + 1])
"#;

// ------------------------------------------------------------
/// Says what the saved file holds.
// ------------------------------------------------------------
const LOOK: &str = r#"
import bpy
keys = bpy.data.objects["face"].data.shape_keys
adt = keys.animation_data
print("points", len(bpy.data.objects["face"].data.vertices))
print("action", bool(adt and adt.action))
print("drivers", len(adt.drivers) if adt else 0)
for strip in adt.nla_tracks[0].strips:
    print("strip", strip.name, round(strip.frame_start, 2), round(strip.frame_end, 2), strip.repeat, strip.scale)
print("mesh", bpy.data.objects["face"].data.name, "read", bpy.data.objects["reader"].animation_data.drivers[0]
      .driver.variables[0].targets[0].id == keys)
bpy.context.scene.frame_set(10)
print("smile", round(keys.key_blocks["smile"].value, 3), "blink", round(keys.key_blocks["blink"].value, 3))
me = bpy.data.objects["face"].data
print("uv", me.uv_layers.active.name, [layer.name for layer in me.uv_layers if layer.active_render])
print("large", [d.value for d in me.attributes["large"].data][:4])
print("hook", list(bpy.data.objects["face"].modifiers["hook"].vertex_indices))
low = bpy.data.objects["carved"].evaluated_get(bpy.context.evaluated_depsgraph_get())
print("carved", len(bpy.data.objects["carved"].data.vertices), "raised", round(max(v.co.z for v in low.to_mesh().vertices), 3))
left, right = bpy.data.objects["left"].data, bpy.data.objects["right"].data
print("shared", left == right, "left", round(left.vertices[0].co.z, 3), "right", round(right.vertices[0].co.z, 3))
"#;

// --------------------------------------------------------------------------------
/// Run one command line with a named Blender and the variables of the caller.
// --------------------------------------------------------------------------------
fn call(
    folder: &Path,
    blender: &Path,
    mut env: BTreeMap<String, String>,
    line: &str,
) -> Result<String, String> {
    let words: Vec<String> = line.split(' ').map(String::from).collect();
    env.insert("MODELIQUE_BLENDER".into(), blender.display().to_string());
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut context = Context::new(folder.to_path_buf(), env, &mut out, &mut err);
    let code = run(&[SHARED, MESH], &words, &mut context);
    let said = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
    match code {
        0 => Ok(said(out)),
        _ => Err(said(err)),
    }
}

// --------------------------------------------------------------------------------
/// A script that can be run as a program: `windows` for cmd, `unix` for sh.
// --------------------------------------------------------------------------------
fn script(folder: &Path, windows: &str, unix: &str) -> PathBuf {
    if cfg!(windows) {
        let path = folder.join("blender.cmd");
        fs::write(&path, format!("@echo off\r\n{windows}\r\n")).unwrap();
        return path;
    }

    let path = folder.join("blender.sh");
    fs::write(&path, format!("#!/bin/sh\n{unix}\n")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

// The variables of this test, those that are text.
fn here() -> BTreeMap<String, String> {
    std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect()
}

// ------------------------------------------------------------
/// The Blender of this computer, when it has one.
// ------------------------------------------------------------
fn real() -> Option<PathBuf> {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let cwd = std::env::current_dir().unwrap();
    blend::find(&Context::new(cwd, here(), &mut out, &mut err)).ok()
}

#[test]
fn a_command_starts_blender_once() {
    let Some(real) = real() else {
        eprintln!("no Blender here: nothing was checked");
        return;
    };
    let root = scratch("blender-once");
    let real = real.display();
    let counted = script(
        &root,
        &format!("echo start>>\"%~dp0starts.txt\"\r\n\"{real}\" %*"),
        &format!("echo start >> \"$(dirname \"$0\")/starts.txt\"\nexec \"{real}\" \"$@\""),
    );
    fs::write(root.join("sheet.obj"), SHEET).unwrap();

    // What a command says, and how often it started Blender.
    let starts = root.join("starts.txt");
    let started = |line: &str| {
        let _ = fs::remove_file(&starts);
        let said = call(&root, &counted, here(), line).unwrap_or_else(|e| panic!("{line}: {e}"));
        let count = fs::read_to_string(&starts).map_or(0, |text| text.lines().count());
        (said, count)
    };

    assert_eq!(started("import sheet.obj --into made").1, 0);
    assert_eq!(started("export --work made --out first.blend").1, 1);
    assert_eq!(started("open first.blend --into opened").1, 1);

    let folder = Folder::open(&root.join("opened")).unwrap();
    let mut edit = folder.edit(1, &mut |_| {}).unwrap();
    let mut model = edit.model().unwrap();
    let part = &model.parts[0];
    let (id, mut change) = (part.id(), Change::none(&part.mesh));
    change.co[0][2] += 0.25;
    model.reshape(id, &change).unwrap();
    edit.put_model(&model).unwrap();
    edit.commit("move", &mut |_| {}).unwrap();

    let (said, count) = started("save --work opened --out moved.blend");
    assert!(said.contains("part sheet: points moved"), "{said}");
    assert_eq!(count, 1);

    assert_eq!(started("export --work opened --out again.blend").1, 1);
    assert_eq!(started("export --work opened --out again.glb").1, 1);
    assert_eq!(started("import moved.blend --into back").1, 1);
}

#[test]
fn a_blender_that_stops_is_told_and_it_ran_as_the_caller_would_have() {
    let root = scratch("blender-stops");
    // It tells what it sees: a variable of the caller, one that only this process has, and its folder.
    let broken = script(
        &root,
        "echo not today %MARK% %CD%\r\nif defined CARGO_MANIFEST_DIR echo leaked\r\nexit /b 3",
        "echo \"not today $MARK $(pwd)\"\n[ -n \"$CARGO_MANIFEST_DIR\" ] && echo leaked\nexit 3",
    );
    fs::write(root.join("any.blend"), b"BLENDER").unwrap();

    assert!(here().contains_key("CARGO_MANIFEST_DIR"));
    // Windows does not run a script without knowing where it stands itself.
    let mut env = here();
    env.retain(|name, _| name.eq_ignore_ascii_case("SystemRoot"));
    env.insert("MARK".into(), "from-the-caller".into());
    let told = call(&root, &broken, env, "open any.blend --into opened").unwrap_err();
    for wanted in [
        "Blender failed",
        "not today from-the-caller",
        "blender-stops",
    ] {
        assert!(told.contains(wanted), "{wanted}: {told}");
    }
    assert!(!told.contains("leaked"), "{told}");
    assert!(!root.join("opened").exists());
}

#[test]
fn a_saved_blend_keeps_what_moves_it_and_what_shares_with_it() {
    let Some(real) = real() else {
        eprintln!("no Blender here: nothing was checked");
        return;
    };
    let root = scratch("blender-rig");
    let blender = |args: &[&str]| {
        let done = Command::new(&real)
            .args(["--background", "--factory-startup"])
            .args(args)
            .current_dir(&root)
            .output()
            .unwrap();
        String::from_utf8_lossy(&done.stdout).into_owned()
    };
    let file = root.join("rig.blend").display().to_string();
    blender(&["--python-expr", RIG, "--", &file]);
    call(&root, &real, here(), "open rig.blend --into made").unwrap();

    let folder = Folder::open(&root.join("made")).unwrap();
    let mut edit = folder.edit(1, &mut |_| {}).unwrap();
    let mut model = edit.model().unwrap();
    // The hat stands where the file shows it, not where its own numbers alone would put it.
    let hat = model.part_named("hat").unwrap();
    let stands = in_world(&model, hat, hat.mesh.co[0]);
    assert!((stands[2] - 5.0).abs() < 1e-5, "{stands:?}");

    // One of the two that share a mesh moves a point.
    let left = model.part_named("left").unwrap();
    let (id, mut change) = (left.id(), Change::none(&left.mesh));
    change.co[0][2] += 0.25;
    model.reshape(id, &change).unwrap();
    edit.put_model(&model).unwrap();
    edit.commit("move", &mut |_| {}).unwrap();

    // And the sheet and the sculpted mesh get other faces.
    for (state, name) in [(2, "face"), (3, "carved")] {
        let mesh = &model.part_named(name).unwrap().mesh;
        let [a, b] = [0, 1].map(|at| mesh.point_id[mesh.face(0)[at] as usize]);
        let cut = format!("mesh cut {name} --edge {a},{b} --work made --state {state}");
        call(&root, &real, here(), &cut).unwrap();
    }
    call(&root, &real, here(), "save --work made --out saved.blend").unwrap();

    let saved = root.join("saved.blend").display().to_string();
    let seen = blender(&[&saved, "--python-expr", LOOK]);
    for wanted in [
        "points 5",
        "action True",
        "drivers 1",
        "strip first 1.0 10.5 1.0 1.0",
        "strip second 10.5 130.5 3.0 2.0",
        "mesh sheet read True",
        "smile 1.0 blink 1.0",
        "uv second ['second']",
        "large [-1987654321, -1987654314, -1987654307, -1987654300]",
        "hook [2]",
        "carved 17 raised 0.3",
        "shared False left 0.25 right 0.0",
    ] {
        assert!(seen.contains(wanted), "{wanted}: {seen}");
    }
}

// --------------------------------------------------------------------------------
/// A square under a stretched one, turned and kept where it was, so that its
/// transform is sheared; with a shape key and one relative to that one.
// --------------------------------------------------------------------------------
const SHEARED: &str = r#"
import bpy, math, sys
bpy.ops.wm.read_factory_settings(use_empty=True)
made = []
for name in ("above", "under"):
    me = bpy.data.meshes.new(name)
    me.from_pydata([(1, 0, 0), (0, 1, 0), (-1, 0, 0), (0, -1, 0)], [], [(0, 1, 2, 3)])
    made.append(bpy.data.objects.new(name, me))
    bpy.context.scene.collection.objects.link(made[-1])
above, under = made
above.scale = (3, 1, 1)
under.location, under.rotation_euler = (2, 0, 0), (0, 0, math.pi / 4)
bpy.context.view_layer.update()
under.parent, under.matrix_parent_inverse = above, above.matrix_world.inverted()
under.shape_key_add(name="Basis", from_mix=False)
first, second = [under.shape_key_add(name=name, from_mix=False) for name in ("first", "second")]
first.data[0].co.z = 1
second.relative_key = first
for at in range(4):
    second.data[at].co = first.data[at].co
second.data[1].co.z = 0.5
bpy.ops.wm.save_as_mainfile(filepath=sys.argv[-1])
"#;

// ------------------------------------------------------------
/// What the saved file holds of the lower square.
// ------------------------------------------------------------
const HELD: &str = r#"
import bpy
under = bpy.data.objects["under"]
bpy.context.view_layer.update()
keys = under.data.shape_keys.key_blocks
numbers = lambda v: " ".join(f"{round(x, 3) + 0.0:g}" for x in v)
print("stands", numbers(under.matrix_world @ under.data.vertices[0].co))
print("turned", numbers(under.rotation_euler), "at", numbers(under.location), under.parent.name)
print("points", "|".join(numbers(v.co) for v in under.data.vertices))
print("first", "|".join(numbers(k.co - b.co) for k, b in zip(keys["first"].data, keys["Basis"].data)))
print("second", keys["second"].relative_key.name, "|".join(numbers(k.co - b.co) for k, b in zip(keys["second"].data, keys["first"].data)))
"#;

#[test]
fn a_sheared_object_and_relative_keys_stay_as_they_are_through_a_save() {
    let Some(real) = real() else {
        eprintln!("no Blender here: nothing was checked");
        return;
    };
    let root = scratch("blender-shear");
    let blender = |args: &[&str]| {
        let done = Command::new(&real)
            .args(["--background", "--factory-startup"])
            .args(args)
            .current_dir(&root)
            .output()
            .unwrap();
        String::from_utf8_lossy(&done.stdout).into_owned()
    };
    let file = root.join("shear.blend").display().to_string();
    blender(&["--python-expr", SHEARED, "--", &file]);
    call(&root, &real, here(), "open shear.blend --into made").unwrap();

    let folder = Folder::open(&root.join("made")).unwrap();
    let mut edit = folder.edit(1, &mut |_| {}).unwrap();
    let mut model = edit.model().unwrap();
    let under = model.part_named("under").unwrap();
    let stands = in_world(&model, under, under.mesh.co[0]);
    let wanted = [2.0 + 0.5f64.sqrt(), 0.5f64.sqrt(), 0.0];
    assert!(
        (0..3).all(|i| (stands[i] - wanted[i]).abs() < 1e-5),
        "{stands:?}"
    );

    // What is not changed is written as it was.
    let held = |name: &str| {
        let path = root.join(name).display().to_string();
        let seen = blender(&[&path, "--python-expr", HELD]);
        seen.lines()
            .filter(|line| {
                ["stands", "turned", "points", "first", "second"]
                    .iter()
                    .any(|w| line.starts_with(w))
            })
            .map(String::from)
            .collect::<Vec<_>>()
    };
    let before = held("shear.blend");
    assert_eq!(before.len(), 5, "{before:?}");
    call(&root, &real, here(), "save --work made --out same.blend").unwrap();
    assert_eq!(held("same.blend"), before);

    // A moved point moves by as much in the file, and its keys go with it.
    let (id, mut change) = (under.id(), Change::none(&under.mesh));
    change.co[2][0] += 0.25;
    model.reshape(id, &change).unwrap();
    edit.put_model(&model).unwrap();
    edit.commit("move", &mut |_| {}).unwrap();
    call(&root, &real, here(), "save --work made --out moved.blend").unwrap();
    let after = held("moved.blend");
    assert_eq!(after[1], before[1]);
    assert_eq!(after[2], before[2].replace("|-1 0 0|", "|-0.75 0 0|"));
    assert_eq!(after[3..], before[3..]);
    assert_eq!(after[4], "second first 0 0 0|0 0 0.5|0 0 0|0 0 0");
}

// --------------------------------------------------------------------------------
/// A square whose first side is in the vertex group that `open` locks.
// --------------------------------------------------------------------------------
const PINNED: &str = r#"
import bpy, sys
bpy.ops.wm.read_factory_settings(use_empty=True)
me = bpy.data.meshes.new("cloth")
me.from_pydata([(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)], [], [(0, 1, 2, 3)])
obj = bpy.data.objects.new("cloth", me)
bpy.context.scene.collection.objects.link(obj)
obj.vertex_groups.new(name="pin").add([0, 1], 1.0, "REPLACE")
bpy.ops.wm.save_as_mainfile(filepath=sys.argv[-1])
"#;

#[test]
fn the_pinned_points_of_a_blend_come_in_locked() {
    let Some(real) = real() else {
        eprintln!("no Blender here: nothing was checked");
        return;
    };
    let root = scratch("blender-pin");
    let file = root.join("pinned.blend").display().to_string();
    let made = Command::new(&real)
        .args([
            "--background",
            "--factory-startup",
            "--python-expr",
            PINNED,
            "--",
            &file,
        ])
        .output()
        .unwrap();
    assert!(made.status.success());

    let said = call(&root, &real, here(), "open pinned.blend --into made").unwrap();
    assert!(
        said.contains("selection pin: 2 points of part cloth"),
        "{said}"
    );
    let folder = Folder::open(&root.join("made")).unwrap();
    let selections = folder.read(|view| view.selections()).unwrap();
    assert!(selections["pin"].locked);
    assert_eq!(selections["pin"].points, [0, 1]);

    let cut = "mesh cut cloth --edge 0,1 --work made --state 1";
    let refused = call(&root, &real, here(), cut).unwrap_err();
    assert!(refused.contains("locked by pin"), "{refused}");
    let other = "mesh cut cloth --edge 2,3 --work made --state 1";
    call(&root, &real, here(), other).unwrap();

    // The faces of a selection are written as a color attribute.
    let mut edit = folder.edit(2, &mut |_| {}).unwrap();
    let mut selections = edit.selections().unwrap();
    let all = Selection {
        part: "cloth".into(),
        faces: vec![0],
        ..Selection::default()
    };
    selections.insert("front".into(), all);
    edit.put_selections(&selections).unwrap();
    edit.commit("select", &mut |_| {}).unwrap();
    call(&root, &real, here(), "save --out saved.blend --work made").unwrap();

    let file = root.join("saved.blend").display().to_string();
    let look = "import bpy, sys; bpy.ops.wm.open_mainfile(filepath=sys.argv[-1]); \
                me = bpy.data.objects['cloth'].data; \
                colors = me.color_attributes['modelique_regions'].data; \
                print('painted', [round(x * 255) for x in colors[me.polygons[0].loop_start].color_srgb[:3]])";
    let shown = Command::new(&real)
        .args([
            "--background",
            "--factory-startup",
            "--python-expr",
            look,
            "--",
            &file,
        ])
        .output()
        .unwrap();
    let shown = String::from_utf8_lossy(&shown.stdout);
    // The second selection that was made has the second color.
    assert!(shown.contains("painted [150, 190, 130]"), "{shown}");
}

// --------------------------------------------------------------------------------
/// Two squares with a key that a group masks, at half its way.
/// The group of one holds a point and half of another; that of the other
/// was never given any.
// --------------------------------------------------------------------------------
const MASKED: &str = r#"
import bpy, sys
bpy.ops.wm.read_factory_settings(use_empty=True)
for name in ("held", "unused"):
    me = bpy.data.meshes.new(name)
    me.from_pydata([(1, 0, 0), (0, 1, 0), (-1, 0, 0), (0, -1, 0)], [], [(0, 1, 2, 3)])
    obj = bpy.data.objects.new(name, me)
    bpy.context.scene.collection.objects.link(obj)
    obj.shape_key_add(name="Basis", from_mix=False)
    key = obj.shape_key_add(name="lift", from_mix=False)
    for at in (0, 1, 2):
        key.data[at].co.z = 1
    group = obj.vertex_groups.new(name="part")
    if name == "held":
        group.add([0], 1.0, "REPLACE")
        group.add([1], 0.5, "REPLACE")
    key.vertex_group, key.value = "part", 0.5
bpy.ops.wm.save_as_mainfile(filepath=sys.argv[-1])
"#;

// ------------------------------------------------------------
/// What a file shows of the two, and what their keys hold.
// ------------------------------------------------------------
const SHOWN: &str = r#"
import bpy
for name in ("held", "unused"):
    obj = bpy.data.objects[name]
    shown = obj.evaluated_get(bpy.context.evaluated_depsgraph_get()).to_mesh()
    lift = obj.data.shape_keys.key_blocks["lift"]
    print("shows", name, lift.value, [round(v.co.z, 3) for v in shown.vertices])
    print("holds", name, [round(point.co.z, 3) for point in lift.data])
"#;

#[test]
fn a_masked_shape_key_moves_only_what_it_moved() {
    let Some(real) = real() else {
        eprintln!("no Blender here: nothing was checked");
        return;
    };
    let root = scratch("blender-mask");
    let blender = |args: &[&str]| {
        let done = Command::new(&real)
            .args(["--background", "--factory-startup"])
            .args(args)
            .current_dir(&root)
            .output()
            .unwrap();
        String::from_utf8_lossy(&done.stdout).into_owned()
    };
    let shown = |name: &str| {
        let path = root.join(name).display().to_string();
        let seen = blender(&[&path, "--python-expr", SHOWN]);
        seen.lines()
            .filter(|line| line.starts_with("shows") || line.starts_with("holds"))
            .map(String::from)
            .collect::<Vec<_>>()
    };
    let file = root.join("masked.blend").display().to_string();
    blender(&["--python-expr", MASKED, "--", &file]);
    call(&root, &real, here(), "open masked.blend --into made").unwrap();

    // A new file has no mask, and shows the same.
    call(&root, &real, here(), "export --work made --out new.blend").unwrap();
    assert_eq!(
        shown("new.blend"),
        [
            "shows held 0.5 [0.5, 0.25, 0.0, 0.0]",
            "holds held [1.0, 0.5, 0.0, 0.0]",
            "shows unused 0.5 [0.5, 0.5, 0.5, 0.0]",
            "holds unused [1.0, 1.0, 1.0, 0.0]",
        ]
    );

    // A point that the mask hides is moved, and faces are cut where the group holds nothing.
    let folder = Folder::open(&root.join("made")).unwrap();
    let mut edit = folder.edit(1, &mut |_| {}).unwrap();
    let mut model = edit.model().unwrap();
    let held = model.part_named("held").unwrap();
    let (id, mut change) = (held.id(), Change::none(&held.mesh));
    change.co[2][2] += 0.25;
    model.reshape(id, &change).unwrap();
    edit.put_model(&model).unwrap();
    edit.commit("move", &mut |_| {}).unwrap();
    let cut = "mesh cut unused --edge 1,2 --work made --state 2";
    call(&root, &real, here(), cut).unwrap();
    call(&root, &real, here(), "save --work made --out saved.blend").unwrap();
    assert_eq!(
        shown("saved.blend"),
        [
            "shows held 0.5 [0.5, 0.25, 0.25, 0.0]",
            "holds held [1.0, 1.0, 1.25, 0.0]",
            "shows unused 0.5 [0.5, 0.5, 0.5, 0.0, 0.5]",
            "holds unused [1.0, 1.0, 1.0, 0.0, 1.0]",
        ]
    );
}
